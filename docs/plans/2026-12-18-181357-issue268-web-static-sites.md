---
schema: "codex-work-plan/v1"
created_at: "2026-12-18T18:13:57+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "da53610290ed878d6988ed047e47f1ae90f10efd"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-15-231249-rbv-document-publishing.md"]
---

# issue268-web-static-sites

## Purpose

Implement #268: opt-in deterministic static publication for brievc web with declared page outputs, shared assets, explicit downloads, link validation, collision detection, and stale-output replacement.

## Approach and alternatives

Keep the existing [web.pages] page-identity seam and add an optional [web.publish] map: publish dir plus explicit output paths for pages, assets, and downloads. Compile each page into an isolated build directory so source trees stay clean; copy only pages, generated runtime siblings (split mode), listed assets, explicit downloads, and generated nav into a sibling staging tree. Normalize and validate public paths, collide-check all outputs, extract local HTML/CSS references, resolve them against the staged tree, validate page fragments against target ids, and never fetch external URLs. Replace the prior publish directory only after all builds and validations succeed so stale files disappear and failures preserve the previous publication. Rewrite only compiler-generated split sibling references when a page's declared output basename differs from its source stem.

- Build directly in the source tree and copy selected outputs: rejected because it leaves intermediates near private sources and makes failed builds harder to reason about. Rewrite authored hrefs from source stems to published destinations: rejected because URL policy is authored/framework-owned and must not be inferred from keys. Add a new route manifest DSL: rejected because folio.toml already owns page identity and static deployment configuration.

## Scope and documentation

folio.toml [web.publish] manifest schema; brievc web packaging path for bundled and split output; local page/fragment/asset diagnostics; static-server and stale-output tests; SPEC §21.1, web-routing boundary, and rendered-Briev docs.

## Verification

- Library unit tests for path normalization, collision detection, local-reference/fragment checks, external URL/network isolation, staging preservation, and stale cleanup; a CLI integration test that builds and HTTP-serves two bundled and split pages, checks declared output paths and split runtime assets, excludes private sources/intermediates by default, honors explicit downloads, and removes a dropped page on rebuild; benchmark rbv gate and per-commit gates.

## Results and evidence

Implemented in `src/web_publish.rs`, `src/manifest.rs`, and the `brievc web` branch in `src/main.rs`; docs updated in `spec/SPEC.md` §21.1, `docs/architecture/web-routing-boundary.md`, `docs/architecture/features/rendered-briev-wasm.md`, and `examples/folio.toml`.

Evidence captured in an isolated target (`target/private-268`) because parallel workstreams shared the worktree target symlink:

- `cargo test -p briev-compiler --lib -- --skip conformance_sweep`: **4344 passed, 0 failed, 2 ignored** (`target/tmp/issue268-lib-tests.log`).
- `cargo test -p briev-compiler --lib conformance_sweep`: **1 passed**.
- `cargo test -p briev-compiler --lib web_publish::tests`: **11 passed**.
- `cargo test -p briev-compiler --test web_publish`: **3 passed** (bundle/split determinism, static request routing, stale cleanup, broken page/fragment/asset diagnostics, collision diagnostics, prior-publication preservation).
- `BRIEVC=<isolated>/debug/brievc bash benchmarks/rbv_gate.sh`: **OK** (existing web/routing surface including `brievc web` and `watch --once`).
- `cargo check -p briev-compiler --all-targets`: **OK**; `praetor validate --warn --target src` reports **zero diagnostics for `src/web_publish.rs`**; `tests/web_publish.rs` likewise clean; `rustfmt --check` and `git diff --check` clean.

Environment boundary: this sandbox denies AF_INET (loopback), so the integration test uses the in-process static request mapper as a documented fallback here; it binds a real localhost HTTP server whenever the host permits sockets (CI). The full `scripts/gate.sh quick` wrapper was attempted twice: the library phase passed once `HOME`/cache and `XDG_DATA_HOME` were made writable, while pre-existing loopback-dependent `daily_use_smoke` tests cannot pass under the AF_INET denial. Those full-gate runs remain to be qualified in a clean, network-enabled target after integration.

## Change history

- 2026-12-18T18:13:57+01:00 — Plan created before implementation.

- 2026-12-18T19:43:04+01:00 — Implementation amendment: split runtime siblings keep their compiled basenames beside the declared page output directory rather than being renamed to the output stem. This keeps authored page HTML untouched and turns any two-pages-one-sibling-basename conflict into an explicit referring-page collision diagnostic.

- 2026-12-18T19:50:20+01:00 — Implemented optional [web.publish] (dir, pages, assets, downloads), isolated compilation and staged replacement, output collision checks, HTML/CSS local-reference and fragment checks, deterministic nav output, and explicit source downloads. Updated SPEC §21.1, web-routing-boundary.md, rendered-briev-wasm.md, and examples/folio.toml. Evidence in isolated target: 4344 library tests passed (2 ignored, conformance excluded), conformance_sweep passed, 11 web_publish unit tests passed, 3 web_publish CLI integration tests passed (bundle+split determinism, static request routing, stale cleanup, broken refs, collisions, preserved prior publish), benchmarks/rbv_gate.sh passed, cargo check --all-targets passed, and Praetor reports zero diagnostics for the new files. The sandbox denies AF_INET and read-only HOME, so the full quick gate's loopback-dependent daily_use_smoke tests and raw packages HOME cache required environment overrides; real TCP static serving remains CI-qualified.
