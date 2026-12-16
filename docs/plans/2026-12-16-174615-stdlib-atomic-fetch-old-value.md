---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T17:46:15+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e594cafff89e7f1450c3d2949159013337619d1b"
supersedes: []
superseded_by: []
related: []
---

# stdlib-atomic-fetch-old-value

## Purpose

Fix #276 standard atomic bitwise helpers when the stored value is other than 1.

## Approach and alternatives

Use the existing fetch-and, fetch-or and fetch-xor intrinsic operations. Preserve the default sequentially consistent order, public wrapper signatures and contracts. A comparison against the expected CAS value would fix the loop, but keep retries for operations already representable by one RMW.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- The old native helper times out from initial value 12. Verify old and new values after AND, OR and XOR under both native emission modes, and check CAS old-value behavior on failure and success. Run quick, complementary conformance, cargo build, and changed-directory diagnostics.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T17:46:15+01:00 — Plan created before implementation.

The stdlib wrappers retain their signatures and address preconditions.
The existing intrinsics provide the operation on the LLVM and interpreter
paths with the default order. No syntax or public signature changes.
DeepSeek 4.1 Flash proposed using those operations and checking CAS
success and failure with a non-Boolean observed value.

The previous native wrapper timed out at both default optimization and
an O0 relink. The direct helpers were qualified in both native modes with
the old/new sequence 12/8, 8/11, 11/13. The committed regression should
also distinguish CAS failure and success by reading the resulting value.
Logs are under `/tmp/briev-open-work/276-native/`.
