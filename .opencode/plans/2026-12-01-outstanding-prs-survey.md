# Outstanding PR survey — 2026-12-01 (PLAN mode, findings only)

**Baseline:** `origin/main` = `c452b58de` (after today's S1–S5 landing).
**Open PRs:** 5, all by @odecode. Branches fetched as `refs/pull/N/head`.

## Inventory

| PR | Title | Files (vs main) | Base | Stacks on |
|----|-------|-----------------|------|-----------|
| #178 | SSE framing `std/net/sse.bv` | 4 new (+644) | `6d395c387` | none |
| #180 | HTTP/1.1 client (Content-Length) | 3 new (+692) | `6d395c387` | none |
| #183 | `fresh_string` copies bytes, not chars (#179) | 6 files (+96/−7) | `6d395c387` | none |
| #184 | Bool const/global/phi → 1/0 (#176) | 5 files (+151/−6) | `6d395c387` | none |
| #185 | Chunked transfer decoding | 4 new (+1408) | `db21183a5` | **#180** (contains client commit `9831e511c`) |

`6d395c387` is an ancestor of main; all four independent PRs are **clean single-shaft additions** — no overlap with today's S1–S5 work (S1–S5 touched `src/macros/eval.rs`, `src/plugin/mod.rs`, `src/compile.rs`, `lib/ffi/*`; these PRs touch `src/backend/llvm/` (184), `lib/std/*` (178/180/183/185), and tests only).

CI: `gh ci status` reports no workflow runs on these branches (PR CI may run on merge-base/main; no red found).

## Per-PR disposition

### #184 — land first (compiler bug, independent, small)
- **Premise verified on main:** `src/backend/llvm/mod.rs:5491` (const dedup key) and `:5548` (const printer) still spell `true`/`false` into an `i8` global; `loop_engine/counter.rs:1016` phi seed does the same. The 2026-11-11 plain-global fix (`:5667`) is the only `1`/`0` site. Issue #176 open.
- **Design is right:** one shared rule `bool_literal_as_llvm_const(b) -> &'static str` ("1"/"0", width-agnostic), routed from all three declaration printers. No recognition, no special-casing — matches Rule 22-era doctrine. BUGS.md entry + regression fixture + 2 backend tests included.
- **Risk: low.** +151/−6, no behaviour change except the previously-invalid IR.
- **Disposition: MERGE as-is** after gates.

### #183 — land second (stdlib bug, independent)
- **Premise verified on main:** `lib/std/cast_lanes.bv` `fresh_string` uses `CharCount#` as byte length (truncates non-ASCII); `cast_portable.bv` twin identical; `lib/std/db/pg.bv` `GrowBuf` caps sized from char count. Issue #179 open.
- **Design is right:** `text::Length` (stored byte header, O(1)) everywhere; postcondition pins BOTH byte and char counts. `briev_str_substr` already set the byte-length precedent. No Rust changes — stdlib-only (Rule 14: stdlib is the extension mechanism).
- **Risk: low.** 6 files, +96/−7, regression fixture with per-byte golden output.
- **Disposition: MERGE as-is** after gates.

### #180 — land third (feature; prerequisite for #185)
- **API verified:** builds on `std/net/socket.bv` (L2: `sock_tcp`, `sock_connect`, `sock_send`, `sock_recv`, `ip_v4`, `make_sockaddr_in`), `std/net/bytes.bv` (`ByteBuf`, `buf_new`, `put_bytes`, `claim`), `std/net/evented.bv` (`recv_into`), `std/net/http.bv` (request-side parser, `str_eq_ci`, `buf_slice_string`). All present on main.
- **Honest scope is documented:** Content-Length only, short-read = Err, numeric IPv4 + "localhost" only, one request per connection. Chunked → explicit `Err("unsupported_transfer_encoding")` — that is exactly what #185 fixes.
- **Risk: low–medium.** +692 new files only. Smoke test forks a child (`SysCall#(57)`) — Linux-only, acceptable for a net-stack fixture (the server module's own tests do the same pattern).
- **Disposition: MERGE as-is** after gates.

### #185 — land fourth, but needs a rebase onto the post-180 tree
- **Stacked on #180** (branch base `db21183a5` + client commit `0ae0af997`). The diff vs main is clean (4 new files only), but the PR **cannot merge while #180 is open** (GitHub merge will reject, or produce a duplicate-file conflict once 180 lands).
- **Design verified:** pure incremental `chunk_scan` over `ByteBuf` + `ChunkState` (`NEED_MORE|DONE|BAD`), bounded accumulator (deliberately NOT `GrowBuf` — see below), trailer handling, OWS trimming of `Transfer-Encoding:   chunked  ` (local helper because `std/string.bv` `trim` is a no-op stub — follow-up documented). Complete-buffer parser reuses the same scanner, so both surfaces agree.
- **Depends on open issue #186** (`GrowBuf` append on a `defn` parameter emits `%state` unresolved → invalid IR). This is a KNOWN compiler bug the PR works around — it must be fixed separately, NOT absorbed into this PR.
- **Risk: medium.** Largest PR (+1408); six new loopback cases against a forked child server, including split-read and malformed-TE cases.
- **Disposition: REBASE onto main after #180 lands, verify gates, then MERGE.** (Rebase = replace the stacked client commit with main's copy of the same file; the chunked commit `ad0b90e28` + follow-up `1a047528d` apply on top.)

### #178 — land last (feature; depends on the #183 fix)
- **Explicit dependency:** the PR body says the prelude `fresh_string` "truncates multi-byte UTF-8, so it is not used here" — the module owns its own bytes via `sse_owns`. That is a correct workaround, but once #183 lands, `sse_owns` could be replaced by `fresh_string` (dedup, Rule 17). The SSE module should be re-based against post-183 main and that duplication removed if trivially clean.
- **API verified:** uses the same net L2 surface as #180; incremental `SseParser` state (unterminated tail carried between `sse_feed` calls) is the right shape for `text/event-stream`.
- **Risk: low.** +644 new files only.
- **Disposition: MERGE after #183**, optionally with the `fresh_string` dedup.

## Ordered plan (execution, not done in this session)

1. **Merge #184** (issue #176) — smallest, independent, compiler-correctness.
   Gates: `scripts/gate.sh quick`, conformance sweep, `ll_determinism_check.sh --quick`, `praetor validate --warn --target src/backend/llvm`, `cross_target_ir.sh` (backend-touching).
2. **Merge #183** (issue #179) — stdlib correctness; conformance sweep + tier1 `fresh_string_bytes.bv`.
3. **Merge #180** — HTTP client; tier1 `http_client_smoke.bv` (fork-based, Linux).
4. **Rebase #185 onto main** (drop the stacked client commit, keep `ad0b90e28`+`1a047528d`), gates, merge; close Codebender issue #2. File #186 (GrowBuf param append → invalid IR) as the follow-up bug to fix separately.
5. **Merge #178** (re-based against post-183 main); consider replacing `sse_owns` with `fresh_string`.
6. Close issues #176/#179 on merge; leave #186 open with a pointer to #185's workaround note.

## Risks / notes
- All PRs base on `6d395c387` (pre-our-S1–S5); the only shared surface with our work is `BUGS.md` (appended, low conflict risk — merge order matters: land #184/#183 first so later PRs rebase cleanly on the appended entries).
- `#185`'s fork-based smoke test is Linux-only; CI matrix should confirm it runs only where expected.
- The `std/string.bv` `trim` stub gap (follow-up in #185's plan) is a genuine stdlib bug worth its own ticket.
