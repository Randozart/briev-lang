---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T19:05:31+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "6ee657acb3ef31f456972be4cfe5503157f119e9"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-182317-hir-local-scopes.md"]
---

# frontend-edit-profile

## Purpose

Rank preparation, normalization, type checking and checked HIR on the previous four edits at 6ee657acb.

## Approach and alternatives

Time disjoint phases in an isolated release archive, compare fresh and repeated revisions with independent checked snapshots. Reject a common priority if phase ranking changes by workload or probe overhead dominates.

- Existing frontend timings combine normalization with checking. Use them as a cross-check. Sampling alone loses revision boundaries.

## Scope and documentation

Measurement and roadmap only. Keep compiler, public diagnostics, language semantics, architecture and replay defaults unchanged. Preserve source rationale in temporary instrumentation.

## Verification

- Require all four sources and both revisions, exact HIR and reuse counts, complete timing rows and residual accounting. Compare with uninstrumented release. Inspect staged diff and local links.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-30T19:05:31+01:00 — Plan created before implementation.

### 30 December 2026 · Experimental contract

The [scope experiment](2026-12-30-182317-hir-local-scopes.md) found less
than 0.5% movement in median frontend time on these edits with annotation
replay enabled. This follow-up isolates work before checked lowering.
It profiles compiler latency only. The previous report contains the 44
runtime controls for this revision. No compiler or generated program change
is proposed in this measurement.

Two independent DeepSeek V4.1 Flash reviews recommended exclusive phase
boundaries and identified a gap in the built-in timing report. In
[prepare_frontend](../../src/pipeline.rs), the clock restarts after
project imports and root facts. Also, the resolved interval includes
syntax expansion, and typing covers the complete typed boundary. The
instrumented build explicitly accounts for these distinctions.

1. Export 6ee657acb into a scratch directory. Build the compiler library
   in release mode. Link a separate optimized Rust driver, then rebuild
   the same archive with private timing probes and relink the same driver.
   No tracked benchmark, source, plugin or compiler option changes.
2. Use default BuildOptions with file_path set to each benchmark path,
   BRIEV_HOME pointing at the archive, and CPU 6. Edit the reporting
   modulus from 5000000 to 5000001 in arena_bump and linked_list,
   change sring_new(1024) to sring_new(2048) in spsc_ring, and change
   the denominator fallback from 0.00001 to 0.00002 in recommender.
   Each substitution must occur exactly once. Keep edits in memory.
3. Build both checked snapshots independently via compile_to_typed_checked.
   Require distinct HIR. Seed a TypingSession with the unmodified revision.
   Cycle through change, identical repeat, undo and identical repeat.
   For each step call compile_to_typed twice, alternating fresh and session
   arm order by cycle. Fresh lowering uses each revision's universe.
   Replay retains the original universe for this fixed set of body edits.
   Compare both checked results with the appropriate snapshot after timing.
   Require N−1 reused annotations after change or undo and N on repeats.
4. Run control, probe, probe, control twice. Discard one warm-up cycle per
   process per input. Retain six cycles per process. Report the fresh arm
   separately to avoid pooling replay and fresh HIR. Each source and mode
   has 48 observations per build, including 24 in each direction. A repeat
   still reruns import resolution. No persistent frontend cache is assumed.
5. The frontend clock spans compile_to_typed including cleanup before
   return. The HIR clock covers lower_checked_typed separately. Neither
   includes native code generation, linking, startup or the Checked plugin
   callback. A thread-local monotonic timer charges elapsed time to the
   current span, restoring the caller on exit. Repeated calls accumulate.
   Time on another thread, if any, is visible only as caller wait time.
   Counters and timings are read after the frontend returns. Log output and
   equality checks are outside the frontend clock.
6. Cross-check a separate short run against BRIEV_PHASE_TIMINGS=1.
   Compare the five built-in intervals plus the omitted project work with
   measured frontend time less residual. Keep the timing flag off during
   the paired runs. Compare control and instrumented medians to assess
   perturbation. Phase shares identify candidates for a controlled
   experiment. They do not predict the savings of removing a pass.

The local evidence directory is `~/.cache/briev-front-6ee6/`. It holds
the driver, injection script, span boundaries, raw rows, summary script,
snapshot digests and compiler logs. The instrumentation is revision-specific.

### 19:14 CET · Sampling amendment

The coarse control placed typing first. Neither perf nor Valgrind was
available on PATH. Cross-check with a private CPU sampler on the control
driver using libunwind and a 1 ms profiling interval. Count a symbol once
per stack. Use this only to identify descendants of the checker. Sampling
changes runtime and does not supply wall-clock phase shares.

### 19:15 CET · Isolate repeated graph construction

Of 15,116 control CPU samples, 10,505 included check_revision. Among
those, 1,936 included TypecheckContext::new calling CastingGraph::new.
A separate 2,198 included prove_with_constants. Inclusive stack counts
can overlap. The former looks easier to isolate without touching proofs.
Test one counterfactual on a clean copy of the baseline sources after
the instrumented run. Let checker contexts borrow a lazily seeded immutable
graph. Leave all mutable graph users and the type universe alone. Compare
against the original control with identical driver, snapshots and paired
timing. Reject if any HIR differs or changes fail to improve across inputs.
This is a private cost experiment. A public field type change would need
an API review and wider qualification before implementation.

### 19:18 CET · Discarded run

Two measurement loops overlapped on the last control process, sharing a
temporary output path. The row-count check caught 576 control rows
instead of 768 and one snapshot digest was empty. Discard both loops.
Run the linked binaries serially in separate output directories and require
eight complete snapshots per process before aggregation.

### Reading the tables

All durations below are milliseconds. Control and probe refer to the
uninstrumented and instrumented frontend through typed AST. HIR is the
control's fresh checked lowering time, measured separately. Delta is the
percentage change in frontend median with instrumentation. The p95 uses
linear interpolation. Mode **edit** combines changes and undos, **hit**
means immediate identical input. The mode describes the revision sequence,
not a cache hit in the fresh arm.

Each group sums exclusive spans within a single invocation before taking
the median. Separately computed medians need not sum to the total.

- **Root** covers plugin setup, root preprocessing, lexing, parsing,
  Parsed plugins, project imports and root facts.
- **Imports** covers resolver preparation, validation, recursive resolution,
  module parsing, projection, alias handling, deduplication and stylesheets.
- **Resolved** covers inline registration, compile-time evaluation,
  Resolved callbacks and snapshot setup outside syntax expansion.
- **Expansion** covers compile-time references, composites, derived bodies,
  variadic specialization, qualified variants, multi-index and wildcard
  rewrites. This measures frontend syntax normalization. Backend normalizers
  are outside this pipeline.
- **Type prep** covers extent resolution and validation, shared type
  registration and constraints.
- **Checker** spans check_before_guard_lowering including all retries,
  declaration indexing, body inference, proofs, pointer analysis and
  operator elaboration. The per-call context and state spans are separated
  from their callers, including elaboration. **Finish** covers the rest
  of the typed interval, including lifecycle processing, Typed callbacks,
  guard lowering and policy completion.
- **Residual** includes entry and return work, destruction of temporary
  frontend data and gaps between probes. It is measured directly.

The detailed breakdown uses source-level boundaries in
[the pipeline](../../src/pipeline.rs),
[the resolver](../../src/import_resolver.rs),
[the checker](../../src/typechecker/mod.rs) and
[pointer analysis](../../src/analysis/pointer_safety.rs). Context includes
TypecheckContext construction and borrowed table attachment. State covers
collection type copying and state and init seeding. The defn_body and
op_body spans cover top-level definition statements during inference and
operator elaboration respectively. Their enclosing spans top and ops
exclude those bodies and context preparation. Copies count the always-kept
and named projection branches, including renamed items. Zero durations
can indicate absent work or rounding. Consult invocation counts before
drawing conclusions about coverage.

### Control and measurement overhead

| Source | Mode | Items | Bodies | Control | Probe | Δ % | Probe p95 | HIR |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| arena_bump | edit | 240 | 224 | 60.439 | 60.332 | -0.176 | 61.523 | 3.791 |
| arena_bump | hit | 240 | 224 | 60.156 | 60.483 | 0.544 | 61.858 | 3.727 |
| linked_list | edit | 232 | 220 | 57.229 | 56.809 | -0.735 | 59.092 | 3.717 |
| linked_list | hit | 232 | 220 | 57.471 | 56.853 | -1.075 | 58.977 | 3.775 |
| spsc_ring | edit | 241 | 225 | 59.237 | 59.846 | 1.028 | 63.891 | 3.857 |
| spsc_ring | hit | 241 | 225 | 59.642 | 59.630 | -0.020 | 61.985 | 3.833 |
| recommender | edit | 261 | 222 | 73.275 | 72.867 | -0.556 | 75.537 | 3.983 |
| recommender | hit | 261 | 222 | 73.545 | 72.735 | -1.101 | 75.409 | 3.992 |

### Frontend phase medians

| Source | Mode | Root | Imports | Resolved | Expansion | Type prep | Checker | Finish | Residual |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| arena_bump | edit | 0.772 | 10.225 | 0.105 | 0.872 | 1.180 | 45.569 | 0.316 | 1.155 |
| arena_bump | hit | 0.758 | 10.203 | 0.107 | 0.886 | 1.183 | 45.818 | 0.315 | 1.145 |
| linked_list | edit | 0.717 | 9.821 | 0.107 | 0.862 | 1.146 | 42.424 | 0.300 | 1.133 |
| linked_list | hit | 0.707 | 9.930 | 0.104 | 0.871 | 1.157 | 42.670 | 0.304 | 1.160 |
| spsc_ring | edit | 0.686 | 10.670 | 0.108 | 1.021 | 1.204 | 44.406 | 0.316 | 1.211 |
| spsc_ring | hit | 0.673 | 10.645 | 0.104 | 1.040 | 1.207 | 44.447 | 0.311 | 1.215 |
| recommender | edit | 1.163 | 10.069 | 0.104 | 1.001 | 1.284 | 57.704 | 0.323 | 1.158 |
| recommender | hit | 1.152 | 10.166 | 0.104 | 0.999 | 1.297 | 57.529 | 0.331 | 1.164 |

### Direction check on edits

| Source | Revision | Control | Probe | Imports | Checker |
| --- | ---: | ---: | ---: | ---: | ---: |
| arena_bump | change | 60.330 | 60.520 | 10.258 | 45.634 |
| arena_bump | undo | 60.499 | 60.271 | 10.144 | 45.513 |
| linked_list | change | 57.470 | 56.656 | 9.836 | 42.394 |
| linked_list | undo | 56.732 | 56.953 | 9.821 | 42.495 |
| spsc_ring | change | 59.038 | 59.972 | 10.655 | 44.406 |
| spsc_ring | undo | 59.347 | 59.576 | 10.735 | 44.387 |
| recommender | change | 73.254 | 72.874 | 10.066 | 57.690 |
| recommender | undo | 73.275 | 72.839 | 10.069 | 57.768 |

### Work per edited revision

| Source | Imported parses | Filters | Copies | Checks | Contexts | Definitions |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| arena_bump | 20 | 22 | 314 | 1 | 480 | 189 |
| linked_list | 19 | 21 | 310 | 1 | 464 | 185 |
| spsc_ring | 21 | 25 | 327 | 1 | 482 | 190 |
| recommender | 19 | 21 | 310 | 1 | 522 | 184 |

### Exclusive edit timings

| Exclusive span | arena_bump | linked_list | spsc_ring | recommender |
| --- | ---: | ---: | ---: | ---: |
| defn_body | 14.365 | 13.389 | 13.445 | 16.519 |
| context | 8.375 | 8.021 | 8.349 | 9.378 |
| op_body | 6.906 | 6.475 | 6.543 | 7.775 |
| top | 3.957 | 3.982 | 4.481 | 5.965 |
| ops | 3.873 | 3.778 | 4.228 | 5.482 |
| state | 2.823 | 1.853 | 2.149 | 6.868 |
| module_parse | 2.611 | 2.564 | 2.726 | 2.548 |
| members | 2.021 | 1.997 | 2.026 | 2.274 |
| import_refs | 1.269 | 1.211 | 1.258 | 1.207 |
| coalesce | 1.236 | 1.136 | 1.267 | 1.309 |
| ptr_prep | 1.205 | 1.101 | 1.182 | 1.295 |
| other | 1.155 | 1.133 | 1.211 | 1.158 |
| extents | 1.146 | 1.112 | 1.160 | 1.253 |
| named_copy | 1.045 | 1.026 | 1.088 | 1.038 |
| rewrite | 0.932 | 0.920 | 0.984 | 0.931 |
| lex | 0.910 | 0.862 | 0.945 | 0.892 |
| imports | 0.870 | 0.825 | 0.948 | 0.856 |
| ptr_effects | 0.751 | 0.731 | 0.764 | 0.824 |
| wildcard | 0.675 | 0.673 | 0.690 | 0.789 |
| tables | 0.401 | 0.394 | 0.416 | 0.397 |
| setup | 0.378 | 0.379 | 0.386 | 0.383 |
| dedup | 0.355 | 0.327 | 0.358 | 0.349 |
| checker | 0.258 | 0.249 | 0.250 | 0.252 |
| pointers | 0.234 | 0.249 | 0.235 | 0.272 |
| publish | 0.236 | 0.239 | 0.252 | 0.239 |
| typed_plugin | 0.175 | 0.168 | 0.172 | 0.186 |
| read | 0.175 | 0.167 | 0.183 | 0.168 |
| prep | 0.166 | 0.162 | 0.168 | 0.170 |
| index | 0.150 | 0.150 | 0.157 | 0.165 |
| root_plugin | 0.159 | 0.144 | 0.114 | 0.308 |
| splice | 0.120 | 0.113 | 0.132 | 0.140 |
| collisions | 0.122 | 0.124 | 0.128 | 0.121 |
| guards | 0.111 | 0.107 | 0.115 | 0.114 |
| parse | 0.107 | 0.107 | 0.105 | 0.123 |
| select | 0.114 | 0.091 | 0.165 | 0.091 |
| inference | 0.097 | 0.095 | 0.102 | 0.144 |
| root_lex_parse | 0.103 | 0.083 | 0.066 | 0.341 |
| renames | 0.081 | 0.077 | 0.091 | 0.077 |
| resolved | 0.045 | 0.044 | 0.046 | 0.044 |
| styles | 0.042 | 0.039 | 0.060 | 0.045 |
| comptime | 0.034 | 0.033 | 0.034 | 0.033 |
| post | 0.033 | 0.030 | 0.033 | 0.038 |
| register | 0.033 | 0.033 | 0.035 | 0.032 |
| derived | 0.031 | 0.031 | 0.031 | 0.030 |
| filter | 0.025 | 0.023 | 0.027 | 0.023 |
| plugin | 0.024 | 0.024 | 0.024 | 0.023 |
| typing | 0.021 | 0.021 | 0.021 | 0.021 |
| resolver_setup | 0.009 | 0.009 | 0.009 | 0.009 |
| enum | 0.002 | 0.002 | 0.129 | 0.002 |
| project | 0.002 | 0.002 | 0.002 | 0.003 |
| refs | 0.002 | 0.001 | 0.002 | 0.002 |
| specialize | 0.001 | 0.001 | 0.001 | 0.001 |
| module_plugin | 0.001 | 0.001 | 0.001 | 0.001 |
| constraints | 0.001 | 0.001 | 0.001 | 0.001 |
| composites | 0.001 | 0.001 | 0.001 | 0.001 |
| always_copy | 0.000 | 0.000 | 0.000 | 0.000 |
| policy_lex | 0.000 | 0.000 | 0.000 | 0.000 |
| policy_parse | 0.000 | 0.000 | 0.000 | 0.000 |

### Interpretation

The checker consumed 74–79% of instrumented frontend time on edits,
measured as the ratio of medians. Imports took about 10 ms, syntax
expansion about 1 ms and type preparation about 1.2 ms. Extent handling
dominates type preparation. Repeats and both edit directions preserve the
ordering. Across all eight source/mode pairs the difference between
control and probe medians was at most 1.11% in magnitude. Sub-millisecond
differences deserve a separate experiment before any optimization claim.

The checker made one revision pass per invocation. It constructed exactly
two contexts per typed top-level item on these inputs, one during checking
and one during operator elaboration. The count alone does not establish a
universal two-context rule. The largest exclusive span was definition
statement inference, which includes proof work. Context construction
excluding state initialization took 8.0–9.4 ms. State initialization
cost a further 1.9–6.9 ms. Those costs affect both passes.
[The casting graph constructor](../../src/casting/graph.rs) seeds protocol
lanes, defaults and target resolvers on each construction. Both checker
uses found in this revision read the graph with the current universe.
The sample profile gives independent evidence of graph setup inside
the checker. Do not sum sample counts with wall-clock timings.

All 32 short-run rows reconciled with the built-in report within 0.1 ms
after including project work and excluding residual. The largest gap
between summed probe time and the independent frontend clock was below
0.014 ms across 768 retained probe rows. Each retained process emitted
eight complete snapshot records and 192 timing rows. The paired control
and probe runs produced identical SHA-256 digests of the eight checked HIR
debug representations. This is a same-revision differential, with no
assumption of stable serialization across compiler versions.

### Casting graph counterfactual

The second paired experiment used the original uninstrumented control
and a release build with only the checker graph field changed to a
reference to a process-wide LazyLock seed. No timing hooks remained in
either compiler. The experiment changes construction, destruction and
context size together. It cannot attribute all the gain to a single
allocation. Each block gives the reduction for one independent A/B/B/A
sequence. Use the paired control in this table because machine load
changed during the investigation.

| Source | Mode | Control ms | Shared ms | Reduction | Block 1 | Block 2 |
|---|---|---:|---:|---:|---:|---:|
| arena_bump | edit | 58.78 | 46.955 | 20.1% | 21.9% | 18.6% |
| arena_bump | hit | 59.094 | 46.835 | 20.7% | 22.1% | 20.1% |
| linked_list | edit | 55.659 | 44.139 | 20.7% | 21.7% | 19.7% |
| linked_list | hit | 54.898 | 44.428 | 19.1% | 20.1% | 18.4% |
| spsc_ring | edit | 59.093 | 46.358 | 21.6% | 17.8% | 23.3% |
| spsc_ring | hit | 59.196 | 46.528 | 21.4% | 19.4% | 23.5% |
| recommender | edit | 73.765 | 58.491 | 20.7% | 20.0% | 21.4% |
| recommender | hit | 73.521 | 58.141 | 20.9% | 19.2% | 20.2% |

All sixteen retained processes across both experiments produced the same
snapshot digest
`2fc2c0718d98d9a1a604c31343780d8375498a120ae910eda451b17bf63156c1`.
The four edited frontend medians improved by 20.1–21.6%. Both blocks
improved on every input. This measures a warm frontend on four programs
sharing substantial standard library code. It gives no direct estimate for
a cold CLI, a full native build, a program without the standard library,
diagnostic paths, device behavior or execution time.

### Next implementation and acceptance criteria

1. Preserve the owned public CastingGraph field. The experimental reference
   would remove callers' ability to register local overrides. A third
   DeepSeek Flash review suggested lazy initialization per graph. Compare
   that with sharing immutable seed tables internally and detaching them on
   mutation. Prefer the latter if many contexts actually query the graph.
   Keep current type universes, user registrations, target-dependent facts
   and proof results separate. Audit all graph writers and clone paths.
2. First prove mutation isolation. Register conflicting defaults or variant
   edges in separate graphs and check both lookup orders, clones, parallel
   contexts, failed revisions and subsequent fresh contexts. Force a leaked
   override to demonstrate that the test fails. Check cast paths, rejected
   casts, widths and diagnostics as well as successful typed HIR.
3. Repeat the paired experiment with the production representation, plus
   cold process and no-stdlib controls. Require consistent gains, full
   compiler checks, matching emitted IR and runtime qualification before
   accepting the implementation. Preserve the graph as the sole authority
   for cast semantics.
4. Then profile state seeding and call proof preparation separately.
   Preserve trigger immutability, local shadowing, active path facts and
   revision invalidation. Do not cache proof verdicts by expression alone.
   Keep HIR replay opt-in. Import projection is a separate opportunity
   after context setup. Avoid expanding the scope to a backend rewrite.

### 19:23 CET · Outcome

The profiling task is complete. Only this record and the roadmap change.
The experimental compiler is disposable. The public API and runtime
remain unchanged. The retained evidence includes the failed row-count
check and the serial rerun. Final repository checks cover the staged
diff and offline links, plus reaggregation of the measured rows.

- 2026-12-30T19:23:45+01:00 — Measured four edit streams and recorded graph experiment and production acceptance criteria.
