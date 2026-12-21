# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from rubedo_timing import calculate_timing


_VALID_STEPS = (123.5, 10, 20, 30, 40, 50, 60, 70, 80)


def _instrumented(steps):
    lines = []
    for index, step in enumerate(steps):
        lines.append("tok%d=%d\n" % (index, 1000 + index))
        lines.append("step_ms=%s\n" % step)
    return lines


class RubedoTimingTests(unittest.TestCase):
    def assert_rejected(self, lines):
        with self.assertRaises(ValueError):
            calculate_timing(lines)

    def test_valid_stdout_returns_first_latency_and_decode_rate(self):
        lines = (
            ["boot\n"]
            + _instrumented(_VALID_STEPS)
            + [
                "reply\n",
                "EOF\n",
                "sync_count=1640\n",
            ]
        )
        result = calculate_timing(lines)
        self.assertEqual(result.first_step_ms, 123.5)
        self.assertAlmostEqual(result.decode_tokens_per_s, 8000.0 / 360.0)
        self.assertEqual(calculate_timing("".join(lines)), result)

    def test_rejects_non_cr_lf_line_separators(self):
        lines = [line[:-1] for line in _instrumented(_VALID_STEPS)]
        stream = "\u2028".join(lines)
        self.assert_rejected(stream)
        self.assert_rejected([line + "\u2028" for line in lines])

    def test_rejects_missing_token_or_interval(self):
        missing_step = _instrumented(_VALID_STEPS)
        del missing_step[7]
        self.assert_rejected(missing_step)

        missing_token = _instrumented(_VALID_STEPS)
        del missing_token[16]
        self.assert_rejected(missing_token)

        missing_last_step = _instrumented(_VALID_STEPS)
        del missing_last_step[-1]
        self.assert_rejected(missing_last_step)

    def test_rejects_extra_or_out_of_order_tokens(self):
        extra_step = _instrumented(_VALID_STEPS)
        extra_step.append("step_ms=1\n")
        self.assert_rejected(extra_step)

        duplicate = _instrumented(_VALID_STEPS)
        duplicate.extend(["tok8=1\n", "step_ms=1\n"])
        self.assert_rejected(duplicate)

        ninth = _instrumented(_VALID_STEPS)
        ninth.extend(["tok9=1\n", "step_ms=1\n"])
        self.assert_rejected(ninth)

        swapped = _instrumented(_VALID_STEPS)
        swapped[2], swapped[4] = swapped[4], swapped[2]
        self.assert_rejected(swapped)

    def test_rejects_malformed_and_zero_intervals(self):
        malformed_token = _instrumented(_VALID_STEPS)
        malformed_token[4] = "tok2=not-a-number\n"
        self.assert_rejected(malformed_token)

        malformed_step = _instrumented(_VALID_STEPS)
        malformed_step[5] = "step_ms=nan\n"
        self.assert_rejected(malformed_step)

        zero_first = _instrumented(_VALID_STEPS)
        zero_first[1] = "step_ms=0\n"
        self.assert_rejected(zero_first)

        zero_decode = _instrumented(_VALID_STEPS)
        zero_decode[17] = "step_ms=0.0\n"
        self.assert_rejected(zero_decode)

        negative = _instrumented(_VALID_STEPS)
        negative[5] = "step_ms=-1\n"
        self.assert_rejected(negative)

    def test_rejects_timing_contamination_and_non_immediate_steps(self):
        prefixed = ["profile step_ms=1\n"] + _instrumented(_VALID_STEPS)
        self.assert_rejected(prefixed)

        interrupted = _instrumented(_VALID_STEPS)
        interrupted.insert(1, "profile sync\n")
        self.assert_rejected(interrupted)

        embedded_token = _instrumented(_VALID_STEPS) + ["reply tok4=9\n"]
        self.assert_rejected(embedded_token)

    def test_rejects_malformed_timing_controls(self):
        missing_index = _instrumented(_VALID_STEPS) + ["reply tok=9\n"]
        self.assert_rejected(missing_index)

        leading_missing_index = _instrumented(_VALID_STEPS) + [" tok=9\n"]
        self.assert_rejected(leading_missing_index)

        missing_equals = _instrumented(_VALID_STEPS) + ["reply tok4\n"]
        self.assert_rejected(missing_equals)

    def test_rejects_overflowing_decode_interval_sum(self):
        huge = "1" + "0" * 308
        lines = _instrumented((123.5,) + (huge,) * 8)
        with self.assertRaisesRegex(
            ValueError, "decode intervals must have a finite sum"
        ):
            calculate_timing(lines)

    def test_rejects_nonfinite_decode_throughput(self):
        tiny = "0." + "0" * 323 + "5"
        lines = _instrumented((123.5,) + (tiny,) * 8)
        with self.assertRaisesRegex(
            ValueError, "decode throughput must be finite"
        ):
            calculate_timing(lines)


if __name__ == "__main__":
    unittest.main()
