#!/usr/bin/env python3
# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
"""Append one row to benchmarks/RUNS.md per gate or benchmark run.

WHY: a result is only useful if you can say *when*, *on which commit*, and *on
which tree*. `target/gate-results/<timestamp>-<hash>/manifest.json` already
carries all of it, but it lives under `target/` — deleted by `cargo clean`,
invisible in review, and unreadable across machines. This appends the index line
that survives, and links each row to its manifest.

DESIGN NOTES (each one is a way the log could lie):

- **A dirty tree is part of the answer.** A run on uncommitted changes is not a
  statement about the commit; the column says `-dirty` so nobody compares two
  rows that measured different code.
- **Append-only under an exclusive lock.** Two sessions run gates on this repo at
  the same time; without `flock` the last writer wins and a row disappears.
- **Never fail a run to protect the log.** A record that cannot be written is
  reported on stderr and the run's exit code is untouched — a benchmark harness
  that dies because a log file was read-only is worse than a missing row.
- **The row is appended, never rewritten.** Timestamped records are historical;
  editing one is how a log becomes fiction.
"""

import argparse
import datetime
from dataclasses import dataclass
import fcntl
import os
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent.parent

HEADER = """# Run register

One row per gate or benchmark run, appended automatically by
`scripts/run_record.py` (wired into `scripts/gate.py` and
`benchmarks/build_and_bench.sh`). **Never edit a row**: a timestamped record is
historical, and the numbers belong to the commit and tree named beside them.

Columns, in order: `when` (ISO-8601 local time at the END of the run), `commit`
(short hash, with a `-dirty` suffix when the worktree had uncommitted tracked
changes -- a dirty run says nothing about the commit alone), `what`
(`gate:<mode>`, `bench:<suite>`, or a caller-supplied label), `outcome`, `detail`
(counts and numbers, one line), `evidence` (the manifest or results path the row
summarises).

This is the only table in the file: anything added here must stay parseable by
`tests/run_record.rs`, so keep prose as prose.

| when | commit | what | outcome | detail | evidence |
|---|---|---|---|---|---|
"""


def git_identity(root):
    """(short hash, dirty) — never raises."""
    try:
        head = subprocess.run(
            ["git", "-C", str(root), "rev-parse", "--short", "HEAD"],
            capture_output=True,
            text=True,
            timeout=10,
        )
        commit = head.stdout.strip() if head.returncode == 0 else "unknown"
        status = subprocess.run(
            ["git", "-C", str(root), "status", "--porcelain", "--untracked-files=no"],
            capture_output=True,
            text=True,
            timeout=20,
        )
        dirty = bool(status.stdout.strip()) if status.returncode == 0 else True
        return commit, dirty
    except (OSError, subprocess.SubprocessError):
        return "unknown", True


def one_line(text):
    return " ".join(str(text).split()).replace("|", "/")


def row(entry, root):
    commit, dirty = entry.identity or git_identity(root)
    stamp = datetime.datetime.now().astimezone().isoformat(timespec="seconds")
    return "| {} | {}{} | {} | {} | {} | {} |\n".format(
        stamp,
        commit,
        "-dirty" if dirty else "",
        one_line(entry.what),
        one_line(entry.outcome),
        one_line(entry.detail),
        one_line(entry.evidence) or "-",
    )


@dataclass
class Entry:
    """One run: what ran, how it ended, and what the caller knows about it."""

    what: str
    outcome: str
    detail: str = ""
    evidence: str = ""
    identity: tuple[str, bool] | None = None  # (commit, dirty) override, for tests


def record(entry, *, path=None, root=None):
    """Append one row. Best effort: returns True on success, never raises."""
    root = Path(root or ROOT)
    target = Path(path or os.environ.get("BRIEV_RUN_RECORD_PATH") or root / "benchmarks" / "RUNS.md")
    try:
        target.parent.mkdir(parents=True, exist_ok=True)
        lock = target.with_suffix(target.suffix + ".lock")
        with open(lock, "w", encoding="utf-8") as handle:
            fcntl.flock(handle, fcntl.LOCK_EX)
            # "Fresh" means no table yet -- not merely an empty file. A seeded
            # RUNS.md (header committed, no rows) must not get a second header.
            existing = target.read_text(encoding="utf-8") if target.exists() else ""
            fresh = "| when | commit |" not in existing
            with open(target, "a", encoding="utf-8") as log:
                if fresh:
                    log.write(HEADER)
                log.write(row(entry, root))
        return True
    except OSError as error:
        print(f"run_record: could not append to {target}: {error}", file=sys.stderr)
        return False


def _check_append(path, tmp):
    """Two rows land, the header is written once, a non-repo root is dirty."""
    failures = []
    for name, outcome, detail in (("self:first", "pass", "detail a"), ("self:second", "fail", "detail b")):
        if not record(Entry(name, outcome, detail, "e", identity=("deadbee", False)), path=path, root=tmp):
            failures.append(f"record() returned False for {name} on a writable path")
    text = path.read_text(encoding="utf-8") if path.exists() else ""
    for name in ("self:first", "self:second"):
        if text.count(f"| {name} |") != 1:
            failures.append(f"{name} must appear exactly once")
    if text.count("|---|---|---|---|---|---|") != 1:
        failures.append("the table header must be written once")
    if "detail a" not in text or "detail b" not in text:
        failures.append("the detail column lost text")
    return failures


def _check_dirty(tmp):
    """A root that is not a git repo must say dirty, not claim a clean commit."""
    path = Path(tmp) / "DIRTY.md"
    record(Entry("self:dirty", "pass"), path=path, root=Path(tmp) / "not-a-repo")
    text = path.read_text(encoding="utf-8")
    return [] if "-dirty" in text else ["a non-repo root must be reported as dirty/unknown"]


def _check_pipe(tmp):
    """A pipe in the detail must not break the table."""
    path = Path(tmp) / "PIPE.md"
    record(Entry("self:pipe", "pass", "a | b"), path=path, root=Path(tmp))
    for line in path.read_text(encoding="utf-8").splitlines():
        if line.startswith("| self:pipe |") and line.count("|") != 7:
            return [f"a pipe in the detail broke the row: {line}"]
    return []


def _check_unwritable(tmp):
    """An unwritable target reports and does not raise."""
    ro = Path(tmp) / "ro"
    ro.mkdir()
    target = ro / "RUNS.md"
    ro.chmod(0o500)
    try:
        if record(Entry("self:ro", "pass"), path=target, root=Path(tmp)):
            return ["an unwritable path must report failure, not success"]
    finally:
        ro.chmod(0o700)
    return []


def self_test():
    """Prove the log is appendable, dirty-aware, pipe-safe and failure-tolerant."""
    with tempfile.TemporaryDirectory() as tmp:
        failures = []
        failures += _check_append(Path(tmp) / "RUNS.md", Path(tmp))
        failures += _check_dirty(tmp)
        failures += _check_pipe(tmp)
        failures += _check_unwritable(tmp)
    for failure in failures:
        print(f"FAIL {failure}", file=sys.stderr)
    if not failures:
        print("run_record self-test: PASS")
    return 1 if failures else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--what")
    parser.add_argument("--outcome")
    parser.add_argument("--detail", default="")
    parser.add_argument("--evidence", default="")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    if not args.what or not args.outcome:
        parser.error("--what and --outcome are required (or --self-test)")
    entry = Entry(args.what, args.outcome, args.detail, args.evidence)
    return 0 if record(entry) else 1


if __name__ == "__main__":
    sys.exit(main())
