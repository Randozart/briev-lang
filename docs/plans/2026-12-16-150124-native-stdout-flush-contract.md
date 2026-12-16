---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T15:01:24+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "4d48d54c83110e9c3c6c178e2f0821e4f4802e85"
supersedes: []
superseded_by: []
related: []
---

# native-stdout-flush-contract

## Purpose

Document the existing explicit flush API for #279 and verify native pipe visibility.

## Approach and alternatives

Use log_flush_stdout from std/io/logging.bv. Compare a resident process blocked on stdin with and without the call, then release it and check the same output. Keep buffer geometry and print semantics.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Baseline 89c16d3b0. A live pipe must receive the explicit flush while the process waits for input. The buffered control must emit only at exit. Check SPEC and tutorial links and run the paired native test.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T15:01:24+01:00 — Plan created before implementation.
