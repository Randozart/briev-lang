---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T13:12:15+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "925ce65123fa22fdb3175ccc57d3a59d4797e831"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-21-123748-checked-proof-delegation.md"]
---

# checked-proof-consumption

## Purpose

Begin integration of the five drafts at 925ce6512. Consume checked HIR for a body proof decision.

## Approach and alternatives

Delegate independent refinements. Bind facts by declaration identity in the same revision, preserve standalone proof behavior. Instrument final casts and checked stage costs without enabling reuse.

- Avoid name-only keys and cached facts. Reject a migration on changed verdicts, missing coverage or stale facts. No performance change claimed.

## Scope and documentation

Proof bridge, coverage, timings, interpreter probe and tests. Preserve comments, update backend contracts and affected diagnostics. No syntax changes.

## Verification

- Focused controls including injected omissions, IR parity, cargo build, quick, complementary conformance, Praetor baseline comparison and link checks. Full before push.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-21T13:12:15+01:00 — Plan created before implementation.

### 2026-12-21 · First proof fact and measurement controls

Six DeepSeek V4.1 Flash briefs refined the original drafts. Integration
used the existing callable origin ranges and a verifier callback. A new
public revision cache would have duplicated identity and offered no proof
benefit. The selected fact can veto an unsupported proof but cannot grant
one. Keep the standalone detector until independent controls cover all
supported transaction forms. Arithmetic and summary construction still
use the AST. See the [proof boundary](../architecture/backend-contracts.md#2026-12-21--checked-facts-for-body-proofs).

The forced omission control proved both transactions with the checked
fact removed. Enabling the fact for the later item retained the preceding
proof and skipped the target. An actual source gate remains effective
when the callback is false. A separate failing fixture found zero of one
casts in a gate. Both walkers now visit the condition and typed verification
rejects a corrupted route. Other controls cover match guards, range ends,
struct spec values, callee changes, and unchanged emitted LLVM.

The isolated census still has 101 unresolved sources among 761 casts.
One expanded build of `tests/tier1/native_cast_parity.bv` had 97 casts,
including 85 nonempty routes, seven empty routes and five untyped sources
(four identifiers and one slice). It had no known sources without a route.
These populations differ. Classify the expanded corpus before deciding
where to improve inference. The field probe is diagnostic only. No cache,
performance policy or new language feature was enabled.

Local evidence for this batch is under `/tmp/briev-stage.SWp7PTy4` with
the 15 suffix. Check build, focused tests, quick, complementary conformance
and the Praetor comparison before committing.

### 2026-12-21 · Expanded Tier 1 census

The fresh release compiler built all 168 Tier 1 sources individually with
`build <fixture> --llvm --stdlib-path "$PWD/lib/std" --out <temporary-dir>`
and `BRIEV_CAST_CENSUS=1`. Every run produced LLVM, one final report and
reconciled totals. The compiler binary digest stayed fixed across the sweep.

| Final checked cast observation | Count |
| --- | ---: |
| Nonempty route | 15,503 |
| Empty route | 1,191 |
| Known operand without a graph route | 7 |
| Untyped operand | 926 |
| Total | 17,627 |

Of the 926 untyped observations, 714 were identifiers, 168 slices,
19 calls, 14 indexes, seven binary expressions and four method calls.
A minimal entry returning zero, with no source casts, already contributed
four identifiers and one slice. Every fixture had at least that many of
both kinds. Identify shared origins before attributing these observations
to individual source locations. Do not subtract them without matching IDs.

The seven known operands without routes occurred in builds of
`explicit_float_literal_width.bv` (one), `onnx_tensor_copy_bounds.bv`
(four) and `typed_mem_test.bv` (two). Inspect the source and destination
protocols at the casts before treating an absent route as a defect.
