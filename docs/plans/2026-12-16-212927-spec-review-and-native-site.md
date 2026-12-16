---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T21:29:27+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "aef52521bea2131433bbb37a503d208937064d82"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-201456-native-web-boundary.md"]
---

# spec-review-and-native-site

## Purpose

Review the language contract together before using it as the acceptance baseline for a Briev-built documentation site.

## Approach and alternatives

Review the SPEC in dependency order. Separate semantic decisions from editorial repairs. Migrate one website build step at a time with the existing builder as a comparison.

- A compiler dump would freeze accidental behavior. A wholesale rewrite would lose stable references and obscure changes.

## Scope and documentation

SPEC, syntax reference, tutorials, conformance fixtures and subsequent Briev-Site build tooling. Planning only today.

## Verification

- Check all 25 chapters are assigned, compare shipped and committed inputs, verify plan links. Future changes require the gates below.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T21:29:27+01:00 — Plan created before implementation.

## Review baseline and first conversation

The deployed SPEC at language e06179b14 and site 17620ca matches the release
artifact byte for byte. At aef52521b the 5,576-line draft still says
2026-08-05. The intervening SPEC diff is confined to §21 authored heads.
The date alone cannot establish feature status. spec/INDEX.md flags its own
section references as stale. Recheck HEAD and the published revision at each
session. Leave concurrent compiler work alone.

First decision for the author, still open. Should a reader be able to infer
that every unmarked feature works today on every supported target?
My recommendation is to keep the target language contract authoritative
and display dated implementation coverage beside it. Label proposals
explicitly as non-normative. Unknown coverage stays unknown. Avoid two
independent specs that can disagree.

Pilot with §1 and §25. §1 requires explicit rejection of unimplemented
staged features. §25 allows already-conforming subsets. Test the wording
against a program using only the supported subset and one crossing its
boundary. Proposed rule for discussion — accept the former, diagnose the
unsupported operation in the latter, never approximate its semantics.
Then use §21 authored heads as a real example of how a feature graduates.
Compare a valid title and duplicate titles in bundled and split output.

## Joint review sequence

| Round | Sections | Question or concrete witness |
|---|---|---|
| 1 | 1, 25, 23 | What is promised, what must be diagnosed, how is support demonstrated? |
| 2 | 2, 3, 24 | Which guarantees span dialects? Trace a one-line script through prelude injection, .f and explicit program boundaries. |
| 3 | 4–8 | Which source forms are canonical? Check delimiters after braces, declarations, imports and entry points. |
| 4 | 9–13 | Trace a guarded node, a hold law, failure, triggers and sync with mutually exclusive guards. |
| 5 | 14–17 | Trace ownership, effects, compound assignment, numeric rules, byte slicing and frame access. |
| 6 | 18–20 | Distinguish compile-time work, foreign boundaries and BAD generic operations from target-specific escapes. |
| 7 | 21, 22 | Exercise RBV document metadata, rendering and data declarations. Revisit each profile from §3 against its actual target evidence. |

For each round I bring a short passage, a minimal accepted and rejected
example, evidence from implementation/tests and one decision at a time.
The author decides intended behavior where evidence conflicts or is silent.
Record section, current claim, observed revision/target, proposed wording,
decision, fixture and remaining uncertainty in dated follow-ups. Keep
implementation bugs distinct from stale prose. Preserve historical rationale.
Do not declare a rule supported from parsing alone.

After each agreed batch, check the SPEC, index, quick reference, master syntax
reference, Learn Briev, examples and highlighter for affected claims. Keep
anchors stable or map old links. Run relevant positive and negative fixtures,
interpreter/backend comparisons and required proof or device checks.
Run repository quick, complementary conformance, build and Praetor for code
changes, plus required full gates before publication. Verify all normative
examples have fixture coverage or an explicit open gap. Review version and
date policy, then rebuild and check all published chapters and downloads.
Publication is a separate decision.

## Following the review — native website build

Use a verified language revision and a frozen site checkout. Capture the old
build, its route and source manifest, theme behavior and cold-load timing.
The current comparison starts at 107 pages, 265 highlighted listings, 55
examples and 44 benchmark rows. Derive counts anew when content changes.

1. HTML and metadata. Start with one generated page. Use authored RBV head
   entries where supported. Test text, quoted attributes, links and Unicode
   with hostile input. Retain the host boundary for browser operations.
2. Highlighting. Consume compiler vocabulary and BAD configuration. Compare
   token classes across dialects, comments, strings and malformed snippets.
   Removing markup must reproduce the original code exactly.
3. Markdown. Inventory the actual marked features used. Compare heading IDs,
   tables, fences, links, lists, embedded HTML policy and escaping on every
   chapter. Fall back to the existing builder until differences are reviewed.
4. Generation. Move route enumeration, page composition, assets, source pairs,
   sitemap and discovery to a Briev CLI. Keep site policy in Briev-Site.
   Extract reusable stdlib APIs only where independent callers demonstrate
   the same contract. Do not assume four new modules are necessary.
5. First paint. Separately measure a cold mobile visit with persisted themes,
   slow WASM, blocked storage and script-disabled navigation. Keep the early
   theme script if the replacement flashes the wrong palette or blocks use.

At each step compare clean builds, run npm test and check-benchmarks.mjs,
exercise Chromium and Firefox, verify canonical URLs, accessible controls,
source downloads and offline fallback. Compare a second build for determinism.
Reject a replacement if it changes semantics, loses content, introduces unsafe
markup or needs a site-specific compiler exception. Retain the previous
builder until equivalent output and rollback are demonstrated. Record future
verification logs outside the repositories under ~/.cache/briev-spec-review.
