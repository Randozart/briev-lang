---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T11:46:10+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "599f052a7e6d5e557cc3d33448bebaa5d8c5855e"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-21-085316-compiler-correctness-by-stage.md", "docs/plans/2026-12-21-103447-opt-in-proofs-and-checked-casts.md", "docs/plans/2026-12-20-133740-compiler-feedback-speed.md"]
---

# Checked optimization — next concurrent compiler batch

## Decision and scope

Use the [research and upstream credits](../architecture/optimization-prior-art.md)
to extend the [stage roadmap](2026-12-21-085316-compiler-correctness-by-stage.md).
The first delivery is one explicit integer cast whose meaning survives checking,
proof and both emitters. In parallel, prepare independent tests for the first
collection and device optimizations. No new syntax, implicit concurrency,
canonical storage, privileged receiver name or programmer tuning keyword is
required. Ask the language owner before changing observable semantics.

The original eight assignments remain below. Independent validation, collection
proofs, allocation reuse and interpreter lookup are the four additions. M7 and
the Learn playground [#289](https://github.com/Randozart/briev-lang/issues/289)
remain separate. No agents or performance runs are launched by this document.

## Starting evidence

- The [last batch](2026-12-21-103447-opt-in-proofs-and-checked-casts.md) found
  761 raw casts in 275 files, 115 with known sources and 646 unresolved before
  annotation. These numbers cannot answer how many checked casts reach emission.
- The local suite for the tree committed as `599f052a7` ran 5,434 tests with
  22 skipped in 1,252.661 seconds of nextest execution. The separate conformance
  run took 201.879 seconds. These are historical observations from different
  runs. Capture fresh timings before comparisons.
- [#332](https://github.com/Randozart/briev-lang/issues/332) remains a consumer
  test. The [bug record](../../BUGS.md) identifies an exclusive bound of 2³²
  computed in a 32-bit native word. A later cast cannot recover lost bits.
  Retain the full address space and verify both seeds and framebuffer output in
  Chromium before recommending closure. Keep consumer edits in its own repo.

## Parallel assignments

Use DeepSeek V4.1 Flash for bounded implementation and review briefs. Start all
independent investigations against the same SHA within provider capacity.
Each row owns its deliverable. The integrator owns shared wiring, reviews
cross-cutting changes and runs the combined gates. Give workers only the public
source, tests and diagnostics needed for their lane. Keep private evidence local.

| Lane and priority | First independent delivery | Required control and handoff |
| --- | --- | --- |
| 1 · M0 coverage · P0 | Extend the [corpus audit](../../tests/hir_unsupported_audit.rs) with separate post-annotation, verification and consumption counts by target and fallback reason. | Omit a known input, force a fallback and inject a stale revision. Reconcile identities and positive counts at each stage. Supply denominators to 2, 4 and 5. |
| 2 · M1 cast decisions · P0 | Own [cast resolution](../../src/hir/cast_paths.rs). Describe a direct signed literal, source and destination, exact range, ordered route and target word size once. | Compare direct widening with widening after arithmetic. Reject a corrupt route and an out-of-range literal independently. Migrate the interpreter, contract evaluator and LLVM together after 4 defines revision identity. |
| 3 · M1 portable arithmetic · P0 | Inventory public boundaries and intermediate widths in [float formatting](../../lib/std/float_fmt.bv). Prepare exact carriers for the 10¹⁸ accumulator, 10¹⁰ digit bound and 53-bit significand. | Check signed zero, subnormals, decimal carries, extremes and sign extraction on both word sizes. Preserve proof contracts and public ABI. Block general plain-literal rejection until library and webstack fixtures pass. |
| 4 · M2 checked HIR · P0 | Own the checked revision and binding interface in [the pipeline](../../src/pipeline.rs). Map lexical identity, scope order and last legal mutation before body proving. | Shadow a binding and change a specialization after checking. Require revalidation of affected facts before use. Publish the identity contract to 2, 5–10. |
| 5 · M2/M4 independent checks · P0 | Adapt Rattle's closure check to [callable liveness](../../src/hir/defn_liveness.rs). Derive required roots and edges independently. | Drop an exported root and a reachable callback separately. Verify each rejection and record conservative retention. Review 2 and 4 without sharing their computation. |
| 6 · M3 represented values · P0 | Follow a by-value field through argument, projection and return, beginning with [#314](../../tests/issue314_struct_param_copy_wasm.rs). Identify the exact producer and consumer of machine width. | Run two functions and vary argument order. Verify emitted IR and weighted field results on native and wasm32. Retire name lookup only for a complete migrated path after 2 agrees on cast output. |
| 7 · M2/M4 collection proofs · P0 | Use [collection parity](../../tests/hir_coll_length_parity.rs) to reproduce two state receivers sharing a type. Record which operation needs a guard. | Keep the uncertain guard and remove only the proved one. Test growth, shrink, aliases, wrap and shadowing. Retain the type veto until 4 supplies receiver identity and the consumer uses it. |
| 8 · M3 allocation reuse · P0 | Trace disjoint lifetimes in [reclamation](../../src/hir/reclamation.rs). Compare eliminating storage, reusing a slot and releasing a region. | Add escapes, early exits and overlapping workers. Reject reuse with a live alias. Require lower allocation traffic without an unexplained peak-memory or throughput regression. Coordinate with 6 on representation. |
| 9 · M4 accelerator transfers · P0 | Instrument [resident safety](../../src/analysis/accel.rs) with per-buffer versions, host reads, device writes, waits and bytes copied. Keep current decisions during measurement. | Compare full-copy, predicted and actual traffic. Mutate a host buffer between launches, interleave a fallback and test zero iterations. Require correct device output before enabling selective transfer. |
| 10 · M5 build and test speed · P1 | Follow the [feedback-speed plan](2026-12-20-133740-compiler-feedback-speed.md). Trace inputs, repeated work, predicted hits and invalidations without serving cached answers. | Change a dependency, config, target, toolchain and generated input separately. Compare against clean outputs and diagnostics. Require 4's checked revision and complete input coverage before reuse. |
| 11 · M5 interpreter · P1 | Profile [field resolution](../../src/interpreter/eval.rs), dynamic dispatch and temporary allocations separately. Compare static logical slots with guarded site caches only for measured hot paths. | Alternate schemas, missing fields and closures with different captures. Compare results and errors with an uncached oracle. Test re-entry before scratch reuse. Stop if lookup costs are negligible. |
| 12 · M6 replay · P0 | Extend [native and wasm replay](../../tests/wasm32_parity.rs) with independent expected observables and reduction of failures. Own shared replay fixtures. | Start with #314, #332 and a signed literal. Run both emitter modes and the interpreter where supported. Corrupt an expected value and require a real failure. Report skipped targets separately. |

## Integration order

1. **Freeze evidence and interfaces.** Lane 1 records the corpus and lane 12
   freezes fixtures. Lane 4 describes checked revision and binding identity.
   Lanes 2 and 6 agree on the conversion result carried into lowering.
   The remaining workers can collect traces and negative controls immediately.
   Assign one writer per file per wave. Route changes to shared tests through 12.
2. **Prove one path end to end.** Merge independent controls before production
   changes. Integrate 4, 2 and 5 on the signed literal path, then 3 and 6.
   Require exact results for `4294967296 as Int64` and `(-4294967297) as Int64`
   and the original wasm regression's exit 7 in both
   modes. The old failure was 41. Keep compatibility for unmigrated families.
   Do not erase the existing source guard to obtain a faster result.
3. **Run separate optimization trials.** Use 7 as the first native experiment
   and 9 as the first GPU experiment. Prepare 8 against the same lifetime and
   representation interface. Lane 10 can improve scheduling independently of
   cache writes. Lane 11 must retain an independent oracle for 12. Rebase each
   candidate on the integrated revision and remeasure before merging.
4. **Qualify and report.** Record each row as adopted, rejected with evidence,
   blocked with a named dependency, or still under test. Keep failures and
   unverified targets visible. Close an issue only against its original
   reproduction. A green local suite alone cannot close a browser or device bug.

## Measurement and stop conditions

This is a research and coordination plan. Each proposed production optimization
starts with a separate dated performance record on its exact parent. Follow
[the measurement protocol](2026-12-21-085316-compiler-correctness-by-stage.md#performance-and-evidence)
and [locked baseline](../../benchmarks/BASELINE.lock). Include complete before
and after runtime tables, including losses, from clean release builds.
No current benchmark comparison or speedup is claimed here.

- For native changes, test the hypothesis on actual generated IR before
  implementation. Inspect the optimized linked binary, verify matching
  observables across output boundaries and interleave matched Briev, candidate
  and C runs. Stop if LLVM already produces the intended result or the measured
  improvement disappears. Preserve identical workloads and report dispersion.
- Serialize device timings and controlled performance comparisons. Record
  device, flags, geometry, dispatch path, transfers and synchronization. Require
  the paired variant gate where applicable and same-geometry device correctness.
  A host fallback or unavailable device leaves qualification open.
- Separate clean, warm, no-op, leaf-edit, dependency-edit and configuration-edit
  builds from test execution. Record wall time, peak memory, artifact sizes,
  hit rates and executed test counts. Retain the roadmap goals of warm quick
  under two minutes, full execution under six and a small release LLVM build
  under 100 ms. A smaller test selection invalidates the comparison.
- A semantic mismatch stops the affected migration. Reduce the case, identify
  the first incorrect stage and keep the last verified path for that family.
  Every new gate needs a positive workload floor and a deliberately failing
  case recorded with the change.

## Follow-on experiments

After the first integrations, consider Goose-style recursive leaf inlining on
a branching workload, with linear recursion as a control. Compare call count,
stack use, code size and runtime. Then evaluate modulus blocking, countdown
normalization and ordered floating-point reductions separately. Preserve
evaluation order, rounding and failures. Require evidence for each pass before
adding it to the default pipeline.

## Verification and documentation

For implementation, apply the [repository checklist](../../AGENTS.md), including
quick, complementary conformance, build, changed-directory Praetor and relevant
target checks. Run full before pushing shared analysis. [Kani](../architecture/kani-harnesses.md)
is opt-in. Track the two interrupted or outstanding alias obligations separately
from executed tests. Keep existing harnesses.

Update affected backend contracts, accelerator inventory, ownership and cache
documentation as each interface lands. Preserve rationale comments and record
retirement conditions. Carry upstream credits into adopted designs. Update the
SPEC and teaching materials only if an approved language decision changes them.

## Change history

- 2026-12-21T11:46:10+01:00 — Created the documentation plan against `599f052a7`.
- 2026-12-21T11:48:34+01:00 — Added the credited research note and concurrent assignments. This step checks the diff, local links, fragments and pinned sources. Implementation and benchmark gates remain open.
