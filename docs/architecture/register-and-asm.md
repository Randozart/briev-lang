# Registers, asm operands, and the prove/check/declare boundary

**2026-12-06** · status: DECIDED (B0 of
`.opencode/plans/2026-12-06-typed-asm-and-spec-conformance-plan.md`) · companions:
`docs/architecture/backend-contracts.md` (lane charters), SPEC §17.4/§17.5
(intrinsics), SPEC §15.4c (range types).

This records what the compiler knows about machine registers, where each fact
lives, and which of the three stances — *prove*, *check*, *declare* — each
surface takes. Nothing here is new machinery: it is the boundary that the asm
and register surfaces must not cross.

## The three stances

| Stance | Meaning | Where it is used | Never allowed |
|---|---|---|---|
| **Prove** | The compiler derives the fact and may remove a check (Rule 25) | a range type's bound (`Int in 0..W`), a `checkfree` guard, `.bad`'s `[post: rN preserved]` | deleting the source guard as "the optimization" |
| **Check** | The compiler verifies a claim it was given | `Asm#`'s typed operands, a `frame defn`'s `sp` balance, `reg` on a lane with a memory-space model | silently ignoring an unverifiable claim |
| **Declare** | The author states intent the compiler cannot verify, and the surface says so | raw-mode `asm "...":` clobbers, `.bad` handwritten bodies | letting a declare surface masquerade as a check |

The failure this document exists to prevent is the fourth option: **accept and
drop**. `reg let x = ...` did exactly that on the native LLVM lane — no pin, no
constraint, no diagnostic — until 2026-12-06 (`a714bf8ef`, B6).

## Decisions

**D2 — raw mode survives (declare).** `asm "..."` without an operand list stays
the disclosed escape: the text reaches the assembler unchanged. It is *declared*,
not checked, and the diagnostic says so. B4 adds an optional clobber string
without migrating the RV64 examples: a clobber list narrows what the compiler
must assume is destroyed, it does not verify the body.

**D3 — a physical stack pointer write is checkable (check).** `sp` is the one
register whose misuse is a one-way trap, so writing it needs an obligation, not
a comment: `WritePhysReg#` on `sp` requires the enclosing defn to be
`frame defn`, and `check_frame_defns` (modelled on `checkfree`,
`src/typechecker/mod.rs`) verifies the epilogue restores the entry balance.
`WritePhysReg#` on any other register needs no modifier.

**D4 — the boundary lives in SPEC §17** with the rest of the intrinsic tier, so
a new machine-level surface cannot land without a normative sentence.

**D5 — register classes are wide, not scalar.** `gpr64`, `vec128`, `fp`, `mask`,
`flags` — never a per-type list. Rust's `x86_64` operand model and GCC's
register-class matrix both split by class, because the class is what decides
which instruction forms are legal; a value's Briev type decides what the class
*holds*, not which registers exist.

**D6 — `ClMul#` is a bare intrinsic.** No `axiom defn` wrapper: the only statable
postcondition is a tautology, and SPEC refuses those.

**D1 — shift counts are TOTAL (settled 2026-12-06, superseding "mask").**
A count at or beyond the operand width yields `0` for `<<` and the sign fill for
`>>`; a count the compiler can read must be inside the width (`x << 64` is a
compile error); a count typed `Int in 0..W` needs no clamp because its bound is a
discharged obligation. Masking was rejected on evidence: it makes
`x << 64 == x`, which is the footgun the change exists to remove, and it silently
duplicates the count's meaning across targets. SPEC §17.4 states the rule;
§15.4c states the type that removes the clamp.

## The register table is `config/bad-registers.dbvl`

Measured 2026-12-06: there is **one** register table in the tree, and it is
already configuration — `config/bad-registers.dbvl`, loaded by
`src/backend/bad/registry.rs` (`BadRegisters::load`, `include_str!`), with one row
per portable register (`r0`–`r15`, `sp`, `pc`) and per-target fields
`target:assembler-token:property`, where the property is `caller`
(caller-saved), `callee` (callee-saved), `ro` (read-only) or empty.

Consequences, so B1 does not become a rename:

- A target **absent** from a row means the register does not exist there;
  referencing it is a loud capability error, never a silent remap.
- The token doubles as the target's source spelling (`%rax`, `x0`, `a0`,
  `xmm0`), so the same rows answer "which physical register is this?" for
  `.bad` bodies *and* for the physical-register intrinsics (B5a).
- B1 is therefore a **shared accessor** (portable name ⇄ per-target spelling ⇄
  preservation property ⇄ class), not a new file and not a second source of
  truth. Renaming the file would break `.bad` provenance for zero gain.
- Class data (D5) is the one genuinely new column; it belongs in a row schema
  added with its consumers (B2 + B3), not ahead of them.

## `ClMul#` — two blockers found before writing code

B3 was planned as "x86 `pclmulqdq`, aarch64 `pmull`, riscv64 absent". Two facts
measured 2026-12-06 delay it, and neither is a reason to special-case it:

1. **Toolchain availability.** Measured 2026-12-06: CI
   (`.github/actions/compiler-tools`) installs the distro `clang`/`llvm`
   packages on `ubuntu-24.04`, i.e. **LLVM 18**, and the LLVM **19.1.0** release
   notes' LLVM-IR changelog contains no `clmul` intrinsic at all — it arrived
   later (accepted locally by LLVM 23's `llvm-as`). `llvm.clmul.*` is therefore
   unavailable on the toolchain every PR runs, and emitting it would fail as
   "unknown intrinsic" rather than diagnose. The version-safe route is the
   per-target intrinsic the plan named (`llvm.x86.pclmulqdq`,
   `llvm.aarch64.neon.pmull64`), which is a per-target routing decision, not a
   single match arm.
2. **The result is 2× wide.** Carry-less multiply of two 64-bit values yields
   128 bits, and the language has no `i128` (SPEC §17.4 says so explicitly for
   `MulHigh#`). The width belongs to the **vector class** (`vec128`), which is
   exactly what B2's row schema introduces; shipping `ClMul#` first would either
   truncate silently or invent a second width convention.

So B3 rides B2 and inherits the class model; it is not a standalone match arm.

**Disposition (2026-12-06).** B2 has landed (operands carry their class), but B3
is **held** rather than shipped in a form that cannot be verified here, for
three measured reasons:

1. `llvm.clmul.*` does not exist on the LLVM 18 the CI runs, and the per-target
   forms (`llvm.x86.pclmulqdq`, `llvm.aarch64.neon.pmull64`, riscv64 `clmul`)
   each require a target feature that this compiler does not yet gate on — an
   ungated emission is an illegal instruction on a machine without the feature,
   which is worse than no intrinsic.
2. The result is 2× wide with no `i128` in the language, so the halves need a
   convention. The precedent is `Mul#`/`MulHigh#`: plain op returns the low
   half, `MulHigh#` the high. Carry-less should follow it — `ClMul#` low,
   `ClMulHigh#` high — but naming the pair commits the surface, so it is a
   recorded decision, not an implementation detail.
3. The portable software path already exists in `lib/std/checksum.bv`; the
   intrinsic is a performance escape, never a capability.

**Prerequisite for B3**: a per-target feature gate (the capabilities/config
channel that already answers "can this lane lower X?"), so the intrinsic is
either emitted legally or refused with a remedy naming the required feature.

## Open defects from this wave

Three were found and deliberately left open, each with its fix path recorded in
`BUGS.md` under *2026-12-06*: `resolve_real` rejecting portable register names
(worked around here), the tier1 corpus harness stopping at the first failure (so
the two new fixtures were verified by hand), and `Asm#`/physreg argument errors
aborting instead of diagnosing (pre-existing emit-path style).

## What `reg` means now

`reg` is a **memory-space annotation**, not a register pin. It is honoured where
a lane has a memory-space model (CIRCT's `MemHint::Reg`, the electronics dataflow
pass) and is a compile error everywhere else, naming both escapes: a `.bad`
unit's `pin`/`declarations`, or the `Asm#` operand contract for a value that must
ride a specific register. `BackendCapabilities::reg_memory_space` is the matrix
entry that makes the difference lane-explicit instead of accidental.

## Invariants

Canonical numbering lives in
`.opencode/plans/2026-12-06-typed-asm-and-spec-conformance-plan.md` (its `## Invariants`).

| # | Property | Pinned by |
|---|---|---|
| INV-9 | `reg` is rejected on a lane with no memory-space model, and the message names both escapes; a lane that consumes it still accepts it | `reg_is_rejected_on_the_llvm_lane_with_a_remedy`, `reg_still_works_on_accel_lanes` |
| INV-5/6 | A target absent from a register row is a capability error, never a remap; reserved registers are refused with a reason | `.bad` tests in `src/backend/bad/` |
| INV-12/13 | `WritePhysReg#` on `sp` is legal only in a `frame defn` whose last write restores the captured entry value; writing `sp` anywhere else is a compile error | `balanced_frame_defn_is_accepted`, `stack_pointer_write_without_the_modifier_is_rejected`, `frame_defn_must_end_with_the_captured_value`, `frame_defn_that_never_writes_the_stack_pointer_is_rejected` |
| INV-21 | A raw-mode `asm` is declared, never checked — and a declared clobber stops the allocator from keeping a live value in a destroyed register | `raw_clobber_tests` (absent declaration, parsed list, malformed, empty) |
