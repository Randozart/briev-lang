# Briev compiler roadmap

**Programme opened 26 December 2026.** The first deliverable is a compiler that preserves the identity and meaning of each value from a guarded declaration through native or WebAssembly emission. That work also supplies evidence needed for faster compilation, stronger contracts and more efficient generated code.

[Execution plan and 16 assignments](plans/2026-12-26-195257-native-stability-hir-programme.md) · [HIR and lowering architecture](architecture/hir-authority.md) · [Language design](architecture/semantic-transparency.md) · [Normative SPEC](../spec/SPEC.md)

## Starting point

At `7490e446c` local main was five commits ahead of upstream `ef9edab7d`. The GitHub check found [#335](https://github.com/Randozart/briev-lang/issues/335) and no open PRs. The [bug ledger](../BUGS.md) also has 12 headings marked open and unverified. These are leads, including hardware and toolchain reports. Reproduce before counting them as current compiler defects.

* The loop-header repair in `47fb8268a` passed the combined full gate with 5,810 tests and 28 skipped. Later documentation commits passed quick and complementary conformance. These runs do not cover a future combined revision.
* The early-return controls in `b4e60cf72` improve verifier coverage. They do not prove all transitive callee promises.
* The guarded-binding interpreter repair is present. Four checker and native controls remain ignored. The narrower residual-guard proof at `e5e337667` passed its isolated checks and awaits review and integration. It changes no emitter.
* The [Blood adoption record](architecture/blood-provenance.md) now records finite-state checking and simulated time. SimClock exercises a scheduling model. Live scheduler qualification remains outstanding.
* Language decisions in [semantic transparency](architecture/semantic-transparency.md) are settled. Staged features still need implementation and cross-target qualification.

## Order of work

1. **Restore correctness.** Reproduce the RBV width mismatch and lexical binding failures. Establish independent controls, then repair their common mechanisms where the evidence supports that conclusion.
2. **Make evidence reusable.** Give each semantic decision one HIR producer and each physical value a reliable representation. Establish invalidation before expanding optimization or caching.
3. **Deliver vertical slices.** Connect each language feature from source and checking through interpretation, lowering, diagnostics, tooling and negative tests. Start performance and rebuild measurements immediately.
4. **Qualify the combined compiler.** Use real applications, matched benchmarks, forced device paths and clean versus warm builds. Keep an unsupported target visible in the report.

The tracks below overlap. The [integration order](plans/2026-12-26-195257-native-stability-hir-programme.md#integration-order) specifies where work must wait for another result.

## I. Correctness and native stability

| ID | Outcome | Evidence required |
|---|---|---|
| S1 | Repair #335 at the first incorrect representation boundary | AssemBLOCK reproducer and independent Boolean truth-table cases build and run with valid Wasm and native IR |
| S2 | Resolve guarded locals throughout elaboration, checking and lowering | Four ignored controls activated and both branches agree with the interpreter |
| S3 | Audit loop-carried HIR facts | Zero, one and several trips, nested loops, resets and unaffected facts pass |
| S4 | Preserve conditional ownership | Reject possible use after consumption, accept exclusive safe use and independent shadows |
| S5 | Requalify historical findings | Each ledger entry has a revision, reproducer, disposition and hardware availability |
| S6 | Review and integrate the narrow residual proof | Supported witnesses and refusal controls pass on main without selecting new emission |
| S7 | Reconcile upstream and isolated work | Reviewed commit inventory, full gate on the intended revision, explicit remaining drift |
| S8 | Strengthen cross-target IR checks | Verify before and after optimization with a positive module count and a forced invalid case |

## II. Authoritative semantic HIR

| ID | Deliverable | Completion test |
|---|---|---|
| H1 | Stable declaration identities | Shadowing, aliases and operator elaboration resolve the same binding throughout |
| H2 | Versioned values and control flow | Joins distinguish entering, carried, mutated, terminating and skipped paths |
| H3 | Unified transitive effects | Direct calls, callbacks, opaque boundaries and cleanup reach the same summaries |
| H4 | Ownership and lifetime evidence | Reclamation, escape diagnostics and task capture consume the same lifetime facts |
| H5 | Logical access regions | Strided, nested, partially initialized, aliased and device regions retain their roots and extents |
| H6 | Interprocedural proof dependencies | A proven chain is usable, a false, cyclic or unresolved premise cannot authorize removal |
| H7 | Independent transformation verification | Deliberately corrupt a premise at the consuming pass and observe the correct refusal |
| H8 | Inventory of bypasses and consumers | Count producers, remaining AST reads, name lookups, duplicates, unused facts and unsupported paths with coverage floors |

## III. Compiler structure and lowering

| ID | Deliverable | Completion test |
|---|---|---|
| C1 | Carry representation with each emitted value | Width, semantic identity and actual definition agree across calls and joins |
| C2 | Bound emission state to its function | Repeat register spellings in neighboring functions with differing widths without contamination |
| C3 | Centralize representation selection | ABI, Boolean, integer, float, aggregate destination and addressability controls preserve value-specific layouts |
| C4 | Separate legality from target selection | Backends consume checked decisions and explicitly decline unsupported realizations |
| C5 | Independently verify lowering | Dominance, widths, alignment, initialization, provenance, resource and host/device obligations survive optimization |
| C6 | Measure Rust dependency boundaries | Retain per-unit and linker evidence before proposing a crate split. Reject added complexity without repeated gains |

## IV. Semantic transparency

| ID | Language delivery | Acceptance |
|---|---|---|
| T1 | Restore `[[post]` and `[pre]]` consistently | Preserve `[pre]`, inversion, nested brackets, watchdogs and omission provenance through round trips |
| T2 | Current-frame `::Property` | Resolve nested callable versus ordinary block correctly and reject absent receivers |
| T3 | Semantic `::Effects` | Expose input-dependent effects, including nonreturning paths |
| T4 | Physical descriptors | Distinguish an eliminated allocation from a backend-introduced heap temporary |
| T5 | Contracts and external `check` | Both reject the same violated guarantee, including through an imported helper |
| T6 | Ownership and lifetime reflection | Retain logical relationships when physical storage disappears |
| T7 | Region predicates and access sets | Both predicate spellings agree. Shadowed declarations remain distinct |
| T8 | Resource upper bounds | Cover nested calls and concurrent lifetimes. Unknown usage cannot certify a limit |
| T9 | `$when`, `$foreach` and `$hold` | Changed membership and specialization invalidate affected checks and maintained laws |
| T10 | Explanations and structured output | Text and JSON report the actual proof, refusal and selected implementation |

## V. Environments and task lifetime

| ID | Language delivery | Acceptance |
|---|---|---|
| E1 | `environment.dbvl` | Explicit and inferred interfaces, configuration precedence, missing and ambiguous target rows |
| E2 | `env clock: Clock;` | Alias-independent resolution, ordinary identifiers preserved, no implicit namespace |
| E3 | Provider verification | Reject stronger preconditions, weaker guarantees, retention violations and unsupported capabilities |
| E4 | Instance substitution | Two instances can use different providers without capturing private imports or sharing stale evidence |
| E5 | System linkage migration | Verify target and ABI parity before converting sources and retiring `#System`. Preserve `#Link<name>` and PascalCase intrinsics |
| E6 | Complete the ownership algebra | Prove visible borrow, consume, owned result, returned view and shared policy cases, record opaque trust |
| E7 | Conditional `defer free` | Pending cleanup runs exactly once across consumption, transfer, shadow and early exit |
| E8 | `scope` cancellation | Join outstanding cleanup before releasing captures. Test blocked children, failures and foreign-call boundaries |

## VI. Compilation and test feedback

Keep compiler development latency separate from the time Briev users wait for their own builds. The [pilot](plans/2026-12-26-173155-blood-performance-baseline-probes.md) attributed about 94 of 117 ms to import resolution and typing and about 7 ms to final HIR phases. The binary was fingerprinted without an independently established source revision. One shared-host Cargo pilot measured 192.53 s clean, 0.40 s unchanged, 1.73 s for a CLI edit and 16.42 s for an analysis edit. Repeat before selecting a reuse boundary.

| ID | Experiment | Required control |
|---|---|---|
| F1 | Profile larger import graphs | Pin compiler revision, graph size, phase counts, memory and cold/warm state |
| F2 | Cache parsed modules | Source, dialect and parser changes invalidate results |
| F3 | Reuse resolution | Adding a missing higher-priority candidate changes the resolution |
| F4 | Reuse typed HIR | Late transformations and changes in resolved dependencies force fresh typing |
| F5 | Cache verified summaries | Reprove changed guarantees, distinguish unchanged interfaces from inlined bodies |
| F6 | Cache compile-time evaluation | Track permissions, budgets, target, effects, files, missing inputs and provider |
| F7 | Investigate reusable native units | Proceed only where LLVM or linking dominates. Compare linked output and execution |
| F8 | Profile Cargo and linker | Repeated analysis edits on an idle host with unchanged and CLI controls |
| F9 | Reduce redundant test builds | Same selected tests, devices, verifier obligations and freshness checks |
| F10 | Evaluate a resident compiler | Warm results equal fresh processes after graph edits, session isolation and bounded memory |

## VII. Runtime performance

The [recorded release sweep](plans/2026-12-26-155304-native-readiness-and-proof-roadmap.md#runtime-evidence) at `e8470a3a5` covered 44 rows, including 38 timed comparisons. Briev used less CPU time in 21, C in 17. A separate [linked experiment](plans/2026-12-26-142705-pe6-and-compiler-measurement.md) reduced one CPU fallback from 0.901788 s to 0.171803 s, about 5.25×. The sweep's C comparison was 0.105660 s. This estimates an opportunity and says nothing about shipped GPU throughput.

| ID | General mechanism | Evidence before selection |
|---|---|---|
| P1 | Counted accelerator CPU fallback | Progress, guards, runtime extents, effects, counter visibility, stalled and nonpositive cases, linked benefit and forced-device parity |
| P2 | Allocation elimination and arena reuse | Escape, lifetime and last use plus actual allocation counts |
| P3 | Reduce memory traffic | Alias and interference proofs with observable accesses preserved |
| P4 | Loop transformations | Valid induction, range and progress facts on every continuation |
| P5 | Interprocedural optimization | Discharged result and effect dependencies, including early exits |
| P6 | Aggregate destinations | ABI, overlap and ownership proofs for direct construction and scalar replacement |
| P7 | Synchronization and ordering | Equivalent observable ordering across interacting workers and foreign calls |
| P8 | Residency and transfer reduction | Prove validity and invalidation on both host and device before pricing alternatives |
| P9 | Floating-point transformations | Exactness proof or applicable permission under `exact`, `approx` and sequential constraints |
| P10 | Requalify every slower comparison | Full matching before/after tables, interleaved repetitions and a second independent workload per mechanism |

The goal is to surpass C across the suite through general improvements. No benchmark or algorithm spelling may select a compiler path.

## VIII. Verification and applications

| ID | Qualification | Required evidence |
|---|---|---|
| V1 | Interpreter, native Linux and Windows | Same results, failures, cleanup and observable ordering in supported configurations |
| V2 | Wasm, RBV and AssemBLOCK | Bundle validation and actual interaction alongside reduced regressions |
| V3 | Vulkan, CUDA and OpenCL | Forced device identification, output checks, residency transitions and real shapes |
| V4 | Embedded and hardware generation | Target ABI, resource and layout checks plus applicable hardware or toolchain evidence |
| V5 | [Rubedo](plans/2026-12-21-185649-rubedo-inference-qualification.md) | Pinned models, multi-prompt logits, tensor initialization, CPU, mixed and device paths, memory, first-token latency, sustained throughput and soak |
| V6 | Deterministic verification | Generated cases within contracts, replay, shrinking, bounded exploration, simulated time, scheduler integration and mutation controls |

## Release decision

Report each track as pending, reproduced, verified on a named revision, blocked with a specific dependency, or rejected by evidence. Stable native qualification requires no unresolved reproduced native miscompilation in scope, an accounted-for bug ledger and fresh application and target evidence. A skipped device is unverified. A passing model cannot substitute for a live scheduler. Measure retired semantic bypasses and compare before/after latency and runtime with preserved correctness. The programme remains open while required guarantees exist only in the SPEC.
