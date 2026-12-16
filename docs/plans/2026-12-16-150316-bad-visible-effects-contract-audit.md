---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T15:03:16+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "4d48d54c83110e9c3c6c178e2f0821e4f4802e85"
supersedes: []
superseded_by: []
related: []
---

# bad-visible-effects-contract-audit

## Purpose

Plan next work on #296 and #299 using the current BAD instruction selection.

## Approach and alternatives

Start with separate visible-write and opaque-stack regressions. Use selected instruction metadata for recognizable effects and retain explicit unknown status when a target row cannot be checked. ABI classification establishes the obligation at calls; verify the authored body independently. Build on 4d48d54c8 and the DeepSeek issue triage.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Demonstrate the current false proven result, then run positive balanced saves, destructive writes, visible undeclared raw clobbers, target/default site selection and unknown raw effects. Confirm the full BAD and BLD suites and native gate.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T15:03:16+01:00 — Plan created before implementation.

### 2026-12-16T15:29:49+01:00 — Raw boundary scope

Implement #296 first in BLD's existing BAD block parse and splice path.
Check direct portable instructions and the selected portable default site row
before reserving the declared registers. Obtain explicit destinations and
implicit template clobbers from ISA metadata. Keep opaque target rows and
unclassified effects under the author's contract. This avoids introducing a
target assembly parser at the symbolic allocation boundary.

Update the BAD dialect's raw boundary contract and BUGS.md. Pin one missing
declaration regression and controls for a declared destination, a read-only
operand, and an implicit template clobber. Run the tests before and after the
implementation, then the BAD/BLD library tests, quick and complementary
conformance, build, and the changed-source Praetor checks. Retain the logs
under /tmp/briev-followups-89c16d3b0. Handle #299 independently because
proving ordered save/restore across control flow takes more evidence than
finding a visible write.

### 2026-12-16T15:37:00+01:00 — Evidence and follow-up

The raw-clobber test failed on the baseline: the same emitted register held
both the live symbolic value and the unchecked destination. The BAD suite
then passed 165 tests including explicit and implicit destinations, read-only
operands, and target/default row selection. Praetor reported the same
diagnostic signatures as the baseline in BAD, BLD, and the AST.

DeepSeek 4.1 Flash proposed using the emitter's row selection for contract
checks. BAD emission and the raw-boundary check now share that selector.
For #299, first model ordered save/restore on straight-line portable bodies.
Unsupported control flow and selected opaque effects must produce an
unproven result. Expand reachable-path support with a control-flow analysis
once it can prove that every relevant exit restores the same saved state.
An ABI classification at a call establishes an obligation at that boundary.

### 2026-12-16T15:40:55+01:00 — Preservation proof limits

DeepSeek's independent review identified saved-slot aliasing as a necessary
proof obligation. A store that can overwrite a saved value invalidates
the restoration credit, even when push and pop counts and order match.
Track stack offsets, register identity, and writes to saved slots. Treat
unknown stores as potential aliases. Apply the ABI only at declared call
boundaries and account for caller-saved clobbers. Read operand destinations
and implicit effects from ISA metadata. Use the actual target semantics
for pair operations and reject unmodeled writes to the stack pointer.

Include a saved-slot overwrite, a mismatched pop, early returns, and
opaque selected target rows in the negative cases. A matching default
site and a balanced save with a disjoint store are positive controls.
Update the BAD dialect contract section and AST contract comments when
the new proof replaces the existing count-based rule.

The baseline CLI falsely certifies both a saved-slot overwrite and a
conditional branch that skips restoration. It also accepts a nonzero stack
adjustment in a selected default site under `[frame: 0]`. The balanced
save/restore control passes. The four probes and emitted assembly are in
`/tmp/briev-followups-89c16d3b0/299/`.
