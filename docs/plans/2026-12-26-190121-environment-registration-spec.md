---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T19:01:21+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "65d8d6198b0b783d52cba388e8123325114ae77e"
supersedes: []
superseded_by: []
related: []
---

# environment-registration-spec

## Purpose

Record approved environment registration and verify coverage of the full transparency agreement.

## Approach and alternatives

Define staged env and Data Briev registry semantics, reconcile foreign linkage and teaching material, preserve compiler status.

- Extend the existing registry conventions. Keep implementation gaps explicit instead of changing the parser or treating illustrative provider paths as installed.

## Scope and documentation

Update SPEC, reference guides, contributor guidance and architecture notes. Preserve dated history, parser comments and tests. Related [transparency record](2026-12-26-183146-semantic-transparency-docs.md).

## Verification

- Review decision coverage, links, compiler probes, SPEC fixture, quick gate, conformance and build.

## Results and evidence

Baseline 65d8d6198 still parses #System. Evidence location outside the repository is the local cache directory briev-env-190121.

## Change history

- 2026-12-26T19:01:21+01:00 — Plan created before implementation.

- 2026-12-26T19:05:06+01:00 — Updated SPEC §§2, 4, 6, 7, 10, 12, 14, 17–19, 22 and 23 with the staged agreements and repaired ten broken section markers. Reviewed 66 coverage terms across 12 sections. Debug getpid probe accepted from #System and rejected env os: System at the declaration. No runtime support claimed. Offline links passed. Gate, build and conformance logs are kept in the evidence directory above.
