---
schema: "codex-work-plan/v1"
created_at: "2026-12-17T20:04:53+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "558a511f30edf6be4442b202f36e2e761ca8fbec"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-17-104750-next-native-stability-batch.md"]
---

# parallel-llvm-lowering

## Purpose

Honor the `parallel` iteration keyword in LLVM codegen for issue #301. The
keyword is a scheduling licence: for a float fold it licenses reassociation
(equivalent to `approx` for that fold), and for an independent map it lets
LLVM reorder/vectorize iterations without inventing an ordering dependency.

## Baseline and observed gap

- Worktree HEAD `558a511f3` does not yet contain the `parallel` lexer/parser
  or the `foreach_parallel` reduction fields that the issue references. Those
  prerequisites are in the concurrent local `main` branch (commits
  `13f45e29a`, `a46d9163b`, `47dac6e5e`), not in `origin/main` at the time
  this worktree was created. Port the minimal prerequisite surface here so
  the fix is self-contained.
- `emit_foreach_statement` currently emits a plain counter loop with no
  `!llvm.loop` metadata, and `FloatLicence::from_names` does not recognize
  `parallel`. Consequently `--llvm` output from a `parallel` loop has no
  licence-bearing instruction flags or loop metadata.
- `float_fold_license` in `src/analysis/accel.rs` is the GPU kernel planner's
  fold gate, not the CPU foreach emitter. The CPU fix must wire the same
  semantic licence through `FloatLicence` and LLVM loop metadata; it must not
  copy the GPU planner's implicit assumptions into CPU codegen.

## Approach and alternatives

1. Port the standalone `parallel` syntax and reduction-licence analysis
   (`foreach_parallel` on `ReductionInfo`/`HirReduction`) so AST and HIR agree,
   and make the GPU fold gate treat `parallel` as an implicit `approx` for
   the fold it annotates.
2. Add a frontend `analysis::parallel_loop` pass. For every `parallel`
   foreach it derives a conservative `ParallelLoopFacts`:
   - direct bare/scalar writes or effectful calls prohibit the memory-parallel
     licence (a fold still receives the numeric licence);
   - state-array writes must pass the existing affine write-disjointness proof
     (`gpu_write_proof`), reads of a written array must use the same index,
     and pure callees must not write state; otherwise only the safe
     `vectorize.enable`/`reassoc` licence is emitted.
3. In LLVM foreach emission, use `FloatLicence` for the loop body and emit
   `!llvm.loop.vectorize.enable` + `!llvm.loop.parallel_accesses` on the latch
   when the pass proves memory independence. Tag state/global memory accesses
   (and pure calls) with a single `!llvm.access.group`; never tag stack
   allocas or volatile/atomic accesses. `seq foreach` emits
   `!llvm.loop.vectorize.enable false`. Default `foreach` stays unchanged.
4. The engine does not spawn threads itself: `parallel` licenses LLVM's
   existing loop vectorizer/reordering passes, and a non-provable loop is not
   marked parallel in memory. Actual runtime thread lowering would need a
   different ABI and is out of scope for this LLVM licence issue.

Rejected alternatives:
- Emitting `parallel_accesses` for every `parallel` loop: unsound for a loop
  with a loop-carried accumulator or cross-iteration array dependency.
- Reusing the GPU-only `idiom_lane` decision in CPU codegen: it is a
  different lowering surface and would make CPU behavior depend on GPU
  eligibility.
- Lowering to runtime worker threads: no common thread-safe loop runtime exists,
  and the issue asks the LLVM backend to honor the licence.

Falsification: if generated IR for a validated independent map lacks the
access-group/parallel_accesses metadata, or if a default `foreach` changes
IR, the approach has failed. If a loop with a carried scalar/array dependency
gets `parallel_accesses`, the proof is unsound and must be narrowed.

## Scope and documentation

- Source: `src/lexer.rs`, `src/parser/{statements,definitions}.rs`,
  `src/vocab.rs`, `src/analysis/{accel,parallel_loop}.rs`,
  `src/hir/accel.rs`, `src/analysis/kernel_plan.rs`,
  `src/backend/{mod.rs,llvm/context.rs,llvm/emit_stmt.rs,
  llvm/emit_hir_stmt.rs,llvm/overwrite_loop.rs,llvm/parallel_loop.rs}`.
- Contracts/docs: `spec/SPEC.md` §11.4 (replace the "Proposed parallel
  iteration" note with the implemented `parallel` contract, note that it
  licenses LLVM loop transformations and that float folds get reassociation);
  update `docs/architecture/agent-reference.md`/`keyword-taxonomy.md` or the
  nearest existing loop-metadata reference and the syntax highlighter keyword
  list. Preserve existing rationale comments and add dated provenance for
  the new lowering.
- Tests: focused parser/analysis unit tests plus a new integration test that
  compiles both `foreach` and `parallel` programs and inspects `.ll` for the
  fast-math flags, loop metadata, access groups, and unchanged default IR.

## Verification

- `cargo check -p briev-compiler --all-targets`
- Focused parser/analysis tests for `parallel` and the new parallel-loop pass
  (including a negative control: a carried accumulator must not receive
  `parallel_accesses`).
- Integration test compiles `parallel` and `foreach` programs with
  `brievc build --out ...` and checks the emitted `.ll`:
  - parallel float fold has `reassoc contract` and vectorize metadata;
  - independent array map has `llvm.loop.parallel_accesses` and matching
    `llvm.access.group` markers;
  - default/`foreach` control has no parallel metadata and its IR is unchanged
    relative to the baseline for the same source.
- Runtime smoke on a small deterministic parallel map (both HIR and AST
  emission modes) if the normal CLI harness is available.
- `cargo build` and applicable Praetor validation for touched directories
  before reporting; no commit/push per task instructions.

## Results and evidence

Implemented in the task worktree (not committed/pushed, per delegation):

- Ported the standalone `parallel` lexer/parser keyword, vocabulary and syntax
  highlighter entries, AST display/canonical formatting, and
  `foreach_parallel` on `ReductionInfo`/`HirReduction` (AST/HIR parity).
- Added `analysis::parallel_loop` with a conservative write-surface proof:
  direct state-array writes must pass the affine `gpu_write_proof`, read/write
  arrays must not overlap, and calls must be read-only. The result is computed
  once in `AnalysisResults` and consumed by the LLVM foreach emitter; cloned
  bodies reuse the same environment.
- LLVM emission now sets the loop's `FloatLicence` (`parallel` implies
  `approx`; `seq`/`exact` override an enclosing `approx`), emits
  `llvm.loop.vectorize.enable` (true for `parallel`, false for `seq`), and for
  proven maps emits `llvm.loop.parallel_accesses` plus one
  `!llvm.access.group` on state/global accesses and pure calls. Stack allocas
  are never tagged. Default foreach remains metadata-free.
- Documentation updated: `spec/SPEC.md` §11.4, `docs/architecture/keyword-taxonomy.md`,
  `docs/architecture/agent-reference.md`,
  `docs/reference/MASTER-SYNTAX-REFERENCE.md`, and the syntax highlighter.

Verification run in `/tmp/briev-stability-next`:

- `cargo check -p briev-compiler --all-targets` — pass.
- `cargo test -p briev-compiler --lib parallel_loop` — 6 passed.
- `cargo test -p briev-compiler --lib parser::statements::tests::parallel` — 2 passed.
- `cargo test -p briev-compiler --lib fold_idiom_tests::parallel` — 2 passed.
- `cargo test -p briev-compiler --test ast_parser_roundtrip` — 5 passed.
- `cargo test -p briev-compiler --test parallel_iteration` — 7 passed (IR
  assertions for float/license/map/seq/default, plus HIR and AST runtime
  parity).
- `opt -passes=verify` and `clang -O3 -flto ...` on generated map/fold/plain/seq
  probes — pass; linked binaries returned the expected outputs.
- Real downstream Q21 source check: `brievc build
  /home/randozart/Desktop/Projects/briev-infer/src/heavy/q18_chat.bv --llvm`
  compiled; emitted 112 `llvm.loop.parallel_accesses` metadata entries and 336
  `!llvm.access.group` markers, and `opt -passes=verify` accepted the module.
  Q18's inner `q_row_dot` folds are not annotated `parallel`/`approx`, so they
  correctly remain precise (`reassoc contract` count 0); the outer row maps
  receive the memory-parallel licence.
- `cargo test -p briev-verify` — 6 passed, 1 ignored (plus integration suites
  passed; ignored cases require Z3).
- Praetor: no diagnostics for the two new modules, and
  `emit_foreach_statement` is back to its pre-change parameter count (5).
  Existing repository-wide complexity debt in `emit_foreach_statement`/other
  files remains; no new diagnostics were introduced in the new files.

Residual risk/decision: the issue statement describes float-fold reassociation
inside the Q18 inner dot product, but Q18 only annotates the outer row loops.
This implementation does not silently propagate an outer loop's scheduling
licence into a separately defined callee (that would change its precise
arithmetic semantics elsewhere). Inner folds need their own `parallel`/`approx`
annotation, or an explicit interprocedural licence policy.

## Change history

- 2026-12-17T20:04:53+01:00 — Plan created before implementation.

- 2026-12-17T20:38:08+01:00 — Implementation and focused verification complete in the task worktree; no commit/push. Q18 real-source IR check emitted 112 parallel_accesses and 336 access-group markers; inner q_row_dot folds remain precise because they are not annotated.
