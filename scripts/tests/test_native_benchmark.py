# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
"""Run the actual benchmark driver against controlled child processes."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


class NativeBenchmark(unittest.TestCase):
    def run_pair(self, body, reference="echo ok", name="ring_buffer", timed=False, cap="1"):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            bench = root / "benchmarks"
            bench.mkdir()
            for file in ("build_and_bench.sh", "compare_output.py"):
                shutil.copy(Path(__file__).resolve().parents[2] / "benchmarks" / file, bench)
            for path, code in ((bench / "ring_buffer", body), (bench / "ring_buffer_c", reference)):
                if code is None:
                    continue
                path.write_text("#!/bin/bash\n" + code + "\n")
                path.chmod(0o700)
            args = ["bash", "benchmarks/build_and_bench.sh", "--correctness", name]
            if timed:
                # Supply local builders so the actual timer sees the scripted programs.
                (bench / "ring_buffer.bv").write_text(body)
                (bench / "ring_buffer_c.c").write_text(reference)
                release = root / "target/release"
                release.mkdir(parents=True)
                for tool, target, suffix in (("brievc", "ring_buffer", ".bv"),
                                              ("clang", "ring_buffer_c", ".c")):
                    command = release / tool
                    dest = "benchmarks/" + target
                    command.write_text(f"#!/bin/bash\n(echo '#!/bin/bash'; cat {dest}{suffix}) >{dest}\nchmod +x {dest}\n")
                    command.chmod(0o700)
                args.remove("--correctness")
            env = dict(os.environ, BOUND="50", BENCH_REPS="1", BENCH_TIME_CAP=cap,
                       PATH=f"{root}/target/release:{os.environ['PATH']}")
            return subprocess.run(args, cwd=root, env=env, capture_output=True, text=True, timeout=20)

    def test_validation(self):
        for body, ref, expected in [
            ("echo ok", "echo ok", "MATCH"),
            ("echo '# gpu_time: 1 ms' >&2; echo ok", "echo ok", "MATCH"),
            ("echo 1.000009", "echo 1.000000", "MATCH"),
            ("echo 1.000010", "echo 1.000000", "MISMATCH"),
            ("echo ok; echo diagnostic >&2", "echo ok", "FAIL"),
            ("echo ok", None, "FAIL"),
            ("if ((BOUND>5)); then kill -TERM $$; fi; echo ok", "echo ok", "FAIL"),
            ("echo ok", "if ((BOUND>5)); then exit 7; fi; echo ok", "FAIL"),
            ("if ((BOUND>5)); then echo bad; else echo ok; fi", "echo ok", "MISMATCH"),
            ("if ((BOUND>5)); then sleep 4; fi; echo ok", "echo ok", "FAIL"),
        ]:
            with self.subTest(body=body, ref=ref):
                result = self.run_pair(body, ref)
                self.assertEqual(result.returncode, int(expected != "MATCH"), result)
                self.assertIn(f"║ {expected}", result.stdout)

    def test_zero_disables_coreutils_timeout_and_is_rejected(self):
        for cap in ("0", "0.0"):
            with self.subTest(cap=cap):
                result = self.run_pair("echo ok", cap=cap)
                self.assertEqual(result.returncode, 1, result)
                self.assertIn("BENCH_TIME_CAP must be a positive number of seconds", result.stderr)
                self.assertNotIn("checking BOUND=", result.stdout)

    def test_no_rows(self):
        result = self.run_pair("echo ok", name="unknown_fixture")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("no benchmark selected", result.stdout)

    def test_failed_timing_never_gets_a_ratio(self):
        for count, phase in [(3, "warmup"), (4, "measurement")]:
            body = f"""echo x >>calls
if [[ $(wc -l <calls) == {count} ]]; then exit 9; fi
echo ok"""
            result = self.run_pair(body, timed=True)
            self.assertEqual(result.returncode, 1, result)
            self.assertIn(phase + " failed", result.stderr)
            self.assertIn("║ FAIL", result.stdout)
            self.assertNotIn("Ratio:", result.stdout)
