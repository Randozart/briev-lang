---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T15:55:44+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "b4431088aea5baaaf494d13777818d6ea6cd78ac"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-16-133208-rbv-lifecycle-replay-after-boot.md"]
---

# rbv-domcontentloaded-event-spelling

## Purpose

Fix the remaining #294 lifecycle defect found in a real browser.

## Approach and alternatives

Normalize the DOMContentLoaded HTML attribute suffix to the browser event spelling at the window lifecycle binding. Preserve existing custom-event matching and the late replay/once behavior. Exercise source-to-shim lowering so the regression crosses the HTML parser boundary.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- On b5ce7a663 an inline RBV fixture emits window.addEventListener for lowercase domcontentloaded and its DOM counter stays at the boot seed. Verify the fixture in Chromium at normal and forced-late startup, both counters increment from seeded state, then duplicate events leave both counters unchanged. Run web generator tests and the RBV gate.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T15:55:44+01:00 — Plan created before implementation.

### 2026-12-16T15:56:59+01:00 — Reproduced through HTML lowering

The baseline Playwright run observed `interactive`, load counter 11,
DOM counter 20, and zero browser page errors. The test expected 21 for
the DOM counter. The emitted listener used the lowercased HTML attribute
name. Normalize this one lifecycle name when binding to the browser.
The generated-shim unit test now obtains bindings by compiling the view
source, so it crosses the original failing boundary. The SPEC documents
the HTML spelling. Browser evidence is in
`/tmp/briev-followups-89c16d3b0/294/`.

Chromium passed both startup modes on the compiled candidate. Normal startup
entered instantiation at `interactive`, and the forced-late path entered at
`complete`. Both ended with counters 11 and 21 and zero page errors. Repeating
the events did not change either counter. All 35 web-generator tests and the
available RBV gate checks passed. The gate's generic browser smoke still
skips when the full Chromium binary is absent, so the lifecycle fixture
used the installed Chromium headless shell directly. The glue Praetor check
reported the same diagnostic signatures as the baseline.

A second Chromium fixture held the mocked HTTP response until the page
showed a nonzero request handle. After release, the completion handler
rendered HTTP 200. A repeated load event left the request count at one.
This exercised the original issue with real emitted Wasm and the host
transport from the frozen baseline source.
