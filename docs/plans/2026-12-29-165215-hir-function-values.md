---
schema: "codex-work-plan/v1"
created_at: "2026-12-29T16:52:15+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "666a209a8e157dd4afc843f11692cdf3ad409351"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-29-161657-borrowed-member-dispatch.md"]
---

# hir-function-values

## Purpose

Resolve proven local function aliases and move resource reads onto lexical HIR.

## Approach and alternatives

Use declaration keys for function-valued lets with unique named initializers, retaining conservative signatures on mutation, opaque input or collisions. Test direct and forwarded effects and shadowed global reads. A missed write or lost global read falsifies the change.

- Resolving by spelling alone confuses callbacks and free functions. Never narrow mutable or escaped aliases without proof.

## Scope and documentation

HIR facts, pointer safety and resource effects, tests, BUGS, architecture and roadmap. Preserve existing guard and alias rationale. No syntax changes.

## Verification

- Baseline red probes, pointer tests, Praetor deltas, cargo build, quick, conformance, full, links and frozen checks in ~/.cache/briev-fn-666a209a8.

## Results and evidence

The baseline rejected the safe alias and counted a shadowed global (red).
The old single-root read scan reported no parameter reads after a guarded
rebind (read-red). The native probe emitted undefined @g with disjoint
arguments (native). Both routes now return and mutate correctly. The 55
focused cases (p3) include direct and transitive read roots, duplicate
names, shadowing, mutable aliases and the two native runs. DeepSeek V4.1
Flash reviewed the uniqueness and invalidation conditions.

Only call-only aliases in outer free bodies are projected. Opaque reads,
general callback targets, nested alias declarations, writes and region
analysis remain migration work. Rechecking an edited program costs an
additional frontend pass. No speed claim. See [HIR authority](../architecture/hir-authority.md).

Final checks use cargo build, bash scripts/gate.sh quick,
cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)' --no-tests fail,
bash scripts/gate.sh full, Praetor directory deltas and offline Lychee.
Keep logs and frozen hashes at the location above.

## Change history

- 2026-12-29T16:52:15+01:00 — Plan created before implementation.
- 2026-12-29T16:55:00+01:00 — The disjoint native control produced invalid
  IR calling undefined @g (native). Extend the fix to materialize proven
  direct calls for consumers after checking. Require exact AST round-trip,
  no escaping or mutated alias and an unambiguous free target. Verify both
  emission paths execute and preserve the write. Avoid new closure ABI rules.
