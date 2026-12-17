---
schema: "codex-work-plan/v1"
created_at: "2026-12-17T08:22:27+01:00"
timezone: "Europe/Amsterdam"
status: "done"
baseline_commit: "48f7fc050562d30c190597c8aef1df2a130d7411"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-154448-ordered-worker-phase-publication.md"]
---

# document-ordered-worker-phase-migration

## Purpose

Document the native migration demonstrated by the q15–q18 downstream workloads for #270.

## Approach and alternatives

Add a recipe alongside the existing native worker rules. Document worker-specific completion guards, a separate publisher and phase-exclusive initialization. Keep the existing ordered native sampling model and reject inline phase writes where coactive peer bodies still depend on that phase.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Add a native worker recipe and link the existing repeated-epoch fixture. Document how the frontend proves that a publisher cannot fire in the same sample as a worker whose result it consumes. Keep phase numbering and worker completion private to the application. No compiler or language semantics change.

## Verification

- Require the original q15 rejection, all four migrated LLVM builds, native output parity where available, and verification of relative documentation links. Keep model logs in /tmp/briev-explain-integration.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-17T08:22:27+01:00 — Plan created before implementation.

- 2026-12-17T08:23:13+01:00 — The original q15 was refused because worker 0 writes the phase while peer guards read it. All four scratch migrations passed the worker gate and emitted LLVM. q15, q16, and q17 also built native binaries and matched their existing output goldens byte for byte. q18 additionally requires phase-exclusive setup and exposed a debug HIR/AST region-analysis disagreement in native build. Release runtime qualification is pending. No downstream files were edited.
- 2026-12-17T20:05:35+01:00 — Release qualification completed in the real `briev-infer` checkout at `daa3b3a`: all four q15–q18 programs passed `brievc check --validate`, linked, and reproduced their goldens byte-for-byte on native execution; the pre-migration q15 control remains rejected. The sanctioned completion-guard publication recipe is documented in `docs/architecture/concurrency-and-modifiers.md`. No language syntax was added.
