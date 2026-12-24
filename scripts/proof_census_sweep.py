#!/usr/bin/env python3
"""PE-0 proof-deficit census sweep (read-only diagnostic instrumentation).

Runs the compiler over a list of `.bv` sources with
`BRIEV_PROOF_CENSUS=jsonl`, aggregates the emitted JSONL records by
kind/source/status, and prints counts plus the top unconsumed-proof and
missing-fact entries. It never edits source, never ranks by benchmark name,
and treats build failures/timeouts as skipped files (counted, not hidden).

Exit status: 0 when the floors are met (files inspected > 0 and at least one
module_summary record observed), 2 otherwise.
"""
from __future__ import annotations

import argparse
import concurrent.futures
import json
import os
import pathlib
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parents[1]


def collect_corpus(paths: list[str]) -> list[pathlib.Path]:
    """Expand files/directories into a sorted deduplicated list of .bv files."""
    found: dict[pathlib.Path, None] = {}
    for raw in paths:
        path = pathlib.Path(raw)
        if path.is_dir():
            for item in sorted(path.rglob("*.bv")):
                found[item.resolve()] = None
        elif path.is_file():
            found[path.resolve()] = None
    return sorted(found)


def is_obligation(record: dict) -> bool:
    return (
        record.get("kind") != "module_summary"
        and record.get("source") != "structural"
    )


def _bump(mapping: dict, key: str, count: int) -> None:
    mapping[key] = mapping.get(key, 0) + count


def aggregate_records(records: list[dict]) -> dict:
    """Aggregate census records. Deterministic: keys are sorted on output."""
    summary: dict = {
        "records": 0,
        "sites": 0,
        "obligations": 0,
        "by_source": {},
        "by_kind": {},
        "obligation_status": {},
        "proven_unconsumed": {},
        "missing_fact": {},
        "complete": 0,
        "aborted": 0,
    }
    for record in records:
        count = int(record.get("count", 0) or 0)
        summary["records"] += 1
        summary["sites"] += count
        _bump(summary["by_source"], str(record.get("source", "unknown")), count)
        _bump(summary["by_kind"], str(record.get("kind", "unknown")), count)
        obligation = is_obligation(record)
        if obligation:
            summary["obligations"] += count
            _bump(
                summary["obligation_status"],
                str(record.get("status", "unknown")),
                count,
            )
        status = record.get("status")
        if status == "proven_unconsumed":
            fact = str(record.get("fact") or "<none>")
            _bump(summary["proven_unconsumed"], fact, count)
        elif status == "missing_fact":
            term = str(record.get("defeated_term") or "<none>")
            _bump(summary["missing_fact"], term, count)
        obligation_name = record.get("obligation")
        if obligation_name == "census.complete":
            summary["complete"] += count
        elif obligation_name == "census.aborted":
            summary["aborted"] += count
    return summary


def merge_summary(total: dict, part: dict) -> None:
    for key in ("records", "sites", "obligations", "complete", "aborted"):
        total[key] = total.get(key, 0) + int(part.get(key, 0))
    for mapping_key in (
        "by_source",
        "by_kind",
        "obligation_status",
        "proven_unconsumed",
        "missing_fact",
    ):
        target = total.setdefault(mapping_key, {})
        for name, count in part.get(mapping_key, {}).items():
            target[name] = target.get(name, 0) + int(count)


def top_entries(mapping: dict, limit: int = 10) -> list[tuple[str, int]]:
    return sorted(mapping.items(), key=lambda item: (-item[1], item[0]))[:limit]


def _default_brievc() -> str:
    for candidate in ("release", "debug"):
        path = ROOT / "target" / candidate / "brievc"
        if path.is_file():
            return str(path)
    return str(ROOT / "target" / "debug" / "brievc")


def build_one(
    index: int,
    source: pathlib.Path,
    brievc: str,
    work_dir: pathlib.Path,
    stdlib: pathlib.Path,
    timeout: int,
) -> tuple[bool, list[dict], str]:
    """Compile one source with census JSONL; return (ok, records, note)."""
    slot = work_dir / f"case-{index:05d}"
    out_dir = slot / "out"
    out_dir.mkdir(parents=True, exist_ok=True)
    jsonl = slot / "census.jsonl"
    env = os.environ.copy()
    env.pop("BRIEV_PROOF_CENSUS", None)
    env.pop("BRIEV_PROOF_CENSUS_OUT", None)
    env["BRIEV_PROOF_CENSUS"] = "jsonl"
    env["BRIEV_PROOF_CENSUS_OUT"] = str(jsonl)
    try:
        proc = subprocess.run(
            [
                brievc,
                "build",
                str(source),
                "--llvm",
                "--out",
                str(out_dir),
                "--stdlib-path",
                str(stdlib),
            ],
            env=env,
            capture_output=True,
            text=True,
            timeout=timeout,
        )
    except subprocess.TimeoutExpired:
        return False, [], "timeout"
    except OSError as err:
        return False, [], f"spawn: {err}"
    records: list[dict] = []
    if jsonl.is_file():
        for line in jsonl.read_text(encoding="utf-8", errors="replace").splitlines():
            line = line.strip()
            if not line:
                continue
            try:
                value = json.loads(line)
            except json.JSONDecodeError:
                continue
            if isinstance(value, dict):
                records.append(value)
    if proc.returncode != 0:
        return False, records, "build-failed"
    return True, records, ""


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("paths", nargs="+", help=".bv files or directories")
    parser.add_argument("--brievc", default=_default_brievc())
    parser.add_argument("--stdlib", default=str(ROOT / "lib" / "std"))
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--limit", type=int, default=0)
    parser.add_argument("--timeout", type=int, default=120)
    parser.add_argument("--out", default="", help="write the aggregate JSON here")
    parser.add_argument("--work-dir", default="", help="keep per-file scratch here")
    args = parser.parse_args(argv)

    corpus = collect_corpus(args.paths)
    if args.limit > 0:
        corpus = corpus[: args.limit]
    if not corpus:
        print("PROOF_CENSUS_SWEEP error: no .bv sources found", file=sys.stderr)
        return 2
    jobs = max(1, args.jobs)
    with tempfile.TemporaryDirectory(prefix="briev-proof-census-") as temp:
        work_dir = pathlib.Path(args.work_dir) if args.work_dir else pathlib.Path(temp)
        work_dir.mkdir(parents=True, exist_ok=True)
        results: list[tuple[pathlib.Path, bool, list[dict], str]] = []
        with concurrent.futures.ThreadPoolExecutor(max_workers=jobs) as pool:
            futures = [
                pool.submit(
                    build_one,
                    index,
                    source,
                    args.brievc,
                    work_dir,
                    pathlib.Path(args.stdlib),
                    args.timeout,
                )
                for index, source in enumerate(corpus)
            ]
            for source, future in zip(corpus, futures):
                ok, records, note = future.result()
                results.append((source, ok, records, note))

    summary: dict = {
        "files_total": len(corpus),
        "files_compiled": sum(1 for _, ok, _, _ in results if ok),
        "files_failed": sum(1 for _, ok, _, _ in results if not ok),
        "records": 0,
        "sites": 0,
        "obligations": 0,
        "complete": 0,
        "aborted": 0,
        "by_source": {},
        "by_kind": {},
        "obligation_status": {},
        "proven_unconsumed": {},
        "missing_fact": {},
    }
    notes: dict[str, int] = {}
    for _, ok, records, note in results:
        if not ok:
            _bump(notes, note or "failed", 1)
        merge_summary(summary, aggregate_records(records))

    print(
        "PROOF_CENSUS_SWEEP "
        f"files={summary['files_total']} compiled={summary['files_compiled']} "
        f"failed={summary['files_failed']} records={summary['records']} "
        f"sites={summary['sites']} obligations={summary['obligations']} "
        f"complete={summary['complete']} aborted={summary['aborted']}"
    )
    status_counts = summary["obligation_status"]
    print(
        "PROOF_CENSUS_SWEEP obligation_status "
        + " ".join(
            f"{name}={status_counts.get(name, 0)}"
            for name in (
                "consumed",
                "proven_unconsumed",
                "missing_fact",
                "genuinely_needed",
                "unknown",
            )
        )
    )
    for name, count in top_entries(summary["proven_unconsumed"]):
        print(f"PROOF_CENSUS_SWEEP proven_unconsumed fact={name} count={count}")
    for name, count in top_entries(summary["missing_fact"]):
        print(f"PROOF_CENSUS_SWEEP missing_fact defeated_term={name} count={count}")
    if notes:
        print(
            "PROOF_CENSUS_SWEEP skipped "
            + " ".join(f"{name}={count}" for name, count in sorted(notes.items()))
        )

    if args.out:
        out_path = pathlib.Path(args.out)
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(
            json.dumps(summary, indent=2, sort_keys=True) + "\n", encoding="utf-8"
        )
        print(f"PROOF_CENSUS_SWEEP wrote {out_path}")
    if summary["complete"] == 0:
        print(
            "PROOF_CENSUS_SWEEP error: no completed census records (floor missed)",
            file=sys.stderr,
        )
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
