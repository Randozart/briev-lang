# HTTP/1.1 client: chunked transfer decoding

**Date:** 2026-12-01
**Ticket:** Codebender issue #2 (Briev exercise stack, phase 1)
**Branch:** `fix/2-chunked-decode`

## Problem

`lib/std/net/http_client.bv` frames responses by `Content-Length` only. A
`Transfer-Encoding: chunked` response is rejected with
`Err("unsupported_transfer_encoding")` (`http_client.bv:291`), so streaming
endpoints cannot be read.

## Deliverable

Decode chunked response framing incrementally, following the module's existing
`http_read_head` / `http_read_body` recursion shape:

- a hex **size line** (CRLF-terminated, optional `;chunk-ext` ignored),
- that many **data** bytes, then CRLF,
- repeat until a **zero-length** chunk,
- then consume the **trailer** (header lines up to a blank line).

Each of the three units may be split across TCP reads; the decoder never
assumes one read per chunk. A malformed size line, an overflow, or a chunk
larger than the buffer cap is an `Err` (`malformed_chunk_size` /
`response_too_large`), never a hang.

## Design

Framing is implemented once, as a pure incremental scanner over a `ByteBuf`:

- `chunk_scan(buf, pos, avail, body)` parses as many complete chunks as
  `avail` bytes allow, appending decoded data to a bounded `ByteBuf` body, and
  returns a `ChunkState` carrying `{ status, pos, body, error }` where `status`
  is `CHUNK_NEED_MORE | CHUNK_DONE | CHUNK_BAD`. The accumulator is a `ByteBuf`
  (fixed capacity, explicit `body.len + count > body.cap` room check), **not** a
  `GrowBuf`: a growing buffer's append method on a `defn` parameter emits
  invalid IR (upstream issue **#186**), so a buffer threaded through the
  recursive scanner must be the bounded one. `HTTP_CLIENT_MAX_RESPONSE` already
  caps the response, so the bounded form loses nothing.
- `chunk_trailer` consumes the trailer after the zero chunk.
- `find_crlf`, `hex_value`, `chunk_size_at` are byte-level helpers.
- The socket reader `http_read_chunked` drives `chunk_scan`, refills via
  `recv_into` + `buf.claim` on `NEED_MORE`, and turns `BAD`/EOF into `Err`.
- The complete-buffer parser `http_parse_response` builds a `ByteBuf` view over
  the response `String` and reuses the SAME `chunk_scan`, so both surfaces agree.

`Transfer-Encoding` recognition is narrowed from "any TE" to "the value is
`chunked`" (case-insensitive); any other TE is still `unsupported_transfer_encoding`.
The value is stripped of leading/trailing OWS (SP / HTAB, RFC 7230 §3.2.3) by a
local `response_ows_trim` helper, so `Transfer-Encoding:   chunked  ` is
recognized. `std/string.bv`'s `trim` cannot be used: it is a no-op stub
(`term s;`) — see Follow-ups.

## Honest scope / remaining limits

- Chunked **request** bodies remain out of scope (the writer always frames by
  Content-Length).
- The whole ENCODED response (headers + chunk overhead + body) must fit in the
  1 MiB `HTTP_CLIENT_MAX_RESPONSE` buffer; a chunk larger than the cap is
  `response_too_large`.
- Keep-alive and pipelining remain out (one request per connection).

## Tests

`tests/tier1/http_client_smoke.bv` gains, against the forked child server:

- `/chunked` — full chunked response, reassembled byte-for-byte.
- `/chunked_split` — the same body delivered in four fragments (split inside a
  chunk's data, inside a size line, and inside the trailer), forced with
  `sleep_ms` between `send` calls.
- `/chunked_trailer` — a chunked body with a NON-EMPTY trailer
  (`0\r\nX-Trailer: v\r\n\r\n`), delivered split across reads with a split
  inside the trailer line; the body must reassemble exactly and the call must
  succeed. With one response per connection the exact trailer *consumption* is
  not separately observable, so this exercises the trailer-skipping path and its
  incremental resume rather than pinning a leftover-byte count.
- `/chunked_ows` — a chunked response whose `Transfer-Encoding` value carries
  extra surrounding OWS (`"  chunked  "`); the OWS must be stripped so the
  coding is recognized and the body reassembled exactly.
- `/chunked_bad` — a non-hex size line must be an `Err("malformed_chunk_size")`.
- `/chunked_big` — a chunk declaring 16 MiB must be `Err("response_too_large")`.

A tenth, socket-free case parses the same chunked framing (with a `;chunk-ext`
suffix) through `http_parse_response`. GET / POST / short-read cases are
preserved.

## Follow-ups

- `std/string.bv`'s `trim` / `trim_left` / `trim_right` / `trim_start` /
  `trim_end` are no-op stubs (`term s;`). `http_client.bv` works around this
  with its own OWS helper; the stdlib gap should be fixed separately (the
  real implementations `trim_str` / `trim_left_str` / `trim_right_str` already
  exist in that file and can replace the stubs).

## Verification

- `cargo build --release --bin brievc`
- manual repro + fixture
- `bash scripts/gate.sh quick`
- `cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)'`
