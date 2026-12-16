# Script boundary and formatted argument evaluation (#292, #293)

Recorded 2026-12-16T12:17:44+01:00 (Europe/Amsterdam). Baseline 29d261ddb.

Record the author's two syntax and semantics decisions in the architecture
reference. Keep this documentation separate from the main revision
currently undergoing release validation. Use DeepSeek to propose the
implementation and test cases for each decision.

For #292, an optional file-scope `beginprogram;` explicitly separates
real module declarations from the one-shot script body. Implicit flat
scripts and node entry guards remain available. Reject duplicate and
misplaced markers with source locations. Probe plain and formatted
scripts, local bindings after the marker, and normal and early exits.

For #293, evaluate formatted arguments exactly once in source order before
emitting any outer text. Render placeholders from captured values. Nested
output is observable before the outer print. An argument that exits the
program prevents outer emission. Verify reordered and repeated placeholders
on native and interpreter paths, sparse references, and hygienic bindings.

Streaming would preserve the current interleaving but would make argument
evaluation depend on format text. Update the SPEC and runnable examples
when the behavior is verified. For this documentation slice, check the
diff and architecture link.
