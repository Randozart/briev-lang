---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T20:14:56+01:00"
timezone: "Europe/Amsterdam"
status: "in_progress"
baseline_commit: "60d79931b0fcf13342bbb81cd32f38d42dabe634"
supersedes: []
superseded_by: []
related: []
---

# native-web-boundary

## Purpose

Move reusable policy into Briev and use native HTML for browser interactions.

## Approach and alternatives

Start with document keys and Source popover. Preserve a minimal early theme script and static benchmark fallback. Avoid site-specific compiler or host features.

Keeping both the JS regex and the Briev validator risks drift. Keep only the Briev grammar, with exception handling at the DOM boundary. Native popovers avoid duplicate event and focus management.

## Scope and documentation

The public controls.bv functions retain their contracts. The host implementation in controls.js now receives validated suffixes. See the web host boundary decision record in briev-lang. In Briev-Site, index.rbv owns the Source interaction and assets/theme.js only sets the initial palette.

## Verification

- Node, compiled WASM, compiler quick plus conformance, site build and Chromium checks. Evidence ~/.cache/bad-opt/native.

## Results and evidence

Stages 1 and 2 implemented locally. Stages 3–5 remain open. See the dated checks below.

## Change history

- 2026-12-16T20:14:56+01:00 — Plan created before implementation.

## Migration sequence

Baseline is briev-lang 60d79931b and Briev-Site 5ba75fe. The compiler emits
the WASM loader and host imports. Count authored application scripts
separately from generated glue and build tools. Keep existing APIs and
source downloads stable. Each step can ship independently.

1. **Validate document keys in Briev.** Keep root_data_get/set signatures
   and fallback semantics. Reject invalid ASCII suffixes before crossing
   the host boundary. Pass literal values only. Keep option eligibility,
   selection and radio grouping together in the DOM to avoid a host call
   per option. Test empty, uppercase, punctuation, non-ASCII and normal keys
   through compiled RBV and check no invalid write reaches the DOM.
2. **Use native Source menus.** Replace document click/keydown listeners
   with HTML popovers. Test pointer dismissal, Escape, focus, mobile bounds,
   and source links with scripting disabled. Preserve access in browsers
   without popover support. Keep the early theme read until a cold-load
   comparison shows no flash with delayed WASM or blocked storage.
3. **Parse benchmarks in Briev.** Extract a pure .bv parser over the marked
   README section. Validate metadata, commit and report paths, six cells,
   row limits and MATCH-only scoring before publishing a result. Compare
   native and WASM outputs with benchmarks.mjs on current, malformed,
   oversized and hostile fixtures. Treat missing data as a failed refresh.
4. **Render benchmarks in RBV.** Bind typed rows through b-each and b-text.
   Keep the dated static snapshot until a complete successful refresh.
   Compare all 44 current rows, counts and links. Preserve disclosure,
   keyboard focus and horizontal scroll. Exercise offline, delayed, rejected
   and duplicate responses. Remove the observer and runtime benchmarks.js
   only after parity. Never inject untrusted HTML.
5. **Revisit first paint and build tools.** Prefer CSS and generated markup
   where possible. Measure first paint on a slow device before removing
   the small preference bootstrap. Treat Markdown, highlighting and the
   site generator as a separate build-time migration. Require stable URLs,
   escaping, canonical metadata and all page/source pairs before replacement.

Stop a migration if it changes observable state, exposes untrusted markup,
or requires site-specific compiler behavior. Keep the last working path
and record the smallest missing general capability. No deployment here.

### 2026-12-16T20:35:00+01:00 — First implementation

- tests/web_controls_wasm.mjs checks four valid and eight invalid keys using
  the compiled fixture. Invalid keys produced no host calls. The standalone
  controls test and Praetor checks for all three changed directories passed.
- Briev-Site 1aff1a9 passed 107-page discovery and source checks, 55-example
  Chromium navigation and demo checks, script-disabled Source activation,
  and theme and benchmark regressions. Firefox at 360×800 passed keyboard
  navigation and focus return. Browsers without popover support have a
  focus-based CSS fallback that has not been tested on a legacy engine.
- Compiler quick passed 4550/4550. Local evidence under
  ~/.cache/bad-opt/native includes quick.log, site.log, chrome.log and
  firefox.log. Neither repository has been published as part of this step.
