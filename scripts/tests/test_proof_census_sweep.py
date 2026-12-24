# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
"""Aggregation contract for the PE-0 proof-deficit census sweep."""
import importlib.util
from pathlib import Path
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / "proof_census_sweep.py"
spec = importlib.util.spec_from_file_location("proof_census_sweep", SCRIPT)
sweep = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sweep)


def record(kind, source, obligation, status, count=1, fact=None, defeated_term=None):
    return {
        "kind": kind,
        "source": source,
        "obligation": obligation,
        "origin": "",
        "key": "",
        "status": status,
        "fact": fact,
        "consumer": None,
        "defeated_term": defeated_term,
        "count": count,
    }


class ProofCensusSweepTests(unittest.TestCase):
    def test_aggregation_excludes_structural_and_module_summary_from_obligations(self):
        summary = sweep.aggregate_records(
            [
                record("guard_branch", "semantic", "proven guard", "consumed", 2),
                record(
                    "trap",
                    "semantic",
                    "divide guard",
                    "missing_fact",
                    3,
                    defeated_term="divisor != 0",
                ),
                record(
                    "loop_structure",
                    "semantic",
                    "accel.cpu",
                    "proven_unconsumed",
                    4,
                    fact="accel.work_item_map",
                ),
                record("dispatch", "structural", "program.dispatch", "unknown", 5),
                record("module_summary", "ir_scan", "census.complete", "unknown", 1),
            ]
        )
        self.assertEqual(summary["obligations"], 2 + 3 + 4)
        self.assertEqual(summary["sites"], 2 + 3 + 4 + 5 + 1)
        self.assertEqual(summary["complete"], 1)
        self.assertNotIn("unknown", summary["obligation_status"])
        self.assertEqual(summary["proven_unconsumed"], {"accel.work_item_map": 4})
        self.assertEqual(summary["missing_fact"], {"divisor != 0": 3})

    def test_ranks_by_count_then_name_not_insertion_order(self):
        summary = sweep.aggregate_records(
            [
                record("trap", "semantic", "a", "proven_unconsumed", 2, fact="z"),
                record("trap", "semantic", "b", "proven_unconsumed", 5, fact="a"),
                record("trap", "semantic", "c", "proven_unconsumed", 2, fact="a"),
            ]
        )
        self.assertEqual(
            sweep.top_entries(summary["proven_unconsumed"]), [("a", 7), ("z", 2)]
        )

    def test_collect_corpus_is_sorted_deduplicated_and_filters_extension(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "b.bv").write_text("", encoding="utf-8")
            (root / "a.bv").write_text("", encoding="utf-8")
            (root / "skip.txt").write_text("", encoding="utf-8")
            sub = root / "sub"
            sub.mkdir()
            (sub / "c.bv").write_text("", encoding="utf-8")
            corpus = sweep.collect_corpus([str(root), str(root / "a.bv")])
            self.assertEqual(corpus, sorted(p.resolve() for p in (root / "a.bv", root / "b.bv", sub / "c.bv")))

    def test_missing_completion_floor_fails(self):
        # aggregate_records without a census.complete marker must leave the
        # floor at 0, which main() treats as a failure (exit 2).
        summary = sweep.aggregate_records(
            [record("trap", "semantic", "t", "genuinely_needed", 1)]
        )
        self.assertEqual(summary["complete"], 0)


if __name__ == "__main__":
    unittest.main()
