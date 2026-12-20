# Where Briev compilation and test time goes

Research snapshot, 20 December 2026. The immediate opportunity is to reduce repeated compilation and contention **while keeping every correctness check**. The longer-term opportunity is to reuse work across edits to Briev programs.

## What was measured

Local probes used existing debug and release compilers at `907ba7a01` on an eight-logical-CPU Linux host. Both passed [freshness](../../src/main.rs), which checks modification times under src and config. This is weaker evidence than a clean rebuild. Rust was 1.94.1 and Clang was 23.1.5. Two DeepSeek V4.1 Flash reviews identified profile and cache risks. Local measurements and source inspection supplied the results.

The recent [quick gate](../../scripts/gate.sh) manifest identified HEAD `3f5246b45` with working changes, run ID `20261220T115752Z-74a30de865c7`. The full run came from the earlier #330 validation. Neither run is a controlled comparison with the other.

| Observation | Elapsed | Interpretation |
| --- | ---: | --- |
| Full release build | 4m 11s | Rebuild cost varies. A separate quick run reported lock contention. |
| Full test build | 1m 49s | 227 test binaries in the run |
| Full execution | 21m 08s | 5,389 passed, 22 skipped |
| Quick manifest | 10m 56s | 4,728 checks. Excludes the shell wrapper's 0.78s release and 0.64s dev stages. |
| Quick discovery | 42s | Includes builds needed to enumerate tests |
| Quick compiler library | 113s | Excludes conformance |
| Quick integrations | 498s | 212 passed |
| Benchmark compilation | 497s | One serial test within integrations |
| Generated stress programs | 332s | Overlaps the benchmark sweep |
| Tier-one executable sweep | 183s | Overlaps both |
| Separate conformance run | 204s | Frontend checks run outside quick |

The last three integration workloads overlap. Adding their times overstates the opportunity. Across seven passing quick manifests from December 19–20, integration time ranged from 392 to 498 seconds. The benchmark test took 391–497 seconds. It often finished last, but speeding it up alone can move the bottleneck to another test.

## Compilation and linking

The [benchmark sweep](../../tests/benchmark_compile.rs) reads the harness list, skips entries without standalone sources and calls Cargo's compiler once per source. The [IR pins](../../tests/ir_skeleton.rs) use a freshly checked release binary. For the comparison we alternated which profile ran first per input, invoked `build --llvm` in separate temporary outputs and compared the raw files before normalization. Benchmarks used the harness test's explicit stdlib path. No link or runtime measurements enter these totals.

| Corpus | Debug | Release | Ratio | Identical IR |
| --- | ---: | ---: | ---: | ---: |
| High-risk pins | 43.443s | 6.894s | 6.30× | 21/21 |
| Standalone benchmarks | 104.527s | 17.008s | 6.15× | 46/46 |
| Total | 147.970s | 23.902s | 6.19× | 67/67 |

These single passes establish equivalence for successful outputs in this sample only. [Backend verification](../../src/backend/mod.rs) uses debug assertions for AST/HIR reclamation agreement and panics on HIR verification failures where release can print a diagnostic. Preserve those behaviors and overflow checks. A separate optimized test profile also costs time to build. Count that cost after a Rust edit.

Three-run medians in seconds for separate commands follow. The link used [the smoke test's Clang flags](../../tests/daily_use_smoke.rs), including O3, native tuning, fast math and LTO. These probe compiler latency, not application arithmetic parity. The host was shared and some other probes overlapped.

| Input | Debug check | Debug LLVM build | Release check | Release LLVM build | Release IR link |
| --- | ---: | ---: | ---: | ---: | ---: |
| Minimal terminating node | 0.579 | 2.113 | 0.129 | 0.473 | 0.322 |
| arena_smoke | 0.389 | 3.146 | 0.080 | 0.463 | 0.568 |
| iir_filter | 0.485 | 1.860 | 0.083 | 0.342 | 0.272 |

Each LLVM build includes frontend work. Subtracting separate command timings cannot isolate LLVM itself. On the minimal input `node entry [beginprogram][true] { endprogram 0; }`, disabling the prelude with `--no-std` gave 0.118s debug and 0.043s release. The external fixture used the repository's lib directory as the stdlib root. This changes the input graph and downstream processing. It motivates profiling [prelude expansion and the typed frontend](../../src/pipeline.rs) before deciding what to cache.

### Separate correctness finding

Both profiles rejected the following external fixture under `build --llvm --no-std`. The emitted module called `@__print_int` without a declaration or definition. Normal prelude compilation succeeded.

```briev
node entry [beginprogram][true] { Print#(42); }
```

This differs from the integer-only [#312 coverage](../../tests/issue312_no_std_prelude.rs). Keep the verifier active. Resolve the intrinsic's no-stdlib contract separately and test the diagnostic or valid lowering. This report records a reproduction, not a fix.

## Scheduling

[Quick selection](../../scripts/gate_selection.py) requests eight nextest slots. [Full](../../scripts/gate.sh) requests four. [Cargo](../../.cargo/config.toml) limits build jobs to two. These are separate controls. The smoke sweep launches one thread per fixture (168 sources), and [ownership analysis](../../src/analysis/reclamation/owner_jobs.rs) can use four workers per compiler. These are upper bounds on fan-out, not counts of simultaneously runnable CPUs.

| Concurrent debug compilations | Wall seconds | Child CPU seconds | Median task seconds |
| ---: | ---: | ---: | ---: |
| 1 | 18.71 | 30.31 | 2.19 |
| 4 | 8.53 | 38.42 | 3.64 |
| 8 | 8.72 | 40.20 | 6.57 |
| 2 | 11.28 | 33.37 | 2.57 |
| 1 repeated | 20.78 | 32.43 | 2.34 |

Inputs were iir_filter, float_math, ws_frame, ring_buffer, precompute_sum, sparse_dispatch, nbody_newton and print_loop. All eight IR files matched across runs. Four workers minimized elapsed time in this sample while consuming more CPU than one. The individual string_match_cleanup_phi smoke test took 171s in the gate. A separate probe took 6.191s to compile, 1.325s to link and 0.001s to print the expected `x|`. Load differed. Test bounded concurrency across the entire gate before choosing a limit.

## Reuse across tests and edits

A private copy of [the native cache fixture](../../tests/tier2_test_runner.rs) used a runtime environment value, a golden file and an imported answer changed from 42 to 43. Cold means no usable executable for that compiler. No OS caches were flushed.

| Test invocation | Debug seconds | Release seconds |
| --- | ---: | ---: |
| Cold | 2.711 | 0.800 |
| Warm | 0.235 | 0.022 |
| Changed runtime value, stale golden correctly failed | 0.226 | 0.020 |
| Corrected golden, same executable | 0.231 | 0.023 |
| Imported source edited, executable rebuilt | 2.742 | 0.760 |
| Warm after edit | 0.231 | 0.023 |

The [native runner](../architecture/test-runner.md) fingerprints the compiler and dependencies, including missing resolution candidates, and reruns the executable. Its [implementation](../../src/test_cache.rs) deliberately declines incomplete accelerator and library evidence. The [earlier Codebender run](../plans/2026-12-19-linked-cache.md) also saw strong warm reuse. A compiler rebuild changes the key, so cross-run hits alone cannot solve the compiler development loop.

We found 46 distinct literal calls to the standard smoke build helper whose fixture names also occur in the tier-one directory. The sweep and individual tests use the same harness link profile but can use different runtime environments and assertions. Measure identical build requests before claiming 46 reusable hits. Keep sanitizer profiles separate and preserve independent runs, compile-fail diagnostics and interpreter blocks.

The [import resolver](../../src/import_resolver.rs) reuses modules within a compilation. The [module cache](../../src/cache.rs) has interface hashes but its constructor appeared only in its own Rust tests. A signature alone cannot represent macro expansion, contracts, proofs or observable layout choices. Start with immutable inputs whose dependencies can be demonstrated.

## External mechanisms reviewed on 20 December 2026

- [Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html) allow optimization and debug assertions to be configured independently. Measure rebuilds as well as execution.
- [Nextest scheduling](https://nexte.st/docs/configuration/threads-required/) can reserve multiple slots for a heavy test. It cannot bound threads created inside the test and can lengthen the run.
- [sccache Rust documentation](https://github.com/mozilla/sccache/blob/main/docs/Rust.md) and [argument handling](https://github.com/mozilla/sccache/blob/main/src/compiler/rust.rs) describe incremental and linker restrictions. Default reuse excludes incremental crates and final binary links. Path normalization risks embedding another checkout's paths. No local installation or hit-rate trial was performed.
- [Rust incremental dependency tracking](https://rustc-dev-guide.rust-lang.org/queries/incremental-compilation-in-detail.html) provides a model for stopping invalidation when a recomputed result is unchanged. Briev would need to track its own semantic dependencies before adopting this approach.

## Next decision

The [engineering plan](../plans/2026-12-20-133740-compiler-feedback-speed.md) records the follow-up 46-program scheduling comparison, the proposed whole-gate experiment and criteria for accepting or rejecting each change.
