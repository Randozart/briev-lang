---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T22:18:55+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "b495338d39019f43fbeb279078ad5d22f026a7b6"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-115943-hir-authority-and-native-stability.md"]
---

# name-independent-entry

## Purpose

Resolve #259 according to the owner: a Briev declaration named main has ordinary function semantics, including with default plugins.

## Approach and alternatives

Remove name-based script entry synthesis. Preserve flat executable scripts and explicit entries. Migrate shipped runnable main-only sources to explicit beginprogram entries while preserving their return and observable behavior. Keep the LLVM process ABI symbol collision handling.

- Special-casing the termination warning would preserve implicit main execution and contradict the entry contract.

## Scope and documentation

Default Parsed script plugin, SPEC and language/agent references, native fixtures and examples, BUGS. Explicit function term and process endprogram retain their existing meaning.

## Verification

- With b495338d3 a parameterless main gets a script_main wrapper. Test declaration-only main and other names, a regular explicit caller and exit status, flat scripts with declarations, and existing native/CLI controls. Run per-commit quick, conformance, build, Praetor, determinism and AST/HIR parity, then full if publishing shared analysis changes.

## Results and evidence

The focused native and CLI suites passed 24 cases. A declaration-only main produced no output; the explicit flat script called it and exited 9. AST/HIR and determinism checks passed on the first release build.

Final verification logs are in `/tmp/briev-entry-259.pagY1Z/`. The quick and
complementary conformance gates use the frozen final checkout.

## Change history

- 2026-12-15T22:18:55+01:00 — Plan created before implementation.
