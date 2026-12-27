# Accelerated Briev (`.abv`) — Native GPU Compilation

**Date added:** 2026-06-18 (renamed from Graphic Briev 2026-06-19)  
**Phase:** 1 (StrictMode, type validation, SPIR-V output)  
**Status:** Active — canonical GPU file format  
**Also known as:** "Briev Accel"

---

## Purpose

Accelerated Briev is the GPU dialect. Native compute kernels currently target
Vulkan SPIR-V and NVIDIA PTX. Vertex and fragment stages are planned.

## Matrix buffers

Import the shape declaration before using it. See the [transform kernel](../../../examples/gpu/transform/transform.abv)
and its [host](../../../examples/gpu/transform/host.bv).

```briev
import { Matrix } from "std/types/tensor.bv";
let matrix: Matrix<Float32, 4, 4>;
```

Within a kernel, `matrix[row, col]` selects element `row * 4 + col`.
The storage projection reads shape metadata and expands rows × columns × depth
into a single fixed buffer. The default depth is one. The host passes a pointer
to a flat array with the same element type and total length. Here the upload
accepts `Ptr<Float32[16]>`, or 64 bytes. Shape is a source-level property.
The host checks element type and count and cannot distinguish two shapes
with equal element counts. This interface performs no implicit transpose.

Run `target/release/brievc run examples/gpu/transform/host.bv --out target/transform`
with a supported GPU. The program prints 16 after checking every component
of four transformed vectors, including a direction and a non-unit w.

## Syntax

`.abv` uses the same syntax as `.bv`. Key differences are enforced by the
typechecker, not the parser:

- **No `frgn`** — `frgn` declarations are banned. Only well-known GPU
  intrinsics (sin, cos, pow, sqrt, fabs, ceil, floor, get_global_id,
  get_local_id, get_group_id, get_num_groups, barrier) are allowed.
- **Types** — Only scalar integer/float/bool/char families (including
  `UInt8`/`Int8`/`Bit<8>` and the unsigned `Byte` spelling), `String`
  (const-only), fixed-size arrays `T[N]` and fixed matrix buffers are allowed.
- **Contracts** — Optional, same sugar as `.bv` (`[pre][post]`, `[[post]`,
  `[pre]]`). Missing contracts produce a warning.
- **Implicit GPU** — No `#gpu` directive needed. The selected backend compiles eligible
  nodes into device programs.

## Type Enforcement

The typechecker (`validate_gpu_program` in `src/typechecker.rs`) checks:

| Error code | Condition | Severity |
|------------|-----------|----------|
| G001 | FFI usage (`frgn` or `Expr::Call`) | Error |
| G002 | Transaction with no contracts | Warning |
| G003 | Disallowed type (struct, enum, HashMap, etc.) | Error |
| G004 | Disallowed intrinsic | Error |

## Compilation Pipeline

```
file.abv → parser (StrictMode::Gpu) → import resolver →
           typechecker (GPU validation) → LlvmBackend.generate() →
           CPU IR + embedded SPIR-V blob + standalone .spv file
```

The compilation is triggered automatically by `briev-compiler build file.abv`.
The `is_gpu_extension()` check in `main.rs` detects `.abv` and:
1. Sets `StrictMode::Gpu` in the parser
2. Enables `gpu_offload = true` for the LLVM backend
3. Writes `file.spv` (standalone SPIR-V binary) alongside the native binary

## Detection Points

| Entry point | `.abv` support |
|-------------|----------------|
| `briev-compiler build file.abv` | ✅ Auto-detected, GPU path |
| `briev-compiler llvm file.abv` | ✅ Auto-detected (via `is_gpu_extension`) |
| `briev-compiler check file.abv` | ✅ Auto-detected (via `is_gpu_extension`) |

## CLI

```text
$ briev-compiler build file.abv
Building Accelerated Briev (.abv) file: compiling via GPU...

$ briev-compiler llvm file.abv --gpu-backend opencl
Compiling to LLVM IR: file.abv (GPU — .abv)
```

## Related Files

| File | Purpose |
|------|---------|
| `src/ast.rs` | `StrictMode::Gpu` variant |
| `src/parser.rs` | `.with_gpu_mode()` builder method |
| `src/typechecker.rs` | `validate_gpu_program()` — G001–G004 checks |
| `src/main.rs` | `is_gpu_extension()`, `run_build` `.abv` arm |
| `src/backend/llvm/gpu.rs` | SPIR-V kernel extraction and emission |
