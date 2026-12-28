---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T11:28:03+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "9d79525b6e6559a427fb39cea0ca529ecf8b8212"
supersedes: []
superseded_by: []
related: []
---

# bad-scratch-liveness

## Purpose

Prevent immediate expansion from destroying a scratch register read on either outgoing path.

## Approach and alternatives

Collect physical register uses and definitions during expansion, solve backward liveness and select the first legal scratch.

A local operand scan misses values used after a branch. A forward scan
misses loops and a blanket ban discards legitimate reuse after a full
write. Use a two-bit backward worklist over the expanded instruction
stream, with label resolution shared with emission. Do not infer liveness
from assembly text. Model opaque transfers conservatively. Only mask
explicit full definitions. Reuse existing scratch policy, never insert a
stack spill. Reject if both choices are unsafe.

## Scope and documentation

Continue [BAD-002](2026-12-28-102317-bad-portable-branches.md). Cover
configured integer materialization, including nested expansions, aliases,
label joins and named constants. Update the ISA roles, registry, current
dialect and bug log. Audit hard-coded temporaries separately. No syntax
migration, new optimizer flags or general ABI inference in this slice.
Two DeepSeek Flash briefs suggested fixed-point propagation and adversarial
cases. The inline Rust assembly example does not exercise BAD and is omitted.

## Baseline and falsification

At 9d79525b6 an RV64 demo stores 42 in r10, compares r0 against 3 and
returns r10 on fall-through. QEMU returns 3. An altered live value, a
scratch choice across a reachable read, or rejection after a proven full
overwrite refutes the implementation. Include a split where one successor
needs each temporary and require an actionable diagnostic.

## Verification

Run the new native compiler tests, assemble and execute RV64 examples and
repeat the cross-target matrix. Check the generated ledger. Run the quick
gate and complementary conformance sweep, cargo build, changed-directory
Praetor with comparison to 9d79525b6, full IR determinism and toolchain
matrix. Keep source fingerprints, logs and gate records outside the checkout
in the private live directory. The earlier conformance path issue and
tracked run-log mutation are recorded in the predecessor.

## Change history

- 2026-12-28T11:28:03+01:00 — Plan created before implementation.
- 2026-12-28 — A proposed probe used w10 directly. The symbolic recipe
  parser rejects that width spelling. Use the supported physical x10
  input and test the emitted w11 store instead. A third DeepSeek Flash
  review challenged implicit call kills. Conservatively include both
  call edges without dropping reads at callee entry. Treat unresolved
  edges as needing both registers. Direct call ABI inference remains
  outside this slice. Route RV64 remainder and narrow immediate stores
  on RV64, AArch64 and Thumb through the same scratch selector after
  finding fixed temporaries that could overwrite an input.
- 2026-12-28 — The four initial regression groups failed before the
  change. All 180 BAD tests then passed. Release QEMU returned 42 for
  the original probe. Branch, loop, remainder and both narrow-store
  probes passed, as did 240 RV64 and 180 AArch64 control cases.
  The generated ledger includes successor roles and scratch policy.
  Keep explicit policy flags and fixed-template risks outside this slice.
  Audit x86 division and high products (rax/rdx), variable shifts (rcx),
  AArch64 remainder (x9), Thumb destructive remainder and FP pool and
  branch temporaries separately. The x86 mod test currently pins a
  divisor in rdx across cqto, which destroys it. No SIMD assurance is
  implied. Measure the extra expansion traversal before optimization.
