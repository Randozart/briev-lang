# 2026-12-04 — `Alloc#(n<=8)` null pointer (issue #208)

Work order: PERPETUAL lap 3 — "keep going through any known bugs, work on
compiler stability, without changing syntax".

## Symptom

Issue #208's minimal repro (a `node` body allocating 1 byte and storing 7):

```briev
let b: Int = Alloc#(1) as Int;
Store#(b, 7, 1);
let v: Int = Load#(b, 1);
println!(v as String);
```

segfaulted at `-O0` and hit `malloc(): corrupted top size` at `-O3`.

## Evidence (before)

`/tmp/a208/repro208.ll`, `@main` node body:

```llvm
%t24 = add i64 0, 0        ; the "allocation"
%t29 = inttoptr i64 %t24 to ptr
store i8 %t30, ptr %t29    ; write to address 0
```

`Alloc#(16)` in the same position worked and took the Arena path, so the
defect was specific to literal sizes `<= 8`.

## Root cause

`src/analysis/allocation.rs::analyze_alloc_strategies` carried a post-pass
(2026-07-18, `b86a5a209` + `690304bb7`) that rewrote every non-Malloc,
non-escaping allocation whose literal size was `<= 8` to
`AllocStrategy::Inline`. `Inline` was designed as "storage in the parent
struct's field, accesses rewritten to that field's offset" — but the rewriting
pass was never written. Only three `AllocStrategy::Inline` sites existed: the
promotion, the emitter (which wrote the constant `0`), and two
`Free#`-is-a-no-op arms. It stayed latent because the common shape
(`Alloc#` in a helper `defn`) takes the Malloc path; `tests/tty_smoke.rs` had
already worked around #208 by moving its decode into a `defn`.

## Decision

Two candidate fixes:

- **(a)** Delete the `<= 8 → Inline` promotion; a non-escaping small
  allocation takes the same Arena/Alloca path as every other size.
- **(b)** Implement the missing field-folding pass so `Inline` becomes real.

Chosen: **(a)**. (b) would invent an optimization with no consumer — the
architecture's job is to derive code from proofs, and nothing here proves a
small allocation must live in a parent struct. (a) removes the lie instead of
building a mechanism to justify it.

Additionally the `Inline` emitter no longer writes a null base pointer: if a
future path selects the strategy, it emits a real heap allocation and a
warning. A leak beats a silent write to address zero.

## Changes

| File | Change |
|------|--------|
| `src/analysis/allocation.rs` | promotion deleted; doc comment records why |
| `src/analysis/allocation.rs` | new unit test `small_alloc_in_node_is_arena_not_inline` |
| `src/backend/llvm/intrinsics.rs` | `Inline` arm → warning + `emit_malloc_inline` |
| `tests/tier1/alloc_small_node.bv` + `.golden` | boundary sizes 1 and 8 in a node body |
| `tests/tty_smoke.rs` | workaround comment updated (the bug is fixed) |
| `BUGS.md` | 2026-12-04 entry with root cause and fix |
| `docs/architecture/llvm-memory-management.md` | strategy table + DAG section corrected |

## Verification

- `Alloc#(1)` repro: prints `7`, exit 0, both `clang -O0` and the harness
  pipeline (`-O3 -flto -march=native -ffast-math -Wl,--gc-sections`); IR now
  takes the Arena path (`%arb031` / `%aaphi57`, `add i64 0, %aapi61`).
- New fixture prints `7` / `42`, matching `.golden`.
- `cargo test --lib analysis::allocation`: 13 passed (incl. the new test).
- `bash scripts/gate.sh quick`: pass.
- `tier1_corpus_compiles_links_and_runs`: pass (the new fixture is swept).
- `scripts/cross_target_ir.sh aarch64-unknown-linux-gnu`: 166 programs, 0
  failed (the new fixture is the 166th).
- `cargo test --test width_literal_ratchet`: 3 passed after lowering the
  intrinsics budget (the null-pointer literal is gone).

## Follow-up found by the gate (second commit)

The first full gate reported `4736 passed, 1 failed`: the failure was
`deterministic_transitions::scripted_integer_transitions` timing out on a
`brievc build` at its hardcoded 60 s bound (exit 124), while the same case
matrix passed standalone in 17.8 s. That test asserts liveness, so the bound
was a latency claim the suite's own parallelism could break: four test binaries
at once beside two multi-minute corpus sweeps spawning hundreds of `clang`
links. The two heavy commands now take a 180 s budget (overridable with
`BRIEV_TEST_TIMEOUT_S`); the 10 s bound on running the generated program stays,
because that one is a genuine anti-hang guard.

## Rollback

`git reset --hard 1230d195c` (the commit immediately before this one).
