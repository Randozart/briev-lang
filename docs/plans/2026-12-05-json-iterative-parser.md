# 2026-12-05 — json.bv: explicit-stack iterative parser (#223 / codebender#65)

**Status:** implemented on `fix/json-iterative-parser` (stacks on the
iteration-regions compiler `3928a0ac8`, PR #222 base). **Issue:**
https://github.com/Randozart/briev-lang/issues/223 **Downstream:**
odecode/codebender#65.

## Problem

`std/json.bv`'s parser was bounded mutual recursion:
`json_value_depth ↔ json_object_depth ↔ json_object_entries` (and the array
trio). The #223 iteration-region consumer only scopes a frame to a **direct
self-tail loop**; a mutual cycle has no backedge to enter/leave at, so every
parse's transient storage stayed a plain `malloc`. The container walk was also
quadratic: each element built `let values: List<JsonValue> = entries + added`,
a whole-list copy per element.

Downstream, codebender parses one JSON chunk per model/SSE event; that parse
storage accounts for ~21 KB/turn of the TUI's residual growth (issue #223,
BUGS.md 2026-12-05).

## Fix

Rewrite the container walk as an **explicit-stack iterative parser** whose
core is one direct self-tail loop, and append elements in place.

- `JsonBuild` (enum) / `ObjectBuild` (obj): the explicit stack. One entry per
  OPEN container; an object frame carries the member key whose value is being
  parsed (the value may span many iterations).
- `json_parse_core(text, pos, top, stack, place, pending)`: the single loop.
  `place == 1` attaches a completed `pending` value to the innermost frame (or
  returns it as the document); `place == 0` reads the next token. Every
  self-call is in `term` position; `json_object_key` parses a `"key":` prefix
  without calling back, so the core has no cycle.
- `top` counts live frames; dead slots are overwritten by the next push, so
  the stack never grows past the document's depth.
- Elements append in place (`elements <- pending`, `obj_pairs <- (...)`); the
  frame is written back after the push because the interpreter (the reference)
  treats a list inside an enum payload as a value.
- Scalars (strings/escapes/`\u`/surrogates/UTF-8/numbers/keywords) keep the
  existing helpers unchanged.

Public API (`json_parse`, `parse_value`, `ParseFrame`, `JsonValue`) is
unchanged; behavior is step-for-step identical (depth bound 64, every error
string, whitespace rules, empty containers).

## Behavior parity

- `tests/tier1/json_parse_gate.bv`, `json_stringify_gate.bv`,
  `json_encode_large.bv`, `json_empty_object_lookup.bv`: pass (backend +
  interpreter).
- `tests/fixtures/json_roundtrip_interpreter.bv --tests-only` (interpreter):
  passes. `tests/tier1/string_match_cleanup_phi.bv` and
  `tests/fixtures/load/structured_lifetimes.bv` (JSON users): pass.
- Focused differential probe: 138 inputs (all escapes, surrogate pairs and
  lone surrogates, UTF-8, number grammar and Int bounds, malformed containers,
  trailing input, whitespace, nested arrays/objects at the 64/65-depth
  boundary) produce byte-identical backend output before/after, and identical
  interpreter output before/after.

## Reclamation outcome (measured)

The core is a direct self-tail loop, but the frontend still refuses it an
iteration region: *"recursive region needs an iteration-boundary consumer"*.
The refusal is correct: the returned parse tree is reachable from the core's
own allocations (the container lists it pushes into), and the loop-carried
stack is a self-call argument (incoming retention). Scoping a frame per
iteration would free the tree mid-parse. What the rewrite delivers is the
elimination of the per-element whole-list copies and the per-call `ParseFrame`
boxes:

| probe (100 parses of the issue's 55-byte chunk) | old mutual recursion | new iterative | delta |
|---|---:|---:|---:|
| valgrind definite+indirect lost | 360,356 B (3.60 KB/parse) | 244,356 B (2.44 KB/parse) | **−32.2 %** |
| RSS slope (n=1 000 → 10 000) | 5.21 KB/parse | 4.07 KB/parse | −21.9 % |
| whole-list copies per element | 1 per element | 0 | gone |
| `json_parse` drop probe (n=100 000) | flat | flat (1 868 KB) | already reclaimed |

Drop probe valgrind: 212 B definite in 10 blocks (the documented `arg()`
process-lifetime argv copy), 0 B indirect — the parse is fully reclaimed when
its result is dropped, via the caller loop's closed iteration region.

Downstream codebender TUI probe (`mem_tui.py … 40 go`, frozen
`many_text_60.jsonl` fixture, same compiler binary `3928a0ac8` for both arms,
3 runs each):

| stdlib | idle | after 40 turns | delta/turn |
|---|---:|---:|---:|
| unmodified (mutual recursion) | 2 724–2 844 KB | 10 476–10 596 KB | ~193.9 KB |
| this branch (iterative) | 2 816–2 844 KB | 10 444–10 468 KB | ~190.6 KB |

The delta (~3.25 KB/turn, ~130 KB over 40 turns) is the parse transient's
share of the reduction (≈3 parses/turn × 1.16 KB/parse from the focused
probe). The remaining ~190 KB/turn is outside the parser (TUI render/session
paths); the parse-tree storage itself still escapes into caller aggregates.

**Environment note.** The quoted downstream baseline (~55 KB/turn) was
measured on this machine with the pinned `3928a0ac8` binary; this session's
runs of the *same* binary and fixture show ~194 KB/turn. The A/B above is
same-binary, same-fixture, interleaved; only the stdlib differs. The arena
worktree's binary has since moved to `dc301adde` ("emit iteration frames in
the pass that owns the runtime gate"); that build refuses codebender's
`sort_ins` (loop enter with no `%briev.region.frame` alloca) with the
unmodified stdlib too, so the pinned local build of `3928a0ac8` is used.

## Compiler findings

1. **Name-keyed `reassigned_lets` store (worked around here).** A match-arm
   binding and a later `let` sharing a name make the later let store its
   initializer through the stale match-arm binding (an i64 handle used as a
   pointer) — invalid IR. The parser uses scope-unique local names. Minimal
   repro + details in BUGS.md (2026-12-05).
2. **`sort_ins` iteration frame without its alloca (observed on
   `dc301adde`).** Not present on `3928a0ac8`; recorded in BUGS.md for the
   arena lane.

## Residual (BUGS.md)

The per-parse transient is reduced, not reclaimed: the parse tree (minus
strings retained by the caller) still leaks where no enclosing region owns
it. A full fix needs the parse result partitioned by escape (container
storage freed, retained strings transferred) — the aggregate-return escape
partitioning the #223 residual names.

## Docs

- `lib/std/json.bv` header + core comments (this commit).
- `BUGS.md` — residual + the compiler finding above.
