---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T11:47:53+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "599f052a7e6d5e557cc3d33448bebaa5d8c5855e"
supersedes: []
superseded_by: []
related: []
---

# merge-targ-publish

## Purpose

Merge b82145b07 into Briev main 599f052a7 and publish AssemBLOCK 96f796f over 66c5ca5.

## Approach and alternatives

Preserve unstaged records and planning work. Merge locally and publish the tested bundled page with a sibling backup.

- Avoid rebuilding in production or modifying the shared proxy.

## Scope and documentation

Briev main, AssemBLOCK static release and private handoff.

## Verification

- Check ancestry, authored rows, compiler and browser tests, hashes, Coolify mount and health, TLS, redirects and exclusions. Logs in /tmp/ab-run/release.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-21T11:47:53+01:00 — Plan created before implementation.
