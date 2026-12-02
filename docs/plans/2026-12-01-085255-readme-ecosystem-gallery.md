---
schema: "codex-work-plan/v1"
created_at: "2026-12-01T08:52:55+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "aa5ed14c0df5713e269c4d53dad235e6c4e1fb3e"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-11-29-170726-readme-briev-program-screenshots.md"]
---

# readme-ecosystem-gallery

## Purpose

Show a readable source capture for every extension in the README ecosystem and explain the indentation profile.

## Approach and alternatives

Retain the mascot, file icons and copyable counter. Use the repository editor grammars and theme for live source, with one capture per filename format. Use a labeled hex view for compressed Beastpack data. Check full-file scopes before cropping to avoid loss of syntax context.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Root README and screenshot assets. No language or editor grammar change is expected.

## Verification

- Check all excerpt scopes and image legibility, verify source links and compile or parse representative examples where the current compiler supports it, and check the staged diff.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-01T08:52:55+01:00 — Plan created before implementation.

- 2026-12-01T08:56:13+01:00 — Use the active Kanagawa Wave Aetherskiff theme with a capture-only macro accent. Live TextMate tokenization of counter.rbv showed that the checked-in grammar only enters HTML after an anonymous render header. Correct the shared grammar to recognize render Name and keep nested tag openings distinct from their attributes. Verify the rule with the extension gate and tokenize the actual counter before capturing it.

- 2026-12-01T08:59:01+01:00 — Implementation includes 13 captures in the active editor palette, one compressed Beastpack hex view produced by the serializer and round-tripped, and a regression probe for the named render header. Rendered with the installed VS Code TextMate and Oniguruma modules; rasterized the resulting styled tokens locally. Build or parse the selected examples, run the extension validator, quick compiler gate, complementary library sweep, build, scoped Praetor and offline README link check. Verification logs are local in /tmp/briev-gallery-20261201/.
