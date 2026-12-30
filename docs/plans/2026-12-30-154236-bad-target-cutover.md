---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T15:42:36+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "4eba74c06be56ddace7e2b85055d02b449be6965"
supersedes: []
superseded_by: []
related: ["briev-lang CORE-03 / 2026-12-30-100347-bad-v2-implementation.md"]
---

# bad-target-cutover

## Purpose

CORE-03. Require target blocks with colon rows and explicit inline width parameters. Migrate compiler-owned sources and consumer fixtures.

## Approach and alternatives

Retain existing row selection and ABI lowering. Normalize an entire single-block definition to existing branch IR. Reject orphan and legacy selectors instead of guessing ownership. Use independent consumer branches to avoid switching active deployments.

A compatibility alias would simplify independent releases but retain ambiguous ownership. Qualify all three worktrees together before integration.

## Scope and documentation

Compiler parser, AST comments, BAD backend diagnostics, standard library, park and portable sum, GPU fixture, SPEC §20.1, Learn, architecture docs and editor grammar. Keep script widths separate from strict label dispatch. The park frame checker refuses native rows and friendly aliases. Keep a checked entry stub and explicitly scope the bound to it. Verify the nonreturning park routine by execution.

## Verification

- Compare baseline and migrated assembly on CPU families, raw golden and all BAD tests, malformed delimiters and ownership, width selection and duplicate selectors. Run quick, conformance, build, Praetor delta, determinism, matrix, links, grammar, consumer round trips and generated site preview. A changed portable sum or accepted legacy row defeats the migration.

## Results and evidence

cargo build --locked, cargo clippy --locked -p briev-compiler --all-targets, BAD integration tests including ignored, scripts/gate.sh quick, complementary conformance_sweep via nextest, full ll_determinism_check and toolchain_matrix, node syntax-highlighter/validate_grammars.mjs. Check Praetor against baseline, offline links, staged diff and secrets. Keep logs outside Git under the private BAD stage5 evidence directory.

## Change history

- 2026-12-30T15:42:36+01:00 — Plan created before implementation.

- 2026-12-30T16:03:02+01:00 — The site preview caught an unhighlighted target block under BAD-005. Mark this SPEC code fence as BAD, preserving its bytes. Verify with a full regenerated site and offline links.
