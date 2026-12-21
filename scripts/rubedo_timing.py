# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #

"""Calculate Rubedo timing from qualified instrumented stdout lines."""

import math
import re
from collections import namedtuple

Timing = namedtuple("Timing", ("first_step_ms", "decode_tokens_per_s"))

_TOKEN_RE = re.compile(r"tok([0-8])=([0-9]+)\Z")
_STEP_RE = re.compile(r"step_ms=([0-9]+(?:\.[0-9]+)?)\Z")
_TIMING_CONTAMINATION_RE = re.compile(
    r"step_ms|(?<![A-Za-z0-9_])tok[0-9]+=|^tok(?:[0-9]|=)"
)


def _line_without_ending(line):
    if line.endswith("\n"):
        line = line[:-1]
    if line.endswith("\r"):
        line = line[:-1]
    return line


def _source_lines(stdout_lines):
    if isinstance(stdout_lines, str):
        return stdout_lines.splitlines()
    return [_line_without_ending(line) for line in stdout_lines]


def _step_value(text, token_index):
    value = float(text)
    if not math.isfinite(value) or value <= 0.0:
        raise ValueError("tok%d step_ms must be positive and finite" % token_index)
    return value


def calculate_timing(stdout_lines):
    """Return first-step latency and decode throughput from stdout lines.

    Profile and diagnostic output from stderr belongs to a separate pass and
    must not be merged into stdout_lines.
    """
    lines = _source_lines(stdout_lines)
    steps = []
    next_token = 0
    pending_token = None

    for line in lines:
        if pending_token is not None:
            match = _STEP_RE.fullmatch(line)
            if match is None:
                raise ValueError(
                    "tok%d must be immediately followed by one step_ms=N"
                    % pending_token
                )
            steps.append(_step_value(match.group(1), pending_token))
            pending_token = None
            continue

        match = _TOKEN_RE.fullmatch(line)
        if match is not None:
            token_index = int(match.group(1))
            if token_index != next_token:
                raise ValueError(
                    "expected tok%d, found tok%d" % (next_token, token_index)
                )
            next_token += 1
            pending_token = token_index
            continue

        if _TIMING_CONTAMINATION_RE.search(line) is not None:
            raise ValueError("unexpected or malformed timing line: %r" % line)

    if pending_token is not None:
        raise ValueError(
            "tok%d must be immediately followed by one step_ms=N" % pending_token
        )
    if next_token != 9:
        raise ValueError("missing tok%d" % next_token)

    total_decode_ms = math.fsum(steps[1:])
    if not math.isfinite(total_decode_ms):
        raise ValueError("decode intervals must have a finite sum")
    return Timing(steps[0], 8000.0 / total_decode_ms)
