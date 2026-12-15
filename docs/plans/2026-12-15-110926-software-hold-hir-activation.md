---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T11:09:26+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "0db3127adc2c37071af50a5b33d5c0379fee94b7"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-103108-software-hold-paths-and-typed-storage.md"]
---

# software-hold-hir-activation

## Purpose

Establish maintained Boolean software hold assignments at startup and when private globals activate a guard, and check writes against the current path.

## Approach and alternatives

Interpret supported laws and statement paths once over HIR and project edits to source statements before the shared analyses and legacy consumers. Use initial values for startup and typed writes for activation. Avoid a polling node or either emitter owning the rule. Refuse cases whose storage or effects make enforcement unproven, preserving the existing check for other law forms.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Baseline 0db3127ad prints false on activation and rejects a close-then-clear. Exercise startup, activation before observation, close, conflict, inactive conditional branches and unsupported effects in check/build, both emitter settings, and run quick, complementary conformance, cargo build, and Praetor. Record evidence under /tmp/briev-hold-hir-validation. Update SPEC 9.4.2, BUGS and the architecture reference.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-15T11:09:26+01:00 — Plan created before implementation.

## Implementation boundary

The pass reads HIR global bindings, guards, and statements before checking
contracts. It projects only initializer and body edits to the shared frontend
program. Backend analysis rebuilds HIR and derives its effects from those
edits. This avoids creating IDs for synthetic statements before the normal
lowering owns them. Remove the projection when contract checking and other
frontend consumers can share one HIR program directly.

The first slice covers private file-scope Boolean variables with literal
initializers and guards that are constant or test one Boolean operand. For a
runtime-valued write, the inserted guard reads the updated variable and the
RHS is evaluated once. Ordered branches join facts that both paths establish.
Calls with unknown effects clear those facts. Alias exposure, concurrent
observation, complex write sites and chained assignments require a proof
model beyond this slice. No runtime polling is added.

The baseline compiler at `0db3127ad` printed `false` on activation and
rejected the combined startup and transition fixture. The original cases and
the combined fixture are retained under `/tmp/briev-hold-hir-validation`.
Final logs, gate manifests and review evidence are also written there.
