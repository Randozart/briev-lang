# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
"""CI cannot hide failed/skipped jobs or restore an incomplete/stale compiler."""

import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
from ci_summary import report


class SummaryControls(unittest.TestCase):
    def test_all_required_jobs_must_succeed(self):
        jobs = {"library": {"result": "success"}, "browser": {"result": "success"}}
        self.assertEqual(report(json.dumps(jobs))["outcome"], "pass")
        for result in ("failure", "cancelled", "skipped"):
            jobs["library"]["result"] = result
            data = report(json.dumps(jobs))
            self.assertEqual(data["outcome"], "fail")
            self.assertEqual(data["jobs"]["browser"], "success")
            self.assertEqual(data["jobs"]["library"], result)

    def test_empty_missing_malformed_and_duplicate_results_fail(self):
        for text in ("", "{}", "[]", "null", "not JSON", '{"job": {}}',
                     '{"job": {"result": "unknown"}}', '{"job": "success"}',
                     '{"job":{"result":"failure","result":"success"}}',
                     '{"job":{"result":"failure"},"job":{"result":"success"}}'):
            with self.subTest(text=text):
                self.assertEqual(report(text)["outcome"], "fail")

    def test_cli_retains_failure_and_success_evidence(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary)
            for result in ("success", "failure", "skipped"):
                out = root / result
                env = dict(os.environ, NEEDS_JSON=json.dumps({"required": {"result": result}}),
                           GITHUB_STEP_SUMMARY=str(root / "summary.md"), GITHUB_SHA="fixture-revision")
                child = subprocess.run([sys.executable, "-B", str(SCRIPTS / "ci_summary.py"),
                                        "--artifacts", str(out)], env=env, capture_output=True, timeout=10)
                data = json.loads((out / "required-jobs.json").read_text())
                self.assertEqual(child.returncode == 0, result == "success")
                self.assertEqual(data["jobs"], {"required": result})
                self.assertEqual(data["revision"], "fixture-revision")
            self.assertIn('"skipped"', (root / "summary.md").read_text())


class CompilerArtifactControls(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        (self.root / "scripts").mkdir()
        shutil.copy2(SCRIPTS / "ci_compiler_artifact.sh", self.root / "scripts/ci_compiler_artifact.sh")
        self.git("init", "--quiet")
        self.git("commit", "--quiet", "--allow-empty", "-m", "fixture")
        self.files = ("target/release/brievc", "target/compiler-in-briv/libbriev_accel_rt.a",
                      "target/compiler-in-briv/libbriev_gpu_rt.a")
        for name in self.files:
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b"fixture payload: " + name.encode())
        (self.root / self.files[0]).chmod(0o755)
        self.archive = self.root / "target/ci-compiler.tar.gz"

    def git(self, *args):
        subprocess.run(["git", "-c", "user.name=CI control", "-c", "user.email=ci@example.invalid",
                        "-c", "commit.gpgsign=false", *args], cwd=self.root, check=True,
                       capture_output=True, timeout=10)

    def artifact(self, operation):
        return subprocess.run(["bash", "scripts/ci_compiler_artifact.sh", operation], cwd=self.root,
                              text=True, capture_output=True, timeout=10)

    def pack(self):
        result = self.artifact("pack")
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_roundtrip_preserves_executable_and_both_runtime_archives(self):
        expected = {name: (self.root / name).read_bytes() for name in self.files}
        self.pack()
        bundle = self.archive.read_bytes()
        shutil.rmtree(self.root / "target")
        self.archive.parent.mkdir()
        self.archive.write_bytes(bundle)
        result = self.artifact("unpack")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue(os.access(self.root / self.files[0], os.X_OK))
        for name, payload in expected.items():
            self.assertEqual((self.root / name).read_bytes(), payload)

    def test_missing_runtime_archive_cannot_be_packaged(self):
        (self.root / self.files[1]).unlink()
        result = self.artifact("pack")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("missing", result.stderr)

    def test_nonexecutable_compiler_cannot_be_packaged(self):
        (self.root / self.files[0]).chmod(0o644)
        result = self.artifact("pack")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("not executable", result.stderr)

    def test_wrong_revision_cannot_be_restored(self):
        self.pack()
        self.git("commit", "--quiet", "--allow-empty", "-m", "different revision")
        result = self.artifact("unpack")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("revision differs", result.stderr)

    def test_corrupted_compiler_cannot_be_restored(self):
        self.pack()
        self.replace_member(self.files[0], b"corruption")
        result = self.artifact("unpack")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("checksum mismatch", result.stderr)

    def test_missing_checkout_revision_cannot_match_empty_artifact_revision(self):
        self.pack()
        self.replace_member("target/ci-compiler/revision", b"")
        shutil.rmtree(self.root / ".git")
        result = self.artifact("unpack")
        self.assertNotEqual(result.returncode, 0)

    def replace_member(self, name, replacement):
        output = io.BytesIO()
        with tarfile.open(self.archive, "r:gz") as source, tarfile.open(fileobj=output, mode="w:gz") as target:
            for member in source.getmembers():
                payload = replacement if member.name == name else source.extractfile(member).read()
                member.size = len(payload)
                target.addfile(member, io.BytesIO(payload))
        self.archive.write_bytes(output.getvalue())


class WorkflowControls(unittest.TestCase):
    def test_default_gates_aggregate_required_jobs(self):
        """A nested aggregate previously left the workflow with no runnable jobs."""
        workflow = (SCRIPTS.parent / ".github/workflows/ci.yml").read_text()
        jobs = workflow.split("\njobs:\n", 1)[1]
        blocks = {}
        for line in jobs.splitlines():
            if line.startswith("  ") and not line.startswith("   ") and line.endswith(":"):
                current = line.strip()[:-1]
                self.assertNotIn(current, blocks)
                blocks[current] = []
            elif line.startswith("    "):
                blocks[current].append(line.strip())
        self.assertIn("gates", blocks)
        self.assertIn("if: always()", blocks["gates"])
        needs = [line for line in blocks["gates"] if line.startswith("needs:")]
        self.assertEqual(len(needs), 1)
        required = set(blocks) - {"quarantine", "gates"}
        self.assertTrue({"compiler", "workspace", "counsel"} <= required)
        names = needs[0].split(":", 1)[1].strip().strip("[]").split(",")
        self.assertEqual({name.strip() for name in names}, required)

    def test_workspace_checks_freshness_after_local_build(self):
        for workflow, job, following in [
            ("ci.yml", "workspace", "native"),
            ("verification-nightly.yml", "ast-optout-suite", "full-opt-matrix"),
        ]:
            with self.subTest(job=job):
                text = (SCRIPTS.parent / ".github/workflows" / workflow).read_text()
                section = text.split(f"\n  {job}:\n", 1)[1].split(f"\n  {following}:", 1)[0]
                commands = [line.strip() for line in section.splitlines()
                            if not line.lstrip().startswith("#")]
                restore = commands.index("- uses: ./.github/actions/use-ci-compiler")
                build = commands.index("cargo build --release --bin brievc")
                check = commands.index("target/release/brievc freshness")
                tests = next(i for i, line in enumerate(commands)
                             if line.removeprefix("run: ").startswith("cargo nextest run --all"))
                self.assertLess(restore, build)
                self.assertLess(build, check)
                self.assertLess(check, tests)

    def test_nightly_ast_job_has_the_compiler_before_tests(self):
        """The AST opt-out suite spawns target/release/brievc (the saltpetre
        timing probes refuse a debug binary), so the job must depend on a
        compiler build and unpack its artifact before running nextest. The
        nightly went structurally red for two days (2026-11-23..25) with
        `Os { code: 2, NotFound }` because nothing produced that file —
        visible only after the run, invisible to every gate. This pin keeps
        the ordering in the file itself."""
        wf = (SCRIPTS.parent / ".github/workflows/verification-nightly.yml").read_text()
        self.assertIn("compiler:", wf, "the nightly lost its compiler build job")
        self.assertIn("needs: compiler", wf, "ast-optout-suite must depend on the compiler job")
        self.assertIn("use-ci-compiler", wf, "the job must unpack the artifact before tests")
        # Order matters: the unpack step must appear before the nextest step.
        self.assertLess(
            wf.index("use-ci-compiler"),
            wf.index("cargo nextest run --all"),
            "the compiler artifact must be restored before nextest runs",
        )


if __name__ == "__main__":
    unittest.main(verbosity=2)
