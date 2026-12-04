# O(n) string building (json_encode_text, split_lines, string_builder) — #216

**Date:** 2026-12-04
**Issue:** `Randozart/briev-lang#216`
**Branch:** `fix/json-encode-splitlines` (base `3a9d7d9ff`, the codebender pin)
**Status:** DONE

## Defect

`std/json.bv`'s `json_encode_text` accumulated with `encoded + …` inside a
per-character recursion, so encoding an n-byte string allocated O(n²) bytes;
`std/os/fs.bv`'s `split_lines_loop` recursed once per byte (stack growth); and
`std/string_builder.bv`'s `append_str` was `StringBuilder { buffer: buffer + s }`
— the same O(n²). There was no real mutable buffer in the stdlib.

## Design

`StringBuilder` is now a real mutable byte buffer with geometric growth over
the `Malloc#`/`Fill#`/`Copy#`/`Store#`/`Free#` lane (`ptr`/`used`/`cap`/`chars`
fields), not a `String` accumulation. Append is amortized O(1); a grow
allocates `max(2*cap, used+needed)`, copies the live bytes, and frees the old
block; `to_string` copies the bytes once into a String via the
`int_to_str`/`fresh_string` pattern. The `buffer: String` field is gone (the
interpreter's `String` is an immutable value, so it cannot be a mutable buffer)
— every former `sb.buffer` reader now calls `to_string(sb)`.

Public surface is otherwise unchanged: `new_builder` / `with_capacity` /
`append_char` / `append_str` / `append_int` / `append_bool` / `append_float` /
`to_string` / `clear` / `len` / `is_empty` / `capacity`. `std/string`,
`std/char`, and `compiler/token` were migrated to `to_string` (with an alias
where `std/string.bv`'s integer `to_string` would collide); the codebender
harness's six direct-`.buffer` files were migrated the same way.

## Rewrites

- `json_encode_text` — flat `foreach` over the bytes with a cursor that skips
  UTF-8 continuation bytes, appending into a `StringBuilder`. `json_encode_array`
  and `json_encode_object` likewise build into a builder instead of
  `encoded = encoded + …`. Malformed UTF-8 is still rejected.
- `split_lines` — flat `foreach` scan; `last` marks the line start and each
  `'\n'` pushes the slice. `count_lines` is a plain tail-recursive `defn`,
  verified flat over the same input.

## Tests

- `tests/json_split_large.rs` — compiles+links+runs the tier1 fixtures under
  `ulimit -v` (2 GiB) + `timeout`, so a regression to O(n²) fails at the
  200 KB / 96 KB scale instead of in the harness.
- `tests/tier1/json_encode_large.bv` (+ `.golden`) — 200 KB encode, round-trips
  through `json_parse`.
- `tests/tier1/split_lines_large.bv` (+ `.golden`) — 20 000-line input.
- `tests/tier1/test_stringbuilder.bv` — realloc+copy growth, metadata, clear.
- `tests/fixtures/json_roundtrip_interpreter.bv` (existing) — exercises the new
  builder through the reference interpreter.

## Measurements

`json_stringify(StrVal(200 000-byte string))`, harness-exact `-O3 -flto`,
`/usr/bin/time -v` peak RSS:

| scenario | before | after |
|---|---|---|
| 200 KB JSON encode (RSS) | O(n²) (old stdlib) | **33 MB** |
| 96 KB tool result, `codebender run` | SIGSEGV in `json_encode_text` → `_int_malloc` (≥3.7 GB capped) | **35 MB, exit 0** |
| 96 KB tool result, `codebender tui` | SIGSEGV in `json_encode_text` (3.7 GB capped) | **79 MB, exit 0** |

`split_lines` over a 120 KB / 20 000-line input: **4 MB**, flat stack (was a
per-byte txn recursion).

The `tui` "after" runs the harness's own per-byte `tui_wrap` tail recursion,
fixed by codebender #61 (a separate, non-stdlib issue the backend tail-call
investigation tracks); the stdlib fix is what removes the ~8.5 GB blow-up.
