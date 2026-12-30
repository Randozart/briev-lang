---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T23:06:10+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "4b286c9d8abeb46eda68fb38a4b3a41c2380411b"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-223129-bad-script-data.md"]
---

# bad-structured-memory

## Purpose

Extend DATA-01 at clean 4b286c9d8 with natural integer records, offsets and indexed script memory.

## Approach and alternatives

Share immutable layouts between scripts and helpers. Lower to existing addr, arithmetic and width-specific memory operations. Check static bounds and width, require explicit dynamic guards. Keep strict modules separate.

- Packed foreign layouts, native address fusion and file embedding require separate ABI or dependency contracts. Avoid silently assuming a wire format or dynamic checks.

## Scope and documentation

Linux scripts, example, SPEC BAD-007, grammar, Learn, architecture and roadmap. Reuse existing compiler target and local site preview for continuing work. Private stage15 evidence.

## Verification

- Reject bad layouts, static index escapes, const writes and width mismatches. Compare record bytes including padding and computed addresses on three CPUs. Run quick, conformance, allocator, integration, Clippy, Praetor delta, IR, matrix, grammar, browser kernel, site, links and secrets.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-30T23:06:10+01:00 — Plan created before implementation.

- 2026-12-30T23:11:41+01:00 — Natural scalar records, object and type metadata, typed access and scaled raw addresses implemented. Initial byte-exact CALL and INLINE probes passed on three CPUs. Use staged inputs and retain private stage15 gate logs and reusable builds for continuing work.
