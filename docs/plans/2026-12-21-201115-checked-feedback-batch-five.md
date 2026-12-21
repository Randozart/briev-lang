---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T20:11:15+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "1be2536a0e510703bc689661120bcf945d5da540"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-21-190618-checked-inference-batch.md"]
---

# checked-feedback-batch-five

## Purpose

Advance checked HIR, compiler feedback time, fair C comparisons, Rubedo qualification and issues 332 and 289 from pushed 1be2536a0.

## Approach and alternatives

Run 16 independent DeepSeek briefs against one revision. Integrate small falsifiable changes and update architecture contracts. Reject speculative cache hits, name recognition, layout assumptions and unverified speed claims. Preserve rationale comments.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Use disproof and positive controls, fresh builds, Praetor delta, quick, complementary conformance, full, browser and relevant device tests. Gate speed changes on clean all-benchmark baseline, matched linked IR trials and identical observable results. Baseline quick integration 383.03s, library 75.76s, full 932.835s.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-21T20:11:15+01:00 — Plan created before implementation.

## 20:14 CET · Scope before integration

- Checked HIR owns concrete and deferred casts, fact freshness, exported roots, closure and cross-target guards. Probe stale or missing facts before accepting production changes. Preserve generic deferrals. Record prior-art links in the [optimization review](../architecture/optimization-prior-art.md).
- Test infrastructure covers cache dependencies, repeated builds, conformance measurement and parallel worker comparisons. Require matching results under mutations. Keep metrics advisory and document them in smoke-build-metrics.
- Compare hash and queue semantics before any benchmark modification. Investigate GPU launches and Q18 timing qualification against recorded evidence. Keep private model and application data local. Preserve the [qualification contract](../architecture/benchmark-strategy.md).
- Replay #332 with the consumer and inspect the deployed and local lesson for #289. Keep publishing separate from local checks. Retain all disproofs and verification logs outside the source tree.

## 20:23 CET · Batch decisions and evidence

All sixteen assignments received DeepSeek V4.1 Flash responses via OpenCode Go. The lesson brief was narrowed after an approval timeout. Public Briev excerpts only. Review rejected a stdlib unwrap rewrite, broadening exported transaction roots, an ungrounded GPU command count, fractional Q18 log filtering and treating every cast refresh as a new route.

1. Distinguish a generic parameter named Data from a concrete Data conversion. Four concrete no-route sites still need representation evidence.
2. Keep the existing partial and complete specialization checks. Substitution already clears stale paths. Recheck them with the updated resolver.
3. Reproduced a stale route by changing a conversion to an identity without reannotating. Refresh current endpoints on every direct resolution. Revision ownership across all HIR facts remains open.
4. Check exported runtime definitions independently of the producer's seed set. A deliberately dropped export must be reported. Keep transitive coverage separate.
5. Check native and WASM masked-byte guards at 255. This is a parity test, not permission to remove a guard.
6. On AssemBLOCK 7b45e2d the issue 332 Chromium probe returned 1 and 65535. Six machine and five address-space tests passed. Consumer fix 7277e78 is in the local origin/main history. Retain the nested framebuffer regression. No issue transition.
7. Equal-content directory retargeting reproduced an unchanged cache fingerprint. Include the link destination in tree hashing.
8. Smoke instrumentation estimates repeated compilation separately. Replaying 222 saved records found 46 repeats and upper bounds of 432.824 compile and 103.569 link seconds. These overlap. A reuse key still needs exact build inputs and independent invalidation tests.
9. Add opt-in conformance timing, keeping the default path untimed.
10. Compare one and multiple workers on identical inputs. Reject changes to coverage, ordering or failure attribution. No default worker change.
11. The hash workload inserts N distinct keys into N slots. Growth happens before insertion when already full, so the proposed C rehash after the Nth insert is incorrect. Match capacity first, then test growth with an additional key.
12. Queue output depends only on the count. The proposed C ring discards the extracted value and is legally removable. Add a separate matched workload consuming both extracted values and a final checksum before measuring physical queue work. Keep the existing elimination control.
13. Check the user-defined growth veto alongside existing positive preallocation controls. Retain Rattle, Goose, Vx and Plush attribution in the architecture review.
14. Change host data after upload in the prepared replay control. Require original results on the real device. Per-model launch and byte counts remain open.
15. Reject overflowed interval sums and nonfinite decode throughput. Replay existing Q18 logs locally. No new model run or inference speed claim.
16. The published welcome page lacked the module and both editors. A fresh temporary Briev-Site build passed interactive checks and both greetings ran in Chromium. The independent recovery test passed in the 79-check browser run. Site publication remains separate.

Use repository quick and full gates, the complementary sweep, device replay, focused Rust and Python tests, Node, source diagnostic comparison and offline link checks. Keep logs outside the repository. No compiler speedup or benchmark win is claimed.
