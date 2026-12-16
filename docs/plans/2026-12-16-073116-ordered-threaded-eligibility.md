---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T07:31:16+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "cf4ef75176a4dac53524e9523596a20d33bf816f"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-222636-cross-worker-stable-guards.md"]
---

# ordered-threaded-eligibility

## Purpose

Address #270 and the default worker-zero interference gap in the native reactor.

## Approach and alternatives

Share effective placement across analysis and emission. Evaluate guards for dependent workers before releasing any bodies. Carry eligibility decisions into dispatch.

- Copying the full state is unnecessary when guards can be evaluated once before workers run. A guard-only lock still allows guard reads to overlap earlier workers' body writes.

## Scope and documentation

Frontend ThreadPlan and effect analysis, native HIR and AST emission, worker runtime contract, SPEC §12.1a, architecture notes and BUGS.

## Verification

- Pin the explicit and implicit worker-zero cases, prove overlapping bodies still reject, check guard ordering in emitted LLVM, and compare native output and timing with the existing worker path.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T07:31:16+01:00 — Plan created before implementation.

### 2026-12-16 — Baseline and implementation boundaries

Resolve effective worker placement once in the frontend and use the same
placement for interference analysis and emission. Include default worker
zero and explicit any placements where they actually dispatch. Pin only
the placement the scheduler already uses.

Keep the existing independent-worker path where transitive guard and body
effects prove it sound. For a program requiring an eligibility boundary,
evaluate each guard once against the start-of-tick state before releasing
workers. Pass only eligibility results through the release barrier. Body
dispatch must use those same results, including the default worker. Wait
for all bodies before sampling the next tick. Preserve dispatch order,
same-worker suppression, trigger sampling, and persistent-cell ticks.
Reject cases with guards whose observable or unknown effects prevent a
single read-only eligibility phase. Do not copy the full mutable state.

Only relax a body conflict if the frontend proves that the exact sampled
guards cannot both be true. Unknown proof remains a diagnostic. Audit
body-to-body effects, guard callees, mutable projections, volatile and
foreign access, implicit writes and existing fusion. Recheck after late
plugin edits that affect guards, effects, dispatch or placement.

First qualify the two-phase scalar handoff and a simultaneous conflicting
control. Exercise a third worker that updates guard state, default worker
zero, same-worker order, volatile/opaque guard refusals, persistent cells,
and repeated ticks with runtime input. Require same-commit AST/HIR parity,
deterministic IR, valid LLVM, and threaded versus sequential observable
output. Measure the default and eligibility paths at unchanged geometry
against the locked baseline. Revisit parallel guard evaluation only if
measurement identifies a material central sampling cost.

Baseline 124c47082 rejects the explicitly pinned two-worker repro. When
step0 is left unpinned, the same source compiles to two workers; the IR
confirms worker zero and worker one access the same phase field. Both
body branches also re-read their preconditions for LLVM assumptions.
Audit every body wrapper, inlined body and assumption consumer before
using the eligibility proof. An analysis proof of exclusion is usable
only if the guards that license it are the ones that governed dispatch.
Evidence is in /tmp/briev-rbv-266.hN4iSz/270.

Local Kintsugi independently flagged worker zero, guard effects and proof
invalidation. Its guard-only mutex would still permit a released worker
to enter its body while another samples guards. A single eligibility
pass before the existing release barrier supplies the required ordering.

### 2026-12-16 — Native implementation slice

At a051835fd the explicitly pinned scalar handoff still fails the gate.
Use the normal release and completion barriers and a private module array
of eligibility bytes. Keep existing native transaction emission, including
the checked HIR body path, but omit guard re-reads and guard-derived LLVM
range assumptions for those transaction entry points. Keep fusion and
internal folds off the ordered path because they may fire a later node
without its sampled eligibility. Tick persistent cells once after the
completion barrier. Guards outside the supported side-effect-free forms
keep their existing refusal when the new boundary would be required.
Native library and accelerator dispatch have separate entry contracts.
Evidence directory is `/tmp/briev-ordered-workers.P4YbiH`.

The checked native slice accepts guards on ordinary, unaliased Int and Bool
state. It requires the sampled guard to remain valid through entry to each
coactive body. The Q15 inference reactor still needs a way to publish its
next phase after all coactive workers finish. Its worker-zero body can change
the phase even when other workers in that phase are eligible. The compiler
keeps rejecting that shape. A worker barrier before the next tick does not by
itself preserve guard facts during the current tick.
