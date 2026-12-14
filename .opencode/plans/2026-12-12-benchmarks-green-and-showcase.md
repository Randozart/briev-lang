# Benchmark suite green, then the README showcase

**Date:** 2026-12-12
**Predecessors:** `2026-12-12-open-prs-and-wave2-research.md` (the PR landings),
`BUGS.md` 2026-12-12 "7 of 68 benchmarks no longer compile".
**Status:** plan. No code changed.

---

## 1. Findings (all measured today)

`tests/benchmark_compile.rs` (added today, `5da13cce3`) compiles every
`benchmarks/*.bv` with `--llvm`. First run: **7 of 68 fail**. Three are real, three
are artefacts of the sweep's selection, one needs triage.

| benchmark | failure | kind |
|---|---|---|
| `ring_buffer`, `global_lifetime`, `hash_ops` | `call i64 @rt_free(ptr %state, ptr %t109)` against `out defn rt_free(p: Int)` (`lib/std/cast_lanes.bv:1367`) | compiler ABI defect |
| `nbody_newton_soa` | `opt -passes=verify`: **"PHI node entries do not match predecessors!"** (`%cdl207 = phi … [%cdm2499, %.cdb_165], [%cdz2501, %.cdg_165]`, preds `.cdb_165`/`divcont_2389`) then "Instruction does not dominate all uses!" | compiler codegen defect |
| `meld-bridge` | `cannot read 'lib/meld_bridge.c'` — a companion the custom build supplies | sweep artefact |
| `popcount_derive`, `popcount_derive.derive` | `derivation assertion: popcount example 1: postcondition violated (result=Atom(Int(0)))` | triage |
| — | the harness declares `BENCHMARKS=(…)` and `DERIVE_BENCHMARKS=(…)` at `benchmarks/build_and_bench.sh:157,234` | the sweep should use these |

**The `rt_free` mechanism, and why the naive fix failed.** `LlvmContext::defn_takes_state`
(`src/backend/llvm/context.rs:616`) is

```rust
self.defn_params.contains_key(name)
    && self.defn_needs_state.get(name).copied().unwrap_or(true)   // missing row ⇒ stateful
```

`defn_params` knows `rt_free`; `defn_needs_state` has no row for it; the default
guesses, and the definition is emitted stateless.

A fill of the map from `TopLevel::Definition` items at the registry site
(`mod.rs:3927`) did **not** fix it, and was reverted. Two candidate causes remain,
and the plan resolves them by probe, not guess:

1. **List/timing** — the registry site sees `items`, while `defn_params` is filled
   later (`mod.rs:4476/4537`) from a list that includes resolved imports;
2. **Variant coverage** — `out defn` parses to `TopLevel::Export(Definition)`
   (`src/parser/definitions.rs:8918-8925`), and
   `compute_defn_needs_state_with_arena` *does* handle `Export`
   (`src/analysis/export_abi.rs:157-159`), so this is less likely — but the fill I
   wrote only matched `Definition`, which is exactly the sort of one-sided coverage
   the probe will rule in or out.

Neither default is safe here (`true` passes an extra argument, `false` omits a
required one), so the durable fix is **totality**: the registry must be complete
over the same set `defn_params` is built from, and a missing row must be a reported
compiler defect rather than a guess.

---

## 2. Stages

### S1 — sweep the harness's own list (artefact removal, ~10 min)

`tests/benchmark_compile.rs` currently globs `benchmarks/*.bv`, which drags in
`*.derive` sources and custom-build companions. Parse `BENCHMARKS=(…)` from
`benchmarks/build_and_bench.sh` (the harness's authority) and sweep exactly those,
with the floor set to the parsed length so a parser regression fails rather than
silently sweeping nothing.

**Gate:** the sweep's failure list drops `meld-bridge` and the two `*.derive`
entries; the parsed count equals the floor.

### S2 — the `rt_free` ABI: probe, then total (the important one)

**S2a — probe (no behavioural change).** Instrument `defn_takes_state` so that a
*missing* row prints, once per name: the name, whether `defn_params` has it, whether
`defn_needs_state` has it, and — at `generate` entry — whether `items` contains a
`Definition`/`Export(Definition)` of that name. Compile
`benchmarks/ring_buffer.bv`. The output names the list the registry must be built
from.

**S2b — fix per the probe, then make it structural.** Whichever cause the probe
shows:

- if the list differs: compute the registry from the same (resolved) list that
  fills `defn_params`, and assert after both are built that
  `defn_params.keys() ⊆ defn_needs_state.keys()` (a `debug_assert!` plus a unit
  test, not a silent default);
- if the variant differs: extend the fill to `Export(Definition)` (and `AsmFn`,
  which the analysis already handles).

Keep one escape: names with **no definition at all** (foreign `frgn`,
`__briev_*_impl`) legitimately default to stateful. The totality assertion is
therefore over *defined* callables only — the same distinction the analysis itself
makes (`export_abi.rs:149-159`).

**Gate:** all three benchmarks compile; `debug_assert` totality test green;
`benchmark_compile` sweep shows only the remaining known failure (`nbody`).
**Disproof:** revert the fix → the sweep reds again with the same `%state`
instruction; delete the totality assertion → the test that feeds it a
deliberately-missing row fails to fire.

### S3 — `nbody_newton_soa`'s phi bug

The verifier is unambiguous: a phi with two entries whose predecessors are
`.cdb_165` and `divcont_2389`, so some path reaches the block directly instead of
through the edge the phi records. Register names suggest a division/loop-continue
interaction (`divcont`). Diagnose in this order:

1. read the emitted `.ll` around the block and list its actual predecessors;
2. find which construct produced it (the block names name the construct);
3. compare with a minimal `.bv` reduction, then fix the emitter that omits the edge
   (or the phi that records a stale one).

**Gate:** `nbody_newton_soa` compiles and its module verifies; the reduced fixture
is added under `tests/` so the fix is pinned; the 21 IR pins stay byte-identical
(the fix touches an unrelated construct, or the pins move and the drift is named).

### S4 — `popcount_derive` triage (~15 min)

`DERIVE_BENCHMARKS` is a separate list in the harness. Decide whether these are
compile-sweep members at all; if they are derivation *examples* with their own
harness, exclude them in S1 and record why. If the assertion is a real regression,
it is its own fix.

### S5 — the README showcase (only after S1–S3)

- The harness writes a timestamped results file; a **generated** block in
  `README.md` between `<!-- BENCH:START -->` / `<!-- BENCH:END -->` is written from
  it by `scripts/readme_benchmarks.py`.
- Columns: benchmark, Briev, C, ratio. Footer: date, commit, machine, and the
  harness's own caveat (`runtime` = FFI in the hot loop).
- **Losses included.** A table of only wins is a claim the next run can falsify.
- A gate (`tests/readme_benchmarks.rs`) re-derives the block from the newest results
  file and fails when the README disagrees — so the showcase cannot drift from the
  commit that produced it. Floor: ≥ 8 rows.

### S6 — register the sweep

- Per commit: a **subset** (~10 benchmarks + the three `rt_free` ones, ~30 s).
- `gate.sh full`: the whole list.
- Register only once green (`benchmark_compile` is red by design until S1–S3).

---

## Invariants

1. **The ABI fact is total over defined callables.** Every name in
   `defn_params` that has a definition has a `defn_needs_state` row. →
   `needs_state_is_total_over_defn_params`
2. **A missing row never guesses for a defined defn.** → the same test asserts a
   deliberately-omitted row is treated as *stateless* only when the defn exists,
   and stateful only for foreign names.
3. **The call site and the define agree for every emitted module.** The
   emitted-module check already enforces it; the sweep makes it a
   pre-commit gate. → `every_benchmark_compiles` (§ S1 list, floor = parsed length)
4. **A phi's entries match its predecessors** for the reduced `nbody` fixture. →
   `nbody_phi_edges_match_predecessors` (verify with `opt -passes=verify`)
5. **The showcase matches the run it claims.** → `readme_benchmark_block_is_current`
6. **No emission change for existing programs.** → 21 IR pins byte-identical, or a
   named, inspected drift.

## Verification

Per stage: `tests/benchmark_compile.rs`, the affected benchmark alone via
`brievc build --llvm`, `cargo nextest --lib` subset for the touched module, `opt
-passes=verify` on any changed emission, 21 IR pins, and `bash scripts/gate.sh
quick --timeout-seconds 3200` before landing. `praetor validate --warn --target` on
each changed directory; `rustfmt --edition 2024 --check`.

## Risks

| Risk | Mitigation |
|---|---|
| The registry "fix" changes which defns take state, silently altering ABI elsewhere | invariants 1–2 + pins + the emitted-module check on every compiled module |
| The probe is skipped and a second guess lands | S2a is a gate: no fix until the probe names the list |
| `nbody`'s fix is a local patch on one shape | reduce to a fixture, fix the emitter that produced the missing edge, then check a second program with the same construct |
| The showcase becomes a marketing artifact | generated from results + losses included + staleness test |
| The sweep takes 16 min per commit | subset per commit, full in `gate.sh full` |

## Out of scope

Timing numbers (the harness owns them), the GPU benchmark families, and the
`tier1_corpus_reports_all_failures` flake (recorded in `BUGS.md`; a two-line
assertion change, not part of the ABI work).
