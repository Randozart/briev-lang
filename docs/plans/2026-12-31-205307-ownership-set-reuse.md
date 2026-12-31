# Whole-set reuse in wide ownership reads

Created 2026-12-31T20:53:07+01:00 Europe/Amsterdam on 96f889d0f.
Follow-up to [page sharing](2026-12-31-202237-ownership-page-reuse.md).

Measure exact duplicate nonempty sets within each wide read on both
pinned Codebender roots and changes between observations of each slot.
Compare pages before and after keeping one representative per exact set.
Page-level checks lost despite 97% equality. Reject whole-set reuse if
few pages can be skipped or establishing identity costs more than it saves.
If promising, time a disposable implementation with maintenance included.
Preserve slot and epoch selection, fallback, ordered errors and solver facts.
Avoid persistent caches. Check duplicate and mutation controls, require
positive work and compare results against dense union. Use release
archives outside the checkout. No production edits in this investigation.
A production optimization needs the full runtime matrix and compiler gates.
Preserve rationale, update the roadmap with the result, check the staged
diff and offline links. Private evidence in ~/.cache/briev-sets-2052.

## 20:55 CET — What counts as a duplicate

Two DeepSeek V4.1 Flash reviews proposed a read-local table of borrowed
sets and independent mutation checks. The experiment buckets by set
cardinality to avoid hashing every page. Only equality of the entire
ordered page vector and length permits a skip. Equal cardinality is
necessary and insufficient. The second candidate compares only with the
previous nonempty input. Neither retains identities across reads.

The reference is the existing dense OR over every selected input.
On success compare every word of the dense scratch before converting it
back to sparse pages. Count only successful wide reads. Preserve the
graph bound, original field selection and epoch test, and sparse retry.
Count empty inputs separately. The first occurrence of a nonempty value
contributes its pages to the unique count even when other values already
cover those bits. The duplicate page count therefore bounds the savings
from exact set equality alone. Equality checks can still touch those pages.

Count union attempts and effective additions separately for raw, named
field and aggregate storage. Exclude initial seeding. To measure changes
between successful wide reads, track the previous size for each root and
slot kind, including the field name for named slots. Memory sets grow
monotonically, so a size increase detects any change between observations.
It counts one interval even if many stores changed the slot. Reset the
observations at solve entry and reject decreasing sizes. The production
field store caller advances the epoch on effective writes. My first
synthetic expectation incorrectly omitted raw facts when the field
changed. The epoch selects the entire root, so the corrected oracle
includes both the raw and requested field values.

Nine standalone tests passed in each of five modes (dense, both candidates
and both audited variants). They include equal-size unequal sets, separated
duplicates, reordering, late writes, repeated no-op writes, sparse retry,
and copy isolation. In a separate negative control I replaced exact equality
with size alone. The comparison failed on bitmap 6 versus 7 as intended.

## 21:00 CET — Work and correctness

Use the same release build, check arguments and pinned Codebender
de20a8687bdf979c533e05f7238f3d354fc62aae as in the page study.
While warming the trial dependency cache, copying a live target directory
missed temporary object files. Cargo compiled briev-verify and the compiler
in the trial archive itself. Use a finished cache for future runs.

| Root | Wide reads | Empty inputs | Nonempty inputs | Distinct within reads, summed | Pages | Pages after exact grouping | Pages after adjacent grouping |
|---|---:|---:|---:|---:|---:|---:|---:|
| client | 7,669 | 212,536 | 22,619,990 | 54,934 | 1,490,549,836 | 886,975 | 466,183,703 |
| codebender | 8,480 | 268,299 | 32,235,010 | 62,331 | 2,740,138,086 | 1,511,960 | 831,434,166 |

On average each wide read contained 7.16 or 7.35 distinct nonempty
sets. Exact grouping could skip 99.94% of page ORs in either case.
Adjacent grouping could skip 68.72% and 69.66%. The page study compared
each input page with the growing accumulator. Here the comparison is
between inputs. An input may be a strict subset of the accumulator
and still be an exact copy of another input.

| Root | Slot | Union attempts | Effective additions | Repeated observations | Changed intervals | Changed from nonempty |
|---|---|---:|---:|---:|---:|---:|
| client | Raw | 2,162,764 | 144,168 | 13,150,771 | 119,327 | 118,903 |
| client | Named | 495,626 | 302,073 | 6,259,568 | 227,831 | 227,817 |
| client | Aggregate | 446,241 | 163,601 | 3,343,286 | 124,962 | 123,946 |
| codebender | Raw | 3,238,918 | 215,783 | 18,428,659 | 175,142 | 174,736 |
| codebender | Named | 634,632 | 387,305 | 8,732,335 | 290,946 | 290,927 |
| codebender | Aggregate | 603,088 | 246,168 | 5,239,571 | 197,479 | 196,119 |

Every audited bitmap matched dense union. Byte comparisons between
the two audited variants matched on points, memory including epochs,
constants, inexact flags and escaped nodes. Neither root escaped its
initializer allocations or reported errors. A third input called retain
then capture on a globally allocated pointer through unannotated foreign
parameters. All six modes including the stock compiler failed as required
and emitted byte-identical diagnostics in capture then retain order.
The two audited graph dumps also matched for this input.

## 21:03 CET — Timed result and decision

Run client then application per arm, stock → dense → table → adjacent,
then reverse the arms. Dense is the unchanged union algorithm in the
experimental binary. Table uses the cardinality buckets and exact
equality. Adjacent uses no table. Each cell gives forward / reverse
measurements from wait4 and a monotonic timer. All 16 checks printed OK
with empty stderr. Audits and snapshots were disabled.

| Root | Arm | Wall s | CPU s | Peak RSS KiB |
|---|---|---:|---:|---:|
| client | Stock | 10.164 / 11.505 | 10.119 / 11.442 | 392232 / 392908 |
| client | Dense | 11.364 / 12.495 | 11.312 / 12.438 | 393148 / 392800 |
| client | Table | 13.140 / 15.071 | 13.083 / 14.997 | 393520 / 392688 |
| client | Adjacent | 12.281 / 12.722 | 12.221 / 12.661 | 392900 / 392024 |
| codebender | Stock | 19.146 / 21.633 | 19.067 / 21.522 | 507684 / 507796 |
| codebender | Dense | 19.990 / 22.340 | 19.907 / 22.220 | 507804 / 506768 |
| codebender | Table | 26.030 / 29.121 | 25.916 / 28.979 | 508780 / 506580 |
| codebender | Adjacent | 24.061 / 24.609 | 23.947 / 24.491 | 506036 / 506024 |

Retain production dense union. Both candidates lost to both controls
in each order. The experimental dense arm itself cost more than stock.
Two samples per arm on a shared host do not support precise attribution.
Equality still scans equal payloads. These compiler measurements do not
establish anything about generated program speed.

Next test whether a solve-local table can establish equality once per
changed input. Assign a compact identity lazily on the first wide read
after a change. Use exact equality against immutable representatives,
including a forced hash collision control. A slot may reuse its identity
only while unchanged. Cover raw and field updates, aggregate changes,
initial seeding and new solves. Drop obsolete representatives when no
slot refers to them and prevent identifier reuse within a read. Never
infer identity from length or epoch alone. Time maintenance, allocation
and invalidation together. Reject on stale facts, diagnostic changes,
unbounded retention, disproportionate RSS or inconsistent time savings.
