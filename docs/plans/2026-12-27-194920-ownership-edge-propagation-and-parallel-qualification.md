---
schema: "codex-work-plan/v1"
created_at: "2026-12-27T19:49:20+01:00"
timezone: "Europe/Amsterdam"
status: "in_progress"
baseline_commit: "e39c5caf9901d60cb7118a70022a45ec7102bcad"
supersedes: []
superseded_by: []
related: []
---

# Ownership propagation and parallel qualification

## Purpose

Execute the approved 16 assignments in dependency order. First prove or disprove missing InteriorAddress downstream wakeups before changing propagation costs.

## Approach and alternatives

Compare HIR worklist against ordered sweeps and explicit late-root expectations. Observe union cost by rule, preserve release and storage evidence and refuse unsound delta shortcuts. Record the current full gate and upstream snapshot separately.

- Prefer exact subscriber wakeups over rescanning all rules. Reject skipping any alias set that gained a root or a new reader.

## Scope and documentation

Change HIR worklist scheduling, retain storage timestamps and the AST sweep as a control. Update BUGS, HIR authority and the roadmap. Preserve all existing rationale and language semantics.

## Verification

- Demonstrate the missed wakeup before repair, test cyclic graphs, quick, conformance, build, Praetor, HIR and AST parity, full before pushing shared analysis. Update HIR authority, BUGS and roadmap.

## Results and evidence

See the dated results below. The delivery index tracks outstanding work.

## Change history

- 2026-12-27T19:49:20+01:00 — Plan created before implementation.

## 2026-12-27 19:51 CET · Dispatch order

Follow the [earlier measurements](2026-12-27-190846-compiler-feedback-and-hir-batch.md)
and [delivery index](../ROADMAP.md). At e39c5caf9 the remote had no open
issues or PRs. The local main was 17 commits ahead with no upstream-only
commits. Full verification precedes publishing that exact revision.

| Assignments | Acceptance and dependencies |
|---|---|
| 1–4 | Check a delayed interior alias first. Compare worklist with sweeps, including closed cycles and late stores. Attribute repeated union work by constraint and separate reads from writes before selecting a delta implementation. Retain independent root-local mutable state. |
| 5–8 | Preserve identities through shadow initializers, joins, backedges and calls. Require proof consumers to reject unproved effects. Keep representation evidence local to each emitted value. |
| 9–12 | Test asymmetric callable contracts against bracketed expressions before parser changes. Preserve written sides through tooling. Validate environment aliases and substitution before reporting current-frame effects. |
| 13–14 | Verify consumer and link inventories, then measure optional static library packaging and generic instantiations with equivalent diagnostics and coverage. |
| 15–16 | Repeat runtime comparisons after verified transformations. Use the independent native, AssemBLOCK and Rubedo inputs where available. Hardware or model gaps remain explicit. |

Local evidence directory key briev-ownership.2csYSxB6. Do not equate
an assignment or proposal with completed implementation. Before any
performance rewrite require the full pre/post runtime tables and exact
release decisions. The first worklist repair is a correctness change.

## 20:08 CET · Parallel loop binding control

DeepSeek suggested varying the type of a shadow before a break. With
a counted foreach both routes on e39c5caf9 report the inner Bool as the
outer Int return. Extend the existing scoped declaration mechanism to
foreach items and body declarations in the checker, interpreter and
common LLVM emitter. Preserve mutations through outer bindings, restore
displaced names on exits, and test both routes and the interpreter.
Reject any implementation that restores a stale proof, loses an outer
write or changes the earlier guard controls. Isolate in the scratch
archive while the first group runs. No change to syntax or loop semantics.

## 20:13 CET · Solver evidence

The original five-rule regression failed on the missing alias after the
ordered reference had already reached the payload. Scheduling interior
outputs like copies restored agreement. DeepSeek reviewed the remaining
non-waking variants. Inspection of Graph::solve confirmed that syscall,
borrowing syscall and escape observations consume the fixed point after
iteration. No effectful transfer is hidden in those three apply arms.
The original 96 cyclic cases remain and 96 more include interior edges.

The diagnostic archive tagged each HIR apply call by constraint, restored
the outside tag after it returned and summed source pages and unchanged
pages in the existing union observer. Counts include temporary merges
inside each rule. This instrumentation stays outside normal builds.
All 89 inputs matched. The output SHA-256 was
`ca23315ad53d7b00b1431858a5abf7f60b5e147898acb58c54204bf90af9bd4f`.
No timings are inferred from the instrumented build.

| Rule | Pages | Unchanged |
|---|---:|---:|
| Outside transfer | 115017440 | 72505124 |
| Copy | 94461407 | 45555190 |
| InteriorAddress | 0 | 0 |
| Load | 2085012545 | 2060540803 |
| Store | 4223370 | 1236859 |
| CopyMemory | 437793122 | 377904978 |
| FieldLoad | 10943652561 | 10830940633 |
| FieldStore | 26274094 | 7177128 |
| Bitwise | 1516445 | 402827 |
| Total | 13707950984 | 13396263542 |

FieldLoad plus Load account for 95.0% of pages. A store-only experiment
would miss most work. Split the next read experiment between root-to-scratch
and scratch-to-result merges. A FieldLoad needs raw writes and writes to
its own field, while a Load needs all writes. Never skip old contents of
a newly discovered root. The current root timestamp conflates fields.
Compare field-specific timestamps or direct monotone destination updates
against sweep results before adopting either. Preserve the special handling
of container storage in raw reads. A checksum cannot prove all release facts.

Baseline full gate passed 5,876 tests with 26 skipped. Pushed e39c5caf9,
verified the remote ref and found zero open PRs and issues. Rubedo at
50d7cb376 matched a1_memory, a1_fixture and a3_parity golden output on
both routes. All eight oracle prompt fixtures validated. No real-model
throughput or device inference conclusion follows from those checks.

## 20:18 CET · Loop proof amendment

The original compiler accepted all four false checks in the new probes.
A counter equalled zero only on entry, an inclusive two-step count exceeded
one, the range end was reassigned on a backedge, and an item shadowed its
own endpoint. A fifth control checking zero against 88 was refuted. Use
the shared assignment walk before either loop pass, admit induction only
from stable endpoints, and restore only unmodified entry facts plus
proved exit bounds. Keep valid half-open induction and range controls.
Reject a change that merely prevents checking the loop body.

## 20:19 CET · Ownership repair verification

Quick manifest 20261227T191238Z-50ca7be64771 recorded 5,048 passes
and five exclusions. The separate compiler conformance sweep passed
one test. Cargo build passed. Praetor still reports the same nine
findings under HIR reclamation. Rubedo repeated all six golden runs.
The uninstrumented release reproduced the HTML digest above, and all
four correct and incorrect alignment answers passed in Chromium with
no page errors. Offline documentation links had zero errors.
