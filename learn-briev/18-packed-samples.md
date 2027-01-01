# Unpack a signed sample in portable assembly

A sensor packs its reading into the low 16 bits of a register. The upper bits hold status flags. You receive `0x123480ff`. Is the reading positive or negative?

The sensor uses signed two’s complement. Bit 15 is set, so the reading is negative. Discard the status bits and copy bit 15 into every higher position. That operation is **sign extension**.

## Predict the result

Try all four ways of reading the same register. The suffix chooses a byte (8 bits) or a halfword (16 bits). The prefix chooses zero fill or sign fill.

| Instruction | Bits kept | Decimal result |
| --- | --- | ---: |
| `zextb r0, r0` | `0xff` | 255 |
| `sextb r0, r0` | `0xff` | −1 |
| `zexth r0, r0` | `0x80ff` | 33023 |
| `sexth r0, r0` | `0x80ff` | −32513 |

The first operand receives the result. Reusing the source register is legal. The result fills 32 bits on Thumb and 64 on x86-64, AArch64, RV64 and PTX.

## See the machine instructions

Save this as `sample.bad`. The caller supplies the packed word in `r0` and a mask in `r1`.

```bad
section .text
global unpack_sample
unpack_sample:
    sexth r0, r0
    and r0, r1, r0
    ret
```

From a built Briev checkout, run each command and inspect `sample.s` before the next command replaces it.

```sh
target/release/brievc bad sample.bad --target x86_64 --emit-asm
target/release/brievc bad sample.bad --target riscv64 --emit-asm
```

On x86-64, look for `movswq` followed by `andq`. AND gives the same answer when you exchange its inputs. The compiler can keep the sample in place and skip a copy. Subtraction depends on input order. For `sub r0, r1, r0` on x86-64, choose a separate destination such as `r2` to preserve the right input.

On base RV64, the compiler first shifts left by 48 bits, discarding the status bits. An arithmetic right shift by 48 then replicates the sign bit. The same source expresses both implementations.

## Try it with names

In a separate label you can let the allocator choose registers.

```bad
read_byte:
    sextb sample, 255
    zexth result, sample
    ret
```

What is `result`? The first operation makes −1, with every bit set. The next keeps 16 ones and fills the rest with zeros, giving 65535. Change `sextb` to `zextb` and the result becomes 255. This example illustrates intermediate values. It makes no promise about the register holding the result on return.

For the original reading, try a mask of `0xff`. Only the lowest eight bits survive, so the final value is 255. To preserve the negative reading, use a mask with every bit set.

## Try a target block

Double the unpacked sample. Predict which line the compiler will choose
for x86-64 and which it will choose for AArch64.

```bad
double_value:
    target {
        add r0, r0, r0
        aarch64: lsl r0, r0, #1
    }
    ret
```

On x86-64 the portable default adds the sample to itself. On AArch64
the selected row shifts it left by one bit. Both turn −1 into −2.
Only one row runs. Try replacing `target {` with `target` and `}` with
`end target`. The generated instructions should stay the same.

## Change one width

In a separate Linux script, try this before looking at the assembly.

```bad
MOV(32, x86_64:64) sample, -1
endprogram sample
```

The first number is the fallback. On AArch64 and RV64 the low 32 bits
are ones and the top 32 bits are zero. On x86-64 all 64 bits are ones.
Both results exit with status 255 because Linux exposes only the low byte.
Use the assembly output to see the difference. A width list belongs to
one operation. Use a target block in a label or definition to replace a
whole instruction sequence.

## Try a width on its own

Save [triple.bad](../examples/bad/triple.bad) in a scratch directory.
On Linux x86-64, run the following commands there.

```bad
MOV cargo, 6
MUL cargo, 3
endprogram cargo
```

```sh
brievc bad triple.bad --target x86_64-unknown-linux-gnu --run
echo "$?"
```

MOV gives the name `cargo` its first value. MUL reads that six, multiplies
it by three and writes eighteen back to the same name. The last line
chooses the result. Remove it and the script finishes with status zero.

Now replace the body with these lines. Predict the value of `cargo` first.

```bad
beginprogram
    MOV.8 cargo, 255
    ADD.8 cargo, 1
endprogram cargo
```

Eight bits hold 0 through 255. Adding one carries into the ninth bit,
which ADD.8 discards. The register now holds zero. Change only ADD.8
to ADD and the register holds 256. Why does the shell still print zero?
Linux reports just the low eight bits. Use `--emit-asm` to inspect where
the narrow version clears the upper bits before handing off to Linux.

## Turn the calculation into a function

What should the final value be if you triple six and then add the original
six? Try this in a fresh script.

```bad
defn triple(value) {
    MUL value, 3
    RET value
}

MOV cargo, 6
MOV total, triple(cargo)
ADD total, cargo
endprogram total
```

The result is 24. The parameter holds a copy of six. MUL changes that copy
to eighteen, RET supplies it to MOV, and the original cargo still holds six.

Open [the smaller example](../examples/bad/triple_function.bad) and run
`brievc bad triple_function.bad --target x86_64-unknown-linux-gnu --emit-asm`
from its directory. Find the multiplication in the entry code. With
`MOV cargo, INLINE triple(6)` the compiler must keep the calculation there.
Change that line to `MOV cargo, CALL triple(6)` and inspect the output again.
Now find the call, the multiplication inside a separate function and the
return instruction. All three versions deliver eighteen. On AArch64 the
call instruction is spelled `bl`.

## Keep a value across a call

Open [pinned-cargo.bad](../examples/bad/pinned-cargo.bad). Predict the
result before you run it. The fee function returns ten in R0. What happens
to the 42 already there?

```bad
MOV cargo, 42
pin cargo = R0
MOV extra, CALL fee(6)
pin cargo(R5, x86_64:rsi, aarch64:x7, riscv64:a6)
ADD cargo, extra
unpin cargo
endprogram cargo
```

Use the complete file so the compiler can see the definition of fee.
The caller saves 42, captures ten, then restores 42. The next pin moves
42 to the selected register. Adding ten gives 52. Releasing the pin lets
the compiler choose where to keep 52. Try replacing the second pin with
`pin cargo = R5`. Compare the assembly and the exit status on each CPU.

### Borrow a register

In [scoped-cargo.bad](../examples/bad/scoped-cargo.bad), what will the
program return when it reads R1 after the closing brace?

```bad
pin cargo = R1
MOV cargo, 40
pin cargo(R5, aarch64:x19, riscv64:s2) {
    ADD cargo, 2
}
endprogram R1
```

The inner pin moves 40 out of R1. The addition happens in R5 on x86-64,
x19 on AArch64 or s2 on RV64. While cargo lives there, the compiler can
use R1 for another value. The brace puts cargo back into R1 with its
**current** value, 42. Try moving the addition past the brace and compare
which register the addition writes.

### Follow both paths

A shipment of at most 20 units goes straight to pricing. Larger shipments
get two extra units first. Predict the result of
[branch-cargo.bad](../examples/bad/branch-cargo.bad) with 40, then with 12.

```bad
MOV cargo, 40
JLE cargo, 20, price
pin cargo = R5
ADD cargo, 2
price:
unpin cargo
MUL cargo, 3
endprogram cargo
```

Read `JLE` as “jump if less than or equal”. With 40, the comparison is
false, so the CPU executes the next instruction. Cargo reaches the label
in R5 with 42 units. With 12, the jump skips both the pin and addition.
The label marks where the two paths meet. The release lets the compiler
choose a register on either path. Multiplication gives 126 or 36.

Try removing the release. The compiler now needs a decision about where
cargo belongs. Replace it with `pin cargo = R1` and return `R1`. Both
prices should stay the same. Try 20 to check the equality case.

### Carry a total around a loop

Four crates weigh 4, 3, 2 and 1 units. In
[loop-cargo.bad](../examples/bad/loop-cargo.bad), predict the values of
`remaining` and `total` the second time the CPU reaches `load:`.

```bad
MOV remaining, 4
MOV total, 0
load:
unpin total
JZ remaining, done
pin total = R1
ADD total, remaining
SUB remaining, 1
JMP load
done:
endprogram total
```

On the first visit, remaining is 4 and total is 0. The jump on zero
falls through. We add 4 in R1 and subtract 1 from the counter. The
backward jump takes us to the label, so both MOVs run only once.
On the second visit, remaining is 3 and total is 4. Releasing the pin
keeps those 4 units. The first visit had no pin to release, which is
allowed at a loop header. The last visit has remaining 0 and total 10.

Try starting at 0. The test skips every addition. Move the test below
the addition and consider which operations would now execute once.

### Borrow a register inside a helper

Predict what reaches R1 in [helper-cargo.bad](../examples/bad/helper-cargo.bad).
The helper doubles a copy of the input. The caller adds that weight to
the original cargo. Follow the jump carefully. It skips a closing brace.

```bad
defn weigh(units) {
    pin units = R1
    pin units(R3, aarch64:x19, riscv64:s2) {
        MUL units, 2
    }
    RET units
}
pin cargo = R1
MOV cargo, 14
pin cargo = R2 {
    MOV weight, CALL weigh(cargo)
    ADD cargo, weight
    JGE cargo, 40, ready
    ADD cargo, 1
}
ready:
endprogram R1
```

The caller moves 14 from R1 to R2. Inside weigh, units starts at 14 and
doubles to 28. The helper uses R3 on x86-64, x19 on AArch64 or s2 on
RV64 for the multiplication. Its closing brace returns 28 to its own R1.
The caller still has 14 in R2. Adding 28 gives 42, so JGE jumps to
ready. Leaving the scope puts the updated 42 back into the caller's R1.

Change 14 to 10. The sum is now 30, so the CPU executes the extra ADD
and reaches the closing brace with 31. Replace CALL with INLINE and
compare both results again.

### A helper that calls another helper

In [nested-cargo.bad](../examples/bad/nested-cargo.bad), invoice visits
six crates. Predict how many times the CPU enters charge and where it
resumes after each RET.

```bad
defn charge(weight) {
    MUL weight, 2
    RET weight
}
defn invoice(count) {
    MOV total, 0
next:
    JZ count, paid
    MOV amount, CALL charge(count)
    ADD total, amount
    SUB count, 1
    JMP next
paid:
    RET total
}
MOV bill, CALL invoice(6)
endprogram bill
```

The first charge returns 12. Execution resumes at ADD inside invoice.
The remaining charges are 10, 8, 6, 4 and 2. At zero, JZ skips to paid
and the second RET returns the total of 42 to the entry. Try invoice(0)
to see the path that makes no calls to charge.

Replace `CALL invoice(6)` with `INLINE invoice(6)`. The loop now sits
in the entry. The explicit CALL to charge still runs six times. Try
`invoice(6)` without either keyword. The compiler now compares
the cost of keeping that loop in the entry with calling a separate function.
Use an explicit keyword when the boundary itself matters.

### When does sharing pay off?

In [call-choice.bad](../examples/bad/call-choice.bad), weigh runs seven
arithmetic instructions on each of three inputs. Its results are 10, 14
and 18. Predict whether the compiler will copy the body three times or
share it, then compare the first trial on two targets.

```sh
brievc bad --portability --calls examples/bad/call-choice.bad --target aarch64
brievc bad --portability --calls examples/bad/call-choice.bad --target riscv64
```

With the current lowerers both start at 55 points. Sharing scores 53 on
AArch64 and 57 on RV64. Lower wins, so AArch64 calls and RV64 inlines.
Both programs still return 42. The points estimate code and stack costs.
They cannot tell you how many cycles the program takes on your CPU.
Try adding INLINE to one invocation and see what happens to the other two.

### What lives at an address?

```bad
import std.io
data {
    const message.utf8z = "Hi, π!\n"
}
beginprogram
    CALL write(message.addr, message.bytes)
endprogram 0
```

Predict the length before you run this. Six single-byte characters and
the two bytes of π make eight payload bytes. The trailing zero occupies
a ninth byte. Change `message.bytes` to `message.size` and inspect the
output with `od -An -tx1` to see the extra zero. A pointer alone carries
neither count.

Now try [upper.bad](../examples/bad/upper.bad). A read fills at most 4096
bytes. Suppose it returns three for the input `aπ`. LOAD.8 reads 97 at the
cursor. Subtracting 32 gives 65, and STORE.8 writes A into the same byte.
The two bytes of π are outside the lowercase ASCII range. Advancing the
cursor by one visits each of them without changing either. Why does the
write use the count returned by read instead of the full buffer size?

Try changing the two comparison limits to 65 and 90 and replacing SUB
with ADD on the byte. You now have a lowercase filter. Keep the loop that
retries the unwritten suffix when a write returns a short count.

### Find a price in memory

In [inventory.bad](../examples/bad/inventory.bad), a stock line has an
8-bit aisle, a 32-bit price and a 16-bit quantity. How many bytes do you
skip to reach the next line?

| Byte offsets | Contents |
| --- | --- |
| 0 | Aisle |
| 1–3 | Padding before the four-byte price |
| 4–7 | Price |
| 8–9 | Quantity |
| 10–11 | Padding before the next record |

The fields contain seven bytes of information. The processor can read the
price at a multiple of four because every line starts on a four-byte
boundary. Each record occupies 12 bytes. That distance is its *stride*.

```bad
struct Stock {
    aisle.8
    price.32
    quantity.16
}
data {
    inventory: Stock[3]
}
MOV index, 1
STORE.32 inventory[index].price, 5
LOAD.32 result, inventory[index].price
endprogram result
```

The second price lives at byte 16. Start at `inventory.addr`, skip one
`inventory.stride`, then add `Stock.price.offset`. Try returning the
offset or `Stock.size` instead of result. Now move price to the first
field and predict both answers before running it again.

The full program uses an unsigned JHS before each iteration. A register
can hold any bit pattern. An index of 3 would already be past the last
line. Guard it before reading or writing. Try changing the third price
from 7 to 8. Why does the total rise by three?

### Read a sprite without opening a file at runtime

In [sprite.bad](../examples/bad/sprite.bad) each byte represents eight pixels.
The native compiler copies the file into read-only storage.

```bad
data {
    align 8 const arrow = embed "assets/arrow.sprite"
}
MOV row, 2
LOAD.8 pixels, arrow[row]
endprogram pixels
```

Row numbering starts at zero. The third row is `00111100`, so the program
returns 60. Try row 4 and predict the result. Alignment moves the beginning
of the sprite while adjacent rows stay one byte apart. Keep the index below
`arrow.units`, which is eight here.

Run `brievc bad --portability --calls examples/bad/sprite.bad` to see the
file length and digest. Compare the assembly from `--target x86_64` and
`--target riscv64`. Look for the index inside the x86 load and a separate
addition before the RV64 load.

### Ask Linux for the time

```bad
import std.system
data {
    stamp.64[2]
}
beginprogram
    MOV status, CALL monotonic(stamp.addr)
    JNZ status, done
    LOAD seconds, stamp[0]
    LOAD nanos, stamp[1]
done:
endprogram status
```

The return register carries the status. Linux writes the two parts of the
timestamp into the buffer you supplied. The branch skips both loads on error.
Run [clock.bad](../examples/bad/clock.bad) to compare two readings across
`CALL sched_yield()`. Why compare seconds first? The nanosecond field starts
over every second. A yield can return immediately, so equal readings are valid.

### Inspect a hardware barrier

```bad
import std.hardware
data {
    value.64
}
STORE value[0], 42
fence()
LOAD result, value[0]
endprogram result
```

Compare the generated assembly for the three Linux targets. Find `mfence`,
`dsb sy` or `fence iorw, iorw` between the store and load. This single-thread
example returns 42 even if you remove the fence. It teaches where the
instruction lands. A fence alone does not make a shared increment atomic.

### Predict a cache hint

[cache-hints.bad](../examples/bad/cache-hints.bad) stores 19 and 23 in
two slots 64 bytes apart. While working on the first, the program suggests
bringing the second closer to the CPU. The sum must still be 42 if the
processor ignores every hint.

```bad
import std.hardware
data {
    align 64 slots.64[16]
}
HAS supported, PREFETCH.L2
PREFETCH.L2 [slots.addr + 64]
endprogram supported
```

Predict the exit status for each target. The x86_64 and AArch64 profiles
have an L2 hint, so both return 1. Baseline RV64 returns 0. Inspect the
decision with `brievc bad --portability --calls examples/bad/cache-hints.bad --target riscv64`.

Now put `REQUIRE` before the prefetch instruction. RV64 rejects the program
at compile time. On x86_64 the compiler emits PREFETCHT1. Whether a future
load actually runs faster needs measurement on the intended machine.

### Let the running machine decide

```bad
import std.hardware
data {
    align 64 slots.64[16]
}
HAS.runtime supported, PREFETCH.write
DISPATCH PREFETCH.write [slots.addr + 64]
STORE slots[8], 42
LOAD result, slots[8]
endprogram result
```

Which instruction changes the answer? Only STORE changes the data.
DISPATCH may skip the hint entirely. On AArch64 the compiler already
knows the instruction is available. On x86_64 it checks CPUID. On RV64
it asks Linux whether Zicbop is available.

Try returning `supported` instead. Compare that answer with plain HAS
on the same machine. The baseline can say zero even when the running
CPU supports the extension. Remove the query if you only need the hint.
DISPATCH makes its own decision, and probing twice can cost more than
the memory access. See [runtime-prefetch.bad](../examples/bad/runtime-prefetch.bad).

### Add four pairs at once

```bad
import std.simd
data {
    points.32[4] = [0xffffffff, 2, 10, 19]
    const awards.32[4] = [1, 3, 5, 23]
}
ADD.4x32 [points.addr], [points.addr], [awards.addr]
LOAD.32 score, points[3]
endprogram score
```

Predict all four scores before running this. Each lane holds 32 bits and
wraps independently. The first pair sums to zero. Does the carry change
the second score? Read back `points[1]` to check. The four results are
0, 5, 15 and 42.

[packed-add.bad](../examples/bad/packed-add.bad) doubles the lane count.
Remove DISPATCH and compare the emitted assembly. Baseline x86_64 uses
two 128-bit additions. DISPATCH lets a compatible machine select one
256-bit addition after a feature check. RV64 computes each pair separately.
Try REQUIRE instead of DISPATCH to see why a portable result can be
available even when a single instruction cannot produce it.

### Keep a snapshot

Suppose you need twice each sample but only have a table of triples.
Keep the original values and subtract them from the triples.

```bad
import std.simd
data {
    samples.32[4] = [3, 5, 7, 21]
    const scale.32[4] = [3, 3, 3, 3]
}
LOAD.4x32 original, [samples.addr]
MUL.4x32 scaled, original, [scale.addr]
SUB.4x32 scaled, scaled, original
STORE.4x32 [samples.addr], scaled
LOAD.32 last, samples[3]
endprogram last
```

The last lane starts at 21. MUL produces 63 and SUB replaces it with
42. Try reversing the last two inputs of SUB. What happens when a
32-bit lane goes below zero? Try changing the operation to XOR to see
which bits differ between the triple and the original. AND keeps bits
set in both, while OR keeps bits set in either.

A vector name holds a snapshot. Changing the array after LOAD leaves
the snapshot intact. Try compiling [this example](../examples/bad/vector-values.bad)
with `brievc bad --portability --calls examples/bad/vector-values.bad --target aarch64`.
Follow the register holding the original through MUL and SUB. Now insert
`MOV spare, 0` between those operations. The compiler can move that
independent assignment after the calculation. Check that the original
still lives in a register. Now try `LOAD.32 spare, samples[0]` instead.
The scalar memory read splits the sequence, so the compiler keeps
the snapshots in private memory. Both programs return 42.

What if too many snapshots are live at once? Look for `spill` in the
ledger. It means the compiler saved a vector on the stack to free a
register. A later `reload` reads that value back from the same offset.

### Carry a vector around a loop

Open [vector-loop.bad](../examples/bad/vector-loop.bad). The last
position starts at 12 and advances by 10 each tick. Predict its value
after three ticks, then run
`brievc bad examples/bad/vector-loop.bad --target x86_64 --run`.

Change the initial tick count to zero. The first jump goes straight
to STORE, so the answer is 12. With one tick it is 22 and with three
it is 42. Why must the first LOAD come before the zero check?

Use `--portability --calls` to follow the position register through
the loop. On x86_64 and AArch64 the ledger marks it as fixed. The same
register holds the updated position the next time ADD executes.

Compare the helper line numbers on the two LOAD entries. They match
because the compiler can run both loads together. Why does ADD get
its own helper? With zero ticks the jump skips ADD entirely.

When many vectors must survive a jump, look for a name next to
`spill` and `reload`. That value has a private slot that survives
the jump. Other values can stay in registers.

### Seven samples, four lanes

What happens to the last three positions when a group holds four?
Try [vector-tail.bad](../examples/bad/vector-tail.bad).

```bad
import std.simd
data {
    positions.32[7] = [1, 2, 3, 4, 5, 6, 12]
    const speeds.32[7] = [2, 4, 6, 8, 10, 12, 30]
}
MOV count, positions.units
ADD.nx32 [positions.addr], [positions.addr], [speeds.addr], count
LOAD.32 last, positions[6]
endprogram last
```

The `n` in `.nx32` means the last operand supplies the element count.
Here `positions.units` is 7. Its byte size is 28. On x86_64 and AArch64
one group handles the first four additions. Three scalar additions
finish the tail, including 12 + 30. RV64 performs seven scalar additions.

Replace `positions.units` with 4. The last position now stays at 12.
With 0, the operation leaves every position untouched. With 8, the
runtime check stops the program before any write. Putting 8 directly
in the ADD instruction lets the compiler catch it at compile time.

For an in-place update, use the same starting address as an input.
If you shift the destination forward by one element, the next iteration
reads the value just written. This matters when you expect a snapshot.

### Turn a row of deliveries into one total

Each entry tells you how many crates arrived in a delivery. How many
crates arrived altogether? A reduction combines the entries into a
single register. The delivery list stays intact.

```bad
import std.simd
data {
    const crates.32[7] = [3, 5, 7, 9, 2, 6, 10]
}
REDUCE.ADD.nx32 total, [crates.addr], crates.units
endprogram total
```

The first four entries give 24. The remaining three add 18, so the
program returns 42. Try replacing `crates.units` with 4, then 0.
A sum of zero deliveries is 0. What should a product of zero factors be?

Try `REDUCE.MUL.nx32` with count 0, then 2. Starting at 1 lets the first
factor keep its value, so the answers are 1 and 15. Both arithmetic
operations keep the low 32 bits. You can also combine flags with AND,
OR or XOR. An empty AND starts with every bit set, OR and XOR start at 0.

### Move only the carts with a green signal

Each cart has a position, a speed and a signal. A zero signal keeps
the cart still. Predict which positions change before you run this.

```bad
import std.simd
data {
    positions.32[7] = [1, 2, 3, 4, 5, 6, 12]
    const speeds.32[7] = [2, 4, 6, 8, 10, 12, 30]
    const green.32[7] = [1, 0, 1, 0, 0, 1, 1]
}
MASK.ADD.nx32 [positions.addr], [positions.addr], [speeds.addr], [green.addr], positions.units
LOAD.32 last, positions[6]
endprogram last
```

The positions become `[3, 2, 9, 4, 5, 18, 42]`. Try changing the last
signal to 0. The last cart stays at 12. Change it to 2 and the answer
is 42 again. Any nonzero word enables the entire addition.

The count still includes stopped carts. The processor needs their
signals, but skips their input and output data. With a separate output
array, a disabled lane keeps whatever was already in that output slot.

### Find the speeding carts

The previous example supplied the mask. Now let the program decide
which carts need braking. Predict what happens to the second cart,
whose speed equals its limit.

```bad
import std.simd
data {
    speed.32[7] = [8, 12, 19, 20, 7, 4, 45]
    const limit.32[7] = [10, 12, 15, 21, 7, 5, 42]
    const brake.32[7] = [2, 2, 4, 3, 1, 1, 3]
    fast.32[7]
}
CMP.GT.nx32 [fast.addr], [speed.addr], [limit.addr], speed.units
MASK.SUB.nx32 [speed.addr], [speed.addr], [brake.addr], [fast.addr], speed.units
LOAD.32 last, speed[6]
endprogram last
```

GT means strictly greater than. Only the third and seventh carts are
speeding. Their mask words become `0xffffffff`, and the others become
zero. After braking, the speeds are `[8, 12, 15, 20, 7, 4, 42]`.
Change GT to GE and load `speed[1]`. The second cart now slows to 10.

Why set all 32 bits for true? Try AND with the speed and mask arrays.
Every bit of a selected speed survives. A mask of 1 would keep only the
lowest bit.

Use GT for signed values and HI for unsigned values, just like JGT and
JHI. For example, `0xffffffff` is −1 under GT and 4,294,967,295 under
HI. Only HI considers it greater than zero.

### Give every cart the same speed limit

When every cart has the same limit, write the number once. The compiler
reuses it for each comparison. This is called broadcasting.

```bad
import std.simd
data {
    speed.32[7] = [8, 12, 19, 20, 7, 4, 45]
    const brake.32[7] = [2, 2, 4, 3, 1, 1, 3]
    fast.32[7]
}
CMP.GT.nx32 [fast.addr], [speed.addr], 42, speed.units
MASK.SUB.nx32 [speed.addr], [speed.addr], [brake.addr], [fast.addr], speed.units
LOAD.32 last, speed[6]
endprogram last
```

Only the last cart exceeds 42. It slows from 45 to 42. Change the
threshold to 45. The comparison is strict, so the last cart stays at 45.

For a limit that changes while the program runs, put `MOV cap, 42`
before the comparison and replace `42` in the comparison with `cap`.
The brackets matter. `cap` supplies one number. `[cap]` treats that
number as an address and reads a different word for each cart.

### Accelerate together and brake selectively

Every cart gains two units of speed. Only carts over 42 after that
increase lose three. Predict the final speed of the last cart.

```bad
import std.simd
data {
    speed.32[7] = [8, 12, 19, 20, 7, 4, 43]
    fast.32[7]
}
ADD.nx32 [speed.addr], [speed.addr], 2, speed.units
CMP.GT.nx32 [fast.addr], [speed.addr], 42, speed.units
MASK.SUB.nx32 [speed.addr], [speed.addr], 3, [fast.addr], speed.units
LOAD.32 last, speed[6]
endprogram last
```

The last cart goes from 43 to 45 to 42. The first goes from 8 to 10
and stays there. Change the starting speed of the last cart to 40.
It reaches 42, so the strict comparison leaves the brake off.

Try inserting `MOV brake, 3` before the subtraction and replacing
`3` in that instruction with `brake`. The same amount applies to every
enabled lane. For a different amount per cart, use a bracketed array
address as in the previous exercise.

### Follow one scalar through several operations

A pipeline passes one result to the next operation. Read this one from
top to bottom. What number enters XOR?

```bad
MOV crates, 3
code = crates
    |> ADD 2
    |> MUL 8
    |> XOR 2
endprogram code
```

Three plus two gives five. Multiplying by eight gives 40. XOR with 2
toggles bit one, giving 42. The inline form is
`code = crates |> ADD 2 |> MUL 8 |> XOR 2`.

The destination changes only at the end. With `MOV x, 8` followed by
`x = 20 |> SUB 3 |> SUB x`, the last stage subtracts the old 8 from
17, giving 9. Try replacing the last stage with `|> SUB 1`.

Use ADD, SUB, MUL, AND, OR or XOR. For eight-bit wrapping, write
`x = 255 |> ADD.8 2 |> MUL.8 3`. The first result wraps to 1, so
the final value is 3. Keep the width the same throughout.

### Move five carts in one pass

Each cart has its own velocity. Double the new position of each cart.
Which operand is shared by all five carts?

```bad
import std.simd
data {
    position.32[5] = [1, 2, 3, 4, 12]
    const velocity.32[5] = [2, 3, 4, 5, 9]
}
[position] = [position]
    |> ADD [velocity]
    |> MUL 2
LOAD.32 last, position[4]
endprogram last
```

The last cart moves from 12 to 21, then doubles to 42. The brackets
read a different velocity at each index. The unbracketed 2 applies to
every cart. Both arrays have five 32-bit elements, so the compiler
knows when to stop.

Try changing the first line after the data block to
`[position], 4 = [position]`. The last cart now stays at 12.
Supply a count whenever you use a pointer register or unequal lengths.
Each lane finishes before the next one observes its changes.

### Keep stopped carts in place

Add a mask after the count. Which carts will skip all three stages?

```bad
import std.simd
data {
    position.32[5] = [1, 2, 3, 4, 12]
    const velocity.32[5] = [2, 3, 4, 5, 10]
    const moving.32[5] = [1, 0, 1, 0, 1]
}
[position], position.units, [moving] = [position]
    |> ADD [velocity]
    |> MUL 2
    |> SUB 4
LOAD.32 stopped, position[1]
LOAD.32 last, position[4]
ADD last, stopped
endprogram last
```

The second and fourth mask words are zero. Those carts keep their old
positions. The last cart moves to (12 + 10) × 2 − 4 = 40. Adding the
second cart’s unchanged position gives 42. Try changing its mask word
to 2. Any nonzero word enables the whole calculation, so the second
cart now moves to 6 and the result becomes 46.

The mask guards every stage, including the first load. You can use
more than two different inputs, here the velocity array, 2 and 4.
