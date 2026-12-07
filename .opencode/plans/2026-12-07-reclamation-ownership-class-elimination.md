# 2026-12-07 — Reclamation ownership-class elimination

**Status:** PLAN. Four stages, in order. Each stage is additive; the existing
optimization paths are never modified.

## Invariants

1. **Every allocation is accounted for.** Every allocation in the program is either
   (a) owned by a region, or (b) in `ReclamationPlan.untracked_allocations` with a
   recorded reason. Test: `every_allocation_is_region_owned_or_explicitly_untracked`.

2. **No silent untracked fallback.** A callable the proof cannot place is promoted
   to the coarsest provably-safe owner (enclosing iteration → turn → session), not
   left as INHERIT (untracked). Test: `unproven_callable_is_promoted_not_untracked`.

3. **Recursive folds are classified.** A self-tail-recursive callable carrying a
   builder buffer across iterations is classified as an iteration region, not a
   barrier. Test: `loop_carried_builder_buffer_is_an_iteration_region`.

4. **Construction sites are nameable.** A returned aggregate carries an
   `analysis_id` so the per-site partition can mark it. Test:
   `returned_aggregate_has_an_analysis_id`.

## Stage 1 — Closed untracked set (direction 4.2)

**Change:** Add `ReclamationPlan.untracked_allocations: BTreeSet<Node>` and a
compile-time assertion that every allocation is either region-owned or explicitly
untracked with a recorded reason. Extends D31 from "barriers need reasons" to
"all allocations are accounted for."

**Files:**
- `src/analysis/reclamation.rs` — add `untracked_allocations` field to
  `ReclamationPlan`; extend `assert_plan_soundness` to check every allocation.
- `src/analysis/reclamation/walk.rs` — record untracked allocations in the plan.

**Test:** `every_allocation_is_region_owned_or_explicitly_untracked` — a
compile-time assertion that fails the build if any allocation is neither
region-owned nor in `untracked_allocations` with a reason.

## Stage 2 — Fallback change (direction 4.1)

**Change:** Instead of falling through to INHERIT (untracked), promote unproven
callables to the coarsest provably-safe owner. The current `classify` has three
early-return paths that produce non-region, non-barrier callables where allocations
are silently untracked. Change the fallback to assign the callable to the shortest
enclosing region that provably outlives the allocation.

**Files:**
- `src/analysis/reclamation.rs` — modify `classify` to promote unproven callables
  instead of falling through.

**Test:** `unproven_callable_is_promoted_not_untracked` — a callable the proof
cannot place is assigned to the shortest enclosing region that provably outlives
the allocation, not left as INHERIT.

## Stage 3 — SCC fixpoint (direction 4.3)

**Change:** Solve the call-graph SCCs so recursive folds (loop-carried builder
buffers) receive summaries instead of being barred. The current `call_closure` is
a single-pass BFS from the caller; it does not solve SCCs. The loop-carried SCC
manifestation (the sixth in the table) is the residual that PR #225 cannot close.

**Files:**
- `src/analysis/reclamation.rs` — add an SCC pass to `call_closure` or a new
  helper.

**Test:** `loop_carried_builder_buffer_is_an_iteration_region` — a
self-tail-recursive callable carrying a builder buffer across iterations is
classified as an iteration region, not a barrier.

## Stage 4 — Site identity for construction sites

**Change:** Give returned aggregates and publisher/incoming stores an
`analysis_id` so the per-site partition can mark them. Closes the construction-site
identity gap that stopped the per-site pass at 40.0 → 36.4 KB/turn.

**Files:**
- `src/analysis/reclamation/walk.rs` — record `analysis_id` for construction sites.
- `src/analysis/reclamation.rs` — thread the `analysis_id` into the plan.

**Test:** `returned_aggregate_has_an_analysis_id` — a returned aggregate carries
an `analysis_id` so the per-site partition can mark it.

## Verification

- `cargo test --lib reclamation` — all reclamation tests pass.
- `cargo test --lib daily_use_smoke` — daily_use_smoke passes.
- `bash scripts/gate.sh quick` — quick gate passes.
