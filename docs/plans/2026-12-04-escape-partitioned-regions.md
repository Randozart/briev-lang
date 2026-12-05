# 2026-12-04 — Escape-partitioned region ownership (flat TUI)

**Status:** implemented on `fix/arena-hosted-mmap` (rides with the #221 arena
fix and #222). **Issue:** https://github.com/Randozart/briev-lang/issues/221
**Downstream:** odecode/codebender#66.

## Problem

After #221/#222 the codebender TUI still grew ~0.84 MB/turn. The residual is
transient storage allocated inside **escape barriers**: the per-turn
system/tool/request JSON builders (`src/agent/request.bv`:
`messages_to_openai_json_at`, `req_calls_json_at`, `tools_to_openai_json_at`,
and their `std/string_builder.bv` callees) publish into the request/transcript,
so the reclamation proof marks them barriers. A barrier emits
`__briev_region_suspend` and its `region_malloc`/`adopt` degrade to untracked
`malloc`, so its transient `StringBuilder` backing is never reclaimed.

The all-or-nothing region proof cannot express "free the parts that do not
escape, keep the parts that do."

## Root causes

1. **Enum variant constructors were unclassified.** The reclamation walk's
   `constructor_key` stripped a `.` qualifier, but a variant is spelled with
   `::` (`Role::Assistant`). Every callable that built an enum value was marked
   `unsupported`, and `unsupported` propagates up every caller's call closure.
2. **An unresolved operand/base type was treated as a user-operator effect.**
   `binary`, `unary` and `indexed_base` marked the callable `unsupported`
   whenever `expression_type` returned `None`. `struct`-field reads resolve to
   no type in the reclamation universe (`r.ok`, `r.error`, `r.matches`), so
   every `struct`-field comparison, negation or `List` index unclassified its
   whole callable. In the TUI that poisoned the tool renderers
   (`render_glob`, `render_glob_loop`) and — through `capture()` of the
   unclassified operands into the `$external` global — the `StringBuilder`
   helpers (`with_capacity`, `builder_ensure`, `append_str`). Those helpers then
   became escape barriers, so every builder backing leaked. A resolution gap is
   not evidence of a user-operator effect; capture conservatively instead.
3. **A transfer region was demoted by another root's escape proof.** A
   `String`-returning builder is a transfer region in its own root (it owns and
   frees its internals and hands the result to the caller via
   `__briev_region_transfer`). But when a caller stores that result in
   `%State`, the *caller's* root sees the allocation reach a global and marks
   the builder an escape barrier. The union across roots let that demote the
   producer, so it suspended and stranded its internals.

## Fix

- **Recognize `::`-qualified variant constructors** in both reclamation walks
  (`analysis::reclamation::Graph::constructor_key`,
  `hir::reclamation::graph::Graph::constructor_key`). A constructor call is
  now modelled as a fresh aggregate of the current callable, exactly like a
  `Foo(...)` construction, so it no longer unclassifies its callers.
- **Treat an unresolved type as a resolution gap, not a user-operator effect**
  in `indexed_base`, `binary` and `unary` (both walks). When
  `expression_type` is `None`, capture the operands conservatively (so their
  storage is observed) but do **not** mark the callable `unsupported`. Only a
  resolved type with user operators still unclassifies.
- **Escape-partitioned ownership: a transfer region proven in its own root is
  never demoted to a barrier.** The own-root proof is a property of the
  callable's body: no allocation it owns reaches its own globals or incoming
  storage, and its result is a fresh pointer the transfer re-homes. When a
  caller publishes the returned value, the escape is the *caller's*, handled by
  the transfer at the return. `Accumulator.own_transfer` records the callables
  that are transfer regions in their own root, and `analyze` retains them out of
  `barriers` after the union. The producer now keeps its region frame, frees
  its transient backing at exit, and transfers only the result.

Derivation is not name/type matching: constructor recognition uses the
registered variant set; the transfer proof uses the reclamation graph
(fresh-pointer return, disjoint incoming storage, non-container-storage
returned allocations).

## Evidence

(see the PR body / results section below — filled from the frozen-harness A/B)

## Tests

- `analysis::reclamation::tests::enum_variant_constructor_is_classified`
- `analysis::reclamation::tests::a_transfer_region_is_not_demoted_by_a_caller_escape`
- `hir::reclamation::tests::...` (parity)

## Docs

- `docs/architecture/llvm-memory-management.md` — reclamation amendment.
- `BUGS.md` — entry.
