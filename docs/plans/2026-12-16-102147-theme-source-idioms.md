---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T10:21:47+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "daa3fc1700668f57f5bce251b4912a500b0928b2"
supersedes: []
superseded_by: []
related: []
---

# theme-source-idioms

## Purpose

Make theme selection reachable in the header and show current page and example sources with idiomatic updates

## Approach and alternatives

Prefer toolchain-tested compound updates in canonical examples. Preserve explicit teaching material and unrelated work. Keep downloads faithful to build inputs and distinguish built HTML from RBV.

Keep the long form in the teaching comparison and historical records. A global rewrite would also change top-level scripts where compound assignment is rejected.

## Scope and documentation

Ten compiler examples, seven Learn chapters, site template, shared theme script, gallery copy, generator and source tests. No compiler grammar or deployment changes.

## Verification

- Compile changed listings, compare emitted results, check reader and gallery source fidelity, header theme and mobile behavior.

## Results and evidence

2026-12-16T10:26:19+01:00 — Checked 31 native lesson outputs, four SPIR-V comparisons, register MLIR and browser behavior. Final checks in ~/.cache/briev-idioms include quick, conformance, cargo build, IR determinism, Praetor, npm run build, npm test and Chromium.

## Change history

- 2026-12-16T10:21:47+01:00 — Plan created before implementation.

2026-12-16T10:22:12+01:00 — Scope: ten published examples including silicon fixture and the lessons which use these operations. Preserve concurrent compiler and functions companion edits. Before/after copies compiled, GPU SPIR-V outputs identical. Check exact native outputs, fixture, quick gate, conformance, build, IR determinism and links.
