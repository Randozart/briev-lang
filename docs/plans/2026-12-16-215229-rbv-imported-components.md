---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T21:52:29+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "2ff7ee277745e3ab4e845aeeb3108a1f453e57c0"
supersedes: []
superseded_by: []
related: []
---

# rbv-imported-components

## Purpose

Show the existing reusable RBV component workflow from issue #288 and isolate its diagnostic gap.

## Approach and alternatives

Use a named RBV import of one object and its render fragment from two independent page files. Existing compilation already succeeded, so preserve the current syntax and reuse the mount path instead of adding a module mechanism.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Build both pages bundled and split with brievc and exercise the guard, instance isolation, reset and unique IDs over loopback HTTP in Chromium. A broken binding must fail and name the missing field. Track incorrect importer attribution separately. Check the SPEC link and record the probe logs under /tmp/briev-next-batch/component-probe.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T21:52:29+01:00 — Plan created before implementation.

- 2026-12-16T21:53:30+01:00 — Both independent builds and both output modes passed in Chromium over HTTP. Guards, reset, unique IDs and mount isolation passed. The broken binding rejected the missing slot and attributed it to the importing page. The shared-module source location still needs to be carried to component validation. Probe sources and browser logs are under /tmp/briev-next-batch/component-probe.
