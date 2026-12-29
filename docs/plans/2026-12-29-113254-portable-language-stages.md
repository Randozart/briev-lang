---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T11:32:54+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "1884fd927ccf5f9c28e73ca3193a155f83e10a5a"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-102422-checked-advisory-owner.md"]
---

# portable-language-stages

## Purpose

Make Source, Parsed, Resolved, Typed, Checked, Realized and Produced portable language guarantees before resuming HIR work.

## Approach and alternatives

Specify the portable milestones first. Keep legacy plugin hooks distinct. Implement portable stage scheduling and explicit capability diagnostics with no silent fallback to neighboring passes. Pin ordering, unsupported capabilities and failures.

- Renaming implementation passes would promise unavailable evidence and break existing plugins. Keep BEAST implementation snapshots separate.

## Scope and documentation

SPEC 18.3, roadmap, plugin architecture, tutorial, syntax grammar, parser and lifecycle, tests. Preserve historical hooks and old rationale. No layout or optimization changes.

## Verification

- Baseline red probes, plugin tests, docs and grammar checks, cargo build, Praetor directory deltas, quick, conformance and full. External logs ~/.cache/briev-stages.XT7PAltn.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-29T11:32:54+01:00 — Plan created before implementation.

## 2026-12-29 · Initial profile and controls

The first three lifecycle probes all failed at the baseline parser. The
first implementation then failed the publication control. A file in place
of an output directory caused a persistent write to fail after Produced
had announced success. Dispatch now follows publication. The focused run
passed 30 pipeline tests and five text evaluator tests before final cleanup.

Changing an internal representation or combining two passes must leave the
same visible sequence for the same requested output. A repeated marker, a
missed registration, an observer before its prerequisite or a changed
artifact falsifies the proposed separation. Build, check and test exercise
different stopping points. Keep the existing priority numbers and filtered
plugin IDs. Resolve ties in source order. The first implementation limits
late observers to literal diagnostics, so there is no mutable AST or
backend handle to preserve in the next HIR migration.

A review found that lockfile scanning duplicated the loader's stage list.
Both now use one list. The legacy Optimized callback also ran after the
output write, making its edits invisible. The emitted-module test checks the
actual file. Empty searches could loop forever and retained selections could
address obsolete byte ranges. Both now fail with a diagnostic in text blocks.

Final gate logs and source checksums are recorded outside the worktree in
the evidence directory above. Existing benchmark records and the fuzz
lockfile belong to a separate change.
