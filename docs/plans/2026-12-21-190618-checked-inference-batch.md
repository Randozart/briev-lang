---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T19:06:18+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "3918f516b919ced0bdacb9376ecb7175582556d0"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-21-185649-rubedo-inference-qualification.md", "docs/plans/2026-12-21-171829-batch-three-checked-lowering.md"]
---

# checked-inference-batch

## Purpose

Start sixteen parallel compiler assignments on pushed main with checked HIR, feedback cost and Rubedo qualification as priorities.

## Approach and alternatives

Review DeepSeek drafts against the frozen revision. Integrate independent proven changes before consumers. Check generated artifacts against independent controls.

- Keep unproved representation, ordering and residency changes off by default. Separate application measurements from C comparisons.

## Scope and documentation

Compiler, test tooling and qualification. Preserve commentary and update architecture contracts for any landed changes. No Rubedo checkout edits.

## Verification

- Run targeted positive and disproof controls, build, quick, complementary conformance, Praetor delta and full before pushing shared changes. For performance run a fresh complete baseline and paired IR trial first. Retain private logs outside the repository.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-21T19:06:18+01:00 — Plan created before implementation.

## 2026-12-21 19:32 CET · Integration decisions

Sixteen parallel DeepSeek briefs ran against the baseline. Focused follow-ups replaced two truncated drafts. These are incremental results within the [checked lowering](2026-12-21-171829-batch-three-checked-lowering.md) and [Rubedo](2026-12-21-185649-rubedo-inference-qualification.md) roadmaps.

- A swapped projection test exited 125 because Webstack omitted the transaction export. Changing only the identifier from `main` to `entry` restored it on the baseline. The new release exports both in both emitter modes. Keep fresh per-function bindings on adaptive SSA dispatch and retain the original bare-let collection regression. See [backend contracts](../architecture/backend-contracts.md).
- All 16 targeted Rust tests passed. Negative cases exercise stale cast identity, omitted export roots and dependencies, shared collection writers, overlapping aliases at early exit, proof veto boundaries and damaged cache inputs. The veto remains specific to transactions. SPSC ordering, signed Data conversion, accelerator diagnostics and browser error recovery gained controls. Six prepared GPU tests passed, as did six Node tests and 76 real-kernel browser checks.
- The release sweep compiled 168 of 168 programs. All 41 changed modules contain a txn_main definition and compile with Clang at -O2. The per-program cast counts and exceptional sites match the previous sweep exactly. Of 17,627 casts, 14,581 have routes, 1,698 have empty paths and 1,348 lack routes. Of those, 1,344 defer generic decisions. Investigate two Data to Int64 sites, one List to Data and one Tensor to Data before making route coverage mandatory.
- The smoke report counted two builds for a single record reached by two links. Hard-link and symbolic-link controls both failed before the fix. Count each file once while preserving independent observations of the same slot. A shared slot cannot establish cache validity. See [smoke metrics](../architecture/smoke-build-metrics.md).
- Replayed saved Q18 logs, including timed output, against the trusted CPU golden. Nine tokens matched and 225 sums were finite per run. CPU and mixed first intervals were 37,662 and 48,069 ms. Subsequent rates were 0.14377 and 0.14420 tokens/s. This replay measures neither current compiler performance nor actual GPU execution. Next capture launch and transfer evidence, prefill, multiple prompts and logits. See [benchmark strategy](../architecture/benchmark-strategy.md). All 18 Python tests and Ruff passed.
- Hold performance changes for matched controls. Compare hash capacity N against the actual C reference at 2N with matched load factors. Separate queue extraction and append from the counter-only comparison. Require equivalent observable results and linked A/B measurements before changing lowering.
- Further work includes tying facts to HIR revisions, independent production liveness checks, cross-target proof checks, safe dependency reuse and integration-test latency. No change to layout rules, residency policy or memory order.

## 2026-12-21 20:02 CET · Verification

- The first quick gate failed on nine stale skeletons. After removing the restored wrapper for comparison and normalizing temporary and attribute numbers, only blank lines differed. Refreshed all nine and reran all three skeleton tests with refresh disabled. Both gate records remain in [RUNS](../../benchmarks/RUNS.md).
- The instrumented run recorded 222 smoke builds and 46 repeated observations. The repeated link upper bound was 103.57 accumulated seconds. It gives no wall-clock savings estimate. In the passing quick run the integration group took 383.03 seconds against 75.76 for the compiler library.
- Quick passed 4,823 of 4,823 and the separate conformance sweep passed. Full passed 5,545 with 23 skipped in 932.835 seconds of test execution. Dev and release builds succeeded. Dev warning inventory matched the baseline. Praetor still reports 2,144 source diagnostics with no increase.
- The previous push at 3918f516b passed body census, emitted IR and fuzz workflows. GitHub marked CI cancelled. These remote runs cover the parent only.
