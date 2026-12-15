---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T23:12:49+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "1ee56ea13d88a7d1cd89db1bc8ce9044566ac3c3"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-225710-rbv-static-startup.md"]
---

# rbv-document-publishing

## Purpose

Define and implement authored RBV document heads (#267), build-time b-markdown (#269), and opt-in static publishing (#268).

## Approach and alternatives

1. Finish the RBV regression work first. #265 covers static startup, #264
   covers component binding names, and #266 covers Unicode in render bodies.
2. Land #267 with optional authored `<head>` syntax. Parse it with the RBV
   document blocks, validate the admitted elements and attributes with source
   spans, and reuse the normalized entries across both HTML emitters.
3. Land #269 with `b-markdown`. Record file dependencies and reference
   origins during expansion. Keep generated markup outside the runtime
   binding scan. Share heading and link resolution between standalone build
   and publish mode.
4. Land #268 in `brievc web`. Retain the current page identity map and add
   explicit publish destinations for pages, assets, and downloads. Validate a
   staged output tree before replacing the previous publication.

- Reuse attr for plugin metadata and use HTML head syntax for authored document content. Prefer source-origin link resolution over resolving Markdown links from the including RBV document.

## Scope and documentation

SPEC sections 21.1 and 21.4, RBV document parsing and HTML emission, build dependencies and view expansion, folio.toml and brievc web. Preserve existing route and navigation ownership.

## Verification

- Check bundled and split output in Chromium. Exercise duplicate head/title, escaped metadata, literal code and markup, missing Markdown, dependency rebuilds, links and fragments, output collisions, failed publication preservation, and stale output removal. Run the existing RBV gate and per-commit gates.

## Results and evidence

The baseline implements view, style, page identities, and bundled/split
artifacts. It has no authored head, Markdown include, or staged publish
directory. A head that differs by output mode, a Markdown example that
creates a binding, or a failed publish that changes the previous output
disproves the corresponding design.

## Change history

- 2026-12-15T23:12:49+01:00 — Plan created before implementation.
