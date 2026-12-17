---
schema: "codex-work-plan/v1"
created_at: "2026-12-17T07:49:03+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "da588240c24c5e3e4933b0130dea14fcc5b65004"
supersedes: []
superseded_by: []
related: []
---

# explain-thread-placement

## Purpose

Expose the authoritative worker gate verdict to Briev authors for #282.

## Approach and alternatives

Report effective workers, guard expressions, sampling mode and existing gate reasons from the same analysis build already uses. Keep validation and normal diagnostics unchanged. Compose with the accelerator flag when both slices land.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Exercise an accepted ordered publication fixture and a rejected premature publication fixture. Compare stdout and exit status with and without the report. Run focused, quick, conformance, build and the full gate before pushing changes to the shared analysis.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-17T07:49:03+01:00 — Plan created before implementation.

- 2026-12-17T07:51:28+01:00 — DeepSeek Flash reviewed report placement. Accepted reports use the last analysis after late plugin validation. Rejected reports show worker placement and leave the original conflict diagnostic intact. Baseline CLI rejects the flag. Evidence under /tmp/briev-thread-explain/.

- 2026-12-17T08:04:25+01:00 — Both modes passed the initial focused CLI checks. Integrate with accelerator reporting on 48f7fc050. Re-run focused CLI checks, quick, complementary conformance, cargo build, Praetor and full for the shared analysis change. Keep logs in /tmp/briev-explain-integration/.

- 2026-12-17T10:14:00+01:00 — Merged with the reclamation report and accelerator reporting. Final combined verification passed quick gate, complementary conformance (1 test, 4,281 skipped), 30 focused CLI/report tests, cargo build, and the full workspace gate (5,074 passed, 21 skipped). Praetor tests passed; source warnings matched baseline. Implementation commit 12f7fcdc5.
