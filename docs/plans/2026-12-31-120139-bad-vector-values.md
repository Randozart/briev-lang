---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T12:01:39+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "3429880e405fe1a581c14bfaf26f67a2cabbefd7"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-31-095938-bad-packed-add.md"]
---

# bad-vector-values

## Purpose

Extend OPT-02 at 3429880e4 with SUB, MUL, AND, OR, XOR and named packed register semantics.

## Approach and alternatives

Specialize trusted library templates by operation. SSE2 split even/odd low products, AVX2 guarded eight lanes, NEON and RV64. GCC 16 emmintrin.h and smmintrin.h distinguish PMULUDQ from SSE4.1 PMULLD. Use definite-assignment markers for private per-function vector slots in nonrecursive scripts.

- Avoid extending the scalar allocator with unverified vector spills now. Static slots cost storage and require single-thread nonreentrant script lifetime. Preserve baseline single-op REQUIRE checks and report memory-backed lowering.

## Scope and documentation

Linux scripts, std/bad helpers, ledger, docs, grammar, examples and tests. Preserve shared compiler target and local preview, private stage21 logs.

## Verification

- Disprove via wrong wrap, lane order, alias, width, undefined paths, private-call overwrite, unsupported requirements, AVX fallback. Native and QEMU, protected pages, integration, allocator, conformance, clippy, Praetor delta, quick, IR, matrix, wasm, site, grammar, links and secrets.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T12:01:39+01:00 — Plan created before implementation.

- 2026-12-31T12:08:14+01:00 — Initial 16 script tests passed including all six operations and both widths on native x86_64 and QEMU AArch64 and RV64. Added per-operation QEMU x86 feature profiles for final verification. The ledger reports opcode and selection. No SSE4.1 probe or physical vector allocation.
