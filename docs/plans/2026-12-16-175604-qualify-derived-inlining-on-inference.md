---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T17:56:04+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "4f27168602aac560869a1d60cf98bba250ca2a16"
supersedes: []
superseded_by: []
related: []
---

# qualify-derived-inlining-on-inference

## Purpose

Record #277 downstream acceptance for the default inlining decision.

## Approach and alternatives

Inspect linked machine code and execute unmodified downstream decoder workloads, because intermediate IR precedes LTO. Keep the existing automatic inlining decision. The previous accessor microbenchmark isolates overhead; the downstream check verifies program results and linked absence of calls.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Record exact revisions, inspect linked binaries, and run the q13 end-to-end output oracle. Check Markdown references and git diff.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T17:56:04+01:00 — Plan created before implementation.

## Downstream results

Briev `4f2716860` and briev-infer `edd982b` built the unmodified
`a3r_decode.bv`, `q12_decode2.bv`, and `q13_e2e.bv`. The two decoder
programs exited zero and printed the decoded values. The third program
imported the motivating `q35lib` workload, exited zero and emitted IDs
11751, 13, and 198 with `E2E_OK=true`.

The emitted LLVM IR still contains calls before native LTO. The linked
disassembly has zero calls to `ld1` and `ld2` and no bodies with those
names. The earlier isolation experiment in the
[provenance plan](2026-12-16-145338-pointer-offset-reclamation-provenance.md)
provides the matched leaf benchmark. This run establishes linked output
behavior for the reference workload. Keep timing claims tied to the
separate matched benchmark. The explicit syntax and inlining explanation
requests remain design questions under the
[language decision](../architecture/language-decisions-2026-12-16.md#derived-inlining-for-leaf-accessors).

Runtime output and disassembly are under `/tmp/briev-open-work/277-infer/`.
