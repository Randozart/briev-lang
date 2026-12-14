---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T09:26:05+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "1ad8be0c1c1164c21411fb3ee728179a053cd7f3"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-12-122224-readme-writing-briev.md"]
---

# readme-sensor-dashboard

## Purpose

Show a real Rendered Briev program running beside its source in the opening README.

## Approach and alternatives

Build a self-contained thermal monitor driven by a short reproducible sensor replay. Wire sample advance, threshold adjustment and guarded acknowledgement through .rbv transactions. Capture the compiled browser output after crossing the threshold and pair it with Aetherskiff-highlighted source.

- Use user-advanced samples so the complete alarm sequence is repeatable. Browser probes ruled out a standalone component node in the current compiler: it was lowered as an undispatched transaction, while direct access to component fields from a top-level node failed during emission. Use a guarded member transaction and show the actual implementation.

## Scope and documentation

README, one runnable .rbv example, companion screenshot and this plan. No compiler, grammar, stdlib or architecture contract changes.

## Verification

- Build using the README command. In Chromium verify seed, live trace and threshold changes, the crossing, a failed acknowledgement above the threshold, persistence after the falling sample and successful acknowledgement. Verify capture provenance and links, run quick and complementary conformance, Cargo build and scoped Praetor as applicable. Keep logs in /tmp/briev-sensor-gallery.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-14T09:26:05+01:00 — Plan created before implementation.

- 2026-12-14T09:31:55+01:00 — The replay supports manual steps and continuous play/pause via the browser animation event. The current component binding handles bounded show expressions, so each replay snapshot and threshold guide uses b-show. The screenshot pairs verbatim source excerpts with an actual Chromium capture at 82 C and a threshold of 75 C. Final logs are under /tmp/briev-sensor-gallery.

- 2026-12-14T11:01:55+01:00 — The README example and screenshot are complete. The screenshot and its text link both open the full source. The build command, frontend check, Chromium interactions, mobile layout, image, links and diff passed. Debug and release compilers emitted identical HTML. Cargo build completed with existing Rust warnings. The quick retry passed 4,223 library tests and timed out in integration. The conformance sweep failed on the unchanged lib/std/option.bv and lib/std/posix/syscall.bv, and separate compiler checks reproduced those errors. Evidence remains in /tmp/briev-sensor-gallery. Keep the worktree changes pending while the mixed-change gates are blocked.

- 2026-12-14T11:03:58+01:00 — The author approved publication of the README showcase with the focused example and browser checks. The broader gate outcomes above remain recorded.
