# Plan: endprogram segfault fix + syntax updates

## Invariants

1. `endprogram` must not segfault — it must emit a correct `syscall` instruction with the syscall number (not the op name string).
2. The SPEC must document that `}` and `};` are both valid for body endings.
3. The SPEC must document that match arms can end with `,` or `;` (the last arm may omit both).
4. The compiler must not warn or error on the new syntax.

## Phase 1: Fix the endprogram segfault

### Root cause

The `exit_prog` function emits an inline assembly `syscall` instruction using the op name string ("Exit") as the syscall number, instead of resolving it to the actual syscall number (60 on x86_64).

The IR shows:
```llvm
%t3 = bitcast <{ i64, [5 x i8] }>* @str.5 to ptr
%t4 = ptrtoint ptr %t3 to i64
%t1 = call i64 asm sideeffect "syscall", "={rax},{rax},{rdi},..." (i64 %t4, i64 %arg0, ...)
```

`@str.5` contains the string "Exit" (the op name). The `ptrtoint` converts the address of the string to an integer, which is NOT the syscall number.

### Fix (as built)

1. `src/backend/llvm/intrinsics.rs::emit_syscall` — new `Expr::Quoted` arm that
   calls `quoted_syscall_op(bytes, triple)`; `None` for an unknown name so a
   String-valued wrapper parameter still emits as an ordinary value.
2. `src/interpreter/intrinsics.rs` — the `SysCall#` `Value::Bits` arm tries
   `str::from_utf8(..).and_then(resolve_syscall_number_interp)` BEFORE the
   little-endian numeric reading (`"Exit"` must be 60, not `0x74697845`).
3. The interpreter is the reference, so the backend arm mirrors it exactly.

The op name is the PORTABLE spelling and stays: a raw number is correct only
on the triple it was written for (231 is `exit_group` on x86_64 but `ioctl` on
aarch64). The compiler resolves it; the source does not choose a target.

### Files modified

- `src/backend/llvm/intrinsics.rs` (emit_syscall + `quoted_syscall_op` + tests)
- `src/interpreter/intrinsics.rs` (op-name-first resolution)
- `tests/endprogram_status.rs` (new direct quoted-form case)

### Tests

1. Create a test program that uses `endprogram` in a `node`
2. Verify that it compiles and runs without segfaulting
3. Verify that the exit code is correct

## Phase 2: Update the SPEC for syntax changes

### Changes

1. Add a section to the SPEC documenting that `}` and `};` are both valid for body endings (the `;` is optional).
2. Add a section documenting that match arms can end with `,` or `;` (the last arm may omit both).

### Files to modify

- `spec/SPEC.md` (add the syntax documentation)

### Tests

1. Verify that the compiler accepts `}` and `};` for body endings
2. Verify that the compiler accepts match arms with and without commas

## Phase 3: Verify the compiler doesn't warn or error on the new syntax

### Tests

1. Create test programs that use the new syntax
2. Verify that the compiler accepts them without warnings or errors
3. Verify that the programs compile and run correctly

## Verification checklist

- [x] `endprogram` does not segfault (`node`, and plain `defn main`)
- [x] The exit code is correct (`Print#` form exits 0, operand form exits &0xFF)
- [x] The SPEC documents the new syntax (§5.3 body termination, §11.3 arms)
- [x] The compiler accepts the new syntax without warnings or errors
  (17 spelling cases `check`ed: 14 clean, and the 3 `hold` cases stop at the
  law-placement rule "use `when` for a runtime guard" — identically in both
  spellings, so the asymmetry is gone)

## Result record (2026-12-09)

Root cause was not in `emit_toplevel`: it was `emit_syscall`'s dispatch on the
FIRST argument's expression kind. `Expr::Identifier` resolved; `Expr::Quoted`
did not. The stdlib had been migrated to the quoted spelling hours earlier
(`6c0553662`), which silently invalidated every `endprogram`.

Two gates should have caught it and did not:

- `tests/endprogram_status.rs` already built and ran exactly this fixture but
  is not in `scripts/gate.sh quick`'s selection.
- G2 (`scripts/cross_target_output.sh`) reports it as a target mismatch, but
  the corpus default is `MAX_PROGS=10` and the run had not been repeated after
the stdlib migration.

Parser asymmetry fixed in the same pass: `when`, `hold` and a block-bodied
`init` required the `;`, while every other body kind accepted `}` alone. The
parser now has one helper, `eat_body_terminator()`, and every body-closing site
calls it.

Regression pins added:

| Test | Pins |
|---|---|
| `syscall_table_tests::quoted_op_name_resolves_per_triple` | Exit/Write/ClockMonotonic per triple; unknown triple → `None` |
| `syscall_table_tests::quoted_non_op_name_is_not_resolved` | a String-valued argument is not mistaken for an op name |
| `tests/endprogram_status.rs::quoted_syscall_op_name_exits_with_the_number` | the user-facing quoted surface runs |
| `tests/body_terminator_symmetry.rs` | 15 body kinds: both spellings parse to identical canonical text; 3 non-body statements still require `;` |

Documentation updated: `spec/SPEC.md` §5.3 + §11.3 + §19.5, `BUGS.md`
(2026-12-09), `docs/architecture/compiler-correctness.md` ("Executable surfaces
a corpus cannot see").

### G2 after the fix (2026-12-09)
`bash scripts/cross_target_output.sh aarch64-unknown-linux-gnu`
(`MAX_PROGS=12`, 7 native-OK programs): one finding, and it changed shape for
the better.

| | before the fix | after the fix |
|---|---|---|
| `examples/apps/task_board/backend/main.bv` on aarch64 | `rc=139` (segfault) vs native `124` (server idle) | `rc=0` vs native `124`; the program now runs and prints `-14` |

The remaining mismatch is a **new, separate bug**, not a regression: the
aarch64 build issues syscall 49 for `bind(2)` — `lib/std/posix/syscall.bv`
exports x86_64 numbers as target-independent constants, and 49 is `chdir` on
aarch64 (`bind` is 200). The kernel answered `-EFAULT` because it tried to
`chdir` to address 3. Logged OPEN in `BUGS.md` with the repro and the fix
shape (migrate the remaining `SYS_*` call sites to quoted op names, delete the
numeric table). G2 stays red until that lands — that is the gate doing its
job, and it is the first finding it has produced against a running program.

### Gate findings from the first full quick-gate run (2026-12-09)

The quick gate was run end-to-end after the fix (`4297 passed, 3 failed`) and it
found three defects, all in the *gates* rather than the compiler:

| Failure | Cause | Fix |
|---|---|---|
| `ir_skeleton_sweep` — 20 fixtures "drifted" | `.ir.skeleton` pins were gitignored (build-artifact pattern), so they were machine-local and older than the stdlib syscall migration; a fresh checkout has zero pins | `.gitignore` re-includes `!tests/tier1/*.ir.skeleton`; the sweep now FAILS on a missing pin instead of skipping it; pins refreshed against the fixed compiler |
| `float32_storage_width_interpreter_matches_native` | golden was `"\n"`; the program prints nothing (`endprogram Print#("")`) | golden corrected to empty |
| `spawn_await_segments_interpreter_matches_native` | golden was `"21|7\n"`; the program prints `21|7` | golden corrected (plain sibling fixture `spawn_await_segments.bv` already pinned `21|7`) |

Lesson recorded in `BUGS.md`: a pin the VCS ignores is a pin that exists on
one machine, and a skip-on-missing-sidecar branch turns "inspecting nothing"
into a green tick until the floor assert at the very end.

### Quick-gate wiring (2026-12-09)

Two suites that existed but were never selected are now part of
`QUICK_INTEGRATIONS` (`scripts/gate_selection.py`):

- `endprogram_status` — 7 real programs build+run through the exit path (~11 s).
  It existed before the `endprogram` segfault and nothing ran it.
- `body_terminator_symmetry` — 15 body kinds, formatter round-trip (ms).
