---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T21:47:28+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "6650057671862751b83a4de17cdcd10f9d22b4f3"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-115943-hir-authority-and-native-stability.md"]
---

# process-stdlib-checked-hir

## Purpose

Clear the pre-push full gate regression at 665005767. Of 5,010 tests, process_intrinsics_match_reference_execution alone failed because std/process.bv retains a get_env! intercept before checked HIR.

## Approach and alternatives

Use the existing environment function in the process stdlib. Verify the interpreter and native callers and retain the standard-library import policy.

- Running Parsed plugins on the stdlib would inject cyclic preludes. Letting checked HIR accept unresolved intercepts would discard its frontend guarantee.

## Scope and documentation

stdlib process environment call, bug record, and any directly affected reference or regression coverage needed to preserve the established contract.

## Verification

- Run the existing process native/interpreter parity regression and exercise an environment result. Run full pre-push workspace gate with actual pass counts, and repository per-commit checks for the changed files.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-15T21:47:28+01:00 — Plan created before implementation.

- 2026-12-15T21:48:14+01:00 — Standard-library imports intentionally skip Parsed plugins. The sole get_env! call inside lib/std is in process.bv. The supported get_env function calls Environ#, which native LLVM already supplies and the reference interpreter currently lacks. Share the existing null-terminated pointer-array materialization with Args# in the reference interpreter, and test one present and one absent environment variable through the existing process fixture. Preserve native ABI and macro behavior. Full baseline log is /tmp/briev-full-665005767.log.

- 2026-12-15T21:50:04+01:00 — The process parity regression passed in the reference interpreter and both native emitter modes at O0 and O3. Explicit environment fixture covers present and absent keys and an embedded equals sign. With the larger Cargo environment, the recursive Briev environment walker exceeded the debug interpreter stack. The fixture isolates host inputs; iterative or stack-safe reference execution remains separate work. The original full failure is recorded in /tmp/briev-full-665005767.log. Final quick, conformance, build, Praetor and full logs use /tmp/briev-process-prepush.
