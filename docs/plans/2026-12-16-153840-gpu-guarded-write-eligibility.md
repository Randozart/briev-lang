---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T15:38:40+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "b5ce7a663fb3a6a1b1a5921b041e0b4da20363d6"
supersedes: []
superseded_by: []
related: []
---

# gpu-guarded-write-eligibility

## Purpose

Reproduce #272 and define the GPU write-disjointness proof and rejection diagnostic.

## Approach and alternatives

Resolve immutable body locals at each use and derive a restriction on active work-item IDs from enclosing guards. Prove nonzero injective stride over that restricted domain before permitting a store. Route a rejected counted kernel through the existing GPU eligibility diagnostic so the indexed write is identified.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- On b5ce7a663 the guarded and unguarded SPIR-V repros both misclassify the first local as a host statement. A direct y[i] control emits SPIR-V and a runner. Pin these outcomes, then require guarded y[i >> 5] to compile, unguarded y[i >> 5] and y[i - i] to reject, AST/HIR parity, SPIR-V validation, and available on-device output checks.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T15:38:40+01:00 — Plan created before implementation.

### 2026-12-16T15:38:40+01:00 — Reproducer and scope

DeepSeek 4.1 Flash derived that the guard `(i & 31) == 0` restricts
nonnegative work-item IDs to `32k`, where `i >> 5` is exactly `k`.
Without the guard, IDs 0 and 1 already collide. The AST/HIR test also needs
literal-zero, cancelling, and arithmetic-width controls: syntactic affine
dependence alone does not establish injectivity.

Local CLI probes produced identical host-runner errors for both guarded
and unguarded stores. A control writing `y[i]` emitted SPIR-V and a runner.
The logs and three source probes are in
`/tmp/briev-followups-89c16d3b0/272/`.

Start with diagnostic routing in the GPU runner once the kernel analyzer
has rejected an intended GPU body. Then teach `src/hir/accel.rs` to prove
write ownership from dominating assignments and guards, with AST parity
where the opt-out still consumes AST analysis. Merely substituting the
local into the old linear test would reject the guarded divide case and
would still license cancelling coefficients. Explain guarded ownership
proofs and their diagnostics in the accelerator architecture docs when
the behavior lands.
