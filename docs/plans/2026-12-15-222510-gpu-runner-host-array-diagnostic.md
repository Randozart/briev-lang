---
schema: "codex-work-plan/v1"
created_at: "2026-12-15T22:25:10+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "b495338d39019f43fbeb279078ad5d22f026a7b6"
supersedes: []
superseded_by: []
related: []
---

# gpu-runner-host-array-diagnostic

## Purpose

Resolve the diagnostic option in #260 for host array assignment in the standalone GPU runner.

## Approach and alternatives

Name the unsupported host array operation and direct callers to a native host and typed accelerator import. Supporting host stores here requires a separate host/device ownership and coherence design for resident buffers. Retain the scalar host path.

## Scope and documentation

Standalone runner statement diagnostics, GPU offloading architecture and BUGS.

## Verification

- The baseline standalone PTX build reports assignment to a non-field target after PTX emission. Pin array name, operation, and actionable typed-import workaround in the runner tests. Re-run the baseline source through the CLI and the repository code gates. Update GPU offloading architecture and BUGS.

## Results and evidence

The original standalone PTX reproduction names array a and points to the typed accelerator import. No GPU execution is needed for this diagnostic.

Final verification logs are in `/tmp/briev-entry-259.pagY1Z/`. The quick and
complementary conformance gates use the frozen final checkout.

## Change history

- 2026-12-15T22:25:10+01:00 — Plan created before implementation.
