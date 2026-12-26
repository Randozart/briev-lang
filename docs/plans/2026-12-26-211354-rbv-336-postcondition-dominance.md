---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T21:13:54+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e77cbc91bc29a48a8b7ae948973fe76c1e93cd51"
supersedes: []
superseded_by: []
related: ["2026-12-26-205955-native-stability-guard-contract-and-application.md"]
---

# rbv-336-postcondition-dominance

## Purpose

Repair the shared callable transaction postcondition block so it reads state valid on every incoming edge.

## Approach and alternatives

Scope scalar state load reuse to dominating values and invalidate the current cache on entry to the shared postcondition block. Use the existing FunctionContext cache boundary. Preserve the convergence checks and all source-level term behavior. A fresh load in the post block must make LLVM verification pass. If a body-local value still reaches the post block, trace and fix that channel before landing.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

The shared callable transaction emitter in src/backend/llvm/emit_toplevel.rs and the existing RBV browser integration suite. Record the LLVM error and the incoming-edge obligation in BUGS.md. No SPEC behavior changes.

## Verification

- Build the #336 control in both emission modes. LLVM must reject the original module, then accept the repair. Run Chromium for skipped guard, met guarded term and unmet guarded term, and run the prescribed repository gates before committing.

## Results and evidence

The public #336 source fails LLVM verification in both emission modes.
Replacing the non-dominating operand with a fresh load in the shared
post block passes LLVM verification. The compiler repair passes the
same verifier checks and the Chromium regression in both modes. GLM
suggested positive and negative counts. The regression also exercises
a skipped guard and checks the observable value after each click.
Logs and negative IR are in the local cache directory briev-205955.2P4PZR.

## Change history

- 2026-12-26T21:13:54+01:00 — Plan created before implementation.
