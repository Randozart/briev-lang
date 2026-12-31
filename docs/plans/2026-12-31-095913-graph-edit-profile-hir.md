---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T09:59:13+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "014f6792357c7e28ffe0a7d72dc933be94105d14"
supersedes: []
superseded_by: []
related: []
---

# graph-edit-profile-hir

## Purpose

Measure difference-graph setup and reuse on real frontend edits and extend authoritative HIR binding types.

## Approach and alternatives

Instrument an isolated copy of 014f67923. Compare checked HIR and verdicts with a clean control. Measure per fact-set repeats, graph sizes, setup and traversal. Migrate one checked HIR consumer with fail-closed provenance.

Use a private instrumented archive to avoid production timer overhead. A per-fact graph cache would retain allocations and needs demonstrated repeat queries. Exact checked operations may lose a deduction outside the domain. Fabricating a finite result would make the proof unreliable.

## Scope and documentation

Call-site arithmetic, HIR method facts, receiver eligibility and typed verification. Update [HIR authority](../architecture/hir-authority.md), [verifier arithmetic](../architecture/verifier-arithmetic.md), the [roadmap](../ROADMAP.md) and [bug log](../../BUGS.md). No change to syntax or target representation.

## Verification

- Positive and injected-negative tests, release edit controls, build, quick, conformance, full, Praetor delta, links and frozen diff. Private logs in ~/.cache/briev-graph-014f.

## Results and evidence

Five baseline failures reproduced disconnected reachability, feasible elimination, minimum coefficient reversal, omitted parameters and unsubstituted returns. The new implementation passes those controls. The stale result injection must fail verification. Incremental tests compare full cold and replayed HIR across receiver changes and require subsequent hits. A separate optimized comparison matched 12,167 verdicts for the old and new call-site modules on small expressions.

The old positive reflection test used `get(self)`. A baseline parser probe found that bare parameter defaults to Int. The checker rejected the zero-argument call and accepted both `get()` and `get(self: Box)`. Keep the old source as a negative control and use the explicit owner for the two-cast positive test.

PR [#340](https://github.com/Randozart/briev-lang/pull/340) proposes an alternate implementation for #339. Its two test functions, covering ten cases, passed against the unmodified 014f67923 release library in an isolated harness. Keep the existing independent replay.

Final checks after staging are `cargo build`, `bash scripts/gate.sh quick`, the complementary conformance sweep via nextest, `bash scripts/gate.sh full`, Praetor on changed directories, native output and optimized IR verification, offline links, staged diff and frozen source checks. Keep complete logs outside the source tree.

## Change history

- 2026-12-31T09:59:13+01:00 — Plan created before implementation.

## 2026-12-31 09:59 CET · Scope

Compare four edited benchmark sources in memory using the [prior measurement](2026-12-31-092120-independent-return-obligations.md) as a hypothesis. Discard reuse across queries. Low within-query repetition would falsify the case for caching. This leg measures the existing implementation without changing performance policy. For HIR, inspect generic member results and receiver identity first. Avoid inferring from arbitrary first parameters. Preserve existing comments, update HIR architecture, roadmap and BUGS. Test unknown, ambiguous, stale and specialized results. No syntax change.

### 2026-12-31 10:01 CET · Proof arithmetic

The graph review identified numeric infinity being compared as a reachable weight. Test disconnected and large connected edges and check neighboring elimination arithmetic. Reject unrepresentable deductions without changing proof policy. Preserve the old control in the archive and compare verdict traces and HIR on the four real workloads. Update the verifier architecture and bug log for confirmed defects.

## 2026-12-31 10:10 CET · Release edit profile

Built a release library from a private archive of 014f67923. Alternated
the source and an in-memory edit. Changed the modulus 5000000 to 5000001
in the first two programs, ring capacity 1024 to 2048 in the third and
0.00001 to 0.00002 in the fourth. Followed each edit with an unchanged
compile. Alternated fresh and session lowering order, requiring full HIR
agreement with the checked snapshot and exactly one invalidated callable
on edits. Discarded the warmup round. The clean control (32 rows) and
instrumented library (160 rows) produced eight identical snapshots
(SHA-256 of concatenated snapshot lines
`6aae8ccf7e5021578785296df266f15f48e40c7e09f0768eb06a0987c79d110c`).

The table gives medians over ten edited fresh compilations per program.
The first and repeat columns count nonempty constructions within the
same proof fact set. All times are microseconds. Edges include lazy
normalization and unsuccessful attempts. Setup includes node discovery,
indexing and matrix initialization. Closure visits paths. Repeat time
includes only setup and closure for second and later nonempty graphs.
Frontend time ends before HIR lowering. Independent medians need not sum.

| Program | Attempts | First | Repeat | Edges | Setup | Closure | Repeat time | Frontend | Repeat share |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| arena_bump | 203 | 146 | 43 | 288 | 585 | 221 | 201 | 35500 | 0.560% |
| linked_list | 199 | 142 | 43 | 278 | 578 | 226 | 211 | 35632 | 0.600% |
| spsc_ring | 201 | 144 | 43 | 297 | 561 | 229 | 192 | 36344 | 0.525% |
| recommender | 242 | 177 | 51 | 351 | 768 | 272 | 239 | 41525 | 0.571% |

Precondition calls returned proven/refuted/unproven counts of 444/120/53,
441/116/53, 451/126/53 and 447/132/96 respectively. Compare those counts
and HIR with the instrumented candidate as a final differential. Per-case
verdict identity is tested separately by the small-expression replay.
Private scripts and logs reside under `~/.cache/briev-graph-014f`.

Graphs contained 2–21 nodes. Repetition exists, but even recovering all
repeated setup and closure would target less than one percent here.
A repeat can introduce new goal nodes. Caching would need to account
for those, preserve fact lifetimes and pay lookup and retention costs.
Defer it. Profile the remaining checker work by phase on larger imports.
These instrumented observations include timer overhead and concurrent
build activity. They do not measure a speedup or qualify runtime benchmarks.

- 2026-12-31T10:10:28+01:00 — Implementation and profile complete. Final validation and candidate differential recorded externally.
