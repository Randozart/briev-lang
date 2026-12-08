# 2026-12-08 — Plan: promote differential + sanitizer layers from campaigns to ratcheted gates

**Status:** PLAN. Three additive gates + two small `ir_verify.rs` fixes. Each gate carries a
positive floor, a one-way ratchet, and collect-all-failures. No existing optimisation path is
modified (Rule 6); every new behaviour is wired end-to-end (Rule 7); each fix names the
offending program with a what/why/fix diagnostic (house style) and carries provenance (Rule 16).

Research record: `.opencode/plans/2026-12-08-compile-time-defect-detection-research.md`.

## Why this

The recurring bug classes (ABI/width, match-merge/binding, reclamation leaks, cross-lane
divergence) are **semantically wrong but IR-valid** — the static IR verifier cannot see them.
What catches them is differential testing (interpreter vs native) and sanitizers, but those
live as **campaigns** (opt-in, scheduled), not **per-commit gates**. This plan promotes three
layers to gates, each with a positive floor so an empty/shrinking sweep cannot pass silently.

## Invariants (each gate must carry all four)

1. **Positive floor** — assert a minimum count of programs/cases; fail at zero.
2. **One-way ratchet** — a checked-in baseline (allowlist / toml); a *new* failure and a
   *stale* exemption both fail; debt only moves one direction (the wasm32 27→0 model).
3. **Collect-all-failures** — report *every* failing fixture, not fail-fast (the tier1 defect,
   `BUGS.md:45`).
4. **Same-geometry correctness** — a number/timing enters a record only with a same-commit,
   same-geometry, same-config correctness gate.

## Stage 1 — G1: full-output interpreter differential (the Miri pattern)

**Goal:** close the match-merge/binding class (IR-valid, wrong value). Today
`tests/interpreter_corpus_parity.rs` compares only **exit codes**; extend it to compare the
**full observable output** (stdout + exit code), where determinism allows.

**Change:**
- In `tests/interpreter_corpus_parity.rs`, capture `stdout` from `run_native` (already
  `Command::new(&bin).output()` returns stdout — use it, not just `status.code()`).
- Capture the interpreter's `print!` output. **Confirmed (src/interpreter/eval.rs:2081,
  `print_value`):** the interpreter emits through the `print!` macro, i.e. the test process's
  stdout. Two capture options — decide at implement time:
  (a) **child-process interpreter** — add a small `brievc` subcommand (or reuse the existing
  check/eval path) that runs the interpreter and exits with the exit value; the test captures
  its stdout like it already captures the native binary's. Cleanest symmetry with `run_native`.
  (b) **in-process sink** — add an optional stdout capture hook to `print_value` (env-gated)
  so the in-process run can be recorded. More invasive (touches the interpreter), needs care.
  Prefer (a): it keeps the interpreter untouched and makes native vs interpreter symmetric
  (both child processes, both captured).
- Add a `Case` field `expect_stdout: Option<&str>` (or compare byte-for-byte when set).
- **Floor:** assert `CASES.len() >= N` (declare N in the test); assert each case's native
  stdout == interpreter stdout (when `expect_stdout` is set) AND exit codes agree.
- **Collect-all:** run every case, collect failures into a `Vec`, assert on the list at the
  end (the tier1 pattern), so one red case does not hide the rest.
- **Ratchet:** the corpus is the checked-in `CASES` slice itself — a removed case is a diff
  (visible in review). No separate toml needed; the positive floor pins the count.

**Files:** `tests/interpreter_corpus_parity.rs`.
**Tests:** the test itself (`interpreter_and_native_agree_on_corpus_results`), plus a
collect-all control (an early broken case + a later good case → exactly one failure, good
one still ran).
**Provenance comment:** at the top of the file, when/why (match-merge class, IR-valid
miscompile), what pattern it targets, how to undo (revert the stdout capture + floor).

## Stage 2 — G2: cross-lane output parity

**Goal:** close the cross-lane divergence class (same program, different results per
backend/target). `scripts/cross_target_ir.sh` already sweeps per-target **IR validity** with
the ratchet `config/cross-target-baseline.toml`. Add per-target **observable output** parity
where a runtime exists.

**Change:**
- In `scripts/cross_target_ir.sh`, after the IR-validity pass, for each triple that has a
  host runtime (x86_64 always; aarch64/wasm32 when a toolchain is present), run the compiled
  binary and the reference interpreter on the same corpus and **assert identical stdout +
  exit code**. (wasm32 via `wasmtime`/node if installed; skip gracefully if absent — but
  record the skip in the summary so an empty sweep is visible.)
- **Ratchet:** extend `config/cross-target-baseline.toml` with a per-triple
  `output-mismatch` count (starts at the current measured value; may only decrease).
- **Floor:** assert the number of lanes actually run is >= the declared supported set
  (so a missing toolchain cannot silently shrink the sweep).
- **Collect-all:** report every mismatching program, not just the first.
- **Stale-binary guard** already exists in this script — keep it (it is the
  "gate reports success by inspecting nothing" guard).

**Files:** `scripts/cross_target_ir.sh`, `config/cross-target-baseline.toml`, and a new
`tests/cross_target_output_parity.rs` (thin wrapper so it is in the `gate.sh quick`
selection) if the shell sweep is too slow for per-commit — decide at implement time based on
measured runtime (the IR sweep is ~4 min for 2 triples).
**Tests:** the parity test; a classifier/control test for the mismatch rule (feed a log with
a known mismatch → FAIL).
**Provenance comment:** in the script header, when/why (cross-lane divergence), undo path.

## Stage 3 — G3: memory-safety gate (sanitizers as a gate, not a campaign)

**Goal:** close the reclamation/leak class. `tests/memory_campaign.rs` already generates
ownership-heavy programs and runs them under ASan/LSan/UBSan (+ optional Valgrind). Promote
it to a per-commit gate with a declared floor.

**Change:**
- Add a `#[test] fn memory_campaign_gate()` in `tests/memory_campaign.rs` that runs a fixed
  budget of generated programs under ASan/LSan and asserts **zero** leak/UB findings across
  **all** of them (collect-all: report every failing program).
- **Floor:** assert the number of generated programs executed is >= N (declared constant);
  a zero-program run fails.
- **Ratchet:** the program *families* are checked-in (the `program(case)` match arms); a
  removed family is a diff. The baseline count of clean runs is the floor.
- Keep the existing opt-in campaign (`scripts/defect_campaign.sh`) for the expensive/Valgrind
  path; the per-commit gate uses the cheaper ASan/LSan-only path with a smaller budget.
- **Same-geometry:** the gate asserts the *correct* (clean) run, not a timing.

**Files:** `tests/memory_campaign.rs`.
**Tests:** `memory_campaign_gate` + a control that injects a known leak (the existing
`demo_fault()`/`injected` mechanism) to prove the gate catches a leak (positive-floor proof
that the gate inspects something).
**Provenance comment:** at the top, when/why (leak class), undo path.

## Stage 4 — two small `ir_verify.rs` fixes

**Goal:** make the IR verifier's attribution trustworthy so a defect is named at the right
site (the second small defect in `BUGS.md:280`).

**Change:**
- **Function-scoped name→definition:** in `src/ir_verify.rs`, the name→definition map used by
  `mismatched_call_signatures` / `mistyped_operands` must be per-function, so a defect is
  attributed to the function that actually emits it (today it can report a definition from a
  different function, `BUGS.md:280`).
- Keep the existing own-checks (`undefined_call_targets`, `mismatched_call_signatures`,
  `mistyped_operands`) and the `opt -passes=verify` fallback unchanged (Rule 6 — additive
  only).
- **Floor:** a test that feeds a two-function module where the second function has a mistyped
  operand; assert the diagnostic names the *second* function, not the first.

**Files:** `src/ir_verify.rs`.
**Tests:** the two-function attribution test; keep all existing ir_verify tests green.
**Provenance comment:** at the map site, when/why (function-scoping), undo path.

## Gate wiring

- **Per-commit (`gate.sh quick`):** G1 (`interpreter_corpus_parity.rs`) and G3
  (`memory_campaign.rs`) are ordinary integration test binaries — add both to the
  `quick` selection in `scripts/gate_selection.py` (they are already in the "13
  integration binaries" list for parity; confirm and add `memory_campaign` if absent).
- **G2** (cross-lane) is slower — keep it in the cross-target CI case (mirrors the existing
  `cross_target_ir.sh` CI job) rather than per-commit, unless measured fast enough.
- **Nightly (campaign):** `verify_bodies` (SMT) and the full fuzz campaign stay scheduled,
  not per-commit (expensive/probabilistic) — with their existing ratchets.

## Documentation (Rule 13)

- Update `docs/architecture/compiler-correctness.md`: add a section "Differential & memory
  gates" describing G1/G2/G3, their floors/ratchets, and which gate catches which bug class.
- Update `scripts/gate.sh` header comment to list the new selections.
- Record the plan + a baseline table (current failure counts for each gate before changes)
  in this file's "Execution record" section after implementation.

## Per-commit checklist (per AGENTS.md)

- `bash scripts/gate.sh quick` + the complementary lib conformance sweep.
- `cargo build` with no new warnings; `praetor validate --warn --target <changed dirs>`
  (directories, not files).
- Update `docs/architecture/compiler-correctness.md` in the same commit.
- Log any newly-open defect in `BUGS.md`.

## Open detail to resolve first (implement-time)

- **G1 interpreter stdout capture** — `print_value` (`src/interpreter/eval.rs:2081`) uses
  `print!` (process stdout). Choose (a) child-process interpreter subcommand vs (b) in-process
  capture sink. Option (a) is preferred (symmetric with `run_native`, no interpreter edit).
  Confirm the existing `brievc` surface (is there already an eval/interpret subcommand?)
  before choosing.

## Baseline (before changes — fill in at implement time)

| Gate | Current state (baseline) | 
|---|---|
| G1 interpreter parity | `interpreter_corpus_parity.rs` compares exit codes only; N=6 cases |
| G2 cross-lane | `cross_target_ir.sh` IR-validity only; `cross-target-baseline.toml` per-triple counts |
| G3 memory | `memory_campaign.rs` campaign-only (opt-in); families 0..6 |
| ir_verify | host-only; name→def not function-scoped |

(Record exact numbers + a same-geometry correctness run before the first commit.)

## Execution record (2026-12-08)

### G1 — tier1 .golden stdout-differential floor

**Approach change:** The plan initially assumed a child-process interpreter
oracle. Implementation discovered the tier1 corpus sweep already captures
native stdout and compares `.golden` sidecars (83 pre-existing). The
interpreter-side capture is unnecessary: the .golden convention IS the
full-output differential, and extending it is the minimal additive change.

**Baseline (pre-change):**
- 83 .golden sidecars tracked in `tests/tier1/`.
- 15 print-heavy fixtures had no sidecar (no stdout pin).
- 7 tracked sidecars had lost their trailing newlines (2026-12-05 corpus
  cleanup rewrote them raw-capture style).
- No positive floor on `sweep.pinned`.
- No drift-detection test.

**After (commit d079ee55b):**
- 91 .golden sidecars (15 new + 7 restored byte-exact).
- Floor: `sweep.pinned >= 60` (91 pinned at this commit).
- `tier1_corpus_reports_stdout_drift` proves the sweep catches a drift and
  still runs the later good fixture (collect-all, BUGS #2).
- Sweep normalizes exactly one trailing newline (sidecars keep the fixture's
  printed final newline; `String::from_utf8_lossy` drops it).

**Bug class covered:** match-merge / binding-name-map miscompiles (#188/#190/
#224) — any codegen regression that changes a printed value while still
terminating cleanly now fails the per-commit quick gate.

### G3 — per-commit memory-safety gate

**Baseline (pre-change):**
- `memory_campaign.rs` campaign-only (opt-in via `MEM_SEED`/`MEM_FAMILY`/`MEM_CASES`).
- No per-commit floor.
- Families 0..7, 4 seeded proptest cases per family by default.

**After (commit b5faefd88):**
- `per_commit_memory_safety_gate`: one fixed case per family (8 total), one
  ASan profile, no Valgrind.
- Positive floor: 8/8 families clean.
- Collect-all: failures accumulate and are reported together.
- Artifacts persist per family for `MEM_REPLAY`.
- Reuses the campaign's build/link/run pipeline (`compare_profile`) so the
  gate and the campaign share the same sanitizer stack.

**Bug class covered:** reclamation leaks (#218/#220/#221/#223),
uninitialised handles (#194), ownership miscompiles.

### G2 — cross-lane output parity (deferred)

`scripts/cross_target_ir.sh` validates IR validity across target triples but
does not capture runtime output. Cross-lane output parity requires per-lane
execution tooling (wasm32 via wasmtime, aarch64/riscv64 via QEMU or native).
The G1/G3 floors are the interim mitigation: they catch miscompiles on the
host lane, which is where the majority of recurring bugs surface. The
cross-lane output parity gate is a follow-up.

### ir_verify — function-scoped name→def attribution

**Status:** Already implemented. `src/ir_verify.rs` `function_range` confines
the definition trace to the enclosing `define … }` body. Test
`the_trace_never_crosses_a_function_boundary` pins the behavior. No further
work needed.

### Gate wiring

`scripts/gate_selection.py` `QUICK_INTEGRATIONS` now includes
`"daily_use_smoke"` and `"memory_campaign"` so `scripts/gate.sh quick` runs
both per-commit floors.

### Docs

`docs/architecture/compiler-correctness.md` gained a section
"Per-commit stdout-differential and memory-safety floors (2026-12-08)"
describing G1/G3 and the deferred G2.
