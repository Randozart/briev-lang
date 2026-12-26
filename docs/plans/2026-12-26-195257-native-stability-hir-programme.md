---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T19:52:57+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "7490e446c765386f4c279009cdfac4f0fe67c032"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-26-155304-native-readiness-and-proof-roadmap.md", "docs/plans/2026-12-26-190121-environment-registration-spec.md"]
---

# native-stability-hir-programme

## Purpose

Coordinate native fixes, HIR migration, language delivery and measured performance through one acceptance plan.

## Approach and alternatives

Publish a durable roadmap, scoped implementation batches, architecture contracts and relevant SPEC clarifications before dispatch.

Migrate one decision at a time. A wholesale rewrite loses working reference paths. Backend-only fixes leave independent sources of meaning. A migration fails if it accepts a disproved case, obscures provenance or regresses observable behavior.

## Scope and documentation

Update docs/ROADMAP.md, compiler architecture and the HIR decision guide, README and SPEC §§11 and 15. Preserve prior dated evidence and code rationale. This change documents the programme. Implementation and measurements belong to separate dated changes.

## Verification

- Check all 16 assignments, dependencies, retirement gates, negative controls, evidence links and compiler conformance.

## Results and evidence

Use the external cache directory briev-programme-195257 for links, build, quick gate and complementary conformance logs. Preserve unrelated work in benchmarks and fuzz.

## Change history

- 2026-12-26T19:52:57+01:00 — Plan created before implementation.

## Programme baseline and lineage

Use the [roadmap](../ROADMAP.md) for all 66 outcomes and the [HIR decision guide](../architecture/hir-authority.md) for authority, invalidation and retirement rules. This plan takes over scheduling from the [readiness assessment](2026-12-26-155304-native-readiness-and-proof-roadmap.md). Preserve its historical measurements. The [transparency](2026-12-26-183146-semantic-transparency-docs.md) and [environment](2026-12-26-190121-environment-registration-spec.md) decisions govern the staged language surface.

On 26 December upstream main was `ef9edab7d`. Local `7490e446c` included timing evidence, the guard review, the loop-header correction and two documentation commits. GitHub returned [#335](https://github.com/Randozart/briev-lang/issues/335) and no open pull requests. Recheck before integration. No worker is dispatched by this planning change.

The [SPEC guard example](../../spec/SPEC.md#112-when) was extracted and checked with the local debug binary. It rejected the integer tail as Boolean after the shadow. This is a reproduced checker failure. Correct behavior returns 17 when skipped and 42 when taken. The probe did not exercise native emission. Preserve the [four ignored controls](../../tests/guarded_lexical_bindings.rs) until each repair can enable its corresponding tests.

## Batch A assignments

Numbers identify ownership, not a serial queue. Start reproductions, designs, tests and measurements concurrently where their inputs permit. Give implementation workers isolated worktrees from a recorded base. Prefer available free Caduceus providers for bounded implementation and investigation, then authorized DeepSeek for suitable remaining work. Limit simultaneous heavy builds to measured disk and memory capacity. One integrator owns shared-file resolution, evidence review and the combined gate.

| Worker | Roadmap | Owned change or investigation | Acceptance and deliberate disproof |
|---|---|---|---|
| 01 | S1, S8, C1 | Reproduce #335 with the RBV fixture and AssemBLOCK. Trace each operand from source to comparator | Exercise four truth pairs, both orders, arguments, fields, locals, returns and joins. Force recorded width to disagree with emission and require verifier failure. Verify actual button output |
| 02 | S2, S4, H1 | Own resolver, operator elaboration and checker scope changes | Enable both checker controls. Preserve outer writes and reject leaked locals, stale facts and possible consumption. Prove an independently consumed shadow leaves its outer binding usable |
| 03 | S2, C2, C5 | Own native storage and guard joins using 02's identity contract | Enable both native controls. Compare taken and skipped execution with the interpreter. Force a branch-only definition to escape and require a dominance failure |
| 04 | S3, H2 | Audit carried values, zero trips and nested loops against `47fb8268a` | Reproduce 17 then 42 at bounds one and two. Reintroducing preheader facts must fail the second observation. Preserve unrelated facts and verify initialized memory controls |
| 05 | C1–C3, S8 | Inventory register metadata writers, readers, resets and ABI conversions. Share findings with 01 | Trace actual definitions across repeated names in different functions, pointer widths, Boolean and aggregate values. Inject stale metadata and require detection before a name map is retired |
| 06 | S6, P1 | Review `e5e337667` against current main. Own integration of the narrow witness only | Rerun descriptor, HIR and wrapper controls. Refuse unstable globals, pinned storage, `beginprogram` and unsupported operators. Confirm unchanged emitter selection |
| 07 | H5, P1 | Extend the certificate to stable runtime bounds, array extents and interference after 06 | Refuse reset, trapping residual, escape, unstable bound, width mismatch and observed intermediate writes. Preserve stalls, zero trips and negative final values. No emitter switch yet |
| 08 | H6, P5 | Specify typed callee dependencies and extend [early-return evidence](2026-12-26-152418-verify-return-coverage.md) | Accept a discharged chain. Corrupt an early return, invalidate a nested dependency and exercise recursion. No unconditional result from an unknown, bounded or circular premise |
| 09 | H7, H8, C4 | Inventory semantic bypasses and consumers using the architecture row format | Count reached consumers and legacy paths. Suppress one producer and detect lost coverage. Separate legitimate syntax visitors from semantic reconstruction |
| 10 | T1 | Own contract parsing, omission provenance, formatting and tooling fixtures | Round-trip both asymmetric forms, single and paired brackets, inversion, nested indexing and watchdogs. Reject explicit double tautology and malformed sides |
| 11 | H3, T2–T3 | Define shared conditional effect queries and current-frame lookup | Check nested frames, indirect calls, nonreturning paths and cleanup. An opaque callback must not become proof of purity. Reuse existing HIR evidence |
| 12 | E1–E2 | Own environment registry, declaration grammar and dependency resolution tests | Explicit and inferred interfaces, precedence, aliases, duplicate and absent rows, cross-target selection, ordinary identifiers. Reject a replacement defining its own required surface |
| 13 | F1–F3 | Profile larger Briev graphs with source-bound compiler identity | Cold and warm, leaf and public edits, unchanged rebuild and missing candidate added. Reject a stale result or an improvement confined to a tiny graph |
| 14 | F8–F9, C6 | Capture Cargo unit reports and linker timings for repeated compiler edits | Compare clean, unchanged, CLI and analysis edits. Retain all test counts. Reject claims based only on CLI edits or simultaneous machine load |
| 15 | S5, V1–V4 | Own the [bug ledger](../../BUGS.md) and historical reproduction matrix | Reconcile auxv with [scalar evidence](2026-12-26-164912-auxv-range-failure-triage.md). Classify all 12 unverified headings with hardware, revision and results. A missing device cannot close a report |
| 16 | H4, P2, P6 | Measure allocations, collection costs and potential arena reuse on unrelated programs | Compare linked output and allocation counts. Escaping, retained, pinned, shared or ambiguously owned storage must block unsafe reuse. Reject a change with no repeatable benefit |

## Integration order

```mermaid
flowchart LR
    W05[05 representation audit] --> W01[01 RBV width repair]
    W02[02 lexical identity] --> W03[03 native joins]
    W04[04 carried values] --> W07[07 full loop proof]
    W06[06 narrow witness] --> W07
    W07 --> P1[P1 counted emitter trial]
    W11[11 effect summaries] --> W08[08 callee evidence]
    W08 --> P5[P5 verified call consumers]
    W11 --> E3[E3 provider checks]
    W12[12 registry] --> E3
    W10[10 contracts] --> T5[T5 effect obligations]
    W11 --> T5
    W13[13 import measurements] --> F4[F4 typed reuse trial]
    W14[14 build measurements] --> C6[C6 dependency decision]
    W16[16 allocation evidence] --> P2[P2 reuse trial]
    W09[09 inventory] --> H7[H7 retirement gates]
    W15[15 ledger] --> V[Combined qualification]
```

Arrows constrain integration of dependent claims. Workers may build red tests before a predecessor lands. Agree identity and representation interfaces before editing shared definitions. Worker 05 reports the first divergence to 01 but does not edit the same emitter. Workers 06 and 07 stack in that order. Workers 10 and 12 serialize parser and vocabulary changes through the integrator. Worker 09 owns inventory records, each producer owner supplies coverage. Keep the rejected [guard draft](2026-12-26-160023-native-guard-shadowing.md) and broader unproved guard matcher out of integration.

1. Reconcile upstream without discarding local work. Integrate independently verified fixes, rerun the failing fixtures on the combined revision and update ledger dispositions. Do not mark an issue resolved from a workaround.
2. Integrate proof producers before their consumers. For each new inference compare results with the reference and demonstrate a negative control. Keep PE-6 call-result publication disabled until all needed dependencies hold.
3. Stage parser work with explicit unsupported diagnostics wherever downstream support is incomplete. Enable language features only end to end. Preserve current system linkage until its replacement has proven target coverage.
4. Isolate performance experiments from competing builds. Integrate a profitable consumer only after the actual emitted-artifact experiment, semantic gates and matched before/after runs.

## Subsequent batches

| Batch | Inputs | Work and exit condition |
|---|---|---|
| B. Semantic authority | 02–05, 08, 09, 11, 16 | Complete H1–H8 and C1–C5 per migrated family. Establish transitive summaries and versioned logical regions. Require independent failure detection before removing redundant consumers |
| C. Visible guarantees | H1–H6, C3–C5, 10–12 | Deliver T1–T10 and E1–E8 in slices. Test both logic and physical allocation directions, bounds refusal, provider replacement, one-time cleanup and maintained laws before migration |
| D. Feedback | 13–14 and valid dependency evidence | F1–F10 and C6. Choose the most expensive measured boundary, test one reuse layer at a time and preserve cold-build equivalence. Retire a failed experiment with reasons |
| E. Runtime | Complete proofs per consumer | P1 first, then P2–P9 in measured order and P10 after each change. Recheck linked artifacts, forced devices and independent geometries |
| F. Qualification | Every integrated batch | S7–S8 and V1–V6. Maintain an application and target matrix with explicit skipped, unavailable, failed and verified rows. Repeat before a release claim |

## Evidence protocol

**Correctness.** For every implementation use a fresh dated plan, baseline revision and positive control. Save the original failure, a passing counterexample to overbroad rejection and a deliberate failure of the gate itself. Record disproof in the implementing commit. Run the focused suite, `bash scripts/gate.sh quick`, complementary compiler-library conformance, Cargo build and Praetor on changed source directories. Verify optimized and unoptimized IR, interpreter parity and relevant target obligations. Kani remains opt-in. Before pushing shared analysis run `bash scripts/gate.sh full` on the combined revision. A stale tool or artifact invalidates the dependent result.

**Performance.** This scheduling record makes no performance change. The [complete historical table](2026-12-26-155304-native-readiness-and-proof-roadmap.md#runtime-evidence) and [fallback study](2026-12-26-153929-accelerator-cpu-fallback-ssa.md) are context only. Each performance implementation plan must include the complete current-commit baseline before edits and matched after table from a clean `cargo build --release` and `bash benchmarks/build_and_bench.sh --runtime`. Pin sources, target, toolchain, flags and inputs. Exercise actual generated IR before implementing, link with harness flags, verify output across a print boundary and interleave reference, experiment and C runs. Inspect linked code. Investigate regressions against the locked baseline using `bash benchmarks/compare_baseline.sh <name>`. Publish no timing without same-revision and same-geometry correctness.

**Fallback.** Test two geometries and runtime bounds, positive and rejected paths, full observed outputs, host and forced Vulkan execution. Preserve cleanup and device invalidation. Do not infer a GPU win from the CPU experiment. A real device test is required when changing generated addressing, masks, swizzles or decoding.

**Latency.** Retain per-unit and linker data alongside [pilot measurements](2026-12-26-173155-blood-performance-baseline-probes.md). Pin compiler binary and source. Report repeated medians, spread, phase counts, peak memory and edit type. Try profile changes, failed lookups, dependency replacement and compile-time input changes. Any cold/warm difference in obligations or behavior disqualifies reuse.

**Applications.** Require the [Rubedo protocol](2026-12-21-185649-rubedo-inference-qualification.md) and the original RBV interaction alongside reduced controls. Record model, driver, runtime, device, build, input and revision identities. Separate bounded evidence from unrestricted proofs and simulated clocks from live scheduling.

**Handoff.** Each worker returns base and candidate commits, changed surfaces, commands, observed counts, red and green evidence, untested paths and artifacts. The integrator checks overlap, preserves formatting and unrelated changes, reruns dependent gates, records before/after bypass counts and updates relevant architecture comments and guides. Keep evidence outside the checkout and remove only regenerable scratch outputs owned by that assignment after integration review.

- 2026-12-26T19:58:28+01:00 — Documentation delivered with eight tracks, 66 unique IDs and 16 assignments. Verified the assignment references and offline anchors. The guard example reproduces the open checker failure. SPEC is a compiler vocabulary fixture and quick passed. Keep the programme open for implementation.
