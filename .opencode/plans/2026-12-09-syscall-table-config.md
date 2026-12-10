# Syscall table → config + stdlib op-name migration

**Date:** 2026-12-09
**Status:** DONE for A/B/C/D except A4 (unknown-op diagnostic) — see *Execution record*
**Predecessor:** `2026-12-09-endprogram-fix-and-syntax.md` (the quoted-op-name fix that exposed this)

## Problem

`SysCall#(op-name, …)` is the correct *portable* surface: the program names an abstract op, and the target resolves the number. But the *table* of op→number lives in Rust (`resolve_syscall_number` in `src/backend/llvm/intrinsics.rs`) as two hand-written `match` blocks (x86_64 + asm-generic). That means:

1. **The compiler owns per-target knowledge it should derive** (Rule 2: "the compiler must pick the most efficient strategy for EVERY program automatically"; Rule 14: "the compiler teaches; stdlib learns").
2. **A new chip = new Rust `match` arm** — the "remember each chip permutation" disease the owner identified.
3. **The stdlib `SYS_*` constants** (`lib/std/posix/syscall.bv`) export x86_64 numbers as target-independent `export const` — the *user* must know the number per chip. This is the OPEN bug that keeps G2 red on aarch64 (`bind` issues syscall 49 = `chdir` on aarch64; `bind` is 200).

The fix has two halves:

- **A. Table to config** — the op→number table moves to `config/syscall-table.toml` (next to `config/targets.dbvl`), keyed by triple prefix. The Rust `match` blocks are deleted; `resolve_syscall_number` becomes a thin lookup over the loaded table. A *new chip* is a TOML section, not a Rust `match`.
- **B. Stdlib `SYS_*` migration** — every `syscall(SYS_X, …)` and raw `syscall(N, …)` call site becomes `SysCall#("X", …)` (the portable op-name spelling). The numeric constants in `lib/std/posix/syscall.bv` are deleted. The `syscall` variadic wrapper stays (it's the *arity* mechanism, not the *number* mechanism).

## What is NOT in scope

- **Header-derivation at compile time** (option 1 from the DISCUSS): reading `asm/unistd_*.h` from the sysroot at build time. This is the doctrine-correct *end-state* (the compiler derives the number from the target, like it derives the LLVM type from `(protocol, metadata)`), but it couples the build to header layout and needs an A/B before building (Rule 20). It is recorded here as the **retirement target** for the config table, per Rule 24 ("existence proofs must carry a retirement gate"). The config table is the *near-term* fix; header-derivation is the *end-state*.
- **`SysCallRaw#` numeric escape as a primary surface.** The numeric first-arg stays accepted (it's the interpreter's little-endian path and the escape hatch), but nothing in stdlib uses it after this change.
- **wasm32 syscall support.** wasm32 has no Linux syscall ABI; the table simply has no wasm32 section, and the diagnostic is the honest answer ("not supported on this target"), matching how the wasm32 debt lanes are tracked today.

## Research findings

### Current state of the table

`resolve_syscall_number(op, triple)` in `src/backend/llvm/intrinsics.rs`:
- `triple.starts_with("aarch64") || triple.starts_with("riscv64")` → asm-generic table (~45 ops).
- else → x86_64 table (~60 ops).
- The interpreter has a *separate* `resolve_syscall_number_interp(name)` (x86_64 numbers only, ~40 ops) in `src/interpreter/intrinsics.rs`.

The two tables are **not in lockstep** — the interpreter's table is a subset of the backend's x86_64 table, and it has no per-target awareness at all. This is the latent bug: the interpreter and the backend can disagree on the same op name.

### Current state of the stdlib

`lib/std/posix/syscall.bv` exports ~60 `export const SYS_*: Int` (all x86_64 numbers) + the variadic `syscall(nr, ...args)` wrapper.

Call sites that use the constants or raw numbers:

| File | Pattern | Count |
|---|---|---|
| `lib/std/net/socket.bv` | `syscall(SYS_X, …)` | 24 |
| `lib/std/os/fs.bv` | `syscall(SYS_X, …)` + raw `syscall(N, …)` | 6 + 5 |
| `lib/std/os/dir.bv` | raw `syscall(N, …)` | 4 |
| `lib/std/posix/io.bv` | raw `syscall(N, …)` | 7 |
| `lib/std/posix/process.bv` | raw `syscall(N, …)` | 3 |
| `lib/std/os/time.bv` | `syscall(SYS_X, …)` | 2 |
| `lib/std/os/tty.bv` | `syscall(SYS_X, …)` | 2 |
| `lib/std/cast_lanes.bv` | `SysCall#("Write", …)` (already migrated) | 2 |

Total: ~58 call sites to migrate.

### Op-name audit: stdlib ops vs resolver coverage

The resolver (backend) covers: Accept, Bind, Brk, ChDir, ChMod, ChOwn, ClockGetTime, ClockMonotonic, ClockSetTime, Clone, Close, Connect, CopyFileRange, Dup, Exit, Fcntl, FStat, FSync, FTruncate, Futex, GetCwd, GetEgid, GetEuid, GetGid, GetPgid, GetPid, GetPPid, GetRandom, GetSid, GetSockOpt, GetUid, IoCtl, Listen, LSeek, Membarrier, MkDir, MkDt, Mlock, Mmap, Mprotect, Mremap, Munmap, NanoSleep, Open, Openat, Pipe, PRead, PWrite, Read, ReadLink, Recv, RecvFrom, RmDir, RtSigAction, RtSigProcmask, SchedYield, SemCtl, SemGet, SemOp, Send, SendTo, SetSockOpt, ShmAt, ShmDt, ShmGet, Shutdown, Socket, Stat, UMask, Unlink, Write.

**Ops the stdlib needs but the resolver does NOT cover:**

| Stdlib op | x86_64 number | asm-generic number | Action |
|---|---|---|---|
| `GetSockName` | 51 | 205 | Add to resolver |
| `ExecVe` | 59 | 221 | Add to resolver |
| `Wait4` | 61 | 261 | Add to resolver |
| `GetDents64` | 217 | 26 | Add to resolver |
| `ExitGroup` | 231 | 93 (Exit) | Map to `Exit` (asm-generic has no exit_group; the interpreter's `exit_group` path uses `Exit`) |
| `GetCwd` (raw 79 in io.bv) | 79 | 17 | Already covered |
| `LSeek` (raw 8 in io.bv) | 8 | 62 | Already covered |
| `Open` (raw 2) | 2 | 56 | Already covered |
| `Close` (raw 3) | 3 | 57 | Already covered |
| `Read` (raw 0) | 0 | 63 | Already covered |
| `Write` (raw 1) | 1 | 64 | Already covered |
| `Unlink` (raw 87 in fs.bv) | 87 | 36 | Already covered |
| `MkDir` (raw 83 in fs.bv) | 83 | 34 | Already covered |

So: **4 new ops** to add to the resolver (`GetSockName`, `ExecVe`, `Wait4`, `GetDents64`), and **1 mapping** (`ExitGroup` → `Exit` on asm-generic; `ExitGroup` = 231 on x86_64).

### Header verification

The cross sysroots have the headers:
- `/usr/aarch64-linux-gnu/include/asm/unistd_64.h` — `__NR_bind = 200`, `__NR_socket = 198`, `__NR_read = 63`, `__NR_write = 64`, `__NR_exit = 93`.
- `/usr/riscv64-linux-gnu/include/asm/unistd_64.h` — same asm-generic numbers.
- `/usr/include/asm/unistd_64.h` — x86_64 numbers.

The F4 header-conformance test (`tests/stdlib_header_conformance.rs`) already compiled a C probe against these headers, so the machinery exists.

### IR A/B concern

The config table values must be **byte-identical** to the current Rust table values (this is a relocation, not a behavior change). The IR A/B gate (`cross_target_ir.sh`) will confirm: the emitted immediates must be identical before/after.

## Plan

### Part A — Table to config

**A1. New config file: `config/syscall-table.toml`**

```toml
# Syscall op-name → per-target number table.
# The compiler derives the syscall number from the target; the program
# declares the op name. This table is the target's ABI fact, not the
# program's.
#
# Triple prefixes map to sections:
#   x86_64  → [x86_64]
#   aarch64 → [asm-generic]
#   riscv64 → [asm-generic]
#
# To add a new chip: add a section + a triple→section mapping. No Rust
# `match` arm needed.
#
# Retirement gate (Rule 24): when header-derivation (reading
# asm/unistd_*.h from the sysroot) is proven across all shipped targets,
# this table retires into the compiler's derivation. Until then, the
# gate proves the table matches the target's actual headers.

[x86_64]
Read = 0
Write = 1
Open = 2
Close = 3
Stat = 4
FStat = 5
LSeek = 8
Mmap = 9
Munmap = 11
Brk = 12
RtSigAction = 13
RtSigProcmask = 14
IoCtl = 16
Pipe = 22
SchedYield = 24
NanoSleep = 35
GetPid = 39
GetPPid = 110
Socket = 41
Connect = 42
Accept = 43
Send = 44
Recv = 45
SendTo = 44
RecvFrom = 45
Bind = 49
Listen = 50
Exit = 60
Fcntl = 72
GetCwd = 79
MkDir = 83
Unlink = 87
MkNod = 133
Clone = 56
ExecVe = 59
Wait4 = 61
GetSockName = 51
SetSockOpt = 54
GetSockOpt = 55
Shutdown = 48
ClockGetTime = 228
ExitGroup = 231
GetDents64 = 217
Mlock = 149
Munlock = 150
Getrlimit = 97
Sethlimit = 160
# ... (full x86_64 table from the current Rust match)

[asm-generic]
Read = 63
Write = 64
Open = 56
Close = 57
Stat = 179
FStat = 80
LSeek = 62
Mmap = 222
Munmap = 215
Mremap = 216
Brk = 214
RtSigAction = 134
RtSigProcmask = 135
IoCtl = 29
Pipe = 59
SchedYield = 124
NanoSleep = 101
GetPid = 172
GetPPid = 173
Socket = 198
Connect = 203
Accept = 202
Send = 211
Recv = 207
SendTo = 206
RecvFrom = 209
Bind = 200
Listen = 201
Exit = 93
Fcntl = 25
GetCwd = 17
MkDir = 34
Unlink = 36
Clone = 220
ExecVe = 221
Wait4 = 261
GetSockName = 205
SetSockOpt = 208
GetSockOpt = 204
Shutdown = 210
ClockGetTime = 113
GetDents64 = 26
Mlock = 221
# ... (full asm-generic table from the current Rust match)

[lookup]
x86_64 = "x86_64"
aarch64 = "asm-generic"
riscv64 = "asm-generic"
```

**A2. Rust side: `resolve_syscall_number` becomes a thin lookup**

```rust
/// Resolve a PascalCase abstract op name to a syscall number for the target.
/// 2026-12-09 (syscall-table-config): the table moved from Rust `match`
/// blocks to `config/syscall-table.toml`. This function is now a thin
/// lookup over the loaded table. A new chip is a TOML section, not a
/// Rust `match` arm.
pub(crate) fn resolve_syscall_number(op: &str, triple: &str) -> Option<i64> {
    let section = syscall_table_section(triple)?;
    syscall_table_lookup(section, op)
}
```

The table is loaded once (memoized) from `config/syscall-table.toml`. The interpreter's `resolve_syscall_number_interp` reads the *same* config file (x86_64 section, since the interpreter is host-native), so the two are structurally in lockstep.

**A3. New ops added to the table**

`GetSockName`, `ExecVe`, `Wait4`, `GetDents64` are added to both sections (values verified against the headers). `ExitGroup` maps to `Exit` on asm-generic (no `exit_group` syscall on asm-generic; the `exit_group` path uses `Exit`).

**A4. Diagnostic for unknown op**

```rust
fn resolve_syscall_number(op: &str, triple: &str) -> Result<i64, String> {
    // ... lookup ...
    Err(format!(
        "syscall op `{op}` is not in the syscall table for target `{triple}` — \
         add it to config/syscall-table.toml or use a raw number (SysCall#(N, …))"
    ))
}
```

This replaces the silent `None` / `emit_arg_i64` fallback for *quoted* op names (the portable spelling). A raw number (`SysCall#(N, …)`) is still accepted as the escape hatch, but it is no longer the primary surface.

**A5. Tests**

- `syscall_table_tests` (existing, 3 tests) updated to pin values *from the config file*, not from Rust literals.
- New test: `unknown_op_is_a_compile_error` — a quoted op name not in the table produces a named diagnostic.
- New test: `table_matches_headers` — for each shipped triple, the config table values match the `asm/unistd_*.h` values (the F4 header-conformance machinery).
- IR A/B: `cross_target_ir.sh` sweep confirms byte-identical emitted immediates before/after.

### Part B — Stdlib `SYS_*` migration

**B1. `lib/std/posix/syscall.bv`**

- Delete all `export const SYS_*: Int` lines.
- Keep the variadic `syscall(nr, ...args)` wrapper (it's the *arity* mechanism; the `nr` parameter is now an op-name `String` or a raw `Int`).
- Update the doc comment: "syscall numbers are per-target; the op-name spelling is portable. See `config/syscall-table.toml`."

**B2. Call-site migration**

Every `syscall(SYS_X, …)` and raw `syscall(N, …)` becomes `SysCall#("X", …)`:

| File | Migration |
|---|---|
| `lib/std/net/socket.bv` | 24 sites: `syscall(SYS_X, …)` → `SysCall#("X", …)` |
| `lib/std/os/fs.bv` | 6 + 5 sites: `syscall(SYS_X, …)` + raw `syscall(N, …)` → `SysCall#("X", …)` |
| `lib/std/os/dir.bv` | 4 sites: raw `syscall(N, …)` → `SysCall#("X", …)` |
| `lib/std/posix/io.bv` | 7 sites: raw `syscall(N, …)` → `SysCall#("X", …)` |
| `lib/std/posix/process.bv` | 3 sites: raw `syscall(N, …)` → `SysCall#("X", …)` |
| `lib/std/os/time.bv` | 2 sites: `syscall(SYS_X, …)` → `SysCall#("X", …)` |
| `lib/std/os/tty.bv` | 2 sites: `syscall(SYS_X, …)` → `SysCall#("X", …)` |

The `syscall` variadic wrapper is *no longer used* for the number (it's now a thin arity-dispatcher that takes an op-name `String` as `nr`). It stays in stdlib for backward compatibility but the stdlib's own call sites use `SysCall#` directly.

**B3. `tests/stdlib_header_conformance.rs`**

- Add a negative check: no `SYS_*` constant may survive in `lib/std/` (the F4 sweep).
- The positive check (header values match the config table) is the new `table_matches_headers` test from A5.

### Part C — Verification (per the project's own protocols)

1. **IR A/B:** compile the corpus before/after on x86_64 — the emitted immediates must be *byte-identical* (the config values equal today's Rust values; this is a relocation, not a behavior change). `cross_target_ir.sh` sweep.
2. **G2:** `bash scripts/cross_target_output.sh aarch64-unknown-linux-gnu` — the task-board backend must flip from `rc=0` + `-14` to matching native behaviour (the `bind` op resolves to 200, not 49).
3. **Quick gate:** `bash scripts/gate.sh quick` — green.
4. **`cross_target_ir.sh` sweep:** zero new debt on aarch64/riscv64/wasm32.

### Part D — Documentation

- **SPEC §19.5** (quoted op-name spelling): add a note that the op-name is resolved per target via `config/syscall-table.toml`; the raw-number spelling is the escape hatch, not the primary surface.
- **BUGS.md:** close the OPEN bug (2026-12-09 stdlib `SYS_*` constants) — the migration is the fix.
- **`docs/architecture/compiler-correctness.md`:** add a section "Syscall table is config, not Rust" — the doctrine: the compiler derives the number from the target; the table is the target's ABI fact; a new chip is a TOML section.
- **Plan retirement gate:** header-derivation is the end-state (Rule 24). When it is proven across all shipped targets, the config table retires into the compiler's derivation. The gate that proves this: `table_matches_headers` passes on all shipped triples, and the header-derivation path produces byte-identical numbers to the config table.

## Risks

1. **Interpreter/backend lockstep.** The interpreter's `resolve_syscall_number_interp` is x86_64-only and a subset of the backend's table. After this change, both read the same config file (x86_64 section for the interpreter), so they are structurally in lockstep. The interpreter does not do per-target resolution (it's host-native), which is correct.

2. **`ExitGroup` mapping.** On asm-generic, there is no `exit_group` syscall; the `exit_group` path uses `Exit` (93). The config table maps `ExitGroup` → `Exit` on asm-generic. This is a *semantic* mapping, not a number lookup — it must be documented.

3. **IR A/B byte-identity.** The config table values must be byte-identical to the current Rust table values. If a value is wrong, the IR A/B gate catches it.

4. **The `syscall` variadic wrapper.** After the migration, the wrapper is no longer used for the number (it's now a thin arity-dispatcher). It stays in stdlib for backward compatibility, but the stdlib's own call sites use `SysCall#` directly. The wrapper's `nr` parameter type changes from `Int` to `Int | String` (the typechecker already accepts both).

5. **wasm32.** No wasm32 section in the table. A quoted op name on wasm32 produces the diagnostic "not supported on this target." This is the honest answer, matching how the wasm32 debt lanes are tracked.

## Scope estimate

- **Part A (table to config):** ~200 lines of Rust (delete two `match` blocks, add a TOML loader + lookup), ~120 lines of TOML, ~100 lines of tests.
- **Part B (stdlib migration):** ~58 call sites across 7 files, ~60 lines deleted from `syscall.bv`, ~10 lines of test changes.
- **Part C (verification):** existing gates, no new infrastructure.
- **Part D (docs):** ~50 lines across 4 files.

Total: ~400 lines changed, ~100 lines added, ~100 lines deleted.

## Success criteria

1. `config/syscall-table.toml` exists and is the single source of truth for op→number.
2. `resolve_syscall_number` is a thin lookup over the table (no Rust `match` blocks).
3. The interpreter and the backend read the same table (structurally in lockstep).
4. No `SYS_*` constant survives in `lib/std/`.
5. No raw `syscall(N, …)` call site survives in `lib/std/` (all use `SysCall#("X", …)`).
6. IR A/B: byte-identical emitted immediates on x86_64 (relocation, not behavior change).
7. G2: aarch64 task-board backend matches native behaviour (bind = 200, not 49).
8. Quick gate: green.
9. `cross_target_ir.sh` sweep: zero new debt.
10. BUGS.md: the OPEN `SYS_*` bug is closed.

## Execution record (2026-12-09)

### What landed

| Step | Result |
|---|---|
| A1 table | `config/syscall-table.toml`, **161 rows** (`[x86_64]` 94, `[asm-generic]` 73), each row `op = { n = N, hdr = "macro" }`, alphabetically sorted. Authored from the target headers by `/tmp/gennr.py`, not transcribed. |
| A2 lookup | `syscall_table_section` / `syscall_table_lookup` + memoized `OnceLock<toml::Value>` over `include_str!`; old `match` blocks deleted. Interpreter reads `[x86_64]` from the same file. |
| A3 ops | `GetSockName`, `ExecVe`, `Wait4`, `GetDents64`, `ExitGroup`, plus `SocketPair`, `PPoll`, `Poll`, `Fork`. |
| A4 diagnostic | **NOT DONE** — see *Deferred*. |
| A5 tests | `syscall_table_tests` 5/5, including `table_covers_new_stdlib_ops`. |
| B1/B2 stdlib | All ~60 `SYS_*` deleted; every call site names its op: `os/fs`, `os/dir`, `os/time`, `os/tty`, `os/poll`, `posix/io`, `posix/process`, `net/socket`, `net/nonblocking`, `net/evented`, `cast_lanes`, plus `tests/tier1/*` and `tests/fixtures/load/*`. |
| B3 gate | `stdlib_header_conformance`: no `SYS_*` **and** no `SysCall#(<digits>` may survive, over a **recursive** walk (the first version scanned one directory and inspected almost nothing — the exact laundering failure mode). |
| C | aarch64 + riscv64 green on the full 442-program corpus; quick gate green. |
| D | SPEC §19.5, BUGS.md (closed), `docs/architecture/compiler-correctness.md`. |

### Corrections the plan did not anticipate

1. **`table_matches_headers` caught six wrong inherited rows.** The Rust `match` blocks were not merely misplaced, they were *wrong*: asm-generic `GetDents64` 26→61, `Wait4` 261→260, `GetSockName` 205→204, `Mlock` 221→228; x86_64 `GetPPid` 40→110, `ClockSetTime` 229→227. `GetDents64` in particular was wrong on **both** sections, and `asm-generic` was also missing `exit_group` (94) entirely. Cost of the two `match` blocks: six silent wrong numbers, zero checks.
2. **`Poll` has no asm-generic counterpart at all.** The plan assumed the `SYS_*` constants were the whole bug. `poll(2)` exists only on x86_64; asm-generic has `ppoll`. `poll_wait` now issues `PPoll` (271/73) with the timeout in a timespec and a NULL sigset, which IS `poll(2)` on every ABI. This was silently breaking all evented I/O on aarch64 (the wait returned an error the caller read as "not ready").
3. **`Fork` likewise.** `http_client_smoke` forked with raw 57; asm-generic has no `fork`. `Clone` with `SIGCHLD` and a null stack IS `fork(2)` on every Linux ABI, so the fixture moved to `Clone` and stayed in the compared corpus.
4. **Four raw literals in `net/nonblocking.bv`** (41/44/45/55) survived the constant sweep — a `SYS_*` scan cannot see a number written directly. On aarch64, 55 is `fchownat`, so `sock_pending_error` read `SO_ERROR` through an arbitrary pointer. This is why B3 needed the second, call-site-level check.
5. **The G2 gate itself was manufacturing its report** — five defects (duplicate basenames, `pipefail`/`head` SIGPIPE, pinned firmware, non-terminating reactors, stale `.ll`). Recorded in `docs/architecture/compiler-correctness.md`.
6. **Two `config/asm-lowering.dbvl` gaps** the corrected gate then hit: no `aarch64` row for `Rdtsc` (compiler **panic** on a valid program) and a missing comma in the aarch64 `Prefetch` template (`prfm pldl1keep [x0]`). Both fixed as data, per that file's own rule.
7. **A real generic-struct layout bug** (`tests/tier1/generic_struct_match.bv`): the constructor emits the base layout while the projection reads the mono layout, so `gen()` is an OOB read that answers differently at `-O2`, `-O3` and on aarch64. Logged OPEN in BUGS.md; carried in the gate's `DECLARED_FAILURES` with a ratchet that fails the moment it passes.

### Deferred

- **A4 — unknown-op diagnostic.** Still `panic!`/silent-fallback territory: the LLVM emitter has **no user-facing diagnostic channel** (`emit_*` returns values, `backend.warnings()` is consumed only by tests), so the honest fix is an error channel from the emitter to the driver, not a local patch. Recorded in BUGS.md. Until then, an op the target's table lacks keeps ordinary value semantics (documented in SPEC §19.5), and the gates above are what keep the stdlib from relying on that path.

### Retirement gate (Rule 24)

Header-derivation remains the end-state: read `asm/unistd_*.h` from the target sysroot and derive the number, so the table retires. Until then the config table is the near-term fix and `syscall_table_matches_installed_headers` is the proof that it equals the target's own headers. Retirement condition: header-derivation produces byte-identical numbers to the table on every shipped triple, and `cross_target_output.sh` + `stdlib_header_conformance` stay green with the table deleted.
