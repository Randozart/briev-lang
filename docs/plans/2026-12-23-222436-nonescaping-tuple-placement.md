---
schema: "codex-work-plan/v1"
created_at: "2026-12-23T22:24:36+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "a30a38a2e67f46060c7e9120c4d9c8651f3f0f5b"
supersedes: []
superseded_by: []
related:
  - "docs/plans/2026-12-23-213002-runtime-rebaseline-and-c-parity.md"
---

# WP-A: nonescaping tuple allocation placement

## Purpose

Consume the existing escape proof for tuple allocations so a provably
non-escaping tuple materializes in the current frame (LLVM SROA turns it into
scalars) instead of calling the region allocator. The motivating linked IR is
the per-iteration 32-byte `(K, V)` tuple in `hash_ops_idio` passed to
`HashMap.insert`.

## Scope

- Complete AST/HIR reclamation registration and method-call modeling for
  generic owner methods and member transactions (including implicit receivers).
- Expose per-tuple-allocation non-escape facts from the HIR reclamation proof
  and the AST mirror where parity permits.
- Consume the fact in LLVM tuple materialization: stack `alloca` for proven
  non-escaping tuples; heap/region allocation remains the default.
- Add positive and escaping negative controls, including a method-argument
  tuple and a returned/stored tuple.
- Do not change benchmark names, language syntax, or the reclamation solver's
  conservative default.

## Approach

1. Register member transactions and generic member methods as synthetic
   callables in both reclamation walkers. A synthetic method receives the
   receiver as parameter 0 when its body uses implicit fields, carries the
   owner and method type parameters, and lets existing generic specialization
   substitute concrete types before walking the body.
2. Propagate implicit-receiver metadata through specialization so specialized
   member bodies resolve bare field names to the receiver.
3. Record the HIR expression identity when the walker creates a tuple
   allocation. After solving one owner, classify that allocation as frame-safe
   only when it is unreachable from every escape root: globals, external
   captures, the owner return, and incoming parameter storage. Store the
   decision in a frontend plan keyed by function and HIR expression id.
4. In LLVM tuple materialization, consume the frontend placement decision.
   Proven frame-safe tuples use `alloca i8, align 8` (or the equivalent
   shape) and still write the same count header and element slots; all other
   tuples retain `__briev_region_malloc`/`malloc`.

## Meaningful alternatives and tradeoffs

- Rewriting each tuple at its use site (for example replacing `m.insert((a,b))`
  with two arguments) would special-case `HashMap` and violate the no-type /
  no-vocabulary rules. The proof remains general over call arguments and
  member bodies.
- Blind alloca placement is unsound: a tuple returned from a function or
  stored into a global/caller-owned receiver would outlive its frame. The
  analysis must compute escape from the producer's frame; escaping controls
  stay heap-backed.
- Duplicating an escape analysis in the backend would drift from the
  reclamation proof. The backend consumes a frontend fact, never re-derives
  escape reasoning.

## Affected contracts and documentation

- Reclamation architecture comments in `src/analysis/reclamation/walk.rs` and
  `src/hir/reclamation/walk.rs` document generic member and member-transaction
  registration plus the placement fact.
- `src/backend/llvm/emit_expr.rs` tuple-materialization comments state why the
  placement is decision-driven and what remains heap-backed.
- No language syntax or external ABI contract changes. Add focused tests to
  `src/hir/reclamation.rs` (parity + placement facts) and
  `src/backend/llvm/tests.rs` (positive frame-image and escaping heap-image
  controls).

## Verification

Baseline is `a30a38a2e` on the 2026-12-23 fresh runtime baseline. Verify:

- `cargo test` focused reclamation parity and placement tests;
- focused LLVM tests asserting non-escaping `(i, i*2)`-style tuples do not
  contain a heap allocation while returned/stored tuples do;
- direct linked-IR correctness control for the motivating tuple path, matched
  against the C/runtime output at a small BOUND before any timing comparison;
- `cargo fmt --check`, `bash scripts/gate.sh quick`, complementary
  conformance selection, directory `praetor validate --warn`, and
  `bash scripts/gate.sh full` before reporting the shared-analysis change.

Timings are not required for WP-A; report whether the linked IR removes the
per-iteration heap call and whether output is identical.

## Implementation result (2026-12-23)

- AST and HIR reclamation now register member transactions and generic member
  methods as specialized synthetic callables, with implicit-receiver metadata
  propagated into the concrete specialization. Generic owner/method type
  parameters use the existing specialization identity and substitution path.
- `TuplePlacementPlan` records frame-safe tuple sites from the solved HIR
  reclamation graph, keyed by producer owner and HIR expression id, plus a
  conservative owner-wide fallback for AST-only emission seams. The proof
  includes globals, external captures, returns, incoming parameters, opaque
  call boundaries, and `foreach`-created tuples as unsafe.
- LLVM tuple materialization consumes the plan. Proven sites emit an aligned
  `alloca i8` image; every other site retains the existing malloc/region path.
- Added AST/HIR parity, positive placement, escaping-return, receiver-publish,
  opaque-call, foreach-loop, and LLVM positive/negative controls.

## Verification evidence (2026-12-23)

- Focused HIR reclamation suite: 50 passed, 0 failed.
- New LLVM tests: `proven_non_escaping_tuple_uses_frame_image`,
  `escaping_tuple_remains_heap_backed`,
  `non_escaping_tuple_in_counted_loop_uses_frame_image`, and
  `tuple_passed_to_opaque_call_stays_heap_backed` all passed.
- Direct linked-IR control from a fresh release compiler: the motivating
  `hash_ops_idio` tuple uses `alloca i8, i64 32, align 8` in `txn_work` and
  its folded loop; linked with
  `clang -O3 -flto -march=native -ffp-contract=off -fdata-sections
  -ffunction-sections -Wl,--gc-sections`, then run at `BOUND=5000000`.
  Briev output `24999995000000` matched the C reference exactly (empty diff).
  The final assembly's hot loop contains no tuple `malloc`.
- `cargo fmt --all -- --check`, `git diff --check`, and the exact
  `cargo nextest ... -E 'test(~conformance_sweep)' --no-tests fail`
  selection passed.
- A `bash scripts/gate.sh quick` run on this branch reached 4573 passed, 1
  failed, 4 ignored; the sole failure is the pre-existing
  `backend::llvm::tests::test_foreach_item_does_not_poison_member_destructure`
  clang link failure (`_start` defined by both the owned entry and Scrt1.o).
  That test's plain clang link predates the owned `_start` change and is
  unrelated to this diff.
- Directory-level `praetor validate --warn` remains nonzero for pre-existing
  complexity findings in large untouched functions (for example
  `expression_composite` and `graph::solve`). The new/changed helper functions
  were kept within the local parameter/complexity limits.


## Final integration verification (2026-12-24)

- `631c18bad` fixed the foreach-destructure standalone link (strip owned
  `_start` when the optimization makes the module libc-free) and refreshed
  `tests/tier1/nested_local_dominance.ir.skeleton` for the proven frame alloca
  and matching main region entry/leave.
- `d446e8cee` lowered the width-literal ratchet for `emit_expr.rs` from 417 to
  416 after the unified materialization removed one literal.
- Final gates: `bash scripts/gate.sh quick` pass (4901/4901), conformance
  selection 1 passed, `bash scripts/gate.sh full` 5641 passed / 24 skipped,
  `cargo fmt --all -- --check` clean, Python harness tests 89 passed.
