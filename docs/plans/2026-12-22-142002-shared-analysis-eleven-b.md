---
schema: "codex-work-plan/v1"
created_at: "2026-12-22T14:20:02+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "57da63f732121a8f4acffe1542d48908a4abda46"
supersedes: []
superseded_by: []
related: []
---

# shared-analysis-eleven-b

## Purpose

Time shared analysis and consolidate proven duplicate work at 57da63f73. Previous full suite 922.168 s. Establish matched compiler timings before changes.

## Approach and alternatives

Use opt-in pass timing in backend/mod.rs. Check escape and arena input equivalence, preserve stamping, source guards and HIR parity. Avoid unverified global caches. Document timings and ownership in architecture guides. No syntax or runtime optimization changes.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Disprove missing timings and divergent plans. Require matched IR and measured compiler work, quick, complementary conformance, build, Praetor delta, full workspace, determinism and upstream review. Reject unmeasured runtime or benchmark changes.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-22T14:20:02+01:00 — Plan created before implementation.

## 2026-12-22 14:22 CET — evidence and scope

Related [Batch 11](2026-12-22-131543-throughput-eleven.md). Sixteen
free-tier briefs went to Agnes and Cohere. The combined allocation
walk follows Agnes's shared derivation proposal with one correction.
Definitions still require stamped IDs. Cohere suggested checking transitive
arena callers and mutations. Keep the unmodified call graph propagation rule
and the conservative pre-escape arena requirement. Test member bodies and
siblings because the old arena-only name filter skips every cell before
its match. Keep existing arena eligibility unless separately proved.
Do not pass an escape summary across a later AST/HIR mutation.

Measure opt-in shared analysis intervals and enforce their containment in
codegen analysis. Preserve output, AST mode and proof comments. Update
smoke metrics and allocation architecture guidance, BUGS and tests.
Use the external briev-11b.DxlUPR8u evidence directory. Three baseline
release driver medians in milliseconds with BRIEV_PHASE_TIMINGS=1 follow.

| Fixture | Process | Allocation | Codegen |
| --- | ---: | ---: | ---: |
| http_client_smoke | 904.30 | 37.07 | 493.09 |
| daily_use_smoke | 411.54 | 16.44 | 256.77 |
| arena_smoke | 348.77 | 13.47 | 216.26 |

This changes compiler analysis and diagnostics. Do not infer a runtime
speedup. No benchmark-specific lowering or device change is proposed.

## 2026-12-22 14:31 CET — ownership reduction experiment

The first interleaved release comparison reduced allocation medians from
36.54 to 26.52 ms, 16.77 to 12.45 ms and 13.46 to 10.61 ms for the
fixtures above. Process medians were mixed. The new intervals put HIR
reclamation first, taking about 54–217 ms per sample. Its ordered reducer
repeatedly copies all registered callable names for every independent
root. Seed the registered set once when roots exist. Return only additions
from each owner and preserve empty programs, root-local specializations,
diagnostic ordering and independent graph state. Reject any plan mismatch
or lost specialization. Compare against both previous release binaries.
Document the invariant in HIR reclamation and LLVM memory management.

## 2026-12-22 14:36 CET — review of the parallel assignments

- 1–4. Check the timing report, allocation walk, global IDs and isolated
  cell bodies together. The call graph unions callees by name, including
  cells. A transaction name cannot qualify as an arena leaf definition.
  The arena-only query preserves the stamped tree.
- 5–6. Keep the second escape summary after transformations. A reusable
  summary would need a proven unchanged input revision. No global cache.
- 7–9. Compare warm Cargo artifacts across build, test and build again.
  Keep stdlib parsing separate from import resolution. Use byte equality
  for the LLVM comparisons to retain ordering and naming evidence.
- 10–11. Field overwrite migration still needs binding identity across
  shadowing and joins. Keep current proof checks and the reachable trap
  control. A name match alone cannot authorize an overwrite or deletion.
- 12–14. The hash benchmark has a fixed capacity and reads each bucket
  before updating it. Check initialization against C calloc before timing.
  The ordinary arena C reference advances by one long while Briev requests
  64 bytes. The symmetric variant adds volatile operations. Collection
  drain discards the extracted value and the C loop only counts. The
  earlier queue ordering proposal does not apply here. Prove observable
  output and inspect linked work before attributing any runtime gap.
- 15. The Rubedo stdout parser measures nine steps. Transfer accounting
  needs separate timestamped events, direction and byte counts. For
  intervals [0,4), [2,6) and [8,9), summed duration is 9, busy time is 7
  and span is 9. Also check a fully nested interval to separate all three
  metrics. No device claim from host step timings.
- 16. GitHub returned issues #332 and #289 and no open PRs. Verify hosted
  framebuffer startup and public lesson editing separately before closure.
  No deployment in this batch.

Two further reviews covered ownership reduction. Dropping all new names
lost both generic instances in AST parity. Keep each root's additions.

## 2026-12-22 14:38 CET — release experiment

Five interleaved runs per build on each fixture with phase timing enabled.
A is 57da63f73, B adds shared allocation and timing, C adds HIR reduction.
Order A B C C B A B C A A C B C A B. All 45 emitted modules matched
their fixture baseline byte for byte. Times are medians in milliseconds.

| Fixture | Process A / B / C | Allocation A / C | Shared analysis B / C | Reclamation B / C |
| --- | ---: | ---: | ---: | ---: |
| http_client_smoke | 856.25 / 871.72 / 802.50 | 35.87 / 27.76 | 266.91 / 210.93 | 193.92 / 148.94 |
| daily_use_smoke | 411.16 / 399.80 / 374.15 | 16.81 / 12.66 | 148.96 / 121.32 | 109.74 / 78.93 |
| arena_smoke | 349.87 / 346.68 / 328.64 | 13.26 / 10.26 | 85.88 / 72.83 | 49.52 / 40.35 |

Keep both changes. Process medians fell 6.3%, 9.0% and 6.1% from A
to C. These samples cover three compiler workloads only. Reclamation
still dominates shared analysis. Profile the remaining per-root clone
before considering immutable shared graph data. Preserve private mutable
state and reject any AST parity failure.

## 2026-12-22 14:39 CET — hash correctness amendment before editing

The linked hash probe at BOUND=5000000 with MALLOC_PERTURB_=42 returned
-7595705647999727136 against C's 12500002500000. Both matched with the
allocator default. The IR calls malloc with no fill. Correct the benchmark
to initialize its table once, preserving the read-modify-write dependency.
Exercise a repeated bucket after capacity, a print boundary and the original
failure. Keep the C reference and timing environment unchanged. Document
the defect in BUGS. This is a correctness correction only. The prior hash
timings cannot establish parity.

## 2026-12-22 14:41 CET — hash verification

The original binary disagreed on all four lines at 20 million iterations
under glibc perturbation 42. Both compiler versions built the corrected
source to identical LLVM. At bounds five and twenty million, all twelve
runs (two compilers, two bounds, perturbation 0, 42 and 165) matched
C byte for byte. The linked binary used memset. Add a native regression
using the arithmetic series plus the repeated prefix after 2^24 buckets.
The checksums exercise the program independently of any timing result.

## 2026-12-22 14:41 CET — preflight

The locked debug binary build refreshed two of 225 artifacts. The
subsequent frontend timing test build reused all 255 and the repeated
binary build reused all 225. This warm sequence gives no reason to
change Cargo features. Focused runs passed 70 library cases (one
ignored), three timing cases and the native hash regression. The
13-program determinism sweep passed. The two compiler versions agreed
on IR, stdout and stderr in default, audit and AST modes for six inputs
before the benchmark source correction. Recheck the corrected source
separately. Retain the existing full validation requirements.
