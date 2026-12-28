---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T14:10:58+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "3a21d11fd0c45b6b60ac1f81e33a3bd737371d6b"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-28-131803-graphics-helper-imports.md"]
---

# graphics-diagnostics

## Purpose

Stage 3 on 3a21d11fd. Report the first incompatible operation, execution target and lexical call path through imported helpers.

## Approach and alternatives

Use evaluator stack and actual stage profile. Retain origin for deferred live WebGL errors. Avoid parsing rendered errors or changing successful output. Update guide and ledger.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Reject if an alias hides a callee, a dead operation fails a valid draw or a caller is blamed for nested failure. Check CLI, graphics and native/browser fixtures, conformance, project gates, evidence under /scratch/briev-builds/shared-math/diag.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-28T14:10:58+01:00 — Plan created before implementation.

- 2026-12-28T14:29:20+01:00 — Graphics check, explain and WebGL builds now name the profile and trace helper aliases and origins. DeepSeek Flash suggested alias/isolation and profile cases. Reproduced Sqrt# failure before and after. 24 graphics tests, conformance, native and WASM spatial checks, IR determinism, directory Praetor and links passed. Successful plan and seven SwiftShader results matched Stage 2. Final gate evidence under /scratch/briev-builds/shared-math/diag/evidence. No hardware run.
