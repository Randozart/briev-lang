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
