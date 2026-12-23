# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
"""Run the actual benchmark driver against controlled child processes."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest


class NativeBenchmark(unittest.TestCase):
    def run_pair(self, body, reference="echo ok", name="ring_buffer", timed=False,
                 cap="1", stats_script=None):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            bench = root / "benchmarks"
            bench.mkdir()
            for file in ("build_and_bench.sh", "bench_stats.py", "compare_output.py"):
                shutil.copy(Path(__file__).resolve().parents[2] / "benchmarks" / file, bench)
            if stats_script is not None:
                (bench / "bench_stats.py").write_text(stats_script)
            for path, code in ((bench / name, body), (bench / f"{name}_c", reference)):
                if code is None:
                    continue
                path.write_text("#!/bin/bash\n" + code + "\n")
                path.chmod(0o700)
            args = ["bash", "benchmarks/build_and_bench.sh", "--correctness", name]
            if timed:
                # Supply local builders so the actual timer sees the scripted programs.
                (bench / f"{name}.bv").write_text(body)
                (bench / f"{name}_c.c").write_text(reference)
                release = root / "target/release"
                release.mkdir(parents=True)
                for tool, target, suffix in (("brievc", name, ".bv"),
                                              ("clang", f"{name}_c", ".c")):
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
            ("", "", "MISMATCH"),
            ("printf '\\n\\n'", "printf '\\n'", "MISMATCH"),
            ("echo ok", "", "MISMATCH"),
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

    def stats(self, briev, c, label="Briev"):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            left = root / "briev.samples"
            right = root / "c.samples"
            left.write_text(briev, encoding="ascii")
            right.write_text(c, encoding="ascii")
            return subprocess.run(
                [sys.executable, "-B",
                 Path(__file__).resolve().parents[2] / "benchmarks" / "bench_stats.py",
                 str(left), str(right), label],
                capture_output=True, text=True, timeout=10,
            )

    def test_stats_report_all_clocks_and_classify_zero_user_time(self):
        timed = self.stats("0.200000 0.010000 0.300000\n", "0.100000 0.020000 0.200000\n")
        self.assertEqual(timed.returncode, 0, timed.stderr)
        self.assertEqual(
            timed.stdout.strip().split("\t"),
            ["0.200000", "0.010000", "0.300000",
             "0.100000", "0.020000", "0.200000", "2.0000", "C", "TIMED"],
        )
        for briev, c in (
            ("0.000000 0.001000 0.002000\n", "0.001000 0.000000 0.002000\n"),
            ("0.001000 0.000000 0.002000\n", "0.000000 0.001000 0.002000\n"),
            ("0.000001 0 0.001\n" * 4 + "0.000000 0 0.001\n",
             "0.100000 0 0.100000\n" * 5),
        ):
            with self.subTest(briev=briev, c=c):
                zero = self.stats(briev, c)
                self.assertEqual(zero.returncode, 0, zero.stderr)
                self.assertEqual(zero.stdout.strip().split("\t")[-3:],
                                 ["-", "-", "UNRESOLVED"])

    def test_stats_reject_empty_or_mismatched_samples(self):
        for briev, c, message in (
            ("", "0.100000 0.000000 0.100000\n", "no timer samples"),
            ("0.100000 0.000000 0.100000\n",
             "0.100000 0.000000 0.100000\n0.100000 0.000000 0.100000\n",
             "sample counts differ"),
        ):
            with self.subTest(briev=briev, message=message):
                result = self.stats(briev, c)
                self.assertEqual(result.returncode, 2)
                self.assertIn(message, result.stderr)

    def test_timing_records_all_clocks_geometry_and_flags(self):
        busy = "i=0; while ((i<20000)); do ((i++)); done; echo ok"
        result = self.run_pair(busy, busy, timed=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn(" user, ", result.stdout)
        self.assertIn(" sys, ", result.stdout)
        self.assertIn(" wall", result.stdout)
        self.assertIn("Geometry: BOUND=50 REPS=1 CAP=1s", result.stdout)
        self.assertIn("Flags: Briev[optimize-budget=256, link=-O3 -flto", result.stdout)
        self.assertIn("-Wl,--gc-sections -lm]; C[-O3 -march=native", result.stdout)
        self.assertIn("-fno-fast-math -ffp-contract=off -lm]", result.stdout)
        self.assertIn(
            "Row metadata (geometry, flags, mean user/system/wall timing):",
            result.stdout,
        )

    def test_periodic_smoke_may_be_empty_but_timed_output_must_not(self):
        body = "i=0; while ((i<20000)); do ((i++)); done; if ((BOUND>5)); then echo ok; fi"
        result = self.run_pair(body, body, timed=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("║ MATCH", result.stdout)

    def test_native_only_row_has_no_c_ratio(self):
        body = "if ((BOUND>5)); then echo ok; fi"
        result = self.run_pair(body, reference="echo ok", name="queue_drain_idio", timed=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("C_REF=native-only", result.stdout)
        self.assertIn("Briev-native (no C parity)", result.stdout)
        self.assertIn("║ native", result.stdout)
        self.assertNotIn("Ratio: ", result.stdout)

    def test_zero_user_timing_is_unresolved_without_a_winner(self):
        stats = (
            "print('0.000000\\t0.001000\\t0.002000\\t0.000000\\t0.001000\\t0.002000"
            "\\t-\\t-\\tUNRESOLVED')\n"
        )
        result = self.run_pair("echo ok", timed=True, stats_script=stats)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("Ratio: unresolved", result.stdout)
        self.assertIn("║ UNRESOLVED", result.stdout)
        self.assertNotIn("Briev wins", result.stdout)
        self.assertNotIn("C wins", result.stdout)

    def test_geometry_records_effective_bound_environment_and_budget(self):
        busy = "i=0; while ((i<20000)); do ((i++)); done; echo ok"
        result = self.run_pair(busy, busy, name="nbody_newton_accel", timed=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn(
            "Geometry: BOUND=50000 ENV=[BODYCOUNT=2048] REPS=1 CAP=1s",
            result.stdout,
        )
        self.assertIn("Briev[optimize-budget=2048,", result.stdout)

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
