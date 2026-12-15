---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T22:57:10+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "1ee56ea13d88a7d1cd89db1bc8ce9044566ac3c3"
supersedes: []
superseded_by: []
related: []
---

# rbv-static-startup

## Purpose

Fix #265 so static RBV documents load without a browser startup error.

## Approach and alternatives

Use successful DOM shim generation to decide whether either HTML wrapper needs a bootstrap. Preserve stylesheet links, SSR behavior, split artifact handling and reactive initialization. Generating an empty runtime just to satisfy static pages would add needless client work.

## Scope and documentation

Scope covers the bundled and split HTML wrappers, browser startup in the build command, and the web routing architecture. Static split pages take the ordinary HTML wrapper even with SSR requested.

## Verification

- Baseline both HTML modes for the issue fixture. Add renderer tests and run the compiled static and reactive pages in Chromium over HTTP. Run quick, complementary conformance, build, and the applicable IR and Praetor checks.

## Results and evidence

The release compiler at 1ee56ea13 emitted an undefined createApp call in the bundle and imported a missing shim in split output. Verification logs and browser fixtures are under `/tmp/briev-rbv-265.KBgxR6`.

## Change history

- 2026-12-15T22:57:10+01:00 — Plan created before implementation.
