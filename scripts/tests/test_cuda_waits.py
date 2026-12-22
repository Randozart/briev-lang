# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
import io
import json
import sqlite3
import sys
import tempfile
import unittest
from contextlib import closing, redirect_stdout
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import cuda_waits


def make_db(
    directory,
    name="trace.sqlite",
    *,
    runtime=True,
    driver=False,
    strings=(),
    waits=(),
    driver_waits=(),
    kernels=(),
    copies=(),
):
    path = Path(directory) / name
    with closing(sqlite3.connect(path)) as con:
        con.execute(
            "CREATE TABLE StringIds (id INTEGER PRIMARY KEY, value TEXT NOT NULL)"
        )
        if runtime:
            con.execute(
                "CREATE TABLE CUPTI_ACTIVITY_KIND_RUNTIME (start INTEGER NOT NULL, end INTEGER NOT NULL, nameId INTEGER NOT NULL)"
            )
        if driver:
            con.execute(
                "CREATE TABLE CUPTI_ACTIVITY_KIND_DRIVER (start INTEGER NOT NULL, end INTEGER NOT NULL, nameId INTEGER NOT NULL)"
            )
        con.execute(
            "CREATE TABLE CUPTI_ACTIVITY_KIND_KERNEL (start INTEGER NOT NULL, end INTEGER NOT NULL)"
        )
        con.execute(
            "CREATE TABLE CUPTI_ACTIVITY_KIND_MEMCPY (start INTEGER NOT NULL, end INTEGER NOT NULL, copyKind INTEGER NOT NULL, bytes INTEGER NOT NULL)"
        )
        con.executemany("INSERT INTO StringIds VALUES (?, ?)", strings)
        if runtime:
            con.executemany(
                "INSERT INTO CUPTI_ACTIVITY_KIND_RUNTIME VALUES (?, ?, ?)", waits
            )
        if driver:
            con.executemany(
                "INSERT INTO CUPTI_ACTIVITY_KIND_DRIVER VALUES (?, ?, ?)", driver_waits
            )
        con.executemany("INSERT INTO CUPTI_ACTIVITY_KIND_KERNEL VALUES (?, ?)", kernels)
        con.executemany(
            "INSERT INTO CUPTI_ACTIVITY_KIND_MEMCPY VALUES (?, ?, ?, ?)", copies
        )
        con.commit()
    return path


class CudaWaitsTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)

    def test_runtime_schema_summarizes_overlapping_activity(self):
        path = make_db(
            self.tmp.name,
            strings=((1, "cuStreamSynchronize"), (2, "cuLaunchKernel")),
            waits=(
                (0, 2_000_000, 1),
                (3_000_000, 5_000_000, 1),
                (6_000_000, 7_000_000, 2),
            ),
            kernels=((1_000_000, 4_000_000), (4_000_000, 6_000_000)),
            copies=(
                (0, 200_000, 1, 4096),
                (100_000, 300_000, 2, 1024),
                (400_000, 400_001, 8, 99),
            ),
        )
        summary = cuda_waits.summarize_database(path)
        sync = summary["cuStreamSynchronize"]
        self.assertEqual(2, sync["count"])
        self.assertAlmostEqual(4.0, sync["total_ms"])
        self.assertAlmostEqual(2.0, sync["max_ms"])
        self.assertEqual(2, summary["kernel_count"])
        self.assertAlmostEqual(5.0, summary["kernel_total_ms"])
        self.assertEqual((1, 4096), (summary["h2d"]["count"], summary["h2d"]["bytes"]))
        self.assertAlmostEqual(0.2, summary["h2d"]["total_ms"])
        self.assertEqual((1, 1024), (summary["d2h"]["count"], summary["d2h"]["bytes"]))
        self.assertAlmostEqual(0.2, summary["d2h"]["total_ms"])

    def test_transfer_union_spans_gaps_and_nested_final_events(self):
        path = make_db(
            self.tmp.name,
            strings=((1, "cuStreamSynchronize"),),
            waits=((0, 20, 1),),
            kernels=((2, 6), (4, 8), (12, 14)),
            copies=(
                (10, 20, 1, 16),
                (0, 4, 1, 4),
                (3, 5, 2, 8),
                (11, 12, 2, 2),
                (1, 100, 8, 999),
            ),
        )
        result = cuda_waits.summarize_database(path)
        self.assertEqual(20, result["h2d"]["bytes"])
        self.assertEqual(10, result["d2h"]["bytes"])
        self.assertEqual(15 / 1e6, result["transfer_busy_ms"])
        self.assertEqual(20 / 1e6, result["transfer_span_ms"])
        self.assertEqual(8 / 1e6, result["kernel_busy_ms"])
        self.assertEqual(5 / 1e6, result["kernel_transfer_overlap_ms"])

    def test_driver_schema_is_supported(self):
        path = make_db(
            self.tmp.name,
            "driver.sqlite",
            runtime=False,
            driver=True,
            strings=((1, "cuStreamSynchronize"),),
            driver_waits=((0, 1_000, 1),),
            kernels=((0, 2_000),),
            copies=((0, 10, 1, 1), (10, 20, 2, 2)),
        )
        summary = cuda_waits.summarize_database(path)
        self.assertEqual(
            (1, 1), (summary["cuStreamSynchronize"]["count"], summary["kernel_count"])
        )
        self.assertAlmostEqual(0.001, summary["cuStreamSynchronize"]["total_ms"])
        self.assertAlmostEqual(0.002, summary["kernel_total_ms"])

    def test_rejects_ambiguous_sources_but_not_empty_secondary_schema(self):
        path = make_db(
            self.tmp.name,
            "both.sqlite",
            driver=True,
            strings=((1, "cuStreamSynchronize"),),
            waits=((0, 1, 1),),
            driver_waits=((0, 1, 1),),
            kernels=((0, 1),),
            copies=((0, 1, 1, 1), (1, 2, 2, 1)),
        )
        with self.assertRaisesRegex(ValueError, "ambiguous"):
            cuda_waits.summarize_database(path)
        path = make_db(
            self.tmp.name,
            "secondary-empty.sqlite",
            driver=True,
            strings=((1, "cuStreamSynchronize"),),
            waits=((0, 1, 1),),
            kernels=((0, 1),),
            copies=((0, 1, 1, 1), (1, 2, 2, 1)),
        )
        self.assertEqual(
            1, cuda_waits.summarize_database(path)["cuStreamSynchronize"]["count"]
        )

    def test_rejects_empty_incomplete_or_invalid_activity(self):
        base = dict(
            strings=((1, "cuStreamSynchronize"),),
            waits=((0, 1, 1),),
            kernels=((0, 1),),
            copies=((0, 1, 1, 1), (1, 2, 2, 1)),
        )
        cases = (
            ("waits", dict(base, waits=()), "no cuStreamSynchronize"),
            ("kernels", dict(base, kernels=()), "no GPU kernel"),
            ("HtoD", dict(base, copies=((1, 2, 2, 1),)), "missing HtoD"),
            ("DtoH", dict(base, copies=((0, 1, 1, 1),)), "missing DtoH"),
            ("wait-duration", dict(base, waits=((1, 1, 1),)), "RUNTIME.*duration"),
            ("kernel-duration", dict(base, kernels=((2, 1),)), "KERNEL.*duration"),
            (
                "copy-duration",
                dict(base, copies=((1, 1, 1, 1), (2, 3, 2, 1))),
                "MEMCPY.*duration",
            ),
            (
                "zero-size",
                dict(base, copies=((0, 1, 1, 0), (2, 3, 2, 1))),
                "invalid byte count",
            ),
            (
                "copy-size",
                dict(base, copies=((0, 1, 1, -1), (2, 3, 2, 1))),
                "invalid byte count",
            ),
        )
        for index, (label, kwargs, pattern) in enumerate(cases):
            with self.subTest(kind=label):
                path = make_db(self.tmp.name, f"{index}.sqlite", **kwargs)
                with self.assertRaisesRegex(ValueError, pattern):
                    cuda_waits.summarize_database(path)

    def test_cli_json_and_text_summary(self):
        path = make_db(
            self.tmp.name,
            "cli.sqlite",
            strings=((1, "cuStreamSynchronize"),),
            waits=((0, 1_000_000, 1),),
            kernels=((0, 2_000_000),),
            copies=((0, 10, 1, 64), (10, 20, 2, 8)),
        )
        output = io.StringIO()
        with redirect_stdout(output):
            self.assertEqual(0, cuda_waits.main(["--json", str(path)]))
        payload = json.loads(output.getvalue())
        self.assertEqual(
            (str(path), 1, 64),
            (payload["database"], payload["h2d"]["count"], payload["h2d"]["bytes"]),
        )
        text = cuda_waits.format_summary(path, cuda_waits.summarize_database(path))
        self.assertIn("GPU kernels: count=1", text)
        self.assertEqual(20 / 1e6, payload["transfer_busy_ms"])
        self.assertIn("busy_ms=0.000020", text)
        self.assertIn("not additive", text)


if __name__ == "__main__":
    unittest.main()
