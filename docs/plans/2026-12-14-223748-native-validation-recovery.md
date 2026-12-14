---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T22:37:48+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "b52041fa2bb49989348e2145e3e3e01d98af07a5"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-14-205737-native-queue-and-measurement.md", "docs/plans/2026-12-14-204254-native-performance-recovery.md"]
---

# native-validation-recovery

## Purpose

Restore trustworthy native validation on b52041fa2, then isolate timed-bound arithmetic and queue lifetime defects.

## Approach and alternatives

Preserve the specified zero-argument arrow fallback and conservative length proof. Correct the stale runtime expectation and replace the timeout text counter with a gate that checks every invocation, including a forced uncapped case. Separately test arithmetic modes and output precision against same-bound fixtures before selecting any benchmark changes. Investigate queue ownership by tracing allocation to release before altering runtime behavior.

- Retain the compiler contract and fix the obsolete test expectation. Use a fail-closed structural guard for timer references, keeping the executable warmup and measurement failure controls in the Python harness.

## Scope and documentation

The first change only touches the native LLVM and benchmark Rust tests. Update their rationale in place. SPEC §15.3 and §18.7 and collection-index-writes already cover the fallback and conservative proof. Benchmark reference changes, if warranted by the probes, update the benchmark strategy alongside the harness.

## Verification

- Baseline: prior full suite 4961 pass, 2 fail; runtime 9 numeric mismatches and queue 3.63x behind C (full table in related plan). Run timeout disproof, arrow and HIR parity tests, Python harness tests, build, quick, complementary conformance, full and Praetor. For any benchmark change rerun clean release and full runtime; keep failing or unavailable rows explicit. Compare both numerical results and compiler output with matched configuration. Reject proposed changes if fallback behavior changes, an uncapped timer passes, or mismatches are masked.

## Results and evidence

Final commands and output are retained in the private resume evidence directory. Keep the two original red results as the baseline.

## Change history

- 2026-12-14T22:37:48+01:00 — Plan created before implementation.

- 2026-12-14T22:42:00+01:00 — The focused tests passed (6). Removing the
  actual timer wrapper failed the new guard with the uncapped command in the
  diagnostic. Adopt the strict C draft after tests at BOUND 50,000,000 showed
  exact Float Math and Kalman matches only with both strict arithmetic and
  matching formatting. Strict C also matches the three sweeps. Matching
  Float32 formatting fixes Accumulator Flush. The three CPU N-body cases
  still diverge after many steps under strict C. Adding f32 suffixes to the
  C initialization constants alone does not establish parity.

- 2026-12-14T22:44:00+01:00 — Raw-bit probes of the actual linked Newton IR
  found five initialization differences with the prior C sources. Using f32
  velocity literals eliminated all five. Masses differ because Briev currently
  folds constant expressions in f64 and narrows on emission, while C computed
  solar mass in f32. Match the folded expression in C without freezing emitted
  bits. Match the Newton energy grouping as well. With those changes, each CPU
  N-body case matched byte-for-byte at bounds 1, 5 and 50,000,000 using strict C.
  This confirms benchmark-reference drift. The declared-width semantics of
  constant evaluation remain a separate compiler question.

- 2026-12-14T22:44:00+01:00 — The queue IR allocates both objects while main's
  region is suspended. The existing main-entry analysis deliberately declines
  region tracking for unproved global ownership. Do not remove the barrier or
  reclaim everything on exit. A follow-up should derive an exit-only owner for
  provably private process state, distinguishing aliases, externally published
  values and all terminal paths. Use a matched minimal ownership reproduction
  before choosing that direction.

- 2026-12-14T22:47:00+01:00 — The minimal local/global probe prints 18 in
  both cases. Memcheck reports no errors in the local case and exactly
  152 bytes lost in the global case. Both receive a post-init region, so
  the leak survives even when the node itself is eligible for a region.
  Zero-duration GNU timeout disables its timer. Reject that configuration
  and cover it with the actual driver.
