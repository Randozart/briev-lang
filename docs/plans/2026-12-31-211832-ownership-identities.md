# Solve-local identities for wide ownership reads

Created 2026-12-31T21:18:32+01:00 Europe/Amsterdam on 5a587e0b7.
Follow [whole-set comparison](2026-12-31-205307-ownership-set-reuse.md).
Exact duplicates represented 99.94% of page visits but repeated comparisons
lost. Test lazy equality once per changed slot in isolated release builds.
Use immutable representatives, collision-safe comparisons, release unused
entries and reset across solves. Compare stock, dense and cached reads
on the same pinned Codebender roots with forward and reverse order,
CPU, wall and peak RSS. Count maintenance and invalidation. Reject if
either input loses, memory grows disproportionately or solver facts or
ordered errors change. Test mutations, forced collisions, sparse retry,
and independent solves. Alternatives include retaining dense union or
using a bounded read-local table. Keep experiments outside the repository.
Update roadmap and preserve rationale. Check staged diff and local links.
Production changes require a separate full runtime baseline and result
matrix, architecture notes and the compiler gates. Private evidence
in ~/.cache/briev-ids-2105.

## 21:21 CET — Experiment

Two DeepSeek V4.1 Flash reviews suggested collision controls, sparse
fallback checks and a fixed table scoped to a single read. A read-local
table would repeat content comparisons already measured in the prior
study. This trial uses one table per solve instead. Both solver callers
already advance field epochs on effective writes.

* Keep one optional identity per root and slot (raw, aggregate, or named
  field). Seed before solving. On an effective store release the affected
  slot and its aggregate, even if the aggregate already covered the bits.
  No-op stores leave identities intact. Use the existing raw write
  notification for stores and memory copies. Invalidate named fields at
  the two solver call sites. HIR still receives its original notifications.
* At the first eligible read of a nonempty slot, use cardinality to find a
  bucket. Test complete ordered set equality before sharing an identity.
  Copy only a new representative. Count slot references, remove the last
  reference from its bucket and clear the payload before reusing the index.
  No writer runs during a read. A fresh read serial on each representative
  allows one contribution per read. A recycled index starts with no mark.
  Clear the table on both entry to and exit from each solve.
* Leave narrow reads and final escape traversal on the original path.
  Preserve the modified-epoch filter and raw plus matching field selection.
  Retry the original read for an outlying page. The audit checks each
  identity against the underlying set and each eligible result against
  the original algorithm. A second audit forces all keys into one bucket.
  A dense audit bypasses identities entirely.
* Compare exact serialized initializer points, memory including epochs,
  constants, inexact flags and escaped nodes. Require ordered diagnostics
  on the two-foreign-call negative fixture used in the previous study.
  The Codebender check exercises the initializer graph. It does not by
  itself qualify all HIR worklist schedules.

Ten standalone tests passed in each of five modes. They include two
fresh table lifetimes with 100 rounds each of raw and field updates,
repeated reads, seed facts, epoch filters, equal and unequal payloads,
forced collisions, and a high sparse ID. Peak indices were bounded by
the nine populated slot positions in that fixture. Removing aggregate
invalidation in a separate source copy tripped the identity assertion
on a stale one-element set against four current facts.

## 21:29 CET — Audit results

Use release builds of 5a587e0b7 with rustc 1.94.1. From the stock
archive run each executable with BRIEV_HOME set to that directory,
check the absolute client.bv or codebender.bv under Codebender
de20a8687bdf979c533e05f7238f3d354fc62aae/src and pass the stock archive's
absolute lib directory to --stdlib-path. Both variants use the same
stdlib. Audits are separate from timing.

| Root | Wide reads | Nonempty inputs | Fresh lookups | Input pages | Pages accumulated |
|---|---:|---:|---:|---:|---:|
| client | 7,669 | 22,619,990 | 597,387 | 1,490,549,836 | 886,975 |
| codebender | 8,480 | 32,235,010 | 815,892 | 2,740,138,086 | 1,511,960 |

| Root | Created | Released before solve exit | Peak live | Unequal comparisons | Forced bucket unequal comparisons |
|---|---:|---:|---:|---:|---:|
| client | 2,499 | 2,254 | 542 | 597,852 | 152,285,511 |
| codebender | 3,104 | 2,681 | 727 | 992,449 | 341,336,382 |

The remaining 245 and 423 representatives drop with the table. The
accumulated page counts equal the earlier exact grouping lower bounds.
Fresh lookups include first uses and conservative aggregate invalidations.
Both identity audits matched the original read on every eligible transfer.
Normal and forced-collision dumps were byte-identical to the dense
audit on both roots and on the two-error fixture. Both applications
reported no initializer escape and no errors. The negative fixture
failed in all six modes with identical capture then retain diagnostics.

## 21:31 CET — Timings and decision

Stock is the unmodified compiler. Dense is the trial binary with reuse
disabled. IDs includes slot maintenance, representative copies, equality,
invalidation and teardown. No reference comparisons or dumps in timed
runs. Use fresh processes, monotonic wall time and wait4 CPU and peak RSS.
Rounds 1 and 2 run client then application per arm, stock / dense / IDs
then IDs / dense / stock. Rounds 3 and 4 reverse root order and run IDs /
stock then stock / IDs. All 20 checks exited zero with exactly OK on
stdout and empty stderr. Cells follow chronological round order.

| Root | Arm | Wall s | CPU s | Peak RSS KiB |
|---|---|---|---|---|
| client | Stock | 11.792 / 11.930 / 15.525 / 21.009 | 11.743 / 11.875 / 15.445 / 20.814 | 392296 / 392860 / 392096 / 391876 |
| client | Dense | 11.598 / 12.352 | 11.548 / 12.297 | 392500 / 392796 |
| client | IDs | 6.229 / 6.616 / 6.817 / 12.232 | 6.202 / 6.588 / 6.787 / 12.149 | 399832 / 399940 / 400688 / 401392 |
| codebender | Stock | 21.749 / 23.356 / 22.317 / 28.086 | 21.657 / 23.252 / 22.212 / 27.947 | 507916 / 507288 / 506560 / 506664 |
| codebender | Dense | 21.420 / 21.837 | 21.333 / 21.745 | 507720 / 506796 |
| codebender | IDs | 10.399 / 11.977 / 12.116 / 19.520 | 10.351 / 11.908 / 12.059 / 19.395 | 517076 / 517044 / 517088 / 517452 |

Advance to production qualification. IDs won every paired comparison
with stock and both comparisons with dense on both roots. Median stock
and IDs wall seconds were 13.728 and 6.717 for client, 22.837 and 12.047
for the application. Paired peak RSS increased by 7–11 MiB. The last
round slowed substantially across both builds. Four samples on one
shared machine support the direction, with limited precision. These
are check times for two related inputs. No application speed claim.

For production, put invalidation at the shared storage mutation boundary
so neither solver must remember a second notification. Keep sparse and
narrow reads cheap. Avoid copying table state when cloning graphs.
Measure mostly unique sets and small programs for adverse memory and
time costs, including many equal-cardinality unequal values. Cover HIR
worklist and AST decisions independently, preserve the forced stale
and collision controls, and compare emitted IR and ordered errors.
Rerun the same checks on the final implementation. This investigation
changes documentation only. No compiler gates or runtime matrix run.
