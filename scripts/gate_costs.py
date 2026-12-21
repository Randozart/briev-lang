# ===----------------------------------------------------------------------=== #
# SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
# ===----------------------------------------------------------------------=== #
"""Report actual elapsed gate costs by command operation from manifests."""

import json
import math
from pathlib import Path
import sys


def observations(manifest):
    commands = manifest.get("commands") if isinstance(manifest, dict) else None
    if not isinstance(commands, list) or not commands:
        raise ValueError("manifest has no command observations")
    observed = []
    for index, command in enumerate(commands):
        if not isinstance(command, dict):
            raise ValueError(f"command {index} is not an object")
        operation = command.get("label")
        if not isinstance(operation, str) or not operation.strip():
            raise ValueError(f"command {index} has no operation")
        if command.get("outcome") == "running":
            raise ValueError(f"command {index} is incomplete")
        elapsed = command.get("seconds")
        if (isinstance(elapsed, bool) or not isinstance(elapsed, (int, float))
                or not math.isfinite(elapsed) or elapsed < 0):
            raise ValueError(f"command {index} has no complete elapsed time")
        observed.append((operation, elapsed))
    return observed


def aggregate(paths):
    if not paths:
        raise ValueError("no manifests supplied")
    totals = {}
    for path in paths:
        manifest = json.loads(Path(path).read_text(encoding="utf-8"))
        for operation, elapsed in observations(manifest):
            totals[operation] = totals.get(operation, 0.0) + elapsed
    return totals


def main(argv=None):
    paths = sys.argv[1:] if argv is None else list(argv)
    try:
        totals = aggregate(paths)
    except (OSError, ValueError) as error:
        print(f"gate_costs: {error}", file=sys.stderr)
        return 2
    for operation, elapsed in totals.items():
        print(f"{operation}: {elapsed:.3f}s")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
