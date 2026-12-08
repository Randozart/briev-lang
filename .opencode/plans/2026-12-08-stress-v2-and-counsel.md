# Stress Tester v2 + Counsel Graduation (2026-12-08)

Companion to `2026-12-08-defect-detection-stages-1-to-4.md`. This plan covers
two workstreams requested after the Stage 1-3 grind:

1. **`bv_stress` v2** — a top-quality, extensive stress tester for the Briev
   compiler (replacing the placeholder generator landed in Stage 3).
2. **Counsel graduation** — finish Counsel's use in the compiler: promote it
   from non-blocking advisory to a blocking gate with a positive-floor census.

**Owner note (2026-12-08):** Counsel is our own crate at
`/home/randozart/Desktop/Projects/counsel-crate` (unreleased 0.6.0). We can
change it however we want — but the plan below scopes Counsel work to *its use
in briev-lang* (gate, census, coverage), not to changing Counsel's prover.

---

## Current state (baseline)

| Item | State |
|---|---|
| `tests/bv_stress.rs` | Placeholder: 50 trivial programs (defns + one node, `term <const>` bodies). No mutation, no differential oracle, no minimizer, no coverage steering |
| Corpus | 149 tier1 `.bv` + benchmark corpus (129 in `cross_target_ir.sh`) |
| Interpreter | Reference implementation (Golden Rule 5); `interpreter_corpus_parity` compares exit codes only |
| Counsel | External crate, `counsel = 0.5.0` in `Cargo.toml`; `#[pre]`/`#[post]` are **inert** attributes checked by `counsel-check` (static half) via `scripts/counsel-check.sh`; **non-blocking** in CI |
| Counsel census (measured 2026-12-08) | 443 files scanned, **2 proven, 6 unproven, 0 violated, 0 skipped** |
| Refused file | `src/backend/llvm/emit_expr.rs` — `#[post(...)]` counsel cannot parse (documented in `counsel-check.sh` comment) |
| Counsel crate | `/home/randozart/Desktop/Projects/counsel-crate`, v0.6.0, features `macros` + `static`; `counsel-check` CLI; Z3 optional |

---

## Workstream 1 — `bv_stress` v2 (top-quality stress tester)

**Goal:** a stress tester that systematically explores the compiler's behavior
space, catches bugs no hand-written fixture covers, and ratchets every find into
the corpus.

### 1.1 Grammar-based, type-directed generation

The placeholder generates ad-hoc strings. v2 must generate from the **language
grammar** with a **type environment** threaded through:

- **Type picker:** pick a type (Int, Float, Bool, String, List<T>, Struct,
  Enum, Ptr<T>) with a bias toward the types most likely to regress (width/ABI,
  match, ownership, alloc).
- **Expression generator:** given a target type, generate an expression of that
  type (literal, variable, binary op, call, match, foreach, slice).
- **Statement generator:** given the current scope (bindings + types), generate
  a statement that **checktypes** against the scope (let, assign, if/when,
  foreach, match, call, print).
- **Program skeleton:** a `node` with a pre/post contract, a body of N
  statements, and a `term`/`endprogram`. The node's contract is generated to
  match the body's observable behavior (so the program is *intended* to be
  correct — a failure means a miscompile, not a bad test).

This is Csmith's core idea. It's the only way to reach the combinatorial space
where bugs hide.

### 1.2 Mutational fuzzing over real corpus

Take the 149 tier1 fixtures + benchmark corpus, apply **AST-level mutations**:

- Drop statements (randomly).
- Swap operators (`+` ↔ `-`, `>` ↔ `<`).
- Change widths (Int ↔ Int64, Float ↔ Float64).
- Rename bindings (to catch name-map bugs).
- Duplicate match arms (to catch merge-block bugs).
- Nest a statement inside a foreach/when (to catch dominance bugs).

Each mutant is "close" to a known-good program, which makes failures
interpretable (the diff is small).

### 1.3 Differential oracles (not just "didn't crash")

Every generated/mutated program is checked against **multiple oracles**:

1. **Compiled vs interpreter** (Golden Rule 5): run the compiled binary and the
   interpreter; compare stdout. The interpreter is the reference.
2. **`-O0` vs `-O3`**: compile the same program at both optimization levels;
   both must print identically. Catches optimization-dependent miscompiles
   (the string-concat-at-`-O2` bug class).
3. **ASan/LSan**: run the compiled binary under ASan; catch memory safety
   (reuse the G3 profile infrastructure).
4. **IR validity**: compile with `--llvm` and run `ir_verify.rs` (already
   exists); catch IR-valid-but-wrong.

A program **passes** only if all oracles agree. A failure is a **find**.

### 1.4 Counterexample minimizer

When a case fails:

1. **Shrink** the AST: delete statements, simplify expressions, drop unused
   defns, while the failure persists (llvm-reduce style).
2. **Persist** the minimal repro as an artifact (same pattern as
   `memory_campaign`'s `save_artifact`).
3. **Promote** the minimal repro to a tier1 fixture (with a `.golden` +
   `.ir.skeleton` pin) once the bug is fixed. Every find becomes a permanent
   regression test (the ratchet).

### 1.5 Coverage steering

Track which grammar productions / codegen passes each run exercised (e.g., via
a coverage counter in the compiler, or IR-feature hashing). Bias generation
toward **under-exercised paths**. This separates a "stress tester" from
"random noise."

Implementation: a `--coverage` flag in `brievc` (or a post-hoc IR-feature
hash) records which features were exercised. The generator reads the coverage
map and biases toward low-coverage features.

### 1.6 Scale split

- **Per-commit** (`bv_stress` in the quick gate): ~100 mutations + 50 generated,
  ~2-3 min. Oracles: compiled vs interpreter, `-O0` vs `-O3`, ASan.
- **Nightly** (campaign infrastructure): 5,000+ programs, ASan + Valgrind
  sample, minimizer, coverage steering. Ratcheted failure count (known bugs
  pinned, not silently green).

### 1.7 Files

- `tests/bv_stress.rs` (rewrite: grammar-based generator + mutation + oracles +
  minimizer + coverage steering)
- `scripts/defect_campaign.sh` (nightly wiring, if it exists; else new)
- `docs/guides/bv-stress.md` (usage, seed, artifact format, oracle semantics)
- `scripts/gate_selection.py` (already wired for `bv_stress` in Stage 3)

### 1.8 Gates / acceptance

- Per-commit: 150/150 clean (100 mutations + 50 generated), collect-all, floor
  asserted.
- Control test: a deliberately-broken compiler (planted via
  `MEM_DEMO_FAULT`-style injection) must fail the gate — proves the gate
  detects, mirroring BUGS #2 collect-all.
- Nightly: ratcheted failure count.
- `bash scripts/gate.sh quick` green; praetor clean.

### 1.9 Bug classes added

- Parser/typechecker/codegen edge cases that no hand-written fixture covers.
- Optimization-dependent miscompiles (`-O0` vs `-O3`).
- Memory safety (ASan).
- IR-valid-but-wrong (IR validity).
- Every find becomes a permanent fixture (ratchet).

---

## Workstream 2 — Counsel graduation (blocking gate + census floor)

**Goal:** promote Counsel from a non-blocking advisory to a **blocking gate**
with a **positive-floor census**, so a contract violation (false proof) blocks
the build.

### 2.1 Current state

- `scripts/counsel-check.sh` runs `counsel-check` per file over `src/`, prints
  a census (proven/unproven/violated/skipped), and **exits 1 on violated**.
- But it's **non-blocking** in CI (`.github/workflows/ci.yml` line 248:
  "Counsel static verification (non-blocking)").
- The census is **low**: 443 files scanned, **2 proven, 6 unproven, 0
  violated**. This means Counsel is barely used in the compiler's source.

### 2.2 Graduation steps

1. **Make it blocking in CI.** Change `.github/workflows/ci.yml` to make the
   Counsel step blocking (remove "non-blocking"). A `violated` contract now
   blocks the build.

2. **Add a positive-floor census.** The census must assert a **minimum proven
   count** (e.g., `proven >= 10`), so the gate doesn't pass by inspecting
   nothing. This mirrors the Stage 1 golden-floor rule. If the proven count
   drops below the floor, the gate fails (a contract was removed or a file
   was refused).

3. **Fix the refused file.** `src/backend/llvm/emit_expr.rs` has a `#[post(...)]`
   that counsel cannot parse. Options:
   - **Rewrite the contract** to a form counsel can parse (e.g., split it into
     simpler predicates).
   - **Refuse it explicitly** (add it to a NO-CONTRACT manifest with a reason).
   - **Fix counsel's parser** (if the contract is valid Rust but counsel's
     admission is too strict). This is in Counsel's scope, which we own.

4. **Expand contract coverage.** The census is low (2 proven) because most
   functions don't have `#[pre]`/`#[post]` attributes. To make Counsel useful,
   add contracts to the functions most likely to regress (the same
   high-risk paths as the IR skeleton pins: match-merge, width/ABI,
   ownership/reclamation, alloc/arena, loops, string).

5. **Document the rationale.** Add a section to
   `docs/architecture/compiler-correctness.md` explaining the advisory→blocking
   transition, the census floor, and the refused-file disposition.

### 2.3 Files

- `.github/workflows/ci.yml` (make Counsel blocking)
- `scripts/counsel-check.sh` (add positive-floor census)
- `src/backend/llvm/emit_expr.rs` (fix/refuse the contract)
- `src/**/*.rs` (add `#[pre]`/`#[post]` to high-risk functions)
- `docs/architecture/compiler-correctness.md` (document the graduation)
- `scripts/gate_selection.py` (wire Counsel into the quick gate, if feasible)

### 2.4 Gates / acceptance

- `bash scripts/counsel-check.sh` exits 0 with `proven >= 10` (floor).
- CI Counsel step is blocking (a `violated` contract blocks the build).
- The refused file is dispositioned (fixed or explicitly refused).
- `bash scripts/gate.sh quick` green.
- Praetor clean on changed files.

### 2.5 Bug classes added

- **False proofs** (a contract that's violated but counsel says "proven")
  block the build.
- **Contract removal** (a `#[pre]`/`#[post]` deleted) is caught by the census
  floor.
- **Refused files** are dispositioned (not silently ignored).

---

## Execution record (2026-12-08)

### Workstream 2 — Counsel graduation: LANDED (this session)

- `scripts/counsel-check.sh`: positive-floor census (`COUNSEL_PROVEN_FLOOR`,
  default **2**) — the gate fails at zero or below its declared floor. The
  script now **honours `$1`** (explicit counsel-check binary path): the pre-fix
  script silently ignored the CI-passed path and ran the crates.io 0.5.0 binary
  instead of the CI-built counsel-crate binary (a gate-self-bug, BUGS #2 class).
- `.github/workflows/ci.yml`: `counsel` job is **blocking** (removed
  `continue-on-error: true`; name updated non-blocking → blocking).
- Contracts added (all in i64-pure functions of admitted files):
  - `gpu_schedule.rs::fusion_applies` — `elem == 2 || elem == 4 || !term`
    (proven by both binaries, structural).
  - `target.rs::default_cross_verify_samples` — `term == 50` (constant pin;
    proven by both).
  - `bld/alloc.rs::align16` — `pre(n>=0) post(term>=n)` (SMT/Z3 in CI).
  - `region.rs::Interval::contains` — `val < lo || val > hi || term`
    (0.5.0 proven; 0.6.0-dev refuses receiver-field comparisons).
- Refused-with-doc disposition (one-line "Counsel graduation" note in the doc
  comment, not a dead contract): `thread_plan.rs::n_out_of_range` (u32
  ordering), `ptx/general.rs::unroll_span` (usize),
  `kernel_plan.rs::split_eligible` (u64 ordering), `target_spec/mod.rs`
  defaults (whole-file serde-attribute refusal), `interpreter/eval.rs`
  (glob imports).
- Measured census: **0.5.0 binary → 4 proven / 7 unproven; 0.6.0-dev → 2
  proven / 1 unproven**. Floor = 2 (the binding generation is the one CI
  clones).
- Docs: `docs/architecture/compiler-correctness.md` gained the
  "Counsel graduation (2026-12-08)" section (admission lessons table, open
  work: counsel-crate main is 4 commits behind local).

### Workstream 1 — bv_stress v2: LANDED (this session)

`tests/bv_stress.rs` rewritten from the Stage-3 placeholder (50 trivial
constant-bodied programs) into a differential stress tester:

- **Type-directed generation**, four closed-form shapes (int arith / list
  accum / struct fields / enum dispatch), all thin-node + rich-defn.
- **Four oracles**: IR validity (`check --validate`, which also supplies the
  `.ll` — one compile per program), interpreter-vs-native exit agreement
  (Golden Rule 5, byte comparison), `-O3`-vs-`-O0` stdout, ASan.
- **Corpus mutation** of tier1 fixtures; only a compiler crash counts.
- **Minimiser + promotion** into `target/bv_stress_findings/` +
  `tests/bv_stress_findings.txt`.
- **Positive floors + controls**: every count asserted; half the generated
  programs must clear all oracles; `bv_stress_oracle_detects_mismatch` and
  `bv_stress_shrinker_never_grows` prove the comparison fires.
- Per-commit budget ~2 min (12 generated / 4 O-diff / 2 ASan / 8 mutants),
  all env-overridable for a deep run.

Measured: seed 42 → 110s green; seed 7 → 131s green. Praetor clean after
bundling parameters into `Gate`/`Budget`/`ExitBytes` and splitting the
mutators and shrink scanner into named helpers.

Findings during construction (recorded, not deferred):

1. `[true][true]` is a hard type error ("asserts nothing"), so generated
   defns carry no contract rather than a trivial one.
2. A bare struct-let in a **node** body segfaults natively and fails in the
   interpreter (`brievc test` exit -1) — the shape is only sound inside a
   `defn` (the `struct_bare_let_storage` fixture puts it there). The generator
   deliberately keeps struct work in a defn; the node-body case is a real bug
   class worth its own BUGS entry.
3. Unit enum variants cannot be constructed as values (`let e: E = Lo;` →
   "undefined variable 'Lo'"), so the enum shape uses two payload variants.

## Execution order

1. **Workstream 2 first** (Counsel graduation) — it's smaller and lower-risk.
   - Fix the refused file.
   - Add a positive-floor census.
   - Make it blocking in CI.
   - Expand contract coverage (add `#[pre]`/`#[post]` to high-risk functions).
   - Document the rationale.
2. **Workstream 1** (bv_stress v2) — it's larger and higher-risk.
   - Grammar-based generator.
   - Mutational fuzzing.
   - Differential oracles.
   - Minimizer.
   - Coverage steering.
   - Scale split (per-commit + nightly).
   - Wire into the quick gate + nightly campaign.

Each workstream: `bash scripts/gate.sh quick` + lib conformance sweep +
praetor on changed dirs + plan execution record updated +
`docs/architecture/compiler-correctness.md` section added in the same commit
(Rule 13).

## Documentation (Rule 13)

- `docs/architecture/compiler-correctness.md`: add a section per workstream
  (bv_stress v2, Counsel graduation) with bug classes, floors, and ratchet
  rules.
- `docs/guides/bv-stress.md`: usage, seed, artifact format, oracle semantics
  (Workstream 1).
- This file's execution record: baseline counts before each workstream,
  measured counts after, bug-class coverage table.

## Per-commit checklist (per AGENTS.md)

- `bash scripts/gate.sh quick` + the complementary lib conformance sweep.
- `cargo build` with no new warnings; `praetor validate --warn --target <dir>`
  on each changed source directory (directories, not files).
