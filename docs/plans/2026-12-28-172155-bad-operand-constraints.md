---
schema: "codex-work-plan/v1"
created_at: "2026-12-28T17:21:55+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "77345f71b3cb47d72d0b5348d5760881a388c965"
supersedes: []
superseded_by: []
related: ["2026-12-28-102317-bad-portable-branches.md", "2026-12-28-162951-bad-parallel-inputs.md"]
---

# bad-operand-constraints

## Purpose

BAD-003 position-aware core operand validation and target encoding boundaries

## Approach and alternatives

Interpret registry constraints on expanded operands before template selection and expose limits in the ledger

- Keep signatures next to ISA recipes. Reject unencodable inline fields with an actionable diagnostic. Silent synthesis would change scratch requirements. Preserve configured materialization and literal pools.

## Scope and documentation

BAD core registry, lowering, tests, ledger, SPEC, dialect reference and BUGS. Exclude raw assembly and linker resolution. A legal boundary rejected or an accepted boundary failing assembly falsifies the rule.

## Verification

- Run negative and boundary tests, cross-assemble accepted cases, compare diagnostics and run IR, toolchain, conformance, quick and full gates

## Results and evidence

At 17:24 CET baseline emits addi a0, a1, 2048 which GNU as rejects. Private evidence in constraints alongside the worktree.

## Change history

- 2026-12-28T17:21:55+01:00 — Plan created before implementation.
- 2026-12-28T17:32:00+01:00 — Added signatures beside each target recipe,
  checked bound values before staging and exposed slots in both ledger formats.
  Corrected Thumb multiply and AArch64 FP move. Moved the PMP inline test to
  RV64 and required rejection on x86. Checked ABI offsets for overflow.
  The four CPU boundary suites assembled and all 198 focused tests passed.
  External symbols, raw blocks, mode-specific legality and CSR name lookup
  remain target toolchain obligations.
- Final commands in the private constraints evidence directory include
  matrix.py against the release compiler, gates.sh for the staged tree
  (Praetor baseline, full ll_determinism_check, toolchain_matrix,
  conformance_sweep, BAD integrations and verified-development), cargo build
  and scripts/gate.sh quick and full for integration. Inspect evidence.json,
  compare warnings with the prior run, and verify the remote revision.
- 2026-12-28T17:36:08+01:00 — The release matrix assembled 9,535 cases
  including 5,334 logical masks and 4,093 Thumb patterns. Rejected 101
  invalid inputs. PTX coverage is six immediate shifts assembled inside
  a kernel harness, with no assertion of GPU execution.
