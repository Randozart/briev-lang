<!-- SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception -->
# Progressive specialization in Briev Assembly

**Discussion draft · 30 December 2026** · [Planning record](../plans/2026-12-30-094335-bad-progressive-specialization.md)

> Write portable assembly. Specialize only where you know better.

Start with the economy of an Ars Mutandi script. Keep the same program as you
learn what a particular machine rewards. Constrain one decision, inspect the
output, measure it and remove the constraint if it made things worse.

**All examples below are proposals.** The [current dialect](bad-dialect.md)
and [portability ledger](bad-portability-ledger.md) describe what ships.
The [backend](../../src/backend/bad/mod.rs) already supports symbolic operands,
portable registers, explicit bindings such as `let p = pin r5`, inline definitions,
ABI calls, `bootstrap` and `targ` rows with `=>`. Today's strict recipes give
us a baseline. The optimizer, syntax and reports described here are design goals.

## One program, progressively more control

Suppose a shipment costs the number of crates times the price, plus eight.
Start with an externally visible result so that optimization has a purpose.

```asm
export defn quote(crates, price) {
    MOV total, crates
    MUL total, price
    ADD total, 8
    RET total
}
```

With inputs 6 and 12 the caller gets 80. Two-operand arithmetic reads the old
destination. `MUL total, price` means `MUL total, total, price`. A three-operand
target can often fold the initial copy into its choice of destination.
A first write may introduce a symbolic name. Reject reads without a definition
on every incoming path. Warn about suspicious unused writes. A game property
such as `ember` in an Ars script needs an explicit host binding if it denotes
external storage. A misspelling must never silently become an external address.

| What the author adds | What the compiler must respect |
|---|---|
| `MUL total, price` | Portable result and observable effects |
| `MUL.32 total, price` | Explicit 32-bit arithmetic |
| `MUL.32! total, price` | A real multiply instruction of that width or a diagnostic |
| `pin total = R3` | The target's documented binding of portable R3 |
| `pin total(R3, aarch64:x19)` | That binding except on AArch64 |
| `target` | A selected implementation for a whole sequence |
| `raw` | Native instructions with declared inputs, outputs and clobbers |

The portable version should optimize by default for a stated target and goal.
Speed, size and predictable instruction sequences can disagree. Keep a strict
mode for teaching, reproducibility and comparison. The compiler should report
which pass made a choice and which later tools can still alter it.

### What can disappear?

```asm
MOV R0, 6
ADD R0, 6
```

If only the final value matters, a single move of 12 suffices. If a later
branch reads flags from the addition, the same substitution may be wrong.
If nothing consumes the value, a symbolic calculation may disappear entirely.
Decide whether numbered registers are observable at program exit. Our working
proposal separates placement from instruction selection. Pinning fixes *where*
a live value resides. A forced instruction fixes *what executes*. Neither alone
promises exact bytes, layout or a debug stop after every source line.

Preserve memory effects, volatile I/O, traps, required flags, call boundaries and
any exposed stack or machine state. If strict stepping matters, show the selected
mode and distinguish a source step from a machine instruction.

## Width is part of the computation

```asm
MOV R0, R1
MOV.32 R0, R1
MOV(32, x86_64:64) R0, R1
MOV(x86_64:64) R0, R1
```

Read a parenthesized list as a fallback followed by named exceptions. An omitted
fallback uses the ordinary inferred or default width. A width override can
change results. Show it as a semantic difference in the ledger. A request to
use a wider physical instruction for the *same* result belongs to lowering.

For 255 plus one, wrapping eight-bit arithmetic gives zero and 32-bit arithmetic
gives 256. Settle the portable default width and inference rules before enabling
optimization. Never infer a different observable result from convenient hardware.
Define the upper bits after narrow writes and give authors explicit zero and
sign extension, for example `ZEXT.64` and `SEXT.64` from a known narrower value.

| Machine | Why a narrow write matters |
|---|---|
| x86-64 | EAX clears the upper half of RAX. AX and AL preserve the untouched bits. |
| AArch64 | W0 writes clear the upper half of X0. |
| RV64 | Many word arithmetic instructions sign-extend the low 32 bits to 64. |

Test the value `0x80000000` followed by a 64-bit read. A test using six
would miss the difference between sign and zero extension.

## Registers, names and calling conventions

A symbolic name describes a value. An architectural register is a location
visible to assembly. The CPU may internally rename it. A calling convention
specifies what other code may do to it. These are separate decisions.

| Role | x86-64 System V | x86-64 Windows | AArch64 AAPCS64 | RV64 standard ABI |
|---|---|---|---|---|
| First two integer arguments | RDI, RSI | RCX, RDX | X0, X1 | a0, a1 |
| Integer result | RAX | RAX | X0 | a0 |
| Return address on ordinary call | Stack | Stack | X30 | ra |
| Current portable R0 | RAX | RAX | X0 | a0 |
| Current portable R3 | RBX | RBX | X3 | a3 |
| Must a callee preserve R3? | Yes | Yes | No | No |

R0 cannot universally mean “first argument”. RV64 x0 always reads zero,
whereas portable R0 maps to a0, architectural x10. x86-64 has 16 traditional
integer registers including RSP and implicit operands such as RDX:RAX for
wide division. AArch64 has 31 X registers and instruction-dependent uses of
the remaining encoding for SP or zero. RV64 has 32 integer slots including
zero. Smaller targets can constrain which registers accept a given operation.

Keep R0–R15 predictable where supported. Let symbolic allocation exploit all
legal registers beyond that window, respecting reserved registers, aliases,
instruction constraints, scratch needs, calls and spill costs. Publish the
eligible set and exclusions in the ledger. Reject impossible explicit placements.

Extend the same design to floating-point, SIMD, scalable vectors, predicates,
flags and special state. AArch64 D0 overlaps V0. Two live pins cannot independently
own those bits. Explore `MOV.f32` and `ADD.4x32` with class-aware constraints.
Require explicit capabilities for privileged operations. PTX virtual registers
remain subject to downstream allocation. A future Wasm backend could use locals
and the operand stack. Neither can promise an arbitrary physical CPU register.

## Repinning a live value

```asm
MOV cargo, 42
pin cargo = R0
CALL inspect(cargo)
pin cargo = R5
ADD cargo, 10
unpin cargo
RET cargo
```

Assume `inspect` takes its argument by value and returns no result. The function
must return 52 even if the callee destroys every caller-saved register. A pin
changes placement without changing the value. The ABI may require an additional
argument copy. Save and restore a live pinned value across a clobber or diagnose
an impossible constraint, for example when all scratch and stack use is forbidden.
Make the precise suspension of a pin during a call explicit in the contract.

At the second pin the old requirement ends. A move, a spill and reload, a
different earlier allocation or no instruction at all may satisfy the transition.
`unpin` releases placement while keeping the value live.

```asm
pin cargo(auto, x86_64:rax)
DIV cargo, divisor
pin cargo(auto, x86_64:rbx)
```

Here all other targets regain free allocation. On x86-64 the allocator also
has to account for the implicit high dividend and remainder register.

```asm
pin cargo = R3
pin cargo = R0 {
    CALL inspect(cargo)
}
```

A scoped pin restores the previous *placement rule* with the current value
on each outgoing path. Decide whether conflicting pins at a branch join require
an explicit new pin or permit edge moves to a common location. Test loops,
early exits and swaps where sequential moves would destroy a live input.
Prefer persistent exceptions on declarations. A one-use spelling such as
`MOV R0(x86_64:rbx), 6` leaves the next read of R0 ambiguous.

## Target exceptions at the smallest useful scale

Use `target { … }` or `target … end target` as the canonical spelling. The
full word reads naturally beside `beginprogram` and `endprogram` and gives
readers one keyword to search for in code, the Academy and the manual.

An open alternative is to accept `trg` as shorthand, including `trg … end trg`.
It saves three keystrokes per keyword but adds a second spelling for readers
to recognize. If adopted, both forms should parse identically, require matching
closers and produce the same diagnostics. Formatters and AssemBLOCK would
emit `target` in either case. The current spelling `targ` would be retired.

Use `:` consistently in inline exceptions and target rows. Keep the existing
bare fallback at the top. Support grouped selectors, single lines and blocks.

```asm
target {
    MUL cargo, 2
    x86_64, x86: SHL cargo, 1
    aarch64: LSL cargo, 1
}
```

A mnemonic substitution like `MUL(x86_64:SHL) cargo, 2` would multiply by
four. A whole row lets the author change operands as well. Doubling by a shift
only works here for matching widths and compatible observable effects.
A multi-instruction alternative can also declare scratch requirements.

```asm
target {
    MUL cargo, 3
    x86_64: {
        LEA cargo, [cargo + cargo * 2]
    }
    aarch64: {
        ADD cargo, cargo, cargo, LSL #1
    }
}
```

These native sketches assume legal register classes, matching widths and dead
flags. Define symbolic operand substitution, clobbers and live outputs before
accepting them. Distinguish portable rows with target constraints from native
assembly. A future syntax change should migrate both `targ` and `=>`
in examples, libraries, generators and editor support
together. Decide how the parser distinguishes a target row from a local label.

### Selecting an implementation

```asm
target {
    compute_scalar()
    x86_64.avx2: compute_avx2()
    x86_64.avx512f: compute_avx512()
    aarch64.neon: compute_neon()
    aarch64.sve: compute_sve()
}
```

Separate instruction set, ABI and enabled CPU features. Prefer a strictly
more specific matching requirement over a broader one. If two independent
features match, require explicit priority or a combined case. Never guess
that the widest vector is fastest. Reject duplicates, ambiguity and missing
coverage. Resolve at compile time by default. Runtime dispatch would need an
explicit request, safe feature detection and a baseline implementation.
Report the selected row and why it won. An author-supplied sequence may change
behaviour. Check declared effects and compare results where possible. Label
unproven equivalence honestly.

## Entry, names and calls

```asm
namespace arithmetic {
    defn triple(value) {
        MUL value, 3
        RET value
    }
}

beginprogram
    MOV ember, 6
    MOV flame, arithmetic.triple(ember)
    CALL display(flame)
endprogram
```

Assume a host supplies `display`. Permit a flat script to omit the entry
markers, just as Briev scripting does. Explicit markers delimit executable
statements when definitions surround them. A library may have zero entries.
Reject competing entries in an executable.

Use the image profile to choose hosted runtime entry, Linux freestanding
`_start`, platform startup, a Wasm export or start function, a firmware reset
vector or a bootloader entry address. Define completion for each profile,
including exit status, return, halt or an explicit transfer of control.
A bare machine may have no caller or usable stack. Keep authored `bootstrap`,
sections, alignment, external symbol names and linker controls available.

Give definitions private visibility by default. Use `export` for external
linkage and qualified names or explicit imports for source lookup. Keep
section placement independent of namespace. Give every function and inline
expansion fresh local labels so two countdowns can each contain `loop:`.
Ordinary authors should never have to spell `global` to start a program.

| Proposed invocation | Obligation |
|---|---|
| `triple(ember)` | Prefer inlining when legal and profitable. Permit a real call where the execution profile allows it. |
| `INLINE triple(ember)` | Expand here or explain why expansion is impossible. |
| `CALL triple(ember)` | Preserve an actual call and the required ABI boundary. |

Today ordinary `defn` expands inline and `call defn` supplies callable code.
Relaxing guaranteed expansion could silently introduce stack use. Preserve
stack-free guarantees for existing programs and require explicit permission
where a call would change observable machine state. Resolve recursion, external
symbols, address-taking, return binding and clobbers before changing defaults.
Taking an address can require an out-of-line body even with inline callers.

## Make the cost visible

The [ledger](bad-portability-ledger.md) should answer what a target can do.
A proposed per-program `--explain` report should answer what happened here.

```text
quote · x86-64 System V · illustrative output
MUL.32 total, 8    SHL EBX, 3     low 32 bits equivalent, flags dead
pin total = R0     MOV EAX, EBX   placement changed
CALL inspect       MOV EDI, EAX   first integer argument required in EDI
```

Show source lines, selected rows, register lifetimes, scratch reservations,
call preservation, moves, spills, rejected alternatives and unresolved
downstream choices. A proposed `--compare-constraints` report could compile
the same input with optional placement constraints relaxed. Hold target,
features, semantics and optimization goal constant. Never remove an ABI
requirement, I/O binding or intentional width difference for comparison.
Report instruction count, moves, spill traffic and bytes with the artifact
stage identified. Measure timing separately on the intended hardware.

### AssemBLOCK

Start with an operation and operands. Expand a block to reveal width,
instruction selection, placement and **Add architecture exception**. Drag a
value onto a register to pin it. Drag it elsewhere at a later step to repin.
Release the constraint to return to automatic allocation. Highlight the
affected lifetime and generated moves immediately. Show the selected target
alongside the portable source without forcing every architecture into view.

An Academy challenge could give a correct program with two RV64 spills.
Remove both while preserving the ARM result and all required effects. Validate
the fixture against the actual compiler before promising a two-spill puzzle.

## Decisions for the next discussion

1. What can observe a register write? Compare a returned value, a dead temporary,
   a flag-consuming branch and an Academy single-step trace of the same two lines.
2. What default width and upper-bit rule make the same script predictable on
   8-, 32- and 64-bit machines? Which exceptions permit intentional divergence?
3. Is a pin continuous or required only at use sites? Can a caller save it
   temporarily? What happens where two paths with different pins meet?
4. Which guarantees survive assembly and linking? Where should exact selection
   fail if the final toolchain cannot honour it?
5. When may an ordinary invocation introduce a stack frame? Which properties
   must remain explicit for boot code and interrupt handlers?

Before adoption, compare portable and specialized versions on x86-64, AArch64
and RV64 with boundary values, live flags, hostile caller-saved clobbers and
register pressure. Inspect final disassembly and execute representative cases.
A result mismatch defeats a claimed semantics-preserving rewrite. Extra moves
or slower measurements defeat the corresponding optimization claim even if
the handwritten sequence looks shorter.
