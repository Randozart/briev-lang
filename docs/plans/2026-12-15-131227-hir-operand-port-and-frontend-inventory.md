---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T13:12:27+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "a012f6e4287f199ada329754ba1b0272a774aafa"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-115943-hir-authority-and-native-stability.md", "docs/plans/2026-12-15-123806-llvm-hir-coverage-report.md", "docs/plans/2026-11-30-233021-plugin-scheduler-ownership.md"]
---

# hir-operand-port-and-frontend-inventory

## Purpose

Use the LLVM coverage report to select and port the first operand family. In parallel, establish which frontend sequencing and plugin dependencies must be preserved before build, check and test share one checked HIR program.

## Approach and alternatives

Measure operand adapter attempts by expression kind, immediate caller and context on fixed fixtures. Choose the first port from the observed counts and the completeness of its HIR facts. Trace the three frontend entry points independently and propose a shared boundary from the recorded differences.

- A debugger trace can establish a private baseline without committing detailed tracing. Add bounded opt-in detail only if repeatable attribution needs it. Prefer reusing a register-level helper over duplicating AST emission semantics; keep the adapter for contexts whose HIR facts are incomplete.

## Scope and documentation

LLVM operand dispatch and its target consumers, plus a read-only inventory of frontend and late-plugin ordering. Update coverage documentation and the HIR migration roadmap through this related plan. Any frontend behavior change requires its own parity slice.

## Verification

- Record source and tool identity, positive work floors, a forced adapter fallback, exact IR and observable output comparisons, and the repository gates for the changed surfaces. Require a pre-implementation experiment for any performance change.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-15T13:12:27+01:00 — Plan created before implementation.

## Starting evidence

The compiler at `a012f6e42` reports 605 paired native dispatches,
zero paired fallbacks, 50 legacy statement visits and 227 operand adapter
attempts for `tests/tier1/iter_chain_multi.bv`. The Webstack generic fixture
reported 96 adapter attempts and the GPU host scale fixture reported 62.
These are emission-event counts. Multiple events may originate from one
source statement, and AST can still be consumed through other paths.
The coverage change preserved byte-identical LLVM IR on those three lanes.

See the [HIR roadmap](2026-12-15-115943-hir-authority-and-native-stability.md),
[coverage report plan](2026-12-15-123806-llvm-hir-coverage-report.md), and
[plugin scheduler plan](2026-11-30-233021-plugin-scheduler-ownership.md).

## 1. Attribute the operand conversions

1. Reproduce the baseline with a fresh compiler and fixed fixture, mode,
   target, config and stdlib inputs. Include the native generic fixture,
   the Webstack generic probe and the GPU host probe. Save commands,
   diagnostics, IR and binary fingerprints outside the repository.
2. Trace the decision in [`emit_hir_operand`](../../src/backend/llvm/emit_expr.rs).
   Record the HIR expression kind, immediate caller, and whether the
   family check declined, native emission declined, or AST conversion
   failed. Keep the totals for the final liveness round so the breakdown
   reconciles with `operand_adapter_attempts`. Compare with the other
   HIR-to-AST call sites to avoid mistaking movement between adapters for
   removal. Treat backtraces as evidence for caller attribution, with
   explicit labels where the debugger cannot resolve a frame.
3. Prove the trace with a supported operand and a deliberately declined
   operand. The supported control must demonstrate native work. The
   declined control must hit the expected adapter exactly where measured.
   Verify that tracing alone leaves emitted IR byte-identical.

**Deliverable:** a ranked table of conversion counts by kind and caller,
with the reason for each high-volume conversion and the fixture that
exercises it. Choose the first candidate by observed use, available HIR
type and binding facts, and the size of the parity surface.

## 2. Port one measured operand family

1. Describe the type, value, evaluation-order and target-width information
   the current AST path supplies. Reuse an existing register-level
   emitter where its contract matches. Route the normal HIR entry point
   through the new arm. Preserve the existing fallback for contexts
   outside the supported slice, and establish eligibility before
   emitting anything.
2. Pin at least one fixture where the selected kind and caller previously
   reached the adapter. Require positive native emission for the same
   case and zero adapter events for that family and context after the
   port. Inspect neighboring adapter and legacy statement counts for a
   reroute. Keep a negative control for the retained fallback.
3. Compare emitted IR before and after, and compare stdout, exit status
   and other relevant effects. Run LLVM verification on the affected
   fixtures and exercise the applicable wasm32 and Webstack paths if the
   shared emitter reaches them. Run quick, complementary conformance,
   build, Praetor, LLVM determinism and the relevant AST/HIR parity checks.
   Run full before pushing changes to shared analysis.

Reject the port if a positive fixture stops exercising the family,
conversion moves to a different AST entry point, observable behavior
changes, or the IR differs without an explained and separately verified
reason. The first slice targets semantic parity. If the measured
candidate calls for a performance change, record all runtime benchmarks
before implementation and test the proposed transformation against
actual generated IR as required by the repository performance protocol.

## 3. Inventory the frontend boundary in parallel

Build a phase matrix for [`compile_program`](../../src/compile.rs),
[`parse_and_check_with_abv` and `compile_to_typed`](../../src/pipeline.rs),
and the [test interpreter](../../src/test_engine.rs). For each, record
input and output of source preparation, import resolution and lockfile
mode, plugin expansion, type checking, lifecycle lowering, software hold,
contract and effect checks, HIR construction, and the next consumer.
Identify which differences are intentional and which still need a probe.

Start with Typed plugin ordering. Build lowers lifecycle laws before
running Typed plugins, test compilation runs Typed plugins before lowering
lifecycle laws, and the check path shown in `parse_and_check_with_abv`
has no Typed plugin call. Confirm significance with one plugin that makes
an observable source change and one lifecycle fixture. Inventory late
plugin edits by the facts they can invalidate. Identify the last phase
where source expansion belongs and the first phase where downstream
consumers can safely share a checked HIR program.

**Deliverable:** the matrix, a proposed common boundary, and parity
fixtures for accepted code, diagnostic locations, a legal early edit,
and a late edit that would leave stale facts. Keep current build,
check and test behavior during this inventory. Use the resulting
boundary proposal to scope the later software hold migration.

## Delegation and evidence

Delegate the read-only operand attribution review and frontend inventory
as separate bounded tasks to local VITRIOL. Record the reported model,
verify each finding against source and the actual probes, and keep logs
in a run directory outside the repository. Keep the first operand port
and the frontend inventory independently reviewable. The larger frontend
migration can start once the phase matrix and parity fixtures exist.

## 2026-12-15 — First port selected

The first implementation slice admits reflection operands whose receiver
already has native family coverage. The existing reflection emitter
accepts either AST or HIR views and retains ownership of layout, type,
and width decisions. Keep pointer reflection on the compatibility route
for this slice because it has a separate address-of dispatch. Keep
receivers without native coverage on the adapter. The larger call family
still reconstructs AST arguments for dispatch and contextual argument
lowering. Simply routing calls through its HIR arm would move the conversion.

The trace, tests and frontend probes are stored under
`/tmp/briev-hir-operands.EHI7mH`. Verify with exact LLVM IR comparisons,
observable output, focused tests and repository quick and conformance
gates. The port changes which view reaches the existing emitter. It does
not introduce a performance optimization or change the language contract.

### Operand baseline by expression kind

The final-round debugger counts reconcile with the existing module report.

| Fixture | Call | Binary | Cast | Reflect | Index | Total |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Native generic | 158 | 46 | 16 | 5 | 2 | 227 |
| Webstack generic | 72 | 15 | 6 | 2 | 1 | 96 |
| LLVM GPU host | 44 | 11 | 6 | 1 | 0 | 62 |

The largest call sites are `emit_let_value` and `emit_term_value_expr`
(85 and 72 call operands on the native fixture). Guard and return emission
account for 43 of the native binary conversions. The native reflection
conversions appear in let initializers (three), a return (one) and a
viewed operand (one). These are adapter entry counts, not inferred reasons
for native decline. Source inspection confirms the old family predicate
omits reflection even though the reflection arm accepts HIR.

### Frontend phase inventory

| Phase or dependency | Build | Plain check | Test |
| --- | --- | --- | --- |
| Parsed and Resolved callbacks, composites, variadics, three desugars | Present | Present | Present |
| Package resolution policy | Build mode, Check mode for check-only build path | Check mode | Build mode |
| Software hold elaboration | Before typecheck | Before typecheck | Before typecheck |
| Target typedef registration before typecheck | Present | Present | No explicit registration at this entry |
| Silicon gate | After typecheck | After typecheck | No call at this entry |
| Lifecycle monitor and Typed callbacks | Monitor before Typed callbacks | Monitor, no Typed callback | Typed callbacks before monitor |
| Watchdog and body checks | Build-specific stage sequence, including watchdog checks and optional body verification | Watchdog and selected frontend checks | Returns typed AST for interpretation |
| Later mutable plugins | Normalized, Verified, Allocated, Provenanced | No corresponding dispatch | No corresponding dispatch |

A Parsed callback that removes an invalid, unused declaration succeeds
under all three commands. The Typed lifecycle probe succeeds under all
three, but build's callback sees `__briev_lifecycle_0`, test's callback
does not yet see it, and plain check does not execute this callback.
Deleting a referenced helper at Typed gives a second discriminator.
Plain check succeeds, build reports invalid emitted IR, and test reports
an undefined function. The three fixtures and command output are retained
in the external evidence directory. These behaviors are recorded for
the next frontend change rather than locked in as required semantics.

First share ordinary preparation through the post-Resolved syntax
expansion boundary, keeping package resolution policy with the entry
point. For the checked boundary, settle Typed/lifecycle ordering and use
the deletion probe to require referential validation after semantic edits.
Changes to bodies or call edges invalidate contract, effect and liveness
facts. Edits to declarations can also invalidate type, ABI and layout
facts. The current HIR build in the backend cannot repair a stale decision
made before a late plugin. Move validation and fact production together
before switching authority to one HIR program.

The local VITRIOL worker, reported as Lapis Occultus, flagged the missing
Typed dispatch and suggested a post-Resolved boundary. It mislabeled
`compile_to_typed` as build. The table corrects that attribution and the
CLI probes independently establish the observed differences.
