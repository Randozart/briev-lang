---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T10:23:17+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "66f822226490fc399938324334b0f2e30b4755aa"
supersedes: []
superseded_by: []
related: []
---

# bad-portable-branches

## Purpose

Define portable BAD operation contracts and correct destructive branch lowering.

## Approach and alternatives

Commit the SPEC and roadmap first. Reproduce the RV64 operand collision and use registry-driven materialisation.

Changing the fixed temporary from t0 to t2 only moves the collision.
Use the existing materializer first. A zero-register shortcut alone would
leave nonzero comparisons broken. Full liveness needs a separate analysis.
Any changed branch outcome, input corruption, silent spill or unexplained
clobber falsifies the proposed preservation contract. No speed claim.

## Scope and documentation

[Specification §20.1](../../spec/SPEC.md#portable-operation-contract-proposed)
defines the destination. [Current dialect](../architecture/bad-dialect.md)
and [generated ledger](../architecture/bad-portability-ledger.md) describe
available behavior. Work in dependency order. Each package includes its
negative cases, current reference and ledger updates. Keep proposals out
of shipped command help until implemented.

## Baseline and pain record

At 66f822226 the RV64 three-operand jz comparing r8 holding seven
with zero overwrites t0 before reading it. QEMU returns zero instead
of one for the fall-through probe. All ten integer branches compare
t0 with itself against three. Caller-save status cannot justify losing
an input inside one instruction. Check r10 and r11 as well as r8.
AArch64 accepts a compare with 99999 which fails assembly. A symbol
permission for a branch label can also hide a misspelled value operand.
The current friendly JumpIfZero can compare against seven. Keep those
issues separate from the initial RV64 correction.

## Delivery sequence

| Package | Deliverable and exit evidence |
| --- | --- |
| BAD-001 | Inventory registry rows, contracts, register maps, aliases, raw escapes and missing capabilities through the ledger. Pin branch regressions before repair. Track implicit registers separately from declared roles. |
| BAD-002 | Remove destructive RV64 branch templates first. Check operand aliases, symbolic allocation, both outgoing live sets and fixed clobbers. Audit division, remainder, high products, shifts, memory including narrow stores, FP pool loads and SIMD. Implement scratch policies and exhaustion diagnostics. |
| BAD-003 | Validate operand classes by position and target encodings. Exercise min, max and adjacent illegal constants, shifted encodings, pools, missing labels and unknown registers. Assemble every accepted boundary. |
| BAD-004 | Migrate branch names and arities together across parser/registry, contracts, diagnostics, proofs, std/bad/friendly.bad, programs, examples, tests and AssemBLOCK import, export, execution and block forms. Pin a qualified compiler. Reject old forms with exact replacements. |
| BAD-005 | Add zero and indexed bit branches. Compare native and expanded results on both edges, including high bit and out-of-range diagnostics. |
| BAD-006 | Add Boolean comparisons and select. Test noncanonical truth values and every destination/input overlap. |
| BAD-007 | Prove local rewrites against reference semantics including flags, faults, signed rounding and widths. Reject counterexamples. |
| BAD-008 | Specify mode precedence and stable defaults. Compare strict, speed and size outputs using assembled sizes and reproducible target measurements before promoting rules. |
| BAD-009 | Ship per-program text and versioned JSON explanations. Cross-check source spans, register bindings and clobbers against emitted assembly and disassembly. |
| BAD-010 | Resolve feature-qualified targ arms deterministically. Test feature absence, ambiguous arms, generic fallback and redundant specializations. |
| BAD-011 | Expand integer families. Require boundary and carry-chain vectors and precise overflow behavior. |
| BAD-012 | Add addressing, ordering and control families. Check alignment, side effects, orderings, indirect edges and return contracts. |
| BAD-013 | Add lane and vector contracts. Check feature gates, lane order, saturation and scalar parity where defined. |
| BAD-014 | Gate privileged operations by execution environment. Use isolated emulator fixtures for supported systems. |
| BAD-015 | Inventory std/bad first. Build reusable modules against real consumers including the park simulation. Test alias and ABI promises. |
| BAD-016 | Consolidate differential fixtures from every package into a reproducible target matrix. Record unavailable devices and tool versions. |
| BAD-017 | Reconcile SPEC, generated operation reference, Learn Briev, field manual, editor tooltips and Academy exercises against one ledger revision. |

Return to AssemBLOCK Chapter 15 after BAD-001 through BAD-005 qualify.
Use eight assignments with selectable inputs, branch paths and diamond
joins. Show labels and transfers distinctly. Continue later packages
alongside the curriculum. Never teach a proposed opcode as available.

## Verification

Check changed links, diff and existing CLI behavior before the prose commit.
For the first code slice reproduce the failure on baseline, run the focused
backend tests and compare assembled RV64 and AArch64 probes under QEMU.
Regenerate the ledger and inspect its diff. Run cargo build, bash scripts/gate.sh
quick, cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)'
--no-tests fail, and praetor validate --warn --target for changed source
directories. Retain external logs and source identities in the private task
directory alongside the checkout. No GPU kernel or shared IR change intended.

## Results and evidence

Append package results as the work progresses.

## Change history

- 2026-12-28T10:23:17+01:00 — Plan created before implementation.

- 2026-12-28 — Baseline QEMU matrix failed 40/240 on RV64 and 0/180
  on AArch64. Concurrent debug and release builds targeted the same
  compiler-in-briv runtime archive and the release build lost an object.
  Serialize the builds and rerun the release gate.
- 2026-12-28 — The first backend run passed both branch tests but rejected
  all four frame-zero string routines. The proof checker fences implicit
  materialization. Model only a local branch with an integer literal and
  mapped caller scratch registers loaded by a direct mov. Retain the
  fixed-stack path requirement and reject preservation claims across
  control flow. Avoid leaking the register names on each allocator query
  by borrowing scalar values from the registry.
- 2026-12-28 — First BAD-001/002 slice after SPEC commit e7a5f4546.
  The two branch regressions failed before the registry change. After
  the frame proof update 1,115 backend tests passed. Release QEMU results
  were 0/240 failures on RV64 and 0/180 on AArch64. Cases use all ten
  predicates, inputs 7/0, 0/0, 7/3, 3/3, 1/3 and -1/3, r8, r10 and r11
  plus physical t2 on RV64. Each checks both the decision and the input
  after the join. Keep raw values out of the scratch pair. Remaining
  work includes named constant and alias analysis, implicit clobber
  inventory, both-edge raw liveness, scratch modes and immediate legality.
  Reserving both registers reduces the available symbolic pool. Measure
  pressure before introducing more selective allocation. Final gate logs,
  matrix.py, before/after assembly and diagnostic diffs stay in the
  private task directory. The evidence runner includes IR determinism,
  Clippy, dependency, secret and link checks in addition to the gates above.
- 2026-12-28 — The conformance filter excluded all sources under the original scratch directory named compiler. Renamed it briev-lang and restarted qualification without changing the suite.
