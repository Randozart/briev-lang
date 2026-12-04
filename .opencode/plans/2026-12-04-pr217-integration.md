# PR #217 integration — O(n) string building (issue #216)

## What was integrated

PR #217 (`fix/json-encode-splitlines`, @odecode) replaces the stdlib's
O(n²) string accumulation:

- `std/string_builder.bv` — `StringBuilder` becomes a real mutable byte buffer
  (`ptr`/`used`/`cap`/`chars`) with geometric growth over
  `Malloc#`/`Copy#`/`Store#`/`Free#`; append is amortized O(1), `to_string`
  copies once. The old `buffer: String` field is gone (the interpreter's String
  is an immutable value, so it cannot be a mutable buffer); `sb.buffer` readers
  migrate to `to_string`.
- `std/json.bv` — `json_encode_text`/`_array`/`_object` build into the builder;
  the text scan is a flat `foreach` with a cursor that skips UTF-8
  continuation bytes. Malformed UTF-8 is still rejected.
- `std/os/fs.bv` — `split_lines` was a `txn` recursing once per byte and
  overflowing the stack on a ~200 KB file (a `txn` does not get the
  self-tail-call loop lowering, so the recursion is real stack growth). It is
  now a flat iterative `foreach`.

Reported evidence (PR body): encoding a 96 KB tool result peaked at ~8.5 GB RSS
and SIGSEGV'd in `_int_malloc`; after, 200 KB encode → ~33 MB, `split_lines`
200 KB → 4 MB, codebender reading a 96 KB file exits 0.

## Why it was NOT merged as a branch merge

The branch was cut from `f8c35ac11` (#211) and is far behind main. Its
`origin/main..branch` diff therefore *appears* to delete ~30 tier1 fixtures and
several codegen fixes (`struct_bare_let_storage`, `struct_match_return`,
`inline_struct_field_arg`, …) that landed on main after the cut. A branch merge
would silently revert them.

Its third commit (`3a9d7d9ff`, #214 defer-flush) is already on main as
`46a812800` (came in through the #215 path), so it adds nothing.

**Method:** cherry-pick only the two stdlib commits — `0817a5648` and
`012826438` — onto main. Both applied cleanly (json.bv's #197 hunk from main is
preserved; no fixture is touched).

## Review findings

- Contracts were preserved and *strengthened*: `append_str`, `builder_ensure`
  and `to_string` gained postconditions pinning `used`/`chars`/`cap`, so callers
  can still prove their accumulation.
- `Malloc#` → libc `@malloc` (hosted) is deliberate: the buffer is grown and
  reused across appends, so arena storage (never freed) is the wrong lane.
  `Free#` on a loaded field resolves to the tracked `__briev_region_free`, which
  unlinks any tracking record and then calls libc `free` — correct for a
  malloc'd block.
- **Defect found and fixed here:** `std/io/logging.bv`'s `log_line` comment
  asserted "the builder is Malloc-backed and freed before return" while freeing
  only the copied String. Added `builder_free(builder)` to
  `std/string_builder.bv` and called it in `log_line`.
- **Open follow-up:** the final buffer still leaks at every other terminal
  `to_string` site (`to_string` cannot free — it is documented as leaving the
  builder usable). Recorded in `BUGS.md` with an `into_string`
  (to_string + free) fix sketch and the exact call-site list.

## Verification

- `cargo build` — clean
- `cargo test --test json_split_large` — 2/2 (linear + bounded, new tests)
- tier1 fixtures built and diffed against goldens:
  `json_encode_large`, `split_lines_large`, `test_stringbuilder`,
  `json_parse_gate`, `json_bigint` (#197 path), `logging_smoke` — all match
- emitted IR checked: `@builder_free` is emitted and calls the tracked free,
  which ends in `call void @free`

## Rollback

Drop the two cherry-picks (`git reset --hard b8983c200` on the integration
branch) — the PR is untouched on the contributor's fork.
