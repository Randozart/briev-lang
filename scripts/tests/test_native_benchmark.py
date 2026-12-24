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
        result = self.run_pair(busy, busy, name="ws_frame", timed=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn(" user, ", result.stdout)
        self.assertIn(" sys, ", result.stdout)
        self.assertIn(" wall", result.stdout)
        self.assertIn("Geometry: WORK=fixed(BOUND ignored) REPS=1 CAP=1s", result.stdout)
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

    @staticmethod
    def filtered_path(root, omit):
        """A PATH equivalent that cannot resolve `omit`, for prerequisite controls."""
        bindir = root / "filtered-path"
        bindir.mkdir()
        seen = set()
        for entry in os.environ.get("PATH", "").split(os.pathsep):
            directory = Path(entry)
            if not directory.is_dir():
                continue
            for candidate in directory.iterdir():
                if candidate.name == omit or candidate.name in seen:
                    continue
                target = candidate.resolve()
                if target.is_file() and os.access(target, os.X_OK):
                    (bindir / candidate.name).symlink_to(target)
                    seen.add(candidate.name)
        return str(bindir)

    def run_harness(self, name, scripts, hide_node=False):
        """Run one correctness-mode row with scripted child programs."""
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            bench = root / "benchmarks"
            bench.mkdir()
            for file in ("build_and_bench.sh", "bench_stats.py", "compare_output.py"):
                shutil.copy(Path(__file__).resolve().parents[2] / "benchmarks" / file, bench)
            for relative, code in scripts.items():
                path_obj = root / relative
                path_obj.parent.mkdir(parents=True, exist_ok=True)
                path_obj.write_text(code)
                path_obj.chmod(0o755)
            env = dict(os.environ, BOUND="50", BENCH_REPS="1", BENCH_TIME_CAP="1")
            if hide_node:
                env["PATH"] = self.filtered_path(root, "node")
            return subprocess.run(
                ["bash", "benchmarks/build_and_bench.sh", "--correctness", name],
                cwd=root, env=env, capture_output=True, text=True, timeout=20,
            )

    def test_correctness_only_row_skips_timing_and_keeps_output_check(self):
        with tempfile.TemporaryDirectory() as counter_dir:
            calls = Path(counter_dir) / "briev_calls"
            body = f"""if [[ "$0" != *_c ]]; then echo call >>{calls}; fi
if ((BOUND > 5)); then echo ok; else echo smoke; fi"""
            result = self.run_pair(body, body, name="deep_recursion", timed=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("correctness-only", result.stdout)
            self.assertIn("║ MATCH", result.stdout)
            self.assertIn("CLASS=correctness-only", result.stdout)
            self.assertNotIn("Ratio:", result.stdout)
            self.assertNotIn("Briev-native", result.stdout)
            # Only the smoke and effective-bound checks invoke Briev; no timer.
            self.assertEqual(len(calls.read_text().splitlines()), 2)

    def test_correctness_only_mismatch_fails_without_a_ratio(self):
        body = "if ((BOUND > 5)); then echo bad; else echo ok; fi"
        reference = "if ((BOUND > 5)); then echo good; else echo ok; fi"
        result = self.run_pair(body, reference, name="series_converge", timed=True)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("║ MISMATCH", result.stdout)
        self.assertIn("correctness-only", result.stdout)
        self.assertNotIn("Ratio:", result.stdout)

    def test_bound_driven_row_reports_effective_bound(self):
        # 2026-12-24 (W1 integration): ring_buffer became BOUND-driven, so a
        # BOUND-reading row must report the effective bound, not fixed-work.
        busy = "i=0; while ((i<20000)); do ((i++)); done; echo ok"
        result = self.run_pair(busy, busy, timed=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("Geometry: BOUND=50 REPS=1 CAP=1s", result.stdout)
        self.assertNotIn("WORK=fixed", result.stdout)

    def test_fixed_work_geometry_reports_work_not_bound(self):
        busy = "i=0; while ((i<20000)); do ((i++)); done; echo ok"
        result = self.run_pair(busy, busy, name="ws_frame", timed=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("Geometry: WORK=fixed(BOUND ignored) REPS=1 CAP=1s", result.stdout)
        self.assertNotIn("Geometry: BOUND=", result.stdout)
        self.assertNotIn("CLASS=correctness-only", result.stdout)

    def test_bridge_glue_pass_uses_one_bridge_verdict_shape(self):
        result = self.run_harness("bridge_glue", {
            "benchmarks/bridge/bench_glue_cross.py": "import sys; sys.exit(0)\n",
        })
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        row = next(line for line in result.stdout.splitlines() if "║ bridge_glue" in line)
        self.assertIn("║ bridge", row)
        self.assertIn("║ PASS", row)
        self.assertNotIn("║ done", row)
        self.assertNotIn("Ratio:", result.stdout)

    def test_bridge_glue_mismatch_fails_the_row(self):
        result = self.run_harness("bridge_glue", {
            "benchmarks/bridge/bench_glue_cross.py": "import sys; sys.exit(1)\n",
        })
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        row = next(line for line in result.stdout.splitlines() if "║ bridge_glue" in line)
        self.assertIn("║ bridge", row)
        self.assertIn("║ FAIL", row)

    def test_bridge_multi_missing_node_is_unavailable_not_pass(self):
        result = self.run_harness("bridge_multi", {
            "benchmarks/multi_lang/bench_multi_lang.py": "import sys; sys.exit(0)\n",
            "benchmarks/multi_lang/bench_shell.sh": "#!/bin/bash\nexit 0\n",
            "benchmarks/multi_lang/bench_node.mjs": "process.exit(0);\n",
        }, hide_node=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("node (koffi): UNAVAILABLE", result.stdout)
        row = next(line for line in result.stdout.splitlines() if "║ bridge_multi" in line)
        self.assertIn("║ bridge", row)
        self.assertIn("║ UNAVAILABLE", row)
        self.assertNotIn("║ PASS", row)

    def test_bridge_multi_lane_unavailable_exit_77_is_reported(self):
        result = self.run_harness("bridge_multi", {
            "benchmarks/multi_lang/bench_multi_lang.py": "import sys; sys.exit(0)\n",
            "benchmarks/multi_lang/bench_shell.sh": "#!/bin/bash\nexit 0\n",
            "benchmarks/multi_lang/bench_node.mjs": "process.exit(77);\n",
        })
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("node (koffi): UNAVAILABLE", result.stdout)
        row = next(line for line in result.stdout.splitlines() if "║ bridge_multi" in line)
        self.assertIn("║ UNAVAILABLE", row)

    def test_bridge_multi_mismatch_fails_the_row(self):
        result = self.run_harness("bridge_multi", {
            "benchmarks/multi_lang/bench_multi_lang.py": "import sys; sys.exit(1)\n",
            "benchmarks/multi_lang/bench_shell.sh": "#!/bin/bash\nexit 0\n",
            "benchmarks/multi_lang/bench_node.mjs": "process.exit(0);\n",
        })
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        row = next(line for line in result.stdout.splitlines() if "║ bridge_multi" in line)
        self.assertIn("║ bridge", row)
        self.assertIn("║ FAIL", row)

    def test_bridge_glue_script_reports_missing_artifacts_as_unavailable(self):
        root = Path(__file__).resolve().parents[2]
        with tempfile.TemporaryDirectory() as folder:
            script = Path(folder) / "benchmarks/bridge/bench_glue_cross.py"
            script.parent.mkdir(parents=True)
            shutil.copy(root / "benchmarks/bridge/bench_glue_cross.py", script)
            result = subprocess.run(
                [sys.executable, str(script)], capture_output=True, text=True, timeout=10
            )
            self.assertEqual(result.returncode, 77, result.stdout + result.stderr)
            self.assertIn("UNAVAILABLE", result.stdout)

    def test_bridge_multi_scripts_exit_nonzero_on_mismatch_and_missing_artifact(self):
        root = Path(__file__).resolve().parents[2]
        with tempfile.TemporaryDirectory() as folder:
            scratch = Path(folder)
            bench = scratch / "benchmarks/multi_lang"
            bench.mkdir(parents=True)
            shutil.copy(root / "benchmarks/multi_lang/bench_multi_lang.py", bench)
            missing = subprocess.run(
                [sys.executable, str(bench / "bench_multi_lang.py")],
                capture_output=True, text=True, timeout=10,
            )
            self.assertEqual(missing.returncode, 77, missing.stdout + missing.stderr)
            self.assertIn("UNAVAILABLE", missing.stdout)

            build = scratch / "target/multi_lang"
            build.mkdir(parents=True)
            wrong = build / "wrong.c"
            wrong.write_text(
                "long long add(long long a, long long b) { return a + b + 1; }\n"
                "long long mul(long long a, long long b) { return a * b; }\n"
            )
            subprocess.run(
                ["gcc", "-shared", "-fPIC", "-o", str(build / "export_add.so"), str(wrong)],
                check=True,
            )
            shim = build / "proto_shim"
            shim.write_text("#!/bin/bash\nread _ op a b\necho 9\n")
            shim.chmod(0o755)
            mismatch = subprocess.run(
                [sys.executable, str(bench / "bench_multi_lang.py")],
                capture_output=True, text=True, timeout=10,
            )
            self.assertEqual(mismatch.returncode, 1, mismatch.stdout + mismatch.stderr)
            self.assertIn("MISMATCH", mismatch.stdout)
