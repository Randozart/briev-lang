---
schema: "codex-work-plan/v1"
created_at: "2026-12-20T18:27:41+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "80b5d2f17bd1266ddb28a40e08d7655f6ac84655"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-20-154259-compiler-delivery-and-accelerator-boundary.md"]
---

# compiler-latency-and-followups

## Purpose

Cut ordinary compiler latency and repeated workspace costs while resolving the independent delivery backlog.

## Approach and alternatives

Measure the existing release compiler first. Assign separate DeepSeek workers to driver timings, Cargo invalidation, conformance scheduling, GPU generation, issue qualification and benchmark experiments. Use isolated probes before changing defaults.

- A global verdict cache risks stale diagnostics. Reject any optimization on parity loss, timing reversal or shifted work. Preserve the reference implementation and never weaken freshness.

## Scope and documentation

Compiler driver, frontend conformance, build dependencies, smoke harness, accelerator projection and issue evidence. Update architecture documentation and preserve rationale comments.

## Verification

- Compare alternating release timings and exact IR, diagnostics and source coverage. Force missing evidence and config-only rebuilds. Run focused, quick, conformance and full push gates, preserving device checks.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-20T18:27:41+01:00 — Plan created before implementation.

## 2026-12-20 19:06 CET — compilation results

DeepSeek Flash supplied the implementation drafts. Sampled release stacks
pointed to repeated HIR graph copies and eager register-table loading.
A minimal build attributed 123 of 427 sampled stacks to the reclamation
analysis closure and 22 to register setup. The changes share the analysis
snapshot, defer host register setup, and limit ASCII keyword comparisons to
the prefix. See [driver measurements](../architecture/smoke-build-metrics.md).
No change to the emitted program was intended. No persistent cache was added.

Release CLI, alternating old and new order by source and reversing each pass,
46 standalone benchmark inputs, separate outputs, explicit lib/std,
`build --llvm`. Compare every raw module byte for byte. The previous binary
was saved from the existing 80b5d2f17 release build before edits. The candidate
was rebuilt with cargo build --release. These were warm builds on a shared
eight-CPU host. The first two contended passes gave conflicting results
(37.05 → 33.91 and 55.56 → 56.37 seconds). After the other gates finished:

| Pass | Previous seconds | Candidate seconds | Identical IR |
|---|---:|---:|---:|
| 1 | 23.032 | 21.786 | 46 |
| 2 | 22.836 | 21.359 | 46 |
| 3 | 17.426 | 16.380 | 46 |
| 4 | 16.091 | 15.411 | 46 |

The combined elapsed reduction was 5.6%. Ten alternating pairs gave median
milliseconds of 284 → 267 for a minimal node, 456 → 452 for arena_smoke,
and 338 → 324 for iir_filter. These exclude linking and Rust build time.
Reclamation still dominates many sampled stacks. Measure sharing the
registered callable tables separately before changing their ownership.

The config timestamp negative control tripped freshness and a real rebuild
cleared it. An unchanged build took 0.42 s. Zero conformance jobs failed
with the intended diagnostic. Four workers passed the sweep in 101.917 s.
Serial remains the default pending paired scheduling measurements.
Both build-input tests and both timing tests passed. Quick manifest
20261220T175016Z-2c0a2e6a42b2 passed. Praetor still reports 2,153 source
diagnostics, unchanged in count. Final checks use BRIEV_RUN_RECORD=0 with
bash scripts/gate.sh full and the repository quick and complementary
conformance commands. Local evidence directory is target/latency-80b5d2f17.

Issues 331 and 333 closed. Added the consumer diagnosis to 332. The
ordinary receiver panic in BUGS.md blocks accelerator forwarding. Keep
the projection, proof-consumer audit, smoke link reuse and C performance
experiments separate from this latency result.

### Runtime controls

Isolated copies of the benchmark harness, BOUND=1000000 BENCH_REPS=8
bash benchmarks/build_and_bench.sh --runtime, including the harness override
for nbody_newton_accel. Longer runs stopped before a summary at short
workloads. These reduced-bound figures are provisional under contention.
Use them for output parity only. No C performance win is inferred.
Times are seconds of child user CPU per sample.

| Program | Old Briev | Old C | New Briev | New C | Both checks |
|---|---:|---:|---:|---:|---|
| ring_buffer | 0.063443s | 0.067715s | 0.046079s | 0.048998s | MATCH |
| float_math | 0.001217s | 0.001860s | 0.000871s | 0.001618s | MATCH |
| float_math_nonzero | 0.003240s | 0.003086s | 0.003099s | 0.003662s | MATCH |
| sparse_dispatch | 0.001222s | 0.001496s | 0.001592s | 0.001581s | MATCH |
| print_loop | 0.000552s | 0.001436s | 0.000728s | 0.001238s | MATCH |
| nbody_newton | 0.096146s | 0.133183s | 0.084379s | 0.126354s | MATCH |
| nbody_newton_accel | 1.714791s | 0.136101s | 1.399927s | 0.104583s | MATCH |
| nbody_sqrt | 0.051838s | 0.064156s | 0.046561s | 0.065996s | MATCH |
| nbody_sqrt_idio | 0.052019s | 0.047833s | 0.048404s | 0.045331s | MATCH |
| fasta | 0.004798s | 0.006445s | 0.004361s | 0.005848s | MATCH |
| fannkuch_redux | 0.001633s | 0.001493s | 0.001568s | 0.001321s | MATCH |
| mandelbrot | 0.015383s | 0.015435s | 0.015678s | 0.013537s | MATCH |
| kalman_filter_runtime | 0.009324s | 0.010670s | 0.008635s | 0.008885s | MATCH |
| knucleotide | 0.004286s | 0.004750s | 0.004259s | 0.004373s | MATCH |
| cancel_math | 0.001379s | 0.001726s | 0.001239s | 0.001134s | MATCH |
| bit_clear | 0.000097s | 0.000357s | 0.000142s | 0.000209s | MATCH |
| queue_drain | 0.000999s | 0.001449s | 0.000787s | 0.000783s | MATCH |
| queue_drain_sym | 0.001180s | 0.001931s | 0.000566s | 0.001107s | MATCH |
| queue_drain_idio | 0.003701s | 0.001760s | 0.003607s | 0.001653s | MATCH |
| stack_push_pop | 0.001113s | 0.001632s | 0.000843s | 0.001738s | MATCH |
| interval_step | 0.001409s | 0.002021s | 0.001733s | 0.001919s | MATCH |
| telemetry_stream | 0.003291s | 0.004054s | 0.003010s | 0.004235s | MATCH |
| pid_control | 0.006597s | 0.006295s | 0.006348s | 0.006359s | MATCH |
| matrix_pipeline | 0.005132s | 0.005356s | 0.005239s | 0.004856s | MATCH |
| accumulator_flush | 0.003053s | 0.004061s | 0.002326s | 0.004087s | MATCH |
| sweep_sparse | 0.003295s | 0.003565s | 0.003281s | 0.002779s | MATCH |
| sweep_mid | 0.003254s | 0.003985s | 0.003773s | 0.004451s | MATCH |
| sweep_dense | 0.006167s | 0.006515s | 0.006207s | 0.006516s | MATCH |
| sweep_arr | 0.006363s | 0.006532s | 0.006244s | 0.006510s | MATCH |
| series_converge | 0.000354s | 0.000296s | 0.000488s | 0.000274s | MATCH |
| global_lifetime | 0.000378s | 0.001269s | 0.000380s | 0.001191s | MATCH |
| deep_recursion | 0.000309s | 0.000290s | 0.000206s | 0.000503s | MATCH |
| arena_churn | 0.000746s | 0.002166s | 0.000688s | 0.001950s | MATCH |
| linked_list | 0.019974s | 0.032260s | 0.018046s | 0.032128s | MATCH |
| hash_ops | 0.034294s | 0.030129s | 0.016401s | 0.015727s | MATCH |
| hash_ops_idio | 0.040111s | 0.014483s | 0.044944s | 0.015179s | MATCH |
| enemy_swarm | 0.002492s | 0.002031s | 0.001942s | 0.002228s | MATCH |
| recommender | 0.012236s | 0.012192s | 0.010729s | 0.010996s | MATCH |
| ws_frame | 0.013347s | 0.011204s | 0.011342s | 0.010238s | MATCH |
| fsm_dispatch | 0.002421s | 0.002991s | 0.003297s | 0.003323s | MATCH |
| arena_bump | 0.011678s | 0.001279s | 0.010294s | 0.001182s | MATCH |
| spsc_ring | 0.004450s | 0.002244s | 0.003568s | 0.001532s | MATCH |
| bridge_glue | done |  | done |  | MATCH |
| bridge_multi | done |  | done |  | PASS |
