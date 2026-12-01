# PR landing wave — 2026-12-01 (execution plan)

**Baseline:** `origin/main` = `c452b58de` (post S1–S5 landing). Survey:
`2026-12-01-outstanding-prs-survey.md`. Owner confirmed 2026-12-01.

## Order and why

1. **#184** — compiler bug (issue #176), smallest, independent.
2. **#183** — stdlib bug (issue #179), independent; #178 depends on it.
3. **#180** — HTTP client; #185 is stacked on it.
4. **#185** — rebase onto post-#180 main (drop stacked client commit, keep the
   two chunked commits), then merge.
5. **#178** — re-base onto post-#183 main; consider `sse_owns` → `fresh_string` dedup.

Merge mechanics: PR branches are single-shaft additions with no overlap with
the S1–S5 work, so land each by fetching the PR head (`refs/pull/N/head`)
and fast-forwarding `origin/main` (`git push origin HEAD:main`) after gates —
the standard lane workflow (fetch-first; main is checked out elsewhere).
Rebased PRs land the same way from the rebase tip.

## Invariants (each pinned by a named test)

- **I1 — Bool constants lower to width-agnostic integers.** A `const NAME: Bool`
  emits `constant i8 0`/`1`, never the `true`/`false` keyword; same for plain
  globals and counted-loop phi seeds.
  Pinned: `test_const_bool_global_emits_integer_constant`,
  `test_countdown_bool_field_phi_seeds_integer` (`src/backend/llvm/tests.rs`),
  fixture `tests/directives/const_bool_global.bv` (EXPECT-STDOUT 6).
- **I2 — `fresh_string` copies bytes exactly.** For non-ASCII input the owned
  copy's `::Length` equals the source's byte count, content is byte-identical
  (including the NUL), and `CharCount#` is preserved.
  Pinned: `tests/tier1/fresh_string_bytes.bv` (+ golden, per-byte values).
- **I3 — `pg.bv` buffer caps are byte counts.** `pg_simple_query`/`pg_exec` size
  `GrowBuf` from `sql::Length`, not `CharCount#`.
  Pinned: conformance sweep (compiles clean) + the `fresh_string_bytes` fixture
  (shared rule; pg change is a capacity hint).
- **I4 — HTTP client frames responses honestly.** Content-Length bodies are
  returned byte-for-byte; a short read is `Err("short_read_body")`, never a
  truncated success; non-chunked `Transfer-Encoding` is
  `Err("unsupported_transfer_encoding")`.
  Pinned: `tests/tier1/http_client_smoke.bv` cases 1–3 (GET /hello, POST /echo,
  GET /short) + golden.
- **I5 — Chunked decoding is incremental and byte-exact.** A chunked body is
  reassembled exactly when its size lines, data, and trailer are split across
  reads; a non-hex size line is `Err("malformed_chunk_size")`; an over-cap chunk
  is `Err("response_too_large")`; `Transfer-Encoding:   chunked  ` (OWS) is
  recognized; the complete-buffer parser agrees with the socket path.
  Pinned: `tests/tier1/http_client_smoke.bv` cases 4–10 + golden.
- **I6 — SSE framing is incremental and lossless.** Multi-line `data:` joins
  with `\n`, blank line dispatches, `data: [DONE]` → `SSE_DONE`, chunk
  boundaries inside lines (and between CR/LF) lose/duplicate nothing.
  Pinned: `tests/tier1/sse_frame.bv` (+ golden).
- **I7 — IR stays deterministic and cross-target clean.** No `.ll` drift from
  the wave; wasm32/aarch64 debt stays 0 (I1 touches backend printers).
  Pinned: `benchmarks/ll_determinism_check.sh --quick`,
  `scripts/cross_target_ir.sh` (after S1).
- **I8 — No contract weakened anywhere.** All PR changes are additive
  (new `.bv` modules, one printer rule, stdlib body fixes with STRICTER
  postconditions). Pinned: conformance sweep + `verify_bodies` corpus floor
  (242 files, 210 PROVEN baseline must not drop).

## Gates per stage

- **S1 (#184):** `scripts/gate.sh quick`, conformance sweep selection,
  `ll_determinism_check.sh --quick`, `praetor validate --warn --target
  src/backend/llvm`, `cross_target_ir.sh` (backend-touching), then land + CI.
- **S2 (#183):** `scripts/gate.sh quick`, conformance sweep (stdlib changed),
  `praetor validate --warn --target lib/std` (skip — `.bv` files; run gate
  quick instead), then land.
- **S3 (#180):** `scripts/gate.sh quick`, conformance sweep, then land.
- **S4 (#185 rebase):** rebase, re-run quick + conformance sweep +
  `http_client_smoke` (Linux fork-based), land.
- **S5 (#178):** rebase, quick + conformance sweep + `sse_frame`, land.
- **Final:** `bash scripts/gate.sh full`, determinism, `cross_target_ir.sh`,
  close #176/#179 (GitHub), verify `origin/main` tip, `GRIND: DONE`.

## Commit discipline

Land each PR as its own fast-forward of `origin/main` (no local commits of
ours except the #185 rebase tip). BUGS.md appends from #184/#183 land in order;
later PRs rebase onto that, keeping the file conflict-free.

## Docs

No architecture doc changes (no structural changes — only stdlib additions and
one printer rule). `docs/plans/2026-12-01-http-client-chunked.md` travels with
#185; the SSE plan doc travels with #178.
