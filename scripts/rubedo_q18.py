# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #

import math
import re
import sys
from pathlib import Path

from rubedo_timing import calculate_timing

EXPECTED_DRIVER = b"[briev_accel] kernel 'iq4xs_gemv' compiled on 'cuda'"
NUMBER = re.compile(r"[-+]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][-+]?\d+)?")
TOKEN = re.compile(r"(?m)^tok([0-8])=([0-9]+)$")
SUM = re.compile(r"(?<!\S)sum=(\S*)")
SUM_BYTES = re.compile(rb"(?<!\S)sum=\S*")
_TIMING_LINE = re.compile(
    rb"(?:step_ms|chunk_ms)=[0-9]+|"
    rb"stages bpnorm=[0-9]+ bmid=[0-9]+ bpost=[0-9]+ bgu=[0-9]+ bdnpost=[0-9]+"
)


def _line_body(line: bytes) -> bytes:
    if line.endswith(b"\n"):
        line = line[:-1]
    if line.endswith(b"\r"):
        line = line[:-1]
    return line


def filter_timing(data: bytes) -> bytes:
    kept = []
    for line in data.splitlines(keepends=True):
        if _TIMING_LINE.fullmatch(_line_body(line)) is None:
            kept.append(line)
    return b"".join(kept)


def validate(data: bytes) -> None:
    text = data.decode()
    tokens = list(TOKEN.finditer(text))
    indices = [int(m.group(1)) for m in tokens]
    if indices != list(range(9)):
        raise ValueError("missing, duplicated, or misordered token markers")
    lines = text.splitlines()
    if any(line.startswith("tok") and not TOKEN.fullmatch(line) for line in lines):
        raise ValueError("malformed token row")
    if not lines or lines[-1] != "Q18_EOF":
        raise ValueError("Q18_EOF must be the last line")
    count = 0
    for line in lines:
        sums = list(SUM.finditer(line))
        if sums and line.split()[0] not in ("L0", "L3"):
            raise ValueError("sum= value outside an L0/L3 row")
        for match in sums:
            value = match.group(1)
            if NUMBER.fullmatch(value) is None or not math.isfinite(float(value)):
                raise ValueError("sum= value must be finite numeric")
            count += 1
    if count != 225:
        raise ValueError("expected 225 finite sum= values, got %d" % count)


def check(golden: bytes, cpu: bytes, mixed: bytes, driver: bytes) -> None:
    if cpu != golden:
        raise ValueError("CPU output does not match golden bytes")
    validate(cpu)
    validate(mixed)
    normalize = SUM_BYTES.sub
    if normalize(b"sum=#", mixed) != normalize(b"sum=#", cpu):
        raise ValueError("mixed output differs outside sum= values")
    if EXPECTED_DRIVER not in driver.splitlines():
        raise ValueError("required accelerator driver line is absent")


def main(argv) -> int:
    timed = "--timed" in argv
    names = [arg for arg in argv if arg != "--timed"]
    if len(names) != 4:
        print("usage: rubedo_q18.py [--timed] GOLDEN CPU MIXED DRIVER", file=sys.stderr)
        return 2
    try:
        golden, cpu, mixed, driver = [Path(name).read_bytes() for name in names]
        timing = None
        if timed:
            timing = (calculate_timing(cpu.decode()), calculate_timing(mixed.decode()))
            cpu = filter_timing(cpu)
            mixed = filter_timing(mixed)
        check(golden, cpu, mixed, driver)
    except (OSError, ValueError) as exc:
        print(str(exc), file=sys.stderr)
        return 1
    print("Q18: 9 matching tokens, 225 finite projection sums, CUDA kernel compiled")
    if timing is not None:
        print("Q18 timing CPU: first_step_ms=%s decode_tokens_per_s=%s" % timing[0])
        print("Q18 timing MIXED: first_step_ms=%s decode_tokens_per_s=%s" % timing[1])
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
