# G2: Cross-Lane Output Parity

**Status**: Planned (2026-12-08)
**Goal**: Extend cross-target testing from IR-validity to runtime output comparison.

## Current State

`scripts/cross_target_ir.sh` validates IR validity across target triples (wasm32,
aarch64, riscv64) but does not capture runtime output. The gate answers "does
the compiler emit valid IR for this target?" but not "does the program produce
the same output on this target as on native?"

**The gap**: An aarch64-only codegen defect that produces valid IR but wrong
output (e.g. a miscompiled loop, a wrong cast, an off-by-one in addressing)
passes the IR-validity gate but fails at runtime. This is the class of bug that
G2 is designed to catch.

## What G2 Needs

For each target triple in the corpus:

1. **Compile** the program for that target (already done by `cross_target_ir.sh`).
2. **Link** the IR into a runnable binary (requires cross toolchain: clang
   `--target=<triple>` + cross linker).
3. **Execute** the binary (requires QEMU for non-native targets, or `wasmtime`
   for wasm32).
4. **Compare** stdout + exit code against the native build's output.

## Toolchain Requirements

### aarch64
- `clang --target=aarch64-unknown-linux-gnu` (cross-compile IR → object)
- `aarch64-linux-gnu-ld` (cross-link)
- `qemu-aarch64` with `QEMU_LD_PREFIX=/usr/aarch64-linux-gnu` (execute)

**Known issue**: The reactor's equilibrium loop may hang under QEMU (observed
rc=124 timeout on a simple `Print#(42); endprogram 0;` program). This needs
investigation — possibly a syscall issue (futex, epoll, or the reactor's
wait mechanism) that QEMU doesn't emulate correctly.

### riscv64
- `clang --target=riscv64-unknown-linux-gnu` (cross-compile)
- `riscv64-linux-gnu-ld` (cross-link)
- `qemu-riscv64` (execute)

Not yet verified — same QEMU hang risk as aarch64.

### wasm32
- `clang --target=wasm32-unknown-wasi` (cross-compile)
- `wasmtime` or `node` (execute)

`wasmtime` is not installed locally. The CI browser job uses `node` to run
wasm (see `tests/web_host_transport.mjs`). For G2, we can use either:
- `wasmtime` (simpler: `wasmtime run binary.wasm`)
- `node` (already in CI: `node tests/web_host_transport.mjs`)

## Design

### Phase 1: IR-validity → runtime output for ONE target (aarch64)

**Scope**: Extend `cross_target_ir.sh` to also capture runtime output for
aarch64. The gate compares native vs aarch64 stdout + exit code.

**Implementation**:

1. **New script**: `scripts/cross_target_output.sh` (or extend
   `cross_target_ir.sh` with a `--output` flag).

2. **Per-program flow**:
   ```
   for each program in corpus:
     1. brievc build --llvm --triple <target> --out <dir>  # already done
     2. clang --target=<target> -O3 <dir>/<name>.ll lib/runtime/briev_rt.c \
          -fuse-ld=<cross-ld> -o <dir>/<name>-bin
     3. qemu-<target> QEMU_LD_PREFIX=... <dir>/<name>-bin > <dir>/<name>.out 2>&1
        (with timeout to catch hangs)
     4. Compare <dir>/<name>.out + rc against native output
   ```

3. **Native reference**: Run the native build first, capture stdout + rc. This
   is the oracle (Golden Rule 5: interpreter/native is the reference).

4. **Failure modes**:
   - **Link failure**: cross linker rejects the IR (new class of bug).
   - **Execution hang**: QEMU timeout (rc=124) — record as a finding, don't
     block the gate (the QEMU hang is a toolchain issue, not a compiler bug).
   - **Output mismatch**: stdout or rc differs from native — **blocks the gate**
     (this is the bug G2 is designed to catch).

5. **Positive floor**: Assert that at least N programs actually ran and compared
   (not just "0 failures" which could mean "0 programs checked").

### Phase 2: Add riscv64

Same flow as aarch64. Verify the QEMU hang issue doesn't apply (or add the
same timeout + finding mechanism).

### Phase 3: Add wasm32

Use `wasmtime` (install in CI) or `node`. The web path already has a CI job
(`browser`), but it only tests one fixture. G2 extends it to the full corpus.

### Phase 4: CI integration

Add a `cross-output` case to `scripts/ci_native.sh` (alongside the existing
`cross-target` IR-validity case). Run on PRs (aarch64 + riscv64 + wasm32) with
a timeout budget.

## Open Questions

1. **QEMU hang**: Why does a simple `Print#(42); endprogram 0;` program hang
   under QEMU? Is it a syscall issue (futex/epoll for the reactor's wait
   mechanism)? Does it need `qemu-aarch64 -cpu cortex-a53` or a specific
   `-semihosting` flag? **Investigate before implementing.**

2. **Timeout budget**: How long should the per-program timeout be? 10s? 30s?
   A reactor program that legitimately runs long (e.g. a simulation loop) will
   false-positive. Need a per-fixture timeout or a corpus-wide budget.

3. **Which corpus?** The IR-validity gate sweeps all `.bv` + `.rbv` (129
   programs). G2 should sweep the same corpus, but skip programs that
   legitimately fail natively (the self-calibrating mechanism already handles
   this).

4. **wasmtime vs node**: `wasmtime` is simpler for a gate (one binary, no
   host script). `node` is already in CI. Recommend `wasmtime` for G2
   (install in CI), keep `node` for the existing browser job.

## Next Steps

1. **Investigate the QEMU hang** (1-2h): run a minimal program under QEMU with
   `strace` to see which syscall hangs. Check if it's a reactor wait mechanism
   (futex/epoll) that QEMU doesn't emulate.

2. **Prototype the aarch64 flow** (2-4h): manually run one program through
   compile → link → execute → compare. Verify the output matches native.

3. **Implement `cross_target_output.sh`** (4-6h): the per-program flow with
   timeout + finding mechanism + positive floor.

4. **Add riscv64** (2-4h): same flow, verify QEMU works.

5. **Add wasm32** (2-4h): use `wasmtime` (install in CI).

6. **CI integration** (2h): add `cross-output` case to `ci_native.sh`.

7. **Docs**: update `docs/architecture/compiler-correctness.md` Stage 3 (or a
   new Stage 4) to describe the cross-lane output parity gate.

## Effort Estimate

**Total**: ~12-20h (including investigation + implementation + CI + docs).

**Phase 1 (aarch64)**: ~6-8h.
**Phase 2 (riscv64)**: ~2-4h.
**Phase 3 (wasm32)**: ~2-4h.
**Phase 4 (CI + docs)**: ~2-4h.

## Risks

1. **QEMU hang**: If the reactor's wait mechanism doesn't work under QEMU,
   G2 for aarch64/riscv64 is blocked. Mitigation: use a different execution
   strategy (e.g. static linking, or a different QEMU mode).

2. **Timeout false-positives**: A program that legitimately runs long will
   false-positive. Mitigation: per-fixture timeout, or a corpus-wide budget
   with an escape hatch.

3. **Toolchain availability**: `wasmtime` is not installed locally. Mitigation:
   install in CI (GitHub Actions).

4. **Corpus size**: 129 programs × 3 targets = 387 executions. At ~5s each
   (compile + link + execute), that's ~32 min. Too long for PR CI. Mitigation:
   run a subset (e.g. 20 programs) on PRs, full corpus nightly.
