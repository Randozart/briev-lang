---
schema: "codex-work-plan/v1"
created_at: "2026-12-31T12:13:19+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "19e5a40963a5d4ab8804e5afd6fbe9f1ab0d4558"
supersedes: []
superseded_by: []
related: []
---

# checked-constants-methods-policies

## Purpose

Integrate PR 340, address #341, advance method identity, measure large imports and extend policy consumers.

## Approach and alternatives

Keep immutable literals tied to lexical scope and admitted types. Reuse checked dispatch evidence. Measure checker phases privately. Preserve mandatory policy settings.

A scoped literal projection keeps the standalone verifier independent of the compiler. Removing constants from the global veto alone would admit unresolved variables. Use original signatures for identity because different generic parameters can specialize to the same type.

## Scope and documentation

See the [verifier](../architecture/verifier-arithmetic.md), [HIR](../architecture/hir-authority.md), [policy](../architecture/policy-annotations.md), [SPEC](../../spec/SPEC.md#45-policy-annotation-syntax-staged) and [roadmap](../ROADMAP.md). Preserve unrelated benchmark records and fuzz changes.

## Verification

- Negative controls, Codebender and stdlib report comparison to 014f67923, checker profiles, policy import invalidation, Praetor delta, build, quick, conformance, full, links and remote reconciliation.

## Results and evidence

PR #340 at f44cb1afe merged as 8abde6180 after its six cases passed and only the non-blocking quarantine failed on GitHub. All four initial DeepSeek V4.1 Flash briefs returned implementation or test proposals. A fifth reviewed constant projection. Integration retained the global veto and used a shared declaration visitor. A proposed registry fingerprint was unnecessary because each compilation reads the registry anew.

Baseline controls failed on literal getters and shadowed reads, distinct member signatures and local object policies. After parsing was enabled the formatter lost the callable. Keep both formatting and rejection controls. The final gate logs live outside the tree in ~/.cache/briev-341-19e5.

## Change history

- 2026-12-31T12:13:19+01:00 — Plan created before implementation.

### Integration scope
Preserve comments and update verifier, HIR and policy architecture, SPEC implementation status, BUGS and roadmap. Use the merged test revision as integration base. Reject name-only substitution and argument-count dispatch. Discard phase attribution if outputs differ or phase totals exceed the parent. Evidence in the private briev-341-19e5 cache.

### 12:23 CET · Formatter finding
The object policy reached checking, but formatting replaced the object by a type without its member. Share the port and parameter printer with cells, retain callable members and refuse destructive reformatting of unrepresented clauses. Keep the existing source shape where the AST cannot render it faithfully.
### 12:26 CET · Parent timings
The host lacks /usr/bin/time. Use Bash time with BRIEV_PHASE_TIMINGS and the private checker probe to compare the measured interval to total check time.

## 12:29 CET · Large import profile

Codebender de20a8687bdf979c533e05f7238f3d354fc62aae and its client
were read as Briev inputs only. Compare a clean check at 19e5a4096 with
five independent release checks per root. Each run returned OK and
matched the control's diagnostics after removing probe output. Instrument
a private archive with cumulative monotonic timestamps in check_revision.
Each run had one revision. Subtract adjacent timestamps and report the
median in milliseconds. Tables include setup before object checking.
Top includes the loop over top-level declarations. Pointer ends at the
return of the pointer analysis, before section proofs and later checks.

| Root | Items | Output inference | Tables | Objects | Cells | Traits | Top | Pointer | Measured interval |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| Codebender | 3917 | 1.83 | 8.03 | 7.83 | 0.03 | 0.80 | 279.51 | 46.46 | 342.64 |
| Client | 2193 | 1.36 | 6.69 | 4.29 | 0.02 | 0.61 | 159.63 | 34.62 | 208.00 |
| Recommender | 261 | 0.23 | 0.74 | 1.55 | 0.01 | 0.01 | 16.20 | 3.31 | 22.04 |

One parent timing per application measured 36.639 and 21.671 seconds
for complete checks. Import resolution took 1.434 and 0.849 seconds.
The typed boundary took 0.660 and 0.373 seconds including the checker.
Final HIR lowering, annotation and verification together took 0.069
and 0.052 seconds. Concurrent builds and timers make all timings
diagnostic. No performance change or runtime speedup is claimed.

### 12:29 CET · Standalone module coverage

The regular 014f67923 stdlib sweep produced 110 reports from 112 roots.
The portable cast module conflicts with the default cast lane, and
graphics requires the graphics intrinsic context. Keep both rejected
roots visible. Probe the two separately without the standard prelude
on both revisions. Only compare matching configurations.

## 12:33 CET · Ownership timing and next experiment

A second private release build bracketed every post-typing acceptance
pass in parse_and_check_with_abv. Both repetitions on each root returned
OK. Subtract the timestamp immediately after strand analysis from that
immediately after validate_initializer_ownership. The parent is the
whole command in the same run. All times are seconds.

| Root | Ownership | Entire check | Share |
|---|---:|---:|---:|
| Codebender | 21.959 | 23.911 | 91.8% |
| Codebender | 21.914 | 23.834 | 91.9% |
| Client | 11.891 | 13.063 | 91.0% |
| Client | 11.991 | 13.165 | 91.1% |

Different host load makes the earlier wall clocks unsuitable as a
control for these runs. Within each run the ownership cost dominates.
The next experiment should separate declaration indexing, tail recursion,
registration, initializer eligibility, graph expansion, escape propagation
and foreign diagnostics in [reclamation](../../src/analysis/reclamation.rs).
Measure how many initializers qualify before constructing the graph.
Disprove any proposed early exit with a mandatory opaque foreign-boundary
diagnostic and positive borrow and consume controls. Compare reclaimable
flags and ordered diagnostics for every root. Reject any discrepancy.
This result identifies the responsible pass, not an individual algorithm.

## 12:33 CET · Standard library comparison for #341

Compile all 112 .bv roots with the native release compiler using
`build FILE --stdlib-path LIB --verify-bodies --verify-report REPORT --no-link --out OUT`.
Use separate output directories and a 240-second per-file timeout.
Compare the multiset of name, origin and outcome within each file.
Totals include repeated imports. Both versions wrote 110 comparable reports.
At 014f67923 there were 2463 proven, 16 unproven, 15133 skipped and
zero violations. The candidate had 2484 proven, 18 unproven, 15110
skipped and zero violations. All 23 transitions were from skipped.
The two still undecided were lshr32 and xxh32. The portable cast report
was byte-identical with `--no-std` on both revisions. The plan-only
graphics module has no standalone scalar report in either configuration.

## 12:34 CET · Codebender and verification

The pinned Codebender root with the same flags went from 60 proven,
10 unproven and 1003 skipped to 78 proven, 13 unproven and 982 skipped.
All 21 changes came from skipped imports. No violation appeared. The
remaining three newly examined obligations are estimate_tokens,
shrink_keep and oauth_metadata_private. Examples of newly established
claims include default_keep, summary_output_floor and clamp_timeout.
Counts are per compilation and overlap the stdlib sweep.

Focused runs passed 87 verifier and identity tests, 13 policy tests and
122 standalone verifier tests with nine ignored. Final validation uses
cargo build, quick, complementary conformance, full, Praetor directory
comparisons, offline local links, the native CLI and optimized IR controls.
Compare staged file hashes and tree identity before committing. Keep raw
reports and manifests in the private evidence directory.

- 2026-12-31T12:33:52+01:00 — Implementation, phase attribution and report comparisons recorded. Final gate evidence stored externally.
