---
schema: "codex-work-plan/v1"
created_at: "2026-11-29T16:50:01+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "fad3c15de32418a0106dd6b8abbedefb1843e884"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-10-17-syntax-highlighter-update.md"]
---

# briev-macro-highlighting

## Purpose

Bring the VS Code highlighter up to date before capturing README screenshots.

## Approach and alternatives

Scope compile-time function and transaction declarations and generic expansion calls using the shared Briev grammar. Refresh confirmed grammar drift and rebuild the tracked VSIX.

- A macro-name allowlist misses user-defined composites and goes stale.

## Scope and documentation

TextMate grammar, themes, grammar checks, extension docs and installable VSIX. Spec section 18 and parser are the read-only references. Preserve prior rationale in grammar and plan history.

## Verification

- Run the grammar gate, check scopes including negation and comments, inspect VSIX contents, and run the project's local code/config gates.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-29T16:50:01+01:00 — Plan created before implementation.

## Implementation and evidence

The starting grammar gate rejected four BEAST tags absent from the serializer. Remove those stale tags and scope the current Briev lexer keywords `approx`, `exact` and `attr`. Macro names and the expansion marker have a dedicated color in both themes. Core and contract-expression rules share the invocation pattern. A normal call, unary negation, inequality and intrinsic call must yield zero macro captures.

Rebuild the existing local VSIX with its runtime dependencies. Verify archive integrity and compare packaged grammars and themes to their source. Run the grammar validator, Cargo build, quick gate and complementary library conformance selection. Local command logs use the `/tmp/briev-highlighter-` prefix. Capture screenshots using the updated extension in a separate README pass.
