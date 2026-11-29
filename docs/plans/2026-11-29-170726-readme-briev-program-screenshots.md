---
schema: "codex-work-plan/v1"
created_at: "2026-11-29T17:07:26+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "3526d8f148af311c1fd8a37c3f11a74da04acb9e"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-29-165001-briev-macro-highlighting.md"]
---

# readme-briev-program-screenshots

## Purpose

Show actual Briev programs in the README with the updated syntax colors.

## Approach and alternatives

Capture two short views, one native macro and one Rendered Briev view, using the VS Code grammar and theme.

- Keep the existing copyable README counter and use screenshots for additional source examples.

## Scope and documentation

Root README and image assets. Link to the real source and preserve the authorship and variant sections.

## Verification

- Verify the examples compile, inspect the rendered images, and check all new relative paths and diff whitespace.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-11-29T17:07:26+01:00 — Plan created before implementation.

## Evidence

Built and ran the native value-composite example and built the Rendered Briev counter with the published Briev 1.0.0 compiler and checkout resources. Rendered unmodified source lines with the repository TextMate grammars and Briev Dark theme via Shiki's Oniguruma engine. Confirmed that both the composite declaration and expansion receive the new color. Captured the rendered excerpts with headless Chromium at two device pixels per CSS pixel and visually checked both for clipping and legibility. The README links to the full source and keeps the original plain-text counter available for copying.
