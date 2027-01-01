---
schema: "codex-work-plan/v1"
created_at: "2027-01-01T03:06:47+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "c5fe21719728245cc51c3ba267e98869fc98eb8e"
supersedes: []
superseded_by: []
related: ["docs/architecture/ir-layers-and-naming.md"]
---

# bird-lowering-dialect

## Purpose

Record BIRD (Briev Intermediate Representation Dialect) as a proposed typed low-level dialect between HIR and LLVM or portable assembly at c5fe21719.

## Approach and alternatives

Preserve the November naming decision as history. Contrast a serialized HIR with a separately verified lowering dialect, specify proof boundaries, staged adoption, rejection criteria and AssemBLOCK inspection.

- Compare direct HIR-to-BAD lowering with a shared dialect. Retire the extra layer if it duplicates semantics without a measurable benefit.

## Scope and documentation

Link the [BIRD proposal](../architecture/bird.md) from the naming record and roadmap C1–C5. Preserve existing HIR, BEAST, distribution, compiler and CLI contracts.

## Verification

- Check current HIR and backend entry points, roadmap coverage and links, Git diff, changed-document evidence and remote revision. No executable behavior changes.

## Results and evidence

The proposal records design criteria only. The first offline link check found 191 valid references, one exclusion and zero errors. No compiler behavior changed.

## Change history

- 2027-01-01T03:06:47+01:00 — Plan created before implementation.

- 2027-01-01T03:07:53+01:00 — Recorded the proposal, historical name reservation, checked arithmetic counterexample and staged adoption gates. Verify the four Markdown files with git diff --check and offline Lychee, then confirm the remote commit. Evidence under bad-integrate35/bird.
