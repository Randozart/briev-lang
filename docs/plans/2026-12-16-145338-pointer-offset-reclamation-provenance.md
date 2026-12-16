---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T14:53:38+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "89c16d3b09da2fadbed95f4baf84a135e69561d1"
supersedes: []
superseded_by: []
related: []
---

# pointer-offset-reclamation-provenance

## Purpose

Correct #277 allocation accounting for derived addresses in both reclamation walks.

## Approach and alternatives

Reuse the existing StringData# provenance rule for PtrAdd# and PtrSub#. An offset carries its base allocation identity, including in the integer-address form. An effect schema for all intrinsics would be broader than this fix. Keep real allocator ownership, and compare the linked leaf benchmark with the unmodified compiler before treating the correction as a performance result.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Baseline 89c16d3b0, prior linked experiment /tmp/briev-data-c.ToOl1l. A frame on a pure leaf, loss of a real allocation, or a mismatch in runtime output falsifies the change. Verify AST/HIR plan parity, escaping offsets, build, quick, conformance, IR pins, determinism and full shared-analysis gate. Record evidence under /tmp/briev-followups-89c16d3b0.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T14:53:38+01:00 — Plan created before implementation.

- 2026-12-16T14:57:54+01:00 — Integration review found that plain Copy would also pass numeric constants through pointer arithmetic and let an interior result qualify for the exact-address runtime transfer. Use a distinct constraint to preserve allocation reachability and mark potential interior bases. Conservatively refuse automatic transfer when a returned allocation has a derived address. Cover the operand and transfer cases in AST/HIR parity.
