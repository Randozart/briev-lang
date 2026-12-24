# Compiler upgrade gate — migrated AssemBLOCK baseline passed

Date: 2026-12-24 (Europe/Amsterdam)

Candidate compiler: `main` at `5716a55a153adb0473a6f66f17588e0305607441`
Candidate binary: `target/release/brievc`, SHA-256
`35132d6e11fcb9c39715e777df9616bf42a246d433d370fd4740bfe2e2b65b28`

## Result

The full upgrade gate passed against the migrated AssemBLOCK baseline
`2c4c7506cf56ab99f8e277ca423117a07e832aec`:

| Stage | Result | Wall time |
|---|---:|---:|
| prerequisites | passed | — |
| `brievc check index.rbv` | passed | 134.1 s |
| browser bundle build | passed | 625.8 s |
| full Chromium `smoke.cjs` | passed | 442.9 s |

The candidate is not special-cased for AssemBLOCK. This run verifies the
candidate after the source-side integer-division proof migration described in
`2026-12-24-compiler-promotion-division-migration.md`.

Evidence: `/home/randozart/briev-evidence/promotion2-20261224-gate2/logs/{check,build,smoke}.log`

## Baseline pin

`scripts/verify_compiler_upgrade.py` now defaults to the passing migrated
commit `2c4c7506cf56ab99f8e277ca423117a07e832aec`. The old baseline
`75fcd13208d83b306ee6d83f2954423bf092cb2b` remains available explicitly via
`--assemblock-ref` for historical comparisons.


## Final reconciled candidate rerun

After PE-2/PE-3 stabilization and the C4/C5 compiler work were reconciled onto
`main`, the complete gate was run again against the same migrated AssemBLOCK
baseline.

- Candidate compiler: `main` at `a03f6ae51` (includes PE stabilization, C4/C5
  follow-ups, and the migrated gate pin)
- Candidate binary: `target/release/brievc`, SHA-256
  `fbb9ba3a1d7a2dc3f73be0d124d484b2973163b41f0f327aa3f3d3ebd7d6f8dc`
- AssemBLOCK baseline: `2c4c7506cf56ab99f8e277ca423117a07e832aec`
- Result: **passed** at phase `smoke`

| Stage | Result | Wall time |
|---|---:|---:|
| `brievc check index.rbv` | passed | 129.1 s |
| browser bundle build | passed | 602.6 s |
| full Chromium `smoke.cjs` | passed | 408.7 s |

Evidence: `/home/randozart/briev-evidence/final-promotion-gate-20261224-run/logs/{check,build,smoke}.log`
