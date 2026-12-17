# `parallel` iteration keyword — BRIEF plan

> Provenance: ported from the VITRIOL workspace (`VITRIOL/.opencode/plans/`), where the briev-infer engine is built as a forcing function on this compiler. Cross-references to `briev-infer` / engine timings point at that sibling project.

**Date:** 2026-12-17 · **Mode:** PIPELINE (PLAN) · **Worktree:** `/scratch/briev-builds/wt-parallel-foreach` (branch `feat/parallel-foreach` from `main` `28a5ff93d`) · **Repo:** `briev-lang`

## Goal

Add a second iteration keyword, `parallel`, as a **sibling of `foreach`** with the
same shape (`parallel item in items { ... }`). It is an **opt-in license** for the
compiler to reorder, overlap, vectorize, and parallelize the loop's iterations, on
the author's assertion that iteration order is not observable. The default `foreach`
stays **precise/sequential** (unchanged), preserving "correct for all programs".

The checking is **scoped to the declared write surface** — the author declares which
concurrent writes are intended, and the compiler verifies *exactly those*, hard-erroring
on any *other* ordered side effect.

## Rationale / research

- `foreach` is already the sole iteration keyword and is **precise by default**
  (SPEC §11.4 / line 152: "float operations evaluate in source order, and a fold is
  not reassociated"). `seq foreach` already exists as a statement-level modifier
  (2026-11-08 seq-loop decision) carried on the `Foreach` AST node's
  `modifiers: Vec<Annotation>` field (`briev-verify/src/ast/top.rs:528`), parsed in
  `src/parser/statements.rs:74-130`, printed verbatim in `display.rs:518`, and consumed
  by the acceleration analysis (`src/analysis/accel.rs:1304, 1428, 1563`) to *suppress*
  optimization. The compiler already has `seq_redundancy` (line 1555) — proof that it
  can detect when order is provably irrelevant.
- The `approx`/`exact` numeric-ambiguity pair (line 152) is the *other* modifier class:
  `approx` licenses float-fold reassociation ("a parallel reduction lane"), `exact`
  asserts the precise sequential result; they contradict. Precedence:
  `seq` > `exact` > `approx` > precise default.
- **`parallel` reuses the existing `modifiers` slot** (no new AST node): it is an
  `Annotation { name: "parallel" }` on the `Foreach` node, exactly like `seq`. So the
  parser, invariant-bracket syntax, `break` semantics, and formatter all reuse the
  existing `Foreach` machinery.

## Design

### Syntax

```
parallel item in items { ... }
```

A drop-in sibling of `foreach item in items { ... }`. The optional invariant bracket
(`parallel item [invariant] in items { ... }`) is inherited from `foreach`.

### Semantics

- The iterations are **independent**; the compiler may reorder, overlap, vectorize,
  and parallelize freely. The author asserts order-irrelevance.
- **Scoped checking of the write surface:**
  1. **Disjoint-indexed writes** (`c[item] = ...` / per-iteration distinct slots) →
     compiler checks the writes target **disjoint addresses** (no aliasing). Safe to
     parallelize.
  2. **Single-slot writes** (one shared location, "I only care about the latest
     overwrite") → compiler checks the author declared it **last-writer-wins**
     (order-irrelevant by declaration).
  - Any *other* ordered side effect inside the body (FFI/I/O call order, `break`,
    cross-iteration read-after-write) that the author has **not** declared → **hard error**.
- **Float folds** inside `parallel` take `approx` semantics (reassociation licensed).
- **Contradictions:** `parallel` + `seq` = error; `parallel` + `exact` = error
  (mirrors `approx`/`exact`); `parallel` implies `approx`.

### Write-declaration mode: **explicit** (chosen over inference)

The author explicitly declares the write mode, giving the compiler a precise,
author-attested target. The compiler *infers* the shape only as a fallback when it is
unambiguous; ambiguity → hard error. This keeps the hard-error case unambiguous and
honors contract-first.

### Implementation sites (worktree)

1. **Lexer** (`src/lexer.rs`): add `#[token("parallel")] Parallel` (mirror of the
   `seq`/`async` tokens).
2. **Parser** (`src/parser/statements.rs`): extend the modifier-prefetch dispatch to
   admit `parallel` as a loop modifier, mutually exclusive with `seq` (and `exact`);
   store it as `Annotation { name: "parallel" }` on the `Foreach` node.
3. **Display** (`briev-verify/src/ast/display.rs`): already prints modifiers verbatim, so
   `parallel item in items` prints for free — verify.
4. **Analysis** (`src/analysis/accel.rs`): the sites that read `seq` to *suppress*
   optimization gain a `parallel` branch that *licenses* vectorization/reassociation.
   The **scoped check** runs here: inspect the body's write surface, verify the declared
   disjoint / last-writer-wins writes, hard-error on undeclared ordered effects.
5. **Contradiction checks**: `parallel` + `seq`, `parallel` + `exact` → parse errors.

## Invariants (each tied to a test)

- **I1 (parity):** a program with no `parallel` loops lowers bit-identically to today —
  default `foreach` is unchanged. *(pinned by `foreach_default_stays_precise` + the
  existing golden suite / `brievc test` baseline.)*
- **I2 (scoped check):** `parallel` is legal only when the declared write surface is
  verified disjoint or last-writer-wins; any undeclared ordered effect is a hard error.
  *(pinned by `parallel_disjoint_write_checked`, `parallel_last_writer_declared`,
  `parallel_undeclared_ordered_effect_errors`.)*
- **I3 (contradictions):** `parallel` + `seq` and `parallel` + `exact` are errors;
  `parallel` implies `approx`. *(pinned by `parallel_contradicts_seq_and_exact`.)*
- **I4 (license, not semantic change):** `parallel` only changes scheduling, never the
  result of an order-independent body — a `parallel` loop over disjoint writes produces
  the same collection as the `foreach` version. *(pinned by a golden-output equivalence
  test: `parallel` vs. `foreach` on a disjoint-write loop yields identical output.)*
- **I5 (parse + print fidelity):** `parallel item in items { ... }` parses into a
  `Foreach` with a `parallel` modifier and the formatter prints it back verbatim.
  *(pinned by `parallel_foreach_parses`.)*

## Named tests (to be added in the worktree)

- `parallel_foreach_parses` — parses into `Foreach` with a `parallel` modifier; formatter
  prints it back.
- `parallel_contradicts_seq_and_exact` — `parallel`+`seq` and `parallel`+`exact` are
  hard errors.
- `parallel_disjoint_write_checked` — disjoint-indexed writes accepted; aliasing writes
  rejected.
- `parallel_last_writer_declared` — single-slot write with a last-writer declaration
  accepted.
- `parallel_undeclared_ordered_effect_errors` — FFI/I/O or `break` in a `parallel` body
  without declaration is a hard error.
- `parallel_licenses_vectorization` — a `parallel` int-fold loop is accelerated (no
  `seq` suppression); the `seq_redundancy`-style check fires for `parallel` on an
  order-independent fold.
- `foreach_default_stays_precise` — a plain `foreach` lowers bit-identically to today's
  golden (parity).

## Rollback

Work is done in the worktree `feat/parallel-foreach`. On completion, merge to `main`
and remove the worktree. If anything regresses, `git worktree remove` + discard the
branch leaves `main` untouched.

## Out of scope

- No new AST node (reuses the `Foreach` `modifiers` slot).
- No GPU/PTX lowering changes in this pass — `parallel` licenses CPU/LLVM
  vectorization/reassociation. (The GPU lane reuses the same license when #272/#281 land.)
- No change to `break` semantics (inherited from `foreach`).
