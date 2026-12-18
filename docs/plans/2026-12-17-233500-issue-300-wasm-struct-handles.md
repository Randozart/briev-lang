# Issue #300 — WASM struct-handle and boundary values

- **Created:** 2026-12-17T23:35:00+01:00 (Europe/Amsterdam; 22:35:00Z)
- **Purpose:** Make issue #300's RBV/WASM struct-handle shapes compile to valid
  LLVM and preserve values across state, calls, lists, and match joins.
- **Baseline:** origin/main `ea2116da1` in the dedicated `/tmp/briev-300`
  worktree; release binary built from that commit.
- **Scope:** imported/static struct values held in root state, read through
  lists or txn bodies, returned/passed across function boundaries, and selected
  by mixed construct/list `match` arms; plus dynamic `n as String` in a
  returned struct when reproducible. No language or ABI contract changes.
- **Approach:** Reproduce each reported shape against the baseline binary,
  classify whether the remaining defect is state-slot representation, handle
  conversion, element indexing, or match-arm phi unification, and fix the
  shared derivation/emission helper rather than a fixture-specific arm. Add
  behavioral regression tests that produce valid IR and run on wasm32.
- **Alternatives/tradeoffs:** A local per-fixture workaround (e.g. keeping structs
  in a one-element `List`) is rejected: it hides the compiler defect and does
  not generalize. Rewriting all state slots to i64 would disturb exact-width
  scalar/array layouts and is out of scope; only aggregate/handle storage may
  need a uniform boxed-word rule.
- **Affected contracts/docs:** `%State` aggregate storage and call/return ABI
  comments in `src/backend/llvm/{mod.rs,helpers.rs,emit_expr.rs}`; add the bug
  entry to `BUGS.md` after the fix. No syntax or public ABI change.
- **Verification:** targeted Rust tests plus clang IR validation on both native
  and `wasm32-unknown-wasi`; compile/run minimal wasm fixtures against the Node
  harness where applicable; run `bash scripts/gate.sh quick`, the required
  conformance-sweep complement, and Praetor on touched source directories.
- **Falsifier:** if a reported shape is already valid on baseline and no
  corresponding defect remains, document it as verified rather than inventing a
  code change; if a fix changes unrelated scalar state layouts, reject it.

## Findings

- Reproduced the reported root-state failure on `ea2116da1` using the full
  AssemBLOCK RBV program with a direct `let doc: Document = emptyDocument();`:
  `%State` carried an `i128` field for `doc`, and `getRev(doc)` emitted
  `load i128` followed by `inttoptr i128`.
- Root cause in `push_field_type`: a `StaticStruct`'s `ResolvedType` stores its
  aggregate byte size in `min_bits`/`max_bits`; when that entry exists before
  `build_field_index`, the exact-width branch misreads a >8-byte aggregate as
  an `i128` scalar. Static-struct values are boxed `i64` handles
  (`llvm_ret_abi_type`), while `obj`/collection handles remain target-width
  (`i{int_bits}`).
- The mixed struct-match shape from comment 7813553803 still failed on
  `ea2116da1` in a full wasm32 build: a `List<Session>` element read loaded
  `i32` at the target-word slot while a fresh literal carried the boxed `i64`
  handle, producing `phi i64` with an `i32` edge in `@step`. The fix widens
  static-struct element handles to i64 at the collection read boundary; `obj`
  and collection handles remain target-width.
- Fresh `n as String` in a returned struct and direct list/field reads in a
  txn were also valid on `ea2116da1` in isolation; their combined wasm32 shape
  is covered by the second regression test rather than by a speculative code
  change.

## Results

- 2026-12-18T00:54:00+01:00 — Implemented two shared boundary fixes:
  StaticStruct state slots always use the boxed i64 carrier in
  `push_field_type`; collection/array element reads widen a StaticStruct
  element to that carrier before match/return/call use. Added the
  `tests/fixtures/wasm_parity/struct_handles_issue300.bv` runtime fixture,
  filled the parity harness's `briev_bits_to_str` host import (it was a zero
  stub that silently shortened dynamic strings), and added the
  `tests/issue300_wasm_struct_handles.rs` aggregate-metadata regression.
- Full AssemBLOCK RBV with direct `let doc: Document` changed from
  `%State` `i128` + `load i128`/`inttoptr i128` on baseline to a one-word `i64`
  slot + `load i64`/`inttoptr i64`; the wasm build and IR verifier pass.
- `cargo test --release --test issue300_wasm_struct_handles`: 1 passed.
- `cargo test --release --test wasm32_parity
  wasm32_and_native_agree_on_the_exit_status`: 1 passed (native and wasm exit
  both 27; `n as String` length is preserved through the struct return).
- `cargo nextest run -p briev-compiler --lib -E
  'test(~conformance_sweep)' --no-tests fail`: 1 passed.
- `bash scripts/gate.sh quick` (with writable `HOME=/tmp/briev-home` and a
  temporary `z3` symlink): library suite passed, including 4293 unit tests and
  the conformance selection; 194/198 integration tests passed. Four
  `daily_use_smoke` socket/loopback golden tests failed under the restricted
  sandbox with `bind-failed`/zero sockets, unrelated to this change.
- `praetor validate --warn --target /tmp/pt300` (changed test files): passed.
  The `src/backend/llvm` directory still reports its pre-existing complexity
  warnings (including on `push_field_type` and `emit_index_with_obj`); no new
  diagnostic class was introduced.

- 2026-12-18T08:00:00+01:00 — Final integration qualification after both
  implementation commits (`6c4399ade`, `b34140a37`): focused
  `issue300_wasm_struct_handles`, `wasm32_parity`, and
  `width_literal_ratchet` suites passed; `bash scripts/gate.sh quick`
  **4574/4574** (3 excluded); the complementary conformance-sweep command
  passed; and the full workspace gate passed **5115/5115** (21 skipped).
  Praetor reported no new diagnostic class on the touched files. The fix is
  ready to merge; no language or ABI contract changed.
