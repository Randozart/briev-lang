---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T20:41:47+01:00"
timezone: "Europe/Amsterdam"
status: "in_progress"
baseline_commit: "514e5f6a8b3b8adb3cb62d7b04783074c179ac1b"
supersedes: []
superseded_by: []
related: ["2026-12-16-201456-native-web-boundary.md"]
---

# benchmark-reader

## Purpose

Parse and render the GitHub benchmark report through Briev. Continue native-web-boundary stages 3 and 4.

## Approach and alternatives

Add bounded byte scanning primitives in stdlib. Keep README grammar in site Briev. Use typed rows, literal text and validated links. Preserve static snapshot and details wrapper. Compare with existing JS before retiring runtime JS.

Keep the build-time JS snapshot for offline use and independent comparison. Reject this migration if rendered values differ or refresh loses disclosure state.

## Scope and documentation

Cover std/text_scan, web controls and host boundary docs in briev-lang. Cover report.bv, updates.rbv, report-view.html, generated pages and build checks in Briev-Site.

## Verification

- Check native and compiled web fixtures for malformed input, row and score parity, offline and browser interaction. Run site and library gates. Logs ~/.cache/bad-opt/reader.

## Results and evidence

Native prototype read 44 workloads. Chromium prototype scored 25 Briev wins, 14 C wins and one tie. Full integration verification pending.

## Change history

- 2026-12-16T20:41:47+01:00 — Plan created before implementation.
