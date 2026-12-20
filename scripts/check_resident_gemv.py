#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
"""Verify prepared CUDA GEMV reuse with Nsight Systems graph-node tracing."""

import argparse
from collections import Counter
import os
from pathlib import Path
import sqlite3
import statistics
import subprocess


ROOT = Path(__file__).resolve().parents[1]
FIXTURES = ROOT / "tests/fixtures/resident_gemv"
ROUNDS = 100


def verify_trace(database, rows):
    with sqlite3.connect(database) as trace:
        kernels = trace.execute(
            "SELECT start, end FROM CUPTI_ACTIVITY_KIND_KERNEL ORDER BY start"
        ).fetchall()
        copies = trace.execute(
            "SELECT start, end, copyKind, bytes FROM CUPTI_ACTIVITY_KIND_MEMCPY"
        ).fetchall()
    if len(kernels) != ROUNDS + 1 or any(end <= start for start, end in kernels):
        raise ValueError(f"expected {ROUNDS + 1} completed kernels, saw {len(kernels)}")

    start, end = kernels[0][0], kernels[-1][1]
    transfers = Counter((kind, size) for _, _, kind, size in copies)
    during = Counter(
        (kind, size) for first, last, kind, size in copies if first < end and last > start
    )
    if during != {(1, 8): ROUNDS}:
        raise ValueError(f"unexpected transfers between launches: {during}")

    # CUPTI copy kinds 1 and 2 are host-to-device and device-to-host.
    before = Counter((kind, size) for _, last, kind, size in copies if last <= start)
    after = Counter((kind, size) for first, _, kind, size in copies if first >= end)
    # The projection packages weights, vector, partials and scalar state.
    # Allow padding and state slots while requiring one copy of the complete
    # projection before the first launch.
    projection_minimum = rows * (64 + 32) * 4 + 64 * 4
    projection = [(kind, size) for kind, size in before if size >= projection_minimum]
    if len(projection) != 1 or projection[0][0] != 1:
        raise ValueError(f"expected one initial projection upload, saw {before}")
    readback = (2, rows * 32 * 4)
    expected = Counter({projection[0]: 1, (1, 8): ROUNDS + 1, readback: 1})
    if transfers != expected or after != {readback: 1}:
        raise ValueError(f"unexpected complete transfer census: {transfers}, after={after}")
    return statistics.median(last - first for first, last in kernels[1:]) / 1e6


def run_case(compiler, output, rows, rounds):
    directory = output / f"{rows}-rows-{rounds}-rounds"
    directory.mkdir()
    for template in ("resident.abv", "host.bv"):
        content = (FIXTURES / f"{template}.in").read_text()
        content = content.replace("@ITEMS@", str(rows * 32))
        content = content.replace("@WEIGHTS@", str(rows * 64))
        (directory / template).write_text(content.replace("@ROUNDS@", str(rounds)))
    env = {**os.environ, "BRIEV_ACCEL_DEVICE": "cuda", "BRIEV_HOME": str(ROOT)}
    subprocess.run([compiler, "build", directory / "host.bv", "--out", directory], env=env, check=True)
    wall_ns = int(subprocess.check_output([directory / "host"], env=env, text=True))
    if wall_ns <= 0:
        raise ValueError(f"expected a positive elapsed time, saw {wall_ns}")
    profile = directory / "trace"
    subprocess.run(
        [
            "nsys", "profile", "--trace=cuda", "--cuda-graph-trace=node",
            "--sample=none", "--cpuctxsw=none", "--export=sqlite",
            "--output", profile, directory / "host",
        ],
        env=env,
        check=True,
    )
    return profile.with_suffix(".sqlite"), wall_ns / (rounds * 1e6)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=ROOT / "target/debug/brievc")
    parser.add_argument("--out", type=Path, required=True, help="new directory for trace evidence")
    args = parser.parse_args()
    compiler, output = args.compiler.resolve(), args.out.resolve()
    output.mkdir()
    for rows in (40_000, 80_000):
        trace, wall_ms = run_case(compiler, output, rows, ROUNDS)
        gpu_ms = verify_trace(trace, rows)
        print(f"{rows} rows: {wall_ms:.3f} ms mean wall, {gpu_ms:.3f} ms median device", flush=True)

    trace, _ = run_case(compiler, output, 40_000, ROUNDS - 1)
    try:
        verify_trace(trace, 40_000)
    except ValueError as error:
        if str(error) != f"expected {ROUNDS + 1} completed kernels, saw {ROUNDS}":
            raise
        print(f"Negative control rejected: {error}")
    else:
        raise ValueError("the trace with one fewer launch passed")


if __name__ == "__main__":
    main()
