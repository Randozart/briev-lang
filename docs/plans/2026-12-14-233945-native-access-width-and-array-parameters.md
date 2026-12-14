---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T23:39:45+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e748070a662900704932ecb4593c9fc0de1c59f9"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-14-233725-ownership-diagnostic-and-upstream-triage.md"]
---

# native-access-width-and-array-parameters

## Purpose

Fix native raw memory access width and fixed-size array parameter representation, issues 252 and 253.

## Approach and alternatives

Preserve the interpreter's dynamic 1–8 byte widths and the omitted 8-byte default. Keep constant LLVM accesses direct. Reject unsupported literals and trap unsupported runtime widths before touching memory. Preserve the existing by-value fixed-array call convention and use an addressable callee-local copy for indexing.

- Preserve dynamic widths because the interpreter already supports them. Emit a shared internal switch helper only when needed. This keeps control flow out of the expression emitter and leaves the constant-width path direct.
- Preserve the by-value call ABI. Reuse typed parameter slots instead of changing every caller to pass a pointer or forcing a language layout.

## Scope and documentation

Update the raw access signature helpers, type checker, interpreter validation and LLVM lowering. Document width, alignment and invalid-width behavior in SPEC. Bind aggregate arguments in the existing LLVM parameter slots and document the ABI seam. Add native AST/HIR regression tests and log both defects in BUGS.md.

## Verification

- Baseline e748070a6. Confirm the array reproducer fails the LLVM verifier and a synthetic dynamic width produces the wrong output. New tests must reject observed baseline failures, preserve neighboring bytes and cover both AST and HIR, default/constant/runtime widths and fixed-array forwarding. Run cargo build, quick, complementary conformance, full, Praetor and relevant IR checks. Reject if by-value call isolation changes or supported byte accesses widen.

## Results and evidence

On the baseline, the synthetic width-1 store writes eight bytes and clears the neighboring byte (expected 7, observed 0). The array reproducer fails the LLVM verifier at a GEP using a by-value parameter as a pointer.

## Change history

- 2026-12-14T23:39:45+01:00 — Plan created before implementation.

- 2026-12-14T23:49:00+01:00 — Both baseline emitters printed 0 for the
  neighboring byte and emitted invalid IR for the forwarding fixture.
  The focused regression passed with all eight runtime widths and with
  both emission modes. The array test prints 204, 284 and 1, demonstrating
  forwarding and callee-local mutation without modifying the caller.
  The narrower wasm32 probes verify the emitted array and raw-width IR in
  both modes. The native fixture also uses PtrAdd#, which produces invalid
  wasm32 IR on the baseline and on the changed compiler.
- 2026-12-14T23:49:00+01:00 — A standalone Kani harness verified the
  width bound and untouched suffix for arbitrary 64-bit store values.
  Native integration tests check actual emitted access behavior.
