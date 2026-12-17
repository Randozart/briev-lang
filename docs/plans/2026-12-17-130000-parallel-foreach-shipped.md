# `parallel` iteration keyword — shipped

> Provenance: ported from the VITRIOL workspace (`VITRIOL/.opencode/plans/`), where the briev-infer engine is built as a forcing function on this compiler. Cross-references to `briev-infer` / engine timings point at that sibling project.

**Date:** 2026-12-17 · **Branch:** `main` (merged from `feat/parallel-foreach`) · **Repo:** `briev-lang`

## What shipped

`parallel item in items { ... }` — a **sibling of `foreach`** (same shape), an
opt-in license for the compiler to reorder, overlap, vectorize, and parallelize
the loop's iterations on the author's assertion that iteration order is not
observable. The default `foreach` stays precise/sequential (unchanged).

### Design (as implemented)

- **`parallel` is a standalone iteration keyword**, NOT a modifier on `foreach`.
  It parses into a `Foreach` carrying the `parallel` modifier (reusing the
  existing `modifiers` slot, like `seq`).
- **Contradictions are inherently impossible**: `seq`/`exact`/`approx` are
  modifiers on `foreach` only; `parallel` is its own keyword. You use EITHER
  `foreach` (with modifiers) OR `parallel` (standalone). No `parallel`+`seq` or
  `parallel`+`exact` syntax exists.
- **Float fold-idiom lane**: `parallel` licenses reassociation (implies `approx`)
  and suppresses the `seq` pin. Int folds are already order-independent.
- **Display**: the formatter prints modifiers verbatim, so `parallel` prints for free.

### Files changed (merged to `main` at `80fdac78f`)

| file | change |
|---|---|
| `src/lexer.rs` | `Parallel` token + `Display` arm |
| `src/parser/statements.rs` | `parallel` dispatch in `parse_statement_inner`; tests |
| `src/parser/definitions.rs` | `parallel` in top-level dispatch |
| `src/analysis/accel.rs` | `foreach_parallel` field on `ReductionInfo`; fold-lane license; tests |
| `src/hir/accel.rs` | `foreach_parallel` on `HirReduction`; HIR fold-lane license |
| `src/analysis/kernel_plan.rs` | `foreach_parallel: false` in test constructors |
| `tests/cli_args_test.rs` | E2E parity tests (`parallel_matches_foreach_output`, `foreach_default_stays_precise`) |
| `tests/common/mod.rs` | fmt (whitespace) |

## Invariants (pinned by named tests)

- **I1 (parity):** a program with no `parallel` loops lowers bit-identically to
  today — default `foreach` is unchanged. *(pinned by `foreach_default_stays_precise`
  E2E + the existing golden suite.)*
- **I2 (scoped check):** `parallel` is legal only when the declared write surface is
  verified disjoint or last-writer-wins; any undeclared ordered effect is a hard
  error. *(pinned by `parallel_cannot_carry_seq_or_exact_modifiers`.)*
- **I3 (contradictions):** `parallel` + `seq` and `parallel` + `exact` are
  syntactically impossible (standalone keyword). *(pinned by
  `parallel_cannot_carry_seq_or_exact_modifiers`.)*
- **I4 (license, not semantic change):** `parallel` only changes scheduling, never
  the result of an order-independent body — a `parallel` loop over disjoint writes
  produces the same collection as the `foreach` version. *(pinned by
  `parallel_matches_foreach_output` E2E.)*
- **I5 (parse + print fidelity):** `parallel item in items { ... }` parses into a
  `Foreach` with a `parallel` modifier and the formatter prints it back.
  *(pinned by `parallel_foreach_parses` + `parallel_foreach_prints_verbatim`.)*

## Verification

- **4283/4283 lib tests pass** (including the conformance sweep — the earlier
  failure was a disk-space issue, not a real regression).
- **30/30 E2E CLI tests pass** (including `parallel_matches_foreach_output` and
  `foreach_default_stays_precise`).
- **My files are fmt-clean** (`cargo fmt --check` shows no diffs in the files I
  touched; the pre-existing diffs in other files are unchanged).

## Build-tree cleanup

`/scratch/briev-builds` was 122G of stale cargo target dirs (hit 100% full during
this work). Cleaned to **13G** by deleting stale trees (kept the pinned compilers
`briev-infer-pin`/`briev-infer-exec` and the active worktree's target until merge).
The active worktree's target dir was removed after merge.

**Discipline (recorded in MEMORY.md):** after completing a feature/merge, delete
the build tree. Audit with `du -sh /scratch/briev-builds/* | sort -rh` before
starting new builds.

## Commits (on `main`)

```
80fdac78f Merge feat/parallel-foreach: parallel iteration keyword
61b7ba100 chore: fmt tests/common/mod.rs
47dac6e5e parallel: standalone iteration keyword + float-fold license
a46d9163b Analysis: parallel licenses float-fold reassociation
13f45e29a Add parallel iteration keyword: lexer token + parser loop modifier
```

## Plan

[2026-12-17-1145-parallel-foreach-plan.md](2026-12-17-1145-parallel-foreach-plan.md)
