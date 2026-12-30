---
schema: "codex-work-plan/v1"
created_at: "2026-12-30T14:01:55+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "80468023d4deb4f022ed2c77bc8301fe7a2ffd41"
supersedes: []
superseded_by: []
related: []
---

# bad-script-functions

## Purpose

Deliver BAD-006 semantics and CORE-02 integer definitions, default inline and explicit real calls in standalone scripts.

## Approach and alternatives

Reuse the script allocator with fresh values for every expansion. Preserve strict labeled modules. Use ABI argument registers for explicit leaf calls only. Reject unavailable boundaries instead of simulating a call with expansion.

Preserve private calls to scalar leaves from the entry only. Reject nested machine calls until link preservation and frame rules are qualified. Bound inline depth and total expansion. Reuse typed operands instead of textual macro substitution.

## Scope and documentation

Related [delivery plan](2026-12-30-100347-bad-v2-implementation.md) and [scalar scripts](2026-12-30-125652-bad-linux-script.md). Update SPEC first, standalone adapter and allocator interface, examples, grammar, Learn, architecture docs and roadmap. Exports and namespaces remain staged.

## Verification

- Check native and emulated full results, real call instructions, no frame for inline triple, negative syntax and capture, quick and complementary conformance, Praetor delta, release examples, grammar, links and determinism.

## Results and evidence

Private bad2.l5TbQ2/stage4 logs. Include locked build, Clippy, BAD integration suites, full IR determinism and toolchain matrix, staged secrets and diff checks. A mismatched result, lost real call or unexpected frame in inline triple falsifies the design. DeepSeek Flash reviews proposed live-through and nested expansion tests.

## Change history

- 2026-12-30T14:01:55+01:00 — Plan created before implementation.

- 2026-12-30T14:06:13+01:00 — Machine probes emitted a false raw-register W1 on generated ABI arguments. Mark allocator-owned call bodies symbolic as the existing contract requires. Keep raw labels unchanged. Refuse spilled machine leaves while reload scratch preservation is unqualified. A zero-parameter defn also belongs to strict assembly, so inspect entry ownership before enforcing script RET.

- 2026-12-30T14:08:26+01:00 — Implementation check passed 15 reference tests and 72 mixed executions. Test-only C wrappers observed wide returns from private leaves. Final commands use the five BAD suites including ignored targets, gate.sh quick, nextest conformance_sweep, cargo build and clippy locked, full ll_determinism_check, toolchain_matrix with MovieLens in a private harness, grammar validation, offline Lychee, Praetor delta and staged Gitleaks. Evidence stays in stage4.
