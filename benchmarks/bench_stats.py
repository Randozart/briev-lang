# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
"""Aggregate benchmark timer samples and classify zero-resolution timings.

Each input line is the timer's `<user> <system> <wall>` output in seconds.
The ratio and winner use user CPU, preserving the existing comparison metric;
system CPU and wall time are reported as diagnostic columns. A zero user mean
on either side has no timer resolution for a ratio and is UNRESOLVED.
"""

from decimal import Decimal, InvalidOperation, ROUND_DOWN
from pathlib import Path
import sys


def parse_sample(path, line_number, line):
    fields = line.split()
    if len(fields) != 3:
        raise ValueError(f"{path}:{line_number}: expected user, system and wall columns")
    try:
        values = tuple(Decimal(field) for field in fields)
    except InvalidOperation as error:
        raise ValueError(f"{path}:{line_number}: non-numeric timer value") from error
    if any(not value.is_finite() or value < 0 for value in values):
        raise ValueError(f"{path}:{line_number}: timer values must be finite and non-negative")
    return values


def read_samples(path):
    lines = Path(path).read_text(encoding="ascii").splitlines()
    samples = [parse_sample(path, line_number, line)
               for line_number, line in enumerate(lines, 1)]
    if not samples:
        raise ValueError(f"{path}: no timer samples")
    return samples


def mean(samples, column):
    total = sum((sample[column] for sample in samples), Decimal(0))
    return total / len(samples)


def fixed(value, places):
    quantum = Decimal(1).scaleb(-places)
    return f"{value.quantize(quantum, rounding=ROUND_DOWN):.{places}f}"


def winner(briev_user, c_user, label):
    if briev_user < c_user:
        return label
    if briev_user > c_user:
        return "C"
    return "~tie"


def classify(briev, c, fields, label):
    # Classify on the reported resolution: a positive mean that still prints
    # 0.000000 has no usable timer signal for a ratio.
    if briev[0] == 0 or c[0] == 0 or fields[0] == "0.000000" or fields[3] == "0.000000":
        return "-", "-", "UNRESOLVED"
    ratio = fixed(briev[0] / c[0], 4)
    return ratio, winner(briev[0], c[0], label), "TIMED"


def summarize(briev_samples, c_samples, label):
    if len(briev_samples) != len(c_samples):
        raise ValueError("Briev and C sample counts differ")
    briev = tuple(mean(briev_samples, column) for column in range(3))
    c = tuple(mean(c_samples, column) for column in range(3))
    fields = [fixed(value, 6) for value in (*briev, *c)]
    ratio, won_by, status = classify(briev, c, fields, label)
    return "\t".join((*fields, ratio, won_by, status))


def main(argv):
    if len(argv) != 4:
        print(f"usage: {argv[0]} <briev-samples> <c-samples> <label>", file=sys.stderr)
        return 2
    try:
        briev_samples = read_samples(argv[1])
        c_samples = read_samples(argv[2])
        print(summarize(briev_samples, c_samples, argv[3]))
    except (OSError, ValueError) as error:
        print(f"bench_stats: {error}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
