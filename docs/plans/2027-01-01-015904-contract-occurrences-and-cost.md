# Checked contract occurrences and Codebender costs

Created 2027-01-01T01:59:04+01:00 Europe/Amsterdam on 4cfc6e4f1.
Follow [getter replay](2027-01-01-010635-getter-obligations-and-small-checks.md)
and [sparse reads](2026-12-31-233751-wide-ownership-attribution.md).

Authorize scalar rewrites from checked HIR occurrences across the contract,
including watchdogs. Reject ambiguous, changed or shadowed receivers.
Avoid authorizing by spelling or parallel traversal order. Preserve existing
rationale and the external verifier signatures. Test mismatches, positive
proofs, negative controls and mixed report parity. Update architecture and
roadmap. Run build, Praetor baseline comparison, links, quick, complementary
conformance and full gates. Keep evidence in ~/.cache/briev-occ-0159.

Profile both large roots on the current baseline before selecting further
work. If wide reads no longer dominate, prioritize measured costs instead.
No performance changes or claims based on instrumented timings.

## 02:05 CET · Identity invariant

The common structural verifier visits bodies but omits callable contract
IDs, including watchdog expressions. Check them in the same ID set for
whole programs and isolated specializations. Inject a duplicate spanning
body and contract to disprove the current check before implementation.

## 02:05 CET · Normalization order

The first occurrence visitor accepted a literal paired with an arbitrary
identifier to account for constant specialization. DeepSeek review correctly
identified a missing provenance check. Pass original declarations to the
indexed projection callback, then specialize private copies with the same
literal table as ordinary declarations. Keep summary construction on the
normalized original declarations. Preserve the unindexed callback's
normalized input. Cover a constant and a deliberately mismatched leaf.

## 02:09 CET · Implementation and controls

Six DeepSeek V4.1 Flash briefs covered implementation options, profiling,
failure injection, correspondence risks, review and nested tests. The
new source callback preserves both prior normalized callback APIs.
The paired visitor checks the original declaration, then the verifier
specializes only the private copy. Unsupported syntax fails closed.
Body and contract IDs now share the structural verifier's set.

The baseline accepted missing receiver type 0 and a postcondition with
the body's ID. The candidate rejects corruption at each of five sites
including duplicate-looking postcondition reads and a watchdog fallback.
A forged scalar in place of a constant fails. An honest constant still
proves. All 90 focused tests and 13 CLI tests passed. The mixed fixture
retained both violations and byte-identical JSON. The corrupted HIR tests
establish an internal gap, not an observed source-level wrong result.
Run cargo build, scripts/gate.sh quick and full, nextest conformance_sweep,
Praetor on touched directories, offline links and Git checks on frozen files.

## 02:10 CET · Measurement environment

The host lacks /usr/bin/time. Use Python monotonic wall time and wait4
for CPU and peak RSS as in the previous large-root measurements.

## 02:11 CET · Post-column profile

Disposable instrumented release build at 4cfc6e4f1. Reused the previous
briev-wide-2337 Codebender input archive (recorded as de20a868), with
the compiler archive's own standard library. Two fresh checks per root
in client/application order, each exit zero with exactly one OK and
one solver record. Timed the whole solve, each wide read and the nested
bypass retry. Counted visits in contribution, including field probes
that miss both the identity column and underlying field map. Counted
inputs to the initial union separately. The non-timing counters repeated
exactly. These instrumented measurements are attribution only.

| Metric | client.bv | codebender.bv |
|---|---:|---:|
| Wall seconds | 6.96 / 5.83 | 11.25 / 11.67 |
| Peak KiB | 394848 / 395364 | 510676 / 509060 |
| Solve seconds | 4.985 / 4.140 | 8.418 / 8.909 |
| Wide reads | 7669 | 8480 |
| Wide seconds | 2.963 / 2.433 | 5.015 / 5.363 |
| Wide share of solve | 59.43% / 58.77% | 59.58% / 60.20% |
| Bypass count | 123 | 474 |
| Retry seconds included above | 0.101 / 0.081 | 0.928 / 1.055 |
| Named probes | 13075671 | 17995681 |
| Cached present | 5204407 | 7140721 |
| Uncached present | 1122165 | 1450956 |
| Missing by subtraction | 6749099 | 9404004 |
| Initial union inputs | 893146 | 1132876 |
| Initial union pages | 1477230 | 2081176 |

The present counts reproduce the earlier precise-field totals. Nearly
half of named probes miss. Measure repeated absence per root, field and
write epoch before trying an exact sparse presence index. A write that
creates a field must invalidate absence. Reject if misses rarely repeat,
memory grows disproportionately or either root regresses. Separately
profile saturated buckets on the application and compare alternate
exact partitions with the reference union. Retrying accounts for only
3.3–3.4% of client wide time but 18.5–19.7% on the application. The two
experiments have different expected beneficiaries. Neither event counts
nor these clocks establish a production speedup. No cache changes here.

## 02:38 CET · Integration amendment

Upstream advanced 42 commits to 79c68db86 while the first gates ran.
Merge both bug records and retain both roadmap tracks. Preserve the
30 unstaged run entries separately from 38 upstream additions, check
byte equality and leave local entries unstaged. Preserve the fuzz lock.
Repeat build, links, Praetor delta against the integrated base, quick,
conformance and workspace checks before pushing the merge.
