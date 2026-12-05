# 2026-12-04 — hosted arena: independent mmap + correct %State injection (#221)

**Status:** implemented on `fix/arena-hosted-mmap`.
**Issue:** https://github.com/Randozart/briev-lang/issues/221
**Downstream:** odecode/codebender#66.

## Problem

A hosted Linux program that set `needs_arena` — i.e. anything whose stdlib
`Alloc#` lanes were reachable from a node — aborted with
`malloc(): invalid size (unsorted)`, and a `%State` layout whose tail field was
an exact-width `i8` was rejected as invalid IR.

Baseline reproduction (small, self-contained — no harness needed):

```briev
type Small: Int { spec Bits: 8; };
let x: Int = 0;
let x: Int = 0;   // diamond-import duplicate: top-level lets have no dedup key
let y: Int = 0;
let y: Int = 0;
let flag: Small = 0;
node churn [x < 3][x == 3] {
    let a: Int = Alloc#(64) as Int;
    Store#(a, x);
    flag = 1;
    x = x + 1;
    when x == 3 { println!(Load#(a)); };
    term;
};
```

Baseline: `error: the compiler produced invalid IR … '%t64' defined with type
'i64' but expected 'i8'`. Instrumentation showed `field_index_map` holding three
entries (`model_table`, `registered_tools`, `done`) against five `field_types`
(`i64, i64, i64, i64, i8`); `cycle_count` collided with `registered_tools` and
`__arena_ptr` landed on `done`'s `i8` slot.

## Root causes

1. **Hosted arena is `brk`-backed.** `emit_arena_init` did `brk(0)` then
   `brk(base+size)`; `emit_arena_grow_hosted` extended via `brk`. libc `malloc`
   drives the same program break, so the two corrupted each other.
2. **Synthetic fields injected at `field_index_map.len()`.** The map is
   name-keyed; a diamond import splices the same top-level `let` twice
   (`dedup_items_with_origins` gives lets no dedup key), so the map is shorter
   than the parallel `field_types`/`field_briev_types` vecs. The injected i64
   arena triples reused a live field's index *and* its width.
3. **`analyze_arena_need` ignored the explicit source arg.** `Alloc#(size,
   Malloc)` (stdlib `coll_arena.bv`) still marked `needs_arena` inside a node.

## Fix

- **mmap backing.** New inline-syscall helpers (`emit_linux_syscall` +
  `emit_mmap_syscall` / `emit_munmap_syscall` / `emit_mremap_syscall`) built on
  the shared `resolve_syscall_number` table. Hosted init = anonymous `mmap`
  (`PROT_READ|PROT_WRITE`, `MAP_PRIVATE|MAP_ANONYMOUS`); grow =
  `mremap(MAYMOVE)` with the cursor rebased; teardown = `munmap(base, end-base)`
  and base reset to 0. Embedded `@embedded_heap` and non-Linux
  `@malloc`/`@realloc` paths unchanged.
- **Correct injection.** `inject_synthetic_field` takes the index from
  `field_types.len()` and pushes llvm+briev type in lockstep with
  `push_field_type`.
- **Explicit source.** `alloc_strategy_for` resolves `Arena`/`Malloc`/`Alloca`/
  custom before the scope default; only `Arena` sets `needs_arena`.

## Evidence

(paste the acceptance run here)

## Tests

- `crash_regressions::arena_injection_uses_the_field_list_not_the_name_map`
- `crash_regressions::hosted_arena_is_mmap_backed_not_brk`
- `allocation::arena_reachability_probe::explicit_malloc_source_does_not_enable_arena`
- `allocation::arena_reachability_probe::explicit_arena_source_enables_arena`
- `daily_use_smoke::arena_folded_loop_uses_arena` (runtime + no-brk IR)

## Docs

- `docs/architecture/briev-native-runtime.md` — 2026-12-04 amendment.
- `BUGS.md` — #221 entry.
