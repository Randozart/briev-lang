---
schema: "codex-work-plan/v1"
created_at: "2026-12-26T14:27:05+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "98953ef8bd06c4546d432b3a59c2f794e40e92b0"
supersedes: []
superseded_by: []
related: []
---

# pe6-and-compiler-measurement

## Purpose

Carry one proved result interval across direct internal calls and investigate SSA width, accelerator fallback, and iteration latency in parallel.

## Approach and alternatives

Start with revision-bound direct-call result facts and one existing guard consumer. Use actual emitted IR for SSA experiments, same-geometry native lane comparisons, and separate cold, incremental and test-edit latency measurements.

- No alternative selected yet; record any material tradeoff before implementation.

## Scope and documentation

Identify affected files, contracts and documentation before implementation.

## Verification

- Use a weakened-contract control and negative scope tests, compare native behavior, run focused and project gates for code, and report same-geometry performance and exact build conditions.

## Results and evidence

Record actual outcomes, affected contracts/docs, commits and evidence links as work completes.

## Change history

- 2026-12-26T14:27:05+01:00 — Plan created before implementation.

## Baseline and scope

Start from `98953ef8b`. Keep the other session's compile-time budget diff, test fixtures and gate ledger edits intact. The proof programme defines PE-6 and its dependencies in [the programme plan](2026-12-24-102621-proof-efficiency-programme.md). The [2026-12-24 full benchmark table](../../benchmarks/results/2026-12-24-runtime-rebaseline.md) is historical context, with 21 Briev wins and 17 C wins. Reproduce relevant comparisons on this revision. A performance implementation requires a fresh full runtime table before and after the change.

1. PE-6 first slice. Find a verified, typed direct callee with a signed integer result bounded by its postcondition. Establish that verification actually covers every normal return. Carry that result to its caller's HIR value identity and generation and reuse one range consumer. Preserve contract checks, argument evaluation, effect order and ABI. Exclude unresolved targets, unverifiable contracts, and unsupported number domains. Prefer the existing call and fact provenance over a separate name-keyed pass. If the verification boundary cannot supply authoritative evidence, report the gap with a control before wiring emission. Update the proof inventory with the actual producer and consumer, and preserve the SPEC language semantics.
2. SSA experiment. Generate real Briev IR and make a targeted, reproducible scratch rewrite for a proof-bounded integer region. Compare linked machine code and observed output under exact harness LTO flags. Identical machine code or unchanged timings invalidate a performance rationale for that case. Existing alloca-only results are in [the C3 plan](2026-12-25-222700-pe5-c3-c4-narrow-array-size.md).
3. Accelerator fallback. Compare the accelerator source forced onto CPU, its plain CPU twin, and the matching C program at the same observable work geometry. Attribute any material gap to dispatch, runtime envelope or the generated loop. Match output before timing. A converging twin disproves a dispatcher-first hypothesis. Record device status separately.
4. Iteration latency. Determine the available existing timing infrastructure and collect cold, warm/no-edit and representative rebuild/test timings on a clean revision, with compiler jobs, target/cache state and changed inputs documented. Check that the selected edit really causes the intended work. A profile placing time outside the candidate cache/build stage disqualifies that change.

## Verification

Require a positive floor and deliberate disproof for a new gate. The PE-6 controls must cover missing, weakened or failed proof, wrong-path use, and reassignment where applicable. Compare output and inspect consumed facts and IR with the gate on and off. Run quick, complementary conformance, build, and applicable Praetor and IR checks before integration, then full before pushing changes to shared analysis. Keep probe artifacts separate from the user's work and retain evidence or summaries as appropriate. Record unavailable lanes explicitly.

## 2026-12-26 evidence and decisions

### SSA width

DeepSeek's probe found a short arithmetic chain where manually narrowing adds an instruction and a division where LLVM can use existing range information. We independently rebuilt the latter Briev fixture with the installed release `brievc` (SHA-256 `bad5de0a773f4de14bb12349fb1f31dd2b96edc031878f10f81a8db8a9468b8d`). The fixture takes runtime `BOUND` in `[0, 998]` and calls a non-exported `defn` with numerator `BOUND + 1000` and denominator `BOUND + 1`. It prints the quotient. In scratch IR only, change that function's `sdiv i64` to a pair of argument truncations, `sdiv i32`, and `sext i32` on return. The proved nonnegative operand ranges fit signed i32 and exclude zero denominators. The function's ABI stays i64.

Link each variant with Clang 23.1.5 using `-O3 -flto -march=native -ffp-contract=off -fdata-sections -ffunction-sections -Wl,--gc-sections <ir> lib/runtime/briev_rt.c -lm`. At `BOUND=0,1,77,778,998`, both print `1000,500,13,2,2` respectively. Both linked `.text` sections are 2268 bytes and byte-identical (SHA-256 `3e0fd057943770771308f7276a2d67385e71168e69c3ddca8b5831d1e9f065e3`). Both `.data` sections are 8 bytes. The division is an unsigned 16-bit `div %cx` after LTO in both. Skip runtime timing for this single-operation probe. This result rules out a width rewrite for this case. Evaluate downstream range publication only on cases where the fact is missing in LLVM and the linked A/B shows a benefit.

### Accelerator fallback

On Xeon E5-2697A v4 with Clang 23.1.5 and the same release compiler binary, build `benchmarks/nbody_newton_accel.bv` with `--optimize-budget 2048 --accel-cpu-fallback 4097` to force CPU for all supported body counts. Build an otherwise identical plain twin by changing only `async accel node` to `async node`, using the same optimize budget. Both follow the compiler's normal `-O3 -flto -march=x86-64-v3` link. Build `nbody_newton_accel_c.c` with `-O3 -march=native -fno-fast-math -ffp-contract=off -lm`. Checksum matches at `BODYCOUNT=2048` for `BOUND=50` (`36038376`) and `BOUND=50000` (`31895206`). The RTX 3060 compiled and ran startup probes. Both probe verdicts were zero and timed work ran on CPU. This is not GPU qualification.

Five rotated repetitions at `BOUND=50000`, each checked against the C output, measured with `wait4` child user CPU because `/usr/bin/time` is unavailable:

| Lane | Mean user seconds | Min–max |
|---|---:|---:|
| Accelerator CPU fallback | 1.013502 | 0.885122–1.372195 |
| Plain Briev twin | 0.127139 | 0.115414–0.143357 |
| C | 0.099659 | 0.089642–0.117062 |

Both Briev paths have an emitted loop. In the fallback, the called single-item body checks the precondition and accesses the state counter per item, and the wrapper tests for progress after each call. The plain clone uses a loop-carried SSA index and writes it back when done. To distinguish loop cost from the dispatch envelope, splice the twin's `txn_step_bodies` loop into the fallback branch in scratch IR. Verify matching state type, retain the wrapper's zero seed, probe, GPU path, resident invalidation and region restore, and update the loop's phi predecessor. Drop the twin's module-local loop metadata reference during the splice. Relink both fallback versions identically with `clang --target=x86_64-unknown-linux-gnu -O3 -flto -march=x86-64-v3 <ir> lib/runtime/briev_rt.c target/compiler-in-briv/libbriev_accel_rt.a target/compiler-in-briv/libbriev_gpu_rt.a -lm -ldl`. Outputs match at both bounds and all timed runs. Five alternating runs put unchanged fallback at **0.901788 s** user CPU (0.884422–0.924695) and the scratch loop at **0.171803 s** (0.135145–0.208819), a **5.25×** reduction. The splice is evidence for a general lowering task. The next implementation should reuse the counted-map lowering only when versioned facts establish the same guard, progress, index and effect conditions, with a stalled-body control and device regression coverage. Keep the existing fallback when the proof is unavailable.

### Compile-time budgets

The parallel session landed the budget code locally in `a0a792559`. `cargo test --test comptime_budgets -- --test-threads=1` passed 3/3 on the main checkout before the subsequent cache edits appeared. This was a focused check of the budget commit.

### PE-6 proof boundary control

`verify_body_contracts` in `src/compile.rs` runs under `--verify-bodies` or strict verification and converts a `BodyReport` to diagnostics. `build_call_contracts` in `briev-verify/src/verify.rs` supplies declared callee postconditions to the caller's body proof. These verdicts therefore need an explicit dependency boundary before optimization.

Reproduce with a `source() -> Int [true][term >= 1 && term <= 7]` that returns `3` and a `relay()` with the same postcondition that returns `source()`. Add a `beginprogram` node that prints `relay()` and exits. Run `brievc build <file> --verify-bodies --verify-report <json> --out <scratch>`. The good source and relay are both proven and the build succeeds. Change only `source` to return `9`. The build exits 1 and reports `source` violated, but the report still lists `relay` as proven. This is a conditional proof and a rejected program, not an observed miscompile. A standalone `proven` name is insufficient to mint a revision-bound optimization fact. The first implementation needs either independent proofs for a conservative call-free subset or typed proof dependencies with discharge checks. The Agnes free-tier review identified appropriate branch, shadowing and rebinding controls. Its interval inclusion pseudocode reversed the containment direction and was rejected.

### Iteration latency

Two consecutive `cargo test --test comptime_budgets -- --test-threads=1` runs after the native cache version commit `0d7566614` separated Cargo build time and the three subprocess tests. The first run rebuilt with existing artifacts (19.08 s Cargo, 2.68 s tests, 21.815 s wall). The immediate unchanged run took 0.15 s Cargo, 2.50 s tests, 2.683 s wall. Both passed 3/3. The first measurement is a Rust source-change rebuild, not a clean build or an isolated integration-test edit. Compare with the [existing linked-cache measurements](2026-12-19-linked-cache.md), where warm Briev test execution benefited from cached native executables. These budget tests intentionally invoke `brievc build` directly, so the two timing lanes measure different work. A clean target and an isolated representative test edit are still needed before picking a compiler build-cache change.

Default-build control, same fixture and binary: omitting `--verify-bodies` lets the invalid variant link, and the executable prints `9`. Any default optimizer that imported the declared interval `[1, 7]` for that result would therefore license a rewrite that changes observable behavior. Keep the existing default program behavior as a control when adding a proof source.

The delegated latency probe ran on a clean archive of `98953ef8b`, debug profile, `jobs=2`, incremental compilation enabled, offline with no compiler wrapper and an empty target directory. Two fresh builds took 185.2–186.9 s. The unchanged build took 0.22–0.58 s. A `src/main.rs` comment edit rebuilt only the binary in 1.80 s. An analysis module comment edit rebuilt the library and binary in a median of 13.72 s across three runs. With a focused integration test, the analysis edit took 19.57 s (15.96 s build), and a test-only edit took 3.78 s (0.30 s build). The selected integration target `issue312_no_std_prelude` passed 3/3 in all runs. The fresh Cargo timing report shows the compiler library as the largest unit at 94.9 s. The existing feedback script measures a CLI-only edit. Keep a second representative analysis-unit measurement before evaluating compiler build changes. Preserve native cache invalidation evidence separately. This was a shared host and release/full-gate latency was outside this probe.

### PE-6 loop-obligation return-coverage control (2026-12-26)

A second boundary defect was found while checking whether a loop proof covers
every normal return: `loop_obligations` (and the inferred/convergent
decomposition) checks `init`, `preserve` and `exit` only. A `term` before the
loop is ignored by `init`; a `term` in the loop body is checked against the
invariant by `preserve`, not against the callable's `[term ...]`
postcondition. The same shape underlies explicit and inferred `foreach`
invariants.

Control: `defn sneaky(n: Int) [n >= 0 && n <= 10][term >= 0] -> Int` with an
`[acc == i && i <= n]` `foreach` whose body has `when i == 3 { term -1; };`.
A `beginprogram` node calls `sneaky(5)` and prints the result. The built
executable prints `-1`, while `brievc build ... --verify-report` reports
`sneaky_init`, `sneaky_preserve` and `sneaky_exit` all `proven` with empty
`violated`/`unproven`/`skipped` arrays. A pre-loop early return has the same
result (probe at `n == 0`). Both fixtures are the ignored refutation controls
in `tests/pe6_verify_return_coverage.rs`; the positive floor (no early return)
is non-ignored and proves. This blocks importing verified postconditions into
call-result facts until the verifier covers every normal return; no emission
wiring was attempted. Recorded in `BUGS.md` and the F7 status in
`docs/architecture/proof-efficiency-inventory.md`.
