---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T17:31:55+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "ef9edab7dc8287bf63f4389159d6cd0ec8ff0fad"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-26-155304-native-readiness-and-proof-roadmap.md"]
---

# blood-performance-baseline-probes

## Purpose

Establish a build-latency baseline for the first Blood-inspired experiments.

## Approach and alternatives

Use phase timings on a multi-module Briev check and the repository Cargo feedback harness on a clean archive.

- A single build time would combine import resolution, typing, HIR and linking. Retain the phase timings so they can be compared separately.

## Scope and documentation

Read-only timing probes and their dated evidence. No compiler, diagnostic or runtime contract changes.

## Verification

- Check exit status, tool identity, phase logs, alternating-run medians and related document links.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-26T17:31:55+01:00 — Plan created before implementation.

## Briev frontend pilot

At checkout `ef9edab7d`, use the existing release `brievc 1.0.0`
binary (SHA-256 `a5f1e99977b8a73cb792132125c418c05e116085dc251eb752bfc2669d0c1bef`).
The binary's exact source revision was not independently established.
Copy the stdlib into scratch and run
`BRIEV_PHASE_TIMINGS=1 brievc check <scratch>/auxv_gate.bv --stdlib-path <scratch>/lib`.
Keep the entry fixture unchanged. In the copied auxv module, alternate the
original page-size argument in `process_units` with
`AUX_PAGE_SIZE + 0`. That changes a private body expression while
preserving its public signature and value. Both variants passed each
check. Run seven pairs with alternating order. Treat the first pair as
warmup and report the remaining six per case. The host was shared.
[Entry fixture](../../tests/fixtures/load/auxv_gate.bv) ·
[Edited module](../../lib/std/os/auxv.bv)

| Median duration | Original | Edited |
|---|---:|---:|
| End to end | 117.3 ms | 117.2 ms |
| Import resolution | 33.816 ms | 33.748 ms |
| Typing | 60.429 ms | 59.721 ms |
| Final HIR lowering | 1.254 ms | 1.248 ms |
| Final HIR annotation | 2.633 ms | 2.631 ms |
| Final HIR verification | 0.933 ms | 0.950 ms |
| Final typed HIR verification | 1.964 ms | 2.018 ms |

Warm elapsed ranges were 116.5–121.9 ms and 102.5–121.1 ms respectively.
The edited check still spends most of its time in typing and import
resolution. A cache limited to final HIR validation would have little
room to improve this fixture. Use a larger import graph before choosing
the incremental boundary. Add an exported contract edit and an added
import candidate when testing a resident implementation. No incremental
reuse was enabled.

## Cargo measurement

Run the existing clean-archive feedback harness with two build jobs.
Its four subprocess wall times distinguish clean, unchanged, CLI-only
and analysis-module edits. Cargo's per-unit timing report can locate a
slow unit. A separate linker timing probe is needed to attribute time
inside that unit. The test runner's execution duration measures
neither Rustc frontend time nor link time.
[Measurement harness](../../scripts/measure_cargo_feedback.py)

The clean-archive pilot completed at `ef9edab7d` with Rust 1.94.1 and
two build jobs. The clean build took 192.53 s, the unchanged build
0.40 s, the CLI whitespace edit 1.73 s and the analysis whitespace edit
16.42 s. This is one run on a shared host and some of it overlapped
worker builds. Confirm with repeated analysis edits on an otherwise
idle host before comparing to the earlier 13.72 s median. The current
harness deletes its temporary Cargo timing report after measuring
wall time. For the next profile, retain the per-unit report and measure
the linker invocation before proposing a Rust crate boundary change.
