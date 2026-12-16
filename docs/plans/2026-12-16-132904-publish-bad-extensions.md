---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T13:29:04+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "061d5a1b4c3ee663cea796960755632333a45a8c"
supersedes: []
superseded_by: []
related: []
---

# publish-bad-extensions

## Purpose

Publish tested BAD extensions, tutorial and example from 061d5a1b4 and site e0a6869

## Approach and alternatives

Isolate compiler and spec edits from concurrent work. Build the static site in staging and retain the prior release for rollback. Avoid shipping unrelated local edits.

- Use a separate worktree so unrelated edits to the same specification stay local.

## Scope and documentation

BAD ISA and symbolic lowering, SPEC §20.1, packed sample, Learn Briev lesson 18 and index.

## Verification

- Compiler quick, conformance, parity and matrix, site build and tests, remote HEAD and HTTPS hashes. Evidence in ~/.cache/bad-opt.

## Results and evidence

The live site passed 107-page discovery checks, 55-example browser tests and 500 container file hashes. Local release logs in ~/.cache/bad-opt.

## Change history

- 2026-12-16T13:29:04+01:00 — Plan created before implementation.

- 2026-12-16T14:15:00+01:00 — Updated isolated checkout to 4827611ae after origin advanced. Repeat quick with one test worker after timeout 124. Build runtime binaries before correctness checks.
