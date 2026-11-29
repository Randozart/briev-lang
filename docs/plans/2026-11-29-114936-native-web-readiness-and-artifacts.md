---
schema: "codex-work-plan/v1"
created_at: "2026-11-29T11:49:36+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "c94a1eb801c51551a19fbeb3b64cca101ab27f3b"
supersedes: []
superseded_by: []
related: []
---

# native-web-readiness-and-artifacts

## Purpose

Expose the native and web acceptance evidence and organize historical material and compiler output.

## Approach and alternatives

Preserve active agent plans, keep compatibility paths for cited records, and classify root output by file signatures. Keep tracked artifacts apart from local products.

Use the existing OpenCode archive and retain old paths for source consumers. Preserve compiled products by moving them instead of deleting them.

## Scope and documentation

README, archived agent Markdown, and root compiler products at c94a1eb80. Leave active plans, caches, fixtures and source contracts in place.

## Verification

- Verify moved bytes and historical paths, README links and repository gates. No compiler contract changes.

## Results and evidence

### Release work at `c94a1eb80` (29 November 2026)

| Priority | Finding | Acceptance evidence |
|---|---|---|
| 1. Returned collection ownership | An owned element inserted with `dest <- value` can be released while its caller still holds it. PR 173 was open when checked. | On the integrated commit, run the returned `List<struct>` regression at O0 and O3 through both emitters. Compare the caller's observed elements with the golden output. [Ownership fix and tests](https://github.com/Randozart/briev-lang/pull/173) |
| 2. Candidate CI | The width fix merged at `fbb5f2f31`. Its workspace job failed in `no_file_exceeds_its_width_literal_budget`. The subsequent commit changes the boxed-word spelling. | Require green workspace, native, browser and emitted-IR jobs on the same candidate including ownership. Keep the zero-invalid-module allowance for both wasm32 and AArch64. [Failed merge run](https://github.com/Randozart/briev-lang/actions/runs/46245367278) · [Follow-up run](https://github.com/Randozart/briev-lang/actions/runs/46253642710) |
| 3. Runtime coverage | The deterministic transition harness selects the AST emitter on one path. Some interpreter parity fixtures compare checksums. The memory harness accepts families 0–7, while scheduled exploration selects 0–4 and allows family 1 to fail. | Compare ordered values and observable effects on default HIR, native and Wasm. Run the remaining ownership families with detectors and retain reproducing seeds for failures. [Transition tests](../../tests/deterministic_transitions.rs) · [Parity fixtures](../../tests/interpreter_corpus_parity.rs) · [Memory workflow](../../.github/workflows/memory.yml) |
| 4. Release qualification | The issue ledger records AST opt-out GEMM failures, float-to-string interpreter differences and encoding/string import collisions. These reports need current reproductions before counting them as release blockers. | Re-run the recorded cases against the candidate, record fixes or supported-target limitations, then exercise a packaged native CLI and a served web app in a browser. [Issue ledger](../../BUGS.md) · [Correctness reassessment](2026-11-15-production-correctness-reassessment.md) |

### Repository layout

The [OpenCode archive](../../archive/opencode-plans) holds the 42 tracked agent records from the hidden directory. Their former paths resolve through relative symlinks. The two untracked 29 November working plans remain in place. Three former root planning documents now live under [archived plans](../../archive/plans). Private session records and active tool configuration retain their original locations.

The [compiler output archive](../../archive/compiler-output) preserves 20 previously tracked files, including native binaries, a library, simulator output, generated C and the empty root file formerly named `=`. The 503 local generated files and five build directories are grouped under `target/local-artifacts/{native,objects,libraries,llvm,simulation,source,bundles}`. Use the compiler's `--out` option for future builds. The machine-local external-project shortcut now lives in the ignored `target/local-artifacts/local-links/` directory. Benchmark outputs, trophy objects, packaged tools, tracked source fixtures and the GLUE generator's referenced output paths retain their established locations.

### Local evidence

The cross-target sweep passed on `c94a1eb80` with 130 programs checked and zero failures for each of AArch64 Linux and wasm32 WASI. Raw output is in `/tmp/briev-cleanup-cross.log`. The native checksum program's stdout matched its golden file byte for byte. The Node transport and heap checks passed, and the release compiler's collection snapshot passed Unicode, growth past 1023 items, sharing and reset. The generated counter page also passed all seven Chromium smoke checks, including the seeded value, two increments, reset and rendering the second instance. This exercised a local bundled page in headless Chromium. A served application from the packaged release is a separate qualification step. Full local gate logs are in `/tmp/briev-cleanup-lib-final.log` and `/tmp/briev-cleanup-quick-final.log` on the machine that performed the cleanup.

## Change history

- 2026-11-29T11:49:36+01:00 — Plan created before implementation.

- 2026-11-29T12:02:19+01:00 — Validated 45 historical records and 20 tracked root artifacts against their original Git blobs. Native output matched its golden file, Node host checks and seven Chromium assertions passed, and both target sweeps passed 130/130. Cargo build passed, the library suite passed 4,048 with two ignored, and the quick gate passed all 4,183 selected tests. Offline Lychee reported 37 OK, four excluded and zero errors on the README and this report.
