#!/usr/bin/env python3
# ===----------------------------------------------------------------------===//
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------===//

"""Compile a Briev fixture and replay the same GPU trace with three Vulkan schedules."""

import argparse
import hashlib
import itertools
import json
import math
import os
from pathlib import Path
import re
import shlex
import statistics
import subprocess
import sys
import uuid

ROOT = Path(__file__).resolve().parents[2]
SOURCES = Path(__file__).resolve().parent
NODES = ("first", "second", "third")


def command(args, cwd, log=None, env=None, allowed=0):
    process = subprocess.run(args, cwd=cwd, env=env, capture_output=True, text=True, timeout=120)
    if log:
        log.write_text(process.stdout + process.stderr)
    if process.returncode != allowed:
        raise RuntimeError(f"{shlex.join(map(str, args))} exited {process.returncode}\n{process.stderr}")
    return process.stdout, process.stderr


def build_shader(raw):
    trimmed = raw.with_suffix(".spv.trim")
    command(["spirv-opt", "--target-env=vulkan1.3", "--trim-capabilities", raw, "-o", trimmed], ROOT)
    command(["spirv-val", "--target-env", "vulkan1.3", trimmed], ROOT)
    text, _ = command(["spirv-dis", trimmed], ROOT)
    if not re.search(r"OpExecutionMode\s+%\S+ LocalSize 256 1 1\b", text):
        raise RuntimeError("fixture's dispatch geometry changed")
    if set(re.findall(r"OpCapability (\w+)", text)) != {"Shader", "Int64"}:
        raise RuntimeError("fixture's Vulkan capability floor changed")


def build(args, build_dir):
    build_dir.mkdir(parents=True, exist_ok=True)
    source = (SOURCES / "reactor_batch.abv").read_text()
    source, replacements = re.subn(r"const N: Int = \d+;", f"const N: Int = {args.elements};", source)
    if replacements != 1:
        raise RuntimeError("fixture requires one constant work bound")
    fixture = build_dir / "reactor_batch.abv"
    fixture.write_text(source)
    command([args.compiler, "build", fixture, "--out", build_dir], ROOT, build_dir / "compile.log")
    runner = build_dir / "reactor_batch_runner.c"
    launches = re.findall(r"briev_accel_launch_resident\((\d+), state, n_(\w+)\)", runner.read_text())
    if launches != [(str(i), name) for i, name in enumerate(NODES)]:
        raise RuntimeError(f"expected three plain dispatches in fixture order, got {launches}")
    for node in NODES:
        build_shader(build_dir / f"reactor_batch_{node}.spv")
    binary = build_dir / "reactor_batch"
    command(
        shlex.split(os.environ.get("CC", "cc"))
        + ["-std=c11", "-O2", "-Wall", "-Wextra", "-Wno-unused-function", "-I", build_dir,
           SOURCES / "reactor_batch.c", build_dir / "libbriev_accel_rt.a", build_dir / "libbriev_gpu_rt.a",
           "-lvulkan", "-ldl", "-lpthread", "-lm", "-o", binary],
        ROOT, build_dir / "link.log",
    )
    return binary


def read_trial(text, count):
    rows = [tuple(map(int, line.split(","))) for line in text.splitlines() if not line.startswith("#")]
    if len(rows) != count or any(wall <= 0 for _, wall, _ in rows):
        raise RuntimeError("benchmark returned incomplete measurements")
    info = {k: int(v) for k, v in re.findall(
        r"\b(setup_ns|replay_setup_ns|first_call_ns|recordings|submissions|graph_nodes|input_bytes|output_bytes)=(-?\d+)", text)}
    if len(info) < 7:
        raise RuntimeError("benchmark did not report its timing and transfer boundaries")
    wall = sorted(wall for _, wall, _ in rows)
    info["p50_ns"] = statistics.median(wall)
    info["p95_ns"] = wall[math.ceil(0.95 * len(wall)) - 1]
    times = [span for _, _, span in rows if span >= 0]
    info["device_span_p50_ns"] = statistics.median(times) if times else None
    return info


def comparison_modes(args, device, build_dir, env):
    modes = ["vk-eager", "vk-deferred", "vk-batch", "vk-replay"]
    if not args.cuda:
        return modes

    if "vendor=10de " not in device:
        raise RuntimeError("--cuda requires the target Vulkan UUID to be an NVIDIA GPU")
    nv, _ = command(
        ["nvidia-smi", "--query-gpu=uuid,pci.bus_id,driver_version", "--format=csv,noheader"],
        build_dir, build_dir / "nvidia-smi.log",
    )
    cuda_uuid = f"GPU-{args.device}"
    if cuda_uuid not in {line.split(",")[0].strip() for line in nv.splitlines()}:
        raise RuntimeError("Vulkan UUID is absent from the CUDA device inventory")
    env["CUDA_VISIBLE_DEVICES"] = cuda_uuid
    modes.extend(("cuda", "cuda-async", "cuda-stream", "cuda-graph"))
    return modes


def measure_trial(args, binary, modes, env, trial):
    build_dir = binary.parent
    offset = trial % len(modes)
    order = modes[offset:] + modes[:offset]
    if (trial // len(modes)) % 2:
        order.reverse()
    for mode in order:
        text, _ = command([binary, mode, args.device, str(args.samples)], build_dir,
                          build_dir / f"{trial:02d}-{mode}.log", env=env)
        yield mode, read_trial(text, args.samples)


def verify_omission(args, binary, env, mode):
    _, error = command([binary, mode, args.device, "1"], binary.parent,
                       binary.parent / f"{mode}.log", env=env, allowed=3)
    if "oracle mismatch sample=0 stage=2" not in error:
        raise RuntimeError(f"omitting the producer in {mode} failed for an unexpected reason")


def run(args):
    build_dir = args.output.resolve()
    binary = build(args, build_dir)
    env = os.environ.copy()
    env.pop("BRIEV_BATCH_COHERENT_FIRST", None)
    if args.coherent_first:
        env["BRIEV_BATCH_COHERENT_FIRST"] = "1"
    env.pop("BRIEV_REACTOR_TIMESTAMPS", None)
    if args.timestamps:
        env["BRIEV_REACTOR_TIMESTAMPS"] = "1"
    devices, _ = command([binary, "--list"], build_dir, build_dir / "devices.log", env=env)
    if args.list:
        print(devices, end="")
        return
    selected = [line for line in devices.splitlines() if f"uuid={args.device} " in line]
    if len(selected) != 1:
        raise RuntimeError("select a Vulkan UUID from --list")
    modes = comparison_modes(args, selected[0], build_dir, env)
    verify_omission(args, binary, env, "vk-negative")
    if args.cuda:
        verify_omission(args, binary, env, "cuda-negative")
    results = {mode: [] for mode in modes}
    records = (measure_trial(args, binary, modes, env, turn) for turn in range(args.trials))
    for mode, sample in itertools.chain.from_iterable(records):
        results[mode].append(sample)
    write_results(args, build_dir, binary, selected[0], results)


def write_results(args, build_dir, binary, device, results):
    revision, _ = command(["git", "rev-parse", "HEAD"], ROOT)
    artifact_paths = [binary, args.compiler, build_dir / "reactor_batch.abv",
                      build_dir / "reactor_batch_runner.c", *sorted(build_dir.glob("*.spv*")),
                      SOURCES / "reactor_batch.c", SOURCES / "vulkan_reactor_batch.h",
                      SOURCES / "cuda_reactor_graph.h", ROOT / "lib/runtime/briev_dev_cuda.c", Path(__file__)]
    evidence = {
        "revision": revision.strip(), "device": device, "elements": args.elements,
        "samples_per_trial": args.samples, "coherent_first": args.coherent_first,
        "timestamps": args.timestamps, "trials": results,
        "sha256": {path.name: hashlib.sha256(path.read_bytes()).hexdigest() for path in artifact_paths},
    }
    (build_dir / "results.json").write_text(json.dumps(evidence, indent=2) + "\n")
    print(device)
    print("mode          p50 us   p95 us   device span us   setup ms   record us   first call us")
    for mode, trials in results.items():
        median = lambda key: statistics.median(t[key] for t in trials)
        span = "n/a" if trials[0]["device_span_p50_ns"] is None else f"{median('device_span_p50_ns') / 1e3:0.1f}"
        print(f"{mode:12} {median('p50_ns') / 1e3:7.1f}  {median('p95_ns') / 1e3:7.1f}"
              f"  {span:>14}  {median('setup_ns') / 1e6:9.1f}"
              f"  {median('replay_setup_ns') / 1e3:9.1f}  {median('first_call_ns') / 1e3:13.1f}")
    print(build_dir / "results.json")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    select = parser.add_mutually_exclusive_group(required=True)
    select.add_argument("--list", action="store_true", help="list Vulkan UUIDs and capabilities")
    select.add_argument("--device", type=lambda value: str(uuid.UUID(value)), help="Vulkan device UUID")
    parser.add_argument("--cuda", action="store_true", help="also measure Briev CUDA on the same NVIDIA UUID")
    parser.add_argument("--coherent-first", action="store_true",
                        help="use first coherent staging memory type as a control")
    parser.add_argument("--timestamps", action="store_true", help="add Vulkan GPU timestamp instrumentation")
    parser.add_argument("--elements", type=int, default=65536, help="even number of Float32 elements")
    parser.add_argument("--samples", type=int, default=64)
    parser.add_argument("--trials", type=int, default=10)
    parser.add_argument("--compiler", type=Path, default=ROOT / "target/release/brievc")
    parser.add_argument("--output", type=Path, default=ROOT / "target/vulkan-reactor-batch/run")
    args = parser.parse_args()
    args.compiler = args.compiler.resolve()
    if not (0 < args.elements <= 1_048_576 and 0 < args.samples <= 100000 and 0 < args.trials <= 100):
        parser.error("choose between 1 and 1,048,576 elements, 100,000 samples and 100 trials")
    if args.elements % 2:
        parser.error("choose an even element count to keep 64-bit projection fields aligned")
    try:
        run(args)
    except (RuntimeError, OSError, subprocess.TimeoutExpired) as error:
        print(error, file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
