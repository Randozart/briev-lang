# Exclude contradictory comparisons at a guard sample (#291)

Created 2026-12-16T11:01:43+01:00 (Europe/Amsterdam). Baseline edf2ac067.

Accept independent reactive nodes whose guards require disjoint relations
between the same two stable operands at one sample. The dock tutorial
currently needs sync annotations to compile. Match ordinary snapshot
operands only, retain refusal for overlapping and unknown predicates, and
preserve existing proof behavior for other callers. Compare direction after
operand reversal. Keep this proof at the concurrency gate, whose semantics
are a common eligibility sample. Threaded live-sampling adds its own checks.

A generic solver call would need a typed and effect-aware context.
A small relation proof suffices for the reported comparisons. Keep it
conservative for calls, volatile reads and unknown storage. Failure of an
overlap control or an effectful control falsifies the implementation.

Pin analysis and CLI cases, run the two tutorial examples with their
expected output, and remove their sync workaround when the builds pass.
Run quick, conformance, build and Praetor. Record the bug and update
concurrency architecture.

## 2026-12-16 follow-up — fused emission

The base compiler rejects both dock listings at the concurrency gate. With
the new proof, the simple dock runs as expected, and the cargo listing
reaches fused emission and produces an invalid `sext i8` of an i64 value.
Test the existing full function-boundary reset in both fused emitters.
Keep fused dispatch and the proof conditions. Validate that the cargo
listing builds and executes, and inspect its verified IR for the fused
function. Preserve the existing explanation of real mid-body restarts.
