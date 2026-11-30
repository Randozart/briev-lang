# Incremental Server-Sent Events framing (`std/net/sse.bv`)

**2026-11-30.** New stdlib module. Net stack L3d, the framing layer above
`std/net/http_response.bv`. Closes Codebender issue #3 (`needs-upstream`).

## What it is

An incremental parser for the WHATWG "server-sent events" wire format — the
`text/event-stream` body an LLM HTTP client reads. Fields `data:`, `event:`,
`id:`, `retry:` and `:` comments; `data:` lines within one event join with
`"\n"`; a blank line dispatches; `data: [DONE]` (OpenAI's terminator) is
surfaced as a distinct event kind.

## API

```briev
obj SseEvent  { kind: Int; data: String; event: String; id: String; retry: Int; }
obj SseParser { line; data; event; id; retry; }   // carry between feeds

defn sse_new()                 -> SseParser
defn sse_feed(p, chunk)        -> List<SseEvent>  // events this chunk COMPLETED
defn sse_finish(p)             -> List<SseEvent>  // end-of-stream flush
defn sse_parse(body)           -> List<SseEvent>  // feed + finish (whole body)
```

`SSE_EVENT` / `SSE_DONE` name the two `SseEvent.kind` values;
`SSE_NO_RETRY` (-1) is the unset reconnection time.

## Decisions worth recording

1. **Ownership of parser state.** A String slice is a zero-copy *view*
   (`docs/architecture/slicing.md`); a parser field outliving the fed buffer
   must own its bytes. `sse_owns` copies `s::Length` **bytes**. The prelude's
   `fresh_string` was not usable: it copies `CharCount#` (character count)
   bytes and truncates multi-byte UTF-8 — a real upstream defect in
   `lib/std/cast_lanes.bv`, reported separately. SSE payloads are UTF-8, so
   the byte count is the correct width.
2. **CR/LF framing.** Lines end with CRLF, LF, or CR. A chunk boundary
   *between* the CR and LF of a CRLF is the subtle case: the parser defers a
   trailing CR in `line` until the next feed proves whether an LF follows, so
   `"...a\r"` + `"\nb..."` is the single line `a`, never an extra blank line.
   `sse_finish` resolves a still-deferred CR at end of stream.
3. **State writes on the object.** The reference interpreter does not support
   field assignment in free defns, so mutation goes through `SseParser`
   methods (`set_line`, ...); free defns read fields and call them. The same
   idiom as `std/net/evented.bv`, and it runs in both engines.
4. **Tail recursion, not `txn`.** The interpreter's `txn` loop does not
   execute the body on its terminating index, so the leftover tail was never
   published; a tail-recursive scan is correct in both engines.

## Verification

`tests/tier1/sse_frame.bv` (7 `test` blocks + golden `sse_frame.golden`):

- complete scripted stream → expected event sequence
- chunk boundary in the middle of a line
- a CRLF split across the boundary between CR and LF
- lone-CR terminator resolved by `sse_finish`
- multi-line `data:` joins with `"\n"`
- `[DONE]` recognized
- `id:` NUL rule and `retry:` digit rule
- unknown fields ignored; empty-data events dispatched
- multi-byte UTF-8 data survives the owned copy

Command (prebuilt pinned compiler):

```
BRIEV_STDLIB_PATH=<worktree>/lib brievc test tests/tier1/sse_frame.bv
```

Result: `7/7 tests passed; 1/1 files passed` (and the golden matches from the
compiled binary). A 2000-event, byte-at-a-time feed parses with exact counts
and is clean under AddressSanitizer.
