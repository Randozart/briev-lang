# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "measure_cargo_feedback.py"
CARGO = """#!/usr/bin/env python3
import json, os, pathlib, sys
w = pathlib.Path(os.getcwd())
main = w / 'src' / 'main.rs'
rec = {'cwd': str(w), 'rev': main.read_text().endswith('\\n\\n'),
       'analysis_edit': (w / 'src/analysis/mod.rs').read_text().endswith('\\n\\n'),
       'td': os.environ.get('CARGO_TARGET_DIR'), 'bd': os.environ.get('CARGO_BUILD_BUILD_DIR'),
       'btd': os.environ.get('CARGO_BUILD_TARGET_DIR')}
with open(os.environ['CARGO_FEEDBACK_TEST_LOG'], 'a') as f: f.write(json.dumps(rec) + '\\n')
for k in ('td', 'bd', 'btd'):
    if rec[k]: pathlib.Path(rec[k]).mkdir(parents=True, exist_ok=True)
sys.exit(int(os.environ.get('CARGO_FEEDBACK_TEST_FAIL', '0')))
"""


class TestMeasureCargoFeedback(unittest.TestCase):
    def test_success_and_failure(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo = root / "repo"
            repo.mkdir()
            subprocess.run(["git", "init", "-q"], cwd=repo, check=True)
            (repo / "src").mkdir()
            (repo / "src" / "main.rs").write_text("fn main() {}\n")
            analysis = repo / "src" / "analysis" / "mod.rs"
            analysis.parent.mkdir()
            analysis.write_text("// analysis\n")
            (repo / ".gitignore").write_text("target/\n")
            subprocess.run(["git", "add", "-A"], cwd=repo, check=True)
            subprocess.run(
                [
                    "git",
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@t",
                    "commit",
                    "-qm",
                    "i",
                ],
                cwd=repo,
                check=True,
            )
            rev = subprocess.run(
                ["git", "rev-parse", "HEAD"],
                cwd=repo,
                capture_output=True,
                text=True,
                check=True,
            ).stdout.strip()
            bindir = root / "bin"
            bindir.mkdir()
            cargo = bindir / "cargo"
            cargo.write_text(CARGO)
            cargo.chmod(0o755)
            log = root / "log"
            env = os.environ.copy()
            env.update(
                PATH=str(bindir) + os.pathsep + env.get("PATH", ""),
                CARGO_FEEDBACK_TEST_LOG=str(log),
            )

            def run(extra=None):
                e = env.copy()
                e.update(extra or {})
                return subprocess.run(
                    ["python3", str(SCRIPT)],
                    cwd=repo,
                    env=e,
                    capture_output=True,
                    text=True,
                )

            r = run()
            self.assertEqual(r.returncode, 0, r.stderr)
            out = json.loads(r.stdout)
            self.assertEqual(out["git_revision"], rev)
            recs = [json.loads(x) for x in log.read_text().splitlines()]
            self.assertEqual([x["rev"] for x in recs], [False, False, True, True])
            self.assertEqual([x["analysis_edit"] for x in recs], [False, False, False, True])
            self.assertGreaterEqual(out["analysis_module_rebuild_s"], 0)
            self.assertEqual(analysis.read_text(), "// analysis\n")
            self.assertEqual(len({x["cwd"] for x in recs}), 1)
            for x in recs:
                self.assertIn(str(repo / "target"), x["cwd"])
                for k in ("td", "bd", "btd"):
                    self.assertIn(x["cwd"], x[k])
            self.assertEqual((repo / "src" / "main.rs").read_text(), "fn main() {}\n")
            self.assertFalse(list((repo / "target").glob("cargo-feedback-*")))
            log.unlink()
            r = run({"CARGO_FEEDBACK_TEST_FAIL": "7"})
            self.assertNotEqual(r.returncode, 0)
            self.assertIn("failed (7)", r.stderr)
            self.assertFalse(list((repo / "target").glob("cargo-feedback-*")))
            self.assertEqual((repo / "src" / "main.rs").read_text(), "fn main() {}\n")


if __name__ == "__main__":
    unittest.main()
