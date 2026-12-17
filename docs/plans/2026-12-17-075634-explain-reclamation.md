---
schema: "codex-work-plan/v1"
created_at: "2026-12-17T07:56:34+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "da588240c24c5e3e4933b0130dea14fcc5b65004"
supersedes: []
superseded_by: []
related: []
---

# explain-reclamation

## Purpose

Complete the reclamation reporting mode for GitHub #282.

## Approach and alternatives

Render the final frontend plan, including recorded reasons and conditional iteration eligibility. Do not infer native emission from a candidate. Reuse the selected HIR or compatibility analysis without a second analysis pass.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Wire the build flag through CLI options and report from the same AnalysisResults used for emission. Document the frontend-versus-emission boundary in keyword-taxonomy.md. Keep the report opt-in on stderr. Reuse plan classifications and reasons in deterministic name order, without exposing graph node IDs. The old CLI rejects the flag and its debug plan independently records the interior-address escape for the focused fixture.

## Verification

- Compare exit status, stdout and generated IR with and without the report. Require a live source callable whose report contains a recorded reason. Run the required repository gates against the integrated tree.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-17T07:56:34+01:00 — Plan created before implementation.

- 2026-12-17T08:04:25+01:00 — Both modes passed the initial focused CLI checks. Integrate with accelerator reporting on 48f7fc050. Re-run focused CLI checks, quick, complementary conformance, cargo build, Praetor and full for the shared analysis change. Keep logs in /tmp/briev-explain-integration/.

- 2026-12-17T10:14:00+01:00 — Merged with thread placement and accelerator reporting. Focused reclamation test confirms identical stdout, exit status and LLVM output with and without the report. Final combined verification passed quick, conformance (1 test, 4,281 skipped), cargo build, Praetor tests and full workspace gate (5,074 passed, 21 skipped). Implementation commit 12f7fcdc5.
