---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T20:06:59+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "9ec63abd2dd91154459ec68e5599e1138f774a67"
supersedes: []
superseded_by: []
related: []
---

# batch-a-rbv-and-proof

## Purpose

Execute independent Batch A fixes and evidence work, beginning with RBV equality and the isolated guard proof.

## Approach and alternatives

Delegate selected public excerpts and negative controls. Reproduce each failure, review general mechanisms and integrate only verified changes.

Prefer value-carried widths and shared lexical identities over local target fixes. Reject stale or incomplete proofs. Keep concurrent work untouched.

## Scope and documentation

See [programme](2026-12-26-195257-native-stability-hir-programme.md). Update LLVM or HIR tests, rationale, BUGS and relevant architecture docs alongside each landing. Baseline 9ec63abd2.

## Verification

- RBV build, Wasm output, focused tests and proof refusals, quick, complementary conformance, Cargo build, Praetor, docs and scope review.

## Results and evidence

Retain logs outside the repository in the local cache directory briev-a-200659.

Free GLM supplied an RBV browser fixture proposal, a residual-proof review and HIR inventory leads. The fixture was expanded to four truth pairs and both operand orders. Source inspection corrected the inventory leads. DeepSeek and GLM implementation requests exceeded output limits. The integrator implemented the boxed comparison adapter and checked both emission settings. The isolated residual proof comes from e5e337667 and licenses no emitter changes.

Independent controls include the original and reversed invalid IR, native execution, Chromium behavior and LLVM verification around O3. Praetor found the same 149 HIR and 575 LLVM diagnostics as the base revision. Test validation reported no findings.

## Change history

- 2026-12-26T20:06:59+01:00 — Plan created before implementation.
