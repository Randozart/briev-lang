---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T08:39:58+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "767124455136274ad627a789bfb64fdbc7f4e50e"
supersedes: []
superseded_by: []
related: []
---

# recursive-list-validation

## Purpose

Complete #338 before merging. Prevent nested mixed list elements from reaching incompatible native storage.

## Approach and alternatives

Integrate 5b1371559 with 767124455 locally. Validate nested literals against their actual element types before lowering. Compare successful native execution and rejection diagnostics.

- Avoid imposing a layout or relying on LLVM to reject wrong element types. Preserve contextual literals and ordinary collection operations.

## Scope and documentation

Typechecker, list fixtures, BUGS.md, architecture notes and roadmap. Preserve comments, inference contracts and unrelated edits.

## Verification

- Baseline disproof, positive and negative nested and flat tests, build, quick, complementary conformance, Praetor delta, links, IR and full gate before push.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T08:39:58+01:00 — Plan created before implementation.

- 2026-12-31T09:08:38+01:00 — At 5b1371559 integrated with 767124455, all six nested_list_* negative fixtures passed check. A mixed second row then failed IR verification with ptr used as i64. Each now fails with an inferred list element diagnostic. The checker compares the inferred constructor with the target before descending so unrelated generic collections retain their own construction rules. Four flat and nested native programs matched their golden output and passed optimized LLVM verification. The existing method rule still requires an exact argument type, so an untyped empty argument defaults to List<Int> while a nested empty row can take its surrounding element type. Quick passed 5141, conformance passed 1, full passed 6088 with 26 skipped. Release warning list unchanged. Praetor still reports the same 62 typechecker findings. Native execution and diagnostic fixtures provide the Briev evidence.
