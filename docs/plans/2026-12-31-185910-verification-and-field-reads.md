# Verification and ownership field reads

Created 2026-12-31T18:59:10+01:00 Europe/Amsterdam. Baseline 73df4f74f.
Related [previous measurements](2026-12-31-182427-jni-ownership-profile.md).

Develop #343–346 in parallel where the verifier permits it. Preserve
legacy report verdicts and fields while adding evidence of assumptions.
Require typed identities, validated immutable bases and sound Boolean
substitution. Prefer a conservative unsupported result to invented facts.
Use CLI proof, refutation and exclusion controls. Track remaining HIR
and policy work separately in the roadmap. Preserve rationale comments
and document any new report and solver contracts in architecture docs.

Repeat the two pinned checks in a disposable archive, distinguishing raw
and matching-field traffic from merge work. A low rate of redundant reads
would refute reuse. No production optimization without controlled timing
and equivalence evidence. Previous field reads took 75–76% of solve time.

Run compiler library verify_bodies tests, briev-verify, verify_report,
build, Praetor for affected directories, quick, complementary conformance
and full gates on frozen inputs. Keep logs in ~/.cache/briev-1859.

## 2026-12-31 19:17 CET · implementation and experiment

Four parallel DeepSeek Flash briefs identified the missing typed snapshot,
endpoint admission, provenance and projection boundaries. A separate review
prompted order checking in replay, explicit unknown cycles and collision
checks. The compiler integrates the scoped projections after building the
ordinary summary table. See [architecture](../architecture/verifier-arithmetic.md#body-proof-evidence-and-checked-projections).

The baseline skipped both the relational caller and the length counter.
The CLI probe now proves the caller and all three counter obligations.
Two older tests used Boolean comparisons as an example of a missing
summary. Keep their missing-summary assertions with an external input,
and exercise the formerly unsupported comparison as a positive control.
The fixture deliberately violates contracts and must fail its build.
The frontend rejects an integer as a length base before a report is written.

Use the same pinned Codebender revision and release check order as the
previous measurements. In a clean archive of 73df4f74f, tag each input
to the wide union immediately before accumulation. Count a page as
contributing if its OR changed the temporary bitmap in that visit. Raw
precedes matching field per root. Charge the result union and inexact flag
to merge. Other transfer classes are excluded. Both probes must agree on
all counts and ownership results.

| Root | Raw pages | Raw contributing | Field pages | Field contributing | Read seconds | Merge seconds | Changed transfers |
|---|---:|---:|---:|---:|---:|---:|---:|
| client | 955,233,825 | 407,732 | 292,347,087 | 1,596 | 14.328 | 0.021 | 12379 |
| codebender | 1,729,985,993 | 573,348 | 517,972,164 | 3,179 | 26.805 | 0.031 | 14843 |

All eight checks succeeded. Wall seconds in control, probe, probe, control
order were 17.753, 17.360, 20.891, 17.787 for the client and 29.227,
36.544, 35.408, 22.117 for the application. Concurrent builds and the cost
of instrumentation rule out speed claims. Fewer than 0.04% of combined
page visits changed the scratch bitmap in either root. This is order
dependent and does not license omitting any raw write. Test exact sharing
of identical page payloads next. Reject it if comparison or invalidation
costs outweigh reduced visits, if memory grows unacceptably, or if any
ownership result changes. No production solver changes in this batch.
