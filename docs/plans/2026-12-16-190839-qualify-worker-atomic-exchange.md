---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T19:08:39+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "f8c30742b949a54d31dad8378c64733290e507ba"
supersedes: []
superseded_by: []
related: []
---

# qualify-worker-atomic-exchange

## Purpose

Qualify the #276 phase-advance exchange and give unsupported native indexed atomics an actionable capability diagnostic.

## Approach and alternatives

Use a single atomic exchange by the publisher plus acquire observation, retaining the existing worker guard contracts. Keep native element RMW behind its capability gate until actual layout and bounds can be carried through lowering. Leave GPU support alone. In the later checked implementation, a wrong return value, a changed sibling slot or a bounds check moved ahead of operand effects disproves correctness.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Run an executable worker test under both native emission modes, require atomicrmw xchg release and output 42, preserve the existing acquire/release store test, pin the generated native element diagnostic and check device lowering. Run quick, conformance, build and Praetor comparison.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T19:08:39+01:00 — Plan created before implementation.

## Implementation boundary

The existing release exchange control returned the old flag value and
published 42 in AST and HIR native output at `f8c30742b`. Extend the
worker fixture to pin that behavior alongside the existing store path.
The native element fixture reached the normalizer's unsupported diagnostic
before the change. It must now identify the checked-addressing limitation
and leave no emitted LLVM module. The SPEC shows the address-based exchange.

DeepSeek proposed a validated element operation with typed address and
value operands. Carry that work forward in the
[checked element plan](2026-12-16-165321-native-element-atomic-qualification.md).
The GPU and reactor implementation briefs remain independent of this
qualification. Logs are under `/tmp/briev-open-work/batch/`.

- 2026-12-16T22:18:25+01:00 — At the isolated reactor build based on cf493650c, AtomicCas# returned the previous value on both success and failure and left 42 in the slot in both native emitters. Both emitted cmpxchg with seq_cst success and failure ordering when the marker was omitted. The same fixture with the explicit seq marker failed to parse, despite the SPEC table listing it. Evidence: /tmp/briev-explain-282/atomic/. Before closing #276, qualify the explicit marker across load/store/CAS and preserve ordering restrictions; also check the device ordering limitation recorded in the GPU qualification plan.

- 2026-12-16T22:21:09+01:00 — A single explicit release argument on native AtomicCas# builds the invalid LLVM pair release release. The emitted cmpxchg failure path may not release. A single bartered marker likewise needs acquire on failure rather than copying the success order. Test matched and missed CAS, all one-marker forms, explicit legal failure markers, and rejected explicit invalid pairs. Logs and invalid IR are under /tmp/briev-explain-282/atomic/release/.
