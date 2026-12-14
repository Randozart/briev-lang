---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T16:54:37+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e8ea2b2211e8d68107b00275c6e394c17a7a6637"
supersedes: []
superseded_by: []
related: []
---

# remaining-native-gates

## Purpose

Resolve five full gate failures and invalid CI on e8ea2b221.

## Approach and alternatives

Restore independent aggregate. Trace value widths through casts. Check whether HIR fixture supplies declaration facts. Distinguish test literals from emitted IR.

- Avoid lifting width limits, suppressing checks or forcing a shared representation.

## Scope and documentation

CI workflow controls, LLVM pointer widths, HIR ownership and width census. Preserve contracts, architecture, comments and budgets.

## Verification

- Demonstrate original failures, run CI controls, affected binaries, build, Praetor, conformance, quick and full. Store logs in private worktree parent.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-14T16:54:37+01:00 — Plan created before implementation.

### 2026-12-14 focused verification

The baseline full run failed five cases. The focused rerun passed the six
affected suites including wasm parity and the unchanged width ratchet.
Moved reclamation tests out of production literal counts, lowered three
budgets and supplied the missing HIR collection declaration. The workflow
control rejected the nested gates job before repair. All 36 CI controls passed.

The integrated quick run caught a missing Exit entry in wasm-host (4225
passed, one failed). Both termination names now use the single host exit
operation. The interpreter table floor is unchanged.
