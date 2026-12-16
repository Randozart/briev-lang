---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T17:10:33+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "c6334b6d3740101c7fdc7d63cfd91f5f57fa27a3"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-093816-open-issue-execution.md"]
---

# rbv-authored-head-integration

## Purpose

Deliver source-authored document metadata for #267 as the first RBV dependency.

## Approach and alternatives

Parse one inert head at RBV section discovery, retain typed title/meta/link values through preprocessing, and render with one shared escape path for split, bundle, and SSR. Preserve current output for pages without metadata. Diagnose disallowed tags, attributes, duplicates, and unsafe URLs in the referring source.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Build the same Unicode and entity-bearing lesson in split and bundled modes and inspect initial HTML. Verify canonical and icon policies, social metadata, duplicate and malformed inputs, and unchanged output on a plain page. Reuse existing escaped HTML primitives when available.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T17:10:33+01:00 — Plan created before implementation.

DeepSeek recommended the `RbvFile` parser as the authored-metadata
boundary. The existing document block extractor uses substring matching
and strips text entirely. The metadata extractor must distinguish
top-level markup from Briev strings, comments and embedded view markup,
and retain source line locations. Keep head values inert through
preprocessing. Cover entity decoding and context-specific escaping before
handing typed metadata to both renderers and SSR.
