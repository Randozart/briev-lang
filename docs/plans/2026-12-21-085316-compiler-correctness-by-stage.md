---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T08:53:16+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "93621c74f70a036a0a56430e26e907fdcb44bf44"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-115943-hir-authority-and-native-stability.md", "docs/plans/2026-12-20-133740-compiler-feedback-speed.md", "docs/plans/2026-12-21-080427-flash-followups.md"]
---

# Compiler correctness at every stage

## Purpose

Make checked HIR the shared semantic authority and preserve its guarantees through target lowering, optimization, caching and execution.

## Approach and alternatives

Transfer one decision at a time, beginning with integer literal casts. Verify each producer and each consumer independently before retiring the old path.

- A simultaneous rewrite would obscure the first divergence. Permanent dual ownership would let semantics drift again. Keep each comparison path only until its explicit retirement test passes.

## Scope and documentation

Next compiler priority, from source fidelity to observable output. This decision record schedules implementation and qualification. It changes no compiler behavior.

This is the next compiler priority. It continues the [HIR authority plan](2026-12-15-115943-hir-authority-and-native-stability.md)
and [checked handoff](2026-12-15-165012-checked-hir-handoff.md).
Keep the [feedback targets](2026-12-20-133740-compiler-feedback-speed.md)
and [measurement work](2026-12-21-080427-flash-followups.md) active.
Address a blocking regression in the stage that owns it. Preserve all earlier
plans as historical records.

## Starting evidence and limits

At `93621c74f`, the parser produces the AST first. That ordering is useful.
The problem is how many later consumers independently decide what it means.

- [Build](../../src/compile.rs) can check body contracts before the final
  layout and component rewrites. It subsequently calls
  [lower_checked_typed](../../src/hir/lower.rs) and hands the checked
  program and AST to [analysis](../../src/backend/mod.rs). Trace build,
  check, test, interpreter, imported accelerators and generated code
  separately before assuming identical behavior.
- [Typed verification](../../src/hir/verify.rs) checks some facts only
  when present. A cast with an unknown source can pass. The presence of
  a route does not establish that it is the correct route. A missing graph
  edge can also mean a legitimate width refinement.
- The [corpus audit](../../tests/hir_unsupported_audit.rs) reported 275
  parsed files and zero unsupported expressions or statements. It skips
  failed reads, lexes and parses. The [negative suite](../../tests/hir_verify_negatives.rs)
  passed eight tests. Neither result measures completeness of proof facts.
- A single wasm32 literal probe saw 65 paired native statements, zero
  paired fallbacks and 15 operand adapter attempts. Attempts are neither
  unique programs nor necessarily completed conversions.
  [LLVM expression emission](../../src/backend/llvm/emit_expr.rs) still
  reconstructs AST shapes and resolves casts. A shared emission helper
  corrected explicit wide literals. Uncast literals remain a known gap.
- Prior quick manifest `20261221T073331Z-3b2cfb9904c6` recorded 4,746
  passes on the staged batch before commit. Complementary conformance
  passed separately. Treat this as history. Re-establish the baseline on
  the exact implementation parent before drawing comparisons.

### Test the prevention hypothesis

The December 19–20 [bug log](../../BUGS.md) contains 19 distinct issue
numbers in its headings. Count #317 and #334 once each. These are replay
candidates, including already fixed issues, not an open-issue count.

| Hypothesis | Cases | What would have to catch them |
| --- | --- | --- |
| Shared facts could prevent six | #313, #318, #320, #324, #326, #327 | Constant evaluation, binding identity, ordered guards, state requirements, intrinsic effects and resolved collection operations |
| Four more need additional checks | #317, #328, #330, #334 | Resolved extents, address admissibility, initializer compatibility and kernel effect preservation |
| Other stages own nine | #312, #314, #315, #316, #319, #325, #331, #332, #333 | Prelude and import resolution, emitted widths, grammar, inductive proofs, formatting, consumer assumptions and rendering |

For each case, record the original reproducer, known-good control, earliest
wrong fact, expected failure site and independent output oracle. Run the
pre-fix revision in isolation where practical. Otherwise inject the same
wrong fact at its producer and label the result as a simulation. Track
**prevented**, **detected before emission**, **detected by execution**,
**escaped** and **unreproduced** separately. Give each case one outcome
and retain the denominator. A rejected valid program is a failure.
Credit prevention only when the old invalid state can no longer be
constructed through the supported interface. A passing regression alone
earns no prevention credit. Publish the replay table even if the estimate
fails. #332 includes a consumer assumption and #333 includes renderer
behavior. Neither should inflate the claimed compiler benefit.

## Stage contracts

| Boundary | Required output | Response to missing evidence |
| --- | --- | --- |
| Source to syntax | Original bytes, tokens, trivia, spans and dialect, with expansion origins | Diagnose malformed syntax at its source and retain recovery information |
| Syntax to semantic HIR | Resolved declarations, binding identities, typed operations, contracts and explicit unresolved obligations | Resolve before the relevant consumer or report a source error |
| HIR to proof and planning | Checked revision, effects, ownership, path conditions, proof outcomes and their assumptions | Preserve guards or decline optional rewrites. Enforce required obligations |
| Planning to target lowering | Legal target choice, value representation requirements, ABI and permitted conversions | Use a validated alternative or issue a target diagnostic |
| Lowering to artifact | Validated value uses, control flow, memory operations and external interfaces | Stop publication of invalid output and identify the first inconsistent stage |
| Artifact to execution | Reproducible observable results for the selected target and inputs | Save a reduced failing example and its evidence |

A revision identifies the actual program and semantic inputs used for a
decision. Scope IDs to that revision. Reuse an existing identity when it
already supplies this guarantee. A rewrite either preserves a fact with
an explicit reason or invalidates it and its dependents. Never reuse
a proof because a spelling, source line or register number still matches.

Keep syntax and source spans available for diagnostics and source tools.
Allow target-dependent facts to remain symbolic until target selection.
Require every fact needed by an operation before consuming it. Preserve
the distinction between invalid source, unsupported target, proof unknown,
absent optional optimization and internal compiler inconsistency. Only
request an explicit strategy or ambiguity declaration when genuine user
intent is missing. A compiler's lost fact is a compiler defect.

Briev has no canonical layout. Preserve observable effects, including
ordering, termination, volatile accesses, FFI, reactor behavior and the
properties exposed by frame queries. Honor precisely the constraints of
strategy keywords, metadata and ABIs. Permit elimination of unobserved
values and storage. Keep ordinary accessors and stdlib extensions ordinary.
No algorithm, project, type spelling, receiver name or entry name selects
a compiler shortcut. No syntax change is proposed.

## Delivery sequence

### M0 · Establish evidence and assign ownership — P0

1. Trace the frontend and backend entry points above. Record each fact's
   producer, revision, consumers, last legal mutation, fallback reason,
   current tests and intended retirement test. Include plugins, macros,
   layout, specialization, generated declarations and process stdlib.
2. Extend the [coverage work](2026-12-15-123806-llvm-hir-coverage-report.md).
   Count discovered, read, parsed, rejected, lowered, checked and executed
   units. Separate source reconstruction for display from semantic
   decisions, operand attempts from successful adapters, and native
   statements from whole-body fallbacks. Count missing types, unresolved
   bindings, unresolved casts and proof skips by reason and target.
3. Reconcile the census with the input manifest. Pin the known parsed
   fixture set at the baseline, explain additions and removals, and
   require positive counts per exercised stage. A deliberately omitted
   file, forced fallback, stale revision and empty input must each fail
   for the intended reason. Keep results deterministic under reordering.
4. Save an external baseline with source tree, toolchain, flags, target,
   fixture list, timings and gate manifests. Record the first replay
   rows for #313, #314, #318, #327 and #334 plus the wide literal probe.

**Exit** — Another worker can reproduce the counts, identify the first
stage owning a bad fact and distinguish skipped work from a successful
check. Do not block unrelated test construction on completing the census.

### M1 · Carry one integer literal from source to machine code — P0

Use [wasm32 parity](../../tests/wasm32_parity.rs) as the first vertical
slice. This tests the entire approach on a defect already reproduced.

1. In [HIR cast resolution](../../src/hir/cast_paths.rs), distinguish
   a direct exact literal and its sign from an expression evaluated at
   an existing width. Record the conversion kind, signedness and required
   range in the checked program. Resolve native word size from the target.
   Keep the literal payload's implementation limits explicit.
2. Verify the source, destination and ordered conversion steps against
   the active universe and graph. Preserve named refinements without a
   graph edge, user conversions, bit assertions and actual runtime casts.
   An absent source or a stale but nonempty route must fail when needed.
3. Have contract evaluation, interpreter and LLVM lowering consume the
   same decision. Compare AST compatibility mode with HIR and an
   independently calculated expected result. Remove backend re-derivation
   for this family once the consumers agree.
4. Inventory uncast constants in the standard float conversion helpers
   and other affected libraries. Select exact carriers or proven portable
   computations, retain their contracts and exercise them on both word
   sizes. Then diagnose unrepresentable plain literals at the semantic
   boundary. Never exempt a file or silently change arithmetic wrapping.

| Probe | Required observation |
| --- | --- |
| `4294967296 as Int64` and `(-4294967297) as Int64` | Exact signed values on native and wasm32 |
| `(-2147483648) as Int32` and `4294967295 as UInt32` | Both endpoints accepted |
| `128 as Int8`, `4294967296 as UInt32`, `(-2147483649) as Int32` | Source diagnostic with the failing domain before output |
| Direct cast versus cast after arithmetic | Only the direct literal inherits the chosen width |
| Float precision, bit assertions, nontrivial conversions | Existing semantics and conversion order preserved |

**Exit** — Reproduce the original exit 41 versus expected 7, recover 7
in both modes, check optimized output and browser behavior, and show that
a corrupted route and an out-of-range value fail independently. No
remaining semantic AST fallback for the migrated cast family. The broader
plain-literal check stays open until the three previously failing webstack
cases and standard library controls pass.

### M2 · Put verification and analysis on the same HIR — P0

- Start from [pipeline](../../src/pipeline.rs) and the existing checked
  constructor. Retain the frontend AST for syntax expansion. Establish
  a checked revision before body verification. If a later plugin,
  specialization or layout rewrite changes meaning, rebuild affected
  facts and recheck affected obligations before code generation.
- Migrate lexical binding IDs and scope order first. Follow with constant
  expressions, fixed extents, ordered condition tables, pattern bindings,
  collection receivers, call effects, state parameters and ownership.
  Cover contracts, global initializers, methods, closures and generated
  bodies as well as ordinary statements. Avoid cloning whole HIR trees
  per owner or per proof.
- Use the same control-flow semantics for the body verifier, interpreter
  and lowering. Preserve first-match exclusions, early exits and
  convergent transaction semantics. #319 requires real induction support.
  Represent initiation, preservation and exit obligations separately.
  Keep unknown results visible. Never improve proof counts by dropping
  obligations, weakening contracts or treating an unknown as proved.
- Preserve path-sensitive software `hold`. Establish required assignments
  before observation, reject a conflicting write on an overlapping path,
  and allow an exclusive path. Keep simultaneous firing classification,
  barriers, regional writes and observable host effects explicit.
- Compare proof reports by obligation identity and outcome, including
  skipped and disproved cases. Test a late edit that changes a proven
  bound, a shadowed name, a genuine global read, an impure call and an
  omitted branch. Require source-level diagnostics for user errors.

**Exit** — Build, check and test agree on the shared semantic inputs for
equivalent configurations. Every migrated consumer takes a checked
revision. No stale fact survives the mutation suite. A report names
each residual adapter, owner and retirement condition. Retire the AST
opt-out only after all semantic users migrate and independent execution
checks replace its coverage.

### M3 · Make target values carry their own representation — P0

Start in [LLVM](../../src/backend/llvm/mod.rs) with the ABI crossings in
#314 and #331. Extend existing typed register and builder facilities
before considering a separate target IR. Avoid another whole-program
representation unless experiments show a concrete missing invariant.

1. Give each function its own value identities. Associate the emitted
   machine type, semantic type, proven alignment, provenance and relevant
   lifetime with the value. Distinguish an address, a handle, an aggregate
   and a scalar even if their physical widths happen to agree. Preserve
   values that require no storage.
2. Check construction and use of arguments, returns, field projections,
   loads, stores, joins, calls, state slots and foreign boundaries.
   Require explicit conversions at representation changes. Verify that
   definitions dominate uses, join inputs agree, and a reset cannot
   invalidate a still-live parameter or revive another function's facts.
3. Migrate one producer and **all** its readers together. Compare old
   and new channels on real IR, then remove the redundant name-keyed
   map and reset logic. Derive representation through the target,
   type universe and casting graph. Keep physical choices local.
4. Force a wrong operand width, recycled name, incompatible join,
   malformed raw address and incorrect foreign signature. Check rejection
   at construction and retain independent LLVM module verification.
   Test two representations of one semantic type, a pinned ABI value,
   an elided value and a storage query that must not materialize it.

**Exit** — #314 and #331 execute on their original targets, #328 rejects
an array as a raw address, emitted IR verifies across shipped triples,
and the migrated operations cannot consume an untyped textual register.
Track uncovered operations explicitly. The existing width budget stays
in force.

### M4 · Validate transformations and accelerator boundaries — P0

For each rewrite, name the original operation, consumed proof, assumptions,
preserved observations, invalidated facts and independent check. Use
existing pass inputs and validators. Add proof machinery only where a
specific transformation requires it. A missing optimization proof leaves
the valid conservative route available. A failed mandatory safety check
blocks the invalid artifact.

| First pass family | Required evidence | Deliberate disproof |
| --- | --- | --- |
| Field and dead-code elimination | Live sinks include transitive initializer, method, contract, indexed and externally visible reads | Drop a nested initializer edge and require a mismatch. A disconnected chain stays dead |
| Guard removal and loop lowering | Dominating proof, exact bounds, first-match order, exit and effect preservation | Change a bound after proof or reverse guard order |
| Ownership and arena reuse | Last use, escape, alias, release and exit facts hold on each path | Return a borrowed alias, add an early exit or make ownership conditional |
| Worker scheduling and GPU projection | Complete required reads, writes, regions, order and port directions | Remove the dynamic read or the accumulator loop from #334 while retaining the final store |
| Imported accelerator ABI | Port identity, element width, count, direction, lifecycle and operation mapping agree | Swap two transfer IDs, omit a port or give a buffer the wrong width |

Compare observable dependencies and permitted effects, allowing proved
elimination and fusion. Count equality alone cannot establish equivalence.
For #334 compare standalone and imported execution against an independent
CPU result with distinct inputs and nontrivial indices. Test unsupported
kernels, eligibility decisions and rejected transfers. Require explicit
device execution evidence before crediting a device result. Keep ordinary
Briev accessors independent of any receiver spelling. Follow the
[accelerator inventory](../architecture/accelerator-hir-inventory.md).

**Exit** — Each enabled transformation has a named proof consumer or a
documented reason it needs none, a positive control, a failing mutation
and an equivalent-output check. Reject partial GPU programs. Use a
complete fallback only when the requested execution policy permits it.

### M5 · Track dependencies and reuse checked work safely — P1

Inventory [compiler caching](../../src/cache.rs), the [fixture cache](../../src/test_cache.rs)
and import resolution before adding storage. Build on existing tracking
of present and absent files and environment reads. Distinguish a semantic
revision from the serialized cache key that permits cross-process reuse.

- Trace actual dependency reads for source, resolved imports and aliases,
  search precedence, missing candidates, prelude selection, plugin inputs,
  generated sources, configuration, target features, universe, contracts,
  proof settings, tool versions, flags, runtime and link inputs.
  Scope each to its earliest affected stage. Disable reuse for untracked
  inputs or nondeterministic expansion.
- Start with read-only prediction. Compare each predicted hit with a clean
  rebuild and explain invalidation chains. Enable reuse for one stage
  only after agreement. Version entries, publish atomically and reject
  stale, corrupt, partial or incompatible artifacts. Preserve diagnostics
  and proof outcomes across hits. Bound storage and clean only owned,
  reproducible entries.
- Mutate one input at a time, including a newly appearing higher-priority
  import, alias change, deleted dependency, config-only edit, changed
  plugin, proof budget, target switch and concurrent interrupted writer.
  Pair these with a no-op rebuild and an unrelated edit. Exercise #312
  and #315 independently of cache hits. Correct resolution comes first.

**Exit** — No stale hit in the matrix. Clean and incremental builds agree
on diagnostics, obligations, interfaces and observable results. Demonstrate
actual hits and bounded rebuild scope. Reject a speed claim if validation
cost erases the measured benefit or any applicable check disappears.

### M6 · Make differential execution routine — P1, start fixtures in M0

Extend [frontend generation](../../tests/fuzz_frontend.rs),
[backend generation](../../tests/fuzz_backend.rs) and
[interpreter parity](../../tests/interpreter_corpus_parity.rs).
Generate bounded, well-typed programs with satisfiable contracts and
observable outputs. Keep invalid-source generation separate. Include
nested values, shadowing, guard ordering, loop exits, ownership, explicit
strategies, permitted layouts, worker effects and device transfers.

1. Run deterministic seeds on the interpreter, native reference and
   optimized native paths. Compare wasm32 and device execution only
   where supported. Add equivalent-source pairs and vary allowed
   optimization budgets. Keep independent hand-computed cases to catch
   defects shared by interpreter and compiler.
2. Compare exit status, ordered output, relevant state transitions,
   observable memory and contract outcomes. Use target-specific expected
   results for target-sized integers and ABI differences. Apply the
   declared floating-point policy. Compare allowed traces or invariants
   for concurrency. Never require incidental storage equality.
3. Distinguish build refusal, unsupported feature, timeout, trap, wrong
   result, missing tool and unavailable hardware. Record seed, minimized
   source, target, toolchain, flags, proof settings, input, failure class
   and first differing stage. Reduce declarations, statements and values
   while retaining validity, the original discrepancy and execution lane.
4. Seed the checker with known bad output, a shared wrong result, an
   empty lane and a timeout. Require correct classification. Promote each
   confirmed defect to a small deterministic regression and log it in
   [BUGS.md](../../BUGS.md). Keep generated binaries and bulk traces out
   of version control.

**Exit** — A clean checkout can replay each minimized case. Every required
lane has a positive executed count or an explicit unresolved obligation.
Pin a small deterministic selection in quick after measuring cost. Run the
larger rotating corpus in full or scheduled checks with recorded seeds.

### M7 · Preserve syntax and source origins — P2

Start with [the formatter](../../src/formatter.rs) and
[parser round trips](../../tests/ast_parser_roundtrip.rs). Compare a
lossless token stream with trivia against a full concrete syntax tree on
#316 and #325. Choose the smaller design if it preserves nested edit
boundaries, diagnostics and source identity. Measure parse time and peak
memory before retaining another tree in normal compilation.

- Preserve comments, whitespace, delimiters, original dialect and source
  ranges. Map macro expansions and generated declarations back to their
  origin. Keep optional syntax choices available to source tools.
- Separate untouched byte-for-byte reconstruction from intentional
  formatting. Verify format idempotence, parseability, comment attachment
  and normalized semantic equivalence, including tail returns, optional
  terminators, long operator chains, nested expressions and formatted
  source. Include malformed-input diagnostics and a recovery control.
- Require explicit decisions for grammar changes. Keep formatting edits
  from other sessions intact. Do not retain source trivia in semantic
  caches unless it affects the requested result.

**Exit** — Unedited source round-trips exactly, formatter output reparses
and stabilizes, source positions survive expansion, and no new syntax
restriction is introduced.

## Parallel work and integration

Use DeepSeek V4.1 Flash for independent implementation and review batches
through the existing delegation workflow. Supply selected public compiler
excerpts, tests and diagnostics. Keep private sibling projects, local logs,
credentials and model inputs local. Assign one owner per shared file per
wave. The integrator reviews proof assumptions, resolves overlaps, runs
local gates and records results. Rebase dependent work on the integrated
revision before qualification. A worker's report alone cannot turn a gate
green.

| Wave | Concurrent assignments | Integration dependency |
| --- | --- | --- |
| 1 | M0 counts and disproofs, M1 literal fixtures and stdlib inventory, M3 width reproductions, M4 GPU controls, M6 replay design | Agree on the evidence format and freeze the original fixtures |
| 2 | M1 checked cast plan, M3 value construction, M4 independent effect checks, M5 input tracing, M6 reducer | M1 owns shared cast sites. M3 integrates through the reviewed interface |
| 3 | M2 proof and binding consumers, M3 ABI migration, M4 pass validation, M5 predicted hits, M6 execution matrix | Require checked revision identity before proof reuse or cache writes |
| 4 | Retire proven adapters, qualify cache reuse, measure M7 approaches, finish historical replays | Merge by consumer family after independent controls and combined gates |
| 5 | Cross-target qualification, full regression suite, documentation and performance review | Close only verified rows. Record remaining hardware or proof gaps |

Start with **M0 and the M1 reproducer**. Limit parallel builds to available
CPU, memory and disk. Serialize device timings and controlled performance
comparisons. Stop a migration on an unexplained difference, reduce the
case, fix its owner and rerun affected checks. Retain the previous verified
route for unmigrated consumers. Do not introduce permanent compatibility
flags or silence diagnostics to finish a wave.

## Verification and release criteria

### Per change

Follow [AGENTS.md](../../AGENTS.md) and its per-commit checklist. Create a
dated implementation record for each independently landed slice, linked
to this plan. Capture the parent revision, intended change, experiment,
falsifier and affected documentation before editing. Run the new test
against the old behavior or deliberately break the new invariant. Preserve
the observed failure and positive floor in the commit message. Review the
entire diff including assumptions, match arms and unchanged fallbacks.

For code, run `cargo build` without new warnings, Praetor on every changed
source directory, `bash scripts/gate.sh quick` and the complementary
compiler library conformance selection from AGENTS.md. Record baseline
diagnostics and changes separately. Run focused HIR, proof, lifetime,
ABI, IR and execution tests for each migrated family. Run Kani for
safety-critical changes. Use [cross-target IR](../../scripts/cross_target_ir.sh)
and [output checks](../../scripts/cross_target_output.sh) where applicable.
Exercise both emitter modes during migration. Run the full gate before
pushing shared analysis and before declaring this program complete.

For GPU addressing, masks, swizzles or decode, require device correctness
at real geometry before push. Compare kernel-selecting variants under the
repository's paired gate. Keep a missing device result open. Never count
host fallback or a timing-only run as device qualification.

### Performance and evidence

This plan authorizes correctness work and defines the measurement protocol.
No production speed change or benchmark win is claimed here. Before any
optimization, capture **all** runtime benchmark rows from a clean release
build of its exact parent using the repository benchmark protocol. Include
the complete before and after tables in that slice's dated record. Use the
locked [baseline](../../benchmarks/BASELINE.lock) to investigate regressions.
Test a hypothesis on actual generated IR before changing code generation.
Verify observable equality across print boundaries and inspect the linked
optimized binary. Interleave matched Briev, experimental and C runs.
Keep hardware, flags, inputs and geometry fixed and report dispersion.
Preserve faster defaults without requiring strategy keywords.

Track clean, warm, no-op, leaf-edit, dependency-edit and config-edit
compilation separately from test execution. Include peak memory, artifact
size, cache hits, work repeated per owner, stage time and executed test
counts. Retain the existing goals of warm quick under two minutes, full
execution under six minutes and a small release LLVM build under 100 ms.
Report unchanged native fixture time against its historical 22 ms reference.
Rebaseline on the same host. These are goals, not current measurements.
A reduced test selection, changed workload or stale artifact invalidates
the comparison. Investigate every reproducible regression before rollout.

### Documentation and completion

Update [backend contracts](../architecture/backend-contracts.md),
[backend architecture](../architecture/backend-architecture.md), the
[accelerator inventory](../architecture/accelerator-hir-inventory.md)
and [proof doctrine](../architecture/proof-vs-shape.md) alongside relevant
structural changes. Refresh outdated HIR module comments as their owners
move. Retain rationale, provenance and retirement conditions. Add a
dependency and source-fidelity record when those interfaces stabilize.
Update [SPEC](../../spec/SPEC.md), examples, tutorial and highlighter for
any approved user-visible language change. Never imply proposed behavior
already ships.

For each milestone, append dated evidence in its implementation record
with the tested tree, commands, actual counts, negative controls,
before/after measurements, outstanding obligations and commit references.
Keep complete logs outside the source tree. Record planned, verified,
failed, blocked and retired states separately.

- [ ] Every stage has a named producer, consumer, invariant and disproof.
- [ ] The 19 replays have individual outcomes and independent controls.
- [ ] Required HIR facts are checked for the consumed revision. Remaining
      syntax adapters cannot silently decide semantics.
- [ ] Emitted value and transformation checks cover the agreed operations,
      including cross-target, ABI and real-device obligations.
- [ ] Incremental and clean results agree. Generated failures reduce and
      replay. Source preservation and formatting meet separate contracts.
- [ ] All required gates are fresh for the integrated tree. Performance
      deltas, unresolved evidence and remaining work are explicit.

## Results and change history

- 2026-12-21T08:53:16+01:00 — Created the priority plan at `93621c74f`.
  All implementation milestones are pending. No existing decision is
  superseded. Link future amendments and successor decisions by date.
