#!/usr/bin/env python3
# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
"""Tier-1 test selection: every suite the quick gate does NOT run.

WHY THIS EXISTS (2026-12-13): `gate_selection.py` names 49 suites; `tests/` holds
180. The other 131 were run by nothing — no per-commit gate, no CI job — and that
is where every "pre-existing failure nobody noticed" of this week lived
(`interpreter_callable_txn`, `ch06_string`, `list_int_each_wasm`, and six suites
whose scratch paths only collided under concurrency). A suite nobody runs is not a
test, and it decays silently.

This script computes the complement from the two sources of truth rather than
keeping a third list: `QUICK_INTEGRATIONS` (script source) and the test binaries
present on disk. `tests/gate_census.rs` asserts the two agree, so the selection
cannot drift from what is actually compiled.

    scripts/gate_tiers.py --list            # one suite name per line (T1)
    scripts/gate_tiers.py --tier 1 --run    # run them all via cargo nextest
"""

import argparse
import os
import pathlib
import re
import subprocess
import sys

from gate_evidence import stop_group

ROOT = pathlib.Path(__file__).resolve().parent.parent
SELECTION = ROOT / "scripts" / "gate_selection.py"


def quick_suites() -> set:
    """Every `--test` suite the per-commit gate selects."""
    text = SELECTION.read_text()
    start = text.index("QUICK_INTEGRATIONS = (")
    # Comments inside the tuple contain parentheses; the terminator is a `)` that
    # starts a line.
    end = text.index("\n)", start)
    # Comment lines inside the tuple are prose, and prose contains quoted words
    # ("Exit" is one). Only the entries themselves are names.
    entries = "\n".join(
        line for line in text[start:end].splitlines() if not line.strip().startswith("#")
    )
    return set(re.findall(r'"([A-Za-z0-9_]+)"', entries))


def all_suites() -> set:
    """Every integration-test binary the package actually has."""
    return {p.stem for p in (ROOT / "tests").glob("*.rs")}


def tier1_suites() -> list:
    return sorted(all_suites() - quick_suites())


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--list", action="store_true", help="print the T1 suite names")
    ap.add_argument("--tier", type=int, default=1)
    ap.add_argument("--run", action="store_true", help="run the T1 selection")
    args = ap.parse_args()

    if args.tier != 1:
        print(
            f"gate_tiers: only tier 1 is defined (asked for {args.tier})",
            file=sys.stderr,
        )
        return 2

    suites = tier1_suites()
    if args.list or not args.run:
        print("\n".join(suites))
        return 0

    if not suites:
        print(
            "gate_tiers: T1 selection is empty — refusing to report success",
            file=sys.stderr,
        )
        return 1

    try:
        timeout = int(os.environ.get("GATE_TIER1_TIMEOUT", "900"))
        if timeout <= 0:
            raise ValueError
    except ValueError:
        print("gate_tiers: GATE_TIER1_TIMEOUT must be a positive integer", file=sys.stderr)
        return 2

    failed = []
    timed_out = []
    for name in suites:
        cmd = [
            "cargo",
            "nextest",
            "run",
            "-p",
            "briev-compiler",
            "--test",
            name,
            "--no-fail-fast",
        ]
        print(f"--- T1: {name}", flush=True)
        child = subprocess.Popen(cmd, cwd=ROOT, start_new_session=True)
        try:
            if child.wait(timeout=timeout) != 0:
                failed.append(name)
        except subprocess.TimeoutExpired:
            # Give nextest a chance to stop tests in their own process groups.
            child.terminate()
            try:
                child.wait(timeout=5)
            except subprocess.TimeoutExpired:
                pass
            finally:
                stop_group(child)
            timed_out.append(name)
        except BaseException:
            stop_group(child)
            raise

    print(
        f"\ngate_tiers: T1 ran {len(suites)} suites, {len(failed)} red, "
        f"{len(timed_out)} timed out"
    )
    for name in failed:
        print(f"  RED: {name}")
    for name in timed_out:
        print(f"  TIMEOUT: {name}")
    record = [
        "python3",
        str(ROOT / "scripts" / "run_record.py"),
        "--what",
        "gate:tier1",
        "--outcome",
        "pass" if not failed and not timed_out else "fail",
        "--detail",
        f"suites={len(suites)} red={len(failed)} timed_out={len(timed_out)}",
    ]
    subprocess.run(record, cwd=ROOT, check=False)
    return 0 if not failed and not timed_out else 1


if __name__ == "__main__":
    sys.exit(main())
