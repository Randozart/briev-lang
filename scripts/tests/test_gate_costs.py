# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
"""Behavioral tests for gate manifest cost reporting."""

import contextlib
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import gate_costs


class GateCostsTest(unittest.TestCase):
    def write(self, directory, name, commands):
        path = Path(directory) / name
        path.write_text(json.dumps({"commands": commands}), encoding="utf-8")
        return path

    def test_reports_every_observation_and_repeats_inputs(self):
        with tempfile.TemporaryDirectory() as directory:
            path = self.write(directory, "manifest.json", [
                {"label": "execute solver", "seconds": 1.25},
                {"label": "list solver", "seconds": 0.5},
                {"label": "execute solver", "seconds": 2.0},
            ])
            output = io.StringIO()
            with contextlib.redirect_stdout(output):
                self.assertEqual(gate_costs.main([str(path), str(path)]), 0)
            self.assertEqual(
                output.getvalue(),
                "execute solver: 6.500s\nlist solver: 1.000s\n")

    def test_rejects_empty_and_incomplete_observations(self):
        invalid = [
            {},
            {"commands": []},
            {"commands": [{"label": "execute"}]},
            {"commands": [{"label": "execute", "seconds": True}]},
            {"commands": [{"label": "execute", "seconds": float("nan")}]},
            {"commands": [{"label": "execute", "seconds": 1, "outcome": "running"}]},
            {"commands": [{"label": "", "seconds": 1}]},
        ]
        for manifest in invalid:
            with self.subTest(manifest=manifest):
                with self.assertRaises(ValueError):
                    gate_costs.observations(manifest)


if __name__ == "__main__":
    unittest.main()
