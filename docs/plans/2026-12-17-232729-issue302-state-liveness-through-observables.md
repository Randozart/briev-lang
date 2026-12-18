---
schema: "codex-work-plan/v1"
created_at: "2026-12-17T23:27:29+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "6d15bb76b26175ceceda4d87466f8a7ddb7c438a"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-27-wasm32-debt-22-to-zero-continuation.md"]
---

# issue302-state-liveness-through-observables

## Purpose

Fix issue #302: `tests/tier1/float16_roundtrip.bv` must print `15015`, not `1500`.
The default folded path currently drops `h = x` in `init` because the transition
graph does not see that `h` reaches the observable `Print#(seen[1])` through the
indexed state assignment `seen[1] = (h as Float * 10.0) as Int`.

This is not Float16-specific. A minimal Int reproduction with the same shape
(`h = i` in the loop, `seen[1] = h`, `Print#(seen[1])`) prints `0` for the same
reason. The fix must restore general observable liveness, not add a type or
intrinsic special case.

## Baseline

- Checkout: `6d15bb76b` (main), with unrelated pre-existing edits in
  `benchmarks/RUNS.md` and `src/parser/statements.rs`; do not include those in
  this change.
- `target/debug/brievc build tests/tier1/float16_roundtrip.bv` prints `1500` and
  diagnoses `'h'` as a dead field written by `init`.
- The analogous Int program prints `0`.
- `compute_live_fields` seeds `seen` from `Print#`'s argument, but its fixed
  point only recognizes direct identifier assignment targets (`expr_name`), so
  `seen[1] = ... h ...` does not propagate liveness back to `h`.
- Independently, `loop_carried::classify_fields` classifies `h` as `Dead` from
  local loop reads alone, ignoring downstream reads by other nodes. Even after
  global liveness marks `h` live, the folded loop would still skip its carrier.

## Scope and approach

1. Generalize transition-graph liveness in both AST and HIR mirrors:
   - seed observable call operands across every reachable statement/expression
     form using the exhaustive visitors, not only top-level `Expression`/`Let`;
   - propagate liveness backwards through direct, field, indexed, and
     dereferenced assignment targets, and through nested statement scopes and
     `let` bindings;
   - preserve the existing conservative may-liveness behavior: an observed root
     makes every identifier feeding it live.
2. Feed the transition graph's computed `live_fields` into loop-shape field
   classification in both AST and HIR mirrors. A field written inside a folded
   loop is `LoopCarried` when it is globally live (including reads by later
   transactions/observables); only a globally unobservable write is `Dead`.
   `LoopInvariant` classification stays unchanged.
3. Update the fixture golden, `daily_use_smoke` assertion, and add focused
   regressions proving the generic scalar path and HIR/AST parity.

### Alternatives considered

- **Special-case Print# or Float16:** rejected. It hides compiler knowledge in a
  type/intrinsic check and leaves ordinary state reads through other observable
  calls broken.
- **Fix only `compute_live_fields`:** insufficient; loop field classification
  can still mark the producer `Dead` and omit the phi/backedge.
- **Keep every written field loop-carried:** rejected. It would disable
  minimal-state/dead-field elimination and lose the existing pure-counter and
  sparse-loop specialization. The change should add precisely the missing
  global-liveness input.

## Affected contracts and documentation

- `analysis::transition_graph::compute_live_fields` (AST + HIR): its documented
  job is observable liveness, so it must handle all statement/expression forms
  and target shapes that can carry a state read.
- `analysis::loop_carried` (AST + HIR): clarify that `Dead` means written and
  globally unobservable, not merely unread inside the loop body.
- Update `docs/architecture/minimal-state-and-purity.md` if the classification
  contract or rationale changes; preserve existing provenance comments and
  append dated rationale rather than deleting it.
- `tests/tier1/float16_roundtrip.golden`,
  `tests/daily_use_smoke.rs::float16_stores_narrow_instead_of_aliasing`, and
  transition-graph/loop-shape unit tests (AST and HIR).

## Verification

- Before/after reproduction: build and run `float16_roundtrip.bv` on both the
  default path and the non-folded SSA path; both must print `15015`; emitted IR
  must still contain `fptrunc float` and `to half` and no integer-zero half add.
- Add unit tests that fail before the fix:
  - `compute_live_fields` marks the producer live through `seen[idx] = h` and
    `Print#(seen[idx])`, and likewise through nested scopes/other observable
    calls;
  - `build_loop_shapes` marks a state field written in one loop and read only by
    another transaction as carried, while a truly unread field stays dead;
  - AST/HIR transition-graph parity for the same source.
- Run focused tests, `bash scripts/gate.sh quick`, the complementary
  `cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail`,
  `cargo fmt --check`, and `praetor validate --warn --target` on changed source
  directories. Record exact results below.

## Results and evidence

- 2026-12-18T08:20:00+01:00 — Implemented the general AST/HIR transition-graph
  liveness propagation, threaded global liveness into loop-shape field
  classification, and added the folded-loop exit publish for machine-carried
  fields. Added unit and AST/HIR parity regressions plus the `float16_roundtrip`
  golden/assertion update.
- Focused verification: `transition_graph` library tests (25 passed, including
  the new indexed-observable case), `hir_transition_graph_parity`,
  `hir_loop_shape_parity`, and `daily_use_smoke::float16_stores_narrow_instead_of_aliasing`
  all passed.


Pending implementation and verification.

## Change history

- 2026-12-17T23:27:29+01:00 — Plan created before implementation.
- 2026-12-18T08:35:00+01:00 — Final verification on reconciled `origin/main`
  (including the preserved local commits): quick gate **4587/4587** (3
  excluded), complementary conformance sweep **1 passed / 4308 skipped**
  (216s), and full workspace gate **5128/5128 passed, 21 skipped** (765s).
  `float16_roundtrip` prints `15015`; no language or public contract changed.
- 2026-12-18T08:35:00+01:00 — Reconciled the diverged local main checkout by
  replaying its unique, non-superseded commits onto current `origin/main`:
  periodic temporal anchors, the conditional ownership/local-shadowing fix,
  the formatting commit for `tests/common/mod.rs`, and the integer-bound
  `foreach` shorthand. The older local parallel-iteration lineage was left
  superseded by origin's newer `parallel_loop` lowering.
- 2026-12-18T08:35:00+01:00 — Recorded full qualification and reconciliation.
