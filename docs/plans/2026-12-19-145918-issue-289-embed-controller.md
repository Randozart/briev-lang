---
schema: "codex-work-plan/v1"
created_at: "2026-12-19T14:59:18+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "f14bb854932574f8d1969e0d39b06989692f95d0"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-19-115739-learn-briev-playground-architecture.md,docs/plans/2026-12-19-145500-issue289-implementation-wave.md"]
---

# issue-289-embed-controller

## Purpose

Implement the browser embed controller, worker protocol, progressive enhancement, and browser fixtures for issue 289 without changing compiler Rust.

## Approach and alternatives

Split the implementation into protocol helpers, a pure run session state machine, a DOM custom element, a worker core, and an isolated WASM kernel adapter. Create a fresh module Worker per Run, terminate it on completion/stop/timeout/reset, render all output through textContent, and keep the kernel bridge confined to kernel-adapter.js so worker A can match the ABI at integration.

- Inline the controller and worker logic in one browser file; rejected because Node tests could not exercise lifecycle and protocol validation independently and kernel-bridge changes would cross-cut the UI.

## Scope and documentation

New static assets under playground/ plus focused Node tests, Playwright/browser check, and integration README only.

## Verification

- Run node --test on playground/tests for protocol, session, worker-core, and kernel-adapter; run the Playwright browser check with a local static server and Chromium; inspect git diff and scoped security/CSP/README documentation. Record browser status and any tool limitations explicitly.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-19T14:59:18+01:00 — Plan created before implementation.

- 2026-12-19T15:11:49+01:00 — Implemented playground/ static assets (embed.js, protocol.js, session.js, worker.js, worker-core.js, kernel-adapter.js, playground.css), Node tests/fixtures, Playwright browser check, and integration README. No compiler Rust/parser/layout/kernel files changed. Verification: node --check OK; 34 Node test cases across 5 files pass; real-browser Playwright 1.62.1 + Chromium 151.0.7922.34 PASS (69 checks, 47 requests) under strict CSP. Kernel bridge remains isolated in kernel-adapter.js; real briev_playground_kernel.wasm remains root/worker-A integration.
