---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T07:19:03+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "4f8f05b92c2446114bf4294424828fa9a579efb2"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-31-001159-bad-system-hardware.md"]
---

# bad-cache-contracts

## Purpose

Start OPT-02 at 4f8f05b92 with target capability detection, optional cache hints and required native recipes.

## Approach and alternatives

Use registry rows as the single source for compile-time HAS, REQUIRE, script hint lowering, strict operations and ledger evidence. Validate addresses even on omitted hints. No dynamic CPU dispatch.

- Host probing is wrong for cross compilation. Do not silently downgrade write intent to read, assume RV64 Zicbop, or equate cache residency with emitted hints.

## Scope and documentation

Linux scripts, strict ISA configuration, program and portability ledger, docs, grammar, examples and tests. Preserve shared target and local preview. Private stage18 logs.

## Verification

- Disprove via mismatched capability and assembly, unsupported mandatory code compiling, omitted invalid address accepted, output divergence, live register damage or missing ledger decisions. Native and QEMU, integration, allocator, conformance, clippy, Praetor delta, quick, IR, matrix, wasm, site, grammar, links and secrets.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T07:19:03+01:00 — Plan created before implementation.

- 2026-12-31T07:22:24+01:00 — Implemented registry-backed query, optional and required prefetch forms, strict recipes, ledger decisions and example. Initial focused suite passed 11 tests. Debug manual runner passed 15 executions plus requirement checks. Final private stage18 runners run, gates.sh, kernel, end, manual, Praetor delta, grammar and hygiene. Emulator results do not establish cache residency or speed.
