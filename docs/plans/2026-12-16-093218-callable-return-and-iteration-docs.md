---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T09:32:18+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "9ce34f246827232af2c3e4041423fe41485fe5fc"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-073116-ordered-threaded-eligibility.md"]
---

# callable-return-and-iteration-docs

## Purpose

Clarify optional defn return arrows and contracts, explicit term and tail values, group joins, and counted iteration after the #287 design discussion.

## Approach and alternatives

Keep current behavior in SPEC §9.1, §11.4 and §12.1 and teach it in Learn Briev. Record integer-bound foreach as proposed and distinguish sync group joins from publication guards.

- Requiring every value-producing defn to spell a return arrow would change the existing inference contract.

## Scope and documentation

SPEC and the functions, reactive and patterns lessons. Documentation only.

## Verification

- Run the authored Briev examples and a negative Void-tail control with the local compiler, check Markdown links and diff, and preserve unrelated working files.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T09:32:18+01:00 — Plan created before implementation.

### 2026-12-16 — Current behavior verified

Both arrowless doubling functions printed 42. A native entry called the
Void example with both Boolean inputs and exited successfully. The
explicit Void-tail negative control reported a result type mismatch.
The explicit range printed 0, 1, and 2. A bare integer bound passed
`check` but native lowering panicked, so the SPEC labels that form as
a proposal. Scratch programs and logs are in `/tmp/briev-return-docs.S3KVwM`.
