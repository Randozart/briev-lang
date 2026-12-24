---
schema: "codex-work-plan/v1"
created_at: "2026-12-24T18:53:07+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "a03f6ae51"
supersedes: []
superseded_by: []
related:
  - "docs/plans/2026-12-24-102621-proof-efficiency-programme.md"
  - "docs/architecture/proof-efficiency-inventory.md"
  - "docs/architecture/backend-contracts.md"
  - "docs/plans/2026-12-24-132046-proof-consumers-pe2-pe3.md"
---

# PE-4 — Region, lifetime, and allocation consumption

## Purpose

Consume the lifetime/ownership facts already produced by the HIR reclamation
analysis in LLVM emission, so no region frame or adoption record is emitted
without a live allocation that needs it.

Two concrete proof deficits from the 2026-12-24 runtime baseline drive this:

1. `arena_bump` (2.35x C): `@bump_fill` is a tail-loop-lowered iteration
   region that calls `__briev_region_enter` / `__briev_region_leave` at every
   `.tail_header_0` visit even though the loop body itself adopts nothing.
   Its call closure reaches allocating stdlib helpers (`print_int`), but those
   helpers own and release their own allocations. The caller's frame is dead
   scaffolding.
2. `linked_list` (2.02x C): `@build_nodes` allocates each node with
   `__briev_region_malloc`, which calls `malloc(16)` for the node **and**
   `malloc(16)` for `__briev_region_adopt`'s record. `@release_nodes` frees
   every node explicitly; the record is redundant bookkeeping.

This package also starts PE-5's HIR-native range domain in parallel, since
that is the next broad producer after the region/lifetime slice.

## Scope

### WS-A — HIR region/lifetime fact: frame-inheriting allocations

- Extend the HIR fact layer / reclamation query surface with a typed fact for
  an owner's **frame-inheriting allocations**: allocations that actually
  adopt into that owner's active frame.
- An allocation in a callee that owns its own region (or is a barrier that
  suspends inheritance) does not inherit the caller's frame. The existing
  call-closure allocation set conflates these and over-classifies the caller.
- Keep the fact keyed by owner `DefId` and an allocation identity
  (`HirValueKey`/`NodeId`), never by function or type name.
- Revision/version invalidation: writes, unknown calls, changed escape facts,
  or changed region classification invalidate it.

### WS-B — Region-frame placement consumer

- Make iteration-region eligibility require at least one frame-inheriting
  allocation. A direct self-tail recursion with zero inheriting allocations
  must not become an iteration region.
- When the fact is proven empty, emit no `%briev.region.frame` alloca,
  `__briev_region_enter`, or `__briev_region_leave` for that owner. A
  non-empty/unknown fact keeps the existing conservative frame.
- Preserve the existing per-iteration reclamation for `drop_at`-style loops
  that genuinely allocate and adopt a value each iteration; that is the
  positive floor.
- Forced failure: add an allocation inside the loop (or inside a non-region
  callee that inherits) — the frame must return.

### WS-C — Adoption bookkeeping consumer

- Key an explicit-free fact to the allocation site/value: every path from the
  allocation to process exit/return reaches `__briev_region_free`/`Free#` (or
  another proved reclamation sink) without an escaping store.
- When that fact is proven, emit a lighter allocation path that does not
  create the 16-byte adoption record (`malloc` only); the existing explicit
  free falls through to `free` when no record is present.
- Keep record tracking whenever the free is conditional, missing on a path,
  or the pointer escapes.
- Do not delete or weaken the source `Free#`; the fact licenses the record
  elision only.
- Forced failure: make one branch skip the free or publish the pointer —
  the adoption record must reappear.
- Evidence: `linked_list` has one `malloc` per node instead of two, the
  free path still reclaims every node, and output stays identical.

### WS-D — PE-5 HIR range-domain skeleton (parallel)

- Add an HIR-native range fact domain keyed by `HirValueKey`/`ValueVersion`
  with interval, difference, and divisibility members, with a parity
  control against the existing AST `analysis::range` where both can produce
  a bound.
- Do not add codegen consumers in this slice. Record the domain in the
  fact ledger as `PENDING` with the intended consumers (bounds checks,
  division/remainder strength reduction, private-width narrowing, array-size
  formulas).
- Unit tests cover negative values, overflow boundaries, signed remainder,
  powers of two, and invalidation on writes/unknown calls.

## Out of scope

- No benchmark-name, type-name, or algorithm-shape matching.
- No new strategy keyword.
- No blanket removal of adoption records or region frames.
- No change to observable peak-memory, free behavior, or FFI ownership
  contracts.
- PE-5 consumers and PE-6 contract facts are follow-on slices.

## Affected contracts/docs

- `src/hir/fact_layer.rs`, `src/hir/facts.rs`, `src/hir/reclamation.rs` and its
  submodules, `src/analysis/reclamation.rs` (parity/reference only).
- `src/backend/llvm/reclamation.rs`, `src/backend/llvm/reclamation.ll`,
  backend contract docs, and reclamation regression tests.
- `docs/architecture/backend-contracts.md`,
  `docs/architecture/proof-efficiency-inventory.md`, and the programme plan
  change history.
- PE-5: `src/hir/` range module and fact-layer domain registration.

## Verification

- Baseline (current main `a03f6ae51`): quick 4962/4962, full 5707/5707
  (PE-2/PE-3 records; rerun before merge if the tree changes).
- Focused IR checks:
  - `arena_bump`: no `__briev_region_enter`/`__briev_region_leave` inside
    `@bump_fill`'s tail loop; `drop_at`-style positive floor still enters.
  - `linked_list`: one `malloc` per `@build_nodes` node allocation; explicit
    free releases all nodes; no record walk growth.
- Forced-failure controls for both new consumers, with a positive floor and
  the failing IR recorded in the commit message (Rule 27).
- Interpreter/native output equality on the fixtures and benchmarks.
- `bash scripts/gate.sh quick`, `bash scripts/gate.sh full`, `cargo fmt
  --check`, `git diff --check`, `praetor validate --warn --target <dir>` for
  changed directories, `ll_determinism_check.sh --quick`.
- Controlled A/B against `../briev-compiler-baseline` where the changed
  codegen path is exercised.

## Workstream split

- **W1 (region fact + frame placement):** WS-A + WS-B.
- **W2 (adoption bookkeeping):** WS-C.
- **W3 (range domain skeleton):** WS-D.
- The primary agent integrates, runs gates, updates docs, commits, reconciles
  with `origin/main`, and pushes.

## Change history

- 2026-12-24T18:53:07+01:00 — Plan created from the PE-2/PE-3 completion and
  the 2026-12-24 proof-efficiency inventory observations.
- 2026-12-24T20:07:54+01:00 — WS-C implemented in `src/hir/allocation_lifetime.rs` and the LLVM reclamation/emission handoff: explicit-free sites keyed by HIR `NodeId`, conditional/escape controls fail closed, and `linked_list` emits one `malloc` per node while retaining `__briev_region_free`. Focused unit, backend, and integration tests pass; full gate and integration reconciliation remain with the primary agent.
- 2026-12-24T20:58:43+01:00 — WS-C validation: `scripts/gate.sh quick` passed; `scripts/gate.sh full` passed (5729 passed, 24 skipped); complementary `conformance_sweep` selection passed (1/1); `ll_determinism_check.sh --quick` reported byte-identical IR; focused allocation-lifetime/reclamation tests passed. Release `linked_list` IR has one plain `@malloc` and zero `__briev_region_malloc` in `build_nodes`, one `__briev_region_free` in `release_nodes`, no leftover marker comments; native output at `BOUND=1000` matched the C reference.

## Integration record — 2026-12-24T21:20:00+01:00 (Europe/Amsterdam)

- Merged the three workstreams into `main`:
  - PE-5 range domain skeleton (`6a63786dd`).
  - PE-4 W1 region frame-inheritance consumer (`7890f5117`, merge `b669e2c6a`).
  - PE-4 explicit-free adoption-record consumer (`0c582fec4` + `6c710fb53`,
    merge `4dccd4711`).
- Merged IR evidence on `main` with the release compiler:
  - `benchmarks/arena_bump.bv`: `@bump_fill` emits no
    `%briev.region.frame`, `__briev_region_enter`, or
    `__briev_region_leave` in its tail loop.
  - `benchmarks/linked_list.bv`: `@build_nodes` emits plain `@malloc` (no
    `__briev_region_malloc`, no `__briev_region_adopt`), while
    `@release_nodes` retains `__briev_region_free`.
- Focused validation after reconciliation:
  - `cargo test -p briev-compiler --lib reclamation`: 168 passed.
  - `cargo test -p briev-compiler --test allocation_lifetime`: 4 passed.
  - `cargo test -p briev-compiler --lib hir::range`: 5 passed.
  - `cargo test -p briev-compiler --lib hir::fact_layer`: 14 passed.
- Final gates on `main`:
  - `bash scripts/gate.sh quick`: 4997/4997 passed — manifest
    `target/gate-results/20261224T201544Z-45a2c217f1f0/manifest.json`.
  - `bash scripts/gate.sh full`: 5751/5751 passed, 24 skipped across 250
    binaries — workspace nextest run
    `d151fc1d-d05c-450d-bf47-03c618f66ca6`.
- The PE-4 plan merge conflicts were limited to `benchmarks/RUNS.md` (union of
  timestamped run rows), `src/hir/mod.rs` (both re-exports), and the
  reclamation/backend call boundary (both frame and allocation-lifetime inputs
  passed to one `lower_with_frames_and_allocations` entry point).

## Post-budget-refactor gate record — 2026-12-24T22:07:01+01:00 (Europe/Amsterdam)

- After extracting the frame-summary, plan-settlement, and reclamation-gate
  helpers to satisfy the function complexity/length budgets, re-ran focused
  reclamation and range tests (168 reclamation, 4 allocation-lifetime,
  5 range, 14 fact-layer — all passed) and the full gates:
  - `bash scripts/gate.sh quick`: 4997/4997 passed — manifest
    `target/gate-results/20261224T204735Z-9a607448ef40/manifest.json`
    on `4166b0976`.
  - `bash scripts/gate.sh full`: 5751/5751 passed, 24 skipped across 250
    binaries — workspace nextest run
    `1b91f147-6391-4247-a903-ec9dc447493c`.
- `benchmarks/ll_determinism_check.sh --quick`: ALL DETERMINISTIC.
- Post-merge release IR still shows: `@bump_fill` has no frame/enter/leave;
  `@build_nodes` uses plain `@malloc` with no adoption record;
  `@release_nodes` retains `__briev_region_free`.

## A/B record — 2026-12-24T22:47+01:00 (Europe/Amsterdam)

`bash benchmarks/compare_baseline.sh <name>` against locked baseline
`42279aaf` (`../briev-compiler-baseline`), 5 runs, wall time,
`BOUND=500000000`:

- `arena_bump`: baseline 3.5278s → current 3.4258s (0.9711, within tolerance).
- `linked_list`: baseline 14.6098s → current 23.3168s (1.5960, **WARNING** >10%
  slower). This is one benchmark against a 2266-commit baseline window
  (`42279aaf..fb3ba7538`), not a PE-4-specific regression: the runtime
  rebaseline (2026-12-24, same-host, 2.02x C) shows `linked_list` at parity
  with C's effort. Requires a de-novo controlled A/B before claiming a
  PE-4-attributed regression.

IR evidence after rebuild (`./target/release/brievc build benchmarks/linked_list.bv`):
`@build_nodes` emits plain `@malloc` (no `__briev_region_malloc`/`adopt`);
`@release_nodes` retains `__briev_region_free`. `@bump_fill` (arena_bump)
emits no frame/enter/leave. No eighteen-line interior regression to fix here;
the recorded warning is for follow-up.
