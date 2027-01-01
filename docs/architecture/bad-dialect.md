<!-- SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception -->
# .bad — Briev Assembly Dialect

**2026-09-21** (plan: `docs/plans/2026-09-21-bad-assembly-dialect.md`). A
portable assembly dialect: a universal core ISA with zero source ceremony,
`family:` exception/default granularity for architectural optimization,
compile-time-inlined `defn`s, and Briev-style formal contracts.

For proposed changes to allocation, entry points and target overrides, see the
[progressive specialization discussion](bad-progressive-specialization.md).

The [low-level coverage plan](../plans/2026-12-19-190939-bad-low-level-coverage.md)
tracks deferred SIMD, standard-library routines, and WebAssembly target work.

`.bad` is a **separate dialect** — it never enters the .bv pipeline (no
lexer, typecheck, or reactor). Compile with:

```sh
brievc bad <file.bad> [--target <triple>] [--emit-asm]
         [--linker-script <path>] [--raw-bin] [--run] [--warn-unused-values]
```

`--warn-unused-values` reports symbolic values that are defined but never
read (a probable typo like `vga` vs `vgaa`). It is advisory and never
blocks compilation; prefix a name with `_` to mark it intentionally
unused. Pins and physical-register bindings are not flagged.

## Standalone Linux scripts

Run [triple.bad](../../examples/bad/triple.bad) with
`brievc bad examples/bad/triple.bad --target x86_64-unknown-linux-gnu --run`.
The shell receives status 18. The same source runs on AArch64 and RV64 Linux.
Use `--emit-asm` in place of `--run` to inspect the generated entry and exit.

After any imports, data and definitions, start with MOV, ADD, SUB, MUL, AND, OR, XOR, LOAD, STORE, a pipeline assignment, pin or a lowercase script marker. Each instruction
can use .8, .16, .32 or .64. The default width is 64. Use symbolic names
or numbered registers from the selected target, with one style per script.
A first write defines a name. The two-operand arithmetic form reads the
old destination. The three-operand form reads both sources first.
Instead of a suffix, write `MOV(32, x86_64:64) sample, -1` for a 32-bit
fallback with a 64-bit x86-64 override. All keys and widths are checked.
A flat script may finish at EOF. An explicit `beginprogram` requires
`endprogram`. Omit the result to request zero. Linux observes the low byte.

The standalone adapter emits virtual registers for successive symbolic
writes. The existing linear-scan allocator handles those values and
temporary inputs before normal ISA lowering. Explicit numbered locations
are reserved throughout the body. Narrow operations clear the upper bits.
The allocator can use the Linux stack under register pressure. The
symbolic unused-value lint above applies to authored label bodies.
Imports and embedded bodies retain their existing parser. Use authored
labels in strict assembly for custom sections or a freestanding machine entry.

### Scalar value pipelines

[scalar-pipeline.bad](../../examples/bad/scalar-pipeline.bad) returns 42.
The [script adapter](../../src/parser/bad/script/pipeline.rs) joins leading
`|>` continuations before control-flow analysis and preserves source byte
offsets. It checks each stage against the selected target width. Earlier
stages write fresh virtual registers through the ordinary instruction
emitter. Only the final stage binds the destination. This keeps the old
value available even when a later source names a pinned destination.

Use `brievc bad --portability --calls examples/bad/scalar-pipeline.bad --target x86_64 --format json`.
The optional `pipelines` map records source offsets, lines, destinations,
ordered operations and selected widths. These are source-level stages.
Inspect emitted assembly for register allocation and actual instruction
counts. The syntax grants no extra optimization or fusion guarantee.

### Counted value pipelines

[vector-pipeline.bad](../../examples/bad/vector-pipeline.bad) returns 42
after updating five lanes. The [counted adapter](../../src/parser/bad/script/packed/pipeline.rs)
resolves direct names before checking count and permissions. Explicit
counts use the same extent check as `ADD.nx32`. For unmasked chains with one or two distinct
right inputs the private ABI passes destination, seed, first right input, count, maximum and optional second
right input. Repeated inputs reuse their argument slot. Both scalar
broadcasts and addresses are captured before the loop.

For longer chains and [masked pipelines](../../examples/bad/masked-pipeline.bad),
the [table lowering](../../src/parser/bad/script/packed/pipeline/table.rs)
passes the address of a private operand table in argument three. Argument
six carries the optional mask. Each distinct right input occupies one
64-bit slot. Array slots hold base addresses. A shared byte offset
advances over enabled and skipped lanes. This costs storage proportional
to the number of sources and avoids intermediate arrays. The table uses
the existing nonrecursive script vector storage, scoped to a definition
and source site. No calls intervene between capture and consumption.
A reentrant runtime would need storage per activation.

The [register planner](../../src/parser/bad/script/packed/pipeline/reuse.rs)
tracks the next use of each right input in a straight-line group or lane.
It prefers nearer uses when registers run out. Single-use inputs and
evicted values can reload through scratch without spilling. A repeated
array value lives only within one enabled group or scalar lane. Broadcasts
can stay in SIMD registers across groups, including the scalar detour
for mixed masks. No array load moves ahead of the mask.

The call ledger reports static counts for the selected paths. A register
hit means that stage needs no new right-hand load from the table. The
preloaded broadcast count describes setup outside the SIMD loop.
These counts exclude overlap checks and do not predict execution time.
Masked x86-64 scalar code needs both spare registers for mask traversal
and the mixed-group counter, so it retains its original loads.

The mask participates in the forward overlap check. Classify a complete
group before accessing its data. Skip empty groups, evaluate fully
enabled groups together and check mixed groups one word at a time.
The scalar fallback reads each mask word before any data for that lane.

The call ledger records these expressions in `packed` with request
`pipeline`, ordered operands, count origin and target path. SSE2 and NEON
keep one four-lane accumulator. Each array input, including a late stage,
participates in the forward overlap check. A destination 1–15 bytes
above a source uses the scalar loop. RV64 uses that traversal throughout.
For example, writing one lane ahead of a source used by the last ADD
can feed the next iteration. Materializing each stage as a separate
array pass would change that dependency. The scalar tail advances each
distinct pointer only after its last read for the lane.

### Static storage and Linux streams

[upper.bad](../../examples/bad/upper.bad) transforms stdin in a 4096-byte
buffer until EOF. Build with `brievc bad examples/bad/upper.bad --target x86_64`
and run `printf 'Hello, π!' | ./upper`. The output is `HELLO, π!`.

The script adapter converts data to numeric byte directives or zero fill.
The assembler resolves addresses. Storage metadata stays available in
private definitions. LOAD and STORE select existing narrow and full-width
rows plus lduw and stw for 32 bits. Script STORE puts the destination
first. The adapter reverses operands for the strict ISA store rows.
The [SPEC](../../spec/SPEC.md) defines BAD-007 sizes and alignment.

The compiler recognizes `import std.io` in the script prefix. It emits
only referenced read and write wrappers using the target syscall registry.
Normal ABI call lowering protects live values. Users handle errors and short
transfers. An address copied to a register loses static extent information.
Never give a read or write a larger count than the accessible range.

### System calls and hardware ordering

[clock.bad](../../examples/bad/clock.bad) compares two timestamps across
a scheduler yield. The [script library](../../src/parser/bad/script/library.rs)
selects built-ins by explicit import. It checks private name collisions even
in unused definitions. System calls use the same private ABI boundary as I/O.
The [register registry](../../config/bad-registers.dbvl) maps getpid,
sched_yield and clock_gettime to Linux numbers. The clock wrapper supplies
clock ID 1 and routes the caller's address through the parallel syscall recipe.
No heap, libc, vDSO or runtime library is required.

The hardware import exposes a standalone `fence()` statement. It emits the
[configured ISA](../../config/bad-isa.dbvl) barrier directly, so the call
ledger counts the instruction without creating a call site. The three
targets have different ordering rules. Device access and cache maintenance
need their own contracts. Emulator runs check executable encodings and
observable script results. They cannot establish physical memory ordering.

### Prefetch selection

The [script hint resolver](../../src/parser/bad/script/hints.rs) queries
the same [core recipes](../../config/bad-isa.dbvl) used for strict lowering
and portability reports. x86_64 has read hints T0 and T1. AArch64 has
PLDL1KEEP, PLDL2KEEP and PSTL1KEEP. The baseline RV64 profile assumes no
Zicbop support. The baseline x86_64 profile assumes no PREFETCHW support.
Write intent never falls back to a read hint.

Run `brievc bad --portability --calls examples/bad/cache-hints.bad --target riscv64 --format json`.
The selected program's `hints` map records source byte offset, line, core
operation, request, outcome and template or null. Entries describe source
sites, so repeated inlining shares the same entry. Omissions still validate
the address. Future address expressions with observable effects would
require preserving those effects separately. Strict instructions and
required script hints fail when their target row is missing.

### Optional write-prefetch extensions

[runtime-prefetch.bad](../../examples/bad/runtime-prefetch.bad) selects a
baseline recipe first. When a runtime probe is needed, the
[dispatcher](../../src/parser/bad/script/dispatch.rs) passes an address
and an issue flag to one shared [library helper](../../std/bad/prefetch.bad).
The call boundary preserves live values and pins. A zero flag returns the
support bit without issuing an instruction. The hint ledger distinguishes
a runtime probe from guarded dispatch. Its recipe describes the test, not
the outcome on any particular machine. Static instruction counts include
the helper body. They do not predict probe latency.

On x86_64 the helper saves RBX across CPUID. The extended leaf check and
PRFCHW bit follow GCC 14.3.1 `cpuid.h` and glibc `bits/platform/x86.h`.
On RV64 it passes one pair to Linux syscall 258 with a null CPU set and
zero flags, verifies key 4 and reads bit 60. See Linux UAPI
`asm/unistd_64.h` and `asm/hwprobe.h`. The assembler needs support for
`.option arch, +zicbop`. The option is scoped to the guarded instruction
so the ELF baseline stays unchanged. A missing syscall falls back on a
returned error. No runtime library or persistent feature cache is needed.

QEMU 11.2.0 user mode reported the same mask with Zicbop enabled and
disabled here. The integration suite separately exercises simulated
kernel responses. Physical cache behavior and speed remain unmeasured.

### Packed integer addition

[packed-add.bad](../../examples/bad/packed-add.bad) updates eight positions
in place. The [script selector](../../src/parser/bad/script/packed.rs)
chooses a private [library routine](../../std/bad/packed.bad). A normal
call boundary protects live scalar values and pins. Each implementation
reads both inputs before storing results, including the split and scalar
paths. Only four-byte alignment is required.

| Linux target | Four lanes | Eight lanes | Eight lanes with DISPATCH |
|---|---|---|---|
| x86_64 | SSE2 PADDD | Two PADDD | One AVX2 VPADDD or the SSE2 pair |
| AArch64 with Advanced SIMD | ADD V.4S | Two ADD V.4S | Same pair |
| RV64 | Four ADDW | Eight ADDW | Same scalar loop unrolled |

[vector-values.bad](../../examples/bad/vector-values.bad) keeps a snapshot
while multiplying and subtracting. The same operand may be both
destination and input. For this example the compiler emits one helper
call on x86_64 and AArch64. Only the two input arrays and final output
need memory transfers inside that helper.

The [local allocator](../../src/parser/bad/script/packed/allocation.rs)
considers the entry and each definition separately. All packed operations
must share one width and fit within a span of 2–256 lines. In straight-line code,
the compiler can combine the operations into one private leaf.
The compiler may defer independent scalar MOV, ADD, SUB and MUL until
after the leaf, keeping them in order. It rejects this scheduling if a
scalar writes a packed pointer, a pointer uses a numbered alias, or an
intervening instruction touches memory, calls a function or changes control
flow. It requires local definitions before use, named results, at most
three distinct bracketed addresses and no semicolon-separated statements
in the containing body. It checks every address before calling the leaf
and retains the original load and store order inside it.

The allocator uses caller-saved XMM5–15 or V16–31, one register for
four lanes or a pair for eight. It allocates a fresh result before
recycling dead inputs. The packed ledger shows result ← left, right
for arithmetic and the vector register for LOAD or STORE. These assignments are local to the helper.
When registers fill, the allocator picks a value outside the current
inputs whose next read is furthest away. It saves the entire value in
a reusable stack slot and reloads it into scratch registers when needed.
The ledger identifies each spill and reload by name, register and byte
offset from the adjusted stack pointer. The leaf reserves up to 1 KiB
for spill data plus eight bytes of padding on x86_64 when spilling.
It restores the stack before returning.

When a label or jump separates packed operations, the
[control-flow allocator](../../src/parser/bad/script/packed/allocation/control.rs)
gives each vector name a stable register, pair or private slot. Every incoming path
uses the same assignment. The normal branch analysis checks initialization
at joins and before the first iteration. In
[vector-loop.bad](../../examples/bad/vector-loop.bad), position and speed
stay in their assigned registers while the scalar loop counter changes.

Adjacent packed operations share a private leaf until a label, jump,
scalar instruction or fourth distinct address starts another group.
Spill addresses count toward the three-address limit. Each leaf preserves
memory order and may overwrite only its destinations and scratch registers.
The ledger identifies each group by its first source line. For example,
the two initial loads in vector-loop.bad share one call. The addition
and final store remain separate because control can skip the addition.

If all names fit, registers follow first appearance. Otherwise the compiler
reserves a result register or pair and gives the remaining registers to
names with the most source reads, breaking ties by first appearance.
Other names receive private slots per definition, up to 1 KiB total.
These slots survive returns from individual leaves. The ledger reports
each spill and reload. This ranking counts static reads and does not
estimate loop trip counts.

Ordinary calls in the checked body prevent this allocation. A straight-line
tail after the last packed instruction may call other functions when
it cannot jump back.

Unsupported regions, including excessive pressure and RV64, use private
16- or 32-byte slots per definition. Calls preserve those slots. This
assumes one active invocation per definition.

| Operation | Baseline x86_64 per half | AVX2 wide | AArch64 per half | RV64 per lane |
|---|---|---|---|---|
| SUB | PSUBD | VPSUBD | SUB .4S | SUBW |
| MUL | PMULUDQ on even and shifted odd lanes, shuffle and interleave low words | VPMULLD | MUL .4S | MULW |
| AND | PAND | VPAND | AND .16B | AND |
| OR | POR | VPOR | ORR .16B | OR |
| XOR | PXOR | VPXOR | EOR .16B | XOR |

Four-lane MUL on x86_64 has no SSE4.1 probe. Even HAS.runtime
reports zero for that shape. The eight-lane dispatch uses the following
check for all six operations.

The x86_64 helper saves RBX and the arguments overwritten by CPUID. It
checks that basic leaf 7 exists, then leaf 1 ECX bits 26–28 for XSAVE,
OSXSAVE and AVX. Only then can it read XCR0. Both XMM and YMM state
bits must be enabled before testing leaf 7 subleaf 0 EBX bit 5 for AVX2.
The wide path clears upper vector state before returning. A query bypasses
all buffer accesses. Dispatch probes on each call, which may cost more than
the addition. Measure the complete operation before selecting it for speed.

Use `brievc bad --portability --calls examples/bad/packed-add.bad --target x86_64 --format json`.
Each entry in `packed` reports the line, operation, lane count, request and recipe by
source offset. The report describes both paths of guarded code. It makes
no claim about the CPU that will eventually run it.

### Counted arrays and tails

[vector-tail.bad](../../examples/bad/vector-tail.bad) updates seven
positions in place. The [array selector](../../src/parser/bad/script/packed/arrays.rs)
passes the three addresses, element count and smallest known capacity
to a private leaf. The leaf checks the unsigned count before touching
memory. A failed check traps with UD2, BRK or EBREAK on x86_64, AArch64
or RV64 respectively. Raw pointers contribute no object capacity.

On x86_64 and AArch64 each complete group of four uses the same SSE2
or NEON body as the fixed operation. Zero to three remaining elements
use scalar operations. When the destination starts one to three elements
above either source, the loop uses scalar operations throughout to
preserve increasing-index semantics. A distance of at least four elements
can only affect a later group, after the current group has been stored.
RV64 uses the scalar loop throughout.

In the JSON call ledger `request` is `array`, `count` is the source
operand and `lanes` is the baseline group size (4 or 1). The actual
number of iterations and the overlap path depend on runtime values.
This implementation does not require SVE, RVV or AVX2.

### Arithmetic with a shared operand

[vector-broadcast.bad](../../examples/bad/vector-broadcast.bad) combines
a shared acceleration, speed threshold and braking amount. The right
input alone can be a scalar. The ledger records the scalar in the recipe.
Ordinary and masked scalar calls have distinct leaves from each other
and from pointer calls. Extent checks include every direct array even
when a scalar precedes the mask. Only array inputs need overlap checks.

SSE2 broadcasts once with MOVD and PSHUFD. Multiplication forms odd
and even low products with the same multiplier before interleaving.
NEON duplicates the low word with DUP. Mask classification leaves the
broadcast register intact. Scalar tails and mixed groups use the low
argument word directly. RV64 sign-extends the argument once and uses
the existing word operations. Only the low 32 bits are stored.

### Generating masks

[vector-compare.bad](../../examples/bad/vector-compare.bad) compares
seven speeds with their limits before applying a masked subtraction.
The [comparison selector](../../src/parser/bad/script/packed/comparisons.rs)
uses the counted array checks and loop tails. The ledger records
`comparison`, the full operation name, the count and the baseline recipe.
The output is a materialized array, so it can feed several consumers.

SSE2 uses PCMPEQD or PCMPGTD with operand reversal or inversion as
needed. For unsigned order it flips bit 31 on both operands to map
unsigned order to signed order. NEON uses signed or unsigned comparisons
and inverts equality for NE. Scalar tails expand the predicate with SETcc
and negation on x86-64 or CSETM on AArch64. RV64 uses XOR for equality
tests and SLT or SLTU for ordering. Negation expands a positive predicate,
while subtracting one expands its inverse to a full word.

[vector-threshold.bad](../../examples/bad/vector-threshold.bad) replaces
the second array with a scalar. The ledger keeps the comparison name
and records the broadcast operand in its recipe. Distinct leaf names
separate the pointer and scalar calling conventions. The scalar form
omits the second pointer check, loads and increments. Before the loop
SSE2 replicates the low word with MOVD and PSHUFD and applies the
unsigned sign bias when needed. NEON uses DUP. RV64 sign-extends the
word once to match LW, preserving signed and unsigned comparisons.
Scalar tails reuse the original low word.

### Masked arrays

[vector-mask.bad](../../examples/bad/vector-mask.bad) updates only carts
whose signals are nonzero. The array selector passes the mask address
as a sixth argument and includes it in both extent and forward overlap
checks. A mask word is a predicate for a whole lane, never a bitwise
filter on its value. The ledger reports `masked`, the mask operand in
the recipe and the maximum baseline group size.

SSE2 compares four words with zero and extracts their sign bits. NEON
sums the four comparison results, so −4 means all disabled and 0 means
all enabled. Empty groups skip the data. Full groups reuse the ordinary
packed body. Mixed groups, tails and forward dependencies use guarded
scalar accesses. RV64 checks each word separately. Loading inputs and
blending the result would violate the disabled-lane access contract.

### Counted reductions

[vector-reduce.bad](../../examples/bad/vector-reduce.bad) produces one
scalar from a read-only range. The [selector](../../src/parser/bad/script/packed/reductions.rs)
shares the array extent check and passes base, count and maximum to a
private Linux leaf. The ledger records `request` as `reduction`, the
operation as e.g. `REDUCE.ADD`, and the empty result in the recipe.

SSE2 and NEON seed from the first full group, combine remaining groups,
fold the lanes to a scalar and finish any tail. SSE2 MUL pairs adjacent
factors before multiplying the even lanes. Only the low 32 bits of each
product contribute. NEON ADD uses ADDV. RV64 folds scalar words and
clears the upper 32 bits before returning. All targets check the unsigned
count before loading even the first element.

### Record layout and addresses

[inventory.bad](../../examples/bad/inventory.bad) reads a price array and
updates a sequence of Stock records. The script prefix collects natural
integer layouts before assigning storage. Entry code and private helpers
share immutable field offsets, type sizes and object extents. A stronger
base alignment leaves element stride unchanged.

The location resolver checks typed widths, literal indices and direct const
writes. The script compiler installs private memory forms derived from
the selected core ISA templates. Constant byte offsets fit signed 32 bits
on x86_64, signed 12 on RV64 or 0 through 4095 natural elements on AArch64.
x86_64 can load with base, scaled index and displacement together. AArch64
loads can add an index scaled by one or the access width with no displacement.
Indexed stores compute the base separately so spills need at most two
simultaneous input reloads. Fallback arithmetic uses shifts for power-of-two
strides and multiplication otherwise. Inspect the emitted assembly to see
the selected sequence. Explicit pointers and register indices still need
caller-supplied bounds and alignment checks.

### Embedded resources

[sprite.bad](../../examples/bad/sprite.bad) embeds an eight-row arrow.
All call trials use one snapshot per relative path and reserve the same
extent. Only the selected program expands those placeholders into numeric
byte directives. Paths never enter assembler syntax. Each CLI invocation
reads the assets afresh. External builders can track the sorted `assets`
map from `brievc bad --portability --calls file.bad --format json`.
A same-length edit changes the BLAKE3 digest. File embedding requires a
native host and a supplied source directory.

### Forward branches

[branch-cargo.bad](../../examples/bad/branch-cargo.bad) uses
`JLE cargo, 20, price`. A taken branch skips the next pin and addition.
The other path falls through into `price:` with cargo in R5.
`unpin cargo` at the label reconciles both paths. Use `pin cargo = R1`
instead to read R1 after the join. Keep each label and jump on its own
line. A label at the very start needs a preceding `beginprogram`.

The parser visits the forward graph in source order. Each incoming edge
copies symbolic values into shared temporaries before the jump or label.
A conditional jump prepares those copies even when it falls through.
The join retains only names written on every path. Restoring pins from
temporaries handles cyclic permutations without overwriting an input.
This conservative strategy can add moves and spills. Branch transfer
work is bounded. See
[SPEC §20](../../spec/SPEC.md) for the comparison mnemonics and join rules.

### Loops

[loop-cargo.bad](../../examples/bad/loop-cargo.bad) tests for zero before
each addition. For a test at the end instead, `JNZ remaining, load`
repeats while the counter is nonzero. The body then runs at least once.

The parser finds backward targets before lowering. Each loop header
keeps the definitions guaranteed by the first arrival. Returning paths
supply new values to the same virtual registers. The compiler repeats
lowering until incoming placement choices stabilize, with a 16-pass
limit. A disagreement on a live value requires a leading pin or release.
The compiler stages leading replacements together to permit swaps.
A conditional return to the header uses the inverse branch to skip
copies and the backward JMP on exit. The allocator sees the JMP and
keeps loop inputs live across the repeated region. Conservative intervals
can increase register pressure. No termination proof is implied.

### Placement in the script entry

[pinned-cargo.bad](../../examples/bad/pinned-cargo.bad) keeps 42 in R0
across a call returning 10 in the same register. Before moving arguments,
the caller copies initialized pins into temporary values that cross the
call. The allocator keeps them in callee-saved registers or stack slots.
The caller captures the result before restoring those pins. Inline helpers
get a separate name environment.

`pin cargo = R5` transfers the current bits. `unpin cargo` returns them to
ordinary allocation. `pin cargo(auto, x86_64:rsi)` selects RSI on x86-64
and ordinary allocation on the other families. A direct read of a pinned
portable register sees its owner's value. A reservation alone cannot
initialize a value. Use `pin cargo = R5 {` and a closing `}` on its own
line to return the updated value to its former placement. Nested scopes
restore the innermost placement first. If another name still owns the
destination, restoration fails. Close every scope before ending the program.

Automatic values may use a register between pins if their complete live
interval fits. Both ends of a transfer count as occupied. ABI exclusions
still apply across the entry. Spill scratch registers avoid every pinned
location, so heavy pressure can still exhaust scratch space. Script entry and private function
allocation includes R16–R25 on AArch64 and RV64. Ordinary BLD allocation
keeps its existing R0–R15 window.

A jump inside a scoped pin can stay inside or leave one or more scopes.
The parser records each label's enclosing opener. A jump to a different
scope is legal only when that opener is an ancestor or the target is at
entry level. The compiler snapshots the current values and applies the
outer rules at the destination. The fallthrough path keeps its own rules.

### Private integer functions

[triple_function.bad](../../examples/bad/triple_function.bad) puts a private
definition before a flat entry. A paired entry can also precede definitions.
Use a symbolic script and pass integer values by copy. RET ends a definition.
A call can be a MOV source, the final status, or a statement with a discarded
result. Arguments are single values. Bind a nested result to a temporary.

The adapter checks every definition, including unused bodies, with a fresh
name table per invocation. Explicit INLINE and CALL commit to a boundary.
With neither keyword, the compiler first lowers a valid inline baseline.
It then tries sharing a machine function across repeated sites grouped
by callee name, followed by toggling individual sites in source order.
Each source statement has one choice across all expansions. After 32
trials the search stops. A failed trial or tie keeps the current choice.
The compiler counts assembly instruction lines, adds one per push, pop,
storeoff or loadoff and three per machine call. These are static weights.
A call in a hot loop counts once regardless of how many times it runs.

Run the [example](../../examples/bad/call-choice.bad) through the ledger.

```sh
brievc bad --portability --calls examples/bad/call-choice.bad --target aarch64
brievc bad --portability --calls examples/bad/call-choice.bad --target riscv64 --format json
```

The report defaults to x86_64 and automatic scratch selection. JSON schema
`bad-call-ledger/v1` identifies each statement by one-based line and
zero-based UTF-8 byte offset. The trial history records before and candidate
costs, with a null candidate and diagnostic for an illegal alternative.
Omit `--calls` to print the separate static registry ledger.

A unit allows 64 active expansions and 65,536 units of expansion work.
Each expansion costs one plus the parameter count and the total trimmed
instruction bytes before RET, including validation and emitted leaves.

[helper-cargo.bad](../../examples/bad/helper-cargo.bad) pins a parameter
inside a private helper. Parameters and locals have their own placement
rules. An inline invocation saves the caller's initialized pins, captures
the return value and restores the caller before writing the result.
A machine function saves the callee-saved registers pinned by its body and any
inlined helpers, then restores them in reverse order. For now the allocator
excludes helper pin locations from automatic use throughout the enclosing
entry or machine function. This can increase spills. Close helper scopes before RET.

In [nested-cargo.bad](../../examples/bad/nested-cargo.bad), invoice loops
over the weights and calls charge. Each expansion gets fresh local labels.
Branches stay inside their own definition or entry. A definition has one
final RET. Recursion is rejected across all invocation forms. Repeated
analysis of nested helper expansions has a separate 1,048,576-unit work
limit, including passes that revisit a loop.

CALL emits a private machine function. A nested CALL preserves the incoming
return address in an aligned stack slot on AArch64 and RV64. On x86-64
the return address is already on the stack. The compiler pads the frame
when needed to align the stack to 16 bytes before another CALL.
The allocator reserves the argument registers from the target registry
before staging any inputs. Values live across CALL need preserved homes.
The callee returns through R0. It can spill live values to its own frame.
It saves callee-saved pins and reload registers before reserving spill
space, so nested calls leave the caller’s spill offsets intact.
The script entry can use its Linux stack. The existing typed assembly
`call defn` syntax in authored modules is separate.

## The one-page program

```bad
section .text
global _start

_start:
    addr r4, msg               // rsi = buffer address (universal op)
    mov r5, 1                  // rdi = fd
    mov r2, 16                 // rdx = len
    mov r0, 1                  // rax = sys_write
    syscall
    mov r0, 60
    mov r5, 0
    syscall

// Target block: exactly one row lowers per family — the matching `family:`
// row, else the default (leading bare lines; `default:` is the
// explicit spelling). No default row = no fallback: an unmatched family
// is a loud capability error.
// Both rows return r0 + r1 in r0. This block has a result-only contract.
// A caller that observes arithmetic flags needs a different row.
opt_add: [r0 valid]
    target {
        add r0, r0, r1
        x86_64: leaq (r0,r1), r0
    }
    ret

// Branch defn: default row = universal core syntax; rows are inlined as-is.
defn store_pair x, addr
    target {
        default: store x, addr; add r2, addr, 8; store x, r2
        x86_64: movq x, (addr); movq x, 8(addr)
        aarch64: stp x, x, [addr]
    }

section .data
msg: .asciz "hello from .bad\n"
```

## Grammar (line-oriented; braces group structured blocks)

| Line shape | Meaning |
|---|---|
| `mnemonic operands` | instruction — belongs to nearest preceding label/defn |
| `mnemonic a, b; mnemonic c` | `;` is the universal instruction separator — any instruction line is a sequence (label bodies, defn bodies, branch rows, exception rows, `.bv` bad bodies alike) |
| `family: instr; instr` | family row inside an explicit target block |
| `default: ...` | default row (universal core syntax) — inside an explicit target block |
| `target` ... `end target` or `target { … }` | target block — exactly one row lowers per family: the matching target row, else the default; leading bare lines are the default row; no default = loud capability error on unmatched families (see Target blocks) |
| `name: [c] [c]` | code label — place instructions on the next line. Only complete contract groups may follow the colon. Groups are POSITIONAL: one group = postcondition, two groups = pre then post. No `pre:`/`post:` keywords (see Contracts). Bare labels remain global for compatibility. |
| `local name:` | dot-free local label — scoped to the enclosing global label (or the enclosing defn expansion). References are plain names (`jmp name`); the compiler emits a hygienic symbol. `.name:` remains the legacy explicit local form. |
| `bootstrap Name { … }` | authored machine entry — emits `global Name` + `Name:` + body; exactly one per image |
| `data { … }` | data block — labels/directives; section inferred from each directive (explicit `section` wins) |
| `declarations { name: rN; … }` | file/recipe pins — the name is bound to the physical register in every symbolic body |
| `defn name params` | inline RAW definition — owns following lines until the next top-level item |
| `defn name(params: T, …) { … }` | inline SYMBOLIC definition — expanded at each call site; no ABI, no `return` |
| `call defn name(params: T, …) -> R { … }` | callable C-ABI function; omitted return = void |
| `return;` / `return expr;` | only inside `call defn`; value writes the ABI return register |
| `name(args)` / `call name(args)` | call statement (engine verb, `fn`, or defn) |
| `section .x` / `global n` / `.dir args` | top-level directives |
| `msg: .asciz "..."` | data label + directive |
| `[expr]` | inline contract for the next instruction |
| `^` / `^^` / `^^^` + instruction | acknowledge prefix — silences W-tier warnings for its scope; `^^^` overrides predicted errors (see the acknowledge tier) |
| `raw <target>` ... `end raw` | verbatim assembly block for ONE target — lines pass through unparsed; emitted only when the active family matches (see Raw blocks) |
| `raw <target> <name>` ... `end raw` | NAMED raw block — also emits a callable `<name>:` label on the matching family (per-arch stdlib entries) |
| `alias x = r0` | register, mnemonic, or label alias — resolved in that order |
| `let name[: Type] = expr;` | symbolic value binding (assembly+ body) |
| `name = expr;` / `name op= expr;` | assignment / compound assignment to a symbolic value |
| `when cond: stmt` / `when cond { … }` | one-way guard. **No `else`**; write a second `when` or use a `local` label |
| `loop { … }` / `while cond { … }` | structured loops; `break` / `continue` |

Friendly mnemonic aliases (`Move`, `Add`, `JumpIfGreaterOrEqual`, …) load
by default from `std/bad/friendly.bad` (the prelude); `brievc bad --raw`
opts out. Raw core names always work — aliases are additive and
self-describing. Standalone Linux scripts supply the entry symbol.
Authored machine programs retain control of their entry point.

## Engine verbs — `std/bad/engine.bad`

Named hardware verbs are ordinary `.bad` defns, loaded as a prelude (like
the friendly alias sheet); `brievc bad --raw` skips the friendly aliases
but the engine verbs stay available because they are plain stdlib defns.
They inline at the call site — no call, no stack.

```bad
_start:
    DisableInterrupts
    WriteControlReg 768, 8
    Park
```

- `DisableInterrupts` / `EnableInterrupts` — x86 `cli`/`sti`; riscv
  `csrc`/`csrs` on `mstatus`. No aarch64 row until verified DAIF
  encodings land: a loud capability error there, never a guess.
- `Park` — x86 `cli; halt`; `default: halt` elsewhere.
- `ReadControlReg n, dst` / `WriteControlReg n, value` — the CR/CSR
  number is opcode-encoded; pass a literal or `.const`.
- Aliases for no-sequence ops: `WaitForInterrupt`, `MemoryBarrier`,
  `InvalidateTlb`, `LoadGdt`, `FarJump`.
- A verb is a `defn`: branch-shaped verbs pick the matching `family:`
  row (else `default:`), sequence-shaped verbs inline directly. A defn
  with `ret` cannot inline; use a `raw` block or a callable label.
- There is no Rust/config verb table: verbs are data in `engine.bad`, so
  adding one is editing stdlib, never the compiler.

## Target blocks

Use `target {` and close with `}` on its own line, or use `target` and
`end target`. The latter can open directly with a row, as in `target ptx:`.
Replace old `site … end site` pairs with `target … end target`. Mixing
delimiters is an error. See SPEC §20.1.

A target block is the
branch-defn switch without the defn ceremony: exactly one row lowers
per family — the matching `family:` row, else the default row. The
default row re-enters the core pipeline (contracts, register checks,
ISA rows — validated like ordinary code); target rows are raw
(target-owned text, register-token substitution, the `;`-split rule).

- Rows dispatch by header in any order. Leading bare instruction lines
  are the default row; `default:` is the explicit spelling; duplicate
  rows and nested target blocks are loud errors.
- **No default row = no fallback, loudly**: on a family with no row the
  compile fails naming the family and the available targets — the
  use-site capability doctrine. A ptx-only sequence (e.g. f32 global
  access) has no portable lowering to write, and omission says so.
- Legal in label bodies and defn sequence bodies (defn-param bindings
  flow into target rows). Not in branch-defn rows (those are raw text);
  target blocks do not nest. Contract lines inside them are invalid.
- The attached-exception syntax this replaces is GONE: `family:`
  after an instruction parses as an error with a pointer to `target`.
  The old form anchored backwards on the nearest preceding instruction
  — invisible coupling, and a second same-target row on the same anchor
  was silently dead.

## Target blocks vs raw blocks vs branch defns vs data rows

| Need | Form |
|---|---|
| One reusable sequence, portable with per-target overrides | branch defn (named, parameterized) |
| Inline per-target dispatch at one point | `target` |
| A whole verbatim section for one target (top level), optionally callable | `raw <target> [name] ... end raw` |
| A reusable op that exists on ONE family | a data row in `bad-isa.dbvl` with only that family's field (loud capability error elsewhere) |

Disambiguation is pure token shape — no indentation sensitivity, no block
tracking. Blank lines are inert. `//` comments (respecting string literals).

## Core ISA

`mov add sub mul div mod mulhi mulhiu and or xor shl shr sar not neg
slt sltu zextb sextb zexth sexth load store ldb ldub ldh lduh stb sth loadoff storeoff cmp
jmp jz jnz jset jclear jeq jne jlt jle jgt jge jlo jls jhi jhs call ret push pop push2
pop2 nop syscall halt addr`

### Unpack a sample without naming a target

```bad
sexth r0, r0
and r0, r1, r0
```

The low 16 bits of a packed sample hold a signed value. For example,
`0x80ff` becomes −32513. The second instruction applies a mask from
`r1`. See [the complete example](../../examples/bad/packed-sample.bad).

| Operation | Input bits | Fill upper bits with | Result for 0x80ff |
|---|---:|---|---:|
| zextb | 8 | zero | 255 |
| sextb | 8 | bit 7 | −1 |
| zexth | 16 | zero | 33023 |
| sexth | 16 | bit 15 | −32513 |

Use `op destination, source` with integer registers. In a symbolic
body, write `sextb sample, 255` followed by `zexth result, sample`.
The allocator chooses registers for both names. Keep physical operands
in a separate raw label. The result fills the
target register (32 bits on Thumb, 64 on the other four families).
x86-64, AArch64 and Thumb have native extensions. Base RV64 uses shifts
or a mask. PTX uses shifts for signed extension and masks for unsigned.

On x86-64 the sample becomes `movswq %ax, %rax` then `andq %rcx, %rax`.
The ISA table's `@commute` annotation permits swapping inputs to keep
the destination in place for AND, OR, XOR and low multiply. Register
aliases are resolved first. With three distinct registers the copy is
still necessary for these templates. For ordered subtraction, writing
over the right input would lose it. Use a distinct destination or save
the right input first. Three-address targets can use that overlap directly.
These rules apply locally to core instructions. They do not analyze
flags across instructions or rewrite raw assembly.

For x86-64 `div` and `mod`, `@protect-right=0,2` marks the accumulator
and sign-extension registers. In `mod r4, r1, r2`, copying the divisor
out of r2 must precede `cqto`. The compiler tries r9 then r8, respecting
operand overlap and both successor paths. A late destination may hold
the copy when it is also a configured temporary and holds no input.
Exhaustion is an error. For `div r4, r1, 5`, the dividend moves to r0
before the constant overwrites r1. The declared clobbers still apply.
Signed division uses hardware truncation toward zero and retains x86
divide errors for zero divisors and minimum signed integer divided by −1.

On x86-64, `shl r1, r2, r0` needs r1 for the count. The compiler copies
r2 to a temporary, loads r0 into r1, shifts the temporary by cl and moves
the result to r1. It also stages a result when the first move would
destroy the count, as in `shr r4, r1, r4`. Immediate counts bypass cl.
A literal value with a register count still uses cl. Under pressure,
`shl r1, r8, r9` can shift r8 in place when its old value is dead on
all paths. A later read of r8 prevents this reuse.

For `mulhi r2, r1, r0` the compiler keeps r0 in the accumulator and emits
`imulq %rcx`. Both signed and unsigned high products can exchange inputs.
A literal can occupy the accumulator directly unless the other input
needs it. In `mulhiu r4, r0, 9` the compiler loads 9 into a safe temporary.
These temporaries follow the same liveness and exhaustion rules as division.

Floating point (double precision, `f0`-`f15`): `fmov fadd fsub fmul
fdiv fneg fabs fcmp fload fstore fjz fjnz fjlt fjle fjgt fjge itof
ftoi` — the fj family mirrors the integer j-family. Float literals
(`fmov f0, 1.5`) ride a deduped `.rodata` literal pool (x86_64
rip-relative, AArch64 adrp+ldr and RV64 lla+fld). The latter two ask
for a temporary through `$tmp`, as do RV64 floating branches and literal
`writecr` values. Register CSR writes are direct.
On x86-64, `fabs` and `fneg` edit bit 63 through a checked integer
temporary so zero signs and NaN payloads survive in-place operations. The old W4 heuristic
for x9 and t0 is retired. Live scratch conflicts are checked on both edges.

`syscall num, a1, a2, a3` is portable end to end: the kernel call is
named (`syscall write, r5, r4, r2`) — numbers differ per target
(x86_64 write=1, aarch64/riscv64 write=64) and resolve through the
`syscall_nums` rows; the templates route the number and args into each
target's syscall ABI. In `syscall write, r1, r0, r8` on AArch64,
the compiler first saves the old x8 argument into x2. It can then use x8
to exchange x0 and x1 before loading 64 into x8. The same scheduler
handles repeated sources and three-way cycles on RV64 and x86-64.
The number register is already clobbered, so cycles need no extra scratch.
The ledger lists all possible fixed clobbers across targets.

On x86-64, `outb r2, r0` needs the old dl as data and the old ax as
port. Exchanging al and dl provides the low bytes. Copying ah to dh
completes the port without modifying ah. `inb` stages the port first.

In `fsub f1, f0, f1`, SSE2 saves the old low half of xmm0 in the high
half of xmm1. It subtracts the old xmm1 value from xmm0, copies the
result to xmm1 and restores xmm0. This preserves operand order, including
the choice of NaN payload when both inputs are NaNs. The destination's
upper bits are outside the scalar contract. No extra register is needed.

**SIMD inventory.** `f0` through `f15` hold scalar doubles. An XMM binding
alone supplies no packed operation. PTX `rdtid` and `rdctaid` read execution
coordinates. Raw target blocks may use native vectors under the author's
own feature and clobber contract. Portable vector classes, masks, lane
order, alias rules, alignment, tail behaviour and feature selection are
still [planned work](../plans/2026-12-19-190939-bad-low-level-coverage.md).
The first proposed check compares a saturating byte add against a scalar
reference on x86-64 and AArch64, including odd lengths and overlapping
buffers where supported.

Universal lowerings live in `config/bad-isa.dbvl` — one row per op,
per-target `"target:[operands] reg-form|imm-form"` fields. Read the
Operands column of the [ledger](bad-portability-ledger.md) from left to right.
For RV64, `add r0, r1, 2047` fits the signed 12-bit field. At 2048 use
`mov r2, 2048` followed by `add r0, r1, r2` with a free r2. In contrast,
`sub r0, r1, 2048` fits because the encoded addition uses −2048.
A `symbol` slot permits a label only in that position. For instance,
`jeq typo, 0, .done` fails even if the local label exists. See
[SPEC §20.1](../../spec/SPEC.md) for all field definitions.

For operands admitted by that signature:

- **No `|`** — the reg form handles admitted immediates too (`movq $1, %rax`,
  `mov x0, #42`).
- **`|form`** — distinct immediate form (`mv|li`, `add|addi`,
  `sub|addi(-)`).
- **`|-`** — the hardware has no immediate form. The assembler-plus
  front-end materializes the immediate through the configured
  `scratch_int`/`scratch_int2` register (caller-saved, disclosed) and
  emits the reg form. Exhausting both scratches, or a float immediate
  with no float scratch, is a loud error.
- A trailing **`"sym"`** field marks ops that take a label/symbol operand
  (`jmp jz jnz jeq jne call addr`). Everywhere else an unresolvable name is a loud
  error — `mov r0, msg` on x86 would load MEMORY, not the address; the
  compiler rejects it and points at `addr`.
- `;` inside a template splits into separate emitted lines (riscv push/pop).
- Templates may name physical registers directly. For example, x86 `div`
  clobbers `%rax` and `%rdx`. The row author must disclose fixed clobbers.
- RV64 integer branches compare registers. An immediate uses the shared
  materializer. Comparing `r8` (`t0`) with three prefers `r10` (`t2`).
  If either path reads `r10` before replacing it, the comparison needs
  `r11` (`t3`) instead. If both are needed, load the constant explicitly
  into another free register. Register-only comparisons use neither
  temporary. A local comparison with a direct scratch load can retain
  a fixed zero-frame proof. This grants no preservation proof across
  control flow.

`brievc bad demo.bad --target aarch64 --emit-asm --scratch=none` permits
`mod r0, r1, r2`. The output holds the quotient until the multiply-subtract.
`mod r1, r1, r2` needs the old dividend, so it requires a temporary.
Thumb uses the same rule with `mls`. The ledger marks this choice as `$quot`.

The default `--scratch=auto` tries the configured pair in target order.
`--scratch=reserved --reserve=r11` limits AArch64 expansion to r11.
The list must contain distinct portable names from the target pair.
Both modes reject live values and occupied inputs. For example,
`mod r1, r1, 5` requires separate registers for 5 and the quotient.
`--trace-lowering` shows the selected bindings. These flags cover core
recipe temporaries. Fixed instruction effects, raw blocks, symbolic spill
slots and ABI rules remain in force.

`addr d, sym` is the portable address-of op (`leaq sym(%rip), %rdi` /
`adr` / `la`). `cmp` has **no riscv64 row** — riscv has no flags; use the
portable compare-and-branch ops `jeq a, b, label` / `jne a, b, label`.

Use `jz r0, .empty` or `jnz r0, .ready` to test a register against
zero. Both read one register and require no scratch. For example RV64
emits `beq a0, zero, Lentry__empty` in `entry` and AArch64 uses `cbz`.
For a pair of values write `jeq r0, r1, .same` or `jne r0, 7, .other`.
Both forms evaluate their own condition. A false condition falls through.
The former three-operand JZ and JNZ spellings are errors. Friendly aliases
follow the same split between JumpIfZero and JumpIfEqual, and between
JumpIfNotZero and JumpIfNotEqual.

Use `jset r0, 7, .ready` to take the branch when bit 7 is one.
`jclear r0, 7, .waiting` takes it when that bit is zero. The index is a
constant, counted from the right starting at zero. Bit 7 selects mask
128. Thumb accepts 0–31, the other targets 0–63. Out-of-range indices
fail at compile time. AArch64 uses TBNZ/TBZ, x86 uses BT and carry,
Thumb tests a one-bit mask, and PTX extracts a single bit. RV64 shifts
left by 63 minus the index and tests the sign in a temporary. Keep one
scratch available on RV64. Friendly aliases are JumpIfBitSet and
JumpIfBitClear.

Offset access is a first-class op: `loadoff`/`storeoff d, base, imm`.
Sub-width fields ride `ldb/ldub/ldh/lduh/stb/sth` via `.w8/.w16/.w32`
width-token register rows (x86 `%al`, aarch64 `w`-regs). Template refs:
`$N.w8` = width-qualified register; `$N!` = raw substitute (no imm
prefix — x86 displacements are bare).

## Portability Ledger

The compiler-backed **Portability Ledger** is the readable and machine-readable
contract for strict default lowering:

```sh
brievc bad --portability > docs/architecture/bad-portability-ledger.md
brievc bad --portability --format json
brievc bad --portability --target x86_64-unknown-linux-gnu
```

The generated reference is
[bad-portability-ledger.md](bad-portability-ledger.md). It is built from the same
`config/bad-isa.dbvl`, `config/bad-registers.dbvl` and
`config/bad-portability.dbvl` data the compiler validates before lowering, so
the document cannot silently drift from emitted code. It lists every core
operation's semantic contract and flags, per-target register/immediate
templates, input-order annotations, clobbers, availability gaps, portable
register bindings (including width views, `sp`/`pc` and FP registers), target
scratch/ABI scalars, and the current allocator policy.

Key contract rules:

- **Strict and deterministic.** With no immediate operand, the reg form is
  emitted. For `@protect-right` and `@count` rows only operand 3 selects
  the immediate form. For `@accumulate` this check follows commutation. Otherwise any immediate selects the distinct imm form when the
  row defines one; otherwise the shared reg form when it accepts immediates;
  otherwise each immediate is materialized through `scratch_int` /
  `scratch_int2` and the reg form is emitted. A float immediate in a template
  with no immediate form is a loud error because no generic float scratch
  exists.
- **No silent fallback.** A missing target row, register mapping, feature or
  operand constraint is a compile error. The ledger's availability gaps are
  authoritative: `.bad` never remaps a target or register implicitly.
- **Declared rewrites are inactive.** The Ledger records proposed
  canonicalisation, including low-product `mul` by a positive power of two,
  as intent only. Strict lowering does not apply it.
- **Backend boundary.** CPU assemblers and linkers encode and relax the emitted
  machine assembly; they are not general optimizing compilers. PTX final SASS
  is produced by `ptxas` and is outside the `.bad` contract. No external
  optimizer adapter (`--optimizer=llvm` or similar) is advertised until a
  verified `.bad` → IR lowering exists.
- **Portable allocator window.** The assembly+ allocator uses the portable
  `r0`–`r15` and `f0`–`f15` rows that exist on the target, excluding return
  registers `r0`/`f0`, reserved ABI parameters, declared clobbers and both
  configured integer materialization registers. The allocator
  reserves up to two spill scratches per class from the callee-saved tail. It
  does not automatically select target-only architectural registers.

## Bootstrap entry

```bad
bootstrap Reset_Handler {
    DisableInterrupts
    mov stack, 0x90000
    halt
}
```

Expands to `global Reset_Handler` + `Reset_Handler:` + the body. Exactly one
`bootstrap` per image; a second is a loud error. The body is naked: no
compiler prologue, no auto-`ret`; the author owns stack setup and handoff.

## Data blocks

```bad
data {
    banner: .asciz "Briev rv64 boot\n"   // inferred .rodata
    ticks:  .quad 0                       // inferred .data
}
```

- `.asciz`/`.string`/`.ascii`/`.float`/`.double` → `.rodata`
- `.zero`/`.space`/`.skip`/`.comm`/`.lcomm` → `.bss`
- everything else → `.data`
- An explicit `section .name` inside the block sets the section for the
  following labels; explicit beats inferred.
- `global` and other directives are allowed in the block.
- Data labels are known symbols for `addr`/raw use.

## Definitions — `defn` and `call defn`

```bad
defn grant_pmp() {                 // INLINE: expanded at each call; no stack
    WriteControlReg(944, -1)
    WriteControlReg(928, 15)
}

call defn uart_puts(base: Ptr, msg: Ptr) -> Int {
    let p = msg
    loop {
        let ch = Load(p)
        when ch == 0: break
        Store(ch, base)
        p += 1
    }
    return 0
}

bootstrap Reset_Handler {
    grant_pmp()
    let r = uart_puts(UART0, banner)
    halt
}
```

- `defn name(params) { … }` — inline symbolic macro. Parameters bind at the
  call site; locals are block-scoped. Stack-free, no return address.
  `return` is illegal; it would exit the caller.
- `call defn name(params) -> Ret { … }` — real callable label with C-ABI
  parameters/return. Calls stage arguments; a frame is opened only when
  needed. `return` is the function exit.
- Raw `defn name params` remains an inline raw-line definition.
- `fn` does not exist. Neither does `else`.
- Inline defns can call other inline defns; depth is capped at 64.
  Use `call defn` for recursion or code-size sharing.
- Call-site syntax is uniform: `name(args)`. The definition kind decides
  inline expansion vs real call. `call name(args)` forces a call.

## Symbolic bodies (assembly+)

A label body that contains a symbolic statement (`let`, assignment, `when`,
`loop`, `while`, `break`, `continue`) or a symbolic operand on a supported
instruction is lowered through the symbolic expression/allocator engine and the
register allocator, then spliced back as physical instructions.

Supported instructions in a symbolic body:

`mov`, `add`, `sub`, `mul`, `div`, `mod`, `and`, `or`, `xor`, `shl`, `shr`,
`store`, `load`, `stb`, `sth`.

Operandless raw splices: `ret`, `halt`, `nop`, `cli`, `sti`, `wfi`, `fence`,
`tlbflush`, `mret`. Engine verbs (`DisableInterrupts`, `WriteControlReg`,
`Store`, `Halt`, …) are statement calls; value-returning verbs are used in
`let`/assignment.

Rules:

- Symbolic values are label-local. They are not visible in another label.
- A raw instruction **with operands** cannot mix into a symbolic body —
  put it in its own label (the allocator would not know its clobbers).
- `when` has no `else`. Two-way branching is two `when`s or a `local` label.
- A `ret`/`halt` splices after the symbolic code; the allocator inserts a
  frame epilogue before any `ret` it can see.
- Symbolic `defn` bodies are a follow-up; keep defns raw and call them from
  a raw label for now.
- The allocator treats loop-backedges as extending live ranges, reserves
  parameter ABI registers, and uses the remaining ABI registers as temps
  for leaf code (no frame unless pressure demands it).
- In-place assignment (`x = x op k`, `x += k`) emits directly into `x`'s
  register. `when cond: break` / `continue` emits one inverted branch.
- `addr(label)` produces a label address. A known data/code label in a
  symbolic value position also means its address (`uart_puts(UART0, banner)`);
  raw `mov rN, label` still errors and points at `addr`.
- Boundary handoff:
  - `let x = r5` copies a physical register into a symbolic value.
  - `r5 = x` copies a symbolic value back to a physical register.
  - `let p = pin r5` binds a symbolic name directly to `r5`; assignments
    write the register (no copy).
  - `raw clobbers r3, r4 { … }` splices verbatim physical instructions.
    The clobber list is reserved for the whole symbolic body. The compiler
    checks register destinations and implicit clobbers exposed by portable
    instruction metadata. The author declares effects beyond that metadata,
    including those of target-specific assembly. Raw regions cannot reference
    symbolic values.
  - `declarations { uart: r2; … }` pins a name to a physical register for
    every symbolic body in the file.

### `declarations { }` — the explicit boundary

`declarations` holds the things that are deliberately visible rather than
inferred:

```bad
declarations {
    uart: r2                                  // pin a symbolic name to a register
    extern fn memcpy(dst: Ptr, src: Ptr, n: Int) -> Ptr
    extern data _stack_top                    // an external data symbol
    stack 16K                                 // reserve a .bss stack
}
```

- **`extern fn name(params) -> Ret;`** — a raw label or external symbol
  declared as a C-ABI call target. `call name(args)` stages arguments per
  the ABI (register window then stack) and emits `call name`. Arity is
  checked against the declaration; params must be annotated (`Int`,
  `Float`, `Bool`, `Ptr`). This is how a symbolic body calls a raw label
  that has no symbolic signature of its own.
- **`extern data name;`** — an external data symbol; `addr(name)` and a
  bare `name` in a value position resolve to its address (label-as-value).
- **`stack N;`** — reserve an N-byte stack in `.bss`, defining
  `__bad_stack` (base) and `__bad_stack_top` (end), both global. Stack
  setup stays explicit: write `addr sp, __bad_stack_top` where you want
  `sp` initialized. `N` accepts decimal, `0x` hex, and `K`/`M` suffixes.
- **`name: rN;`** — a file-scoped pin (see the boundary handoff above).

## Registers

`config/bad-registers.dbvl` maps the built-in portable set —
`r0`-`r25`, `sp`, `pc` — to assembler tokens per target with proof
properties (`caller` / `callee` / `ro`):

- A target absent from a row = the register does not exist there
  (`r14` through `r25` have no x86_64 field: 16 GPRs). Referencing it is a loud
  error, never a silent remap.
- Properties feed the contract proofs, never codegen branches.
- `alias result = r0` is source sugar resolved before mapping.
- **Real target spellings are source names too**: `rax`, `x0`, `a0`,
  `xmm0`, `rsp`, `rip` (the forum's full-width token with a leading `%`
  stripped). They resolve through the same registry rows — one source of
  truth. Using one on a target that does not have it is a loud error
  naming the targets that do; there is no silent remap or fallback.
  Width-specific spellings (`eax`, `al`, `w0`) are not source aliases
  yet; use a `raw <target>` block or a width template ref.
- `scratch_int` / `scratch_int2` name the caller-saved registers used to
  materialize immediates for `|-` rows (`%r11`/`%r10`, `x10`/`x11`,
  `t2`/`t3`, `r12`/`r3`). The symbolic allocator reserves them. Explicit
  code can use them subject to liveness and the calling convention.
- The `imm` row holds each target's immediate prefix (`$` / `#` / empty);
  the `comment` row its GAS comment prefix.

## ISA metadata — roles and clobbers

`config/bad-isa.dbvl` rows carry two trailing metadata fields so the
register allocator carries no per-op knowledge (Rule 15):

```text
mov:  "2"; …; "roles d1,u2";
add:  "3"; …; "roles d1,u2,u3";
store:"2"; …; "roles u1,u2";
inb:  "2"; …; "roles u1,d2"; "clobbers r0, r2";
div:  "3"; …; "roles d1,u2,u3"; "clobbers r0, r1, r2";
```

- **`roles dN`/`uN`** (1-based) — operand N is a destination (`d`) or a
  read (`u`). The allocator builds liveness and spill decisions from
  these. A no-operand instruction still needs an effects declaration.
- **Control flow** defaults to the next instruction. A `branch` follows
  both the final operand and fall-through, a `jump` only its destination,
  a `call` its target and continuation. A `return` ends the path.
  An `opaque` operation, a selected raw block or an unresolved transfer
  conservatively needs both temporaries. The ledger exposes `roles.flow`.
- **Scratch selection** follows the expanded program, including hygienic
  local labels and loops. A read before a full overwrite on any reachable
  successor rules out that register. A partial write cannot prove the whole
  value dead. The compiler considers only the two configured registers
  and never introduces a spill here. They remain caller-saved. A callee
  can overwrite them even when a caller reads them after returning.
  This analysis covers shared immediate expansion, including RV64 remainder
  and byte/halfword stores on RV64, AArch64 and Thumb. Fixed registers in
  other target templates still require separate auditing.
- **`clobbers r0, r1`** — physical registers a template writes besides
  its operand destinations (portable names). The allocator keeps live
  values and spill scratches out of them. Templates that name physical
  registers directly must declare them here.
- The `mul` x86 template copies its source before multiplying
  (`movq $2, $1; imulq $3, $1`) so it never destroys a source operand.

## Contracts

- `[rN preserved]` proves that the register's entry value reaches the
  explicit return. The proof follows known portable instructions and ordered
  stack saves, including register destinations and implicit ISA writes.
  An ABI register classification declares a calling convention obligation.
  A destructive write needs a proven restoration. Branches, calls and
  potential writes to saved slots currently produce an unproven diagnostic.
  A successful proof appears as a comment in the emitted assembly.
- `[rN valid]` — proven when `rN` maps on the target. (Full pointer
  validity proofs deferred.)
- **Positional groups**: a single bracket group is the postcondition
  (implied — matching `.bv` function contracts); two groups are pre then
  post: `name: [r0 valid] [r10 preserved]`. The `pre:`/`post:` keywords
  are gone — using them is a loud error that names the positional rule.
  `[frame: N]` keeps its keyword (a different proof kind).
- `[frame: N]` — static sp tracking at the target's `push_width`
  (8 on x86_64, 16 elsewhere): the body may stack at most N bytes, must
  restore sp exactly, and must hold 16-alignment at every `call`.
- `[sp % 16 == 0]`-style compare chains — the lhs register's existence is
  checked; constant folding lands with the comptime pass.
- `[frame: N]` also tracks direct `sub sp, sp, imm` / `add sp, sp, imm`
  displacement, not only push/pop discipline.
- A selected portable default target row participates in both body checks
  at its emitted position.
  A selected raw target row leaves frame and register preservation
  unproven because its stack and register effects are unknown.
- Label-level (`name: [c] [c]`) and inline (`[expr]`
  before an instruction) forms. Inline contracts reject `frame:`/
  `pre:`/`post:` keywords — they are plain expressions.

## defn — two shapes, inlined as-is

1. **Sequence defn** — portable lines may include target blocks.
2. **Branch defn** — a single target block supplies the entire body.
   The default row goes through portable validation. A matching native
   row emits target instructions with register substitution.

Params bind positionally; recursion is cycle-guarded (depth 64). Local
labels (`local name:` or the legacy `.name:`) are legal inside defn bodies with **hygienic per-call-
site gensym** (`L<defn>__<local>__<n>`) — double invocation never
collides. Invocation is at the instruction position (`ChargeGuest r1`);
a `Return` inside an inlined defn exits the ENCLOSING function (a
documented footgun — keep returns at top level).

## ABI boundary

`.export name` marks a C-ABI-visible entry point (emits `.global` and
validates the label exists). Argument registers come from the
`abi_args` row per target (SysV: x86_64 `r5,r4,r2,r1,r6,r7`; aarch64
and riscv64 are `r0..r5`) — the same `.bad` function body serves every
target because the ABI map is data. Args 7+ pass on the stack: the
first stack arg sits at `abi_stack_arg_base` bytes above `sp` at entry
(x86_64 = 8 past the return address; arm/riscv = 0) with 8-byte stride
— read them with `loadoff r?, sp, <off>`. `brievc bad --with-libc`
links `-lc` via the per-target `dynamic_linker` row so `call malloc`
and friends resolve. The stdlib (`std/bad/string.bad`) uses the
documented internal convention (args `r0`-`r2`, result `r0`,
`r3`-`r5` scratch).

`Arg dst, n` materializes the Nth C-ABI argument per target — register
move when `n <= abi_reg_args`, stack `loadoff` at `abi_stack_arg_base +
(n - reg_args - 1) * 8` beyond. Fully config-driven; no target knowledge
in the compiler.

## `bad` fns in .bv

`.bv` programs can declare a portable assembly function inline:

```briev
bad add(a: Int, b: Int) -> Int [result == a + b] {
    Add r0, r5, r4
}
```

Body is real `.bad` grammar (aliases active, `;` universal, contracts
positional). The trailing bracket is an implied **postcondition** — a
full Briev expression over the params and `result`; a leading group (if
present) is the precondition. Params bind PER TARGET through `abi_args`
(Int → r-regs) and `abi_args_fp` (Float → f-regs); the body references
the LOGICAL param names (`a`, `b`), which the pipeline resolves to the
target's C-ABI registers. The pipeline wraps the body in an entry label,
appends `ret` if absent, compiles it through the bad backend to `.s`,
assembles to `.o`, and links it into the binary; the LLVM IR references
the symbol via `declare` (call-site contracts are checked by the normal
Briev machinery). `bad fn` replaces `asm<Target>` (AsmFn is retained for
backward compatibility and deprecated).

## `bootstrap bad` — the authored machine entry

`bootstrap bad name() [post] { body }` (a plain `.bv` file) is the
**authored machine entry**: the body IS the reset vector / `.text.start`
routine. The compiler emits NO owned `_start` when one is present — the
author owns sp setup, `.bss` zeroing, the vector table, and the handoff
(`call main` / park / jump). The body is parsed VERBATIM (no `_entry:`
wrap, no auto-`ret`); the entry symbol is auto-exported so the linker's
`ENTRY(...)` resolves. The postcondition is **positional and taken on
authority** — raw `.bad` stores cannot carry typed-store proofs (matches
`post_authority`); reactor-side consumers still get the guarantee.

```briev
bootstrap bad Reset_Handler() [true] {
    section .isr_vector
    sp_slot:  .word 0x2007C000
    reset_v:  .word Reset_Handler + 1   // thumb bit set for Cortex-M
    section .text.start
    Reset_Handler:
    addr r0, msg
    ...                                   // MMIO, loops, handoff
    halt
    section .rodata
    msg: .asciz "Briev boot\n"
}
```

## Raw blocks — verbatim assembly for one target

`raw <target>` ... `end raw` emits its lines VERBATIM (no mnemonic
classification — directives like `.code32` work) for the target whose
family prefix matches, and skips them for every other target. The
ergonomic escape hatch for text the portable core ISA cannot express:

```bad
raw x86_64
    .code32
    cli
    movl $(gdt_end - gdt - 1), %eax
    lgdt gdt
    ...
    ljmp $0x08, $_start64
    .code64
end raw
_start64:
    // portable 64-bit core ops
```

The alternative — a target block for each instruction — cannot
carry directives (`.code32` in an exception row is an unknown-mnemonic
error) and is unergonomic for whole preambles. Raw blocks fix both.
Used by the x86 real-mode MBR body (`examples/bad/boot_mbr.bad`, with
the `int` core op for BIOS software interrupts) and the multiboot 32-bit
prologue (`examples/bad/boot_plus_x86.bad`). A bare `raw` with no target
or an unterminated block before EOF is a loud error.

## Per-arch stdlib boot entries (named raw blocks)

A NAMED raw block — `raw <target> <name>` ... `end raw` — emits a callable
`<name>:` label on the matching family (and nothing elsewhere), so the
portable core can `call uart_init` / `jmp uart_init` and the matching
family's block runs. Same name across families is fine: one build = one
target, so the label registers only for the active family (no namespace
collision). This makes per-arch boot prologues stdlib data:

```bad
// std/bad/arch.bad
raw riscv64 uart_init      // PMP grant + li a2, 0x10000000, then j core
    ...
end
raw thumbv7m uart_init     // vector table + ldr r2, =0x40004000, then b core
    ...
end
```

A `.bv` file imports them at TOP LEVEL — `import "std/bad/arch.bad";` —
the resolver records the `.bad` path (never parsed as Briev) and the bad
backend inlines it when compiling `bootstrap bad` bodies. The bootstrap
body is then a portable core that calls the imported primitives:

```briev
import "std/bad/arch.bad";
bootstrap bad Reset_Handler() [true] {
    Reset_Handler:
    jmp uart_init
core: [r2 valid]
    // portable: banner via call putc, handoff to a .bv defn, halt
}
```

`examples/bad/bootloader.bv` is this pattern: one source booting riscv64
(QEMU virt), thumbv7m (MPS2-AN385), x86_64 (multiboot2), and aarch64
(QEMU virt, PL011 UART) with only the prologues in `arch.bad`. A
`bootstrap bad` body can also CALL a real `.bv` defn (`call kernel_bv`)
— `defn_liveness` roots symbols referenced from bootstrap bodies, so the
handoff target is emitted. The console write goes through a per-arch
`putc` named raw block (store width differs per UART: MPS2 wants byte
stores, the virt 16550 a full-width store).

`brievc build <file> --all-targets` builds one source for EVERY
`[target.*]` profile in `folio.toml` in a single invocation — a profile
may carry `triple`, `linker_script`, and `entry` (the bootstrap bad
symbol) as per-target overrides of the CLI defaults. One command → all
binaries (`bin/<profile>/…`), each booting its family's prologue.

## Interpretation B — `.bv` typed calls to `.bad` primitives

The full chain: `.bv` code calls a `.bad` primitive as a typed,
contract-checked function.

```briev
bad boot_putc(c: Int) -> Int [result == 1] {
    mov r0, c
    jmp putc          // tail-call the per-arch named raw block
}

defn banner() -> Int { term boot_putc(66); }   // typed .bv call
```

The `.bv` author declares the typed surface with a `bad fn` (SPEC
§20 `bad` declaration — compiled through the bad backend, declared in
LLVM); the `.bad` file provides the per-arch body as a named raw block.
Contract rules and the ABI are the honest parts:

- **Param binding**: a non-bootstrap `bad` fn's params bind at ABI
  register index 1 — the `.bv` call passes `%state` first (a1/x1/w1/…).
- **Tail-call**: a frameless `bad` fn must TAIL-call (`jmp`, never
  `call`) so it does not clobber the return register — the inner raw
  block returns directly to the `.bv` caller.
- **Stack**: a bootstrap bad owns the machine entry; it must set
  `sp` from `_stack_top` before calling `.bv` code that uses frames.
- **Symbols**: the `bad` fn references the `.bad` symbol by name; the
  bootstrap object's import provides it (the label is global). Import
  the same `.bad` into BOTH objects and you get duplicate symbols — one
  owner.

`examples/bad/typed_boot.bv` is the end-to-end proof: bootstrap →
`.bv` defn → `bad` fn → per-arch `putc`, QEMU-verified printing "BAD".

## Boot sectors (`--raw-bin` + `int`)

`int N` is the portable BIOS software-interrupt op (`int $N` on x86_64;
other targets get the loud capability error). A flat boot image is
`brievc bad file.bad --target x86_64 --raw-bin --no-link`: objcopy flattens
the object (no link — 16-bit relocs cannot link in a 64-bit ELF). A
512-byte MBR with the 0x55AA signature boots under SeaBIOS. For images
that need section merging (a multiboot header in `.text`), plain
`--raw-bin` links first then flattens.

QEMU-verified: `examples/bad/boot_mps2.bv` boots the MPS2-AN385
(Cortex-M3) with no `startup.S` and no compiler `_start`, printing through
the CMSDK APB UART. `examples/bad/boot_rv64.bv` boots QEMU virt the same
way on riscv64 (PMP grant + UART). thumb/arm assembly uses clang's
integrated assembler and ld.lld when the `arm-none-eabi` binutils are
absent (documented fallback, never a silent pass).

## Disk loading (`std/bad/disk.bad`)

`std/bad/disk.bad` provides the bootstrapper's "load a kernel" step. The
portable `load_image src, dst, len` defn is a copy loop (universal ops —
inlined at invocation); the SOURCE differs per target: x86_64 real-mode
has a `read_sectors` raw block (BIOS INT 13h), while riscv64/aarch64/
thumb load an already-in-RAM image (qemu `-kernel`). Real AHCI/NVMe
drivers are out of scope — the abstraction is the shared copy primitive
over per-arch raw disk/MMIO sources.

## CSR access (riscv64 M-mode)

`csrr d, csr` / `csrw csr, s` / `csrs csr, s` / `csrc csr, s` read/write/
set/clear a named CSR (`mcause`, `mepc`, `mtvec`, `mscratch`, `mie`,
`mstatus`, `pmpaddr0`, `pmpcfg0`, …); `mret` returns from M-mode trap.
The CSR name is a symbol operand — it substitutes literally. riscv64-only
rows: other targets get a loud capability error (no such registers),
never a silent pass. These are the ops the rv64 kernel bootstrap's `Asm#`
one-liners lower to.

## Raw binary output (`--raw-bin`)

`brievc bad file.bad --raw-bin` and `brievc build ... --raw-bin` extract
the flat loadable image (`objcopy -O binary`) from the linked ELF — the
boot-sector / firmware blob a bootloader would load. `boot_rv64.bin`
loads directly in QEMU `-kernel` and boots standalone. riscv64 bare-metal
objects assemble `-mabi=lp64` soft-float to match the `.bv` side's ABI.

The two-stage pattern (`examples/bad/boot_stage1.bv`) shows a bootloader
that does machine setup then CALLS a `kernel` routine in the same image
— the load-and-handoff bootstrapper, verified from the flat `.bin`.

### x86 multiboot boot (`boot_plus_x86.bad`)

`tests/bare/qemu-x86-multiboot-bad.sh` boots a pure `.bad` multiboot
image and asserts the banner. Two QEMU constraints shape it:

- QEMU's loader (`hw/i386/multiboot.c`) only takes **multiboot1**.
- It rejects ELF64 (`Cannot load x86-64 image, give a 32bit one`), so a
  64-bit kernel must use the multiboot1 **a.out kludge** (flags bit 16):
  the 32-byte header carries `header_addr`/`load_addr`/`entry_addr` and
  the image is a flat `--raw-bin` binary. `lib/targets/multiboot-x86_64.ld`
  places `.text` at 1 MiB so the header lands at flat offset 0.

The 32-bit prologue prints `Briev` over COM1, builds identity page
tables in `.data`, switches to long mode, and jumps to a symbolic 64-bit
body that prints `R64` and parks — proving both the boot path and the
assembly+ lowering. `lgdt` needs a **6-byte pseudo-descriptor**
(`.word limit; .long base`), not the GDT entries themselves.

Port I/O uses the `outb` / `inb` core ops (x86_64 only; other families
get the loud capability error). They pin the hardware's `%al`/`%dx`, so
the rows stage both and disclose the clobber.

## The acknowledge tier — predicting, not blocking

`.bad` **predicts** probable errors and lets the author **veto loudly**.
A `^` / `^^` / `^^^` prefix on an instruction line silences W-tier
warnings for its scope; `^^^` also overrides predicted errors. Nothing
blocks — a prediction is always surfaced, acknowledged ones print as info
under `--trace-lowering` (never silent).

```
^ mov r5, 1               // ack probable warnings on this instruction
^^ mov r5, 1; call f      // ack the whole `;`-separated line
^^^ mov r5, 1             // full authority: predicted errors too
^ W1 mov r5, 1            // ack only W1 (explicit name)
^ack W1 mov r5, 1         // keyword tail — future: ^seq, ^vol, ...
```

- Caret count = scope: 1 Instr, 2 Line, 3 Override. The keyword tail is
  the future-expansion slot — the grammar is open after `^`.
- **Three tiers**: hardware capability (no imm form, unmapped register)
  and author-declared contracts (`[rN preserved]`, `[frame: N]`) are
  NEVER ack-able — `^^^` overrides only what the *compiler concluded*,
  never what the *hardware forbids* and never what the *author declared*.
- **W1** caller-saved live across `call` · **W2** branch-path push/pop
  imbalance · **W3** `ret` with sp delta · **W5** defn-inlined `ret` · **W6** unresolved local
  label.
- **Stale markers can't rot**: an ack naming a warning that never fired
  is a loud error.
- Recorded, never silent: `--trace-lowering` prints acknowledged warnings
  as info with the line noted — the author's conscious disagreement is
  auditable and greppable.

## Cross-target verification

The [scalar reference tests](../../tests/bad_scalar_reference.rs) decode the
same parsed source independently of the lowering recipes. They cover one
straight-line leaf with r0–r2, integer literals, mov, add, sub, mul and ret.
Only the 64-bit result in r0 is observed. Undefined reads and unsupported
effects fail. This test model cannot verify flags, arbitrary register
preservation, memory effects or script semantics.

Run `cargo test --locked -p briev-compiler --test bad_scalar_reference` for
model checks and the native Linux x86-64 comparison. Add `-- --include-ignored`
to require AArch64 and RV64 Linux cross GCC, static sysroots and QEMU user
emulation. The C caller compares all 64 bits. In particular 256 and zero
would be indistinguishable as process exit statuses. Direct subtraction
over the right operand is checked as a strict refusal on x86-64 and executed
on the other two targets. A version using a spare register runs on all three.

`brievc bad --run` executes the linked binary — natively on the host
family, under `qemu-<family>` (with the gnu sysroot when present)
otherwise. The cross toolchains come from the `cross_as`/`cross_ld`
rows; tests probe availability and skip with a printed note when a
toolchain is absent — never a silent pass. aarch64 `addr` rides
`adrp + add :lo12:` (full range, PIC-safe).

## Error doctrine

Every failure is loud with what/why/fix: unknown mnemonic (names the core
set), arity mismatch, missing target lowering (points at the config row or
the `family:` gate), no free immediate-materialization scratch, unmapped register (lists
the targets that have it), unprovable contract (states the property that
blocks it). No silent remaps, no silent substitutions.

## Implementation map

| Piece | Location |
|---|---|
| AST | `src/ast/bad.rs` |
| Parser | `src/parser/bad.rs` |
| Config registries | `src/backend/bad/registry.rs` + `config/bad-isa.dbvl` + `config/bad-registers.dbvl` + `config/bad-portability.dbvl` |
| Comptime evaluator | `src/backend/bad/comptime.rs` |
| Lowerer | `src/backend/bad/lower.rs` |
| Portability Ledger | `src/backend/bad/portability.rs` + `docs/architecture/bad-portability-ledger.md` |
| Stdlib | `std/bad/string.bad` |
| Contract proofs | `src/backend/bad/contracts.rs` |
| Entry + assembler path | `src/backend/bad/mod.rs`, `brievc bad` in `src/main.rs` |
| Target routing | `BackendKind::Bad` + `.bad` row in `config/targets.dbvl` |

To undo: delete those files, revert `BackendKind::Bad`, the targets row,
and the doc sections.

## GPU targets — the `ptx` family (2026-10-01)

Plan: `docs/plans/2026-10-01-bad-ptx-family.md` (decision: `.bad` is the
primary kernel-level GPU escape; `Asm#` stays CPU/LLVM — see
`primitive-coverage.md` gap #1). A `spirv` family is **future, not
implemented**: SPIR-V assembly text is SSA-id/type-explicit, a poor fit
for the line-oriented dialect; the derived SPIR-V emission owns the
Vulkan lane. An explicit `--backend ptx` accelerator build uses the same
override path. An explicit `--backend vulkan` build lowers only the
portable node and leaves the authored PTX body outside that build. The
default `.abv` package can include both images.

### Authoring

```text
bad<ptx> scale(state: Ptr) -> Int [true] {
    .blockthreads 64
start:
    rdctaid r2
    mul r2, r2, 64
    rdtid r3
    add r2, r2, r3
    jge r2, 1024, done
    mul r4, r2, 4
    add r5, r1, 4144        // res base + i*4
    add r6, r1, 0          // a base + i*4
target ptx:
    ld.global.f32 %fs1, [%rd6]
    st.global.f32 [%rd5], %fs1
end target
done:
    ret
}
```

(Working fixture: `examples/gpu/bad_override.abv`; device gate:
`benchmarks/bad_ptx_gate.sh` — both lanes, exact equality.)

- The fn name must equal an accel node's name — that is the BRIDGE KEY:
  the compiled unit replaces the node's CUDA-lane image (the derived
  SPIR-V emission keeps serving the Vulkan lane, exactly the dual-image
  contract).
- The family emits the module header (`.version 8.0 / .target sm_86 /
  .address_size 64`) and `.visible .entry main` ALWAYS — the device
  drivers hardcode the entry name `main`; the fn name is bridge
  metadata, not the cubin entry.
- Kernel ABI (first slice): exactly one `Ptr` param — `.param .b64
  <name>`, prologue `ld.param.b64 %rd1, [<name>];`, the name bound to
  `%rd1`. Other signatures error loudly naming the ABI.
- Registers are PTX VIRTUAL registers: dialect registers lower to fresh
  vregs by width class (Int/Ptr → `%rd<N>`, Float → `%f<N>`, predicates
  → `%p<N>`); ptxas allocates. No physical mapping rows — this is the
  documented divergence from the CPU families.
- Geometry: `.blockthreads <N>` / `.sharedbytes <N>` directives
  (defaults 64 / 0); the bridge carries them into the kernel desc.
- Portable core ops are `bad-isa.dbvl` `ptx:` data rows (D26: adding a
  primitive is a data row); anything beyond is a `ptx:` row inside a
  `target ... end target` block — the raw escape, author owns fallout.
  Target blocks need no default row: a ptx-only block is a loud capability
  error on every other family, which is the point.
