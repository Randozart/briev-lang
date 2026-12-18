# Writing an ABV kernel

A counted node describes a work set. With `i` starting at zero, `[i < N][i == N]`
and a unit increment describe `N` work items. A `foreach` inside the node
belongs to that item's body. Its trip count does not increase the dispatch size.

The flat CUDA path maps one item to one thread. In the striped GEMV example,
the compiler emits 64 threads per block and computes the item index as
`blockIdx.x * 64 + threadIdx.x`. It launches enough blocks to cover the
count and guards the final block against out-of-range items. Other lowerings,
including cooperative reductions, can assign a block to each item. Block size
and mapping are properties of the emitted image. The
[`GetGlobalId#` fixture](../../examples/gpu/workid.abv) shows how to inspect a
physical device index when it matters.

## Choose a work set and a write address

Keep the counter and its progression explicit. Give each item a separate
destination such as `partial[i]` in a fixed-size device array. The compiler
checks whether it can prove write independence and lower the body's operations.
Reads can share input arrays. A subgroup collective such as `SubgroupFAdd#`
requires its participating lanes to reach the operation together. A host combine is useful when results span workgroups.

The [row GEMV](../../examples/gpu/gemv.abv) describes one logical item per row
and the [reduction](../../examples/gpu/reduce.abv) one per input stripe.
Each uses a serial loop in its source body. The CUDA backend can distribute the
work of an individual reduction across lanes.

## Byte ports for quantized work

Use `UInt8` or `Bit<8>` for raw unsigned byte tensors and `Int8` for signed
bytes (the `Byte` spelling is the unsigned alias in `std/types.bv`). The
native import exposes these elements as `Byte` and `Int8` host arrays
respectively, imports `std/types.bv` when a host uses a byte port, and keeps
the exact byte counts. A kernel can
cast a byte element to `Float` for accumulation; the SPIR-V path widens the
byte before the float conversion, and the CUDA path emits `ld.global.u8` or
`ld.global.s8`. Keep the loop step contiguous across lanes so each byte load
is coalesced. For example, `weights[row * K + step * 32 + lane]` lets a warp
read 32 adjacent bytes per step. The packed `Int[]` representation remains
available when a kernel needs a wider word.

## Coalesce the row-major loads

The [striped kernel](../../examples/gpu/gemv_striped.abv) describes four rows
of 64 columns, with 32 items per row. Item `i` computes row `i / 32` and lane
`i - row * 32`. At each tile, adjacent lanes in the row read adjacent matrix
and vector elements. Each writes one partial to `partial[i]`. The
[host example](../../examples/gpu/gemv_striped_host.bv) checks each partial
and then sums the 32 values per row. The expected row sums are 89440,
222560, 355680, and 488800. This differs from a
serial dot product in its floating-point addition order.

G001 reports a proven cross-item stride. G002 identifies where the compiler
could not prove the index affine in the item counter. Check the named field
and expression, then inspect the emitted addresses or measure on the target.
A clean build establishes eligibility. CUDA assembly and SPIR-V validation
check the device artifacts. Running the host on a GPU checks numerical results.

## Build and run

From the repository root, use an output directory of your choice.

```sh
brievc build examples/gpu/gemv_striped.abv --backend ptx --out ./gpu-build
brievc run examples/gpu/gemv_striped_host.bv --out ./gpu-host-build
```

The standalone `brievc run file.abv` command links and runs the generated
scheduler. It suits self-contained kernels. For host-populated arrays, the
native import exposes a typed `run` operation. The
[prepared example](../../examples/gpu/prepared/host.bv) shows how to reuse a
session across executions with typed uploads, reads and explicit close.

For multiple device stages, make the next guard depend on completion of the
previous counted stage. The
[prepared reduction](../../examples/gpu/prepared/reduce.abv) demonstrates this
with `i == 64` in the second guard. The
[GPU offloading reference](gpu-offloading.md#prepared-native-imports)
describes the scheduler and when host observations drain queued launches.
