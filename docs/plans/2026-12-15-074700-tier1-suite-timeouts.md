---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T07:47:00+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "c5df1b0b0da9926e3dc6c94379027c2e11ae2eee"
supersedes: []
superseded_by: []
related: []
---

# tier1-suite-timeouts

## Purpose

Make Tier 1 report an expired suite and fail the run (#242)

## Approach and alternatives

Restore a positive per-suite timeout with the existing gate process-group cleanup. Count timeouts in the exit status and run record. Continue through the remaining suites. Retain the existing per-binary nextest invocations.

- Retain serial suite isolation. A whole-run timeout cannot identify the expired suite or preserve later work.

## Scope and documentation

The Tier 1 command and its existing Python control suite change. Its suite selection and compiler semantics are preserved.

## Verification

- A slow child must time out, a later suite must still run, and the final record and exit must both indicate failure. The old runner fails this control. Check a fast suite and run normal repository gates before publishing.

## Results and evidence

The existing runner falsely passed the slow fixture. The repaired runner reports one timeout, executes the following suite, and records failure.

## Change history

- 2026-12-15T07:47:00+01:00 — Plan created before implementation.

## Implementation detail

Use the previously documented 900-second default. Signal nextest first
to give it a chance to stop its test groups, then apply the existing gate
cleanup to the suite command's group. Refuse an invalid deadline.
