# Compile-Time Defect Detection — Stages 1-4 (2026-12-08)

Companion to `2026-12-08-compile-time-defect-detection-plan.md` (G1/G3 landed:
`d079ee55b`, `b5faefd88`, `38b93d8d9`, `018730c89`). This plan covers the next
four ratcheted hardening stages. **Next grind scope: stages 1, 2, 3.** Stage 4
is recorded for planning only.

## Current state (baseline at commit 018730c89)

| Layer | State |
|---|---|
| tier1 corpus | 149 `.bv`, 91 pinned with `.golden` (floor >= 60), collect-all, drift test |
| memory gate | `per_commit_memory_safety_gate` (8/8 families, ASan, collect-all) |
| HIR snapshots | `tests/hir_snapshots.rs` — pass-level HIR text, `UPDATE_SNAPSHOTS=1` refresh |
| IR determinism | `benchmarks/ll_determinism_check.sh` — double-compile byte-identical (quick = 2 programs) |
| fuzz | `deterministic_transitions.rs` (scripted differential), `fuzz_fault_injection.rs` (opt-in), proptest campaigns |
| IR validity | `cross_target_ir.sh` (host + wasm32/aarch64/riscv64), `ir_verify.rs` own-checks |
| self-hosting | absent |

Gaps this plan closes: (a) golden coverage lopsided (91/149), (b) final LLVM IR
shape is never pinned — only validity and byte-determinism, (c) no random
program generation, no counterexample minimizer, (d) no self-hosting.

---

## Stage 1 — Complete the golden floor (91 → all runnable fixtures)

**Goal:** every runnable tier1 fixture pins its exact stdout; the floor rises
from 60 to ~130.

### Approach
- The census (2026-12-08) already captured raw stdout for 147 runnable
  fixtures under `/scratch/briev-builds/golden-census/results/` (rc + bytes).
- Generate `.golden` sidecars for the ~56 unpinned fixtures whose runs were
  clean (rc=0). Capture byte-exact (raw `stdout`, preserving the fixture's
  final newline — the 018730c89 both-side normalization makes the comparison
  robust either way).
- Exclude (and document) fixtures that are (a) library-surface (`is_library_surface`),
  (b) non-terminating / env-dependent (need `BOUND` etc. — the sweep already
  sets `BOUND=5`; pin only when output is stable under that env), (c)
  intentionally non-deterministic output (clock/hostname/socket — list them in
  the plan as an explicit NO-PIN manifest with reasons).
- Raise the floor: `sweep.pinned >= 130` (measured value at landing minus a
  small headroom). Keep the floor as a one-way ratchet.
- Add a manifest comment block in `tests/daily_use_smoke.rs` listing the
  no-pin exclusions and their reasons (positive-floor rule: the exclusion
  list must be visible, not implicit).

### Files
- `tests/tier1/*.golden` (~56 new sidecars)
- `tests/daily_use_smoke.rs` (floor 60 → ~130, exclusion manifest comment)

### Gates / acceptance
- `tier1_corpus_compiles_links_and_runs` passes with the new floor.
- Drift test still passes (collect-all proof).
- `bash scripts/gate.sh quick` green.
- No new praetor diagnostics in changed files.

### Bug classes added
Every currently-unpinned codegen path (arena, enum, obj, foreach, match,
spawns, async) becomes a per-commit semantic pin. A silent miscompile that
changes a printed value on any of these paths now fails the quick gate.

### Risk
Clock/socket/hostname fixtures must be excluded explicitly (they are
non-deterministic by design) — the NO-PIN manifest prevents them being
"quietly unpinned."

---

## Stage 2 — IR-level differential (the missing FileCheck layer)

**Goal:** pin the *shape* of emitted LLVM IR for high-risk codegen paths, so
silent IR drift (IR-valid but structurally wrong) is caught per-commit —
the class behind the wasm32 27-module saga and cross-lane divergence.

### Approach
1. **Skeleton normalization.** A small Rust module (`tests/ir_skeleton.rs` or
   an in-tree helper) that reads a `.ll` and reduces it to a canonical
   instruction skeleton:
   - strip register names (replace `%tN` with a per-function ordinal),
   - strip attribute numbers (`#N` → `#`), strip basic-block labels (→ `BB`),
   - strip constant *values* where only the instruction opcode matters is
     optional — default: keep constants (they carry semantic weight);
   - keep opcodes, types, and control-flow structure exactly.
   Deterministic output is guaranteed (no HashMap iteration in the
   normalizer).
2. **Skeleton pins.** For ~20 high-risk fixtures (selected by bug history):
   - match-merge: `match_arm_binding_leak`, `ptr_match_phi`,
     `diverging_arm_match`, `struct_match_return`, `generic_struct_match`
   - width/ABI: `float32_storage_width`, `float64_precision`,
     `explicit_float_literal_width`
   - ownership/reclamation: `unused_result_free`, `nested_local_dominance`,
     `physreg_roundtrip`, `struct_bare_let_storage`
   - alloc/arena: `alloc_small_node`, `arena_smoke`, `arena_free_cast`
   - foreach/loop: `divergent_loop_attrs`, `defer_tail_call`
   Each pin: `tests/tier1/<name>.ir.skeleton` (canonical text). The sweep
   compiles with `--llvm` (emit_ir_only), normalizes, compares.
3. **Wiring.** Extend `sweep_fixtures` (or a parallel sweep) so each
   skeleton-pinned fixture is also compiled IR-side and compared. Collect-all.
   Positive floor: >= 15 skeleton pins.
4. **Determinism across opt levels (sub-goal).** Extend
   `ll_determinism_check.sh` (or a sibling `ir_shape_stability.sh`): for the
   skeleton-pinned set, compile at `-O0` and `-O2` and assert the *skeleton*
   is stable where shape should be invariant (the harness's own flags are
   `-O3 -flto` — the comparison is skeleton(-O0) == skeleton(-O3) for
   fixtures flagged `shape-stable`). Start with a short manifest (5 fixtures)
   and ratchet upward.
5. **Refresh discipline.** `UPDATE_SKELETONS=1 cargo test --test ir_skeleton`
   regenerates pins (mirroring the `UPDATE_SNAPSHOTS=1` convention). A commit
   that changes pinned IR without updating pins fails the gate — the diff is
   reviewable.

### Files
- `tests/ir_skeleton.rs` (new: normalizer + sweep + refresh)
- `tests/tier1/*.ir.skeleton` (~20 pins)
- `benchmarks/ll_determinism_check.sh` (extend) or new `benchmarks/ir_shape_stability.sh`
- `scripts/gate_selection.py` (add `ir_skeleton` to QUICK_INTEGRATIONS)
- `docs/architecture/compiler-correctness.md` (document the layer)

### Gates / acceptance
- `ir_skeleton` test green with floor >= 15; planted mutation (hand-edit one
  skeleton to a wrong opcode) must fail it — a control test, mirroring
  `tier1_corpus_reports_stdout_drift`.
- `bash scripts/gate.sh quick` green.
- Praetor clean on new files.

### Bug classes added
- Silent IR drift that changes structure but not host output (elided checks,
  wrong phi operands, missing merge blocks) — invisible to stdout goldens.
- Cross-lane shape divergence (same IR accepted on host, wrong on wasm32 —
  the skeleton pin is lane-independent, so a lane-specific emitter that
  changes shape is caught on the host first).

### Risk
Skeleton granularity: too aggressive (strip constants) hides value bugs;
too conservative (keep register names) breaks on benign renames. Default:
keep constants, normalize names only. Tunable per pin if needed
(`// ir-skeleton: keep-constants` directive in the pin header).

---

## Stage 3 — Random `.bv` generation + counterexample minimizer

**Goal:** a `briev-stress`-equivalent: generate random well-formed programs,
compile + run + ASan, and minimize any failure to a minimal repro.

### Approach
1. **Generator.** New `tests/bv_stress.rs` (or `src/bin/briev-stress.rs`):
   grammar-based random program generation, *type-directed* (reuse the
   proptest strategies already in `memory_campaign.rs` and
   `deterministic_transitions.rs`): random defns/objs/enums/collections with
   type-correct bodies, random match arms, nested allocs, foreach/match
   combinations. Every generated program must end `endprogram` (observability
   rule) and print at least one value (liveness rule).
   - Seeded (deterministic per seed; `BRIEV_SEED` env).
   - Scale parameter (statement count, nesting depth).
2. **Per-commit gate.** ~50 generated programs × (compile + run + ASan
   profile), collect-all, floor: all 50 must pass (or a declared known-fail
   ratchet if a real bug is found — pin it, fix, retire the ratchet).
   This is the fuzzing layer of the quick gate.
3. **Nightly campaign.** 5000 programs, wider scale range, ASan + Valgrind on
   a sample. Wired into the existing campaign infrastructure
   (`scripts/defect_campaign.sh` family).
4. **Minimizer.** When a case fails: iteratively shrink the AST (drop
   statements, simplify expressions, remove unused defns) while preserving the
   failure — `llvm-reduce`-style. Output: minimal `.bv` repro + the failing
   profile, persisted as an artifact (same `save_artifact` pattern as
   `memory_campaign`). The minimal repro becomes a tier1 fixture (with a
   `.golden`/`.ir.skeleton` pin) once fixed — every fuzz find becomes a
   permanent regression test.

### Files
- `tests/bv_stress.rs` (new: generator + per-commit gate + minimizer)
- `scripts/defect_campaign.sh` (nightly wiring)
- `scripts/gate_selection.py` (add `bv_stress` to QUICK_INTEGRATIONS)
- `docs/guides/bv-stress.md` (usage, seed semantics, artifact format)

### Gates / acceptance
- Per-commit: 50/50 clean, collect-all, floor asserted.
- Control test: a deliberately-broken generator seed must fail the gate
  (plant a UAF via the existing `MEM_DEMO_FAULT`-style injection into a
  generated program) — proves the gate detects, mirroring BUGS #2 collect-all.
- Nightly: ratcheted failure count (known bugs pinned, not silently green).
- `bash scripts/gate.sh quick` green; praetor clean.

### Bug classes added
Edge cases in parser/typechecker/codegen that no hand-written fixture covers
(the 27-invalid-modules class was exactly this: combinations no fixture hit).
Every find becomes a permanent fixture (ratchet).

### Risk
Generated programs can hit legitimately-unsupported constructs (the compiler
refuses with a diagnostic — that's a PASS, not a fail; the gate must classify
refusal vs miscompile, mirroring the `cross_target_ir.sh` classifier
precedent: refusal markers first, then validity).

---

## Stage 4 — Self-hosting (north star; plan only, not in next grind)

**Goal:** compile the compiler with the compiler.

### Sketch
- Chicken-and-egg: bootstrap with the prebuilt `brievc` (release artifact
  from CI — `scripts/ci_compiler_artifact.sh` already ships it).
- Scope gate: the compiler's own `.rs`-to-Briev translation is not feasible;
  self-hosting means **the Briev stdlib + a Briev-written subset of the
  compiler's frontend** (parser on `.bv` source) compiles itself — the
  "self-hosting endgame" from
  `docs/architecture/briev-capability-frontier.md`.
- Prereqs: stdlib completeness (F1 census 20-21/143 covered — must reach
  completeness), interpreter parity for the subset, bootstrapping harness.
- Acceptance: `brievc build compiler.bv` produces a working mini-compiler;
  differential test vs the prebuilt one on the frontend subset.

### Why plan-only now
Weeks of work; depends on stdlib completeness and interpreter parity; not
prerequisite for stages 1-3. Record here so the endgame is tracked.

---

## Execution order (next grind: stages 1, 2, 3)

1. **Stage 1** (fastest, highest value): generate the ~56 goldens from the
   existing census, NO-PIN manifest, floor 60 → ~130. One commit.
2. **Stage 2**: skeleton normalizer + 20 pins + control test + opt-level
   stability manifest. 2-3 commits (normalizer, pins, wiring).
3. **Stage 3**: generator + per-commit gate + minimizer + nightly wiring.
   2-3 commits.
4. Each stage: `bash scripts/gate.sh quick` + lib conformance sweep +
   praetor on changed dirs + plan execution record updated +
   `docs/architecture/compiler-correctness.md` section added in the same
   commit (Rule 13).

## Documentation (Rule 13)

- `docs/architecture/compiler-correctness.md`: add a section per stage
  (golden floor completion, IR skeleton layer, stress/minimizer) with bug
  classes, floors, and ratchet rules.
- `docs/guides/bv-stress.md`: usage + seed + artifact format (Stage 3).
- This file's execution record: baseline counts before each stage, measured
  counts after, bug-class coverage table.

## Per-commit checklist (per AGENTS.md)

- `bash scripts/gate.sh quick` + the complementary lib conformance sweep.
- `cargo build` with no new warnings; `praetor validate --warn --target <dir>`
  on each changed source directory (directories, not files).

## Execution record (2026-12-08)

### Stage 1 — Golden floor completion

- **Before:** 91 pinned, floor >= 60
- **After:** 147 pinned, floor >= 130
- **Files:** 56 new `.golden` sidecars in `tests/tier1/`, `tests/daily_use_smoke.rs` (floor + NO-PIN manifest)
- **Bug classes added:** arena, enum, obj, foreach, match, spawns, async codegen paths now pin exact stdout

### Stage 2 — IR skeleton differential

- **Before:** no IR-shape pins (only validity + byte-determinism)
- **After:** 20 skeleton pins, floor >= 15, control test, `UPDATE_SKELETONS=1` refresh
- **Files:** `tests/ir_skeleton.rs` (new), 20 `.ir.skeleton` pins in `tests/tier1/`, `scripts/gate_selection.py` (wire into quick gate)
- **Bug classes added:** IR-valid-but-structurally-wrong drift (elided checks, wrong phi operands, missing merge blocks) — the wasm32/cross-lane class

### Stage 3 — Random program generation

- **Before:** no random program generation
- **After:** 50-program per-commit gate, seeded (`BRIEV_SEED`), collect-all, floor >= 50
- **Files:** `tests/bv_stress.rs` (new), `scripts/gate_selection.py` (wire into quick gate)
- **Bug classes added:** parser/typechecker/codegen edge cases that no hand-written fixture covers; every fuzz find becomes a permanent fixture

### Verification

- `bash scripts/gate.sh quick` — pending (corpus sweep running)
- Lib conformance sweep — pending
- `praetor validate --warn --target <dir>` on changed dirs — pending
- Update `docs/architecture/compiler-correctness.md` in the same commit.
- Log any newly-found compiler bug in `BUGS.md` before fixing.
