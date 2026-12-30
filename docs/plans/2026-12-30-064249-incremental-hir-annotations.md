---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T06:42:49+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "d9ceb6aaffdd0ca88b33ebd79cd87badf7ce7ad9"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-30-000232-lifetime-proof-dependencies.md"]
---

# incremental-hir-annotations

## Purpose

Compare incremental typed HIR against full annotation after import changes and measure the reuse boundary.

## Approach and alternatives

Profile cold annotation and equality costs first. Scope any reuse to an immutable universe and graph. Compare complete freshly lowered inputs and shared typing outputs before reusing only advisory annotations. Keep production cold if costs or correctness are uncertain. No disk proofs.

Use one prior revision per borrowed universe. A manual invalidation API risks missed edits. Never restore syntax from cached clones because equality merges signed zero. Compare raw callables and replay only expression types. Always rebuild roots, casts and verification. Reject any differential mismatch or stale acceptance. The production compiler stays cold pending end-to-end measurements.

## Scope and documentation

Share checked lowering in src/hir/lower.rs and annotation in typing.rs, with a session and import controls. Preserve cast and phase timing rationale, update hir-authority, incremental-compilation and ROADMAP. No SPEC changes. This is a correctness evaluation, with no default optimization.

## Verification

- Cold oracle and invalidation controls, quick, complementary conformance, full, release determinism, native runtime and LLVM hash comparison, Praetor delta and offline links. Logs in ~/.cache/briev-incr-d9ceb6.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-30T06:42:49+01:00 — Plan created before implementation.

### Pre-implementation profile · 2026-12-30T06:44:00+01:00

Release library, 300 independent functions each with an addition and cast,
five iterations per case. Median annotation times for 0, 64 and 256 global
bindings were 551, 2134 and 7977 microseconds. Whole HIR equality took
102, 100 and 115 microseconds. Clone and drop took 871, 848 and 587
microseconds. The small case rules out copying the entire tree per hit.
These are isolated annotation costs. Run a paired checked-lowering
comparison before drawing conclusions. A wider target or registration
change requires a fresh session. New root resolution is always mandatory.

### Import correction · 2026-12-30T06:47:45+01:00

The first differential run reached an unexpected success on an invalid
preferred import. The resolver printed a warning and returned the root
without the module. Change src/import_resolver.rs to propagate the parser
diagnostic with module identity. Test missing inputs and recovery in both
resolvers. Record this in BUGS and incremental-compilation. Continuing
with an empty module would let invalid input masquerade as a valid edit.

### Measurement tooling · 2026-12-30T06:52:50+01:00

GNU time is absent. Use Python resource.getrusage for child CPU and peak
RSS. Timings use Rust Instant around each checked constructor.

### Integration · 2026-12-30T06:53:00+01:00

DeepSeek Flash proposed a session and independent resolver tests. Its
follow-up review prompted isolated field, method, enum, ordering and
post-annotation rejection cases. The integrated version compares raw
callables automatically and copies only types. Both constructors run
the same two verifiers. No cached input crosses a universe change.

Forcing shared-input equality to succeed produced a stale imported result
and a rejected stale global identifier. Restoring comparison exposed the
import parse fallback. After correcting that fallback, all eight targeted
tests and 72 import and conformance tests passed. The private evidence
directory holds red, green, green4, imports, pairs.rs and paired-results.

The isolated release comparison used 300 functions, ten alternating
cold/session pairs per row, alternating baseline and edited inputs. Each
function added a constant to its parameter then cast to Float. Function
150 changed one literal, gained a contract, or changed result type.
Reset creates a new session on unchanged inputs to measure startup cost.
It does not simulate another physical target. Each pair compared complete
checked HIR. Times are median [min, max] microseconds including both
verification passes. The maximum is the observed tail. The combined
process used 1.889 s user CPU, 0.007 s system CPU and 13740 KiB peak RSS.

| Globals | Change | Cold | Session | Reused |
|---:|---|---:|---:|---:|
| 0 | body | 1464 [1352,1883] | 1373.5 [1272,2054] | 299 |
| 0 | contract | 1456.5 [1377,1518] | 1690 [1545,1997] | 150 |
| 0 | interface | 1475 [1444,1622] | 2260 [2148,2455] | 0 |
| 0 | reset | 1430 [1369,1484] | 2068 [2045,2127] | 0 |
| 64 | body | 4668 [4528,4814] | 3207 [3111,3283] | 299 |
| 64 | contract | 4751 [4545,4960] | 4515.5 [4243,4687] | 150 |
| 64 | interface | 4782 [4696,5020] | 5970.5 [5755,6318] | 0 |
| 64 | reset | 4761.5 [4577,4878] | 5705 [5638,5837] | 0 |
| 256 | body | 15336 [14753,15928] | 8633 [8451,8884] | 299 |
| 256 | contract | 15474.5 [15065,16231] | 12991 [12409,13508] | 150 |
| 256 | interface | 16050 [15231,17421] | 17725 [16394,18546] | 0 |
| 256 | reset | 15567 [14881,15794] | 16444.5 [16142,18820] | 0 |

All 120 pairs matched. The release library for this first comparison
predated the resolver fix, which is outside the measured constructor.
Repeat against the frozen revision. Interface misses and session startup
cost more across all three sizes. Keep CLI adoption blocked until real
multi-edit workflows, actual target switches and separate memory profiles
justify it. No persistent artifacts are read, so disk corruption cannot
seed this session. The release pin runs through the quick gate. Additional
checks use benchmarks/ll_determinism_check.sh and the runtime suite.
