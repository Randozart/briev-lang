#!/usr/bin/env python3
# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
"""Summarize host stream waits and GPU activity in an exported nsys database."""

import argparse
import json
import sqlite3
from contextlib import closing
from pathlib import Path

SYNC_NAME = "cuStreamSynchronize"
COPY_H2D = 1
COPY_D2H = 2
_RUNTIME_SQL = "SELECT r.start, r.end FROM CUPTI_ACTIVITY_KIND_RUNTIME AS r JOIN StringIds AS s ON s.id = r.nameId WHERE s.value = ?"
_DRIVER_SQL = "SELECT d.start, d.end FROM CUPTI_ACTIVITY_KIND_DRIVER AS d JOIN StringIds AS s ON s.id = d.nameId WHERE s.value = ?"
_KERNEL_SQL = "SELECT start, end FROM CUPTI_ACTIVITY_KIND_KERNEL"
_MEMCPY_SQL = "SELECT copyKind, bytes, start, end FROM CUPTI_ACTIVITY_KIND_MEMCPY"
_TABLE_SQL = "SELECT name FROM sqlite_master WHERE type = 'table'"


def _duration(start, end, source):
    if not isinstance(start, int) or not isinstance(end, int) or end <= start:
        raise ValueError(
            f"{source}: missing or non-positive duration start={start} end={end}"
        )
    return end - start


def _wait_rows(connection):
    found = []
    present = {row[0] for row in connection.execute(_TABLE_SQL)}
    sources = (
        ("CUPTI_ACTIVITY_KIND_RUNTIME", _RUNTIME_SQL),
        ("CUPTI_ACTIVITY_KIND_DRIVER", _DRIVER_SQL),
    )
    for source, query in sources:
        if source not in present:
            continue
        rows = list(connection.execute(query, (SYNC_NAME,)))
        if rows:
            found.append((source, rows))
    if len(found) > 1:
        raise ValueError("ambiguous cuStreamSynchronize sources")
    if not found:
        raise ValueError("no cuStreamSynchronize activity")
    return found[0]


def _busy_ns(intervals):
    """Union of validated half-open intervals on the export's common clock."""
    ordered = sorted(intervals)
    start, right = ordered[0]
    busy = right - start
    for start, end in ordered[1:]:
        busy += max(0, end - max(start, right))
        right = max(right, end)
    return busy


def _device_activity(kernels, transfers):
    # 2026-12-22: overlap is intersection of unions. Pairwise sums double
    # count concurrent streams. Preserve integer ns until conversion to ms.
    kernel_ns = _busy_ns(kernels)
    transfer_ns = _busy_ns(transfers)
    overlap_ns = kernel_ns + transfer_ns - _busy_ns(kernels + transfers)
    span_ns = max(end for _, end in transfers) - min(start for start, _ in transfers)
    return {
        "kernel_busy_ms": kernel_ns / 1e6,
        "transfer_busy_ms": transfer_ns / 1e6,
        "transfer_span_ms": span_ns / 1e6,
        "kernel_transfer_overlap_ms": overlap_ns / 1e6,
    }


def summarize_connection(connection):
    """Return a summary for an open SQLite connection to an nsys export."""
    source, waits = _wait_rows(connection)
    durations = [_duration(start, end, source) for start, end in waits]
    sync_ns, sync_max = sum(durations), max(durations)
    kernels = list(connection.execute(_KERNEL_SQL))
    if not kernels:
        raise ValueError("no GPU kernel activity")
    kernel_ns = sum(_duration(s, e, "CUPTI_ACTIVITY_KIND_KERNEL") for s, e in kernels)
    h2d_count = h2d_bytes = h2d_ns = 0
    d2h_count = d2h_bytes = d2h_ns = 0
    transfers = []
    for kind, size, start, end in connection.execute(_MEMCPY_SQL):
        if kind not in (COPY_H2D, COPY_D2H):
            continue
        duration = _duration(start, end, "CUPTI_ACTIVITY_KIND_MEMCPY")
        if not isinstance(size, int) or size <= 0:
            raise ValueError(f"CUPTI_ACTIVITY_KIND_MEMCPY: invalid byte count {size}")
        transfers.append((start, end))
        if kind == COPY_H2D:
            h2d_count, h2d_bytes, h2d_ns = (
                h2d_count + 1,
                h2d_bytes + size,
                h2d_ns + duration,
            )
        else:
            d2h_count, d2h_bytes, d2h_ns = (
                d2h_count + 1,
                d2h_bytes + size,
                d2h_ns + duration,
            )
    if not h2d_count:
        raise ValueError("missing HtoD memory copy activity")
    if not d2h_count:
        raise ValueError("missing DtoH memory copy activity")
    return {
        "cuStreamSynchronize": {
            "count": len(waits),
            "total_ms": sync_ns / 1e6,
            "max_ms": sync_max / 1e6,
        },
        **_device_activity(kernels, transfers),
        "kernel_count": len(kernels),
        "kernel_total_ms": kernel_ns / 1e6,
        "h2d": {"count": h2d_count, "bytes": h2d_bytes, "total_ms": h2d_ns / 1e6},
        "d2h": {"count": d2h_count, "bytes": d2h_bytes, "total_ms": d2h_ns / 1e6},
    }


def summarize_database(database):
    """Open a read-only nsys SQLite export and return its activity summary."""
    path = Path(database)
    uri = path.resolve().as_uri() + "?mode=ro"
    try:
        with closing(sqlite3.connect(uri, uri=True)) as connection:
            return summarize_connection(connection)
    except (OSError, sqlite3.Error, ValueError) as error:
        raise type(error)(f"{path}: {error}") from error


def format_summary(database, summary):
    sync, h2d, d2h = summary["cuStreamSynchronize"], summary["h2d"], summary["d2h"]
    return (
        f"{database}:\n"
        f"  cuStreamSynchronize: count={sync['count']} total_ms={sync['total_ms']:.6f} max_ms={sync['max_ms']:.6f}\n"
        f"  GPU kernels: count={summary['kernel_count']} total_ms={summary['kernel_total_ms']:.6f}\n"
        f"  HtoD: count={h2d['count']} bytes={h2d['bytes']} total_ms={h2d['total_ms']:.6f}\n"
        f"  DtoH: count={d2h['count']} bytes={d2h['bytes']} total_ms={d2h['total_ms']:.6f}\n"
        f"  GPU kernel busy_ms={summary['kernel_busy_ms']:.6f}\n"
        f"  Transfers: busy_ms={summary['transfer_busy_ms']:.6f} span_ms={summary['transfer_span_ms']:.6f} kernel_overlap_ms={summary['kernel_transfer_overlap_ms']:.6f}\n"
        "  host synchronization time and GPU kernel time are not additive"
    )


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--json", action="store_true", help="emit one JSON object per database"
    )
    parser.add_argument("databases", nargs="+", type=Path)
    args = parser.parse_args(argv)
    try:
        for database in args.databases:
            summary = summarize_database(database)
            if args.json:
                print(
                    json.dumps({"database": str(database), **summary}, sort_keys=True)
                )
            else:
                print(format_summary(database, summary))
    except (OSError, sqlite3.Error, ValueError) as error:
        parser.exit(1, f"{parser.prog}: {error}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
