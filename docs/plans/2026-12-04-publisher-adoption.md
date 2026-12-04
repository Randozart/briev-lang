# 2026-12-04 — Reclaim fresh-returning helper results (TUI per-turn flat)

**Status:** implemented on `fix/arena-hosted-mmap` (rides with the #221 arena fix).
**Issue:** https://github.com/Randozart/briev-lang/issues/221
**Downstream:** odecode/codebender#66.

## Problem

After the #221 hosted-arena fix, the codebender TUI still grows ~1.2 MB/turn on
its tty path (`tui_key_loop -> tui_submit -> tui_drive -> tui_pump -> tui_draw`).
The non-tty pipe path (`tui_run_lines`) is flat. Valgrind attributes the
"definitely lost" blocks to `tui_draw` (the frame String) and
`briev_str_substr -> briev_bits_to_str` (substrings).

Minimal repros (independent of the TUI), peak RSS K=64:

| program | N=2000 | N=8000 |
|---|---:|---:|
| `/tmp/opencode/sb/sb_leak.bv` (builder) | 14.9 MB | 54.5 MB |
| `/tmp/opencode/sb/plus_leak.bv` (`+` concat) | 41.8 MB | 161.7 MB |

Both linear in N: a helper (`build`) returns a fresh String that the caller
(`spin`) consumes only for `::Length` and drops.

## Root cause

Two independent defects keep fresh `String`/collection storage alive:

1. **The optional `Alloc#` source argument was unmodelled by the reclamation
   walk.** The 2-arg stdlib form `Alloc#(need, Malloc)` (`std/coll_arena.bv`,
   `std/cast_lanes.bv`) hit `args.len() != 1` and marked the *callable*
   `unsupported`. `unsupported` propagates up each caller's call closure, so
   `coll_alloc`, `coll_resize`, `coll_arena_begin`, and the whole TUI render
   path were never classified. `tui_draw` therefore lowered as INHERIT under
   the `tui_*` barriers, where `__briev_region_current` is null and every
   `__briev_region_malloc`/`adopt` degrades to untracked `malloc`. This is the
   same 2-arg precedence gap #221 fixed in `analyze_arena_need`.
2. **A fresh return used only for a scalar projection has no owner.** Even in a
   region, the entry region lives for the whole program, so a per-iteration
   `build(k)::Length` accumulates until the region is left; the value is dead
   after the projection. A `term`/tail return has no later release point at
   all.

## Fix

- **Model the 2-arg source** (`analysis::reclamation::walk` +
  `hir::reclamation::walk`): 1 or 2 arguments both allocate fresh storage; only
  a missing or 3+-argument form is unmodeled. With this, `tui_draw` classifies
  as a region and frees its frame String and substrings at every frame exit.
- **Transfer a fresh pointer result to the caller's region**
  (`ReclamationPlan.transfer_returns` + `__briev_region_transfer`): a function
  whose result is a fresh owned pointer (`String`/`Ptr`) becomes a region — it
  frees its internal allocations at exit — and re-homes the returned value's
  record into the caller's frame so the caller's region owns it (or it is
  returned untracked when the caller has no region). Classification is driven
  by the reclamation graph (an allocation owned by the closure reaches a `ptr`
  return and is not a `container_storage` backing), not a name/type match.
- **Release a fresh value whose only use is a scalar projection**
  (`hir::owned_storage::hoist_scalar_reflect_owner`): bind the fresh call
  result to a synthetic local, read the projection into a second local, and
  release the receiver — all before the enclosing statement. Applied to
  `Let`/`Expression`/`Check`/`Gate`/`Assign` and `Term`/`Tail`. Only a
  proven-fresh call (the `fresh`/`ok_fresh` sets) is bound; a borrow-returning
  call is left alone (never a use-after-free).

Derivation is not name/type match: freshness comes from the per-callable
`fresh_callables` fact, and scalar-ness from the reflector name family the
reclamation walk already treats as non-aliasing.

## Evidence

TUI (scripted tty probe, bounded `RLIMIT_AS=1.5 GB`), `python3
/tmp/opencode/mem_tui.py <harness>/codebender 12 go`:

| build | idle | after 12 turns | delta |
|---|---:|---:|---:|
| baseline | 2228 KB | 17172 KB | 14944 KB |
| this branch | 2348 KB | 12096 KB | 9748 KB |

Repros (peak RSS KB, K=64):

| program | N=2000 before | N=8000 before | N=2000 after | N=8000 after |
|---|---:|---:|---:|---:|
| `sb_leak` | 14876 | 54452 | 1652 | 1780 |
| `plus_leak` | 41824 | 161652 | 2924 | 6260 |

`sb_leak` is flat. `plus_leak`'s `build` returns a static `""` on the `n == 0`
path, so it is `Mixed` (not provably owned) and the caller cannot free the
result unconditionally; the returned String still leaks (the internals are
reclaimed). The TUI's residual ~0.8 MB/turn is the same class: the system/
tool JSON builders are escape **barriers** (they publish into the request /
transcript), so their transient `StringBuilder` images stay untracked. The
barrier's own transients need escape-partitioned region ownership, which this
change does not add.

## Tests

- `analysis::reclamation::tests::a_two_argument_alloc_source_does_not_unclassify_its_callers`
- `hir::reclamation::tests::plan_matches_ast_for_two_argument_alloc_source`
- `hir::owned_storage::tests::scalar_projection_releases_a_fresh_receiver_in_a_tail_call`
- `hir::owned_storage::tests::scalar_projection_does_not_release_a_borrowed_receiver`
- `src/backend/llvm/crash_regressions.rs::a_fresh_pointer_producer_transfers_its_result_and_frees_its_internals`

## Docs

- `docs/architecture/briev-native-runtime.md` — reclamation amendment.
- `BUGS.md` — entry.
