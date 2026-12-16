---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T23:16:26+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "29478eceefb381b402972169241674d7b1d0c554"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-231249-rbv-document-publishing.md"]
---

# rbv-unicode-render-body

## Purpose

Repair #266 so render attachment markup accepts UTF-8 while invalid Briev source still has a located error.

## Approach and alternatives

Make the render body a raw-markup lexical region, preserve the original bytes and report the closing boundary to the parser. Keep Briev tokens and spans outside the region on the ordinary path. Probe formatted sources and tracked render attachments before selecting the shared lexer entry.

- A global Unicode fallback would admit invalid code and still run Briev string and comment rules over HTML. An RBV-only source rewrite would miss render declarations in imported components and could shift diagnostics.

## Scope and documentation

Lexer/parser handoff for render attachments, source diagnostics, SPEC §21.2 and regression coverage. Keep the existing render attachment contract.

## Verification

- The ASCII control, literal Unicode and entity versions must build, display the expected text once and retain click behavior. A non-ASCII invalid source token outside a render body and an unterminated body must report the affected location. Run conformance and RBV browser smoke.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-15T23:16:26+01:00 — Plan created before implementation.

### 2026-12-16 — Lexer boundary

At 79ef2df90 the issue fixture still fails in the shared lexer. The
brace-delimited path now carries an opaque markup span and resumes Briev
tokenization at the closing brace. Formatted-source attachments still use
the layout frontend's synthetic braces. Keep the existing parser path for
those tokens. Evidence directory is `/tmp/briev-rbv-266.hN4iSz`.
