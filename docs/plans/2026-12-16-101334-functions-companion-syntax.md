# Runnable function syntax examples

Created 2026-12-16T10:13:34+01:00 (Europe/Amsterdam). Baseline daa3fc170.

Bring the runnable chapter 4 example into line with the approved function
syntax already illustrated in the SPEC and tutorial. Use arrowless tail
inference for doubling, arrowless explicit term in a second function,
and call an inferred Void function on both paths. Keep the explicit
contracted recursive function as a control. Preserve the existing stdout
golden by checking the two doubling forms agree before printing.

Keep the proposed work-set and worker-name syntax in the existing design
record. Adding those forms to runnable samples would require compiler
support. Verify Chapter 4 through the example harness, then run quick,
complementary library conformance, and cargo build as required for fixtures.
Use the paired before/after golden as the behavioral baseline.

Related [return documentation](2026-12-16-093218-callable-return-and-iteration-docs.md)
and [execution plan](2026-12-16-093816-open-issue-execution.md).
