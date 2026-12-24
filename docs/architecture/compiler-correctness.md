# Compiler correctness gates and execution evidence

## Checked lowering and diagnostics (2026-12-21)

At the typed pre-plugin boundary, `Advisories` borrows the items and lowers
one HIR snapshot when HIR emission is enabled. Termination and casing share
it in both check and build. Build also uses it for purity. The AST remains
the fallback and debug comparison. A plugin that changes a body invalidates
the snapshot. Revalidation creates a fresh one. This scope does not extend
to the rest of the pipeline.

Partial HIR substitution removes only bound parameters. Reannotate casts
after substitution. The annotator, verifier and LLVM graph lookup share
`CastingGraph::find_typed_path`. Existing routes take precedence. A missing
route can become an empty semantic path for registered scalar endpoints in
one signed or unsigned integer protocol with known widths, including the
target default. LLVM still performs signed or unsigned extension or
truncation. This rule grants no aggregate representation conversion.

The HIR collection analysis can report state receiver candidates separately
from the type-wide proof. Only the latter authorizes guard removal. A local
alias or a shadowed name must never turn a candidate into a proof. Likewise,
`BRIEV_RESIDENT_BLOCKERS=1` reports the first host access to each eligible
kernel buffer in field order without changing the whole-program residency
decision. A field without a reported blocker is insufficient to opt in.

The interpreter borrows a directly bound product for field lookup and
clones the selected value. Computed receivers and aliases still use ordinary
evaluation. No field position survives mutation. See the [prior art
notes](optimization-prior-art.md) for the Goose and Plush comparisons.

Use `python3 scripts/gate_costs.py <manifest.json>` to sum observed command
durations by label. Multiple inputs count repeated observations. Concurrent
commands overlap, so the sum does not measure wall time. Failed commands
also consume time. Inspect the gate verdict separately.

**Implemented 2026-11-15:** A0's first increment. The
[strategy](../plans/2026-11-14-production-correctness-strategy.md),
[current-main reassessment](../plans/2026-11-15-production-correctness-reassessment.md),
and [execution record](../plans/2026-11-15-a0-gate-integrity.md) distinguish
this gate contract from the remaining oracle, proof, and ownership work.

## Selection and runners

`scripts/gate.sh quick` and `scripts/gate.sh verifier` use the Python
standard-library orchestrator `scripts/gate.py`. Cargo/libtest and nextest
remain the Rust test runners. `scripts/gate_selection.py` is the single
selection definition for both adapters:

| Mode | Required selections |
|---|---|
| `quick` | Root library excluding names containing `conformance_sweep`; the 13 integration binaries below; all `verifier` selections |
| `verifier` | `briev-verify` library, `arithmetic_boundary`, the three exact `solver_boundary` names, and six exact `typed_boundary` names below |

Quick integration binaries: `diagnostics`, `hir_snapshots`, `hold_law`,
`publish_reclamation`, `deterministic_transitions`, `unit_test_blocks`,
`interpreter_corpus_parity`, `hir_reclamation_parity`, `reduction_scripts`,
`verify_report`, `integer_wrapping`, `cli_args_test`, `gate_runner`.

Required solver cases:

- `solver_status_is_not_taken_from_model_or_error_text`
- `a_sat_model_named_unsat_cannot_prove_a_false_body_contract`
- `wrapping_addition_cannot_prove_unbounded_monotonicity`

Required typed-boundary cases (integrated from upstream 2026-11-15):

- `floating_increment_is_not_proven_by_integer_bitvectors` (ignored real-Z3 regression)
- `a_float_local_cannot_acquire_integer_cancellation_guarantees`
- `a_floating_helper_cannot_launder_a_word_summary`
- `exceptional_division_is_not_certified_by_total_smt_arithmetic`
- `resolved_models_accept_only_the_supported_word_width`
- `a_global_float_cannot_be_treated_as_a_free_word`

Only these explicitly named solver/typed cases enable ignored execution. Other
ignored cases are excluded with an explicit reason. The conformance sweep
still belongs to the separate full root-library run. Discovery must find
every required binary and named case, with a nonempty selection per binary.
New ordinary tests in the library/arithmetic/quick integration selections are
discovered automatically. The exact solver/typed selections require list
updates for additional required cases; discovery records all other exclusions.

`--runner auto` prefers installed nextest and otherwise chooses Cargo.
`--runner nextest` requires nextest; `--runner cargo` forces the fallback.
Nextest discovery batches compatible targets; Cargo discovery/execution uses
one target per command to preserve unambiguous test identities.

**Reporter compatibility (2026-11-15):** nextest 0.9.151's
`libtest-json-plus` reporter emits repeated suite starts, premature empty
finishes, and unsigned-underflow exclusion totals when explicitly executing
ignored tests. Both `--include-ignored` and `--run-ignored only` reproduce it.
A mixed ordinary/ignored suite also produces malformed lifecycles with the
ignored test disabled. Binaries containing ignored tests, and explicitly
named selections, therefore execute through Cargo even when nextest discovers
them. Unaffected binaries remain batched under nextest. Each manifest records
the actual discovery and execution runners.
Retire this routing after the pinned nextest version produces one coherent
suite lifecycle and correct counts for both enabled and disabled ignored
cases, including the real solver suite. The
malformed-stream regression must continue rejecting the old output.

`full` remains the workspace-wide runner for the current Cargo profile. It
checks conflicts, then runs `cargo nextest run --workspace -j 4` or
`cargo test --workspace`. It does not produce this manifest or explicitly
enable the ignored solver tests; run `verifier` as well. AST opt-out and
release-profile qualification remain distinct invocations.

## Evidence contract: `briev-gate/v1`

Each recorded invocation allocates a unique UTC-time/UUID directory under
`target/gate-results/` (override with `--artifacts DIR`). `manifest.json` is
atomically replaced before/after child commands and on finalization. Numbered
stdout/stderr logs are retained even when discovery, compilation, execution,
or parsing fails. Paths in command records are relative to that directory.

The manifest contains:

- **Context:** schema, mode, requested/effective runner, working directory,
  revision, dirty-file status, host, Python/tool versions, allowlisted build
  and transition-campaign environment knobs, timestamps, command timeout.
  Dirty-file status identifies a modified tree; it is not a source snapshot.
- **Selection:** declared package/target/filter policy before preflight;
  discovered suites keyed by `package/kind/binary`; sorted selected and
  ignored-attribute test names; exclusions (`ignored`, `quick_conformance_exclusion`, or
  `not_explicitly_selected`). A preflight failure has policy but no discovered
  test identities.
- **Commands:** exact argument arrays, labels, start/duration, exit status,
  outcome, stdout/stderr paths. The conflict scan's expected exit code is 1
  (no matches); a Git error cannot masquerade as absence of conflicts.
- **Tests:** `not_run` before a batch is attempted, `unreported` while awaiting
  terminal evidence, then `passed` or `failed`. Suite `evidence_valid` becomes
  true only after result identities and summary totals agree. It describes
  valid reporting, not a passing process. `execution_runner` is null until
  the suite is attempted; `discovery_runner` records the listing adapter.
- **Counts:** selected, excluded, passed, failed, not_run, unreported.
  Attempted = selected − not_run; terminally reported = passed + failed.
  These count Rust test functions, not generated cases, native processes,
  obligations proved, or instructions exercised inside each function.
- **Final outcome:** `pass`, `fail`, `infrastructure_error`, `timeout`, or
  `interrupted`, with `finished_at` and a diagnostic on failure. An unfinished
  manifest (`not_run`, no `finished_at`) never establishes success.

Only all selected tests reporting pass, consistent summaries, and successful
execution commands can produce `pass`. Failed test reports or failed test
processes fail the gate. Missing tools, malformed discovery/results, empty
selection, and incomplete reporting fail closed. A malformed stream can
contain individual pass events; its top-level outcome is still non-pass.

All child commands have a wall-clock limit (default 1,800 seconds per command,
`--timeout-seconds N`). Timeout or interruption kills the command's process
group and retains partial raw logs; unreported tests are not invented as
passes. SIGKILL/power loss can leave an unfinished manifest. Python startup
failure or an unwritable artifact directory exits unsuccessfully without a
manifest; those are bootstrap prerequisites for recording evidence.

## Protocol and capability boundaries

`scripts/gate_protocol.py` requires agreement between discovery identities,
terminal outcomes, and suite totals. Nextest uses JSON discovery plus
`libtest-json-plus` version 0.1; unknown/missing/duplicate events, duplicate
JSON keys, inconsistent counts, or a skipped required test are errors.
Cargo uses stable libtest `--list --format terse` and captured
`--format pretty --color never`, checking terminal identities and its sole
summary. Retire the text adapter when Cargo provides a stable structured
result protocol with equivalent controls.

Required capabilities: Git, Python 3, Cargo, rustc, working Z3; quick also
requires clang, opt, llc, and GNU timeout. Z3 can come from PATH or the managed
`$XDG_DATA_HOME/briev-compiler/bin/z3` installation (default
`$HOME/.local/share/briev-compiler/bin/z3`). Nextest is required only when
selected. The explicit solver tests assert solver availability and exercise
real proof-boundary queries.

A Rust test reporting success does not certify that it avoided internal
early-return skips, used a strong oracle, or exercised default HIR. A1/A2
close those per-harness gaps. This increment accounts for runner-visible
selection and results; Kani/Lean and device proof claims require their own
named execution evidence.

### Per-commit stdout-differential and memory-safety floors (2026-12-08)

The exit-code-only differential (`tests/interpreter_corpus_parity.rs`) misses
miscompiles that change printed values while still terminating cleanly — the
match-merge / binding-name-map class (#188/#190/#224). Two per-commit floors
close the gap:

- **G1 — tier1 .golden sidecars** (`tests/daily_use_smoke.rs`): the tier1
  corpus sweep already captures native stdout and compares `.golden` sidecars.
  91 fixtures are pinned (floor >= 60). A fixture whose stdout drifts from its
  sidecar fails the sweep; the collect-all rule (BUGS #2) reports every failing
  fixture, not just the first. `tier1_corpus_reports_stdout_drift` proves the
  sweep catches a drift and still runs the later good fixture.

- **G3 — per-commit memory-safety gate** (`tests/memory_campaign.rs`):
  `per_commit_memory_safety_gate` runs one fixed case per family (8 total) under
  ASan/LSan, collecting every failure. The full campaign (8 families × 4 seeded
  proptest cases + breadth fixtures) remains the scheduled deep sweep; this gate
  is the fast per-commit floor.

Both are wired into `scripts/gate_selection.py` `QUICK_INTEGRATIONS` so
`scripts/gate.sh quick` runs them per commit.

### Stage 1: Golden floor completion (2026-12-08)

The tier1 corpus golden floor was extended from 91 → 147 pinned fixtures
(floor raised from >= 60 to >= 130). The 56 newly-pinned fixtures cover
codegen paths that were previously only "runs without crash" — arena, enum,
obj, foreach, match, spawns, async. Every program-surface fixture now pins
its exact stdout; the 2 library-surface fixtures (strexp, strexp2) are
explicitly documented in the NO-PIN manifest. A deletion that drops the floor
below 130 is a gate regression.

### Stage 2: IR skeleton differential (2026-12-08)

The missing FileCheck layer: `tests/ir_skeleton.rs` pins the *shape* of
emitted LLVM IR for 20 high-risk fixtures (match-merge, width/ABI,
ownership/reclamation, alloc/arena, loops, string). The normalizer strips
volatile details (register names, attribute numbers, block labels) and keeps
opcodes, types, and control-flow structure exactly. A fixture whose IR skeleton
drifts from its `.ir.skeleton` sidecar fails the sweep; the floor is >= 15.
The control test (`ir_skeleton_detects_drift`) proves the gate catches a
planted opcode change. Refresh with `UPDATE_SKELETONS=1 cargo test --test
ir_skeleton`. This catches IR-valid-but-structurally-wrong drift — the class
behind the wasm32 27-module saga and cross-lane divergence.

#### Two ways this gate lied about itself (2026-12-09)

The pins themselves were the first liar: `.gitignore` carried `tests/tier1/*`
with negations for `*.bv` and `*.golden` only, so every `.ir.skeleton` was
ignored. On a fresh checkout the sweep found no sidecars, `continue`d past all
20, and failed its own `>= 15` floor — it could only ever pass on a machine that
had already run the refresh. The lesson is now a rule: **pins are source, not
build artifacts**, and a missing pin is a FAILURE, not a skip.

The second liar was the refresh path. `compile_to_ir` wrote into one shared
scratch directory (`target/ir_skeleton_tmp`) that it wiped at the start of every
call, while Rust runs both tests in the same binary on threads — so
`ir_skeleton_refresh` deleted the directory out from under
`ir_skeleton_sweep`, and the sweep read a half-written file or another
fixture's. The symptom was 20 "drifted" fixtures of which a refresh changed 14
and left 6 still "drifted", with identical line counts throughout. Each fixture
gets its own directory now; the two runs are independent, and the sweep is
green.

And the drift message carried no information: `drifted (got 4947 lines,
expected 4947 lines)` names no line. It now prints the first differing line
with both sides, because a gate that says "something changed" without saying
what is one step away from being switched off.

Re-pinning after a legitimate emission change is not laundering, but it must be
inspectable: the 2026-12-09 refresh touched 20 skeletons and every changed line
was the same string constant (`ClockMonotonic` → `ClockGetTime`, the stdlib's
op-name migration). Verifying that with `git diff -U0 … | uniq -c` is the step
that separates a re-pin from a cover-up.

### Stage 3: Differential stress testing (2026-12-08; v2 same day)

`tests/bv_stress.rs` is the differential fuzzing layer. V1 (landed with
Stages 1-3) generated 50 trivial programs. **V2** upgrades every axis and is
what runs today:

**Type-directed generation.** Five program shapes, each closed-form so the
generator knows the answer independently of the compiler:

| Shape | What it explores | Answer |
|---|---|---|
| int arith | defn with a bounded `foreach` + `when` ladder | `±sum(0..n)*2` |
| list accum | `List<Int>` push in a loop, then sum | `Σ 2·i·stride` for `i % stride == 0` |
| struct fields | bare struct-let + field writes + projection in a defn | `a + b` |
| enum dispatch | payload enum + `match` in a defn | arm's value |
| node-body struct | bare struct-let in a **node** body, mutated through projections | `a + b` |

The first four shapes are **thin node + rich defn**: the node is trivially
valid (`[beginprogram][true]`, one call, `endprogram r`) and the language
exploration happens in the defn body. Shape 5 (node-body struct) is the
inverse: a bare struct-let in a node body, the shape that segfaulted before
the 2026-12-08 fix (BUGS.md). The SSA inline path now pre-declares the struct
image (mirroring the defn path), so the node body allocates the image and the
field writes land in the right slots.

**Four oracles**, every generated program:

1. **IR validity** — `brievc check --validate` must succeed (type-check +
emitted IR verified). It also emits the `.ll` the native build links, so the
program is compiled ONCE per run (the debug `brievc` is ~5s/invocation).
2. **Interpreter vs native** (Golden Rule 5 — the interpreter is the
reference): the two exit statuses must agree. Comparison is byte equality
because POSIX truncates a status to 8 bits, so a negative interpreter value
and its two's-complement byte agree.
3. **`-O3` vs `-O0` stdout** (subset): identical output required. Catches
optimisation-dependent miscompiles (the string-concat-at-O2 class).
4. **AddressSanitizer** (subset): a clean run; any `ERROR: AddressSanitizer`
report is a failure.

**Corpus mutation.** Each of N tier1 fixtures gets mutations — drop a
statement, flip a relational operator, widen a literal — and every mutant must
reach a clean type-check diagnostic. Only a *compiler crash* (signal kill, or
`panicked at` / `internal error` in stderr) is a find; a graceful rejection is
correct behaviour.

**Minimiser + promotion.** An exit mismatch is shrunk (llvm-reduce style) by
deleting statements while the failure persists, written to
`target/bv_stress_findings/`, and recorded in `tests/bv_stress_findings.txt`.

**Blocking loop.** A finding that is **new** (not already in the manifest)
**fails the gate** with a clear message pointing at the minimal repro and the
fixture that needs to be created. A known bug that's already in the manifest is
noise — the gate doesn't re-block on it. `BRIEV_STRESS_ALLOW_FINDINGS=1`
acknowledges new findings (e.g. after triaging them into fixtures). This turns
the detector into a **blocker**: a bug the gate finds cannot ship green. The
control tests `bv_stress_promotion_loop_blocks_on_new_finding` and
`bv_stress_promotion_loop_passes_on_known_finding` prove the loop both blocks
and passes.

**Counts and floors.** Defaults are sized for a ~2 minute per-commit run: 12
generated programs, 4 `-O3`/`-O0` diffs, 2 ASan, 8 mutants. Every count is
env-overridable (`BRIEV_STRESS_N`, `_ODIFF`, `_ASAN`, `_MUTFIX`, `_MUT`) for a
deeper nightly run. Floors assert every count actually ran and that at least
half the generated programs cleared all oracles — a sweep that checked nothing
fails at its floor rather than passing green (BUGS #2).

**Controls.** `bv_stress_oracle_detects_mismatch` proves the differential
accepts equal exit bytes and rejects a one-bit difference (including the
negative-wrap case `-1 ≡ 255`). `bv_stress_shrinker_never_grows` proves the
minimiser only shortens. Both are positive controls: a comparison that never
fires is worse than no comparison.

Every fuzz find becomes a permanent tier1 fixture (with a `.golden` /
`.ir.skeleton` pin) once fixed — the ratchet.

**Nightly campaign.** A separate workflow (`.github/workflows/stress-nightly.yml`)
runs the same differential gate with much larger counts on a different seed
(7 vs the per-commit 42): 500 generated programs, 100 `-O3`/`-O0` diffs, 50
ASan, 30 mutants. It runs ~20-40 min, so it's scheduled (04:00 UTC nightly) and
`workflow_dispatch`-triggerable, not push-triggered. Findings block the job
(`BRIEV_STRESS_ALLOW_FINDINGS=0`), so a new miscompile fails the campaign and
gets triaged. The per-commit gate is the fast floor; the nightly campaign is
the deep sweep.

### Cross-lane output parity (G2, 2026-12-08)

`scripts/cross_target_output.sh` extends `cross_target_ir.sh` (IR-validity only)
to **runtime output comparison**. For each program in the corpus, the gate:

1. Builds the program natively (x86_64) and captures stdout + exit code.
2. Builds the program for the target triple (aarch64, riscv64, wasm32).
3. Links the target IR into a runnable binary (cross-clang + cross-ld).
4. Executes the binary (QEMU for aarch64/riscv64, Node for wasm32) with a
   timeout (catches hangs).
5. Compares target stdout + rc against native.

**Failure modes**:
- **Link failure**: cross linker rejects the IR (new bug class).
- **Execution hang**: QEMU timeout (rc=124) — recorded as a finding.
- **Output mismatch**: stdout or rc differs from native — **blocks the gate**.

**Positive floor**: at least 5 programs must actually run and compare (not
"0 failures" which could mean "0 programs checked").

**Bugs caught by G2** (2026-12-08):
- **Stdlib syscall-number bug**: `SysCall#(1, ...)` is `write` on x86_64 but
  `ioctl` on aarch64 — the stdlib hardcodes x86_64 syscall numbers as raw Int
  literals. G2 detects the resulting segfaults/hangs/mismatches on aarch64.
- **Runtime portability bug**: `briev_rt.c` uses `__regparm__` (x86-only),
  which fails to compile for riscv64. G2 detects the link failure.

The gate runs in CI as the `cross-output` case (limited corpus: MAX_PROGS=50)
to stay inside the gate budget. Full-corpus runs can be triggered with
`MAX_PROGS=0` (unlimited).

#### Corrections and the declared-failure ratchet (2026-12-09)

Five defects in the gate itself, each of which had been *manufacturing* the
report instead of measuring the compiler:

1. **Duplicate basenames collided.** Every program was stored under its
   basename, so two `main.bv` overwrote each other's artefacts and the second
   run compared the first program's output. The scratch key is now `slug()` —
   the whole path, `/` → `_`.
2. **`pipefail` + `| head -n N` raced into SIGPIPE.** Selecting the corpus
   through a `head` pipeline killed the sweep with rc=141 *before* any
   comparison ran, and the non-zero pipeline read as "failures". Selection is
   now `mapfile` + array slicing; the truncation at the end is `sed -n '1,Np'`.
3. **Pinned-target firmware hung the sweep.** `examples/hello_arm.b.bv` carries
   `// target: thumbv7m-none-eabi`, writes the MPS2-AN385 UART over MMIO and
   never terminates; run as a Linux userspace binary it burned the timeout and
   reported a bogus HANG. A `// target:` header now skips it — it is not a
   candidate for comparison.
4. **Natively-non-terminating programs have no oracle.** A reactor program that
   is killed at the timeout cannot distinguish a target hang from its own
   design. Those are skipped and counted (`skipped 13`) rather than reported.
5. **A stale `$name.ll` broke the target link.** The native branch used
   `$name.ll`, the target branch wrote `$stem.ll`; the leftover native file
   produced `_start` multiple-definition link errors that looked like codegen
   bugs. Both branches use `$stem.ll`.

Two further rules keep the gate actionable rather than noisy:

- **`// cross-target: skip <reason>`** declares a real oracle whose own scope is
  not portable (an RSS assertion, a fixture that names x86_64 numbers on
  purpose). The reason is mandatory and lives in the first ten lines, so the
  exclusion is reviewable instead of accumulating silently.
- **`DECLARED_FAILURES`** is the known-bug list, each entry tied to a BUGS.md id.
  The gate fails on any failure not listed (a new portability bug cannot be
  laundered into a green tick) **and** fails when a listed program passes on
  every target (the entry must be deleted, not outlive the bug).

What the corrected gate then found, in one full 442-program sweep on aarch64
and riscv64: the `SYS_*`/raw-number syscall family (BUGS.md), `poll_wait`
calling x86_64 `poll(2)` where asm-generic has only `ppoll`, `Asm#("Rdtsc")`
panicking for lack of an aarch64 row in `config/asm-lowering.dbvl`, and the
generic-struct constructor/projection layout split (BUGS.md, OPEN).

#### Syscall numbers are configuration, not code

The `SYS_*` bug's durable fix is structural: `config/syscall-table.toml` holds
one section per ABI family and the compiler resolves an op **name** through it.
That is the general rule this gate argues for — a fact that differs per target
belongs in configuration with a checker that re-derives it from the target's own
headers, never in a Rust `match` arm or a transcribed constant. The table's
`hdr` column makes every number falsifiable: `syscall_table_matches_installed_headers`
re-proves `n == __NR_<hdr>` against the installed cross headers each commit,
which is how six wrong inherited rows surfaced.

### Executable surfaces a corpus cannot see (2026-12-09)

A corpus proves a program *runs*; it cannot prove a spelling is *equivalent*.
Two failures the output-differential net structurally missed, and the check
that now covers each:

| Failure | Why the corpus missed it | Now pinned by |
|---|---|---|
| `SysCall#("Exit", …)` resolved as `ptrtoint` of the literal, so every `endprogram` segfaulted | the only executable fixtures lived in an integration test (`tests/endprogram_status.rs`) that the quick gate never selected | `tests/endprogram_status.rs::quoted_syscall_op_name_exits_with_the_number` + the `quoted_op_name_resolves_per_triple` unit table |
| `}` vs `};` accepted inconsistently per body kind | the corpus writes each construct one way, so "the other spelling parses" is never sampled | `tests/body_terminator_symmetry.rs` (formatter round-trip of both spellings) |

Both belong to one class: **a rule with two legal spellings needs a test that
feeds it both**. A differential gate compares programs against each other; an
equivalence gate compares a program against itself. The second is cheap and it
is the only net that catches a parser asymmetry.

The formatter is the oracle for the equivalence class, not a bespoke AST
dump: `ast::format_program` re-emits every construct with one canonical
terminator (`};` for items, `,` for arms), so byte-identical output means the
two spellings produced identical ASTs — and it also proves nothing downstream
remembers which was written.

**Gate-selection lesson.** `tests/endprogram_status.rs` already existed and
already built and ran real `endprogram` programs — the exact failing fixture.
It was green because it never ran. A gate that is not selected is not a gate;
when an executable surface exists, wire it into the per-commit set or record
explicitly why it waits for the full run.

## Controls and CI

`scripts/tests/test_gate.py` exercises both result adapters and real child
processes for missing tools, nonzero exit, timeout, zero-output success,
invalid/truncated/duplicate reports, selection parity, and retained artifacts.
`tests/gate_runner.rs` includes these controls in both quick paths and the
ordinary integration suite. Run them directly with
`python3 -B scripts/tests/test_gate.py`.

For release-candidate compiler upgrades, `scripts/verify_compiler_upgrade.py`
exports an unchanged AssemBLOCK commit and requires `brievc check`, browser
build and the full Chromium smoke to pass with the candidate compiler. See
[the compiler upgrade gate guide](../guides/compiler-upgrade-gate.md).

`scripts/tests/test_ci.py` adds aggregate-status and compiler-transfer controls.
The Rust wrapper and CI discover both Python control modules:

```bash
python3 -B -m unittest discover -s scripts/tests -p 'test_*.py' -v
```

### Independent CI jobs (2026-11-15)

`.github/workflows/ci.yml` keeps the existing `Default gates` check as a
required-result aggregate. Only actual release consumers depend on the
compiler producer; library/verifier failures cannot suppress sibling checks.

| Required job | Prerequisite | Contents |
|---|---|---|
| `gate-controls` | None | Runner and CI behavioral controls |
| `verifier` | None | Recorded `verifier --runner nextest`, including all named Z3 cases |
| `library` | None | Existing root library nextest command |
| `compiler` | None | Release compiler build and same-run artifact |
| `workspace` | `compiler` | Existing workspace nextest, binary, and tier-1 fixture commands |
| `native` | `compiler` | Five independent matrix jobs: effect shape, target surface, accel non-hang, determinism, parity |
| `browser` | `compiler` | Host transport, heap, compiled collection snapshot |
| `contracts` | None | Existing conformance census with its warn-policy overlay |

The native matrix uses `fail-fast: false`. `quarantine` (requires `compiler`)
is an explicitly non-blocking independent job and is excluded from the
required aggregate. `counsel` became blocking on 2026-12-08 (Counsel
graduation, below): it is an independent job excluded from the `gates`
aggregate, but without `continue-on-error` a violated contract or a census
below its positive floor fails the run. The census is a required
**diagnostic execution**; its warn overlay does not establish a deny-policy
proof guarantee. Workspace
tests continue using Cargo's debug compiler where they select
`CARGO_BIN_EXE_brievc`; the release artifact serves shell consumers and the
existing explicit release-path integration regression.

`gates` has `if: always()` and directly needs every required job ID above.
`scripts/ci_summary.py` accepts only a nonempty result map whose entries are
all `success`. Failure, cancellation, skipping, empty/malformed evidence, and
duplicate JSON fields fail the aggregate. GitHub supplies the native matrix's
combined result. An upstream compiler failure leaves its consumers visibly
skipped and still fails `Default gates`.

The `briev-ci/v1` aggregate (`required-jobs.json`, also in the job summary)
records `revision`, `run_id`, `run_attempt`, `finished_at`, required `jobs`
and their GitHub results, `outcome` (`pass`/`fail`), and `error` when applicable.
These are job verdicts, not executed-test/proof totals. Verifier still carries
the detailed `briev-gate/v1` manifest; the other existing suites retain logs.
Broader per-case accounting remains a separate A0 task.

### Compiler transfer and retained artifacts

Local composite actions centralize tool preparation and restoration. The
compiler artifact is a tarball containing:

- `target/release/brievc` (executable mode preserved)
- `target/compiler-in-briv/libbriev_accel_rt.a`
- `target/compiler-in-briv/libbriev_gpu_rt.a`
- producing revision and SHA-256 checksums

The two archives are runtime link inputs read by `src/compile.rs`; the
executable alone is insufficient. `scripts/ci_compiler_artifact.sh` rejects
missing inputs, a nonexecutable compiler, a different checkout revision, or
checksum disagreement. Consumers restore **after** cache setup, replacing
cached copies with the checked same-run build. This artifact assumes the
matching source checkout and Ubuntu toolchain; it is not release-package
qualification.

The producer returns its exact artifact name through a job output. Names
include the run attempt, preserving prior failure evidence and allowing a
downstream-only rerun to reuse the successful producer's artifact. All log,
counterexample and aggregate uploads use `always()` and attempt-specific
names. Native uploads also include the matrix case to avoid collisions.
Explicit Bash shells preserve failure through `tee` pipelines.

Key artifact prefixes: `verifier-gate-evidence-`, `ci-library-`,
`ci-workspace-`, `ci-native-<case>-`, `ci-browser-`, `ci-contracts-`, and
`ci-required-jobs-`. The existing simulation counterexample uses
`deterministic-transition-failure-<attempt>`. See the
[CI split execution record](../plans/2026-11-15-a0-independent-ci-jobs.md)
for local checks versus GitHub-hosted qualification.

## Counsel graduation (2026-12-08)

Counsel (the `counsel` crate at `../counsel-crate`, published 0.5.0 / unreleased
0.6.0-dev) is a **conservative static pre/post-condition verifier over a
restricted pure-integer Rust subset**. The compiler dogfoods it: `#[pre]`/
`#[post]` attributes in `src/` are inert in `brievc` (no runtime effect) and
are checked by `counsel-check` in the CI `counsel` job via
`scripts/counsel-check.sh`.

### The graduation

Before 2026-12-08 the `counsel` job was **non-blocking**
(`continue-on-error: true`). It is now **blocking**: a `violated` contract
(a false proof) fails the run. The census also carries a **positive floor**:
`proven >= 2` by default (`COUNSEL_PROVEN_FLOOR` to raise), so the gate cannot
silently shrink to a green tick that inspects nothing (BUGS #2, the Stage 1
golden-floor rule). The floor is 2 because the two binary generations prove
differently:

- **crates.io 0.5.0** (local `command -v counsel-check`): 4 proven
  (`fusion_applies`, `Interval::contains`, `is_null`,
  `default_cross_verify_samples`), 7 unproven.
- **counsel-crate main (0.6.0-dev)** (what CI clones): stricter admission —
  2 proven (`fusion_applies`, `default_cross_verify_samples`), 1 unproven.
  The 0.6.0-dev admission hardening (counsel-crate commits `5cd5b20`..`de7cb0e`)
  refuses receiver-field comparisons and `u32`/`usize` ordering that 0.5.0
  still admits.

### Admission lessons (measured, both binaries)

The subset is i64-centric. Measured refusals:

- **u32/usize ordering refused** (`n_out_of_range(pin: u32)`,
  `unroll_span(unroll: usize)`): "unsigned model". Equality over constants is
  admitted; ordering/arithmetic is not.
- **Receiver-field comparisons refused** (`Interval::contains` / `size`,
  `ErrorConventions::is_null`): "comparison may use overloaded operators" —
  the `&self` field access makes the operand type unresolved.
- **Two-arg `#[post(cond, msg)]` is a parse error** — the contract grammar
  takes a single expression only. A second argument makes the whole file
  unparseable (measured: `align16` in `bld/alloc.rs` refused the file until
  the message was dropped).
- **Glob-import files refused wholesale** (`interpreter/eval.rs`,
  `backend/llvm/emit_expr.rs`, `typechecker/mod.rs`): "glob imports have
  unresolved type and constructor bindings".
- **Unexpanded attribute files refused wholesale** (`target_spec/mod.rs`,
  `serde::Deserialize` derives): "unexpanded attribute may change the function
  body".

So contracts land only in i64-pure functions in glob-free, attribute-free
files. High-risk paths that are *outside* the subset keep a one-line
"Counsel graduation" note in the doc comment explaining the refusal, so the
gate's silence is explained, not accidental (the refused-files
`NO-CONTRACT` pattern from Stage 1).

### Contracts added this wave

| Function | File | Contract | Proven by |
|---|---|---|---|
| `fusion_applies` | `analysis/gpu_schedule.rs` | `elem == 2 \\|\| elem == 4 \\|\| !term` (element-width bound) | both binaries (structural) |
| `default_cross_verify_samples` | `target.rs` | `term == 50` (constant pin) | both binaries |
| `align16` | `backend/bld/alloc.rs` | `pre(n>=0) post(term>=n)` (growth-only) | SMT (Z3, CI) |
| `Interval::contains` | `analysis/region.rs` | `val < lo \\|\| val > hi \\|\| term` (membership) | 0.5.0 only |

### Open work

- **counsel-crate GitHub main is 4 commits behind local** (`d1ec0ff`..`de7cb0e`:
  the 0.5.0 release + admission hardening). CI clones `Randozart/counsel` main,
  so until those land, CI runs the pre-hardening 0.5.0-era binary. Pushing them
  is a counsel-crate release decision, not a compiler one.
- **`align16`'s division bound** proves only with Z3 present (CI installs it via
  `compiler-tools`; local machines without Z3 report it `unproven`).
- **Census floor ratchet**: as more i64-pure contracts are added to high-risk
  functions (the IR-emission helpers, the width-channel recorders), raise
  `COUNSEL_PROVEN_FLOOR` accordingly — the floor is the ratchet, the contracts
  are the coverage.

## Oracles must be tracked, and must state exactly what the program does (2026-12-09)

Two oracle defects surfaced in the same gate run; both are about the *witness*,
not the compiler.

**An oracle the VCS ignores guards one machine.** `.gitignore` had
`tests/tier1/*` with negations for `*.bv` and `*.golden` only, so the Stage-2 IR
skeleton pins (`*.ir.skeleton`) were untracked build artifacts. Consequences:
a fresh checkout had zero pins and the sweep's own `pinned >= 15` floor failed;
a dirty machine compared today's IR against a stale pin and reported 20 false
drifts. Pins are source. The sweep now also treats *a missing pin for a listed
high-risk fixture* as a failure rather than a `continue`, because
"no sidecar" and "checked and correct" must never look the same.

**A golden states the program's bytes, not the text file's convention.** Two
tier1 goldens ended in a newline while their nodes end with
`endprogram Print#("")` — a raw write of an empty string. Two independent
implementations (the interpreter's `Print#` arm and the pure-Briev
`print_str` → `write_all`) agree no newline is emitted, and the plain sibling
fixture of the same node body already pinned the output without one. The
sidecars were corrected.

The comparison rules are deliberately different per harness and now documented
so neither is mistaken for the other:

| Harness | Trailing newline |
|---|---|
| `brievc test` (`.golden` sidecar) | byte-exact — the strict oracle |
| tier1 corpus sweep (`tests/daily_use_smoke.rs`) | exactly one trailing newline stripped from both sides (2026-12-08 G1), so a mid-stream newline difference still fails but a terminal one does not |

The sweep's tolerance is why the defect survived; the exact comparison is why
it was found. Keeping both is the point: one detector, one oracle.
