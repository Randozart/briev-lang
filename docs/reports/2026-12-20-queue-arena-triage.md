# Queue and arena triage 2026-12-20

Research only. This report records sourced evidence, plausible hypotheses and short disproof experiments. It proposes no code changes.

## Current starting point

The [December 20 baseline](../plans/2026-12-20-154259-compiler-delivery-and-accelerator-boundary.md) records 4.3348× C for queue and 10.5065× for arena. Use that revision for the first controlled experiment. Compare with [December 14](../../benchmarks/results/2026-12-14-strict-native-runtime.md), [November 30](../../benchmarks/results/2026-11-30-vulkan-reactor-batch.md) and [November 2](../../benchmarks/results/2026-11-02-best-known-runtime.md) only after matching the harness and inspecting linked work.

## Historical evidence

The 2026-12-14 strict native run at commit `2329c56b6` used the documented matching harness with bound 50,000,000, five paired samples, C flags `-O3 -march=native -ffp-contract=off` and fast math disabled. It reports `queue_drain_idio` at 0.186469s for Briev and 0.054080s for C, ratio 3.4480x, and `arena_bump` at 0.540803s for Briev and 0.058304s for C, ratio 9.2756x. Both rows are `MATCH`. The same report says the separate Memcheck reproduction still loses 152 bytes at exit and that these ratios must stay separate from the earlier fast-math baseline. Only measurements from the same harness are directly comparable.

Earlier rows are history rather than regression proof. The 2026-11-02 best-known report lists `arena_bump` at 4.34x and 6.51x and `queue_drain_idio` at 0.47x. The 2026-11-30 Vulkan report lists `queue_drain_idio` pairs 0.0007s against 0.0442s at 0.02x and 0.0006s against 0.0464s at 0.01x, plus `arena_bump` pairs 0.3113s against 0.0467s at 6.67x and 0.3140s against 0.0512s at 6.13x. All are marked `MATCH`. Those runs used different reported setups. They must be rerun in the strict harness before being treated as regressions or improvements.

Actual fixture code adds three constraints. The C arena reference defaults an unset `BOUND` to zero, while the Briev fixtures read `BOUND` through `get_env_int!`. The symmetric queue C reference defaults to 50,000,000 while its Briev counterpart has no visible default. Runs must therefore set `BOUND` explicitly. The arena C and Briev loops both check capacity before each 64 byte step and both accumulate a value just stored. The queue idiom has no C reference of its own and is checked against the counter-only symmetric reference. A matching stdout therefore does not by itself prove that queue operations were retained or leak-free.

## Plausible hypotheses

These are hypotheses, not sourced findings.

1. The C arena optimizer may remove the heap traffic being compared. The C code stores `i` and immediately reloads it into `sum`. Optimized C can forward `i`, delete the store and eliminate offset resets because no later read observes heap contents. Periodic printing keeps the sum live but need not keep the bump writes live. Supporting circumstantial evidence is that the strict arena C time 0.058304s is close to the pure counter `queue_drain_sym` C time 0.054080s. This does not prove elimination.

2. The strict queue slowdown may come from collection operations, from loop and call lowering, or from harness differences behind the older 0.0007s row. Output agreement with the counter reference cannot distinguish these causes. The 152 byte report is real for that Memcheck run, but the available excerpt does not show whether it is one-time or grows with `BOUND`.

3. Arena reset is an unlikely primary cause until measured. A 1 MiB arena with 64 byte allocations resets only after 16,384 steps and the outer capacity check exists in both sources. The Briev reset call and field-based allocator remain possible costs.

## Disproof experiments

1. Freeze the strict baseline. Rebuild the current revision and the historical control `2329c56b6` and run `bash benchmarks/build_and_bench.sh --runtime` with the documented default and five pairs. Use one compiler build, one C build and explicit `BOUND` for every process. Treat only the resulting paired ratios as actionable.

2. Inspect the arena hot loops in the strict binaries before changing code. Use disassembly and Callgrind at an explicit diagnostic bound such as `BOUND=1000000` to count instructions, stores, loads and calls per iteration. If the C loop lacks the 64 byte stride store while Briev retains it, the 9.2756x ratio is not an allocator-only comparison. If both loops retain equivalent memory traffic, continue to counters and call counts.

3. Isolate queue collection cost in the same strict build and at 50,000,000. Compare `queue_drain_idio` directly with `queue_drain_sym`, then compare both with the C reference. If idiom is close to symmetric, collection operations are not dominant. If idiom is much slower than symmetric while symmetric is close to C, focus on the queue path. Also verify that output contains only the expected periodic values and the same final exit status.

4. Repeat the queue Memcheck run at two explicit small bounds such as `BOUND=100` and `BOUND=10000`. Constant lost bytes would support one-time ownership loss. Growth with bound would support per-iteration loss and make it relevant to throughput. Do not use Memcheck timings as throughput results.

5. Probe arena before and after one arena fill using explicit bounds such as `BOUND=10000` and `BOUND=1000000`. Prefer Callgrind instruction and memory reference counts, not wall-clock ratios, at the tiny bound. If the relative Briev cost persists without any reset, reset is not the cause. Timing comparisons remain valid only at bounds and runs measured through the same harness.

6. Run every direct probe with `BOUND` exported. Never compare an unset C arena run, which reads as zero iterations, with a Briev run, and never use the symmetric C reference default as an implicit bound.
