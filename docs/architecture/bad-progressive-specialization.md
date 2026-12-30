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
The staged entry profile lists observable outputs. Our working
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
gives 256. The staged candidate uses a portable 64-bit default and zero-extends
narrow results. Review this before enabling optimization. Never infer a different observable result from convenient hardware.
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
on each outgoing path. The staged rule requires a resolving pin or unpin at a join with
conflicting live placements. The allocator handles the edge transfers. Test loops,
early exits and swaps where sequential moves would destroy a live input.
Prefer persistent exceptions on declarations. A one-use spelling such as
`MOV R0(x86_64:rbx), 6` leaves the next read of R0 ambiguous.

## Target exceptions at the smallest useful scale

Use `target { … }` or `target … end target` as the canonical spelling. The
full word reads naturally beside `beginprogram` and `endprogram` and gives
readers one keyword to search for in code, the Academy and the manual.

**Spelling decision, 30 December 2026.** Use only `target`. Retire `targ`
and do not introduce `trg`. Migrate the long form to `end target`. Use the
same spelling in diagnostics, generated code, documentation and AssemBLOCK.

**Ownership decision, 30 December 2026.** An inline exception must sit in
the parentheses of the operation or binding it modifies. A replacement
instruction or sequence must sit inside `target`, including in a definition.
Reject both orphan `x86_64 => instr` and orphan `x86_64: instr`. A row never
attaches itself to an earlier instruction. See [SPEC §20.1](../../spec/SPEC.md)
for the staged rule and [delivery plan](../plans/2026-12-30-100347-bad-v2-implementation.md)
for migration.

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
together. Reserve selector headers while preserving ordinary local labels.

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

## Data is the third part of portable assembly

Operations say what happens. Registers say where computation happens. Data
says which bytes exist, how to interpret them and where they live. An author
should be able to specify each independently. A portable program can require
an exact disk format while leaving every register and instruction choice open.

Current `data` blocks already infer sections from directives such as `.asciz`,
`.quad` and `.zero`. An explicit section wins. See `data_block_infers_sections`
and `data_block_explicit_section_wins` in the [backend tests](../../src/backend/bad/mod.rs).
The following sketches explore what could replace everyday directive arithmetic.

### Text, characters and byte sequences

```asm
import std.io

data {
    const greeting = "こんにちは、世界！\n"
}

beginprogram
    CALL print(greeting)
endprogram
```

With a UTF-8 default, the same payload could be passed to a byte-oriented
routine by replacing the body with these instructions.

```asm
MOV address, greeting.addr
MOV length, greeting.bytes
CALL write(address, length)
```

Assume a library routine that writes the specified range to standard output.
The string has nine three-byte scalars followed by one LF. The write consumes
28 bytes. The pointer alone cannot tell the callee that length. Specify the
pointer/length ABI for `print`, including whether encoding is known statically.
No implicit scanning, runtime allocation or newline substitution is necessary.

```asm
data {
    const label.utf8 = "こんにちは"
    const wide.utf16le = "こんにちは"
    const legacy.ascii = "Hello"
    const name.utf8z = "Welcome"
    const letter = 'ÿ'
    const signature.8[3] = [0x42, 0x00, 0xFF]
}
```

| Declaration | Payload | Representation |
|---|---|---|
| `label` | 5 Unicode scalars | 15 UTF-8 bytes |
| `wide` | 5 Unicode scalars | 10 bytes, little-endian UTF-16 without BOM |
| `legacy` | 5 ASCII characters | 5 bytes, reject unrepresentable input |
| `name` | 7 UTF-8 bytes | 8 stored bytes including the trailing zero |
| `letter` | Scalar U+00FF, integer 255 | Encoding as UTF-8 would produce C3 BF |
| `signature` | 3 literal bytes | Embedded zero is data |

Proposed properties are `.addr` for the address, `.bytes` for payload bytes,
`.size` for storage including terminator or padding, `.units` for code units
and `.scalars` for Unicode scalar count. Decide whether `.len` is useful given
those distinctions. Test an emoji requiring two UTF-16 units and a combining
sequence before assigning any meaning to “character count”. Grapheme processing
belongs in a text library. Decide how zero-terminated strings handle interior NULs.

Keep source encoding separate from emitted ASCII, UTF-8, UTF-16 and UTF-32.
Expose byte order, BOM, terminator and explicit LF or CRLF where required.
Preserve embedded binary resources byte for byte. Track their contents as build
dependencies so replacing a sprite invalidates the appropriate output.

### Numbers, arrays and storage

```asm
const width = 1920
const height = 1080
const pixels = width * height
const frame_bytes = pixels * 4

data {
    health.8 = 100
    score.16 = 1000
    population.32 = 500000
    ticks.64 = 0
    buffer.8[4096]
    inventory.32[128]
    const sprite = embed "sprite.bin"
}
```

The suffix fixes the stored bit width. Array lengths count elements, so inventory
occupies 512 bytes. Decimal 255, hexadecimal `0xFF` and binary `0b11111111`
denote the same integer. Diagnose out-of-range initializers and layout overflow.
Settle signed interpretation, floating-point forms, repeated initializers and
a stable default for unsuffixed numbers. Changing a later use must never silently
change an exported record layout.

Distinguish a compile-time constant, addressable immutable data, initialized
writable data, guaranteed zero fill and explicitly uninitialized reservation.
For the sketches, assume bare arrays start zeroed. On bare metal the startup
contract must say who clears them. A zero-fill section alone cannot guarantee
zeroed RAM on reset. Define address identity before merging identical constants.

### Records and effective addresses

```asm
struct Player {
    x.32
    y.32
    health.16
    armour.16
}

data {
    player: Player
}

LOAD.16 R0, player.health
SUB.16 R0, 10
STORE.16 player.health, R0
```

Under natural 4/2-byte alignment, `Player.health.offset` is 8 and `Player.size`
is 12. Expose field offsets, alignment, array stride and total size at compile
time. Make native ABI layout, fixed packed records and endian-specific wire
formats explicit. Diagnose unaligned accesses or lower them safely where legal.
A device requiring one 32-bit transaction cannot accept four byte operations.

```asm
LOAD.32 R0, inventory[index]
LOAD.32 R1, [base + index * 4 + 8]
```

Use a native addressing mode when legal, otherwise show address arithmetic
and scratch registers in the ledger. Define address width, bounds behaviour
and extension after loads. Distinguish taking an address from reading memory.

### Sections, alignment and image construction

Infer executable code, read-only data, writable data and zero fill where the
image format supports them. Allow explicit sections for special placement,
thread-local storage and initialization/finalization routines.

```asm
section ".graphics" {
    align 64 {
        framebuffer.32[pixels]
    }
}
```

Alignment here is in bytes. Aligning the base does not isolate adjacent array
elements. Confirm the final address after linking. Keep virtual addresses,
physical addresses, load addresses and file offsets separate.

For a legacy BIOS sector, an image profile could set a load address of
`0x7C00`. The final two bytes at file offsets 510 and 511 must be 55 AA.
A possible spelling is `padto 510` then `emit.16le 0xAA55`. Reject an already
oversized payload. Neither a load address nor a section alignment sets the
file offset. Test the final image bytes, including any linker padding.

### Who owns the rest of the assembly surface?

| Programmer requirement | Proposed home and control |
|---|---|
| Constants, label differences, imports, macros, conditional assembly | Reuse Briev compile-time evaluation where possible. Distinguish relocatable expressions from known constants. Use hygienic inline definitions and explicit compile-time `repeat 16 { NOP }` versus a runtime loop. |
| Symbols and linking | Source exports, externals, weak definitions, visibility and versioning express intent. The object writer and linker handle relocations, GOT/PLT, PIC and PIE. |
| Functions and stacks | ABI lowering handles argument placement, alignment, saved registers, variadics, shadow space, red zones, frames, tail calls and unwind metadata. Allow explicit interrupt and stack-free contracts. |
| Target environment | Profiles select ISA extensions, CPU mode, privilege, byte order, floating-point mode, vector-length assumptions, OS ABI and native assembler syntax for raw blocks. |
| Libraries and resources | Standard libraries handle text conversion, maths, I/O, system calls and drivers. Compile-time embedding covers sprites, fonts and other assets. |
| Output | Profiles and linkers select objects, static/shared libraries, ELF, PE/COFF, Mach-O, raw sectors and firmware images. Evaluate Wasm and GPU artifacts on their own execution models. |
| Device and CPU access | Expose exact volatile/MMIO widths, port I/O, vectors, control registers, timers and counters with capability checks. Device protocols and DMA ownership belong in platform libraries. |
| Concurrent execution | Specify atomicity, ordering, scope and barriers independently of volatile access. Require explicit permission before introducing locks or helper calls. |
| Inspectability | Report final bytes, offsets, padding, relocations and generated startup work alongside instruction and register decisions. Let AssemBLOCK reveal these on demand. |

## Low-level optimization and hardware access

The [ISA configuration](../../config/bad-isa.dbvl) already has `fence` and
`tlbflush` recipes. Ordering memory accesses, invalidating address translations,
writing back data and making new code executable are different obligations.
Do not infer a single portable cache operation from those recipes.

* **Hint.** Prefetch a future record. An unsupported hint can disappear if the
  compiler preserves any required address evaluation. Report that choice.
* **Required effect.** Publish modified code to instruction fetch or synchronize
  a streaming DMA buffer for a specific owner. State the range, participants,
  direction and completion point. Require a proven platform implementation or
  a diagnostic. A coherent platform may already satisfy part of the obligation.
* **Exact instruction.** Require the selected instruction and validate its
  operands, feature and privilege requirements. Explain remaining caller duties.

Compare a contiguous scan with and without prefetch, two writers sharing a cache
line versus isolated counters, and a device buffer sharing a line with unrelated
dirty data. The first two need measurements. The third can lose data and needs
a correctness check before benchmarking.

Primary references consulted 30 December 2026 were GCC's
[built-in function documentation](https://gcc.gnu.org/onlinedocs/gcc/Other-Builtins.html)
for prefetch and instruction-cache synchronization, and Linux's
[DMA mapping guide](https://docs.kernel.org/core-api/dma-api-howto.html)
for ownership transitions and shared-line hazards. These describe specific
interfaces. Other runtimes and bare-metal boards need their own evidence.

### Cache locality and maintenance

Consider summing prices in a million 16-byte records. The prices occupy
4 MB in a 16 MB array. A cold scan of interleaved records can touch every
cache line even though the arithmetic consumes only a quarter of the bytes.
Measuring the memory traffic is often more informative than counting adds.

For intuition, a simple dependent operation might take one cycle, an L1 hit
4–5 cycles, L2 10–20, shared L3 30–80 and DRAM 100–400 or more on a desktop
CPU. These are illustrative orders of magnitude. Cache topology, contention,
overlapping loads and the specific processor determine the actual cost.
Never use these estimates to certify a deadline.

```asm
PREFETCH [inventory + 256]
PREFETCH.L1 [inventory + 256]
PREFETCH.L2 [inventory + 512]
PREFETCH.write [destination]
```

These are alternative hints. Specify address units, read or write intent,
desired locality and reuse. Candidate lowerings include x86 PREFETCHT0/T1/NTA,
AArch64 PRFM, RISC-V Zicbop PREFETCH.R/W and PTX prefetch where applicable.
Report approximations and omissions. No hint guarantees residency. Measure
several distances against the hardware prefetcher alone. Excessive prefetch
can displace useful data or consume bandwidth.

| Proposed operation | Required distinction |
|---|---|
| `CACHE.clean [buffer], size` | Propagate dirty data to the required visibility point. |
| `CACHE.invalidate [buffer], size` | Discard cached copies only under a valid ownership protocol. |
| `CACHE.flush [buffer], size` | Request clean followed by invalidation with defined scope and completion. |
| `CACHE.sync_code [program], size` | Make written instructions visible to the specified executing cores. Account for instruction synchronization and platform calls. |
| Non-temporal store | Express low expected reuse for streams. Separately satisfy visibility and ordering before publishing the result. |

Ranges count bytes. Define zero length, address overflow, line rounding and
partial first and last lines. If a device overwrites half a line while the
CPU dirties the other half, careless invalidation can discard CPU writes.
Require ownership, isolation or a platform-specific safe alternative. Report
privilege and runtime dependencies. Writing back to a cache hierarchy alone
does not establish durable storage.

### Layout, vector access and false sharing

```asm
struct Item {
    id.32
    price.32
    quantity.32
    category.32
}
```

Choose one representation for the same logical access `LOAD price, inventory[index].price`.

| Declaration inside `data` | Physical organization | Workload to test |
|---|---|---|
| `inventory: Item[1000000]` | Array of structures, one complete record after another | Update every field of a few items |
| `inventory.soa: Item[1000000]` | Structure of arrays, contiguous prices | Sum one column |
| `inventory.aosoa(16): Item[1000000]` | Groups of sixteen, contiguous fields within each group | Vector batches touching several fields |

Expose the offset calculation, group padding and tail handling. Automatic
layout selection requires proof that observable addresses, aliases, foreign
interfaces and serialized bytes remain valid. A split record may lack a
single address. Reject an incompatible address request or require an explicit
copy with defined write-back semantics.

```asm
data {
    isolated counter_a.64 = 0
    isolated counter_b.64 = 0
}
```

Independent writers can still exchange ownership of one line. Compare packed
counters, `counter_a.64 align(cacheline) = 0` and isolated storage. Alignment
constrains the start. Isolation also reserves the necessary trailing space.
Specify the supported line-size range and check placement after linking.
If the deployment profile cannot establish isolation, report that limitation.
Isolation does not make updates atomic.

### Branches, scheduling and loops

```asm
CMP health, 0
JE.unlikely dead
CALL update_player()
```

Use `JE.unlikely` or `JNE.likely` to guide fall-through selection, branch
inversion, hot/cold section placement and instruction locality. Profile real
inputs. The annotation cannot command a predictor. For a maximum, compare
`CMP a, b` followed by `SELECT.gt result, a, b` with `MAX result, a, b`.
Potential implementations include x86 conditional moves, Arm CSEL, RISC-V
conditional-zero sequences, PTX selp and Wasm select. Preserve signedness,
ties, live flags and conditional effects. Speculatively loading an invalid
address on the formerly untaken path would change behaviour.

```asm
schedule auto {
    MUL R0, R1
    ADD R0, R2
    MUL R3, R4
    ADD R3, R5
}
```

The scheduler could issue both independent multiplies first if flags, traps
and operand dependencies permit it. Out-of-order cores may already hide this
latency. Compare in-order cores and GPU workloads too. `schedule fixed { … }`
preserves authored order in emitted code. It supplies neither a hardware
barrier nor a cycle guarantee. Use exact selection when instruction identity
also matters.

Recognize ordinary loops before requiring annotations. Report trip counts,
dependencies, reductions, alias assumptions, vector widths and remainder
handling. Explore inversion, unrolling, fusion, splitting, loop-invariant
code motion, strength reduction, software pipelining, blocking and tiling.
Treat `unroll 4 { … }` as a request to transform a runtime loop, distinct
from compile-time `repeat`. Test lengths 0, 1, 3, 4 and 5, early exits and
overlapping buffers. Report when register pressure or code growth defeats
the intended gain.

### SIMD and scalable execution

```asm
LOAD.4x32 a, [source_a]
LOAD.4x32 b, [source_b]
ADD.4x32 result, a, b
STORE.4x32 [destination], result
```

Four lanes of 32 bits define the result. A backend can split or scalarize
when legal. Candidate widths include 128 bits for SSE, NEON and Wasm SIMD,
256 for AVX and 512 for AVX-512, subject to the particular operation and
enabled extensions. Arm SVE and RISC-V V allow scalable execution. For
`ADD.vector.32`, require a logical extent or enclosing loop. Process the
remaining elements with masks, a reduced active length or a scalar tail.
Hardware width must never silently change the number of elements updated.

Cover splat and broadcast, gather/scatter, shuffle and permutation, horizontal
reductions, widening, narrowing, saturation, masks, predicates and fused
multiply-add. Define inactive-lane values, whether masked addresses can fault,
and ordering for repeated scatter destinations. Test nonmultiples of the
vector width with a protected boundary after the last valid element.

### Atomic operations and memory ordering

```asm
ATOMIC.ADD.relaxed counter, 1
STORE.release flag, 1
```

A separate load, add and store can lose an update. Relaxed atomic addition
protects the counter update. To publish a payload, write it before the release
store. A reader uses `LOAD.acquire ready, flag` and consumes the payload only
after observing the corresponding publication. Define the buffer reuse
protocol separately. Volatile access alone supplies neither guarantee.

Specify the default order for `ATOMIC.ADD`, explicit `FENCE.seq_cst`, CAS
success and failure orders, exchange, fetch-add/subtract and atomic AND/OR/XOR.
Distinguish operations returning the old value from update-only forms.
Lower according to the target memory model, including x86-64, Arm and RISC-V.
On GPUs identify the participants, such as a workgroup, device or system.
State alignment, width, progress and lock-free requirements. Report retries,
fences and helpers. Never introduce a hidden lock into a lock-free contract.

### Floating-point control

Give `ADD.f32`, `MUL.f64` and `FMA.f32` defined precision and rounding.
Fusing separate operations can change results by rounding once. Preserve
rounding modes, subnormals, signed zero, NaN behaviour and observable
exception flags unless the author relaxes a specific guarantee.

```asm
approx {
    DIV.f32 result, a, b
}
```

For approximate reciprocals or division, specify an input domain, an error
measure and bound, plus treatment of exceptional inputs. Decide which
approximations are legal without an explicit bound. A speed objective alone
cannot authorize relaxed numerical behaviour. Validate cancellation, zeros,
infinities, NaNs, subnormals and values near the bound.

### Measurement and specialist environments

```asm
MOV start, cycles()
CALL expensive_operation()
MOV elapsed, cycles()
SUB elapsed, start
```

A profiling library should identify the counter, units, permissions, scope
and read overhead. A reference tick may differ from a core cycle. Account
for wraparound, migration, serialization and compiler motion across sampling
boundaries. Expose elapsed time, retired instructions, branch misses, cache
misses, bandwidth, pipeline stalls and GPU occupancy where available. Mark
unsupported events unavailable. Record multiplexing and sampling limitations.

Compare equivalent outputs on the same target, toolchain and input distribution.
Record warm versus cold runs, repetitions and spread. Inspect the final
instructions alongside counters. A lower miss count can coexist with a slower
program. No benchmark was run for these sketches.

| Specialist environment | Programmer controls to preserve |
|---|---|
| Virtual memory and kernels | Page tables, translation invalidation scope, address spaces, privilege transitions, system calls and context switching |
| Firmware and embedded devices | Reset vectors, memory initialization, image placement, interrupts, DMA, peripheral access and watchdogs |
| Real-time and power management | Bounded loops, predictable paths, timing analysis, sleep, wait-for-interrupt and wake conditions |
| GPU programming | Warp or subgroup execution, masks, shared memory, barriers and occupancy |
| Numerical computing | Matrix operations, reductions, precision and reproducibility |
| Runtime development | Dynamic code generation, relocation, executable memory policy and instruction synchronization |
| Debugging | Symbols, breakpoints, source maps, unwind information and optimized variable locations |
| Memory allocation | Arenas, stack allocation, alignment, page sizes and explicit allocation policies |

## Optimization objectives and enforceable budgets

**Design direction agreed 30 December 2026.** A hint may be ignored. A
required effect must hold. An exact instruction must survive the promised
emission stage. An objective ranks legal implementations. A budget excludes
any implementation whose compliance the toolchain cannot establish.

```asm
optimize speed {
    CALL render_frame()
}

optimize size {
    CALL initialize_bootloader()
}

optimize latency {
    CALL handle_interrupt()
}
```

Speed can prioritize steady-state throughput, size the emitted footprint,
and latency the critical path of one invocation. Report the cost model,
target and assumptions. A latency objective cannot certify a real-time
deadline. Define scope at the call boundary. An already compiled external
callee cannot be reoptimized by annotating its call. Report whether a goal
affects only the call site, a specialized body or the whole reachable image.
Keep explicit CALL boundaries intact. Define nesting and tie-breaking before
permitting competing objectives on the same code.

### Worked example — a boot sector

```asm
constraints {
    stack <= 128
    spills == 0
    allocation == 0
}
```

Assume these declarations cover the boot entry and all reachable callees.
The image profile separately reserves two signature bytes in a 512-byte
sector. A possible report for one target follows. All figures are hypothetical.

```text
Boot entry and reachable code                  verified limits
Payload before signature padding               438 / 510 bytes
Peak stack growth                              48 / 128 bytes
Compiler spill sites                            0 / 0
Dynamic heap allocations                        0 / 0
Final image                                     512 bytes
```

The example leaves 72 padding bytes before the two-byte signature. Even
a program with zero spills may need stack for calls and preserved registers.
Define each measurement independently.

| Limit | Evidence needed |
|---|---|
| Image or code bytes | Inspect the final linked layout. Distinguish executable text from the complete payload including data, internal padding, startup, helpers and linker stubs. Check the signature separately. |
| Stack bytes | Bound peak simultaneous growth on every reachable path, including return addresses, saved registers, alignment and outgoing arguments. State interrupt nesting, recursion bounds and where measurement starts. |
| Spills | Define whether the metric counts static spill sites, slots, bytes or dynamic traffic. The example uses static compiler spill sites. Preserve allocation evidence through downstream passes and distinguish explicit stack storage. |
| Allocation | For this example forbid reachable dynamic heap allocation, including library and runtime helpers. Treat arenas and dynamic stack growth separately. Establish indirect-call coverage. |

Report each requirement per target as **satisfied**, **exceeded** or
**unverified**. For a required budget, only satisfied passes. Include the
responsible call path or artifact location and a practical next step.

* A 511-byte payload exceeds 510 by one byte. Identify the section that
  crosses the boundary and suggest inspecting padding or a size-oriented build.
* An external interrupt handler without a stack summary leaves the bound
  unverified. Request a verified summary or analyze its body. A sampled peak
  of 48 bytes cannot establish an upper bound.
* A downstream allocator with no spill evidence leaves a zero-spill requirement
  unverified even if the earlier portable pass used no spill slots.

Tie the result to the exact target, ABI, feature set, runtime, linker script,
tool versions and artifact. Recheck after changes to any relevant input.
Report which checks ran statically, which inspected output and which only
measured a workload. Never relax a hard requirement to improve a score.

### AssemBLOCK Academy and workbench

Start with a working solution. Add one measurable challenge at a time.
Compare layouts for the inventory scan, tune a loop without spilling, then
fit a boot sector into 510 payload bytes while preserving its signature.
Keep a correctness test beside each budget. Include a variant where the
same source passes on one architecture and exceeds the stack limit on another.

In the workbench, show the selected objective, limits, remaining headroom
and evidence on demand. Link a spill to its source value or stack growth
to a call path. Let the learner remove a pin and compare the result. Keep
measurement-based challenges separate from verified limits and avoid grading
a learner on a hardware counter their device cannot expose.

## Decisions for the next discussion

[Staged BAD-001 through BAD-004](../../spec/SPEC.md#bad-20-observable-behavior-and-specialization-staged)
provide proposed answers to the first three questions. Validate those choices
against the following cases before enabling them in the compiler.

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
