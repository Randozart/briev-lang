---
schema: "codex-work-plan/v1"
created_at: "2026-12-22T15:30:00+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "cbc0c446d433b8e3b47e40b37c8e10369f1429b9"
supersedes: []
superseded_by: []
related: []
---

# batch-twelve-hir-throughput

## Purpose

Measure and reduce repeated ownership work, qualify native benchmarks and investigate hosted startup.

## Approach and alternatives

Isolate baseline at cbc0c446d. Measure stages before changing the graph. Retain independent solver state and AST audit.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Require parity, disproofs, build, quick, conformance, full, benchmark and determinism checks.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-22T15:30:00+01:00 — Plan created before implementation.

## Scope and decisions at 15:30 CET

Related [Batch 11B](2026-12-22-142002-shared-analysis-eleven-b.md).
Use external evidence briev12.FRJVTJqx. Baseline 5575 tests passed,
23 skipped. Reclamation medians were 148.94, 78.93 and 40.35 ms on
HTTP, daily use and arena. Run the entire runtime suite before and after
in isolated builds. Compare emitted IR and linked work before targeting
any runtime bottleneck. A single timing run cannot establish a win.

1–4. Measure cloning, building, solving and reduction per root. Compare
sharing callable declarations, sparse state and worker counts. Reject
changes if speed does not improve or aliases, diagnostic order, generic
isolation, generated output or proof results change.
5–6. Profile repeated integration work and stdlib invalidation. Avoid
a persistent cache without complete dependency and configuration keys.
7–10. Inspect overwrite loops, shadowed binding identity, escape revision
boundaries and redundant proof consumers. Require negative controls
and AST parity before changing authority. Keep independent fallback.
11–14. Recheck hash initialization, arena byte counts and discarded
queue values. Rank measured runtime results by mechanism.
15. Account for transfer bytes by direction and union of intervals
separately from elapsed time. Reject malformed or empty evidence.
16. Reproduce #332 in the hosted environment and isolate the failing
boundary. Check #289 separately without deployment.

Retain rationale in the touched modules. Update smoke metrics, memory
management and Rubedo documentation where contracts change. Record
confirmed defects in BUGS. No new syntax or layout promises. Use a
freshness-bound verification run with Praetor and warning comparisons.

## 15:35 CET — assignment review and implementation boundaries

Agnes Flash and Cohere Command A returned 16 briefs and six follow-ups.
Use Agnes's sorted intervals and per-owner timing tuples with corrections.
A nested final event cannot set span. Report combined transfers and kernel
overlap in the existing Nsight SQLite consumer. Retain all old totals and
reject partial traces. Use ordered aggregation without shared locks. Reject
shared mutable call edges proposed by Cohere. Per-owner state must remain
private even when declarations are shared. Five historical smoke runs
(830 executable records) spent 80.2–81.7% of aggregate build and link
time in compilation. HTTP was slowest in all five. Keep four smoke workers.

AssemBLOCK origin/main 06634ca810b4c82290df076864e2918ca558542f
built with cbc0c446d. Chromium 156.0.8078.4 displayed 1 for both the
original #332 probe and tests/hosted-machine.rbv without page errors.
The latter checks ready capabilities, zero RGBA, write at 76 and
rejection at 80. The public welcome HTML still only mentions playground
in CSS. No publication or issue state changes.

## 15:41 CET — overwrite proof design

Keep the existing source candidate filter and statement equality at the
LLVM boundary. Reuse the registered HIR graph before release insertion
to solve the iteration, independently of the AST oracle. Require an
unambiguous transaction and matching declaration and loop at the same
index. Preserve the conservative ban on shadowed counters, receivers,
loop locals and unknown effects. Share the solved-graph predicate over
borrowed facts so each walker must independently produce evidence.
Do not infer a resolved binding from a string at a join. Test with old
payload reads, escaped receivers, unmodelled helpers, a shadow under a
guard and a write-only positive. Reject a missing write. The synthetic
seed store is an input and must never establish a body write.

## 15:48 CET — benchmark corrections before editing

The baseline completed 42 timed comparisons. The isolated archive lacked
Koffi for bridge_multi. Installing cached Koffi 3.5.1 offline inside the
archive and rerunning that row passed. Use the same package for the clean
candidate. The unsuffixed ring example uses CopyFrom and never consumes.
A size probe at 257 and 514 ticks returned 258 and 515. ExtractFrom
returned 1 at each boundary, with checksums 32640 and 131328. Change
both sides to the same FIFO and print checksum and occupancy. Keep
the counter-only symmetric and discarded list variants separate.
The arena IR resets the bump pointer to the base every tick and the
linked loop checks base plus 64. Use one reusable 64-byte slot per tick
in C. Preserve identical observables and allow either optimizer to
eliminate the storage. The existing C growth test measured a different
lifetime. No speed comparison across these changed workloads.

First two instrumented HTTP runs show aggregate worker milliseconds
of 136 cloning, 110 building, 92 solving, 253 planning and 176 reducing.
Keep call declarations shared, sparse edges private. Recheck after the
runtime suite stops. Sparse points cannot assume empty declared roots.
Many begin with self edges. No worker cap or persistent cache change.

## 15:57 CET — validation scope and timing results

The first repository-wide pytest collection found 59 errors, six
duplicate modules under ignored target build copies and 53 in the
ignored third-party CIRCT checkout. Exclude only those generated and
vendor paths from discovery. Both have zero tracked files. Check that
all 82 first-party tests still run, including the CUDA reader. Keep
the two pre-existing shell word-splitting findings out of future
benchmark runs by dropping the unused GPU flag and splitting the
optional C flags into an array before invoking Clang.

Five interleaved release runs per arm, milliseconds, with phase
timings enabled and LLVM bytes compared at each invocation. These are
the initial candidate results before the signature lookup cleanup and
lifetime restriction on the registered index.

| Fixture | Process baseline → candidate | Reclamation baseline → candidate | Clone worker total, instrumented control → candidate |
| --- | ---: | ---: | ---: |
| HTTP | 796.04 → 799.85 | 143.34 → 131.80 | 122.44 → 105.78 |
| Daily use | 364.25 → 359.29 | 78.44 → 70.41 | 64.61 → 57.84 |
| Arena | 320.56 → 331.94 | 40.18 → 37.17 | 33.09 → 27.11 |

Reclamation improved in all three medians. End-to-end results were
mixed. Do not claim a whole-build speedup. Profile plan assembly and
ordered merging next, preserving first-reason ordering and barriers.
The new owner report failed against the original compiler. The empty
helper passed the old overwrite test despite no body write. The
previous CUDA reader lacked the union fields. All three controls have
corresponding positive checks.

## 15:58 CET — foreign read boundary

Both walkers forward bare arguments before checking for foreign calls.
Borrowing forbids retention but permits reading the receiver. Probe a
borrowed receiver and a separate independent argument. If the receiver
passes, mark foreign arguments as observed by opaque code in both walks.
Keep ordinary borrow ownership unchanged. Rerun the release comparison
with the final sources. The runtime still checks exact batch membership
before retiring a previous generation, including on conditional writes.

## 16:00 CET — read boundary and final checks

The receiver probe failed on both walkers. Restrict bare argument
forwarding to modeled calls for overwrite purposes. An unrelated
borrow of fresh storage is the positive control. Keep the existing
runtime membership check. No language syntax, storage or ABI changes.

The external evidence directory briev12.FRJVTJqx contains the baseline,
the instrumented experiment and a separate final release build. Compare
the final compiler with cbc0c446d on the same seven sources in default,
audit and AST modes. Include the allocating global entry fixture. Run
the two Chromium probes, CUDA resident GEMV checks with the 99-round
negative control, all 13 LLVM determinism cases and the three pairs at
bounds 5, 5 million and 20 million with perturbed allocation.

Freeze the staged tree before the final source-bound evidence run.
Run `bash scripts/gate.sh quick`, the conformance complement with
`cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail`,
`cargo build --locked`, Praetor per affected directory, link and static
checks, and `bash scripts/gate.sh full`. Compare existing findings to
the baseline and record all failures separately. Kani remains opt-in.

## 16:37 CET — qualification results

The [complete runtime table](../../benchmarks/results/2026-12-22-batch-twelve.md)
records 42 matching timed outputs and two passing bridges. The corrected
FIFO was 1.25 times the C time. Compare only equivalent workloads.
The three native pairs passed 18 checks across builds and bounds. All
21 same-mode comparisons preserved LLVM bytes and diagnostics. All 13
determinism cases passed. Both Chromium probes again displayed 1.

RTX 3060 traces at 40,000 and 80,000 rows each recorded 101 kernels,
102 uploads, one readback and zero measured transfer/kernel overlap.
Uploads totaled 15,361,128 and 30,721,128 bytes respectively. The
99-round control failed with 100 launches as intended. No inference
speed or full-model correctness claim follows from these traces.
