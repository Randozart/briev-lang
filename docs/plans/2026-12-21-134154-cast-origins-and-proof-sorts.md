---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T13:41:54+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "d0d8d4cced3ecf22df8528094d54a96f2123ae33"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-21-131215-checked-proof-consumption.md"]
---

# cast-origins-and-proof-sorts

## Purpose

Trace 926 unresolved operand observations and seven missing paths on 168 expanded builds at d0d8d4cce. Move the next proof decision onto checked HIR.

## Approach and alternatives

Parallel DeepSeek refinements. Record declaration-local sites, compare shared roots and target protocols, probe actual failures. Use checked result shape for proof sort with standalone fallback and agreement checks.

- Avoid subtracting a fixed baseline or caching by name. Reject migration on mismatched verdicts, mixed declarations or unsupported type claims.

## Scope and documentation

Typed HIR, prover and optional instrumentation plus tests, BUGS and backend contract. Preserve comments, no syntax, ABI or layout changes.

## Verification

- Check trace partitions on all 168 builds, negative controls and IR parity, build, quick, complementary conformance, Praetor delta, local links. Full before push.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-21T13:41:54+01:00 — Plan created before implementation.

### 2026-12-21 14:00 CET · Proof and origin results

DeepSeek Flash drafted the verifier, trace, controls and graph probe.
The integrated verifier resolves Boolean parameters from the source
signature and cross-checks the declared result against checked HIR by
item range. Contract admission and SMT declarations share these sorts.
A forced result disagreement suppresses proof credit. Replaying under
the source model preserves violations. This moves one decision, not
the whole symbolic evaluator. Next, compare parameter bindings by
declaration and position before moving input sorts onto checked HIR.

Before the change, the CLI reported an ill-sorted word contract for a
Boolean identity with precondition `x == true` and postcondition
`term == true`. The updated report proves it. A constant false result
fails, and an unconstrained input cannot prove that result true.

Using the [prior sweep](2026-12-21-131215-checked-proof-consumption.md)
with both cast flags enabled reproduced every per-file bucket for 168
release builds and 17,627 casts. The binary digest was stable. All 933
exceptional observations had distinct root and ordinal pairs within
their own build. For the identity and the three fixtures below, switching
origin tracing on preserved byte-identical LLVM in debug and release.

| Untyped operand origin | Observations |
| --- | ---: |
| HashMap.insert fields keys, vals, occupied | 504 |
| HashMap.insert destructured k | 168 |
| strip_frac_zeros string slice | 168 |
| StringBuilder.reserve_append_space field ptr | 24 |
| json_encode_depth match bindings named number | 18 |
| Calls, indexing, binary expressions and methods | 44 |
| Total | 926 |

The first five sites appeared individually in all 168 builds. Grouping
uses the owner, declaration, operand and local source inspection. Numeric
IDs never join different compilations. Generated private names contribute
to the corresponding library entries. Span information was absent in
the sampled declarations, so the trace cannot report exact source lines.

| Fixture and declaration | Typed endpoints with no route | Count |
| --- | --- | ---: |
| explicit_float_literal_width, main | Int → Int64 | 1 |
| typed_mem_test, probe_typed | Int → Int64 → Int | 2 |
| onnx_tensor_copy_bounds, f32_bits and f64_bits | Data → Int64 | 2 |
| onnx_tensor_copy_bounds, tensor_drop | List<Int> → Data and Tensor → Data | 2 |

A separate library probe compared a fresh graph with one populated from
the same top-level protocol definitions the backend registers. Neither
found these routes. The library entry rejected a plugin intercept in
typed_mem_test, so the comparison used the isolated literal round trip
there. The CLI trace used the full fixture. Int64 resolves as category
Int with variant Int64. List and Tensor resolve as independent categories
with no variant. Registering protocols alone is insufficient.

Next, derive member bindings from the owner while respecting lexical
shadowing. Bind tuple and match payloads only inside the correct scope.
The two number bindings in json_encode_depth have different types.
For the missing routes, test integer widths and signedness across 32-
and 64-bit targets separately from Data reinterpretation and handle
ownership. Require interpreter and native agreement before granting a
route. No missing route was converted to identity by this change.

### 2026-12-21 14:08 CET · Validation

Quick gate 4774/4774 passed (run 20261221T125851Z-5603285de881),
complementary conformance 1/1 and focused integration selection 68/68.
Standalone verifier 120 passed, nine ignored in that invocation. Quick
also ran the explicit solver selections. Build warning inventory and
Praetor diagnostic sets had no additions. Existing Praetor findings
remain. Source digests matched after testing. Full gate remains required
before pushing shared analysis.
