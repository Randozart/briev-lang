---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T09:40:27+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "0a0ec2bcb986783a98abb7e05b2f1506a21f0ef3"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-093816-open-issue-execution.md"]
---

# test-runner-fixture-env

## Purpose

Deliver the per-file ENV portion of issue #283 through brievc test.

## Approach and alternatives

Parse ENV key/value pairs with line-specific diagnostics, preserve the literal value, and apply them to the executable and explicit RUN build via Command::envs. Duplicate keys use the last assignment, consistent with process environment overrides.

- Mutating the parent process would introduce shared state and cross-fixture leakage. Apply overrides on child commands and retain inherited defaults for other keys.

## Scope and documentation

CLI fixture directives in src/test_runner.rs and its existing integration suite. No Briev grammar or SPEC change. The runner module directive reference records compatibility and values. Timeout and reactor tracing remain separate.

## Verification

- Exercise env-driven inline goldens, isolation across sibling fixtures, duplicate keys, invalid assignments, and ENV on the existing RUN-linked archive test. Run cargo test --test tier2_test_runner, scripts/gate.sh quick, library conformance, cargo build, and Praetor for affected source directories. Preserve logs in /tmp/briev-tooling-evidence.

## Results and evidence

The runner module documents literal values, duplicate keys, and inherited
defaults. The integration suite covers an explicit RUN build finding a
private archive through a fixture-provided library path.

The prior release binary failed the overriding and empty-value goldens,
passed the inherited control, and accepted the malformed fixture. The
focused suite passed all three integration tests with the implementation.
Keep the final focused, build, quick, conformance, and Praetor results in
`/tmp/briev-tooling-evidence` and the coordinator's gate logs.

## Change history

- 2026-12-16T09:40:27+01:00 — Plan created before implementation.
- 2026-12-16T09:42:00+01:00 — Implemented executable and explicit RUN overrides. The timeout portion of #283 remains open.
