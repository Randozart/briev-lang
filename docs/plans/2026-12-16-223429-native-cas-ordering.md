---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T22:34:29+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "1819c0170dc85e928aa0dbc79e91f076f4d60a53"
supersedes: []
superseded_by: []
related: []
---

# native-cas-ordering

## Purpose

Fix #276 ordering for address-based compare-and-swap and support the documented explicit seq marker in atomic call arguments.

## Approach and alternatives

Use the intrinsic signature registry to identify ordering argument positions and a shared CAS ordering check for frontend validation and LLVM lowering. A lone success ordering derives its strongest legal failure order. Keep explicit invalid pairs rejected with an actionable diagnostic. Leave device and native element capability gates in place.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Use the existing malformed LLVM reproducers for release and bartered at the baseline, and the explicit seq parse failure. Verify matched and missed native CAS and IR in both emitters, an explicit legal pair, illegal pairs and reserved seq outside atomic calls. Run quick, conformance, build, changed-directory Praetor and the full gate before pushing shared frontend changes.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T22:34:29+01:00 — Plan created before implementation.

- 2026-12-16T22:40:07+01:00 — Implementation uses contextual seq only in recognized ordering positions. The frontend checks explicit CAS pairs against the strongest available failure read order. The shared LLVM mapping covers pointer and element CAS, while the existing native element and device capability checks stay in force. Focused test records stdout, LLVM orderings and frontend rejection. The initial DeepSeek retry hit its reply limit and returned no review. Evidence is under /tmp/briev-atomic-276/.
