---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T09:22:45+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "69fcc3cc5ab9faaa2cd73a748be0ea23786eb19d"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-31-071903-bad-cache-contracts.md"]
---

# bad-runtime-prefetch

## Purpose

Extend OPT-02 at 69fcc3cc5 with explicit runtime support queries and guarded optional extension dispatch.

## Approach and alternatives

HAS.runtime and DISPATCH reuse baseline hints, otherwise call private std/bad helpers for x86 PREFETCHW and RV64 Zicbop write hints. Preserve ABI and fallback to omission. Record runtime dependencies in the ledger. Local GCC cpuid.h, glibc bits/platform/x86.h and Linux RISC-V asm/hwprobe.h and unistd_64.h identify bit 8 of extended ECX and bit 60 of key 4 with syscall 258.

- Avoid host probing, unconditional extension assembly and stale cached CPU decisions. Zicbop has no L1/L2 selector so leave those unsupported. Avoid hidden overhead in baseline forms.

## Scope and documentation

Linux scripts, std/bad, ledger, SPEC, architecture, Learn, example, syntax and tests. Preserve shared compiler target and local preview, private stage19 logs.

## Verification

- Disprove by wrong CPU model result, unsupported instruction executed, lost pinned values, altered baseline, stale or absent ledger. Check QEMU CPU feature toggles and native execution, allocator, integration, conformance, clippy, Praetor delta, quick, IR, matrix, wasm, site, grammar, links and secrets.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-31T09:22:45+01:00 — Plan created before implementation.

- 2026-12-31T09:25:04+01:00 — QEMU 11.2.0 user-mode riscv_hwprobe returns key 4 mask 07ffbfffffffffff on both max,zicbop=true and false. Bit 60 stays clear. Keep conservative fallback. Exercise positive, negative errno and unknown key with a test-only simulated syscall response in generated assembly, separate from unchanged binary tests. No physical hardware claim.

- 2026-12-31T09:26:34+01:00 — Implemented HAS.runtime and DISPATCH, compiler-selected std/bad helper blocks and ledger outcomes. Initial 13 focused tests and 21 tutorial/example runs passed. x86 QEMU traces distinguish guarded execution. RV64 ELF attributes retain baseline. Private stage19 final runners run, gates.sh, kernel, end, profiles.sh, manual, Praetor delta, grammar and hygiene. The first private probe runner shared its output name with a compiled example. Renamed it profiles.sh and verified it before final runs.
