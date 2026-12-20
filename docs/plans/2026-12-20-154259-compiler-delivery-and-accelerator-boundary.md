---
schema: "codex-work-plan/v1"
created_at: "2026-12-20T15:42:59+01:00"
timezone: "Europe/Amsterdam"
status: "planned"
baseline_commit: "b3a8f079156c74ed26f0790468343f1c1450ffc8"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-20-153645-stability-feedback-and-c-parity.md", "docs/plans/2026-12-20-133740-compiler-feedback-speed.md", "docs/plans/2026-10-26-proof-consumption-ledger.md"]
---

# Briev delivery plan — correctness, development speed, C performance and accelerator imports

## Purpose

Deliver consumer fixes, faster verified builds, repeatable wins against C and a trustworthy HIR while moving accelerator API policy out of Rust.

## Approach and alternatives

Use staged compatibility tests and independently reversible changes. Keep the existing implementation as a comparison oracle only during migration.

- Renaming the generated methods or moving their source strings into a Rust template leaves the same compiler-owned vocabulary. Replacing the whole frontend first blocks independent fixes.

## Scope and documentation

Briev frontend, typed HIR, backend and runtime boundaries, stdlib, tests, benchmarks, SPEC and integration documentation. This planning commit changes no behavior.

## Verification

- Check all local links, benchmark inventory, and traceability to open issues. Define executable acceptance criteria for each implementation batch below.

## Decision and order of work

Use this as the coordinating plan for the [previous backlog](2026-12-20-153645-stability-feedback-and-c-parity.md). Its measurements and issue records remain historical. Four objectives have separate acceptance criteria. The accelerator import migration is a concrete test of the fourth, with its own owner and retirement criteria. It need not block the first three.

**What a Briev author should see.** Keep the existing import and member-call syntax. An author may choose `renderer`, `solver` or any other valid alias. A library author should be able to define or rename a wrapper using the same public generation facilities, without a Rust edit. A backend may know the device calling convention and capabilities. It must not infer the meaning of a method from its spelling.

| Batch | Parallel work for DeepSeek V4.1 Flash | Evidence needed to move on |
| --- | --- | --- |
| A · Reproduce | A1 minimize #331, A2 trace #332 independently, A3 reproduce #333 in Chromium, A4 inventory GPU imports and HIR consumers | Failing controls at a recorded revision, known-good controls and first divergent facts |
| B · Repair and measure | B1 integrate Wasm fixes, B2 fix keyed bindings, B3 measure link reuse, B4 demonstrate library-generated declarations on a second kind of import | Browser behavior, unchanged gate inventory, measured reuse ceiling and metaprogramming gap report |
| C · Migrate | C1 introduce the smallest missing general facility, C2 move accelerator API generation to Briev, C3 recover queue and arena performance history | Generated interface parity, real device results, falsifiable IR experiments |
| D · Qualify | D1 retire duplicate generation, D2 close evidenced issues, D3 repeat speed trials, D4 work through remaining C losses and unstable wins | Clean and edited builds agree, all device requirements met, published per-row results and residual gaps |

Start each independent assignment as soon as its inputs exist. A single owner integrates #331 and #332. A separate owner serializes changes to resolution, the typed boundary and accelerator projection. Give workers bounded public excerpts, a failing case and named files. The coordinator handles review, verification and integration. Run only one timing campaign on the measurement host. Do not mix an API migration, a cache and a codegen speedup in one commit.

## 1. Resolve open issues and local defects

GitHub on 20 December returned six open issues and zero open PRs. Refresh both lists at batch boundaries. Link each fix to a minimized regression, the affected consumer and a commit on main. Keep a remaining dependency visible if it requires another repository or host.

| Item | Investigation | Acceptance |
| --- | --- | --- |
| [#331](https://github.com/Randozart/briev-lang/issues/331) nested value in Result | Trace field projection, payload and emitted store. An i32 handle reaches an i64 store on wasm32. Compare native and a second nested type. | LLVM verifies, Chromium Probe shows 7, error arm and native control pass. No type-wide widening. |
| [#332](https://github.com/Randozart/briev-lang/issues/332) hosted machine | Locate the first wrong value before unwrap. Recheck after #331 without assuming common cause. | Boot succeeds, Probe shows seed 1, input and framebuffer are ready, initial RGBA is zero, valid write succeeds and out-of-bounds write fails. |
| [#333](https://github.com/Randozart/briev-lang/issues/333) keyed rows | Follow each row's item through initial binding and keyed updates for text, style and attributes. | In Chromium check red then blue, label and text before/after, identity, focus, an unchanged sibling, reorder and removal. |
| [#323](https://github.com/Randozart/briev-lang/issues/323) generator | Verify the existing compile-time environment mechanism with all four Q18 settings, missing defaults, capability denial and changed runtime environment. | Demonstrate the compiler requirement using [the input fixture](../../tests/comptime_build_inputs.rs). Track Rubedo generator replacement and output parity separately. Avoid duplicate primitives. |
| [#289](https://github.com/Randozart/briev-lang/issues/289) Learn | Check two independent embeds, cancellation, recovery, isolation, bounded resources and readable fallback. | Show the actual lesson working, document limitations and distinguish merged worker evidence from deployment evidence. |
| [#287](https://github.com/Randozart/briev-lang/issues/287) roadmap | Audit F1–F14 against merged behavior, tests, decisions and downstream use. | Give every row evidence, a recorded design rejection or a specific follow-up. Preserve sync semantics and compiler-directed inlining. |

Recheck [local reports](../../BUGS.md) against later fixes before assigning work. Start with integer division by zero, negative-zero arguments, aggregate layout and loop-exit dominance. Reproduce the [no-stdlib print defect](../reports/2026-12-20-compiler-feedback.md#separate-correctness-finding) independently. Supported calls must link and print correctly. An unsupported operation must fail with a source diagnostic before invalid IR escapes. Keep the module verifier. Record results in BUGS.md and request an author decision if the language contract is genuinely ambiguous.

## 2. Reduce compilation and test time

The [feedback study](2026-12-20-133740-compiler-feedback-speed.md) measured 4,731 identical selected tests. Warm default with metrics took 581.77s, warm checked took 190.39s and cold checked took 1090.92s. Two workers per sweep took 216.94s warm checked. Full default execution took 1074.20s. Shell setup was excluded from the quick manifests. These are individual observations. Keep the [checked profile](../architecture/checked-profile.md) opt-in.

**Targets.** Under 120s for warm quick including setup, 360s for full execution and 100ms for the minimal ordinary release LLVM build (previously 473ms). Also report end-to-end cold and one-edit time, time to first failure, peak memory, CPU time, lock waits and disk cost. Retain the 22ms warm native fixture as a control.

1. Establish matched baselines with at least three alternating pairs per change and identical telemetry. Include clean build, unchanged rerun, compiler body edit, test edit, application edit and changed dependency. Record median, range and slowest cases. Use the [Cargo probe](../../scripts/measure_cargo_feedback.py) for its narrower fresh, warm and whitespace-edit comparison. A whitespace rebuild cannot predict an analysis edit. Test sccache separately for eligible dependencies in isolated worktrees.
2. Use [smoke metrics](../architecture/smoke-build-metrics.md) to bound savings from 46 repeated tuples among 222 builds. First try reuse of a successful link within one gate. Match actual IR, target, toolchain, flags, runtime, native dependencies and search results. Run each test with its own environment, timeout and assertions. Keep sanitizer profiles distinct. If hashing costs exceed saved work, stop.
3. Only then consider compile reuse. Extend [native input tracking](../architecture/test-runner.md) to include library generators and imported descriptors. Rebuild on missing evidence, changed compiler, import priority, absent candidate becoming present, macro input, compile-time environment, config or target. Use isolated atomic publication and per-key coordination. Force corrupt entries, interrupted writers, concurrent readers, a changed golden and failed compile. Never reuse verdicts or diagnostics.
4. Measure [frontend stages](../architecture/frontend-timings.md) separately from proof, checked HIR, code generation, validation and linking. Compare normal prelude and minimal controls. Prototype immutable input reuse only where the measured cost warrants it. Require clean-build equivalence for every edit class before [incremental HIR](../architecture/incremental-compilation.md) can persist facts.

Promote defaults only when the complete edit cycle improves without missing test IDs, assertions, coverage or failures. Reject work shifted to conformance or to an additional mandatory build. Preserve the release pins and Cargo fallback.

## 3. Beat C on every comparable benchmark

The historical result was 23 Briev wins and 19 C wins on 42 timed rows. Two bridge rows are correctness checks. Retain every comparator and qualify all existing wins again. The goal is a repeatable advantage on every timed row, including future additions. Never weaken the C implementation, change arithmetic on one side, drop a losing case or require user strategy keywords to get competitive code.

| Starting group | C-led rows | Discriminating evidence |
| --- | --- | --- |
| Allocation and movement | queue_drain_idio, arena_bump, hash_ops_idio, hash_ops | Compare symmetric and idiomatic variants. Count allocations, copies, probes, bounds checks and releases. Recheck exit leaks. |
| Device and numeric loops | nbody_newton_accel, nbody_sqrt_idio, matrix_pipeline, mandelbrot | Separate transfer, setup, launch, synchronization and device execution. Inspect vectorization and arithmetic constraints. |
| Ordered publication | spsc_ring | Check actual ordering, copies, wraparound and contention without weakening atomic semantics. |
| Dispatch and iteration | ring_buffer, sparse_dispatch, fannkuch_redux, knucleotide, pid_control, sweep_sparse, recommender, ws_frame | Compare loop-carried values, branches, specialization and proof consumers against historical fast revisions. |
| Very short runs | bit_clear, series_converge | Resolve timer granularity with equally repeated observable workloads on both sides. |

Start with queue and arena. For each row recover the fast era, bisect the relevant history and read the removal rationale. Establish whether the old behavior was correct. Test a single transformation on actual generated LLVM IR before implementing it. Compare reference, experiment and C interleaved at an input that crosses an observable boundary. Inspect the final linked executable with the harness's actual flags. Reject unsupported hypotheses. Generalize via [proof consumption](2026-10-26-proof-consumption-ledger.md) and [derivation rules](../architecture/derivation-not-recognition.md). Retain source guards and the unproved fallback.

Five rows changed winners with identical generated IR — ring_buffer, bit_clear, interval_step, deep_recursion and recommender. Calibrate repeated measurements on those rows. Predeclare sample counts, independently repeat paired runs, publish means plus median Briev/C ratio and a 95% interval resampled by independent run. A confirmed win requires an upper bound below one. Keep unresolved cases visible. Retain the harness CPU metric and report end-to-end wall time for asynchronous or device work through completion. Validate outputs at smoke and timed bounds with identical geometry. A CPU-only number cannot establish a device throughput win.

## 4. Make checked HIR the semantic authority

**H1 — inventory.** Trace check, build, imported modules, specialization, late transformations and backend emission. For each decision record its producer, AST revision, checked HIR identity, consumer, fallback, verifier and parity test. Start with aggregate payloads, ownership, accessors and effects. [Frontend lowering](../../src/hir/frontend.rs) covers early syntax expansion. The [typed program boundary](../../src/pipeline.rs) binds semantic HIR to a particular typed revision. Audit callers before assuming equivalent coverage.

**H2 — enforce freshness.** A transformation changing declarations, types or bodies invalidates dependent facts. Rebuild or revalidate before a consumer can run. Check the original and specialized callable paths in [HIR verification](../../src/hir/verify.rs). Introduce malformed and stale controls for duplicate IDs, unresolved members, mismatched payloads, dropped observable calls and invalid ownership. Verify a nonzero number of affected callables and require the expected diagnostic. Compare debug and release behavior. A verifier finding must prevent publication of invalid output. Measure any extra work.

**H3 — migrate by fact family.** Establish one checked producer for each semantic fact. Compare old and new results on the same fixtures, then retire the duplicate analysis after parity. Emitted widths, register types and actual layout remain with the emitted value. HIR carries semantics, constraints and proofs. LLVM verification still checks final use, dominance and widths. The same Briev type may have different representations, including no storage. A frame query must not force allocation.

**H4 — require proof consumers.** Give each reusable proof a named consumer or an explicit reason it has no runtime use. Test both a discharged and an unknown obligation. Verify that safe simplifications survive linking while observable effects, contracts, holds and required strategies remain intact. Keep interpreter comparisons, HIR parity suites and alternate-emission checks during migration. Do not turn the optional HIR work into a prerequisite for unrelated fixes.

## 5. Move the accelerator host API out of Rust

### What is wrong today

The [import resolver](../../src/import_resolver.rs) already accepts an arbitrary alias. The [SPEC](../../spec/SPEC.md) gives instance-shaped modules ordinary member syntax. Neither requires a reserved `gpu` identifier. Keep that contract.

The inconsistency lies in [abv_import.rs](../../src/abv_import.rs). Its `project` function chooses an object name and layout, spells library methods, assigns prepared operation numbers, emits Briev text, parses the text and rewrites calls to inaccessible bridge names. A U8 port also causes a special import of std/types.bv. [AbvElement::briev_name](../../src/backend/spirv/runner.rs) chooses host spellings in Rust. The same file family legitimately knows the device ABI. The problem is combining physical facts with library policy. Changing a convenience method currently requires a compiler change.

### Target ownership

| Owner | Responsible for | Completion test |
| --- | --- | --- |
| Accelerator compiler and backend | Validate schedules, eligibility, ordered ports, direction, element category, signedness, width, count, byte extent and supported operations. Emit code and real foreign ABI bindings. | An invalid schedule fails before publication. No public method spelling is needed for device execution. |
| General frontend and metaprogramming | Carry immutable module facts, source provenance and private binding identities. Resolve imports, generate declarations, typecheck, enforce scope and lower checked HIR. | A non-accelerator library uses the same facilities. No API name or module alias triggers special call lowering. |
| Briev standard library and declarative configuration | Choose host type aliases through protocol metadata and the casting graph. Define the receiver, lifecycle wrappers, typed per-port members and their documentation. | A library-only change adds an alternate wrapper with the same compiler binary. Ordinary host programs remain source compatible. |
| Runtime and linker | Own handles, synchronization, validation, execution, queue ordering, failure publication, memory transport and device-specific calling conventions. | Direct ABI, generated host and real-device tests agree. The runtime has no dependency on the caller's alias. |

The runtime may retain a low-level operation table and C adapter where required by the target. Preserve the wire format during this migration. Keep any raw address conversion at the explicit ABI boundary. Do not expose an unchecked public dispatcher or make every array use a device layout.

### G0 · Freeze compatibility before refactoring

- Capture host signatures, accepted and rejected examples, diagnostic spans, module visibility, checked HIR, foreign symbols, operation order, generated IR and device traces. Use [runner parity tests](../../tests/abv_runner_parity.rs), existing client sources and a new fixture with an unrelated alias. Check selective imports through a Briev wrapper. A regular user object called `gpu` with methods called `execute` and `wait` gets ordinary dispatch.
- Exercise signed 64-bit, float32, signed and unsigned 8-bit, mixed ports, in/out and bidirectional ports, wrong counts, wrong signedness, alias overlap and non-callable schedules. Reject invalid inputs before device side effects. Preserve declaration order and one argument per bidirectional buffer. Verify byte lengths without padding.
- Record the existing one-accelerated-module limit on native x86-64 Linux, single active prepared session, thread ownership, stale-token rejection, fresh one-shot execution and successful-output-only publication. Do not add multiple modules, change tokens or introduce implicit concurrency in the migration.
- Probe ordinary calls under `--no-std`, the current alias visibility of Byte, and calls from a context that assumes purity. Establish whether device writes, session changes and synchronization are represented as observable effects. A discarded return value must not erase a launch or reorder a read. If a public contract conflicts with ordinary effect rules, take the minimized case to the language author before selecting new syntax or changing acceptance.

### G1 · Prove that ordinary Briev can express the interface

Use the [existing macro system](../architecture/macro-system.md) first. Exercise compile-time definitions and transactions, structured declaration builders and library-owned quotation where necessary. Insert generated types and foreign declarations by Parsed or Resolved, before the typed boundary. Test when generated imports become visible to the resolver. A generated library dependency must participate in normal resolution, cycle detection and cache invalidation.

Build two proofs of expressibility with the same compiler. First project a host-only mock module with typed input and output buffers and unrelated names. Then project an accelerator with a renamed alias and an additional library-defined forwarding method. Prove a second library can perform the same operation without copying privileged compiler internals. Verify that accessors have the same lookup, typechecking, visibility, diagnostics and effect rules as hand-authored Briev.

If a step cannot be expressed, record the smallest failed program, missing fact and existing alternatives. Prefer a general read-only import description or hygienic declaration facility over any accelerator-specific keyword. Require a second independent consumer and author review before introducing a new public intrinsic or language surface. Do not assume that quotation alone solves private binding identity or declaration timing.

### G2 · Separate checked metadata from public names

Derive one ordered description from the runner's checked port table. Preserve source/module identity, direction, extent, representation constraints and private foreign operation references. Validate counts and byte-size arithmetic before conversion. Keep backend-specific operation numbers private and derive both sides of any mapping from a single authority. Check the existing [session dispatcher](../../src/backend/spirv/abv_session.inc) against an intentionally mismatched operation order.

Convert physical facts into legal host types through configured protocol and casting information. Preserve current public Int, Float32, Byte and Int8 compatibility, including Byte availability for applicable imports. Test a host without byte ports for unchanged scope. Retain the C ABI tags for transport. Do not move Rust string comparisons into a differently named helper. If multiple compatible representations exist, honor the declared ABI and explicit constraints, then convert at the boundary or diagnose missing evidence.

Use ordinary module scope and compiler identities to prevent capture of generated names. Test collisions with the old object-name pattern, foreign symbols, overlapping aliases, local shadowing and imports through re-exported wrappers. A caller must be unable to spell a private bridge binding. Preserve source spans for the host call, port declaration and generator. Failed generation leaves no registered partial interface.

### G3 · Introduce the Briev implementation in small changes

1. Generate only the one-shot typed receiver using the new route in a test comparison. Keep the existing code path as the user-facing implementation until parity. Compare signatures, diagnostic categories, effects and output. Never execute a real call twice in one program to establish parity.
2. Move prepare, execute and close to library code. Derive upload and read members from port capabilities. Session creation returns a positive token or negative failure. Successful operations return zero. Preserve seed-once storage, scalar reset, read-after-execution and invalidation on re-upload. Failed reads leave the caller's output unchanged.
3. Move enqueue and wait with the same private operation references. The [runner guide](../guides/running-abv.md) specifies ordered Vulkan queueing, safe reuse of uploaded host inputs, completion on read, wait without readback, synchronous execute and draining close. Preserve deferred failure reporting and CUDA's unsupported enqueue result. Align SPEC §7.2 with evidenced behavior in the same change.
4. Route both check and build through the same declaration expansion. Check generated methods through the normal typed HIR path before backend selection. Exercise `--no-std` according to G0 evidence. Keep package dependencies explicit. Include the generator, descriptor, toolchain, imported files and configuration in any reuse decision. Continue declining accelerator cache hits until the dependency closure is proven.

### G4 · Prove equivalence and delete the special path

| Boundary | Positive case | Failure control |
| --- | --- | --- |
| Public source | Same unchanged host runs via two different aliases in separate programs | Missing alias, wrong port count, input-only read, output-only upload, hidden bridge access |
| Typing and HIR | Generic wrapper and direct call agree on receiver, ABI, effects and ownership | Force stale generated declaration, payload width mismatch and a missing effect |
| Runtime | Fresh and prepared runs agree with reference outputs. Bidirectional buffers preserve prior writes. | Wrong owner, expired token, double prepare, failed transfer and invalid overlap |
| Vulkan and CUDA | Check the documented queue and synchronous paths on actual supported devices | Unsupported CUDA enqueue, queued failure at completion and read before execution |
| Residency and cost | Use [resident GEMV](../../scripts/check_resident_gemv.py) at both established sizes. Require 101 completed launches and no weight transfer between launches. Compare Rubedo outputs, first-call and steady-state costs. | A 100-launch trace must fail. Inject an extra transfer and verify detection. Separate unavailable hardware from a pass. |

Compare host IR and linked calls for extra allocations, reflection, pointer conversions, dynamic dispatch and transfers. Compare clean build time and host latency at matching geometry before and after. Require same-configuration correctness before reporting device timings. When the evidence passes, switch the default and delete the Rust public-method template, parse-and-rewrite loop, host spelling table and conditional stdlib injection. Retain only necessary ABI generation and validation. Remove temporary comparison switches and obsolete tests that pin implementation text, preserving behavioral controls.

The decisive retirement demonstration is a library-only extension and an unrelated generated module using the same installed compiler. A grep for names is supporting evidence only. If a stage fails, keep the last qualified path, preserve the counterexample and amend this plan. No permanent duplicate implementations.

### Documentation and release responsibilities

Update [GPU architecture](../architecture/gpu-offloading.md), [macro staging](../architecture/macro-system.md), [runner usage](../guides/running-abv.md), [the SPEC](../../spec/SPEC.md) and examples alongside the implementation. Explain who owns the ABI, how library authors obtain checked facts, which operations depend on a device and how failures surface. Preserve rationale for bridge privacy, exact byte-port handling, single-session limits and operation numbering when code moves. Update tutorial and editor support only if approved syntax changes.

## Release evidence and historical baseline

For each implementation commit, retain a failing control and a positive floor, gate manifests, exact revision and scope, and the decision for any unavailable check. Run the repository quick gate and complementary conformance, build without new warnings, Praetor for affected directories, determinism and relevant Kani checks. Run full before pushing shared analysis changes. Include browser and real-device evidence where required. Refresh GitHub, reconcile main and clean owned scratch outputs. Never close an issue solely because a structural migration landed.

The following table reproduces the last [complete measurement record](2026-12-20-133740-compiler-feedback-speed.md). The only tracked difference from 1c412d1f9 to this plan's starting revision was documentation. These are historical observations from five paired samples per timed row, bound 50 million except accelerator 50 thousand. They are not a fresh run or a claim that the candidate has improved. Before performance edits capture a clean release build and the complete runtime harness at the actual starting commit. Append the full candidate table after each batch, with compiler flags, target, geometry, host load, correctness, failures and sample spread. Do not substitute historical measurements for those runs.

| Benchmark | Briev | C | Ratio | Winner | Correct |
| --- | --- | --- | --- | --- | --- |
| ring_buffer | 0.048012s | 0.046771s | 1.0265x | C | MATCH |
| float_math | 0.045187s | 0.075069s | 0.6019x | Briev | MATCH |
| float_math_nonzero | 0.146320s | 0.163958s | 0.8924x | Briev | MATCH |
| sparse_dispatch | 0.049995s | 0.048416s | 1.0326x | C | MATCH |
| print_loop | 0.026358s | 0.049969s | 0.5275x | Briev | MATCH |
| nbody_newton | 4.194759s | 6.184100s | 0.6783x | Briev | MATCH |
| nbody_newton_accel | 1.261863s | 0.093472s | 13.4999x | C | MATCH |
| nbody_sqrt | 2.119101s | 2.822831s | 0.7507x | Briev | MATCH |
| nbody_sqrt_idio | 2.381426s | 1.877612s | 1.2683x | C | MATCH |
| fasta | 0.194675s | 0.262717s | 0.7410x | Briev | MATCH |
| fannkuch_redux | 0.053141s | 0.052482s | 1.0126x | C | MATCH |
| mandelbrot | 0.637309s | 0.588650s | 1.0827x | C | MATCH |
| kalman_filter_runtime | 0.417715s | 0.430340s | 0.9707x | Briev | MATCH |
| knucleotide | 0.187172s | 0.177380s | 1.0552x | C | MATCH |
| cancel_math | 0.049195s | 0.053241s | 0.9240x | Briev | MATCH |
| bit_clear | 0.000422s | 0.000331s | 1.2737x | C | MATCH |
| queue_drain | 0.024899s | 0.046413s | 0.5365x | Briev | MATCH |
| queue_drain_sym | 0.025656s | 0.044044s | 0.5825x | Briev | MATCH |
| queue_drain_idio | 0.177043s | 0.040842s | 4.3348x | C | MATCH |
| stack_push_pop | 0.018712s | 0.043513s | 0.4300x | Briev | MATCH |
| interval_step | 0.052780s | 0.053314s | 0.9900x | Briev | MATCH |
| telemetry_stream | 0.132330s | 0.147281s | 0.8985x | Briev | MATCH |
| pid_control | 0.306265s | 0.302384s | 1.0128x | C | MATCH |
| matrix_pipeline | 0.248035s | 0.228173s | 1.0870x | C | MATCH |
| accumulator_flush | 0.075616s | 0.122539s | 0.6171x | Briev | MATCH |
| sweep_sparse | 0.154800s | 0.147209s | 1.0516x | C | MATCH |
| sweep_mid | 0.142538s | 0.148180s | 0.9619x | Briev | MATCH |
| sweep_dense | 0.301623s | 0.317076s | 0.9513x | Briev | MATCH |
| sweep_arr | 0.302600s | 0.321511s | 0.9412x | Briev | MATCH |
| series_converge | 0.000474s | 0.000328s | 1.4442x | C | MATCH |
| global_lifetime | 0.023780s | 0.054040s | 0.4400x | Briev | MATCH |
| deep_recursion | 0.000324s | 0.000452s | 0.7171x | Briev | MATCH |
| arena_churn | 0.029980s | 0.070246s | 0.4268x | Briev | MATCH |
| linked_list | 0.860561s | 1.635854s | 0.5261x | Briev | MATCH |
| hash_ops | 0.850806s | 0.744619s | 1.1426x | C | MATCH |
| hash_ops_idio | 1.879714s | 0.626138s | 3.0021x | C | MATCH |
| enemy_swarm | 0.094944s | 0.105203s | 0.9025x | Briev | MATCH |
| recommender | 0.011664s | 0.010787s | 1.0813x | C | MATCH |
| ws_frame | 0.012367s | 0.011486s | 1.0767x | C | MATCH |
| fsm_dispatch | 0.136899s | 0.159511s | 0.8582x | Briev | MATCH |
| arena_bump | 0.525148s | 0.049983s | 10.5065x | C | MATCH |
| spsc_ring | 0.170970s | 0.071758s | 2.3826x | C | MATCH |
| bridge_glue | done |  |  |  | MATCH |
| bridge_multi | done |  |  |  | PASS |

## Change history

- 2026-12-20T15:42:59+01:00 — Created in Europe/Amsterdam at b3a8f0791. Cross-checked the issue inventory and traced the alias, port description, generated interface, runtime dispatcher and macro stage restrictions. Implementation and acceptance trials remain pending.
