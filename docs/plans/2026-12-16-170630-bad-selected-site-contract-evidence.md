---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T17:06:30+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "c6334b6d3740101c7fdc7d63cfd91f5f57fa27a3"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-150316-bad-visible-effects-contract-audit.md"]
---

# bad-selected-site-contract-evidence

## Purpose

Fix #299 site-row evidence for BAD frame and preservation contracts.

## Approach and alternatives

Use the shared target selector. Include selected portable default instructions in the existing body check; make a selected raw row an explicit unproven error for frame and preservation. Preserve validity and comparison diagnostics. Leave broader body-write and CFG proofs for the existing #299 plan.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- The baseline accepts a selected raw stack change under frame zero and ignores portable default stack adjustments. Pin both refusals, a balanced portable default, and a valid-only opaque control. Run BAD/BLD tests, quick, complementary conformance, build, and the changed-source diagnostics.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T17:06:30+01:00 — Plan created before implementation.

## Evidence and scope

The baseline CLI emitted the raw x86-64 stack adjustment under frame zero.
DeepSeek proposed a proof fence at the selected site. The integrated version
refuses register-preservation claims across nonempty sites and uses
selected portable instructions in the frame checker. A balanced adjustment
straddles the site in the positive control. A valid-only contract stays
usable on a label with an opaque row. Direct writes, control flow and
saved-slot aliasing remain in the broader #299 plan. Evidence lives
under `/tmp/briev-open-work/`.

- 2026-12-16T20:19:42+01:00 — At 60d79931b a direct x86-64 mov to the callee-saved register still emits a false proof. Implement a fail-closed straight-line proof of the entry value using explicit portable instruction effects and ordered stack saves. Reject unknown effects, reachable branches and calls with insufficient evidence, and stores while save slots are live. Check portable default site rows at their emitted positions and reject opaque target rows. Acceptance includes destructive writes, balanced saves, mismatches, saved-slot alias candidates, and skipped restoration. Update BAD docs and BUGS.md and run BAD/BLD, quick, complementary conformance, build and changed-directory Praetor. This scoped proof may report unproven for valid branched bodies.
