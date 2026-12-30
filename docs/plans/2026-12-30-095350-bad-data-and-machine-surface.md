---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T09:53:50+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "7a2988a6945071e9e28173586fcf7179c846ce52"
supersedes: []
superseded_by: []
related: []
---

# bad-data-and-machine-surface

## Purpose

Extend the progressive specialization draft with the assembly data model and surrounding programmer requirements.

## Approach and alternatives

Keep one proposal with worked data examples, layer ownership, target-specific constraints and open decisions. Defer normative changes and avoid inventing portable cache guarantees.


## Scope and documentation

Extend [the draft](../architecture/bad-progressive-specialization.md) from [the original plan](2026-12-30-094335-bad-progressive-specialization.md). No compiler changes. The existing index includes unrelated staged work. Scope every check and commit to the two documentation files.

## Verification

- Review emitted byte examples against independent encoding calculations, compare existing data behavior to backend tests, check staged diff and offline links.

## Results and evidence

Evidence in /tmp/bad-data-095350. Check with Python codecs, git diff --check and Lychee offline with fragments.

## Change history

- 2026-12-30T09:53:50+01:00 — Plan created before implementation.

- 2026-12-30T09:55:04+01:00 — Reviewed data_block_infers_sections and data_block_explicit_section_wins. Independent codec and struct calculations agree with the examples. Proposed syntax remains uncompiled.
