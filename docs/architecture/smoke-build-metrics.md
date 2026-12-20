# Smoke Build Metrics

Smoke tests emit one JSON file per fixture, profile, and slot when `BRIEV_BUILD_METRICS_DIR` is set.
Each file records `fixture`, `profile`, `slot`, `compile_us`, `link_us`, and `llvm_ir_blake3` from the `(compile_us, link_us)` tuple.
No metrics are written when the environment variable is unset, so metrics remain env-only.

## Estimating repeated link work

Use a fresh directory for each run. After collecting a complete run, pass its
directory and expected record floor to `python3 scripts/smoke_link_cost.py
"$BRIEV_BUILD_METRICS_DIR" --min-records 222`. Adjust the floor to the
independently verified selection. The report rejects missing or malformed
metrics. It cannot detect two copies of the same input record.

The 20 December sample contained 222 records and 46 excess occurrences
grouped by fixture, profile and IR hash. Retaining the cheapest link per group
leaves at most 116.476457 seconds of repeated link work out of 390.252374
accumulated link seconds. Compilation accounted for 1654.722001 seconds.
Parallel durations overlap. These sums cannot predict elapsed savings.
A matching tuple does not establish that the linker inputs, flags, target,
runtime or environment agree. Never use this grouping as a cache key.
