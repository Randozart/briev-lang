---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T10:24:22+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "24af80031e8c938199f79c6a2a15a3c259516c56"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-093813-hir-alias-overlap.md"]
---

# checked-advisory-owner

## Purpose

Share a single HIR revision across check advisories and typed validation, measure lowering multiplicity, and audit ownership paths.

## Approach and alternatives

Consume the advisory owner to validate its exact HIR. Measure duplicate lowerings on a real check before and after. Refute reuse if diagnostics change, a stale revision is possible or counts fail to fall. Exercise guarded ownership with positive and negative controls.

- A global cache risks stale IDs. Moving validation before advisories changes error precedence. Reuse only within immutable inputs.

## Scope and documentation

Check frontend, HIR lowering, allocation lifetime, tests and HIR authority, roadmap and BUGS. Preserve diagnostic order and rationale. No syntax or runtime performance changes intended.

## Verification

- Focused controls, build, changed-directory Praetor comparison, offline links, quick plus conformance and full gate. External evidence ~/.cache/briev-shared.Iapyb1w4.

## Results and evidence

See the dated results below.

## Change history

- 2026-12-29T10:24:22+01:00 — Plan created before implementation.

## 2026-12-29T10:28:50+01:00 · Scope refinement

GDB counted three whole-program lowerings in check and five in a debug
LLVM build with audit enabled. Extend sharing to audit and typed snapshots
before build rewrites. Preserve the separate normalized watchdog, final
checked program and debug comparison. The allocation probe showed the
solver missed a negated equality equivalent to an existing non-null test.
Test both polarities and a compound guard which may still skip cleanup.

## 2026-12-29T10:31:00+01:00 · Results

GDB broke at `briev_compiler::hir::lower::lower_program_recording` on
the debug binary, recording four frames at each visit. The input defined
`probe(n: Int) -> Int` returning `n + 1` and printed `probe(1)` at startup.
The table counts whole-program constructions, excluding standalone bodies.

| Invocation | 24af80031 | Candidate |
|---|---:|---:|
| check, HIR enabled | 3 | 1 |
| check, HIR disabled | 1 | 1 |
| build --llvm with BRIEV_HIR_AUDIT=1, default HIR | 5 | 4 |

Both audits reported 219 callables, 21 types, 782 values, 2282 sinks and
zero unsupported forms. The LLVM files compared byte for byte. The remaining
build passes include the normalized watchdog and a deliberate debug rebuild.
Timing under a debugger cannot establish a speedup.

The baseline counter test observed three instead of one. A second red test
proved zero sites instead of one for a negated equality. After integration,
41 focused tests passed. The cleanup probe changed from region allocation
to direct malloc while retaining the guarded free. Both emitter modes passed
LLVM O2 verification and executed successfully. Lifetime tests compare
summary reuse with full sweeps. The negative cases reverse the guard and
allow a flag to skip the release.

DeepSeek V4.1 Flash proposed the sharing approach and test counter and
reviewed the changes. Its proposed guarded statement arm does not exist in
the statement representation. Expression arms already refuse that proof.
The implementation instead consumes the original structural owner at the
existing check boundary, avoiding early verification and error reordering.
Retain the AST opt-out and separate post-rewrite owners. Further work on
pre-guard callable identity and per-owner cost remains open.
