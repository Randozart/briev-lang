---
schema: "codex-work-plan/v1"
created_at: "2026-12-24T19:09:00+01:00"
timezone: "Europe/Amsterdam"
status: "in-progress"
baseline_commit: "1bc0f9dd6"
supersedes: []
superseded_by: []
related:
  - "docs/plans/2026-12-24-185307-pe4-region-lifetime-consumption.md"
  - "docs/architecture/llvm-memory-management.md"
  - "docs/architecture/backend-contracts.md"
  - "docs/architecture/proof-efficiency-inventory.md"
---

# PE-4 W1 — frame-inheriting allocation fact and frame placement

## Purpose

Stop emitting a region frame for an owner when no allocation can actually
adopt into that owner's active frame. The motivating regression is
`arena_bump::bump_fill`: its closure reaches allocating stdlib helpers, but
each helper owns its own region, so the loop's per-iteration frame reclaims
nothing. `plan.iteration_regions` currently treats those child-region
allocations as if they inherited the caller and emits an empty frame around
every iteration.

## Scope

- Add a typed reclamation fact over each owner's **frame-inheriting
  allocations**: allocation sites that can adopt into the owner's active
  frame (including direct allocations, transparent non-region callees, and
  transfer-region results re-homed to the caller). A child region or barrier
  stops ordinary inheritance; a closed owner overrides ordinary frames across
  its closure until an independently closed child takes ownership.
- Persist the fact as a sidecar from the HIR reclamation solver, keyed by
  owner `DefId` and HIR allocation `NodeId`; retain name-indexed access only
  as the backend adapter to existing emitted function names.
- Require iteration-region eligibility to have a non-empty frame-inheriting
  allocation set in both the HIR solver and its AST parity mirror. Remove
  empty iteration regions from `regions`/`iteration_regions` and record the
  existing recursive-region refusal reason.
- Consume the fact in LLVM reclamation so a proven-empty region/entry frame
  emits no `%briev.region.frame`, `__briev_region_enter[_closed]`, or
  `__briev_region_leave`. Missing/unknown facts keep the conservative frame.
- Preserve the positive floor: `drop_at` (direct allocation) and a loop that
  calls a non-region helper that allocates remain iteration regions with a
  live frame.

## Approach

1. Record a stable allocation identity at every HIR allocation site
   (`HirExpr::id`/statement id) and a deterministic per-owner ordinal in the
   AST parity walker. Summaries record direct allocation identities, resolved
   call edges, and allocation roots reachable from each callable result.
2. Merge per-root summaries deterministically after the existing ordered
   owner solve, then evaluate frame inheritance against the final merged
   `ReclamationPlan` (so publisher demotion and escape barriers are settled).
   The pure evaluator is shared by AST and HIR to keep plan parity.
3. Compute fixed-point frame ownership: direct sites; transparent descendants;
   result allocations transferred from child transfer regions; closed-owner
   closure ownership except through independently closed children.
4. Prune empty iteration regions in both frontends. Backend consumes a
   sidecar `RegionFrameFacts` (or the plan's proven-empty name set) to suppress
   remaining empty frames without changing ownership semantics.
5. Share the evaluator rather than duplicating match trees, preserving the
   existing AST/HIR reclamation parity contract.

## Alternatives / tradeoffs

- **Direct-allocation-only check:** rejected. A loop whose non-region helper
  allocates would lose its frame and leak; the plan's forced-failure control
  requires inherited callee allocations to count.
- **Trust local per-root plans:** rejected. Publisher demotion occurs after the
  ordered merge, so a locally barriered callee can become inheriting globally.
  Evaluating on the final plan avoids a false-empty proof.
- **Delete all child-region allocations from the closure:** rejected. A child
  **transfer** region re-homes its fresh result into the caller's frame; that
  allocation adopts into the caller and must keep the caller frame. Closed
  owners also own barrier/ordinary-child allocations through the runtime
  closed-owner record.

## Contracts and docs

- `src/analysis/reclamation/frame.rs`: shared summary/evaluator and unit tests.
- `src/analysis/reclamation.rs`, `src/analysis/reclamation/walk.rs`: AST
  allocation ordinals, summary accumulation, iteration pruning.
- `src/hir/reclamation.rs`, `src/hir/reclamation/graph.rs`,
  `src/hir/reclamation/walk.rs`: HIR allocation sites, summary accumulation,
  `RegionFrameFacts` with `DefId`/`NodeId` keys, iteration pruning.
- `src/backend/mod.rs`, `src/backend/llvm/mod.rs`,
  `src/backend/llvm/reclamation.rs`: consume proven-empty facts to suppress
  frame emission and tail-loop gating.
- Update `docs/architecture/llvm-memory-management.md`,
  `docs/architecture/backend-contracts.md`, and
  `docs/architecture/proof-efficiency-inventory.md` with the fact contract and
  measured IR delta.

## Verification

- Baseline at `1bc0f9dd6` (pre-change debug build): `arena_bump.bv --llvm`
  emits `call void @__briev_region_enter(ptr %briev.region.frame)` at
  `@bump_fill`'s `.tail_header_0` and `leave` at its backedge; plan has
  `iteration_regions = {"await_one_pass","await_passes","bump_fill"}`.
- Focused checks:
  - `arena_bump`: `@bump_fill` has no `briev.region.frame`/enter/leave and is
    absent from `iteration_regions`.
  - `drop_at`: still in `regions` and `iteration_regions`, IR still enters at
    the loop header and leaves at the backedge.
  - Positive forced failure: a self-tail loop with no direct allocation but
    calling a non-region allocating helper has a frame-inheriting set and
    retains its iteration frame.
  - Negative forced failure: replacing the helper with a region-owning
    allocating helper removes the caller frame again.
  - Native/interpreter output equality for the fixtures and `arena_bump`.
- Commands: `cargo fmt --check`, `git diff --check`, focused reclamation and
  LLVM reclamation tests, `cargo nextest run -p briev-compiler --lib -E
  'test(~conformance_sweep)' --no-tests fail`, `bash scripts/gate.sh quick`,
  `praetor validate --warn --target src/hir/reclamation` and
  `src/backend/llvm`, and `ll_determinism_check.sh --quick`.

## Change history

- 2026-12-24T19:09:00+01:00 — Plan created for the W1 workstream; baseline IR
  and plan captured from `1bc0f9dd6` before edits.

## Implementation and verification record — 2026-12-24T20:42:00+01:00

Status: **completed** (workstream branch `pe4-region-frame`).

### Implemented

- `src/analysis/reclamation/frame.rs`: shared `FrameSummary` and
  `FrameInheritanceEvidence` evaluator. The fixed-point walk follows direct
  allocations, transparent callees, inlined member bodies, and transfer
  results; stops at ordinary child regions/barriers; and lets a closed owner
  keep ownership through descendants until an independently closed child or
  transfer takes over. Unresolved owners and non-converged walks remain
  conservative.
- `src/analysis/reclamation.rs` / `walk.rs`: AST allocation ordinals and
  actual-call-only `frame_calls` (intrinsic helper-effect edges remain in the
  escape closure only), merged summary accumulation, iteration pruning, and
  the `ReclamationPlan.frame_elided` adapter.
- `src/hir/reclamation.rs` / `graph.rs` / `walk.rs`: HIR allocation expression
  `NodeId` tracking, `RegionFrameFacts` keyed by `(DefId, NodeId)`, owner
  `DefId` registration (including generic-specialization base mapping), and
  `solve_with_plans`.
- `src/backend/mod.rs`, `backend/llvm/{context,mod,reclamation}.rs`: typed
  fact carried through `AnalysisResults`/`CompilerContext`; LLVM emission
  suppresses frame alloca/enter/leave (and the matching tail-loop iteration
  classification) only when proven empty. Unknown/absent facts keep the
  conservative path.
- 16 pinned `.ir.skeleton` files refreshed because empty `bool_to_str` /
  `print_bool` frames disappeared (the only frame changes in the quick
  ir-skeleton sweep).

### Evidence

- Baseline `1bc0f9dd6` `arena_bump.bv --llvm`: `@bump_fill` had
  `%briev.region.frame`, an enter at `.tail_header_0`, and backedge/base
  leaves; final plan listed `iteration_regions = {"await_one_pass",
  "await_passes", "bump_fill"}`.
- After: `bump_fill` has no region frame/enter/leave and is absent from
  `iteration_regions`; `await_one_pass` keeps its frame (direct allocations).
  `drop_at` still lowers as an iteration region; the forced non-region callee
  case keeps `loop` as an iteration region; an inlined concrete member body
  keeps its caller's frame.
- `linked_list` builds/releases unchanged (explicit `__briev_region_free`
  still runs; no new frame around `build_nodes`).
- Native `arena_bump` link (`clang -O3 -flto -march=native -ffp-contract=off
  -fdata-sections -ffunction-sections -Wl,--gc-sections a.ll
  lib/runtime/briev_rt.c -lm`) produced byte-identical stdout to the baseline
  at `BOUND=10`, `1000`, and `5,000,000`. HIR and AST (`BRIEV_HIR_EMIT=0`)
  emitted IR were byte-identical for `arena_bump` and the member-inlining
  fixture.
- Focused suites: `cargo test -p briev-compiler --lib reclamation` — 164
  passed; `cargo nextest run -p briev-compiler --lib -E
  'test(~conformance_sweep)' --no-tests fail` — 1 passed (run
  `b0115d7a-cde8-4929-8a62-e3781bad8d59`).
- `bash scripts/gate.sh quick` — pass, 4980/4980 tests
  (`target/gate-results/20261224T193149Z-f5e0f1cdc221/manifest.json`).
- `bash benchmarks/ll_determinism_check.sh --quick` — ALL DETERMINISTIC.
- `cargo fmt --all -- --check`, `git diff --check` — clean. Praetor reports
  only pre-existing directory diagnostics; the new `frame.rs` is clean.
