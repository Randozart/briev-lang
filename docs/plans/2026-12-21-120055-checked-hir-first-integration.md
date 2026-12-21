---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T12:00:55+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "9a8c2e171e31c3481bbfeda0f17a8d0880b128eb"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-21-114610-checked-optimization-workstreams.md"]
---

# checked-hir-first-integration

## Purpose

Integrate the first evidence and checked-HIR slices at 9a8c2e171. Begin independent measurement work for memory, GPU, cache and interpreter without optimizing yet.

## Approach and alternatives

Review DeepSeek proposals, pin failing cases before production changes, compare lowering and annotation, test actual native and wasm results. Preserve verification after later rewrites.

- Raw counts cannot establish proof coverage. Avoid extending validation by silently skipping unknown sources or reusing stale HIR.

## Scope and documentation

HIR typing, body verification entry, tests and architectural contracts. Preserve comments, public APIs and format changes. No ABI or strategy changes.

## Verification

- Focused controls and negative mutations, build, quick, complementary conformance, Praetor against baseline and applicable target checks. Evidence in /tmp/briev-stage.SWp7PTy4. Full before push. Separate performance records before optimizations.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-21T12:00:55+01:00 — Plan created before implementation.

### 2026-12-21 · First integration results

- Across 275 isolated files the same 761 casts were counted before and
  after annotation. Raw lowering knew 115 sources. The previous annotator
  knew 647 and resolved 634 paths. The current one knows 660 and resolves
  647. The 101 missing sources and 13 known sources without paths need
  classification on fully expanded inputs. These are not emission counts.
  Skipping annotation in an isolated copy failed with zero routes.
- Body verification now requires checked lowering of the current inputs.
  Injecting an unexpanded plugin fails before proving. The prover still
  uses the AST. Revision identity, lexical binding IDs and consumption
  counts remain open. Removing the reachable leaf in a test copy failed
  the independent liveness check even with its caller retained.
- The unsigned upper-bound replay exposed sign extension of 4294967295.
  Native exit 81 became 91. IR for both emitter settings now zero-extends
  the source for explicit and implicit initializers. Keep #332 open for
  the original browser workload. Nested projections and decimal arithmetic
  exercise widths only. No public float formatting ABI has changed.
- Measurement controls cover importer flags, reordered named products and
  unrelated versus shared host reads. Existing collection and reclamation
  suites supply receiver and allocation controls. No cached answers, slot
  reuse or transfer policies were enabled.

### 2026-12-21 · Provisional measurements

Three repeated debug LLVM builds of the same unsigned fixture with
`BRIEV_PHASE_TIMINGS=1` produced identical IR hashes. Frontend time was
481–651 ms, including 138–161 ms resolving imports and 265–384 ms typing.
Checked HIR took 36–40 ms. Code generation took 1.40–2.02 s. These runs
shared the machine with tests. Repeat under controlled load on larger
programs before attributing cost to a particular pass.

A temporary release-library probe ran five rounds of 100,000 evaluations
per case, reversing product size order each round and checking each value
first. Median nanoseconds per field expression were 163 first and 166 last
for two fields, 710 first and 812 last for 32 fields. This measures the
whole expression including receiver evaluation. Profile copying separately
before introducing a lookup cache. No speedup is claimed.

Next measure allocation traffic with escaping and overlapping lifetimes,
record per-buffer transfer bytes on hardware and compare invalidations
against clean builds. Any optimization requires its own controlled baseline.

### 2026-12-21 · Verification

The first quick run detected eight new Bool annotations in the guards
and defer snapshots. Reviewed each change and reran all five snapshot
tests without update mode. The repeated quick gate and separate
conformance sweep passed, as did 61 focused integrations, 19 plugin tests
and four targeted library controls. Build warning counts stayed unchanged.
Praetor passed on tests and still reports 2,149 source diagnostics, with
no added findings. Offline documentation checks passed after repairing
one relative plan link. Full workspace qualification remains due before
pushing shared analysis. No Kani or physical GPU qualification was run.
