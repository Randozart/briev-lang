# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
"""Measure Cargo feedback on a fresh HEAD archive.

Usage: python3 scripts/measure_cargo_feedback.py (run at git root).
Limits: offline Cargo cache required; no original files changed; inherits
RUSTC_WRAPPER and reports its basename; four builds are measured: fresh, unchanged, CLI edit, and analysis edit.
"""

import io
import json
import os
import subprocess
import tarfile
import tempfile
import time
from pathlib import Path

CMD = ["cargo", "build", "--locked", "--offline", "--timings", "--bin", "brievc"]


def git_revision():
    return subprocess.run(
        ["git", "rev-parse", "HEAD"], check=True, capture_output=True, text=True
    ).stdout.strip()


def archive_head(dest, revision):
    raw = subprocess.run(
        ["git", "archive", "--format=tar", revision],
        check=True,
        stdout=subprocess.PIPE,
    ).stdout
    with tarfile.open(fileobj=io.BytesIO(raw), mode="r:") as tar:
        tar.extractall(dest, filter="data")


def timed_build(work):
    env = os.environ.copy()
    env["CARGO_TARGET_DIR"] = env["CARGO_BUILD_TARGET_DIR"] = str(work / "target")
    env["CARGO_BUILD_BUILD_DIR"] = str(work / "build")
    start = time.perf_counter()
    proc = subprocess.run(CMD, cwd=work, env=env, capture_output=True, text=True)
    if proc.returncode != 0:
        raise SystemExit(
            "%s failed (%s): %s"
            % (" ".join(CMD), proc.returncode, proc.stderr or proc.stdout)
        )
    return round(time.perf_counter() - start, 6)


def main():
    revision = git_revision()
    target = Path("target")
    subprocess.run(
        ["git", "check-ignore", "-q", "target/cargo-feedback-probe"], check=True
    )
    target.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="cargo-feedback-", dir=target) as tmp:
        work = Path(tmp).resolve()
        archive_head(work, revision)
        fresh = timed_build(work)
        unchanged = timed_build(work)
        main_rs = work / "src" / "main.rs"
        with main_rs.open("a", encoding="utf-8") as fh:
            fh.write("\n")
        whitespace = timed_build(work)
        with (work / "src" / "analysis" / "mod.rs").open("a", encoding="utf-8") as fh:
            fh.write("\n")
        analysis_rebuild = timed_build(work)
    report = {
        "fresh_build_s": fresh,
        "unchanged_build_s": unchanged,
        "whitespace_rebuild_s": whitespace,
        "analysis_module_rebuild_s": analysis_rebuild,
        "git_revision": revision,
    }
    wrapper = os.environ.get("RUSTC_WRAPPER")
    if wrapper:
        report["rustc_wrapper"] = Path(wrapper).name
    print(json.dumps(report, sort_keys=True))


if __name__ == "__main__":
    main()
