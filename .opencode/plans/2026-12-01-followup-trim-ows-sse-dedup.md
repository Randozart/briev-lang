# Followup wave — 2026-12-01 (trim stubs, OWS dedup, sse_owns dedup)

**Baseline:** `origin/main` = `34b8d198e` (post PR-landing wave). Confirmed
2026-12-01.

## Changes

### S1 — `lib/std/string.bv`: make the trim stubs real
The no-op stubs `trim` / `trim_left` / `trim_right` / `trim_start` /
`trim_end` (`:65-84`) delegate to the existing machinery:
- `trim` → `trim_str(s)`
- `trim_left` → `trim_left_str(s)`
- `trim_right` → `trim_right_str(s)`
- `trim_start` → `s[trim_start_loop(s, 0, s::Length):s::Length]`
- `trim_end` → `s[0:trim_end_loop(s, s::Length, 0)]`

All five keep their declared contracts (`[true][CharCount#(term) <=
CharCount#(s)]`). The whitespace set is `is_ws_byte` (SP/HTAB/LF/CR/VT/FF) —
the same set `trim_*_str` already uses. No new loops, no new code paths:
delegation only (Rule 14/17: stdlib learns, one implementation).

### S2 — `lib/std/net/http_client.bv`: delete the OWS workaround
`response_transfer_encoding` (`:203`) becomes
`trim(http_header_scan(headers, "Transfer-Encoding", 0))`;
`response_ows_trim` / `ows_trim_start` / `ows_trim_end` are deleted. The
header comment ("stdlib gap → local helper") is rewritten to note the stub is
now real. The `/chunked_ows` smoke case pins the OWS behavior.

### S3 — `lib/std/net/sse.bv`: delete `sse_owns`
`sse_owns` (`:113`) is byte-for-byte `fresh_string` post-#183. All 8 call
sites switch to `fresh_string`; the defn + its comment (which documents the
now-obsolete prelude truncation) are removed; the module header note about the
prelude gap is rewritten.

### S4 — PR cleanup
Close PRs #184 and #183 on GitHub (work already on main; issues #176/#179
closed).

## Invariants (each pinned by a named test)

- **I1 — Trim stubs behave like their `*_str` twins.** `trim("  hé  ")` →
  `"hé"` (byte-accurate, multi-byte safe); all-WS → `""`; directional stubs
  only trim their side.
  Pinned: `tests/tier1/trim_ops.bv` (+ golden).
- **I2 — `Transfer-Encoding` OWS still recognized.**
  `"  chunked  "` → `chunked` → body decoded.
  Pinned: `/chunked_ows` case in `tests/tier1/http_client_smoke.bv`.
- **I3 — SSE parser output unchanged.** Same events, same tail handling.
  Pinned: `tests/tier1/sse_frame.bv` (7 tests).
- **I4 — IR stays deterministic and cross-target clean.**
  Pinned: `benchmarks/ll_determinism_check.sh --quick`,
  `scripts/cross_target_ir.sh`.
- **I5 — No contract weakened.** Delegation only; stub contracts unchanged;
  no new match arms in the compiler.
  Pinned: conformance sweep + `verify_bodies` corpus floor unchanged.

## Gates per stage

- **S1:** `tests/tier1/trim_ops.bv` (new fixture), conformance sweep, quick
  gate. Commit.
- **S2:** `tests/tier1/http_client_smoke.bv` (existing, pins `/chunked_ows`),
  conformance sweep, quick gate. Commit.
- **S3:** `tests/tier1/sse_frame.bv` (existing), conformance sweep, quick
  gate. Commit.
- **Final:** `bash scripts/gate.sh full`, determinism, `cross_target_ir.sh`,
  close #184/#183, verify `origin/main` tip, `GRIND: DONE`.
