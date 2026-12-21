---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T14:13:56+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "bf7c699d6eb0c6576d9e6ad3b3bc3f116b3f199b"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-21-114610-checked-optimization-workstreams.md", "docs/plans/2026-12-21-134154-cast-origins-and-proof-sorts.md"]
---

# checked-bindings-and-optimization-controls

## Purpose

Start twelve parallel assignments from bf7c699d6. Resolve repeated HIR operand gaps and build independent controls before enabling optimizations. Baseline 926 unresolved, 7 missing across 168 builds.

## Approach and alternatives

DeepSeek Flash drafts for members, patterns, expressions, routes, proof signatures, liveness, value representation, collection guards, reuse, transfers, build dependencies and replay. Integrate independently verified increments. Preserve comment rationale, update backend contracts and bug ledger.

- Avoid name-based or default type guesses. Reject any stale binding, shadowed fact, divergent proof or changed observable.

## Scope and documentation

First batch targets checked HIR and regression controls. No syntax, layout, cache or optimization policy change. Defer performance changes to controlled full benchmark baselines.

## Verification

- Force failures on old behavior. Check 168 builds and IR, focused tests, quick, complementary conformance, build, Praetor delta and docs. Full before push.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-21T14:13:56+01:00 — Plan created before implementation.

### 2026-12-21 14:30 CET · First integration

Twelve parallel DeepSeek V4.1 Flash briefs plus verifier wiring and an
independent generic-cast review produced drafts. Integration narrowed the
suggested generic check to declared type parameters, rejected inferred
method names for indexing and removed a proposed signature bypass based
on parameter spelling. The source checker gives vector gathers a collection
result. HIR leaves those gathers unknown until it can share that rule.

Four tests failed against the original annotator. Two member probes and a
tuple lacked types. Both enum arms inherited Bool instead of Int and Float.
A fifth test failed after adding slot typing because K inherited a Data
route. The first corrected run passed all 23 targeted library controls.
The next run includes deliberately mismatched signatures, generic route
corruption, alternative bindings and a native/wasm replay with independent
weighted results in both emitter modes.

The [credited research](../architecture/optimization-prior-art.md) remains
the basis for the following checks and experiments.

| Area | Integrated control | Still required |
| --- | --- | --- |
| Rattle | Reactive root, transitive call and dead sibling | Independent production closure validation |
| Goose | Two state receivers and shared writer veto, local vs global initialization | Per-operation receiver proof, escape and allocation measurements |
| Vx | Multiple eligible kernels and no eligible kernel | Buffer version and transfer traces, device validation |
| Plush | Existing receiver evaluation probe retained | Separate copying from lookup and measure guarded slots |
| Build speed | Environment reads and identical-content symlink retargeting | Measure repeated dependency work before enabling reuse |

The width review keeps the three integer transitions separate from the
two Data conversions and two handle conversions. Preserve all seven until
target-width semantics and execution agree. The #332 replay still needs
the full address space in the consumer and both browser seeds. #289 still
needs site qualification. Neither issue is closed here.

Run cargo build, the repository quick gate, complementary conformance,
focused nextest selection, Praetor delta, offline links and the release
Tier 1 sweep. Compare all 168 LLVM hashes against the same inputs before
the change. Keep logs in the private work directory and the quick manifest
under target/gate-results. No benchmark or hardware speedup is claimed.
