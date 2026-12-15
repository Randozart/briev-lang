---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T07:25:30+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "77f1ce93671356f7fa70ea65c55abcc371762838"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-14-225220-process-global-ownership.md"]
---

# native-loop-value-and-ownership-triage

## Purpose

Repair #255 and establish current ownership and stack-overflow evidence for #232, #254 and #256.

## Approach and alternatives

Treat the emitted plain-global store as the source of truth, matching the existing state-field branch. A store-to-load forwarding cache keyed by name cannot survive control flow or mutation through another call without a validity proof. LLVM may forward when dominance and memory effects permit it. Use measured live-memory and Memcheck controls for the ownership cases. Keep #256 open until a linked executable actually retains a large frame.

- 2026-12-15 amendment before #256 changes. The linked binary crashes at an 8 MiB stack limit when the 16 MiB array is filled across a runtime loop then read at a runtime index. Use private static storage for large hosted executable state, keeping stack allocation for small state and existing library and bare-metal ownership. A runtime heap allocation would add allocation failure and exit lifetime obligations to inherently process-scoped storage. Use a 1 MiB conservative stack-allocation ceiling for this aggregate. Verify the entire initialized array is accessible under the same constrained stack and review IR for the storage choice.

## Scope and documentation

Change the shared AST/HIR plain-global assignment branch and add a linked regression. Record the failure and rationale in BUGS.md and the LLVM memory architecture notes. No source-language or layout contract changes.

## Verification

- On 77f1ce936 both emitters return stale r=0 g=1 and reject the second #255 fixture for non-dominating SSA. Verify both issue reproducers, loop zero/multiple iterations and both emitters through linked runtime output. Run repository gates and cross-target IR checks for codegen changes.

## Results and evidence

The #232 reproducer prints done at 50,000 iterations under a 32 MiB address-space cap and Memcheck reports zero lost bytes at 100 and 500 iterations in both emitters. #254 still loses 24 direct and 128 indirect bytes in both emitters. The single-array #256 probe runs at an 8 MiB stack limit with the default optimized link, despite showing a 16 MiB State alloca in unoptimized IR.

## Change history

- 2026-12-15T07:25:30+01:00 — Plan created before implementation.

- 2026-12-15 — #255's original reproductions now agree in both emitters:
  `r=2 g=2` and `r=3 g=3`. In the first program the two positive links
  both advance the count, as confirmed by tracing indexes 0 and 3.
- 2026-12-15 — #256 reproduces at an 8 MiB stack limit when the optimized
  binary retains the array. Add a linked regression with runtime write
  and read indexes so LLVM cannot remove the test's aggregate.
