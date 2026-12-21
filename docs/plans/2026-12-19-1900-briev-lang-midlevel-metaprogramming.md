# Briev mid-level primitives + metaprogramming migration

**Status: PLAN (research-first).** Owner: operator + agent. Scope: a `briev-lang`
worktree for three language-level improvements, plus a metaprogramming
migration spike. This is the "improve the language before returning to
`briev-infer`" step the operator authorized on 2026-12-19.

## Provenance

> From the `briev-infer` quant-GPU work (Step 2a). The GPU weight-upload path
> (`a4q_upload_w` in the generated `q18_chat.bv`) revealed three language gaps:
> redundant `Load#`/`as Byte` noise, a missing bulk-copy idiom, and a Python
> generator that exists because the language's metaprogramming layer was not
> being used. The operator directed: "improve the language before returning to
> work on this" and corrected `#codegen` as the wrong shape — `$txn`/`macro!`
> (§18) is the existing metaprogramming surface.

## Research findings (verified in `briev-lang`)

### 1. `Copy#` already exists and lowers to `llvm.memcpy`

`spec/SPEC.md` §Memory tier: `Copy#` is `llvm.memcpy`; `MemMove#` is the
overlap-safe form. `src/backend/llvm/intrinsics.rs` `emit_copy` takes
`(dst, src, len)` with Int pointers (lowered via `inttoptr`) and an i64
length. It is used across the stdlib (`lib/std/os/fs.bv`, `lib/std/net/bytes.bv`).

**Consequence:** the 136-byte block copy in `a4q_upload_w` — 136 separate 1-byte
`Load#`s × 61,440 blocks (~8.36M byte loads) — is **one `Copy#(dst, src, 136)`
call**. No compiler feature is required. This is a *generator* fix, not a
language feature.

### 2. Read-side typed loads exist; store-side does not

`src/lib/engine.bv:64-67` already defines `ld1/ld2/ld4/ld8` as one-liner
wrappers over `Load#(PtrAdd#(m.ptr, off), n)`. There is **no store idiom**
(`st1..st8`) and `Load#` returns a generic `Int` requiring a manual `as Byte`
on every byte store. The `as Byte` noise is the worst offender in the
weight-upload path.

**Consequence:** adding a store idiom + a byte-typed load return would cut the
`as Byte` noise in half. Low effort, stdlib-level.

### 3. The metaprogramming layer already exists (§18) and is the wrong shape to
reinvent

`spec/SPEC.md` §18:
- `name!(...)` compile-time expansion (privileged macros, §18.2).
- **Variadic composites**: `$defn name(...calls: Expr)` binds trailing args as a
  compile-time list; a `foreach` over the rest name **unrolls at expansion, one
  emission per element** (§18.2). This is the sanctioned compile-time iteration
  channel.
- **`$txn`** (§18.4): the comptime convergent loop (unknown iteration count).
- Quotation/interpolation (§18.5), `Error#` (§18.7), `:=` derivation (§18.6).

**Consequence:** `gen_q18_chat.py` exists largely to emit **repeated worker
node bodies** (`emit_phase`/`bjob` emit the same `async node {node}{w}` boilerplate
for 4 workers × N jobs). That is exactly what a `$defn` composite expresses.
The migration target is moving the *static* node boilerplate onto composites,
with the `A4Q` runtime gate staying a runtime `when` (operator invariant:
default runs bit-identical).

### 4. The "missing-offset bug" is a false alarm

The working-tree `q18_chat.bv` carries correct offsets: `Load#(PtrAdd#(m.ptr,
bo + 1), 1)`, `bo + 2`, `bo + 3`. The screenshot the external critique reacted
to showed an intermediate edit state, not the committed/regenerated state.
Nothing to fix.

## Plan

### Feature A — store idiom + typed byte load (stdlib)

**Goal:** close the `as Byte` noise. Add `st1/st2/st4/st8` (mirror `ld1..ld8`)
and a byte-typed load return so `a4q_w[wb] = ld1b(m, bo)` (or equivalent) drops
the `as Byte` cast.

**Deliverable:** stdlib additions in `briev-lang`, tests, `docs/plans/` doc.
**Gate:** `cargo test` green; existing `ld*` callers unaffected (byte-identical
LLVM for unchanged call sites).

**Issue:** file on `Randozart/briev-lang`.

### Feature B — bulk byte copy idiom (stdlib)

**Goal:** make the weight-upload block copy a single call. `Copy#` already
exists, so the deliverable is a **thin stdlib helper** (e.g. `copy_block(dst,
src_ptr, 136)`) or documentation that `Copy#` is the sanctioned bulk-copy
primitive — not a new compiler intrinsic.

**Deliverable:** stdlib helper + usage doc; the `a4q_upload_w` path (in
`briev-infer`) is the consumer.
**Gate:** `Copy#` lowers to `llvm.memcpy` (verified); helper is byte-identical
to the 136-`Load#` loop.

**Issue:** file on `Randozart/briev-lang` (scope: "bulk byte copy idiom —
`Copy#` is the primitive; add a stdlib helper + doc").

### Feature C — metaprogramming migration spike (NOT `#codegen`)

**Goal:** prove a *representative* worker node (the `bin` phase, 4 workers × 3
kinds) emits **byte-identically** via a `$defn` composite as the Python does.

**Approach:**
1. Write a `$defn` composite that emits the `emit_phase`/`bjob` node body for
   one phase.
2. Generate the same node via the Python and via the composite; `diff` the two —
   require **byte-identical** (`diff 0`).
3. Report the ceiling: what fraction of `gen_q18_chat.py`'s emission surface
   composites cover (static node boilerplate) vs what still needs Python
   (env-at-compile-time bakes: `Q18_PROMPT`/`Q18_MAXTOK`/`Q18_SEED`).

**Deliverable:** a spike test + a `docs/plans/` feasibility report. **Not** a
full rewrite — the spike determines whether a full migration is viable before
committing to it.

**Gate:** `diff 0` on the representative node; `brievc check` green on the
composite-emitted node.

**Issue:** file on `Randozart/briev-lang` (scope: "metaprogramming migration
spike — evaluate `$defn`/`$txn` composite coverage of `gen_q18_chat.py`;
feasibility report, not a `#codegen` invention").

## Invariants

- **I1 — parity unchanged:** every language change leaves existing `.bv`
  callers byte-identical in emitted LLVM (no behavior change for unchanged call
  sites). Pinned by the existing `brievc test src` suite in `briev-infer`
  (42/42) and the `briev-lang` test suite.
- **I2 — default bit-identical:** the `A4Q=1` gate is a *runtime* `when`, not a
  comptime composite branch. Default (no `A4Q`) emits the CPU path bit-identical
  to today. (Carried from the Step-2 plan invariant I1/I4.)
- **I3 — no silent fallback:** a GPU error is a loud failure, never a fallback
  to CPU. (Carried from Step-2 plan invariant I4.)
- **I4 — spike is honest:** the migration spike reports what composites *cannot*
  express (env-at-compile-time bakes), not a green-lit "full rewrite is easy."

## Acceptance

- Feature A: `st1..st8` + typed byte load in stdlib; `cargo test` green; no
  behavior change for unchanged callers.
- Feature B: bulk byte copy idiom (stdlib helper over `Copy#`); `a4q_upload_w`
  consumer path is a single `Copy#`; `diff`-verified against the 136-`Load#`
  loop.
- Feature C: one worker node emits byte-identically via a `$defn` composite
  (`diff 0`); feasibility report filed; ceiling stated honestly.
- All three: `brievc test src` green in `briev-infer` (42/42 + new GPU test);
  `briev-lang` `cargo test` green.

## Sequencing

1. Set up the `briev-lang` worktree (branch off `main` `f14bb8549`).
2. Feature A (store idiom) — smallest, stdlib-only.
3. Feature B (bulk copy idiom) — `Copy#` already exists; thin helper + doc.
4. Feature C (migration spike) — needs A+B landed to demonstrate the consumer.
5. File issues as each is scoped; land each in `briev-lang/docs/plans/`.
6. Return to `briev-infer` Step 2a: `a4q_upload_w` uses `Copy#`; the A4Q runtime
   gate stays a `when`.

## Out of scope

- Full rewrite of `gen_q18_chat.py` (deferred until the spike proves viability).
- `#codegen` (rejected shape — the operator confirmed `$txn`/`macro!` is the
  existing surface).
- Any change to the `briev-infer` GPU kernel geometry (Step 2b already done).
