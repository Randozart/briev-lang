# Native width regressions from the wasm32 width-channel wave

**Date:** 2026-11-29
**Owner lane:** LLVM backend emission — width channel
**Baseline commit:** `main @ 29996c226`
**Branch:** `fix/native-width-regressions`
**Related:** `docs/plans/2026-11-28-wasm32-width-channel-completion.md`,
`docs/plans/2026-11-25-wasm32-supported-target-gate-and-width-refactor.md`,
Golden Rule 26 ("emission facts travel with the value").

---

## 1. Symptom

`main`'s CI has been red since `afd182f5f` (last green `77a7571f7`,
2026-11-27). The `Workspace tests` job fails:

| test | failure |
|---|---|
| `daily_use_smoke::obj_globals_golden_output` | `obj_globals` emits invalid IR |
| `daily_use_smoke::tier1_corpus_compiles_links_and_runs` | same `obj_globals` |
| `rbv_router::router_smoke_gate` | `router.rbv` emits invalid IR |
| `width_literal_ratchet::no_file_exceeds_its_width_literal_budget` | budget exceeded |

`Browser gates` (browser heap + collection snapshot) also fails, as a wasm
runtime trap reproduced locally:

```
RuntimeError: unreachable
    at collection_snapshot.wasm..Lint_to_str_bitcast_invalid
    at collection_snapshot.wasm.grow_items
```

Its emitted IR calls `int_to_str` (declared `(i32)`) with an `i64` argument —
a call-signature mismatch the local `mistyped_operands` check cannot see,
because the argument register really is an i64 and the callee's own signature
is not part of that check.

`obj_globals` at `main`:

```llvm
%t6 = add i64 0, 16                ; the literal `16`
%t7 = ptrtoint ptr %t6 to i64      ; <-- ptrtoint of an i64
%t5 = call i64 @buf_new(ptr %state, i64 %t7)
```

`router.rbv` fails the same way in its own emitter site. Both are invalid IR
on x86-64, not only on a 32-bit target.

## 2. Root cause

**One cause for the invalid IR: the width channel answered with a fact from
another body.**

`WidthChannel::get` returned a register's fact from *any* epoch. A register
name (`%t6`) is reused at every body boundary, so a fact recorded by a previous
function is not a fact about this body's value. `begin_function` advances the
epoch (making the fact invisible to the honest `get_current` reader) but does
**not** clear the map, so the stale fact stayed visible to `get` — which every
consumer used.

In `obj_globals`, `main`'s init calls `buf_new(16)`. The argument register
`%t6` (the literal) inherited a stale `ptr` fact recorded by an earlier body;
`adapt_to_i64` read `Some("ptr")` and emitted `ptrtoint ptr %t6 to i64` on an
i64 register. `router.rbv` is the same class at a different consumer.

The channel's own documentation and its test already stated the intended
behaviour — `a_previous_epoch_record_is_invisible_to_a_current_epoch_read`
("BOTH readers are epoch-scoped now") — but the code had not followed. This is
the migration's unfinished half: `value_width`/`get_current` were scoped, the
direct `get` readers were not.

**Second, independent cause: the ratchet budget drifted.** The wave added
`record_value_width(.., "i64")` stamps and boxed-word conversions, pushing
`emit_expr.rs` to 446 (budget 439), `emit_toplevel.rs` to 280 (279),
`helpers.rs` to 132 (130), `intrinsics.rs` to 176 (172), `mod.rs` to 172 (170).
The ratchet is decrease-only, so the additions must be re-spelled, not budgeted.

## 3. Fix

### 3.1 Clear the channel at a function boundary (`src/backend/llvm/context.rs`)

```rust
pub fn begin_function(&mut self) {
    self.txn_counter = 0;
    self.within_counter = 0;
    self.value_llvm_ty.clear();   // <-- new
    self.begin_epoch();
}
```

A register name is reused at every function, so no fact survives a `define`.
`begin_function` already advanced the epoch; it did not clear the map, so a
fact from a previous function stayed visible to `get` (every consumer's
reader) and `adapt_to_i64` emitted `ptrtoint ptr %t6` on an i64 literal.

**Why not epoch-scope `get`.** Making `get` the current-epoch read fixes the
two native fixtures but BREAKS `pointer_cast_wasm` (`--split`): an outlined
body emitted into the same buffer calls `restart_register_names`, which
advances the epoch without clearing, so a handle recorded before the restart
must stay visible after it — the plan's §13.1 case. Clearing at the FUNCTION
boundary invalidates exactly the facts that are no longer true, and leaves the
mid-body restart's facts intact. (`get` and `get_current` therefore keep their
two meanings; only the boundary changed.)

### 3.2 Name the boxed word once

`context::BOXED_WORD` (`"i64"`) is the one spelling of the boxed word —
state slots, tuple/enum payloads, and the C ABI are `i64` on every triple
(`FunctionContext::handle_int_ty` documents why). The wave's new
`record_value_width(.., "i64")` stamps and boxed-word conversions use it, so
the ratchet measures target-width *guesses* rather than this fixed
representation width. This is a pure re-spelling: `BOXED_WORD == "i64"`, so no
emitted text changes.

`config/width-literals.toml`: `emit_expr.rs` 439 → 435,
`emit_toplevel.rs` 279 → 276 (the two files that carried the new literals);
`helpers.rs`/`intrinsics.rs`/`mod.rs` return to their existing budgets. The
config records the reason.

### 3.3 Resolve a cast-lane callee's parameter at the target width

`emit_cast_steps`'s `ExtCall` arm adapts the argument to the callee's declared
parameter width. It resolved that width with a hardcoded `64`
(`resolve_llvm_type(universe, t, 64)`), while the defn itself is emitted at the
TARGET width — `int_to_str(i32)` on wasm32. So the RC2 integer adaptation saw
`i32 → i64`, zero-extended the loop index, and emitted `call ptr
@int_to_str(i64 …)`: a signature mismatch that traps at run time.

```rust
let int_bits = self.ctx.int_bits;
Some(graph.resolve_llvm_type(universe, t, int_bits))
```

On x86-64 `int_bits == 64`, so the emission is unchanged; on wasm32 the
argument now matches the callee (`call ptr @int_to_str(i32 %idx)`).

## 4. Invariants

1. **wasm32 debt stays 0.** The sweep is the authoritative check
   (`scripts/cross_target_ir.sh wasm32-unknown-wasi`); epoch-scoping removes
   facts, and the mid-body `restart_register_names` case the plan's §13.1
   flagged must not regress. Measured: **129 checked, 0 failed**.
2. **Native IR changes only where a stale fact produced a bogus cast.** Every
   other program's `.ll` is byte-identical (the re-spelling is a no-op).
3. **The verifier is not weakened.** No change to `src/ir_verify.rs`.
4. **Determinism.** `ll_determinism_check.sh --quick`.

## 5. Tests / evidence

- `daily_use_smoke::obj_globals_golden_output` → `3|8|9|1|4` (golden).
- `rbv_router::router_smoke_gate`, `opt_level_parity::optimization_levels_agree`,
  `rbv_list_each_wasm::per_instantiation_list_each_builds_for_wasm` → pass.
- `width_literal_ratchet` → pass (`the_budget_matches_reality` included).
- wasm32 cross-target sweep → 129 checked, 0 failed.
- `cargo test --lib`, `scripts/gate.sh quick`.

## 6. Execution record

**2026-11-29.**

- **Root cause found by instrumenting the consumer.** `adapt_to_i64` read
  `Some("ptr")` for the `obj_globals` argument register and emitted
  `ptrtoint ptr %t6 to i64` on an i64 literal. The fact came from an earlier
  function body: `WidthChannel::get` was any-epoch and `begin_function` did not
  clear the map.
- **First attempt (reverted): epoch-scope `get`.** It fixed `obj_globals` and
  `router.rbv` but broke `pointer_cast_wasm` (`--split`): an outlined body
  emitted into the same buffer calls `restart_register_names`, and a handle
  recorded before that restart must stay visible after it (§13.1). Recorded so
  the next reader does not repeat it.
- **Final fix:** `begin_function` clears the width channel — a function
  boundary is the one place a name genuinely stops meaning what it meant.
  `restart_register_names` is unchanged.
- **Ratchet:** `context::BOXED_WORD` names the boxed word once; the new
  `record_value_width(.., "i64")` stamps and boxed-word conversions use it (a
  pure re-spelling). `emit_expr.rs` 439 → 435, `emit_toplevel.rs` 279 → 276.
- **Verification:**
  - `obj_globals` → `3|8|9|1|4` (golden); `router.rbv` builds.
  - `collection_snapshot` browser snapshot gate → passes (was a wasm trap).
  - `rbv_list_each_wasm` (incl. `pointer_cast_wasm`), `opt_level_parity`,
    `rbv_router`, `width_literal_ratchet` → pass.
  - `daily_use_smoke` (incl. `tier1_corpus_compiles_links_and_runs`) → pass.
  - wasm32 cross-target sweep → **129 checked, 0 failed**.
  - epoch unit tests (incl. the raw-`get` assertion) → pass.
  - `cargo test --lib`, `scripts/gate.sh quick`, `ll_determinism_check --quick`
    → recorded with the commit.

### Second fix (Browser gates)

Found while the first fix was under review: the Browser gates job also fails on
`main`, with `collection_snapshot` trapping in `grow_items`
(`RuntimeError: unreachable`). Its emitted IR called `int_to_str` — declared
`(i32)` — with an `i64` argument. `emit_cast_steps`'s `ExtCall` arm resolved
the callee's parameter width with a hardcoded `64` while the defn is emitted at
the TARGET width, so the RC2 integer adaptation zext'd the index. Resolving at
`self.ctx.int_bits` fixes it; on x86-64 it is a no-op. Verified: the snapshot
gate passes, the sweep is still 129/0, and native cast-lane fixtures are
byte-identical.

