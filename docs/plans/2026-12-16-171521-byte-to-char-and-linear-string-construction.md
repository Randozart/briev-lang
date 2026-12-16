---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T17:15:21+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "c6334b6d3740101c7fdc7d63cfd91f5f57fa27a3"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-093816-open-issue-execution.md"]
---

# byte-to-char-and-linear-string-construction

## Purpose

Qualify #286 scalar byte conversion and efficient StringBuilder construction.

## Approach and alternatives

Use the existing checked int_to_char conversion with a low-byte mask. Document the existing builder for known UTF-8 bytes separately from scalar mapping. Establish invalid UTF-8 behavior and source lifetime before adding a span-based constructor.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- The baseline native low-byte control returned 255, 0, 255 for -1, 256, 255. Add a 512-byte builder control using length and exact output, compare both native emitters, and check invalid UTF-8 and lifetime separately.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T17:15:21+01:00 — Plan created before implementation.

## Reproduced controls

DeepSeek proposed a total scalar mapping through `int_to_char(n & 255)`.
The existing compiler discharged the conversion precondition and ran the
low-byte controls. A separate 512-append program used
`append_str_in_place` and `into_string`; both native emitters returned
the exact 512-byte result. The builder grows geometrically and performs
one final copy. This exercises the implementation that avoids repeated
whole-string concatenation. Pin those entry points in the tutorial
before proposing a new constructor. Arbitrary UTF-8 input still needs
an explicit validation and failure policy.
