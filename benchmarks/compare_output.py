# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
"""Compare benchmark output without collecting large streams in shell variables."""

import re
import sys
from decimal import Decimal, localcontext
from itertools import repeat, zip_longest

DECIMAL = re.compile(rb"-?[0-9]+\.[0-9]+")
EPSILON = Decimal("0.00001")


def lines(stream):
    """Match shell command substitution's treatment of trailing LF only."""
    pending = 0
    for line in stream:
        value = line.removesuffix(b"\n")
        if not value:
            pending += 1
            continue
        yield from repeat(b"", pending)
        pending = 0
        yield value


def close_decimal(a, b):
    if not (DECIMAL.fullmatch(a) and DECIMAL.fullmatch(b)):
        return False
    if a == b:
        return True
    with localcontext() as ctx:
        ctx.prec = len(a) + len(b)
        return abs(Decimal(a.decode()) - Decimal(b.decode())) < EPSILON


def compare(left, right):
    # 2026-07-03: vectorized f32 association can differ slightly. Only
    # all-decimal streams qualify, even when the nondecimal lines agree.
    # 2026-12-23: two empty streams are not equal evidence -- a crashing
    # benchmark must not satisfy correctness by printing nothing on both sides.
    exact = numeric = True
    saw_output = False
    for a, b in zip_longest(lines(left), lines(right)):
        if a is None or b is None:
            return False
        saw_output = True
        exact &= a == b
        numeric = numeric and close_decimal(a, b)
        if not (exact or numeric):
            return False
    return saw_output


if __name__ == "__main__":
    with open(sys.argv[1], "rb") as left, open(sys.argv[2], "rb") as right:
        sys.exit(0 if compare(left, right) else 2)
