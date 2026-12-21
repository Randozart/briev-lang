---
schema: "codex-work-plan/v1"
created_at: "2026-12-21T15:12:39+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "d6333372d87309f5f2d418f807600cdb31492609"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-21-141356-checked-bindings-and-optimization-controls.md"]
---

# sixteen-checked-compiler-lanes

## Purpose

Start all sixteen compiler assignments at d6333372d. Preserve observable results and validate proof inputs before enabling optimizations.

## Approach and alternatives

Parallel independent DeepSeek Flash drafts, review, integrate bounded changes and negative controls. Update backend contracts and bug records with implementation. Preserve existing rationale. Separate performance runs from concurrent work.

- Avoid speculative default changes. Reject any proposal with divergent results, stale proofs or no measurable improvement.

## Scope and documentation

Cast origins, concrete routes, specialization, revision validity, exact literals, portable arithmetic, represented values, Rattle closure, Goose guards and reuse, Vx transfers, Plush lookup, dependencies, gate scheduling, replay and C comparison. Baseline 42 unresolved, 7 concrete, 1344 deferred, 5486 full tests. No production performance changes without a separate clean complete before and after table.

## Verification

- Force failures, focused controls, 168 Tier 1 LLVM comparisons for changed typing, quick, complementary conformance, build, Praetor delta and link review. Full before push. Save external logs and gate manifest.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-21T15:12:39+01:00 — Plan created before implementation.

### 2026-12-21 15:34 CET — Integration decisions

All sixteen DeepSeek Flash requests returned. Five further reviews covered
signatures, indexing, revision ownership and both sides of tuple boxing.
Keep changes that agree with the source checker. Reject blanket first-operand
inference and the proposed byte type for string indexing. A copied scalar
does not demonstrate pointer escape. Exercise live pointer aliases instead.
A push followed by a pop fits within the existing spare capacity.

The first seven probes exposed the missing origin field, unresolved rotate
type and a native i32 stored as i64. A fourth failure was the mistaken
capacity expectation. The corrected selection passed 30 checks before
factoring the boxing adapter. Repeat after integration.

See the [complete baseline](../../benchmarks/results/2026-12-21-checked-compiler-baseline.md).
The quick manifest at 13:37 UTC spent 391.403 s in grouped integrations,
101.522 s on library execution and 165.789 s in the three longest discovery
commands. These times overlap other qualification work. Measure warm runs
before changing scheduling. The proposed scripts would deduplicate repeated
command observations or reject rounded timings. Keep raw gate and harness
records instead. The proposed decimal test guessed rendered lengths. Keep
the exact arithmetic tests until formatting expectations are independently
established.

The first integration covers checked snapshots, intrinsic and arithmetic
typing, route classification, specialization, native and wasm replay,
collection and reclamation controls, accelerator host writes, interpreter
lookup and dependency invalidation. Production liveness validation, per-site
guard elimination, reuse, transfer accounting, lookup profiling, scheduling,
portable decimal conversion and optimized benchmark variants still require
separate trials. Review the backend contract and bug ledger. No cache hit,
optimization or hardware policy is enabled by these controls.
