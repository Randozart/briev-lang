# Test scheduling

Integration sweeps can run concurrently without tying worker counts to the
number of fixtures. `tests/common/bounded.rs` provides the shared bounded,
ordered map and the environment parsing used by the two sweeps.

## Knobs

| Variable | Consumer | Default |
| --- | --- | --- |
| `BRIEV_SWEEP_JOBS` | `tests/daily_use_smoke.rs` fixture sweep | 4 |
| `BRIEV_BENCH_JOBS` | `tests/benchmark_compile.rs` compile-only sweep | 1 |

The knobs are independent. The benchmark sweep defaults to one so a normal
gate does not perform parallel LLVM compiles. Set `BRIEV_BENCH_JOBS` to a
larger value to enable compile parallelism. The smoke sweep defaults to four.

Values are trimmed and parsed as positive `usize`. Missing, empty,
non-numeric, or zero values fall back to the consumer's default. The resolved
count is capped at `std::thread::available_parallelism()` (falling back to one
when the platform cannot report it), and is always at least one. The pure
`resolve_jobs` helper implements parsing/default/cap so tests do not mutate
process environment variables.

## Execution and limitations

`ordered_map` runs at most `min(jobs, items.len())` scoped worker threads,
hands out items through an atomic counter, stores results by input index, and
returns them in input order. A panicking item is caught and returned as an
error for that slot. The test sweeps report it as `<name>: worker panicked`
while still collecting the other fixtures' results. There is no per-item
timeout or cancellation: a hung build still hangs the sweep, and every item is
allowed to finish.

The cap is per sweep invocation, not process-wide. Concurrent test binaries or
overlapping sweeps can therefore use more total workers than either knob
reports. The worker count also does not account for compiler memory use.
Choose a lower value when several processes run at once. `ordered_map` always
preserves input order and uses one mutex for result slots.
