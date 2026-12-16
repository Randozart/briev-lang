---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T16:22:02+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "7d40b5b57099ab86540c50667dbf03775778954c"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-093816-open-issue-execution.md"]
---

# reconcile-finished-main-work

## Purpose

Publish completed Briev work already present in the checkout and reconcile open issue acceptance.

## Approach and alternatives

Verify and land the gallery examples and browser library changes in targeted commits. Publish the earlier plans as historical records. Trace local branch changes to their landed equivalents before considering any merge.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Run the native gallery, portable BAD lowering across available targets, web host and storage tests, normal RBV imports, quick and complementary conformance, and cargo build. Check the historical gate register evidence and remote head, open issues and PRs. Record acceptance gaps separately from landed slices.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T16:22:02+01:00 — Plan created before implementation.

## Integration boundary

The checkout is based on `7d40b5b57`. No open pull request or unmerged
origin-tracking branch was found. The local PR #234 tip differs from main
because its change was integrated as `ac610394a`. Do not replay that pre-merge
tip. The gate speedup is already in `2c68cfed9`; the remaining plan records
its original experiment. Preserve the benchmark register as historical
evidence from dirty revisions.

The 17 native gallery examples built and returned the expected results,
and both BAD examples lowered for x86-64, AArch64 and RISC-V. Node verified
transport and storage behavior. A compiled RBV page wrote, read, and removed
a preference in headless Chromium. Keep full verification logs under
`/tmp/briev-main-reconcile/`.

## Open issue disposition

| Issues | Remaining work |
| --- | --- |
| #299 | Replace unsound BAD preservation and frame checks. Proven results need selected body effects, ordered restoration and coverage of saved-slot aliases. Opaque effects stay unproven. |
| #270, #273 | Four inference workloads still fail native validation. Prove publication after worker completion and implement native sync-group completion before checking downstream goldens. |
| #254 | The original global-list example compiles with both emission paths. Qualify managed-exit reclamation and actionable escape diagnostics. Memcheck is unavailable in this checkout. |
| #276 | Relaxed RMW is repaired. Verify native element-addressed atomics, CAS return semantics and the two-worker producer/consumer before resolving the issue. |
| #277 | The linked leaf control inlines after the pointer-provenance fix. Repeat on the motivating inference workload. The design decision favors automatic inlining. |
| #272, #281, #280, #284 | Fix the GPU rejection diagnostic and guarded-writer proof first. Verify byte-width ports and prepared-session re-arming on device. Build the GEMV guide against the supported geometry. |
| #267, #268, #269 | The SPEC describes authored heads, static publication and Markdown inclusion as planned. Implement and verify the corresponding build workflows. |
| #288, #289 | Qualify imported component identity and source provenance, then isolate the browser playground's execution and state. |
| #274, #275 | Prove nonoverlapping borrowed regions and express worker-local ownership before extending the surface. |
| #278, #282 | Expose source-level decision explanations and trace worker sampling, firing and completion without changing default output. |
| #285, #286 | Specify and verify floating-point representation and contraction. Separately qualify total byte conversions and UTF-8 policy. |
| #290 | The corrected LED example has a three-component BOM and rejects the 1 mA control. Named wiring and missing-component diagnostics are still outstanding. |
| #287 | Keep the parent roadmap open while its dependent features are outstanding. |

The supported explicit stdout flush satisfies the explicit option in #279.
The native pipe evidence and reference landed in `27a3b239f`. The usual
buffered behavior remains the default.
