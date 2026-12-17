---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T23:06:33+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "db56fa4bd43c0d4fd0900c259e7af47155596e2b"
supersedes: []
superseded_by: []
related: []
---

# rbv-imported-binding-diagnostics

## Purpose

Complete the source attribution control for #288.

## Approach and alternatives

Carry the resolved module source with the existing RenderBlock span through import selection and later transforms. Format fragment validation errors at the render declaration and preserve the offending directive reference. Avoid indexing late items by the resolver position table.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Two independent pages import the same component, verify bundled and split browser evidence from cf493650c, then reproduce a missing shared slot and require the shared filename, render line and reference. Verify the root-file variant as a control, then run quick, conformance, build and Praetor.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T23:06:33+01:00 — Plan created before implementation.

- 2026-12-16T23:09:05+01:00 — DeepSeek Flash reviewed the provenance walk and suggested a re-export negative control. The baseline reports page.rbv for the invalid counter.rbv binding through facade.rbv. Tests now check direct import, re-export, and root declarations. The resolver asserts item/origin alignment and the render node carries its original module path and span. Logs are under /tmp/briev-rbv-288/.
