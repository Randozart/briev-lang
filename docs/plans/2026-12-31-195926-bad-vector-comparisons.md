---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T19:59:26+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "fb571966f834cf53c2f3988e23dd87ae59c1cc8e"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-31-194328-bad-vector-masks.md"]
---

# bad-vector-comparisons

## Purpose

Extend fb571966f with comparison-generated masks feeding MASK.OP.nx32.

## Approach and alternatives

CMP.cc.nx32 [dst], [a], [b], count. Reuse branch condition names, array extent checks, forward overlap guards and loop skeletons. Canonical all bits or zero for bitwise composition. Baseline SSE2, NEON, scalar RV64.

- A 0/1 result would require expansion for AND masking. Keep scalar broadcasts, fused consumers and native predication separate.

## Scope and documentation

Linux .bad script parser, assembly and ledger, tests, grammar validation, SPEC, architecture, Learn Briev, roadmap and runnable example. Preserve shared target and local preview for reuse, private stage29 evidence.

## Verification

- Disprove by signed boundary or equality mismatches, bad mask bits, alias errors, overreads or late traps. Native/QEMU guard pages and differential checks. Cargo build, integration tests including ignored, allocator, conformance, quick gate, IR, matrix, wasm, browser, local site, grammar, links, secrets, Clippy and Praetor comparison.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T19:59:26+01:00 — Plan created before implementation.

- 2026-12-31T20:03:13+01:00 — Implemented all ten comparisons, shared array loop tails, ledger and example. Debug tests passed 26 bad_script_data cases and 30 target/condition combinations with protected pages at lengths 0 to 33 and 10,000 randomized alias cases per combination. Final private stage29 logs cover scripts/gate.sh quick, nextest conformance, Cargo, IR determinism, Clang matrix, browser, examples and site.
