# Compound contract guards and sparse ownership profiles

Created 2027-01-01T10:15:34+01:00 Europe/Amsterdam on 0f3cf359e.
Related to [ordered field proofs](2027-01-01-090616-guarded-arms-and-presence.md).

Extend the private checked projection to pure conjunction, disjunction
and negation. Preserve HIR witnesses, first-hit order and the existing
solver policy. Reject unsupported descendants even under short circuit.
Avoid exponential expansion from recursively substituting matches into
guards. Test both successful and false obligations, missing witnesses
and nested controls. Update verifier rationale, HIR authority, bugs
and roadmap. No syntax or public contract change.

Profile the existing ownership index with sparse distinct names and
shared names. Compare page counts, wide reads and construction against
unindexed storage with identical inputs and exact union checks. Reject
a claim of uniform benefit if sparse writes cost more or page sharing
vanishes. This is diagnostic work only. No optimization or codegen
change is proposed. Keep the prior runtime matrix as historical context.

Verify focused tests, mixed fixture, build warnings, Praetor delta,
links, quick, complementary conformance and full workspace before push.
Evidence in ~/.cache/briev-compound-1015.

## 2027-01-01 · Depth control

The parser refused the generated deep source at 2:105 before projection.
Exercise the projection boundary with an AST built from a valid parsed
contract. Keep the parser complexity limit and CLI controls intact.

## 2027-01-01 · Sparse field experiment

Four DeepSeek V4.1 Flash briefs supplied a predicate implementation,
an independent review, CLI cases and the sparse versus shared workload.
Local integration kept Boolean selection because general conditionals
lack solver support. The original CLI skipped the negative case. It
now reports an input-dependent failure at ten as unproven, rejects
an unconditional contradiction, and proves the ordered and nested cases
with the solver. The mixed fixture still exits one with identical JSON.

Compiled the existing storage, node set and counter modules from
0f3cf359e with rustc --edition 2024 -O in a disposable harness. The
control removed only presence tracking and the early absence filter.
Both paths retain the identity cache and fallback. Pin to CPU 3,
alternate execution order over ten pairs per geometry. Construct 4,096
roots, write one field per root (root modulo number of names), each
with payload {63} or {63, 256}. Read all roots 512 times, requesting
field (iteration × 7919) modulo name count. Require exact payloads,
then compare every query again against contents_since. All 81,920
timed reads and 81,920 replay checks passed. Each geometry indexed
exactly 4,096 populated pairs. Times below are medians in milliseconds
for the whole batch. Compilation overlapped this exploratory run.
These are synthetic costs, not end-to-end speed estimates.

| Names | Payload pages | Index pages | Plain writes | Plain reads | Indexed writes | Indexed reads |
|---:|---:|---:|---:|---:|---:|---:|
| 1 | 1 | 16 | 0.51 | 104.801 | 0.652 | 120.522 |
| 1 | 2 | 16 | 0.502 | 131.735 | 0.655 | 150.386 |
| 16 | 1 | 256 | 0.522 | 113.466 | 0.848 | 93.211 |
| 16 | 2 | 256 | 0.506 | 150.817 | 0.858 | 92.968 |
| 256 | 1 | 4096 | 0.531 | 114.09 | 1.25 | 88.351 |
| 256 | 2 | 4096 | 0.528 | 149.461 | 1.274 | 88.526 |
| 4096 | 1 | 4096 | 0.717 | 112.854 | 2.708 | 78.326 |
| 4096 | 2 | 4096 | 0.558 | 134.351 | 2.528 | 78.58 |

## 2027-01-01 · Application census and decision

Instrumented the release solver at 0f3cf359e on the same archived
Codebender roots as the previous plan. Both checks returned OK.
Every wide result matched contents_since, including bypass retries.
Count named probes actually reached after root filtering and before
any bypass. A partial scan can stop early, so full hit counts below
describe the visited prefix only. Counts exclude raw and aggregate
slots and do not estimate cycles.

| Root | Wide results | Nonempty named scans | All hit | No hits | Mixed | Positive probes / probes |
|---|---:|---:|---:|---:|---:|---:|
| Client | 7,669 | 5,628 | 1,012 | 700 | 3,916 | 6,137,056 / 13,150,286 |
| Application | 8,480 | 6,131 | 1,102 | 617 | 4,412 | 8,575,333 / 18,389,728 |

At peak observed presence pages, the client had 174 names, 35
singletons and 2,381 pages. The application had 191 names, 42
singletons and 3,069 pages. Eliminating a page per singleton could
save at most 1.5% of pages at those snapshots. The synthetic distinct
case exposed extra write costs, but does not justify a representation
change here. About 20% of probes fell in all-hit scans. Next measure
a monotone page cursor over sorted selected roots against per-root
binary search. Do not assume the previous probe predicts the next
one or drop raw contributions. No production solver change in this batch.

All 92 focused library and 16 CLI report tests passed. A generated
nested guard stayed eligible for six levels and declined the seventh
when its already expanded predicate exceeded the copy budget.
Final validation uses cargo build, Praetor, offline Lychee, scripts/gate.sh
quick and full, and the complementary nextest conformance_sweep
selection. Keep final logs outside the source snapshot.
