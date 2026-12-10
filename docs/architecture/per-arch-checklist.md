# Per-architecture checklist

**Added 2026-12-10** (plan `2026-12-09-hardware-closure-and-allocation.md` §3 W5).

A new chip is a configuration + proof exercise, not a new `match` arm. This page
lists every place an architecture touches and **the gate that proves it**, so
"it works on x86-64" can never stand in for "it is correct".

The rule behind the list is Golden Rule 15/19: the compiler may not know type or
chip names. What varies per chip is data (`config/`) or a derivable fact
(`TypeUniverse` + `CastingGraph` + the target triple) — never a hand-written
branch.

---

## 1. Declare the target

| Where | What |
|---|---|
| `config/targets.dbvl` | the `target.<prefix>` tuning row (float registers, dense-compute density, vector min width, ISR mechanism, frame limit, reserved temps) |

**Prove it:** `cargo test --lib` (target-config parity: the `.toml` and `.dbvl`
tables must agree while both exist).

## 2. Syscall ABI

| Where | What |
|---|---|
| `config/syscall-table.toml` | a `[<arch>]` section of `op = { n = N, hdr = "<macro>" }` rows, **plus** a `[lookup] <arch> = "<section>"` row |

Two rules that this table exists to enforce:

- **The op name is the program surface; the number is the chip's fact.** A
  program writes `SysCall#("Bind", …)`; `SysCall#(49, …)` is a raw escape hatch
  that is correct on exactly one triple (49 is `bind` on x86-64 and `chdir` on
  aarch64).
- **Every row names the header macro it mirrors.** The table is never
  transcribed by trust.

**Prove it:** `cargo test --test stdlib_header_conformance` — reads the target's
own `asm/unistd_64.h` and fails when `n` disagrees with `__NR_<hdr>`; also
rejects a surviving `SYS_*` constant and any numeric `SysCall#(` call site.

Host-native fallback: the reference interpreter picks its section from the same
`[lookup]` table using `std::env::consts::ARCH`, so the interpreter and the
backend cannot disagree about what an op name means.

## 3. Inline assembly and instruction forms

| Where | What |
|---|---|
| `config/asm-lowering.dbvl` | op → instruction forms for the chip |
| `config/asm-operand-classes.dbvl` | operand class constraints |

Two regressions worth remembering, both caught only by a real cross build:

- **aarch64 `brk`**: three operands were emitted against two constraints; every
  arena program was uncompilable on aarch64.
- **aarch64 `svc`**: the syscall number was passed without tying `x8` to the
  number, so the *previous* syscall's number was used. The number must be an
  input operand bound to `x8`, not a `lateout`.

**Prove it:** `bash scripts/cross_target_ir.sh` — compiles the corpus for the
triple and validates the emitted IR.

## 4. Width discipline

A literal width (`i64`) is invisible on x86-64 and wrong on every 32-bit target.
Widths come from the value (`operand_width`), the target (`ctx.int_bits`), or
the casting graph.

| Where | What |
|---|---|
| `config/width-literals.toml` | the one-way budget; a count may only fall |

**Prove it:** `cargo test --test width_literal_ratchet` (counted budgets; names
the file and the delta). Add the triple to `config/cross-target-baseline.toml`
so the invalid-IR count is recorded and may only decrease.

## 5. Surface declaration

| Where | What |
|---|---|
| `src/backend/capabilities.rs` | declare what this backend can emit; reject the rest with what/why/fix |
| `src/intrinsic_signatures.rs` + `src/backend/llvm/intrinsics.rs` | an intrinsic that is genuinely hardware-specific |

An intrinsic whose behaviour is expressible in Briev belongs in `lib/std`, not
in a per-chip arm (Golden Rule 14). The `--no-stdlib` test decides:
`rm -rf lib/std && brievc --no-stdlib` still type-checking `let x: Int = 5` means
intrinsic; otherwise stdlib.

## 6. Output parity, not just validity

Valid IR is a floor, not an answer: two targets can each emit valid IR that
prints different numbers (see BUGS.md 2026-12-09, generic struct literal).

**Prove it:** `bash scripts/cross_target_output.sh` — builds, links and runs the
corpus and diffs observable output per target; and
`bash benchmarks/toolchain_matrix.sh` for per-installed-clang verdicts.

---

## Adding a chip, in order

1. `targets.dbvl` row → `cargo test --lib`.
2. `syscall-table.toml` section + `[lookup]` row, authored from the chip's
   headers → `cargo test --test stdlib_header_conformance`.
3. `asm-lowering.dbvl` / `asm-operand-classes.dbvl` forms →
   `bash scripts/cross_target_ir.sh`.
4. `cross-target-baseline.toml` entry → `cargo test --test cross_target_baseline`.
5. `capabilities.rs` surface → out-of-surface programs must be refused with
   what/why/fix, not emitted wrongly.
6. Run the whole corpus, not a sample → `scripts/cross_target_output.sh`,
   `benchmarks/toolchain_matrix.sh`.

A chip is "supported" when each row above is proven, not when it compiles a
hello-world. The checklist exists because three separate waves (2026-11-25
wasm32, 2026-11-28 width channel, 2026-12-03 closure ABI) each shipped a chip
whose *sample* worked and whose *corpus* did not.
