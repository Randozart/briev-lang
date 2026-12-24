---
schema: "codex-work-plan/v1"
created_at: "2026-12-24T13:35:15+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "34d11132bdeb16c78791cba1a877996bd52388b4"
supersedes: []
superseded_by: []
related: []
---

# rbv-compiler-upgrade-gate

## Purpose

Provide an honest, reproducible Briev compiler upgrade gate against unchanged AssemBLOCK so candidate compilers cannot be promoted when they reject the known-good application.

## Approach and alternatives

Add a standalone script that resolves an explicit candidate brievc and clean AssemBLOCK checkout, creates a detached temporary worktree at the pinned commit, runs brievc check, make build and the full Chromium smoke with the candidate environment, and reports passed/failed/unavailable plus the failing phase. Keep verification outside compiler semantics and do not special-case AssemBLOCK in the compiler.

- Do not promote by ad-hoc local commands; reject embedding AssemBLOCK paths, commits or symbols in compiler code; do not silently pass on missing browser/host prerequisites; do not reuse a mutable developer checkout.

## Scope and documentation

Compiler repository tooling only: scripts, tests, and short documentation. No compiler semantic changes, no AssemBLOCK source changes, and no mutation of the developer's active checkouts.

## Verification

- Focused Python/shell tests for argument validation, unavailable prerequisites, isolated checkout cleanup, and non-zero failures; manual run against AssemBLOCK 75fcd13 with the validated Dec 22 brievc and a deliberately failing candidate; check reported outputs and ports; bash -n, Python syntax, and git diff --check.

## Results and evidence

- Added `scripts/verify_compiler_upgrade.py`, which exports the requested
  AssemBLOCK commit with `git archive` (no mutation of the active checkout),
  runs the candidate `brievc check index.rbv` and browser build, verifies the
  self-contained `build/index.html`, then runs `node smoke.cjs` and requires
  its completion marker.
- Added `scripts/tests/test_compiler_upgrade.py`: 8 behavioral controls covering
  pass/fail/unavailable status, missing candidate/tool/Playwright detection,
  build-artifact absence, smoke completion-marker absence, JSON/exit-code
  behavior, clean export, and preservation of a dirty source checkout.
- Added `docs/guides/compiler-upgrade-gate.md` and linked it from
  `docs/architecture/compiler-correctness.md`.
- Local checks: `python3 -B -m unittest scripts.tests.test_compiler_upgrade -v`
  8/8 passed; `python3 -m py_compile` passed; `git diff --check` passed.
- End-to-end gate against AssemBLOCK `75fcd13208d83b306ee6d83f2954423bf092cb2b`
  with the validated Dec 22 compiler passed: check 138.0s, build 617.3s, smoke
  428.6s. Evidence logs:
  `/home/randozart/briev-evidence/compiler-upgrade-gate-validated-20261224-r2/logs/{check,build,smoke}.log`.
- The first validation run exposed a gate-expectation bug: the current bundle
  build removes redundant `index.wasm`/`index.ll` after embedding them in
  `index.html`. The artifact check now requires the nonempty self-contained
  HTML, and smoke verifies the actual browser artifact. The live source checkout
  remained unchanged throughout.

- **2026-12-24 — migrated-baseline promotion pass.** Candidate compiler main
  `5716a55a1` passed the complete gate against AssemBLOCK
  `2c4c7506cf56ab99f8e277ca423117a07e832aec` after the source-side integer
  division proof migration: check 134.1 s, build 625.8 s, Chromium smoke
  442.9 s. The script default baseline was moved to the passing migrated
  commit and a behavioral control asserts the pin. Evidence:
  `/home/randozart/briev-evidence/promotion2-20261224-gate2/logs/`; report:
  `docs/reports/2026-12-24-compiler-upgrade-gate-promotion.md`.

## Change history

- 2026-12-24T13:35:15+01:00 — Plan created before implementation.
- 2026-12-24T14:13:00+01:00 — Implemented the standalone gate, tests, guide and
  architecture link; validated end-to-end against unchanged AssemBLOCK.

- 2026-12-24T14:13:00+01:00 — Standalone compiler-upgrade gate implemented and validated against unchanged AssemBLOCK 75fcd13 with the validated Dec 22 compiler; 8 gate-control tests passed and the full check/build/smoke gate passed.
