---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T14:01:02+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "31452c62b8f72356d0a58d103b8073891a9530a9"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-131227-hir-operand-port-and-frontend-inventory.md", "docs/plans/2026-11-30-233021-plugin-scheduler-ownership.md"]
---

# shared-typed-plugin-boundary

## Purpose

Give build, plain check and test one Typed plugin boundary after lifecycle monitor synthesis, and reject dangling references before later analysis or emission.

## Approach and alternatives

Keep the first type check for Typed reflection, defer proof-driven guard erasure until after callbacks, and run the existing checker again when callbacks edit the program. Refresh the type universe on the edited path. Mark compiler-generated monitors so only their authored contract syntax requirement is exempt. Move build analyses and Silicon checks to the resulting program. Preserve target and package policies.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- On baseline 31452c62b, demonstrate the missing callback and dangling helper divergence. Test lifecycle visibility, a legal Parsed deletion and a legal Typed edit, deleted callee diagnostics and retained guard behavior. Run plugin_pipeline, quick, complementary conformance, build, and Praetor against the changed directories. Compare generated native LLVM IR with the no-edit baseline. Evidence /tmp/briev-typed-boundary.DCD6uP.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-15T14:01:02+01:00 — Plan created before implementation.

## 2026-12-15 design decision

Reuse the typechecker on successful AST edits. The local VITRIOL model
Lapis Occultus recommended tracking edits and retaining stable provenance
for synthesized monitors. Its incremental-check suggestion requires a
dependency model that is still being designed. Whole-program revalidation
on the edited path uses the existing name resolver, including overloads,
foreign bindings, closures and generated calls. The no-edit path consumes
the first check's guard proofs and skips the second check.

Make the authored-contract exception a compiler-generated modifier with no
source spelling. It travels with each monitor through plugin edits. Guard
proofs cross the Typed boundary as a result of a particular typecheck, and
proof-driven erasure happens only after the stage succeeds. Later analysis
sees the checked result. Typed plugins may observe inferred signatures and
lifecycle monitors. The call diagnostic can identify an enclosing callable
and the rejected invocation. Exact call offsets require source provenance
because AST calls do not carry spans.

The debug baseline reproduced a separate HIR/AST mismatch on a bare
lifecycle `endprogram`: HIR hoists an empty swan song while AST retains
the guard. The lifecycle regression must pass the default HIR debug path.
Keep the terminating guard when extraction yields no executable payload.

Update the Typed phase contract in the IR architecture guide, record the
frontend and swan-song defects in BUGS.md and correct the lifecycle helper's
stale ordering comment. A second check on an observation-only callback,
changed no-edit IR, an accepted dangling call, or a stale proof lowering a
guard after a plugin edit falsifies the proposed boundary.

## 2026-12-15 implementation amendment

Generate lifecycle monitors before the first check so the guard is typed
even on the no-edit path. The compiler-only marker preserves the authored
contract check in both the typechecker and the Silicon validator. A
no-edit build on the native generic fixture must still emit identical IR.

On the baseline, replacing `LIMIT = 1` with `LIMIT = 0` during Typed
left `checked` emitting a constant return with its now-reachable trap
missing. The regression checks for the trap inside the emitted function.
The lifecycle probe also reproduced the empty-swan-song debug mismatch
with default HIR enabled. Focused coverage lives in
[`plugin_pipeline.rs`](../../tests/plugin_pipeline.rs).

Final checks use the repository quick gate with the existing package cache,
complementary conformance, a locked build, the focused plugin and HIR
parity tests, LLVM emitter parity and determinism, and Praetor comparison
against the source and tests directories at baseline. Keep logs and source
fingerprints under `/tmp/briev-typed-boundary.DCD6uP`.
