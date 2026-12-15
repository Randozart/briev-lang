---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T07:42:03+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "581b380aeacebbff285aac5ebe6164105f4165bc"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-072530-native-loop-value-and-ownership-triage.md"]
---

# native-ir-pins-and-tier-accounting

## Purpose

Review native IR drift exposed by the global-store repair before publication

## Approach and alternatives

Compare every refreshed pin with its predecessor. Confirm that shared stdout state is reloaded after the committed store and check runtime output.

- Keep the full structural comparison and its positive floor. Reject unexpected function changes instead of loosening normalization.

## Scope and documentation

Only the compiler-produced pins in tests/tier1 and this verification plan change. The existing LLVM memory management note explains why globals are reloaded. No language contract or test logic changes.

## Verification

- Old pins fail the current release compiler on 21 inputs. Review every changed IR function, run the unchanged skeleton comparison with fresh pins, run the Tier 1 command and required repository gates against the final revision.

## Results and evidence

Quick failed only the skeleton sweep. All 21 fixtures start drifting inside stdout_byte. The gate logs are in the external verification directory briev-open.AHMzF6.

## Change history

- 2026-12-15T07:42:03+01:00 — Plan created before implementation.
- 2026-12-15 — Reviewed all 21 diffs with register ordinals masked for
  inspection. Each adds one reload in `stdout_byte` and two in
  `coll_alloc`, following their committed writes to `stdout_fill` and
  `coll_arena_off`. There are 63 added instructions in all. The original
  structural comparison passed with the refreshed pins. Preserve the old
  failure and rerun quick, complementary conformance, full, and cross-target
  checks with evidence in the external verification directory.
