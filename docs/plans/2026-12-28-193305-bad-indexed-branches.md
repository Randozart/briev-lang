---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T19:33:05+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "96bec2593d3f2882cc45303d9a1c80b39bf2335b"
supersedes: []
superseded_by: []
related: ["2026-12-28-182310-bad-equality-branches.md"]
---

# bad-indexed-branches

## Purpose

BAD-005 indexed bit branches and Workbench zero and bit blocks

## Approach and alternatives

Validate a constant index before emission. Use native bit tests or a live-safe temporary. Add explicit control kinds, stable targets and width-aware traces to Developer.

- An index rather than a mask keeps the source portable. Never wrap. A changed input, wrong successor or overwritten live value falsifies this design.

## Scope and documentation

Briev registry, proofs, std, SPEC and ledger. AssemBLOCK instruction model, execution, persistence, picker and emission. Chapter 15 follows separately.

## Verification

- Exercise both successors, high bits, invalid widths, scratch pressure, save and reload, assembly, QEMU, compiler gates, make test recipes and deployed browser checks.

## Results and evidence

Evidence in private bits directory. Run IR, toolchain, conformance, quick and full compiler gates, browser and native tests before promotion.

## Change history

- 2026-12-28T19:33:05+01:00 — Plan created before implementation.
- 2026-12-28T19:42:35+01:00 — Added indexed tests, target constraints, scratch handling, friendly aliases, branch analysis and documentation. Focused backend suite passed 275 tests. Final checks in private bits include cargo build, nextest conformance, integration, Praetor baseline comparison, scripts/gate.sh quick and full, ledger regeneration, determinism and toolchain matrix. CPU probes execute each bit with both successors. Thumb and PTX checks assemble only.
