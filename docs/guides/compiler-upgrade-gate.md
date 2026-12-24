# Compiler upgrade gate against AssemBLOCK

`scripts/verify_compiler_upgrade.py` is a release-candidate verification gate,
not a compiler feature. It exports an unchanged AssemBLOCK commit into a
temporary directory and checks that a candidate `brievc` can still:

1. `check index.rbv`;
2. build the self-contained browser artifact (`build/index.html`);
3. run the full Chromium smoke (`node smoke.cjs`) with the candidate compiler.

It never modifies the developer's AssemBLOCK checkout. The source tree is
exported with `git archive` at the pinned commit, so ignored files and local
edits cannot affect the result.

## Prerequisites

- A candidate `brievc` executable and its Briev source tree containing
  `lib/std` (or `--briev-home`).
- A local git checkout of AssemBLOCK (`--assemblock-repo`). The default pinned
  commit is `2c4c7506cf56ab99f8e277ca423117a07e832aec`, the baseline after the
  integer-division proof migration; override deliberately with
  `--assemblock-ref`.
- `git`, `node`, `llc`, `wasm-ld`.
- GNU cross-binutils for AArch64 and RV64 (`aarch64-linux-gnu-as`,
  `aarch64-linux-gnu-ld`, `riscv64-linux-gnu-as`, `riscv64-linux-gnu-ld`)
  and `qemu-aarch64` plus `qemu-riscv64`.
- Playwright installed for Node with a Chromium executable. Pass
  `--node-path` (a directory or `NODE_PATH` list) or set `NODE_PATH`.

Missing prerequisites are reported as `unavailable`; they are never reported
as a pass. Browser/runtime checks require the host to be able to launch
Chromium.

## Run

```bash
python3 scripts/verify_compiler_upgrade.py \
  --brievc ../briev-lang/target/release/brievc \
  --assemblock-repo ../AssemBLOCK
```

Common options:

```text
--assemblock-ref <commit>  AssemBLOCK commit/ref to export (default: pinned baseline)
--briev-home <path>        Briev source tree containing lib/std
--node-path <path>         NODE_PATH containing Playwright
--evidence-dir <path>      Keep logs at this location (default: temporary directory)
--json                     Print a machine-readable result
```

When `--briev-home` and `BRIEV_HOME` are omitted, the gate searches the
candidate compiler's ancestor directories for `lib/std`. When `--node-path`
and `NODE_PATH` are omitted, it searches the candidate's ancestors for
`node_modules/playwright`; otherwise pass one explicitly.

## Outcomes

| Status | Exit | Meaning |
|---|---:|---|
| `passed` | 0 | Check, browser build, artifacts and full smoke all completed |
| `failed` | 1 | The candidate or smoke ran and failed, or required build artifacts were absent |
| `unavailable` | 2 | A prerequisite, candidate, checkout, commit, Playwright or Chromium was missing |

The result records the resolved AssemBLOCK commit and each step's log path. On
failure, the last part of the failing log is included in `diagnostic`. The
temporary export is removed; logs remain in the evidence directory for
inspection. In human output the final line gives the status and phase; with
`--json`, parse `status`, `phase`, `message`, `assemblock_commit` and `steps`.

A candidate that intentionally enforces a new proof obligation must complete
the corresponding migration or fix a false positive before this gate passes.
Do not add AssemBLOCK names to compiler code or weaken the smoke to obtain a
green result.

## Tests

The gate's behavioral controls use fake compilers/tools and a real small git
checkout:

```bash
python3 -B -m unittest scripts.tests.test_compiler_upgrade -v
```

They cover pass/fail/unavailable classification, missing-tool and missing
Playwright reporting, the completion-marker check, JSON/exit-code behavior,
clean export, and proving the active source checkout is not mutated.
