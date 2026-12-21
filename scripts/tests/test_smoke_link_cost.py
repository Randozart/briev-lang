# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #

import argparse
import io
import json
import os
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import smoke_link_cost

_HASH = "a" * 64


def _metric(**overrides):
    record = {
        "fixture": "fixture-a",
        "profile": "harness",
        "slot": "slot-1",
        "compile_us": 1,
        "link_us": 1,
        "llvm_ir_blake3": _HASH,
    }
    record.update(overrides)
    return record


def _write_metric(directory, name, record):
    (directory / name).write_text(json.dumps(record), encoding="utf-8")


class SmokeLinkCostTests(unittest.TestCase):
    def test_hardlinked_metric_file_counted_once(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write_metric(root, "01.json", _metric())
            os.link(root / "01.json", root / "02.json")

            records = smoke_link_cost.load_metrics(root)

        self.assertEqual(len(records), 1)

    def test_symlinked_metric_file_counted_once(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write_metric(root, "01.json", _metric())
            try:
                (root / "02.json").symlink_to("01.json")
            except OSError as exc:
                self.skipTest(f"cannot create symlink: {exc}")

            records = smoke_link_cost.load_metrics(root)

        self.assertEqual(len(records), 1)

    def test_distinct_repeated_metric_files_are_kept(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            record = _metric()
            _write_metric(root, "01.json", record)
            _write_metric(root, "02.json", record)

            records = smoke_link_cost.load_metrics(root)
            report = smoke_link_cost.summarize(records, min_records=2)

        self.assertEqual(len(records), 2)
        self.assertEqual(report["record_count"], 2)

    def test_groups_by_fixture_profile_and_ir_hash(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write_metric(
                root,
                "01.json",
                _metric(
                    fixture="a",
                    profile="harness",
                    slot="slot-1",
                    compile_us=10,
                    link_us=100,
                ),
            )
            _write_metric(
                root,
                "02.json",
                _metric(
                    fixture="a",
                    profile="harness",
                    slot="slot-2",
                    compile_us=20,
                    link_us=40,
                ),
            )
            _write_metric(
                root,
                "03.json",
                _metric(
                    fixture="a",
                    profile="harness",
                    slot="slot-3",
                    compile_us=30,
                    link_us=70,
                ),
            )
            _write_metric(
                root,
                "04.json",
                _metric(
                    fixture="a",
                    profile="asan",
                    compile_us=5,
                    link_us=50,
                ),
            )
            _write_metric(
                root,
                "05.json",
                _metric(
                    fixture="b",
                    profile="harness",
                    compile_us=7,
                    link_us=8,
                ),
            )

            records = smoke_link_cost.load_metrics(root)
            report = smoke_link_cost.summarize(records, min_records=5)

        self.assertEqual(report["schema"], "smoke_link_cost_v1")
        self.assertEqual(report["record_count"], 5)
        self.assertEqual(report["duplicate_count"], 2)
        self.assertEqual(report["total_compile_us"], 72)
        self.assertEqual(report["total_link_us"], 268)
        self.assertEqual(report["repeated_compile_us_upper_bound"], 50)
        self.assertEqual(report["repeated_link_us_upper_bound"], 170)

        groups = {
            (group["fixture"], group["profile"], group["llvm_ir_blake3"]): group
            for group in report["groups"]
        }
        self.assertEqual(len(groups), 3)

        repeated = groups[("a", "harness", _HASH)]
        self.assertEqual(repeated["record_count"], 3)
        self.assertEqual(repeated["duplicate_count"], 2)
        self.assertEqual(repeated["total_compile_us"], 60)
        self.assertEqual(repeated["total_link_us"], 210)
        self.assertEqual(repeated["cheapest_compile_us"], 10)
        self.assertEqual(repeated["cheapest_link_us"], 40)
        self.assertEqual(repeated["repeated_compile_us_upper_bound"], 50)
        self.assertEqual(repeated["repeated_link_us_upper_bound"], 170)

        self.assertEqual(groups[("a", "asan", _HASH)]["duplicate_count"], 0)
        self.assertEqual(groups[("a", "asan", _HASH)]["repeated_compile_us_upper_bound"], 0)
        self.assertEqual(groups[("a", "asan", _HASH)]["repeated_link_us_upper_bound"], 0)
        self.assertEqual(groups[("b", "harness", _HASH)]["duplicate_count"], 0)
        self.assertEqual(groups[("b", "harness", _HASH)]["repeated_compile_us_upper_bound"], 0)
        self.assertEqual(groups[("b", "harness", _HASH)]["repeated_link_us_upper_bound"], 0)

    def test_non_overlapping_records_do_not_accrue_duplicate_work(self):
        records = [
            _metric(
                fixture="a",
                profile="harness",
                slot="slot-1",
                compile_us=5,
                link_us=10,
            ),
            _metric(
                fixture="a",
                profile="harness",
                slot="slot-2",
                compile_us=7,
                link_us=20,
                llvm_ir_blake3="b" * 64,
            ),
        ]

        report = smoke_link_cost.summarize(records, min_records=2)

        self.assertEqual(report["duplicate_count"], 0)
        self.assertEqual(report["repeated_compile_us_upper_bound"], 0)
        self.assertEqual(report["repeated_link_us_upper_bound"], 0)

    def test_fails_closed_on_missing_and_empty_directories(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "ignored.tmp").write_text("not metrics", encoding="utf-8")
            with self.assertRaisesRegex(
                smoke_link_cost.MetricsError, "no metric JSON files"
            ):
                smoke_link_cost.load_metrics(root)

            missing = root / "missing"
            with self.assertRaisesRegex(
                smoke_link_cost.MetricsError, "does not exist"
            ):
                smoke_link_cost.load_metrics(missing)

            out = io.StringIO()
            err = io.StringIO()
            with redirect_stdout(out), redirect_stderr(err):
                result = smoke_link_cost.main([str(missing)])
            self.assertEqual(result, 1)
            self.assertEqual(out.getvalue(), "")
            self.assertIn("does not exist", err.getvalue())

    def test_rejects_malformed_metric_files(self):
        missing_field = _metric()
        del missing_field["link_us"]

        cases = [
            ("{", "cannot read metric JSON"),
            (json.dumps([]), "metric JSON root must be an object"),
            (json.dumps(missing_field), "link_us"),
            (json.dumps(_metric(compile_us=True)), "compile_us"),
            (json.dumps(_metric(llvm_ir_blake3="not-a-hash")), "llvm_ir_blake3"),
        ]

        for payload, expected in cases:
            with self.subTest(expected=expected):
                with tempfile.TemporaryDirectory() as tmp:
                    root = Path(tmp)
                    (root / "metric.json").write_text(payload, encoding="utf-8")
                    with self.assertRaisesRegex(
                        smoke_link_cost.MetricsError, expected
                    ):
                        smoke_link_cost.load_metrics(root)

    def test_min_records_and_cli_output(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _write_metric(
                root,
                "01.json",
                _metric(slot="slot-1", compile_us=2, link_us=10),
            )
            _write_metric(
                root,
                "02.json",
                _metric(slot="slot-2", compile_us=4, link_us=30),
            )

            out = io.StringIO()
            err = io.StringIO()
            with redirect_stdout(out), redirect_stderr(err):
                result = smoke_link_cost.main([str(root)])
            self.assertEqual(result, 0)
            report = json.loads(out.getvalue())
            self.assertEqual(report["record_count"], 2)
            self.assertEqual(report["duplicate_count"], 1)
            self.assertEqual(report["total_compile_us"], 6)
            self.assertEqual(report["total_link_us"], 40)
            self.assertEqual(report["repeated_compile_us_upper_bound"], 4)
            self.assertEqual(report["repeated_link_us_upper_bound"], 30)

            out = io.StringIO()
            err = io.StringIO()
            with redirect_stdout(out), redirect_stderr(err):
                result = smoke_link_cost.main(
                    [str(root), "--min-records", "3"]
                )
            self.assertEqual(result, 1)
            self.assertEqual(out.getvalue(), "")
            self.assertIn("requires at least 3", err.getvalue())

            with redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit) as raised:
                    smoke_link_cost.main([str(root), "--min-records", "0"])
            self.assertEqual(raised.exception.code, 2)

    def test_min_records_type_requires_positive_integer(self):
        self.assertEqual(smoke_link_cost.positive_int("4"), 4)
        for raw in ("0", "-1", "abc", "1.5"):
            with self.subTest(raw=raw):
                with self.assertRaises(argparse.ArgumentTypeError):
                    smoke_link_cost.positive_int(raw)


if __name__ == "__main__":
    unittest.main()
