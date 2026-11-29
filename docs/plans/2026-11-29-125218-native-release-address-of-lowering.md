---
schema: "codex-work-plan/v1"
created_at: "2026-11-29T12:52:18+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "8b8ebf95bfad85b4d757b795d8cd05573067a83d"
supersedes: []
superseded_by: []
related: []
---

# native-release-address-of-lowering

## Purpose

Make address-taking of native values preserve their actual storage representation for the first stable release.

## Approach and alternatives

Reproduce the reflected address failure with an executable round trip; trace shared address-of lowering before changing the conversion.

The rejected IR already contains a valid ptrtoint on the spill address. Changing cast selection would leave the preceding invalid store intact. Share the binding-typed local spill already used by mutation and loop carriers instead.

## Scope and documentation

LLVM address-taking, local assignment and foreach materialization; native executable regression, bug ledger and release qualification records. Keep historical rationale for native float guard parameters. No syntax, ABI or optimization strategy change.

## Verification

- Exercise both emitters at O0/O3, retain exact stdout, run build, quick, conformance, cross-target, determinism, toolchain and Praetor gates.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-29T12:52:18+01:00 — Plan created before implementation.

2026-11-29 — Both emitters executed the address round trip at O0/O3.
Quick and the separate conformance sweep passed. The release compiler
verified 130 programs each for aarch64 Linux and wasm32 WASI with zero
failures. All 13 determinism comparisons passed. Praetor reported 158
diagnostics before and after, with reduced complexity in the touched paths.
The clang 23.1.5 recommender ran. Two other matrix rows lacked u.data.

The full workspace width ratchet measured two fewer hardcoded IR widths in
each of emit_expr.rs and emit_stmt.rs. Lowered their ceilings to 433 and 80.
All three width ratchet checks passed against the new counts.
