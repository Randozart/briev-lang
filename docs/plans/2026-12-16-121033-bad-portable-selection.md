---
schema: "codex-work-plan/v1"
created_at: "2026-12-16T12:10:33+01:00"
timezone: "Europe/Amsterdam"
status: "implemented"
baseline_commit: "29d261ddbaac9e77feadb3dccdaa57c3b2d89fa4"
supersedes: []
superseded_by: []
related: []
---

# bad-portable-selection

## Purpose

Extend portable BAD operations and let target rules omit copies when operand overlap proves it safe.

## Approach and alternatives

Measure actual emitted code, compare instruction selection prior art, add declarative constraints and test native and cross-assembled results. Update ISA comments, BAD reference and evidence.

- Avoid guessing flag liveness or silently deleting authored raw instructions. Falsify with wrong output, changed effects, invalid assembly or no measurable reduction.

## Scope and documentation

BAD target tables, lowering and tests, documentation and example. Preserve raw escapes, other work and observables.

## Verification

- Before/after runtime tables, BAD parity, generated assembly and execution, compiler quick plus conformance, full determinism, toolchain matrix, Praetor. Evidence ~/.cache/bad-opt.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-16T12:10:33+01:00 — Plan created before implementation.

### 2026-12-16 Europe/Amsterdam — experiment before implementation

| x86 probe | instructions including ret | .text bytes |
|---|---:|---:|
| baseline xor r1,r2,r1 then sltu r3,r0,r1 | 7 | 20 |
| hand-commuted xor and omitted clear | 5 | 14 |

Baseline zeros both compared values. Compare actual emission with expected.s and execute boundary values. Runtime smoke QUICK=1 BENCH_REPS=1 BOUND=50000 completed nine rows then stopped at fasta (base-runtime.log). BAD parity tables in base-{x86_64,aarch64,riscv64}.log.
LLVM 23.1.5 Target.td (Constraints, isCommutable) and TargetInstrInfo.h (commuteInstruction) separate legality from selection. Adopt that distinction at the template boundary. Avoid global scheduling or flag liveness assumptions. Prefer native extension operations and base RV64 shift pairs over assuming Zbb.

### 2026-12-16 Europe/Amsterdam — selection design and follow-up

[LLVM 20.1.8 TwoAddressInstructionPass](https://github.com/llvm/llvm-project/blob/llvmorg-20.1.8/llvm/lib/CodeGen/TwoAddressInstructionPass.cpp#L1247-L1276) checks commutability and operand pairs before considering lifetime. [GCC constraint modifiers](https://gcc.gnu.org/onlinedocs/gcc/Modifiers.html) permit exchange of a specific pair of read inputs. BAD has fixed three-operand integer templates here. Record legality on the target template and resolve the actual tie locally, including aliases. No speculative swap for ordered arithmetic. Compare reads both inputs before SETcc. MOVZX already defines every destination bit. Retain the r0 clobber contract.

DeepSeek review identified the symbolic label whitelist and single spilled destination in BLD. Use operand roles to admit unary values. Require independent spill slots and execution tests before introducing multi-output operations.

Proposed expansion in dependency order:

1. Index legal recipes by operation, target word width, ABI, enabled features and operand constraints. Specify immediate slots and ranges, tied registers, scratch and effects per recipe. Keep base RV64 separate from Zbb. Reject missing capabilities. Treat assembler syntax (e.g. Intel and AT&T) as a printer choice, separate from CPU semantics.
2. In symbolic code prefer dying inputs when allocating tied destinations. Rank legal recipes deterministically by requested size or measured target throughput/latency including spill costs. Add selection traces. Use raw/site boundaries as opaque effects. Require evidence before omitting flags, traps, memory effects or secondary outputs.
3. Add rotates, byte reversal, bit counts and select with explicit zero/count semantics and baseline fallbacks. Model carries as values that can stay in flags through chains. Gate wide multiply and divmod on multi-result allocation. Keep warp, privileged and device-specific operations scoped to target families.
4. Test feature-on/off, operand overlap, signed bounds, spills and raw preservation against a reference evaluator. Compare bytes and runtime on representative hardware. A smaller sequence alone cannot establish fastest execution. Target-dependent instructions and new assembler dialects remain future work.

### 2026-12-16 Europe/Amsterdam — symbolic integration amendment

Probe sextb sample, r1 reached BLD st_instr with an unbound destination. Unary roles alone also include floating conversions. Mark integer unary values explicitly in the table, use BAD write_dst and a private expression bridge in src/backend/bld/lower.rs. Preserve physical/symbolic separation. Test a literal source, a named use and a rejected physical operand. Repeat gates on final sources.

### 2026-12-16T13:14:00+01:00 Europe/Amsterdam — results

Implemented zextb, sextb, zexth, sexth across five families, including named unary integer values via the BAD/BLD bridge. Added destructive operand constraints, removed the redundant pre-comparison clear and resolved aliases before width selection. Updated SPEC §20.1, the BAD reference and examples/bad/packed-sample.bad.

| Check | Outcome |
|---|---|
| x86 probe | 5 instructions, 14 bytes as predicted, 512/512 input combinations |
| Four extensions | 65,536 low patterns with high bits set on x86-64, qemu-aarch64 and qemu-riscv64. Thumb assembled. PTX geometry test includes all four, ptxas installed. No GPU execution. |
| BAD suite | 161 passed. 16 parity rows across three targets unchanged |
| Compiler | Release built, conformance passed, 13 deterministic outputs. Quick gate failed on two LLVM skeletons in the shared tree after rebuild (arena_free_cast and enum_local_return). Baseline compiler matched both. Isolated 29d261ddb plus just these six compiler/config files matched all 21 pins with the test normalizer. No fixture changes. |
| Toolchain | Isolated Clang 23.1.5 all three OK with GroupLens ml-100k/u.data and harness-generated simlist. Only one clang. |
| Runtime | Reduced correctness run exited 0 (43 MATCH and bridge_multi PASS). Single-sample timings stopped at fasta before and float_math after. No speed inference. |
| Praetor | BAD 14 and BLD 3 pre-existing diagnostics, same counts after. Validation remains red. |

Local evidence in ~/.cache/bad-opt (focus.log, check.sh, isocheck.log, iso.log, isomatrix.log, correct.log, determinism.log, results, old.log, praetor.log, bld*.log). Shared gate manifest target/gate-results/20261216T114004Z-e90f4ecd2518/manifest.json. Leave uncommitted with red shared gates.
