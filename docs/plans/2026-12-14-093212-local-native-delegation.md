---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T09:32:12+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "07ad74167c5c2b9c3eed98b469a58958d90efd3c"
supersedes: []
superseded_by: []
related: []
---

# local-native-delegation

## Purpose

Delegate Briev stability work to non-GPT inference with reviewable evidence.

## Approach and alternatives

Start at 07ad74167 with #243 and the native failures. Pin local Kintsugi via the Officina endpoint and review proposals before applying them. Update affected docs and preserve rationale.

- An interactive agent with unrestricted shell access would make concurrent changes hard to audit.

## Scope and documentation

Local agent skill, current issues and PR triage, focused fixes with separate verification. Preserve other work and compiler contracts.

## Verification

- Check returned model and response, reproduce reported defects, verify documentation links and diff, require quick, conformance, build and applicable Praetor and targeted tests for code.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-14T09:32:12+01:00 — Plan created before implementation.
- 2026-12-14T11:06:03+01:00 — Clean quick passed after #243; conformance failed on option.unwrap and duplicate syscall constants. Test making the now-functional memory capability explicit like fs in both preludes; renaming exports would break callers and not prevent self-import. Preserve comments, update plugin docs and BUGS. Reject if either standalone check still fails, explicit memory import breaks, or gates regress.
- 2026-12-14T11:47:00+01:00 — Both standalone checks, memory module and explicit file_size consumer now pass. Keep the existing sweep intact. Run quick, conformance, build and script tests in the isolated checkout; logs in /tmp/briev-agents.Kg3DJb (final-*). Validate scripts and plugins with Praetor.
- 2026-12-14T11:59:00+01:00 — Sweep passed; all 21 IR pins still include implicit Mapping. Regenerate in isolation, inspect changes for unrelated drift before adoption and rerun without update mode.
