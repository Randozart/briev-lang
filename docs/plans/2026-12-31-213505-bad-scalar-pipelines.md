---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T21:35:05+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "428aaff32ff85ad11db013a570e94a9655e4aede"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-31-211802-bad-pipelines-and-broadcasts.md"]
---

# bad-scalar-pipelines

## Purpose

Implement first two scalar pipeline milestones at 428aaff32 from §20.1.

## Approach and alternatives

Join leading |> continuations only within script statements preserving byte offsets. Parse one destination, seed, and pure ADD SUB MUL AND OR XOR stages through existing target-width rules. Use fresh virtual intermediates and one final write via ordinary instruction emission. Record stages in the call ledger. Default 64 bits, reject differing selected widths.

- Textual rewriting to destination updates would change old-value reads and pins. Keep core Briev and strict assembly unchanged. No array pipelines or guaranteed fusion.

## Scope and documentation

Linux .bad script parser and scalar emitter, ledger, regression tests, SPEC, architecture, Learn Briev, syntax highlighting, example and roadmap. Retain shared target and local preview for reuse. Private stage32 evidence.

## Verification

- Disprove via difference from explicit temporaries across native and QEMU, right-hand destination alias, wrap, invalid stages, labels, widths, target arms and control flow. Cargo build, integration including ignored, allocator, conformance, quick gate, IR, matrix, wasm, browser, local site, grammar, links, secrets, Clippy and Praetor comparison.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T21:35:05+01:00 — Plan created before implementation.

- 2026-12-31T21:39:43+01:00 — Implemented scalar pipelines with virtual stages, ordinary bitwise operations and source ledger. Initial 29 focused tests passed. Follow-up CRLF offsets and physical stage line regression passed. Final stage32 logs cover scripts/gate.sh quick, nextest conformance, Cargo, IR determinism, Clang matrix, browser, examples and site.
