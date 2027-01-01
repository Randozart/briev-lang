---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T16:15:31+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "dfb933158815f69cd205ca4e6950d05481bf1423"
supersedes: []
superseded_by: []
related: ["2026-12-30-100347-bad-v2-implementation.md"]
---

# playground-and-bad-placement

## Purpose

Restore a same-revision Learn playground and implement the first CORE-04 placement slice for straight-line scalar scripts.

## Approach and alternatives

Use conventional module paths and a minimal shared checked HIR graph. Keep the zero-import gate. Resolve pins to existing physical bindings, reserve their locations against allocation, and transfer through fresh values on release and calls. Conservative reservation may increase pressure. Avoid silently allocating over a pinned location.

Avoid a second interpreter or maintaining an older kernel binary. Keep native analyses outside the browser graph.

## Scope and documentation

Compiler lib, browser module lists, script frontend and BAD allocation boundary, SPEC, Learn and playground documentation. Control-flow joins and scoped placement require a later CFG slice.

## Verification

- Baseline dfb933158 has 43 Wasm build errors. Require locked release kernel, wasm gate with disproofs, browser, website tests, BAD native and cross CPU results, negative and assembly inspection, quick and complementary nextest, build, Praetor delta, IR determinism, links and secrets. Any wrong full-width result, changed ABI or added kernel import rejects this design.

## Results and evidence

Private evidence under bad2.l5TbQ2 stage6. Run scripts/gate.sh quick, complementary conformance_sweep, kernel_wasm_gate.py --disproof and real playground browser checks.

## Change history

- 2026-12-30T16:15:31+01:00 — Plan created before implementation.

- 2026-12-30T16:22:50+01:00 — Moved browser module roots alongside shared analysis and HIR, retaining checked body projection and excluding native loop facts and reporting. Early worker checks passed. Direct physical entry pins reserve the destination throughout allocation and use fresh call-crossing temporaries. Validate the paired site with BRIEV_ROOT set directly to this checkout. DeepSeek Flash suggested alias, pressure and reordering cases. Native register exceptions cover registry-mapped full-width scalar aliases. No scoped pins, joins or widened register pool in this slice.
