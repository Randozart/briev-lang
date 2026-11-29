# Native floating-point parity before 1.0.0

Created 2026-11-29T14:11:12+01:00 (Europe/Amsterdam). Follows [the native release plan](2026-11-29-124927-first-intentional-stable-native-release.md).

At 937ca53d5, Ubuntu 24.04 produced identical packages in two builds. The full parity inventory has 15 programs. Two disagree with their committed output. The final manifest record also lacks a newline and the reader omitted it. Both C references with contraction disabled and the actual emitted LLVM modules with fast flags removed produce the expected sparse and mid sweep output. Updating the goldens would contradict the default precision contract in spec/SPEC.md.

Emit ordinary scalar arithmetic with precise flags and preserve floating values bit-for-bit on loop backedges. Keep the existing explicit approximation and SIMD lowering paths. Adjust width assertions and document the backedge invariant at emission. Keep the language contract unchanged. Make missing parity inputs fail and handle the final manifest record. Verify shell syntax, both failing goldens, all 15 programs, backend tests, workspace gates and rebuilt Ubuntu packages before release.

2026-11-29T14:39:00+01:00 (Europe/Amsterdam). Host and Ubuntu each passed all 15 parity programs. The library suite passed 4,052 tests (two ignored) and the quick gate passed. The two clean Ubuntu builds have archive SHA-256 `2f7b85138c3e537a299c7d98472ac576e8ffd2999fbb71b0bd728acd7294ccac`. The checkout-free consumer passed, including the downstream ONNX reader. The AArch64 and wasm32 IR sweeps checked 134 programs each with zero failures. All 13 determinism comparisons and all three clang matrix programs passed. Full workspace and Ubuntu ownership results are tracked separately from these checks.
