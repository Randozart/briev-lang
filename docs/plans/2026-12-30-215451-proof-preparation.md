---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T21:54:51+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "07cd2d8e46d448b46ccc307f6a75cda4b82b0933"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-192530-casting-graph-seed.md"]
---

# proof-preparation

## Purpose

Measure proof preparation, solving and state initialization after 07cd2d8e4 and remove redundant copying.

## Approach and alternatives

Separate goal and fact folding, inline posts, solving and state seeding. Compare checked HIR and release time across four edits. Reject changed evidence or no repeatable gain.

- Avoid verdict caches and their invalidation burden. Prefer borrowing unchanged inputs.

## Scope and documentation

Frontend proof inputs only. Preserve proof rules, scope, diagnostics, expansion depth, comments and guard behavior. Update architecture and roadmap.

## Verification

- Clean release runtime and IR controls, four paired edits, differential proof cases and disproof, build, quick, complementary conformance, focused tests, Praetor delta, links and determinism. Full gate before push.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-30T21:54:51+01:00 — Plan created before implementation.

### 2026-12-30 21:58 CET · Controls and hypotheses

The [graph qualification](2026-12-30-192530-casting-graph-seed.md)
found 2,096 of 7,292 checker CPU samples under prove_with_constants.
This includes the prover. Separate exclusive intervals before estimating
the cost of preparing its inputs. Instrument only the release archive.
Time goal folding, fact vector construction including folding, inline
postcondition collection and extension, prove_precondition, and seeding
collection types, state and init bindings in make_typecheck_context.
The proof interval includes simplification and reasoning, not just solver
time. These counters omit paths calling prove_precondition directly.
Require positive phase counts and equal counts across all four proof
intervals. Charge other frontend time to the residual. Keep the existing
policy, diagnostics, type universe, guarded evidence and proof ledger.

Use the four in-memory edit streams from the
[frontend profile](2026-12-30-190531-frontend-edit-profile.md) on CPU 6.
Check every fresh and replay result against that revision's independently
checked snapshot, including the number of replay hits. Validate the eight
snapshot digest against the previous qualified revision. For instrumentation
discard one warmup, retain four cycles and take the median over 16 changed
or undone inputs per program across both arms. Values below are milliseconds.

The two DeepSeek V4.1 Flash reviews proposed sharing the existing parameter
substitution traversal and consulting the constant map directly. The second
also proposed returning a change flag. Preserve first-parameter priority,
unchanged unknown names, self references, argument metadata and scope
checks on every round. A substitution step must visit all siblings and
never recursively process the replacement during the same round. A
non-identical identifier replacement is the only possible mutation.
Retain the eight-round limit. Validate on a chain longer than eight, a
three-node cycle, a self-reference, shadows at intermediate names and
changing facts between calls. Run these cases against the original code
first. Do not retain references across proof requests.

### Before optimization

| Program | Proof calls | Contexts | Goal | Facts | Inline posts | Proof | State | Frontend |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| arena_bump | 444 | 480 | 1.048 | 3.834 | 0.042 | 3.659 | 2.025 | 42.259 |
| linked_list | 441 | 464 | 0.825 | 2.937 | 0.041 | 3.609 | 1.235 | 39.264 |
| spsc_ring | 449 | 482 | 0.867 | 3.100 | 0.043 | 3.834 | 1.489 | 43.276 |
| recommender | 449 | 522 | 1.282 | 5.160 | 0.043 | 3.812 | 5.444 | 51.390 |

Folding goals and preparing facts together took 3.76–6.44 ms by the
sum of medians. That exceeded state seeding on every input. Inline
postcondition collection took under 0.05 ms. Prioritize folding and
measure the remainder again. The proof interval also includes the
prover's own input simplification. Do not equate it with solver cost.

### Implementation and disproof

The checker now borrows the callee contract, looks up only identifiers
reached by the proof traversal and checks lexical visibility before
substitution. A private expression copy is updated in place. The same
visitor handles parameter substitution. The supplied lookup distinguishes
positional arguments from named constants. It preserves call identifiers,
method receivers, field names, casts and slice bounds, and leaves previously
opaque variants untouched. No change to proof policy or guard elimination.

All three added tests passed against the original implementation. Removing
the local shadow check deliberately changed a required Unproven result to
Proven and replaced a shadowed identifier with 42. Both tests failed for
the intended reason. Restoring the candidate hashes passed the 48-test
callgate and proof constant selection. The tests cover the eight-step
limit, cycles, parameter and local shadows, stale fact removal, simultaneous
argument swaps, missing arguments, identity substitutions, nested arguments
and expression metadata.

### Paired release qualification

Use the prior graph qualification's short paired design with six A/B/B/A
blocks, one warmup and two retained cycles per process. Report 48 fresh
frontend observations per mode per input per build. Each process must
produce 64 retained rows, including replay checks, and eight snapshots.
Require all digests to match the previous qualified controls. The first
compile controls use twelve blocks with 24 launches per arm, timing the
checked frontend including HIR but excluding startup. The bare control
uses 128 small integer functions without the standard library. Process CPU
covers all work, including driver comparisons and formatting, and is only
comparable within a row. The first and second half columns report reductions.
The compiler phase profiler is excluded from all paired timings.

| Input | Mode | Before ms | After ms | Reduction | First half | Second half |
|---|---|---:|---:|---:|---:|---:|
| arena_bump | edit | 42.791 | 38.837 | 9.2% | 8.9% | 8.4% |
| arena_bump | hit | 42.870 | 39.002 | 9.0% | 8.9% | 9.4% |
| linked_list | edit | 40.328 | 37.763 | 6.4% | 5.1% | 6.1% |
| linked_list | hit | 39.931 | 37.132 | 7.0% | 7.2% | 6.2% |
| spsc_ring | edit | 42.278 | 39.443 | 6.7% | 7.4% | 6.2% |
| spsc_ring | hit | 41.991 | 39.174 | 6.7% | 9.7% | 3.4% |
| recommender | edit | 53.714 | 48.158 | 10.3% | 12.7% | 9.1% |
| recommender | hit | 53.895 | 48.297 | 10.4% | 11.5% | 8.5% |
| no-stdlib | first compile | 3.044 | 3.005 | 1.3% | 0.1% | 2.6% |
| arena_bump | first compile | 50.309 | 45.041 | 10.5% | 9.3% | 10.6% |
| std | process CPU | 62.458 | 57.831 | 7.4% | 6.8% | 8.3% |
| bare | process CPU | 5.434 | 5.376 | 1.1% | 0.3% | 1.8% |
| driver | process CPU | 5206.717 | 4852.480 | 6.8% | 8.5% | 4.6% |

The edit and hit rows measure compile_to_typed before HIR on fresh
lowering runs. A hit here means a repeated source input. Replay runs
cross-check results independently. Each edit improved in both halves.
The 1.3% bare change is too small to extrapolate to other programs.

Adding the paired HIR interval to each edit before taking the median
gives the following time through checked HIR. No backend or link time
is included.

| Input | Before ms | After ms | Reduction |
|---|---:|---:|---:|
| arena_bump | 46.147 | 42.367 | 8.2% |
| linked_list | 43.643 | 41.244 | 5.5% |
| spsc_ring | 45.794 | 43.043 | 6.0% |
| recommender | 57.407 | 51.986 | 9.4% |

### After optimization · instrumented medians in milliseconds

| Program | Proof calls | Contexts | Goal | Facts | Inline posts | Proof | State | Frontend |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| arena_bump | 444 | 480 | 0.147 | 0.666 | 0.040 | 3.739 | 2.008 | 37.887 |
| linked_list | 441 | 464 | 0.145 | 0.659 | 0.039 | 3.704 | 1.244 | 37.091 |
| spsc_ring | 449 | 482 | 0.146 | 0.677 | 0.040 | 3.726 | 1.435 | 38.421 |
| recommender | 449 | 522 | 0.159 | 0.709 | 0.043 | 3.868 | 5.499 | 46.411 |

Proof calls and context counts matched. Goal and fact preparation fell
to 0.80–0.87 ms combined, a 79–87% reduction by sum of medians. These
intervals support the mechanism. Use the separate paired runs to
estimate the actual user benefit. The proof interval still costs
3.70–3.87 ms. State initialization costs 1.24–5.50 ms and is especially
expensive on recommender. Next separate shared collection metadata,
state insertion and per-context init bindings. Compare with the cost of
simplification within the prover. Require differential isolation tests
before sharing any mutable state. Keep HIR replay opt-in.

### Final verification protocol

Keep logs and driver sources outside the repository in
`~/.cache/briev-fold-07cd/`. Compare all 42 runtime module SHA-256
digests and run `bash benchmarks/ll_determinism_check.sh` against
the candidate. Check local links and fragments offline with lychee.
Compare `praetor validate --warn --target` on src/typechecker and
src/proof_engine with the baseline, ignoring shifted line numbers.
The preflight comparison retained 65 and 30 diagnostics respectively.

Run `cargo build`, the compiler integration targets incremental_hir,
contract_gate_parity, proof_census, test_contract and hir_verify_negatives,
the compiler library hir:: selection, `bash scripts/gate.sh quick` and
`cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail`.
Check the frozen hashes and index against final-report and the gate logs.
Kani remains opt-in and unverified. No kernel addressing changes.
Run the full gate before pushing shared analysis changes.

- 2026-12-30T22:07:30+01:00 — Implemented direct substitution and measured checked HIR edits. Final gate evidence retained separately.

## Runtime controls

Clean baseline release build from 07cd2d8e4 and rebuilt candidate in
the same archive. Both ran `bash benchmarks/build_and_bench.sh --runtime`.
All 44 rows passed on each run. Times are provisional Briev and C user
seconds under concurrent builds. Ratios are Briev divided by C. The two
bridge rows check correctness only. Use emitted module hashes to judge
codegen equivalence. No runtime speed claim follows from these timings.

| Program | Briev before | C before | Ratio | Briev after | C after | Ratio |
|---|---:|---:|---:|---:|---:|---:|
| ring_buffer | 0.074326s | 0.078229s | 0.9501x | 0.075690s | 0.078204s | 0.9678x |
| float_math | 0.059467s | 0.096116s | 0.6187x | 0.059528s | 0.092640s | 0.6425x |
| float_math_nonzero | 0.171235s | 0.186920s | 0.9160x | 0.161272s | 0.166522s | 0.9684x |
| sparse_dispatch | 0.061055s | 0.055523s | 1.0996x | 0.057111s | 0.053483s | 1.0678x |
| print_loop | 0.033518s | 0.058560s | 0.5723x | 0.033879s | 0.061935s | 0.5470x |
| nbody_newton | 4.855289s | 7.306006s | 0.6645x | 4.684026s | 7.074956s | 0.6620x |
| nbody_newton_accel | 0.870716s | 0.108271s | 8.0419x | 0.778902s | 0.109369s | 7.1217x |
| nbody_sqrt | 2.511602s | 3.306637s | 0.7595x | 2.303486s | 3.146193s | 0.7321x |
| nbody_sqrt_idio | 1.799473s | 1.897773s | 0.9482x | 1.678721s | 1.797486s | 0.9339x |
| fasta | 0.221607s | 0.291287s | 0.7607x | 0.222942s | 0.266018s | 0.8380x |
| fannkuch_redux | 0.065266s | 0.062204s | 1.0492x | 0.062920s | 0.059704s | 1.0538x |
| mandelbrot | 0.700295s | 0.638140s | 1.0974x | 0.643438s | 0.582786s | 1.1040x |
| kalman_filter_runtime | 0.455482s | 0.474014s | 0.9609x | 0.429329s | 0.448319s | 0.9576x |
| knucleotide | 0.213361s | 0.205100s | 1.0402x | 0.201706s | 0.204255s | 0.9875x |
| cancel_math | 0.053825s | 0.064709s | 0.8317x | 0.049220s | 0.063766s | 0.7718x |
| bit_clear | pass | pass | pass | pass | pass | pass |
| queue_drain | 0.096541s | 0.080414s | 1.2005x | 0.096164s | 0.081687s | 1.1772x |
| queue_drain_sym | 0.032905s | 0.055884s | 0.5888x | 0.034298s | 0.056731s | 0.6045x |
| queue_drain_idio | 0.215176s | - | N/A | 0.186621s | - | N/A |
| stack_push_pop | 0.070840s | 0.065274s | 1.0852x | 0.066937s | 0.066243s | 1.0104x |
| interval_step | 0.068162s | 0.067349s | 1.0120x | 0.064241s | 0.067878s | 0.9464x |
| telemetry_stream | 0.147950s | 0.165754s | 0.8925x | 0.158222s | 0.144203s | 1.0972x |
| pid_control | 0.348073s | 0.342991s | 1.0148x | 0.340553s | 0.325899s | 1.0449x |
| matrix_pipeline | 0.302029s | 0.283820s | 1.0641x | 0.293375s | 0.280374s | 1.0463x |
| accumulator_flush | 0.100949s | 0.144958s | 0.6963x | 0.093019s | 0.128795s | 0.7222x |
| sweep_sparse | 0.189459s | 0.175679s | 1.0784x | 0.185211s | 0.159850s | 1.1586x |
| sweep_mid | 0.171353s | 0.177613s | 0.9647x | 0.163906s | 0.175974s | 0.9314x |
| sweep_dense | 0.368913s | 0.387945s | 0.9509x | 0.355379s | 0.369374s | 0.9621x |
| sweep_arr | 0.376403s | 0.387966s | 0.9701x | 0.354629s | 0.372330s | 0.9524x |
| series_converge | pass | pass | pass | pass | pass | pass |
| global_lifetime | 0.064631s | 0.074275s | 0.8701x | 0.064733s | 0.072353s | 0.8946x |
| deep_recursion | pass | pass | pass | pass | pass | pass |
| arena_churn | 0.039430s | 0.065830s | 0.5989x | 0.039037s | 0.061096s | 0.6389x |
| linked_list | 1.816698s | 1.765192s | 1.0291x | 1.654842s | 1.637678s | 1.0104x |
| hash_ops | 1.001675s | 0.895412s | 1.1186x | 0.746731s | 0.659748s | 1.1318x |
| hash_ops_idio | 0.776242s | 0.730970s | 1.0619x | 0.681961s | 0.642492s | 1.0614x |
| enemy_swarm | 0.110701s | 0.124935s | 0.8860x | 0.110066s | 0.115383s | 0.9539x |
| recommender | 0.015386s | 0.015776s | 0.9752x | 0.015997s | 0.014407s | 1.1103x |
| ws_frame | 0.069233s | 0.065284s | 1.0604x | 0.064196s | 0.065434s | 0.9810x |
| fsm_dispatch | 0.171824s | 0.178769s | 0.9611x | 0.154246s | 0.153852s | 1.0025x |
| arena_bump | 0.366236s | 0.174170s | 2.1027x | 0.339444s | 0.168624s | 2.0130x |
| spsc_ring | 0.205692s | 0.090567s | 2.2711x | 0.174631s | 0.086629s | 2.0158x |
| bridge_glue | pass | pass | pass | pass | pass | pass |
| bridge_multi | pass | pass | pass | pass | pass | pass |
