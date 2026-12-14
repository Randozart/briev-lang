---
schema: "codex-work-plan/v1"
created_at: "2026-12-14T17:01:13+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "e8ea2b2211e8d68107b00275c6e394c17a7a6637"
supersedes: []
superseded_by: []
related: []
---

# runner-and-recursion

## Purpose

Reproduce #248, #226 and #232 against the repaired gate candidate.

## Approach and alternatives

Instrument the rejected expression, prove tail safety before changing cleanup, measure retention independently.

- Silently discarding a host runner or disabling reclamation would violate semantics.

## Scope and documentation

Host runner scalar lowering, native cleanup ordering and focused regression tests. Record changes in BUGS and preserve existing proof constraints.

## Verification

- PTX host build and unsupported-expression control, bounded stack recursion and leakage probes. Recheck quick, full, conformance, build and Praetor.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-14T17:01:13+01:00 — Plan created before implementation.

### 2026-12-14 focused verification

The #226 probe changed from exit 139 to the expected 3000000 under a
1 MiB stack. The #248 build previously rejected a method in a prelude
transaction. The RTX 3060 runner now reached i=64 and the nonzero control
returned b[0]=1 and b[63]=127. Runner and defer suites passed 17 active tests.
For #232 a pre-exit LeakSanitizer probe with stack and register roots
disabled reported 152 bytes at 100, 500 and 10000 iterations. An injected
98765-byte leak raised that to 98917. No growing leak reproduced in that
configuration. Valgrind was unavailable.

The release probes for ws_frame, fsm_dispatch and ring_buffer_runtime had
byte-identical executables and output against the prior candidate. A temporary
Valgrind 3.25.1 with the Nix glibc loader then allowed the original #232
Memcheck experiment. At 100 and 500 iterations there were zero errors, zero
lost bytes and the same 65688 reachable bytes in three blocks.
