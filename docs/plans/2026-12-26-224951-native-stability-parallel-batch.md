---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T22:49:51+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "43e6ee7e9e7a4ebb761bc129b7dc28e0f0c34e32"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-26-195257-native-stability-hir-programme.md"]
---

# Native stability, compiler latency and one-sided contracts

## Purpose

Resolve guarded binding defects and qualify AssemBLOCK while reducing measured compiler costs and delivering one-sided contracts.

## Approach and alternatives

Start five independent investigations against one frozen source revision. Integrate correctness changes first and remeasure each optimization against its actual parent.

- A single combined compiler rewrite would obscure which change fixed a wrong result or moved compilation cost elsewhere.

## Scope and documentation

Coordinate the next implementation batch under the existing HIR programme. Preserve the SPEC, existing proof obligations and rationale comments. This record changes no compiler behavior.

## Verification

- Require differential semantic controls, fresh tool and source identities, all four application interactions and the integrated compiler gates below.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-26T22:49:51+01:00 — Plan created before implementation.

## Starting point and decision order

This is the next execution step of the [HIR programme](2026-12-26-195257-native-stability-hir-programme.md) and [roadmap](../ROADMAP.md). Local and upstream main agree at `43e6ee7e9`. The last integrated suite passed 5,820 tests with 28 skipped. Four ignored [guard tests](../../tests/guarded_lexical_bindings.rs) still describe real defects. GitHub showed [#335](https://github.com/Randozart/briev-lang/issues/335) open and no open PRs. Keep the unrelated benchmark notes and fuzz lockfile edits intact.

The first deliverable is a reproducible AssemBLOCK build and browser result. Run it concurrently with the binding repair. The application may already work if given sufficient time. A longer run can answer that question while the performance investigations proceed. Track application correctness and compile latency independently. Never require an optimization to close a verified correctness issue.

| Observed on the recorded run | What remains unknown |
|---|---|
| AssemBLOCK reached checked HIR but produced no bundle within 900 seconds | Time to completion, final diagnostics and browser behavior |
| Allocation reported 377.37 s | Which operations dominate and whether input contexts repeat |
| Ownership covered 2,030 roots, with 92.19 s solving and 63.14 s planning | How much work is redundant and how much is intrinsic to distinct roots |
| Two affine-region traversals remain | Whether the two consumers actually see equivalent inputs |
| Depth-20 repeated calls improved from 3.864 s to 0.106 s in earlier runs | Whether the larger application benefits to the same degree |

Preserve the original logs under the local cache directory `briev-guard-region.nGxp1L`. Ownership stages sum to about 192 s. Check nesting, parallelism and clock boundaries before adding any phase times or projecting savings. A timeout is a lower bound. Never calculate a speedup by treating it as a completed run.

## Dispatch and handoffs

Use isolated worktrees from the recorded revision. Check Caduceus availability and local Kintsugi slots before dispatch. Prefer free providers for implementation and tests. Use authorized DeepSeek for bounded Briev excerpts when necessary. Keep application copies, credentials, private logs and browser execution local. If only two slots are available, start A locally, assign B and C first, then D and E as slots free up. Queue heavy builds and run timings alone.

| Assignment | First independent output | Integration boundary |
|---|---|---|
| A. Application qualification | Clean fixture diff, compiler identity and complete build trace | Own the application harness and browser evidence. Reuse it for each candidate |
| B. Guarded declarations | Failing ownership controls and a declaration-to-use trace | Own source identity, checker, elaboration and native binding lookup |
| C. Allocation analysis | Phase breakdown and hot-call counts | Own allocation and region analysis. Coordinate shared analysis entry points with D |
| D. Ownership analysis | Root and solver cost distribution with a reference decision dump | Own reclamation analysis. Recheck identities after B |
| E. Contract provenance | Grammar fixtures and round-trip matrix | Own contract syntax and tooling. Agree AST and HIR changes with B before editing shared files |

Every worker returns a base revision, scoped diff or commit, commands, observed failing control, successful control and unresolved risks. The integrator owns shared HIR definitions, pass scheduling and final validation. Review proposals without executable changes as research. Do not count them as completed implementations.

### A. Qualify #335 end to end

1. Reconstruct AssemBLOCK at `ecd96d1` from the saved copy in `briev-205955.2P4PZR`. Inspect the diff and retain direct Boolean equality. Record exact source hashes, release binary hash, target, flags, cache state and the diff. Use an empty output directory per attempt.
2. Repeat the reduced equality tests for all four pairs, both operand orders, fields, arguments, returns and joins. Verify generated IR with HIR emission enabled and disabled. A deliberately inconsistent comparison width must fail verification. If it recurs, trace actual emitted operand widths to their producers.
3. Build the real application with phase timing and region counts. Allow a monitored run past the previous cap, recording elapsed time, memory, exit status and last completed phase. Keep the 900-second comparison point. Separate profiling from uninstrumented timing. If progress stops, collect a stack sample and identify the blocking operation before changing analysis.
4. Use the saved `check-app.cjs` against the fresh bundle in Chromium. Require stage 42 to load, four observed feedback transitions and zero page errors. Invert one expected result and confirm the test fails at that assertion. Ensure an old bundle cannot satisfy a failed build.

| Cell index | Refuse | Allow |
|---|---|---|
| 3 | Correct. | Check the address. |
| 4 | Check the address. | Correct. |

Only recommend closure with reduced and application evidence on the integrated revision. A timeout, missing browser or unrelated build error leaves qualification open. Record a separate compiler defect if the application reveals one.

### B. Resolve each declaration once

Follow the [guard identity design](2026-12-26-213628-guard-declaration-identity.md). Resolve initializer uses against the incoming scope before introducing the declaration. Make the same decision available to checker and operator elaborator before final lowering. Preserve source names for diagnostics and reflection. Map declaration identities to HIR value versions and native storage, including the fallback path. Distinguish declaration identity from the value version created by a write.

At scope exit remove local declarations. Join writes and possible moves of outer bindings across continuing edges only. Retain the skipped edge when the taken path exits. Restoring a whole environment loses valid outer writes. Joining by spelling can transfer a local move to an unrelated outer value.

Require all four ignored tests to run and pass. Add nested same-name and different-type bindings, an initializer reading its outer name, an outer write before shadowing and a branch-only local used after exit. Reject conditional revival of a consumed outer value when the skipped edge still observes consumption. Accept consuming only the shadow. Verify the [SPEC example](../../spec/SPEC.md#112-when) returns 17 when skipped and 42 when taken in the interpreter and both native modes. Check LLVM dominance and show that deliberately binding the tail to the branch local fails a control.

Update [HIR authority](../architecture/hir-authority.md) with producer, consumers, invalidation and retirement criteria. Record the ownership defects and their final reproducers in [BUGS](../../BUGS.md). A new identity must never force physical materialization.

### C. Attribute allocation cost before sharing work

Trace the timer down to its actual callees. Report inclusive and exclusive times, call counts, unique contexts, peak memory and retained entries. Compare the [callee reuse](2026-12-26-213414-array-region-expansion.md) and [optional region](2026-12-26-221208-resource-effects-optional-regions.md) paths against the current profile. Do not assume both region traversals belong to allocation.

Test whether concurrency and thread placement can consume one immutable result. Compare actual program revisions, transformed bodies, root bindings, call stacks, target options and analysis dependencies. Prefer passing a shared result within one unchanged analysis stage. If inputs differ or comparison costs erase savings, keep independent walks and pursue the measured hot operation instead. Preserve incomplete results and the existing 4,096-context fallback.

Compare full summaries and decisions with reuse disabled. Include exact disjoint and overlapping regions, unknown indices, differing argument bindings, recursion, changed bodies and a case above the cap. Require the same concurrency diagnostics, placement, observability and write sets. Force unequal inputs through a test cache hit and require the comparison to detect it. Report actual hits and traversals on a repeated-call case and a single-call control.

### D. Reduce ownership work without changing lifetime decisions

Profile cloning, graph construction, solving, planning and reduction separately in [HIR reclamation](../../src/hir/reclamation.rs). Rank roots by cost and measure graph sizes, revisits, iterations and dependency changes. Compare a broad call graph with repeated callees and a graph with distinct contexts. Separate compilation cost from the allocations performed by the compiled program.

If revisits dominate, try scheduling only affected dependants. If cloning dominates, share immutable inputs while retaining private per-root state. Reuse solved facts only with demonstrated equivalent dependencies. Reject any approach that merges same-spelled declarations, carries facts between revisions or silently treats unknown ownership as private.

Compare root coverage, escape outcomes, diagnostics, release sites and order against the reference solver. Exercise moves, conditional revival, shadowing, early exits, loops, opaque calls, retained pointers and pinned storage. Force a missing release and verify detection with a positive release count. Rerun after B and explain any intentional correctness differences before timing. A faster solver that reaches fewer required roots fails.

### E. Carry authored contract sides through the pipeline

Follow [SPEC §10.1](../../spec/SPEC.md#101-contracts) and preserve the distinction between omitted conditions and written truth. Parse in callable contract context. Keep the authored sides through AST, HIR, verification, formatting and BEAST. Preserve the existing single-bracket statement guard. Avoid token-only lookahead that mistakes nested expressions for an omitted side.

| Input | Required observation |
|---|---|
| No contract, `[p]`, `[p]]`, `[[q]`, `[p][q]` | Correct obligations and authored sides after parse, format and reparse |
| `[true][q]` and `[[q]` | Equivalent logical obligations with distinct source provenance |
| `[[1, 2][0] == 1]` | One balanced precondition containing an indexed array literal |
| `[!/x]`, `[!/!x]`, nested indexing and following watchdogs | Preserve inversion, expression boundaries and subsequent syntax |
| Malformed brackets, explicit double tautology and violated postconditions | Precise diagnostics at the relevant source location |

Exercise every applicable callable form, early returns and tail returns. Deliberately erase omission provenance to demonstrate a round-trip failure. Update the SPEC implementation note, tutorial, examples, syntax highlighting and architecture documentation alongside verified support. Keep the agreed grammar unchanged.

## Measurement and merge gates

Before changing compiler performance code, collect the full runtime suite in a clean detached checkout of the exact parent with a fresh release build and matching accelerator archives. Use `cargo build --release` and `BENCH_REPS=5 bash benchmarks/build_and_bench.sh --runtime`. Repeat on the candidate and integrated tip. Preserve logs, machine configuration, compiler hashes and all rows, including failures. The table below defines the required comparisons using the [last recorded suite](../../benchmarks/results/2026-12-24-runtime-rebaseline.md) for inventory only. Add new rows discovered by the harness. Publish actual numbers in a dated companion record before accepting performance changes.

| Benchmark | Historical ratio at 7f9e21fed | Current parent | Candidate |
|---|---:|---|---|
| ring_buffer | 0.9505x | Pending | Pending |
| float_math | 0.6063x | Pending | Pending |
| float_math_nonzero | 0.9612x | Pending | Pending |
| sparse_dispatch | 1.0764x | Pending | Pending |
| print_loop | 0.5479x | Pending | Pending |
| nbody_newton | 0.6577x | Pending | Pending |
| nbody_newton_accel | 11.4370x | Pending | Pending |
| nbody_sqrt | 0.7327x | Pending | Pending |
| nbody_sqrt_idio | 1.2549x | Pending | Pending |
| fasta | 0.7951x | Pending | Pending |
| fannkuch_redux | 0.9903x | Pending | Pending |
| mandelbrot | 1.0801x | Pending | Pending |
| kalman_filter_runtime | 0.9658x | Pending | Pending |
| knucleotide | 1.0010x | Pending | Pending |
| cancel_math | 0.9913x | Pending | Pending |
| bit_clear | — | Pending | Pending |
| queue_drain | 1.2276x | Pending | Pending |
| queue_drain_sym | 0.5914x | Pending | Pending |
| queue_drain_idio | PASS | Pending | Pending |
| stack_push_pop | 1.0472x | Pending | Pending |
| interval_step | 1.0230x | Pending | Pending |
| telemetry_stream | 0.9167x | Pending | Pending |
| pid_control | 1.0162x | Pending | Pending |
| matrix_pipeline | 1.0306x | Pending | Pending |
| accumulator_flush | 0.6580x | Pending | Pending |
| sweep_sparse | 1.0762x | Pending | Pending |
| sweep_mid | 0.9380x | Pending | Pending |
| sweep_dense | 0.9240x | Pending | Pending |
| sweep_arr | 0.9816x | Pending | Pending |
| series_converge | — | Pending | Pending |
| global_lifetime | 0.9086x | Pending | Pending |
| deep_recursion | — | Pending | Pending |
| arena_churn | 0.5852x | Pending | Pending |
| linked_list | 2.0221x | Pending | Pending |
| hash_ops | 1.0271x | Pending | Pending |
| hash_ops_idio | 1.0388x | Pending | Pending |
| enemy_swarm | 0.8575x | Pending | Pending |
| recommender | 0.9668x | Pending | Pending |
| ws_frame | 1.0428x | Pending | Pending |
| fsm_dispatch | 0.9043x | Pending | Pending |
| arena_bump | 2.3529x | Pending | Pending |
| spsc_ring | 2.2211x | Pending | Pending |
| bridge_glue | PASS | Pending | Pending |
| bridge_multi | UNAVAILABLE | Pending | Pending |

### Decision procedure

1. Freeze input hashes, flags, CPU, toolchain and cache state. Establish the baseline before performance edits. Interleave at least five parent/candidate pairs for completed workloads, separating cold and warm runs. Report median, spread, peak memory, failures and raw samples. Use the same application, a second large unrelated program and small controls. If a full run times out, report the limit and completed phase evidence separately.
2. Require repeatable end-to-end benefit that exceeds run variation. Reject a local improvement offset by a later phase, a regression on controls or an unexplained increase in retained memory. Use the locked baseline comparison for suspected runtime regressions. Confirm same-configuration observable outputs and compare actual optimized IR and linked binaries. Any proposed emission change first needs the repository's generated-IR A/B experiment. No benchmark-specific recognizers or source workarounds.
3. Integrate B and E in separate commits, rerunning their cross-cutting tests after each. Rebase C and D independently on the corrected source. Compare each against its own parent, then test their combination. Land only supported changes. Retain the reference path when an experiment fails and document the disproof. A can report results throughout and must repeat qualification on the final revision.
4. For each code change run focused tests, the quick gate, complementary compiler-library conformance sweep, Cargo build and Praetor validation on changed source directories per [AGENTS.md](../../AGENTS.md). Preserve all existing checks. Record actual test counts and skipped reasons. Exercise every new gate with a forced failure and a positive floor. Run the full gate in an isolated artifact directory before pushing shared analysis. Keep Kani opt-in and run applicable device checks if generated kernels change.
5. Recheck upstream, issues and PRs. Record commits, evidence locations, remaining failures and the exact application revision. Keep incomplete work open. Remove regenerable scratch builds after preserving evidence and checking for unique edits.

## What follows this batch

Resume the [accelerator CPU fallback](2026-12-26-153929-accelerator-cpu-fallback-ssa.md) certificate once identity and effect consumers agree. Require stable runtime bounds, array extents, interference freedom, progress and observability before selecting counted lowering. Keep the existing fallback on missing proof. Continue environment registration and conditional frame effects under the wider programme. Evaluate ideas from Blood, Rattle, Plush, Vx and Goose against measured compiler costs and general proof consumers. This batch makes no new language decisions or runtime speed claims.

## 2026-12-26 23:14 CET — Qualification and dispatch results

A fresh release build from `7e920d788` used the compiler sources at
`43e6ee7e9`. Its warning count matched the earlier release build.
The reduced RBV regression passed Chromium with `BRIEV_HIR_EMIT=0`
and `BRIEV_HIR_EMIT=1`. LLVM rejected a deliberately mixed-width
comparison with the expected i32/i64 diagnostic.

AssemBLOCK `ecd96d1` was restored from Git and compared with the
saved application sources. The only controller change restored direct
Boolean equality. The build finished frontend work in 349.46 seconds
and the interval labeled allocation in 333.39 seconds. The latter
includes the second resource walk. Both walks reported 1,341 roots
with retained entries, of which 95 reached the cap. Each reported
551,339 retained and 286,189 repeated contexts. These counts establish
repeated work. Normalization, stage plugin opportunities, slice
narrowing and allocation ID stamping between the calls require an
independent equivalence test before any result is shared.

The checked HIR and 2,030-root ownership solve completed. The ownership
report showed 92.79 seconds solving and 63.17 seconds planning,
summed across workers. The subsequent backend analysis grew to
22.18 GiB peak resident memory with 26.23 GiB of swap at termination.
The run was stopped at 19m 27s with no HTML output. The four application
interactions remain unverified and #335 remains open. The next profile
must identify the phase between the ownership report and the backend
analysis summary. Launch the compiler under a debugger or add phase
markers around overwrite planning, release insertion, allocation
lifetime and fact construction. Compare stack or milestone evidence
with RSS and swap samples. The growth alone does not identify a pass.

The most direct resource experiment is demand-driven analysis. The
concurrency gate can decide whether it has a pair before computing
full effects. The thread gate already computes placement before
checking dispatch. Invoke the resource supplier only on paths that
consume it. Exercise real pair and worker diagnostics with full
regions and use a failing supplier to prove the no-demand path does
not call it. Record actual demand on AssemBLOCK before projecting a
gain. A clean runtime baseline was started in a detached worktree
after stopping the application build. Candidate timing remains pending.

All four ignored guarded-binding controls reproduced on the saved debug
compiler. The current release check separately accepted conditional
revival of a consumed outer binding and rejected consumption of an
independent shadow. The baseline accepts a single precondition and
the balanced array-literal control. It rejects both asymmetric
spellings.

Kintsugi returned HTTP 503. Agnes 3.0 Flash and GLM 4.7 Flash
returned profiling and resource-demand proposals. DeepSeek V4.1 Flash
returned parser and checker diffs through OpenCode Go after some
Caduceus calls exhausted their output budgets. The binding proposal
keeps name-keyed facts and does not carry declaration IDs into storage.
The parser proposal leaves one-sided postconditions outside existing
proof admission. These are review inputs. No compiler diff from this
run was integrated. Evidence and proposal review are in the local
`briev-native-batch.HduO3K` cache.
