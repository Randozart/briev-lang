# 2026-12-04 — printing is a write sink, not an escape (issue #218)

Work order: PERPETUAL lap 4 — "keep going through any known bugs, work on
compiler stability, without changing syntax".

## Symptom

A build-and-print loop leaked without bound:

```briev
defn step(i: Int, cols: Int) -> Void {
    let acc: String = "row-" + (i as String);
    foreach k in 0..cols { acc = acc + "."; };
    print!(acc + "\n");
    term;
};
```

`spin` recursed to `N = 30_000_000`; RSS climbed monotonically (the reported
repro grew to hundreds of MB) instead of settling.

## Root cause

`Print#` is an intrinsic, so the walker models it through
`intrinsic_helper_effects`. That function copied the intrinsic's **arguments**
into a synthetic node and then `copy(arguments, param)` for **every** helper in
`intrinsic_helpers("Print#")`:

```
print_str_raw, print_str, print_int, print_bool, print_float,
__print_float64, put_char, stdout_byte, stdout_flush,
str_to_int, int_to_str, rt_free, briev_str_substr
```

`copy` is a real alias edge, so the printed string became reachable from
`int_to_str`'s incoming parameter — external storage, seeded inexact by
`seed_incoming_storage`. The allocation's owner then entered
`escape_barriers`, `classify()` reported
`"result image or payload can be caller-owned"`, and the whole defn was emitted
as a barrier: `__briev_region_suspend` on entry, frame retained forever, one
leaked string per call.

The family list conflates two different jobs:

- **liveness rooting** — the helpers must stay reachable, which needs call
  edges only;
- **argument-escape modelling** — only true when the callee stores the
  argument somewhere that outlives the call.

`Print#` writes through `write(2)`, which borrows the buffer for the duration of
the call and retains nothing (LLVM: `nocapture`). So its family must not
receive the argument at all.

A second, independent false positive sat in `Graph::syscall`: the
synchronously-borrowing branch escaped `contents(arg)` — the *owned contents* of
the buffer — even though the platform table (`config/memory-effects.toml`,
`[linux_x86_64] synchronous_borrowing`) exists precisely to say the interface
copies during the call and retains nothing. Unknown/unproved numbers must keep
escaping; the borrowed case must not.

## Fix

Both walkers (AST `src/analysis/reclamation/walk.rs` and HIR
`src/hir/reclamation/walk.rs`) change identically, so `plan_parity` holds:

1. `helper_argument_node(intrinsic, args) -> Option<Node>` returns `None` for
   `"Print#"` and otherwise builds the shared argument node as before.
2. `record_helper_effect(helper, arguments: Option<Node>, result)` keeps the
   call edge unconditionally and only performs the `copy(arguments, param)`
   loop when the node exists. The helpers' results still flow to the
   intrinsic's result.
3. `Print#`'s `Constraint::EscapeContents` push is deleted in both walkers.
   `EscapeContents` is not inert: `solve()` folds it into `escaped`, so the
   push was a second independent escape source for the printed argument.
4. `Graph::syscall` returns early (no escape) when every constant number is
   synchronously borrowing; the non-borrowed path escapes `points(arg)` as
   before.

## Evidence

`tests/fixtures/load/reclamation_print_loop.bv` samples `/proc/self/statm`
before and after 50 000 build-and-print iterations and exits 3 if RSS grows by
more than 128 pages.

| build | `@emit_row` region markers | fixture |
|---|---|---|
| `HEAD` (before fix) | `__briev_region_suspend` | exit 3 (RSS grew past the bound) |
| fix | `__briev_region_enter` / `__briev_region_leave` | exit 0, `print_regions_ok` |

`/tmp/repro218/leaky_print.bv` at 30 000 000 iterations × C=4:
RSS constant at 1780 kB across t = 1…5 s.

Bisect note: the `stdout_byte` lazy `Alloc#(STDOUT_CAP)` in
`lib/std/cast_lanes.bv` still classifies as a barrier on the committed stdlib,
but it is a one-time allocation, so it does not leak. Moving that buffer to a
static global is a separate cleanliness change and is not part of this fix.

## Regression test

`tests/reclamation_runtime.rs::printing_a_locally_built_string_stays_a_reclaimable_region`
builds the fixture and asserts exit 0 plus the `print_regions_ok` tail. The
fixture proves the property from inside the program (RSS), so the test needs no
valgrind and stays cheap (~6 s including the compiler build of the fixture).

Two unit tests in `src/analysis/reclamation/walk/tuple_fields_tests.rs` pin the
syscall half:

- `synchronously_borrowing_syscalls_do_not_retain_their_buffers` — write(2) and
  read(2) keep the buffer caller-owned, so the owner is a region.
- `selected_or_raw_tuple_contents_still_escape` now drives escape through an
  unproved syscall number. It previously used `SysCall#(1, …)` (write) as its
  escaping interface, which encoded exactly the false positive this lap
  removed; the tuple-provenance meaning is unchanged.

## Checked but not changed

`Count#` / `CharCount#` route a String through `briev_char_len` /
`briev_str_next_char`, the same "helper family copies the argument" shape. A
50 000-iteration `text::Length` probe (`/tmp/probe218/count_leak.bv`) emits
`__briev_region_enter` and holds RSS flat at 540 pages, so the shape does not
leak there and no widening was warranted. If a future read-only intrinsic
does leak through its helper row, the fix is the same one: withhold the
argument copy, keep the call edges.

## Verification

- `cargo test --lib reclamation` — 74 passed.
- `cargo test --test reclamation_runtime --test hir_reclamation_parity --test memory_campaign` — all passed.
- `bash scripts/gate.sh quick` — pass.
- `praetor validate --warn --target src/analysis/reclamation` and
  `--target src/hir/reclamation` — only the pre-existing over-100-line
  diagnostics on `expression`, `expression_type`, `expression_composite`.
