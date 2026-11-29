# `List<struct>` grown-and-returned hands back destroyed nested storage

**Date:** 2026-11-28
**Owner lane:** owned-storage release analysis (HIR)
**Baseline commit:** `main @ afd182f5f`
**Bug record:** `BUGS.md` 2026-11-22 — "a `defn` that creates, appends to and
returns a `List<struct>` hands back a corrupt element store" (OPEN)
**Branch:** `fix/list-struct-return`

---

## 1. Symptom

A `defn` that creates a `List<struct>`, appends to it, and returns it from the
same frame hands the caller a list whose element storage is dead. The caller
reads a garbage handle (or a nested collection handle the callee already
freed), and the program segfaults — with no diagnostic.

Minimal repro (`v1`), built at `main`:

```briev
obj N { name: String; items: List<Int>; };

defn mk() -> List<N> {
    let items: List<Int> = [];
    items <- 11;
    let xs: List<N> = [];
    xs <- N { name: "a", items: items };
    term xs;
};

node main [beginprogram][true] {
    let xs: List<N> = mk();
    Print#(xs[0].name); Print#(" "); Print#(xs[0].items[0] as String); Print#("\n");
    endprogram 0;
};
```

`brievc run` → `exited with signal: 11 (SIGSEGV)`.

The boundary, measured (each point is a build+run that was observed):

| shape | result |
|---|---|
| `List<N>`, `N` has a `List` field, create+append+return in one `defn` | **SIGSEGV** |
| `List<List<Int>>`, create+append+return in one `defn` | **SIGSEGV** |
| `List<N>`, `N` has only scalar/`String` fields, create+append+return | correct |
| `List<String>` (`xs <- s`), create+append+return | correct |
| struct built in a **callee** from a passed-in list (`mk(items)`) | correct |
| same list grown in the **caller** (no `defn` boundary) | correct |

## 2. Root cause — the `<-` insert is invisible to the release pass

The emitted IR for `v1`'s `mk` ends with:

```llvm
member.exit.t106:
  %t151 = load i64, ptr %t0, align 8     ; `items` (the local List<Int>)
  %t152 = call i64 @coll_destroy(i64 %t151)   ; <-- freed here
  %t154 = load i64, ptr %t1, align 8     ; `xs` (the returned List<N>)
  ret i64 %t154
```

`xs[0]` (the `N` object) holds `items`'s handle in its `items` field — the
insert stored the handle, it did not copy the list. Destroying `items` at
`mk`'s exit frees the exact block the returned `xs[0].items` still points at.
`coll_destroy` (`lib/std/cast_lanes.bv:1230`) frees both the object and its
backing block, so the returned element is a dangling handle.

**Why the pass frees it.** `src/hir/owned_storage.rs` decides which locals are
owned and inserts a release at scope exit. Its statement walk `rewrite_list`
has arms for `Let`, `Assign`, `Expression`, `FreeHint`/`KeepHint`,
`Term`/`Tail`/`EndProgram`, `Guarded`, `Block`/`SyncBlock`/`Mutex`/`Defer`,
`Foreach`, and `Match` — and a catch-all `_ => out.push(s)`.

`HirStmtKind::ArrowAssign` (the `dest <- value` insert) falls into that
catch-all. The pass therefore never calls `uses()` on the inserted value, so
the owned local named inside it (`items`, or a `List` bound in a nested
`List<List<Int>>`) is never marked as published. It stays in the `owned` map
and is released at exit.

The machinery that would have caught it already exists and is correct:
`uses()` visits `HirExprKind::StructLiteral` fields and `List`/`Tuple`
elements with `use_arg(.., Mode::Escape, ..)`, and `use_arg`'s Escape path
removes every mentioned identifier from `owned`. It simply never runs for an
`ArrowAssign` value.

**Why the scalar/`String` shapes are safe today.** A `List<String>` insert
aliases the `String` handle too, but `String` locals published this way are not
being released in the observed shapes, so no corruption shows. The defect is
specific to owned `List` locals reachable through the inserted value.

This is the same class as the 2026-11-23 `#158`/`#159` fix ("`xs <- v` names
the CONTAINER element, so no `CollectionInsert` escape was recorded"), but in
the *release* analysis rather than the stack-placement veto.

## 3. Fix

Add the missing `ArrowAssign` arm to `rewrite_list`: the inserted value is a
**store into a container**, so visit the target as a read and the value as an
escape. That mirrors the existing `Assign`-into-non-local arm, which already
drops ownership of stored identifiers ("field/list stores drop ownership
(leak) rather than risk a use-after-free" — the pass's stated contract).

```rust
// 2026-11-28 (`List<struct>` return corruption): `dest <- value` publishes
// `value` into a container. The element store aliases the value's storage
// (nested handles included), so any owned local mentioned in `value` escapes
// the frame with the container and must not be released at scope exit — the
// container owns it now. Mirrors the Assign-into-non-local arm below.
HirStmtKind::ArrowAssign { target, value, .. } => {
    if let Some(t) = target {
        uses(t, owned, ctx);
    }
    use_arg(value, Mode::Escape, owned, ctx, "store");
    out.push(s);
}
```

Also add the matching arm to `use_stmt` (the nested-body walker used by
`uses`), so an `ArrowAssign` inside a block/foreach/guard body is treated the
same way.

`use_arg` already routes a `Call`/`MethodCall` value through `uses()` (so a
fresh call result retains nothing) and a struct literal / bare identifier
through `mention` → `owned.remove`, which is exactly the intended treatment.

## 4. Invariants

1. **Native output is unchanged for every program that already worked.** The
   only IR delta is the removal of a release that provably dangles the returned
   storage. Verify with the tier1/tier2 corpus and the daily smoke.
2. **No new leaks for the scalar copy case.** `List<Int>`/`List<String>` inserts
   of non-owned values are unaffected (nothing in `owned`). The fix only drops
   ownership of *owned* locals mentioned in the inserted value — which are
   precisely the ones the container now carries.
3. **Ownership transfers, it does not leak.** The value escapes into the
   container; the container is returned, so the caller owns the storage and
   frees it when the container dies. This is a transfer, not a leak, for the
   returned-list shape.
4. **The interpreter is unchanged** — this is a backend release pass; the
   reference engine has no owned-release concept.

## 5. Tests

1. `owned_storage` unit: a `defn` that appends a struct-with-`List`-field to a
   returned `List` must NOT emit a release for the nested list.
   (`inserting_an_owned_list_into_a_returned_container_transfers_it`)
2. `owned_storage` unit: the same for a direct `List<List<Int>>` insert.
3. `owned_storage` unit (guard): a `List<Int>` local inserted into a returned
   `List<Int>`-of-`Int` — no owned local is named, so a scalar insert is
   unaffected.
4. Backend/native behavioural fixture: `tests/fixtures/load/list_struct_return.bv`
   + `tests/list_struct_return.rs` — builds and runs the `v1`/`s2` shapes at
   O0/O3, AST and HIR, asserting exact output.

## 6. Ordering

| step | work | gate |
|---|---|---|
| 1 | `rewrite_list` + `use_stmt` `ArrowAssign` arms | `cargo test --lib -- hir::owned_storage` |
| 2 | unit tests (1–3) | green before + red after? no — red before, green after |
| 3 | native fixture + integration test | runs `a 11` / `7` at O0/O3 |
| 4 | full `cargo test --lib`, gate quick | green |
| 5 | `BUGS.md` status + this plan's execution record | — |

## 7. Execution record

**2026-11-28.**

- **Root cause confirmed by IR, not argument.** `v1`'s `mk` emitted
  `call i64 @coll_destroy(i64 %items)` immediately before `ret i64 %xs`;
  `xs[0].items` held that same handle. After the fix the release is gone and
  the function returns `xs` directly.
- **Fix:** the `ArrowAssign` arm added to `rewrite_list` and `use_stmt`
  (`src/hir/owned_storage.rs`), plus D40 in
  `docs/architecture/value-destination-ownership-decision-record.md`.
- **Unit tests red-before / green-after.** With the two new arms temporarily
  neutered, `inserting_an_owned_list_into_a_returned_container_transfers_it`
  and `inserting_an_owned_list_into_a_returned_nested_list_transfers_it` both
  fail; with the arms in place all 29 `hir::owned_storage` tests pass.
- **Native gate.** `tests/list_struct_return.rs` +
  `tests/fixtures/load/list_struct_return.bv` build and run `a 11` / `7` at
  O0/O3, AST and HIR. The same fixture SIGSEGVs at `main` before the fix.
- **Reproduced shapes now correct:** `v1` (`List<struct>` with a `List` field),
  `s2` (`List<List<Int>>`), and the original `f594b` (two nested `List` fields).
  Previously-correct shapes (`v2`, `s1`, `f594`, `f3109`) are unchanged.

Corpus IR-diff and full-suite results are recorded with the commit.

### Verification results (2026-11-28)

- `cargo test --lib` — **4050 passed, 0 failed, 2 ignored** (includes the 3 new
  unit tests).
- tier1 corpus IR diff (pre-fix binary vs post-fix binary, all 100 programs):
  **100 identical, 0 differ** — native emission is unchanged for every existing
  fixture; only the buggy shape's release is removed.
- `cargo test --test reclamation_runtime` (5, incl. Valgrind),
  `--test enum_list_lifetime_regression`, `--test list_ffi_zero_copy`,
  `--test contextual_enum_collections`, `--test dyn_list_interpreter_parity` —
  all pass.
- `bash scripts/gate.sh quick` — **pass**.
- Praetor on `src/hir` — 47 diagnostics before and after; **no new diagnostic**
  in `owned_storage.rs`.
- `bash benchmarks/ll_determinism_check.sh --quick` — clean (see commit).


