# Smoke Build Metrics

Smoke tests emit one JSON file per fixture, profile, and slot when `BRIEV_BUILD_METRICS_DIR` is set.
Each file records `fixture`, `profile`, `slot`, `compile_us`, `link_us`, and `llvm_ir_blake3` from the `(compile_us, link_us)` tuple.
No metrics are written when the environment variable is unset, so metrics remain env-only.
