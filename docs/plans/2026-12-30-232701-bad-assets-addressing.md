---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T23:27:01+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "1109cb71a8a2e47f27fd5105da42a1584a2438ed"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-230610-bad-structured-memory.md"]
---

# bad-assets-addressing

## Purpose

Extend DATA-01 at 1109cb71a with source-relative binary embedding and target-specific effective addressing.

## Approach and alternatives

Snapshot regular files beneath the source directory once per selection. Record byte lengths and content hashes in call reports. Use private script ISA forms for fused addresses with explicit portable fallback and bounded spill inputs.

- Avoid incbin paths and ambient cwd reads. Preserve strict ISA contracts. Prefer safe two-source address formation over three-input stores when the allocator cannot guarantee independent reloads.

## Scope and documentation

Linux scripts, CLI and call ledger, ISA lowering, example asset, tests, SPEC, architecture, Learn, roadmap and grammar. Reuse existing compiler target and local preview for follow-up. Private stage16 logs.

## Verification

- Disprove with wrong bytes, stale same-size replacement, path escapes, illegal offsets, spill aliasing, or divergent indexed results. Run native and QEMU, quick, allocator, conformance, integration, Clippy, Praetor delta, IR, matrix, grammar, wasm browser, site, links and secrets.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-30T23:27:01+01:00 — Plan created before implementation.

- 2026-12-30T23:33:36+01:00 — Implemented per-path snapshot and sorted call-ledger manifest with numeric directives after selection. Added script-only offset and indexed load forms, shift fallback and two-source stores. Initial native and QEMU checks passed including 256 byte values, offsets and 32 live values. Grammar passed and Praetor matched baseline. Final gate evidence retained privately in stage16.
