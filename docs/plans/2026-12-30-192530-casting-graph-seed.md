---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T19:25:30+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "d52bdd841d483653f8ef82fc605103859f0483c0"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-190531-frontend-edit-profile.md"]
---

# casting-graph-seed

## Purpose

Eliminate repeated seed construction while retaining the public owned CastingGraph and isolated mutations at d52bdd841.

## Approach and alternatives

Share immutable seeded tables, keep per-program state separate. Prior reference experiment saved 20–22% on warm edits. Reject if checked snapshots, overrides or IR diverge or paired gains disappear.

- Changing the public checker field to a static reference removes mutable access. Cloning the entire graph repeats allocation.

## Scope and documentation

Casting graph, regression tests, architecture and roadmap. Preserve casting rules, provenance comments, current field types and public methods. Profile remaining state and proof costs separately.

## Verification

- Clean release runtime before and after, IR hashes, warm/cold edit and no-stdlib controls, mutation disproof, casting and HIR tests, deterministic IR, build, quick, complementary conformance, Praetor delta and offline links. Full gate before push.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-30T19:25:30+01:00 — Plan created before implementation.

### 2026-12-30 19:31 CET · Design and disproof

The [previous profile](2026-12-30-190531-frontend-edit-profile.md)
demonstrated the opportunity with a public field type change. Two DeepSeek
V4.1 Flash briefs proposed shared tables, ordered traversal, copy-on-write
and independent override tests. The writer audit narrows the mutable
surface further. Only the SPIR-V table has an external setter among
the five seeded maps. The implementation therefore uses one immutable
LazyLock with an exact-key override map per graph. No copying is needed
on first mutation. The owned public graph and constructor signatures stay
intact. Compiler constants may outlive compilations. Registrations and
proofs never enter the seed. Resolver lookups still take the current
universe and width. See the [architecture note](../architecture/casting-protocol.md#casting-graph-lifetime-2026-12-30).

Both breadth-first traversals previously visited the destinations of a
base protocol in randomized hash order. A shared hash seed could make one
tie break persist across a session. An ordered inner map now stabilizes
those visits. The outer map is queried by key. Symbol enumeration already
sorts and deduplicates. No lane definition or direct-path priority changed.

The new tests passed against the original implementation. They cover
conflicting signedness in two synchronized threads, independent overrides
on clones taken before and after registration, bit conversions and inverse
proofs, invalid width rejection and an unaffected fresh graph. Injecting
an unsigned resolver into newly constructed graphs failed the isolation
test with unsigned 64-bit output where signed 64-bit was required. The
release script also rejected the temporary source checksum before copying
the candidate. Once the intended source hash was restored all 25 casting
tests passed. The release script resumed after the successful baseline
driver build.

### Measurement contract

Build the baseline from a clean Git archive, then rebuild the release
binary with only the graph module replaced. Compare all runtime rows and
the SHA-256 digests of the generated LLVM modules. For latency, link the
same Rust driver to each release library. Retain the previous profile's
four source substitutions, change/repeat/undo/repeat sequence and CPU 6.
Use two baseline/candidate/candidate/baseline blocks and discard one of
seven cycles per process. Require 192 retained rows and eight snapshots per
process, identical snapshot digests, correct session reuse counts and exact
checked HIR equality after every revision. Warm medians use the fresh
frontend arm, 48 observations per source and mode. Hit denotes identical
input on the next invocation. It does not imply a cached frontend.

For first compilation, use six additional paired blocks, launching a new
process each time. Time compile_to_typed_checked including HIR and seed
initialization, excluding process startup, source acquisition and output.
Require 224 callables for arena_bump and 128 generated independent integer
functions without the standard library. Check the complete debug HIR digest
for every invocation. Each first-compile median covers 12 launches per
build. First compilation can still benefit from a warm filesystem.

Evidence lives locally under `~/.cache/briev-graph-d52b/`. Run cargo build,
the cast_lane_symbols, interpreter_data_cast and incremental_hir suites,
the HIR library selection, quick and complementary conformance, Praetor
on src/casting against 20 baseline findings, determinism and offline
link checks. No change to device addressing, kernel indexing or masks.
Require the workspace gate before pushing.

Include float_width_conversions for native execution at O0 and O3 and
hir_verify_negatives for missing, corrupt and stale cast evidence.
The incremental HIR selection exercises failure followed by a new revision.

### 19:36 CET · Qualification amendment

The first wall-clock run had inconsistent block results, including a
slower first arena_bump compile. Do not dismiss that result. Repeat on
the same binaries' release libraries with thread CPU time alongside
elapsed time, shorter interleaving blocks and more first launches.
This distinguishes increased CPU work from time off CPU. Retain all
original results. Reject if a repeat shows increased CPU work or
persistent elapsed regressions. These are compiler latency measurements,
separate from runtime benchmark comparisons.

| Input | Mode | Before ms | After ms | Reduction | First half | Second half |
|---|---|---:|---:|---:|---:|---:|
| arena_bump | edit | 62.943 | 55.509 | 11.8% | 22.3% | -24.3% |
| arena_bump | hit | 62.842 | 59.577 | 5.2% | 19.9% | -27.0% |
| linked_list | edit | 59.827 | 47.517 | 20.6% | 21.6% | 50.2% |
| linked_list | hit | 57.672 | 46.514 | 19.3% | 20.8% | 48.8% |
| spsc_ring | edit | 60.208 | 50.268 | 16.5% | 22.4% | 1.8% |
| spsc_ring | hit | 60.446 | 49.556 | 18.0% | 22.5% | 3.8% |
| recommender | edit | 75.630 | 60.344 | 20.2% | 19.6% | 27.9% |
| recommender | hit | 75.830 | 61.248 | 19.2% | 18.4% | 24.1% |
| no-stdlib | first compile | 8.499 | 3.645 | 57.1% | 65.6% | 58.7% |
| arena_bump | first compile | 68.985 | 74.791 | -8.4% | -4.4% | -5.3% |

The build directory retained only the latest library. To preserve the
exact paired binaries, measure process CPU time externally with wait4
instead of recompiling with a thread clock. It includes HIR comparison,
formatting and driver overhead, so compare CPU only across whole driver
runs of the same kind. The internal elapsed intervals remain unchanged.

### Serial repeat with process CPU accounting

| Input | Mode | Before ms | After ms | Reduction | First half | Second half |
|---|---|---:|---:|---:|---:|---:|
| arena_bump | edit | 61.089 | 48.166 | 21.2% | 21.6% | 19.9% |
| arena_bump | hit | 61.137 | 48.324 | 21.0% | 21.1% | 20.4% |
| linked_list | edit | 57.962 | 45.446 | 21.6% | 22.3% | 21.0% |
| linked_list | hit | 58.550 | 45.698 | 22.0% | 21.6% | 21.6% |
| spsc_ring | edit | 61.046 | 47.566 | 22.1% | 22.1% | 22.8% |
| spsc_ring | hit | 61.267 | 46.880 | 23.5% | 23.1% | 21.6% |
| recommender | edit | 73.649 | 59.011 | 19.9% | 20.8% | 19.0% |
| recommender | hit | 74.127 | 59.578 | 19.6% | 20.0% | 19.0% |
| no-stdlib | first compile | 8.754 | 3.492 | 60.1% | 59.3% | 60.4% |
| arena_bump | first compile | 71.521 | 56.380 | 21.2% | 20.6% | 21.4% |
| std | process CPU | 85.772 | 70.696 | 17.6% | 16.9% | 17.9% |
| bare | process CPU | 11.586 | 6.396 | 44.8% | 43.9% | 45.0% |
| driver | process CPU | 7431.189 | 5948.602 | 20.0% | 19.4% | 19.9% |

Six paired blocks with two retained cycles per process again give 48
observations per source and mode. Twelve first-compile blocks give 24
launches per arm per source. CPU rows measure complete process medians
in milliseconds. The driver CPU row covers all four inputs per launch.
The repeat reused the exact binaries, CPU affinity and checked snapshot
digests. All eight warm snapshots hashed together to
`2fc2c0718d98d9a1a604c31343780d8375498a120ae910eda451b17bf63156c1`,
also the digest from the earlier profile. The two first-compile inputs
were checked separately against their original HIR digests.

The repeat reduced warm edit medians by 19.9–22.1% and both first-compile
medians improved. Process CPU fell in both halves for each workload. The
first run's slower arena_bump launches did not recur. Their cause remains
unknown since that run lacked CPU accounting. The synthetic no-stdlib
case deliberately exercises many small independent contexts. Its reduction
is not an estimate of ordinary whole-program speedup. Keep replay opt-in.
Next measure the remaining cost of collection, state and init seeding
against the new baseline. Preserve immutability and shadowing. Separate
proof preparation from solving before considering reuse.

### Follow-up sampling

Repeat the prior 1 ms CPU sampler on the new release driver with six cycles
per input. The checked snapshot digest matched. Among 11,538 captured
stacks, 7,292 included check_revision. Of those, one included
CastingGraph::new, 611 included make_typecheck_context, 2,096 included
prove_with_constants, 1,091 included fold_constants and 1,835 included
prove_precondition. These are inclusive symbol counts, affected by
inlining, and cannot be summed. The previous run saw graph construction
in 1,936 of 10,505 checker stacks. This supports the intended mechanism.
The next measurements should separate the cost of folding the goal,
folding the current facts, importing inline postconditions and proving
the result. Measure state initialization separately from context creation.
Keep evidence local to the exact program revision and visible bindings.

### 19:48 CET · Bridge prerequisite

The table's positive floor caught 43 passing rows and one unavailable
optional Node bridge on each run. Both clean archives lacked koffi.
Install the harness's pinned koffi 3.5.1 in scratch only and run the
bridge separately for each revision, rebuilding the baseline independently.
Keep the original logs and require a passing row from both reruns.

- 2026-12-30T19:51:17+01:00 — Implementation, paired measurements and runtime controls complete. Final validation outcomes are in the external record.

## Runtime controls

Clean baseline release build from d52bdd841 and rebuilt candidate in
the same archive. Both ran `bash benchmarks/build_and_bench.sh --runtime`.
All 44 rows passed per revision including the separate bridge reruns. Times are provisional Briev and C user
seconds under concurrent builds. Ratios are Briev divided by C. The two
bridge rows check correctness only. Use emitted module hashes to judge
codegen equivalence. No runtime speed claim follows from these timings.

| Program | Briev before | C before | Ratio | Briev after | C after | Ratio |
|---|---:|---:|---:|---:|---:|---:|
| ring_buffer | 0.076208s | 0.080272s | 0.9493x | 0.079603s | 0.080016s | 0.9948x |
| float_math | 0.055830s | 0.090980s | 0.6136x | 0.056228s | 0.098078s | 0.5732x |
| float_math_nonzero | 0.175306s | 0.182522s | 0.9604x | 0.176401s | 0.193967s | 0.9094x |
| sparse_dispatch | 0.060225s | 0.051792s | 1.1628x | 0.061065s | 0.056600s | 1.0788x |
| print_loop | 0.032137s | 0.058206s | 0.5521x | 0.033962s | 0.063766s | 0.5326x |
| nbody_newton | 4.889571s | 7.369356s | 0.6635x | 4.848709s | 7.330555s | 0.6614x |
| nbody_newton_accel | 0.902344s | 0.113736s | 7.9336x | 0.949837s | 0.115088s | 8.2531x |
| nbody_sqrt | 2.476640s | 3.552772s | 0.6971x | 2.525840s | 3.317191s | 0.7614x |
| nbody_sqrt_idio | 2.006346s | 2.221744s | 0.9030x | 1.928763s | 2.099060s | 0.9188x |
| fasta | 0.230487s | 0.330757s | 0.6968x | 0.251936s | 0.328319s | 0.7673x |
| fannkuch_redux | 0.059682s | 0.061944s | 0.9634x | 0.062378s | 0.062935s | 0.9911x |
| mandelbrot | 0.738405s | 0.753449s | 0.9800x | 0.776117s | 0.675414s | 1.1490x |
| kalman_filter_runtime | 0.488597s | 0.531724s | 0.9188x | 0.486706s | 0.524537s | 0.9278x |
| knucleotide | 0.216690s | 0.213775s | 1.0136x | 0.228039s | 0.219288s | 1.0399x |
| cancel_math | 0.052902s | 0.066057s | 0.8008x | 0.048928s | 0.066866s | 0.7317x |
| bit_clear | pass | pass | pass | pass | pass | pass |
| queue_drain | 0.098153s | 0.082218s | 1.1938x | 0.098282s | 0.080380s | 1.2227x |
| queue_drain_sym | 0.029428s | 0.050098s | 0.5874x | 0.033783s | 0.057012s | 0.5925x |
| queue_drain_idio | 0.202320s | - | N/A | 0.222904s | - | N/A |
| stack_push_pop | 0.066312s | 0.060098s | 1.1034x | 0.069484s | 0.065104s | 1.0672x |
| interval_step | 0.058735s | 0.060593s | 0.9693x | 0.068715s | 0.066956s | 1.0262x |
| telemetry_stream | 0.159193s | 0.173258s | 0.9188x | 0.174867s | 0.184021s | 0.9502x |
| pid_control | 0.371094s | 0.359615s | 1.0319x | 0.371858s | 0.367206s | 1.0126x |
| matrix_pipeline | 0.306231s | 0.285485s | 1.0726x | 0.305525s | 0.284922s | 1.0723x |
| accumulator_flush | 0.087008s | 0.139481s | 0.6238x | 0.096506s | 0.148751s | 0.6487x |
| sweep_sparse | 0.191303s | 0.174971s | 1.0933x | 0.192223s | 0.174643s | 1.1006x |
| sweep_mid | 0.176887s | 0.190525s | 0.9284x | 0.172724s | 0.177663s | 0.9722x |
| sweep_dense | 0.379447s | 0.398236s | 0.9528x | 0.385859s | 0.391242s | 0.9862x |
| sweep_arr | 0.382015s | 0.392886s | 0.9723x | 0.375412s | 0.390693s | 0.9608x |
| series_converge | pass | pass | pass | pass | pass | pass |
| global_lifetime | 0.069438s | 0.076512s | 0.9075x | 0.064291s | 0.075136s | 0.8556x |
| deep_recursion | pass | pass | pass | pass | pass | pass |
| arena_churn | 0.039763s | 0.068233s | 0.5827x | 0.040357s | 0.066938s | 0.6029x |
| linked_list | 1.919483s | 1.869460s | 1.0267x | 1.808090s | 1.807051s | 1.0005x |
| hash_ops | 1.063023s | 0.979331s | 1.0854x | 0.968594s | 0.871886s | 1.1109x |
| hash_ops_idio | 0.784813s | 0.744379s | 1.0543x | 0.794768s | 0.747222s | 1.0636x |
| enemy_swarm | 0.105854s | 0.128630s | 0.8229x | 0.113269s | 0.119854s | 0.9450x |
| recommender | 0.015268s | 0.015894s | 0.9606x | 0.015112s | 0.014198s | 1.0643x |
| ws_frame | 0.070974s | 0.067563s | 1.0504x | 0.067039s | 0.067338s | 0.9955x |
| fsm_dispatch | 0.174362s | 0.192444s | 0.9060x | 0.162996s | 0.172261s | 0.9462x |
| arena_bump | 0.368203s | 0.177779s | 2.0711x | 0.354392s | 0.178785s | 1.9822x |
| spsc_ring | 0.189926s | 0.081720s | 2.3241x | 0.188582s | 0.076721s | 2.4580x |
| bridge_glue | pass | pass | pass | pass | pass | pass |
| bridge_multi | pass | pass | pass | pass | pass | pass |
