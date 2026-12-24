# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
"""Behavioral controls for the AssemBLOCK compiler-upgrade gate."""

from __future__ import annotations

import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import verify_compiler_upgrade as gate


def write_executable(path: Path, body: str) -> None:
    path.write_text(body, encoding="utf-8")
    path.chmod(0o755)


class GateHarness:
    def __init__(self):
        self.temp = tempfile.TemporaryDirectory(prefix="compiler-upgrade-gate-test-")
        self.root = Path(self.temp.name)
        self.repo = self.root / "AssemBLOCK"
        self.bin = self.root / "bin"
        self.briev_home = self.root / "briev"
        self.evidence = self.root / "evidence"
        self.bin.mkdir()
        (self.briev_home / "lib" / "std").mkdir(parents=True)
        self.env = dict(os.environ)
        self.env["PATH"] = f"{self.bin}:{self.env['PATH']}"
        self.env.pop("NODE_PATH", None)
        self.env.pop("BRIEV_HOME", None)
        self._prepare_repo()
        self._prepare_tools()
        self.commit = subprocess.check_output(
            ["git", "-C", str(self.repo), "rev-parse", "HEAD"], text=True
        ).strip()

    def close(self):
        self.temp.cleanup()

    def _prepare_repo(self):
        self.repo.mkdir()
        subprocess.run(["git", "init", "-q"], cwd=self.repo, check=True, env=self.env)
        subprocess.run(["git", "-C", str(self.repo), "config", "user.email", "gate@example.test"], check=True)
        subprocess.run(["git", "-C", str(self.repo), "config", "user.name", "Gate Test"], check=True)
        (self.repo / "index.rbv").write_text("let ready: Bool = true;\n", encoding="utf-8")
        (self.repo / "smoke.cjs").write_text("// fixture smoke\n", encoding="utf-8")
        subprocess.run(["git", "-C", str(self.repo), "add", "index.rbv", "smoke.cjs"], check=True, env=self.env)
        subprocess.run(["git", "-C", str(self.repo), "commit", "-qm", "fixture"], check=True, env=self.env)
        # Dirty source state must stay untouched by the gate.
        (self.repo / "local-only.txt").write_text("untracked\n", encoding="utf-8")

    def _prepare_tools(self):
        write_executable(self.bin / "brievc", """#!/bin/sh
if [ "$1" = "check" ]; then
  echo "check output"
  exit "${FAKE_CHECK_RC:-0}"
fi
if [ "$1" = "build" ]; then
  out=""
  previous=""
  for arg in "$@"; do
    if [ "$previous" = "--out" ]; then out="$arg"; fi
    previous="$arg"
  done
  if [ "${FAKE_BUILD_RC:-0}" = "0" ]; then
    mkdir -p "$out"
    if [ "${FAKE_BUILD_NO_HTML:-0}" != "1" ]; then
      echo html > "$out/index.html"
    fi
  fi
  exit "${FAKE_BUILD_RC:-0}"
fi
exit 0
""")
        write_executable(self.bin / "node", """#!/bin/sh
if [ "$1" = "-e" ]; then
  if [ "${FAKE_PLAYWRIGHT_MISSING:-0}" = "1" ]; then
    echo "Cannot find module 'playwright'" >&2
    exit 1
  fi
  echo "/fake/chromium"
  exit 0
fi
if [ "$1" = "smoke.cjs" ]; then
  if [ "${FAKE_SMOKE_NO_MARKER:-0}" = "1" ]; then
    echo "smoke ran without completion marker"
    exit 0
  fi
  if [ "${FAKE_SMOKE_RC:-0}" != "0" ]; then
    echo "smoke failure"
    exit "${FAKE_SMOKE_RC}"
  fi
  echo "Passed portrait editor and shipment.bad on AArch64 and RV64"
  exit 0
fi
exit 0
""")
        for name in gate.REQUIRED_TOOLS:
            if name in ("git", "node"):
                continue
            write_executable(self.bin / name, "#!/bin/sh\nexit 0\n")

    def args(self, **overrides):
        values = {
            "brievc": str(self.bin / "brievc"),
            "assemblock_repo": str(self.repo),
            "assemblock_ref": self.commit,
            "briev_home": str(self.briev_home),
            "node_path": None,
            "evidence_dir": str(self.evidence),
            "json": False,
        }
        values.update(overrides)
        return argparse.Namespace(**values)


class CompilerUpgradeGateTests(unittest.TestCase):
    def setUp(self):
        self.harness = GateHarness()

    def tearDown(self):
        self.harness.close()

    def run_gate(self, **overrides):
        return gate.run_gate(self.harness.args(**overrides), environ=self.harness.env)

    def test_passes_with_clean_export_and_preserves_active_checkout(self):
        result = self.run_gate()
        self.assertEqual(result.status, "passed", result.message)
        self.assertEqual([step.name for step in result.steps], ["check", "build", "smoke"])
        self.assertTrue(all(step.status == "passed" for step in result.steps))
        self.assertTrue((self.harness.evidence / "logs" / "smoke.log").is_file())
        self.assertEqual(
            (self.harness.repo / "index.rbv").read_text(encoding="utf-8"),
            "let ready: Bool = true;\n",
        )
        self.assertFalse((self.harness.repo / "build").exists())
        status = subprocess.check_output(
            ["git", "-C", str(self.harness.repo), "status", "--porcelain"], text=True
        )
        self.assertEqual(status.strip(), "?? local-only.txt")

    def test_default_baseline_is_the_migrated_assemblock_commit(self):
        self.assertEqual(
            gate.DEFAULT_ASSEMBLOCK_REF,
            "2c4c7506cf56ab99f8e277ca423117a07e832aec",
        )

    def test_candidate_check_failure_is_a_failed_gate(self):
        self.harness.env["FAKE_CHECK_RC"] = "7"
        result = self.run_gate()
        self.assertEqual(result.status, "failed")
        self.assertEqual(result.phase, "check")
        self.assertIn("exit code 7", result.message)
        self.assertEqual(gate.EXIT_CODES[result.status], 1)

    def test_build_without_browser_artifact_fails(self):
        self.harness.env["FAKE_BUILD_NO_HTML"] = "1"
        result = self.run_gate()
        self.assertEqual(result.status, "failed")
        self.assertEqual(result.phase, "build")
        self.assertIn("build/index.html", result.message)

    def test_smoke_zero_exit_without_completion_marker_fails(self):
        self.harness.env["FAKE_SMOKE_NO_MARKER"] = "1"
        result = self.run_gate()
        self.assertEqual(result.status, "failed")
        self.assertEqual(result.phase, "smoke")
        self.assertIn("completion marker", result.message)

    def test_missing_playwright_is_unavailable_and_not_success(self):
        self.harness.env["FAKE_PLAYWRIGHT_MISSING"] = "1"
        result = self.run_gate()
        self.assertEqual(result.status, "unavailable")
        self.assertEqual(result.phase, "prerequisites")
        self.assertIn("Playwright", result.message)
        self.assertEqual(gate.EXIT_CODES[result.status], 2)

    def test_missing_tool_names_the_missing_prerequisite(self):
        with patch.object(
            gate,
            "find_executable",
            side_effect=lambda name, env: None if name == "qemu-aarch64" else "/bin/true",
        ):
            with self.assertRaises(gate.GateStop) as raised:
                gate.check_prerequisites(
                    self.harness.bin / "brievc",
                    self.harness.repo,
                    self.harness.briev_home,
                    "",
                    self.harness.env,
                )
        self.assertEqual(raised.exception.status, "unavailable")
        self.assertIn("qemu-aarch64", raised.exception.message)

    def test_missing_candidate_is_unavailable(self):
        result = self.run_gate(brievc=str(self.harness.root / "missing-brievc"))
        self.assertEqual(result.status, "unavailable")
        self.assertIn("candidate compiler not found", result.message)

    def test_cli_returns_zero_and_json_status_on_pass(self):
        completed = subprocess.run(
            [
                sys.executable,
                str(Path(gate.__file__)),
                "--brievc", str(self.harness.bin / "brievc"),
                "--assemblock-repo", str(self.harness.repo),
                "--assemblock-ref", self.harness.commit,
                "--briev-home", str(self.harness.briev_home),
                "--evidence-dir", str(self.harness.evidence),
                "--json",
            ],
            env=self.harness.env,
            capture_output=True,
            text=True,
            check=False,
        )
        self.assertEqual(completed.returncode, 0, completed.stdout + completed.stderr)
        self.assertIn('"status": "passed"', completed.stdout)


if __name__ == "__main__":
    unittest.main()
