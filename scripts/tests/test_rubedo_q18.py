# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
import contextlib
import io
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from rubedo_q18 import check, filter_timing, main

TOKS = b"".join(f"tok{i}=123\n".encode() for i in range(9))
TAIL = b"reply_begin\nParis\nreply_end\nQ18_EOF\n"
DRIVER = b"[briev_accel] kernel 'iq4xs_gemv' compiled on 'cuda'\n"


def report(sum_value=b"1.0", qkv_count=225, toks=TOKS, tail=TAIL):
    return (b"L0 qkv sum=" + sum_value + b"\n") * qkv_count + toks + tail


def timed_report(sum_value=b"1.0", step_ms=10):
    base = report(sum_value)
    instrumented = b"".join(
        line + (b"step_ms=%d\n" % step_ms if line.startswith(b"tok") else b"")
        for line in base.splitlines(keepends=True)
    )
    return (
        b"chunk_ms=2\nstages bpnorm=1 bmid=2 bpost=3 bgu=4 bdnpost=5\n" + instrumented
    )


class TestRubedoQ18(unittest.TestCase):
    def test_valid_and_different_finite_sums(self):
        check(report(), report(), report(b"2.0"), DRIVER)

    def test_invalid_reports(self):
        good = report()
        cases = [
            (good, b"", good, DRIVER),
            (good, good, report(b"nan"), DRIVER),
            (good, good, good.replace(b"tok4=123\n", b""), DRIVER),
            (
                good,
                good,
                good.replace(b"tok2=123\ntok3=123\n", b"tok3=123\ntok2=123\n"),
                DRIVER,
            ),
            (good, good, good, b""),
            (good, good, good.replace(b"Paris\n", b"London\n"), DRIVER),
            (good, good, good.replace(b"Q18_EOF\n", b""), DRIVER),
            (good, good, good[:-1], DRIVER),
            (good, good, good.replace(b"tok1=123", b"tok1=124"), DRIVER),
            (good, good, good, DRIVER.replace(b"cuda", b"vulkan")),
            (good, good, good, b"prefix " + DRIVER),
            (good, good, good.replace(b"L0 qkv sum=1.0\n", b"L0 qkv\n", 1), DRIVER),
        ]
        for i, args in enumerate(cases):
            with self.subTest(i=i):
                with self.assertRaises(ValueError):
                    check(*args)

    def test_filter_timing_is_exact_and_retains_endings(self):
        raw = (
            b"A\r\n"
            b"step_ms=12\r\n"
            b"chunk_ms=3\n"
            b"stages bpnorm=1 bmid=2 bpost=3 bgu=4 bdnpost=5\n"
            b"B\n"
            b"step_ms=1.5\n"
            b"step_ms=12 extra\n"
        )
        self.assertEqual(
            filter_timing(raw),
            b"A\r\nB\nstep_ms=1.5\nstep_ms=12 extra\n",
        )

    def test_cli_plain_and_timed_logs(self):
        with tempfile.TemporaryDirectory() as tmp:
            paths = [Path(tmp) / name for name in ("golden", "cpu", "mixed", "driver")]
            paths[0].write_bytes(report())
            paths[1].write_bytes(report())
            paths[2].write_bytes(report(b"2.0"))
            paths[3].write_bytes(DRIVER)
            out = io.StringIO()
            with (
                contextlib.redirect_stdout(out),
                contextlib.redirect_stderr(io.StringIO()),
            ):
                self.assertEqual(main([str(path) for path in paths]), 0)
            self.assertEqual(
                out.getvalue(),
                "Q18: 9 matching tokens, 225 finite projection sums, CUDA kernel compiled\n",
            )
            paths[1].write_bytes(timed_report())
            paths[2].write_bytes(timed_report(b"2.0", step_ms=20))
            with (
                contextlib.redirect_stdout(io.StringIO()),
                contextlib.redirect_stderr(io.StringIO()),
            ):
                self.assertEqual(main([str(path) for path in paths]), 1)
            out = io.StringIO()
            with (
                contextlib.redirect_stdout(out),
                contextlib.redirect_stderr(io.StringIO()),
            ):
                self.assertEqual(main(["--timed"] + [str(path) for path in paths]), 0)
            self.assertEqual(
                out.getvalue(),
                "Q18: 9 matching tokens, 225 finite projection sums, CUDA kernel compiled\n"
                "Q18 timing CPU: first_step_ms=10.0 decode_tokens_per_s=100.0\n"
                "Q18 timing MIXED: first_step_ms=20.0 decode_tokens_per_s=50.0\n",
            )

    def test_cli_timed_requires_both_and_suppresses_stdout_on_failure(self):
        with tempfile.TemporaryDirectory() as tmp:
            paths = [Path(tmp) / name for name in ("golden", "cpu", "mixed", "driver")]
            paths[0].write_bytes(report())
            paths[1].write_bytes(timed_report())
            paths[2].write_bytes(report(b"2.0"))
            paths[3].write_bytes(DRIVER)
            out = io.StringIO()
            err = io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                self.assertEqual(main(["--timed"] + [str(path) for path in paths]), 1)
            self.assertEqual(out.getvalue(), "")
            self.assertIn("immediately followed", err.getvalue())
            paths[2].write_bytes(timed_report(b"2.0"))
            paths[3].write_bytes(b"")
            out = io.StringIO()
            err = io.StringIO()
            with (
                contextlib.redirect_stdout(out),
                contextlib.redirect_stderr(err),
            ):
                self.assertEqual(main(["--timed"] + [str(path) for path in paths]), 1)
            self.assertEqual(out.getvalue(), "")
            self.assertIn("required accelerator driver line is absent", err.getvalue())


if __name__ == "__main__":
    unittest.main()
