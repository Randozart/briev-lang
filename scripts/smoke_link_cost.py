#!/usr/bin/env python3
# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #

"""Summarize smoke build metrics without assuming link or compile reuse.

The report groups actual emitted metrics by fixture, profile, and LLVM IR hash.
It reports recorded compile/link microsecond totals and upper bounds on repeated
compile/link work after excluding the cheapest operation per group. These are
measurements of recorded work and make no claim about achievable reuse or
wall-clock time.
"""

from __future__ import annotations

import argparse
import json
import re
import stat
import sys
from pathlib import Path

_HASH_RE = re.compile(r"^[0-9a-f]{64}$")
_MAX_U64 = (1 << 64) - 1


class MetricsError(Exception):
    """Raised when build metric evidence is missing or malformed."""


def positive_int(raw: str) -> int:
    try:
        value = int(raw)
    except ValueError as exc:
        raise argparse.ArgumentTypeError("must be a positive integer") from exc
    if value <= 0:
        raise argparse.ArgumentTypeError("must be a positive integer")
    return value


def _metric_paths(directory: Path) -> list[Path]:
    if not directory.exists():
        raise MetricsError(f"{directory}: metrics directory does not exist")
    if not directory.is_dir():
        raise MetricsError(f"{directory}: metrics path is not a directory")
    try:
        entries = sorted(directory.iterdir(), key=lambda path: path.name)
    except OSError as exc:
        raise MetricsError(
            f"{directory}: cannot list metrics directory: {exc}"
        ) from exc

    paths = []
    seen_objects = set()
    for entry in entries:
        if entry.suffix != ".json":
            continue
        try:
            file_stat = entry.stat()
        except OSError as exc:
            raise MetricsError(f"{entry}: cannot inspect metric file: {exc}") from exc
        if not stat.S_ISREG(file_stat.st_mode):
            raise MetricsError(f"{entry}: metric path is not a file")
        # A link to an existing observation contributes no extra build.
        object_id = (file_stat.st_dev, file_stat.st_ino)
        if object_id in seen_objects:
            continue
        seen_objects.add(object_id)
        paths.append(entry)

    if not paths:
        raise MetricsError(f"{directory}: no metric JSON files found")
    return paths


def _validate_record(raw, path: Path) -> dict:
    if not isinstance(raw, dict):
        raise MetricsError(f"{path}: metric JSON root must be an object")

    values = {}
    for field in ("fixture", "profile", "slot"):
        value = raw.get(field)
        if not isinstance(value, str) or not value.strip():
            raise MetricsError(f"{path}: {field} must be a non-empty string")
        values[field] = value

    identifier = raw.get("llvm_ir_blake3")
    if not isinstance(identifier, str) or not _HASH_RE.fullmatch(identifier):
        raise MetricsError(
            f"{path}: llvm_ir_blake3 must be 64 lowercase hex characters"
        )
    values["llvm_ir_blake3"] = identifier

    for field in ("compile_us", "link_us"):
        value = raw.get(field)
        if type(value) is not int or value < 0 or value > _MAX_U64:
            raise MetricsError(f"{path}: {field} must be a non-negative u64")
        values[field] = value

    return values


def load_metrics(directory: Path) -> list[dict]:
    records = []
    for path in _metric_paths(directory):
        try:
            with path.open("r", encoding="utf-8") as handle:
                raw = json.load(handle)
        except (OSError, UnicodeError, json.JSONDecodeError) as exc:
            raise MetricsError(f"{path}: cannot read metric JSON: {exc}") from exc
        records.append(_validate_record(raw, path))
    return records


def summarize(records: list[dict], min_records: int) -> dict:
    if type(min_records) is not int or min_records <= 0:
        raise ValueError("min_records must be a positive integer")
    if not records:
        raise MetricsError("no metric records")
    if len(records) < min_records:
        raise MetricsError(
            f"only {len(records)} metric record(s); "
            f"--min-records requires at least {min_records}"
        )

    grouped = {}
    for record in records:
        key = (
            record["fixture"],
            record["profile"],
            record["llvm_ir_blake3"],
        )
        grouped.setdefault(key, []).append(
            (record["compile_us"], record["link_us"])
        )

    groups = []
    total_compile_us = 0
    total_link_us = 0
    total_duplicates = 0
    total_repeated_compile_upper_bound = 0
    total_repeated_link_upper_bound = 0

    for fixture, profile, ir_hash in sorted(grouped):
        timings = grouped[(fixture, profile, ir_hash)]
        compile_values = [item[0] for item in timings]
        compile_us = sum(compile_values)
        link_values = [item[1] for item in timings]
        link_us = sum(link_values)
        cheapest_compile_us = min(compile_values)
        cheapest_link_us = min(link_values)
        repeated_compile_upper_bound = compile_us - cheapest_compile_us
        repeated_link_upper_bound = link_us - cheapest_link_us
        duplicate_count = len(timings) - 1

        groups.append(
            {
                "fixture": fixture,
                "profile": profile,
                "llvm_ir_blake3": ir_hash,
                "record_count": len(timings),
                "duplicate_count": duplicate_count,
                "total_compile_us": compile_us,
                "total_link_us": link_us,
                "cheapest_compile_us": cheapest_compile_us,
                "cheapest_link_us": cheapest_link_us,
                "repeated_compile_us_upper_bound": repeated_compile_upper_bound,
                "repeated_link_us_upper_bound": repeated_link_upper_bound,
            }
        )

        total_compile_us += compile_us
        total_link_us += link_us
        total_duplicates += duplicate_count
        total_repeated_compile_upper_bound += repeated_compile_upper_bound
        total_repeated_link_upper_bound += repeated_link_upper_bound

    return {
        "schema": "smoke_link_cost_v1",
        "record_count": len(records),
        "min_records": min_records,
        "duplicate_count": total_duplicates,
        "total_compile_us": total_compile_us,
        "total_link_us": total_link_us,
        "repeated_compile_us_upper_bound": total_repeated_compile_upper_bound,
        "repeated_link_us_upper_bound": total_repeated_link_upper_bound,
        "groups": groups,
    }


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(
        description=(
            "Summarize repeated smoke compile and link work from emitted "
            "build-metrics JSON files without assuming artifact reuse or "
            "claiming wall-clock savings."
        )
    )
    parser.add_argument("metrics_dir", type=Path, help="directory of metric JSON files")
    parser.add_argument(
        "--min-records",
        type=positive_int,
        default=1,
        help="minimum total metric records required (positive integer; default: 1)",
    )
    args = parser.parse_args(argv)

    try:
        records = load_metrics(args.metrics_dir)
        report = summarize(records, args.min_records)
    except MetricsError as exc:
        print(f"smoke_link_cost: error: {exc}", file=sys.stderr)
        return 1

    json.dump(report, sys.stdout, indent=2, sort_keys=True)
    sys.stdout.write("\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
