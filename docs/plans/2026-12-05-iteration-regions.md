# 2026-12-05 — Iteration regions: reclaiming per-iteration transients in self-tail loops (#223)

**Status:** implemented on `fix/arena-hosted-mmap` (extends PR #222 / issue
#223). **Issue:** https://github.com/Randozart/briev-lang/issues/223
**Downstream:** odecode/codebender#65 (TUI ~88 KB/turn).

## Problem

A fresh heap value returned by a callable and dropped by its caller is never
reclaimed when the enclosing loop is a direct self-tail recursion:

- `entry_region` is absent (module-level allocating global), so allocations
  made under `Mode::Inherit` never enter a frame and stay plain `malloc`s;
- even with the entry region formed, `main`'s frame lives for the whole
  process, so per-iteration values accumulate until process exit;
- the recursive callables themselves (`rr_alloc_at`, `rr_concat_at`,
  `rr_json_at`) are refused a region by the recursion guard: *"an added return
  epilogue would block LLVM tail-call elimination and turn a bounded sampling
  loop into stack growth"*.

Measured on `c871b6f74` (`/tmp/opencode/repro223.bv`):

| case | N=1 000 | N=100 000 | slope |
|---|---:|---:|---:|
| alloc | 1 972 KB | ~11 400 KB | ~96 B/iter |
| concat | 1 996 KB | ~11 400 KB | ~96 B/iter |
| json | (2 000) 12 132 KB | ~512 900 KB | ~5.1 KB/parse |

Valgrind (json 100): 103 309 bytes definitely lost + 255 100 indirectly lost.

## Root cause

The recursion guard is correct for the *plain* recursive form: a region frame
is an `alloca`, and any alloca disables LLVM tail-recursion elimination. The
one consumer that can bound a recursive callable's per-iteration lifetime is
the **loop**: the tail-loop lowering (`try_emit_tail_loop_backedge`) already
turns a direct self-tail call into a parameter-store + `br header`, so a
region can be entered at the iteration head and left at the backedge. The
frontend reason string says exactly this: *"recursive region needs an
iteration-boundary consumer"* — the loop lowering is that consumer.

## Fix

**Iteration regions.** A callable that is

1. a direct self-tail recursion whose every self-call is in tail position
   (`analysis::tail_recursion` / `hir::tail_recursion` class `TailRecursive`),
2. has no *other* cycle back to itself (pure direct self-recursion), and
3. satisfies the ordinary region proof (closure classified; its allocations
   reach neither the returned value, incoming storage, globals nor an escape
   root),

becomes a region whose frame is scoped to the **loop iteration**, not the
activation:

- the frontend marks it in `ReclamationPlan.iteration_regions` (subset of
  `regions`);
- the backend lowers it with the existing tail-loop lowering (the only
  iteration-boundary consumer) and emits `__briev_region_enter[_closed]`
  at the head of the loop body and `__briev_region_leave` at the backedge,
  immediately before the parameter stores + `br`;
- non-backedge returns (`term`/base case) keep the ordinary leave, so every
  path leaves exactly once;
- when the closure contains a barrier/grower the region is also *closed*
  (owns allocations made beneath descendant barriers), which is what lets the
  parse tree survive `coll_alloc`'s suspend while still being freed at the
  backedge.

No heap-frame runtime: the frame alloca sits above the loop header and is
reused per iteration (the pattern the owned-tail-slot machinery already uses),
so no stack growth and no TCE dependence.

The backend intersects `iteration_regions` with the functions it actually
loop-lowered (`AnalysisResults::tail_loop`); any difference falls back to the
previous classification (no region, or ordinary closed region), never to a
recursive region with an activation-scoped frame.

## Invariants

- A region's per-iteration frame must not own anything that the next
  iteration (or the caller) can read: the ordinary region proof already
  requires the closure's allocations to be disjoint from the returned value
  and from incoming storage, and self-call arguments are copied into the
  callee's parameters during the proof walk.
- Every path through a loop-lowered iteration region leaves exactly once:
  backedge → leave before `br`; base-case `ret` → leave emitted by the
  reclamation lowering.
- `iteration_regions ⊆ regions`; `closed_regions` is unchanged and may
  overlap. Non-lowered iteration candidates are demoted before lowering.

## Tests

- AST + HIR classification (self-tail loop is an iteration region; mutual
  recursion is not; a returned fresh pointer is not; a self-call argument
  carrying an owned allocation is not).
- HIR/AST plan parity.
- Backend lowering: loop-lowered iteration region emits enter at the header,
  leave at the backedge, leave at the base-case ret; non-iteration recursive
  functions are unchanged.
- `crash_regressions` runtime: dropped fresh results in a self-tail loop are
  reclaimed (flat RSS), no double free.

## Evidence

`/tmp/opencode/repro223.bv`, release `brievc`, `RLIMIT_AS` 1.5 GB:

| case | N=1 000 before | N=100 000 before | N=1 000 after | N=100 000 after | N=1 000 000 after |
|---|---:|---:|---:|---:|---:|
| alloc | 1 972 KB | ~11 400 KB | 1 960 KB | 1 868 KB | 1 784 KB |
| concat | 1 996 KB | ~11 400 KB | 1 900 KB | 1 936 KB | 1 948 KB |
| json | (2 000) 12 132 KB | ~512 900 KB | 1 964 KB | 1 868 KB | 1 868 KB |

Valgrind: per-iteration leaks 146 KB / 49 KB / 358 KB → 0; the residual
constant ~230 bytes in 10 blocks is `arg()`'s process-lifetime argv copy on
the module-global variant. Outputs match the reference; the no-global
(entry-region) variant stays correct and valgrind-clean.

Downstream (`codebender-wt-65` @ `cb-65-final-leak`, scripted TUI probe
`mem_tui.py … 40 go`, frozen fixture):

| compiler | idle | after 40 turns | delta/turn |
|---|---:|---:|---:|
| pinned release (`e074852ca`, what the harness ships) | 2 558 KB | 6 104 KB | ~89 KB |
| #222 branch baseline (`c871b6f74`) | 2 568 KB | 4 796 KB | ~56 KB |
| + iteration regions (this branch) | 2 572 KB | 4 770 KB | ~55 KB |

Iteration regions do not move the TUI probe on their own: codebender's
per-turn parse loops are *mutual* recursion (`json_array_depth ↔
json_value_depth ↔ …`), which the direct-self-tail consumer cannot lower, and
the remaining parse-tree storage is owned by callers whose aggregate results
reference it. That residual is recorded in `BUGS.md`; the probe still lands
past the shipping ~88 KB/turn through the #222 work this branch sits on.

## Docs

- `docs/architecture/llvm-memory-management.md` — iteration-region section.
- `BUGS.md` — issue entry with the residual (escape-barrier transients that
  never enter any region remain out of scope).
- This plan: evidence table filled from the frozen-harness A/B.
