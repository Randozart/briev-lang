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
  `avail` bytes allow, appending decoded data to a `GrowBuf` body, and returns a
  `ChunkState` carrying `{ status, pos, body, error }` where `status` is
  `CHUNK_NEED_MORE | CHUNK_DONE | CHUNK_BAD`.
- `chunk_trailer` consumes the trailer after the zero chunk.
- `find_crlf`, `hex_value`, `chunk_size_at` are byte-level helpers.
- The socket reader `http_read_chunked` drives `chunk_scan`, refills via
  `recv_into` + `buf.claim` on `NEED_MORE`, and turns `BAD`/EOF into `Err`.
- The complete-buffer parser `http_parse_response` builds a `ByteBuf` view over
  the response `String` and reuses the SAME `chunk_scan`, so both surfaces agree.

`Transfer-Encoding` recognition is narrowed from "any TE" to "the value is
`chunked`" (case-insensitive); any other TE is still `unsupported_transfer_encoding`.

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
- `/chunked_bad` — a non-hex size line must be an `Err("malformed_chunk_size")`.

GET / POST / short-read cases are preserved.

## Verification

- `cargo build --release --bin brievc`
- manual repro + fixture
- `bash scripts/gate.sh quick`
- `cargo nextest run -p briev-compiler --lib -E 'test(~conformance_sweep)'`
