# Checked measures across loops and ownership read costs

Created 2027-01-01T18:39:39+01:00 Europe/Amsterdam at 15e76c98d.
Follows [checked calls](2027-01-01-173610-checked-call-effects-and-proof-frontier.md)
and [split read profiling](2027-01-01-120814-range-proofs-and-read-costs.md).

For #351, prove that a checked read-only helper preserves a literal
measure over a finite loop. Track writes by HIR identity. Distinguish
replacement of the measured value from a write to an unrelated local.
Decline uncertain aliases, escaping state, unsupported control flow and
unknown calls. Unrolling a particular trip count would obscure the
preservation requirement. Test zero trips, stale claims, invalidating
writes and shadowing. Keep the SPEC unchanged. Preserve existing
rationale and update the verifier architecture and roadmap.

Profile raw, named and aggregate contribution paths in an isolated
release build on both archived application roots. Compare every wide
answer against contents_since. Low duplication or a dominant cost
elsewhere would disprove the proposed duplicate-work bottleneck.
This is diagnostic instrumentation only. No optimization or speed claim.

Record baseline and changed CLI reports, focused library and report
tests, build warning and Praetor comparisons, offline links, quick,
conformance and full gates under ~/.cache/briev-loop-1839. Check
the frozen tree and upstream before publishing.

## 18:50 CET · Proof controls

Six DeepSeek V4.1 Flash briefs covered loop admission, disjoint writes,
fixture design, profiling, counterexamples and implementation review.
The audit suspected a helper could write before its terminal count.
The checked helper extractor already requires exactly one statement.
The hidden-write control confirms that this case stays skipped.

Before integration, all ten initial declarations in red.json were
skipped. A native optimized executable and the reference interpreter
both returned three after assigning a three-element list over a pair.
The verifier now reports that value as a counterexample to the old
count. The final CLI fixture has nine independent proofs, three concrete
violations and twelve unsupported obligations. See verified-vol.json.
A pointer parameter first caused the volatile example to stop at the
signature gate. An integer address converted at the read reaches the
actual volatile call gate. A fresh build confirmed that rejection.

The loop rule uses checked binding keys and half-open ranges. It
preserves the measure through independent literal scalar writes and
discarded reads. A replacement outside the loop recomputes the measure.
Aliases, unknown effects, early exits and writes back to the observed
binding on a loop path stay outside this projection. A separate proof
preserves an unchanged scalar parameter after discarded registered
nullary inputs, without equating repeated reads. This is partial #351.
No general loop alias analysis or external-call model is claimed.

Final checks in an isolated matching Git index use cargo build,
cargo test -p briev-compiler --lib analysis::verify_bodies,
cargo test -p briev-verify, cargo test -p briev-compiler --test verify_report,
bash scripts/gate.sh quick, the complementary nextest conformance_sweep
selection, bash scripts/gate.sh full, Praetor and offline link checks.
No runtime lowering or device code changes. Kani remains opt-in.

## 18:52 CET · Application ownership counters

The original scratch archives had been cleaned up. Compared the two
discarded input trees from briev-wide-2337 and briev-ranges-1207 before
copying one privately. All 39 files matched. Same archived revision
recorded as de20a868 in the earlier studies. Instrumented a disposable
release build of 15e76c98d with its own standard library, one fresh
check per root pinned to CPU 3. Both printed OK. All 7,669 client
and 8,480 application wide answers matched contents_since. There were
9 and 57 cache bypasses respectively.

Count paths at entry to contribution after presence filtering and
before any bypass retry. For a named read the raw slot precedes its
populated field slot. For an aggregate read only All is examined.
Cached duplicate means the slot already had an identity seen in this
read. New duplicate means admission found an already visited equivalent.
Totals include first visits, small uncached contributions and refusals.
Every visit had exactly one outcome. Full counters in client.log,
codebender.log and the stats script in the evidence directory.

| Root | Slot | Visits | Cached duplicates | New duplicates | Combined share |
|---|---|---:|---:|---:|---:|
| Client | All | 3,343,105 | 3,157,857 | 173,210 | 99.64% |
| Client | Raw | 13,150,291 | 12,979,972 | 119,723 | 99.62% |
| Client | Field | 6,137,056 | 5,202,826 | 289,334 | 89.49% |
| Application | All | 5,235,877 | 4,972,167 | 250,569 | 99.75% |
| Application | Raw | 18,389,777 | 18,167,935 | 175,759 | 99.75% |
| Application | Field | 8,575,333 | 7,140,227 | 370,827 | 87.59% |

Duplicate suppression already avoids these unions. Test whether grouped
visits can avoid repeated raw identity lookups while preserving epoch
selection, field order, write invalidation and bypass behavior. Compare
against the full reference and measure end-to-end before adoption.
These are counts, not time shares. No cache change shipped.
