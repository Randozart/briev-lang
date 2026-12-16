---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T07:11:19+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "0a156b10ff390970a4beb08edd3ec13801794b1f"
supersedes: []
superseded_by: []
related: []
---

# cuda-prepared-upload-order

## Purpose

Fix #271, intermittent buffer corruption in prepared CUDA execution.

## Approach and alternatives

In a prepared context, stage host uploads in the existing pinned projection mirror, enqueue on the same stream as scalar transfers and kernels, and wait before returning from the port operation. Keep batch submission, graph replay, readback and legacy context handling on their existing paths.

- Disabling batching hides the race and loses batch execution. Changing launch geometry cannot account for failures reproduced with the same 64 by 64 launch. A context-wide wait would affect unrelated CUDA work.

## Scope and documentation

Prepared CUDA C runtime, GPU offloading architecture contract and hardware regression. Record the stream ordering and pinned staging lifetime in the runtime comment; preserve existing rationale.

## Verification

- Baseline at 79ef2df90: same generated map, 64 blocks of 64 threads, 2-command batch, 34 failures of 48 runs on two RTX 3060s. Scratch ordered uploads: 48 clean with the extra wait and 48 clean with the single wait. Any wrong result with a confirmed ordered transfer falsifies sufficiency. Verify both CUDA devices with a fresh runtime archive, repeat initial seed and test a post-seed upload, use a failing baseline comparison and run the prescribed quick, conformance, build and Praetor checks. Scratch evidence: /tmp/briev-rbv-266.hN4iSz/cuda-order.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T07:11:19+01:00 — Plan created before implementation.
