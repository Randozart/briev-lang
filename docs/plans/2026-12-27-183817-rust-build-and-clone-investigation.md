---
schema: "codex-work-plan/v1"
created_at: "2026-12-27T18:38:17+01:00"
timezone: "Europe/Amsterdam"
status: "completed"
baseline_commit: "2f0a949f45e91854aa031977f94568c33a648208"
supersedes: []
superseded_by: []
related: ["docs/plans/2026-12-26-173155-blood-performance-baseline-probes.md"]
---

# Rust build latency and cloning in Briev

## Purpose

Investigate F8 on 2f0a949f4. Distinguish Rust build latency from copying when brievc runs.

## Approach and alternatives

Use a disposable archive, timed linker wrapper, clean and repeated edit controls, job and artifact variants and runtime profiles. Inspect generated Rust code and ownership contracts. Preserve raw logs outside the checkout.

- A static census cannot assign CPU cost. Reject broad borrowing changes if a measured hotspot and a safe replacement are missing. Reject concurrency changes if the critical path or memory pressure cancels throughput gains.

## Scope and documentation

Research and documentation only. No tracked build policy, compiler, SPEC, test or dependency changes. Preserve unrelated edits and record counterevidence and limitations.

## Verification

- Check exit status, linked outputs, nonzero profiler observations, toolchain versions, source identity, build flags, interference and documentation links. Compare with the prior F8 pilot. Clean disposable artifacts.

## Results and evidence

**Prioritize the compiler library's incremental build cost.** The measurements
support a targeted removal of redundant registry copies when Briev runs.
They provide little evidence for a compiler-wide rewrite to use borrowing
as a way to make Rust builds faster.

### What was measured

I used a disposable archive of `2f0a949f4` on Linux x86-64, Xeon E5-2697A v4,
32 logical CPUs, 39 GiB RAM, rustc 1.94.1 (LLVM 21.1.8). Each main arm
started with a fresh target directory and the existing offline dependency cache.
The first command was `cargo build --bin brievc --locked --offline --timings -j 2`.
I repeated it unchanged, then appended one newline to `src/main.rs` and
rebuilt, then one to `src/analysis/mod.rs` and rebuilt. I alternated the
two edits three times. The next arm repeated the sequence with eight jobs.
These edits measure the cost of invalidating a unit while preserving its
meaning. They do not predict the cost of changing a public type.

The Linux harness recorded monotonic elapsed time and wait4 child resource
usage. Cargo's per-unit report includes work inside rustc. A wrapper timed
the underlying /usr/bin/cc invocation, which already uses LLD. Link time is
inside binary time. Cargo may overlap units. Neither interval should be
added to the build total. A fresh target does not flush the OS page cache.
Other projects were building on the same host, including debug and release
Rust jobs. The order was fixed. Treat the results as provisional, especially
wall-time differences between configurations. The two-job limit in
[Cargo configuration](../../.cargo/config.toml) protects memory under load.

The [previous shared-host pilot](2026-12-26-173155-blood-performance-baseline-probes.md)
on `ef9edab7d` measured 192.53 s clean, 0.40 s unchanged, 1.73 s CLI and
16.42 s analysis. Different revisions and machine load prevent a regression
claim. This investigation changes no compiler behavior. It makes no claim
about optimized Briev programs versus C or release-profile Rust builds.

### What cloning means here

The archive contains 8,765 literal `.clone()` occurrences across 498 Rust files
under src, including tests and comments. There are also 1,049 `.cloned()`,
326 `.copied()` and 48 `.copy(` occurrences. These counts measure spelling.
For example, [reclamation's copy](../../src/analysis/reclamation.rs) records
a dataflow constraint. Rust can reuse one compiled clone implementation at
many call sites. Its runtime cost depends on the type, size and execution
frequency. Replacing it with a borrow may require different ownership
boundaries and still requires Rust to check the calling code.

The earlier AssemBLOCK trace at this revision covered 2,030 roots. Its
[owner timing](../../src/hir/reclamation.rs) recorded 10.377 s cloning,
7.609 s building, 91.786 s solving, 62.571 s planning and 18.821 s reducing.
Cloning accounts for 5.4% of these summed intervals. They overlap across
workers. Saving all 10.377 s of work would not establish a 10.377 s wall
saving. The [graph](../../src/hir/reclamation/graph.rs) already shares
the type universe, casts and several declaration indexes through Arc.
Each owner modifies facts and can register specializations. Sharing mutable
state between sibling roots could change proofs. Profile remaining owned
collections and copy-on-write detachments before changing this design.

### Primary references

- [Cargo timings](https://doc.rust-lang.org/cargo/reference/timings.html) describes unit duration and concurrency.
- [Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html) distinguishes limited debug information from full type and variable information.
- [Rust Clone](https://doc.rust-lang.org/std/clone/trait.Clone.html) and [Arc](https://doc.rust-lang.org/std/sync/struct.Arc.html) describe type-specific cloning and shared allocations.

### Where rustc spent time

I profiled the library separately with eight jobs, dependencies available,
a new incremental directory, then one analysis newline. The stable binary
ran its internal diagnostics only for this disposable library probe with
`RUSTC_BOOTSTRAP=briev_compiler` and `cargo rustc --lib` with
`-Ztime-passes`, `-Zdump-mono-stats` and JSON statistics. These flags
are version-specific. The first invocation misplaced Cargo options after
the rustc separator and failed. Both corrected runs succeeded. This
instrumented rustc total excludes Cargo overhead and the separate CLI.

| rustc interval in seconds | Fresh library | Analysis edit |
|---|---:|---:|
| Total | 88.97 | 19.72 |
| Type checking | 16.05 | 0.50 |
| MIR borrow checking | 16.45 | 0.17 |
| Monomorphization graph walk | 10.11 | 4.30 |
| Code generation (codegen_crate) | 29.76 | 0.18 |
| Library link including archive production | 7.01 | 3.66 |

Intervals can nest. In the edit profile, crate metadata took 5.52 s
including the graph walk, serializing the dependency graph took 3.24 s
and macro expansion took 2.24 s. The library link here is separate from
the final CLI linker measured above. The edit's Cargo invocation took
28.03 s overall, leaving 8.31 s outside the measured rustc interval.
The profile cannot assign that difference to a specific cause.

The fresh library reported 120,833 instantiations and a total rustc
size estimate of 4,546,410. Names ending in `::clone` contributed 1,106
instantiations and 23,614 estimated units (0.52%). Including every name
containing `::clone` gave 1,695 and 79,406 (1.75%). BTreeMap subtree
cloning accounted for 31,960 estimated units across 85 instantiations.
For scale, slice iterator fold alone had 1,116 instantiations and
152,892 estimated units. This is a name filter over compiler estimates.
It misses work in callers and unrelated helper names, includes some
iterator adaptors, and measures neither exact object bytes nor percentage
of CPU time. Neither estimate bounds what a redesign could save.

A reduced number of generic instantiations could benefit both clean and
incremental builds. An isolated experiment should compare a heavily reused
generic helper with a smaller shared implementation, measuring generated
instances, actual rebuilds and compiler throughput. The profile does not
justify removing iterators, changing public ownership APIs or splitting the
crate on the basis of source counts.

### Rust development build results

All times below are seconds. Edits show medians with individual observations
in parentheses. Each baseline build exited successfully.

| Jobs | Fresh target | Unchanged | CLI edit | Analysis edit | Analysis library unit | Analysis final link |
|---|---:|---:|---:|---:|---:|---:|
| 2 | 197.00 | 0.21 | 1.96 (1.69, 2.62, 1.96) | 24.56 (25.89, 24.56, 21.29) | 21.97 | 1.17 |
| 8 | 118.12 | 0.25 | 1.73 (1.73, 1.98, 1.68) | 24.37 (24.72, 24.37, 23.67) | 21.36 | 1.04 |

The eight-job clean arm saved 79 s with similar child CPU totals (312 vs
313 s). Peak child RSS rose from 3.94 to 4.74 GiB. This is the maximum
for one child, not whole-build memory. Both settings spent almost the same
elapsed time on a typical analysis edit. A negative control edited only
[an integration test](../../tests/frontend_timings.rs) and rebuilt the CLI
in 0.254 s with zero Cargo units rebuilt. One free reviewer suggested that
control. Two other delegated reviews returned no usable result.

The [manifest](../../Cargo.toml) requests both a Rust library and a
static library. Even a binary build produced a 646 MiB rlib and 849 MiB
static archive. Changing only that declaration to lib in the archive and
warming the new configuration gave 19.14 and 18.88 s for analysis edits.
The library unit took 14.89 and 14.81 s. Total child CPU was 16.45 and
16.82 s versus 15.61–16.55 s with both outputs. The unchanged lib-only
run itself took 4.17 s with no rebuilt units, so the apparent elapsed
saving is especially sensitive to host I/O. The static library exported
by the package is distinct from the GPU runtime archive built by
[build.rs](../../build.rs). Removing either by default needs a consumer
audit and explicit packaging checks.

### Controlled experiment on actual clones

[TypeUniverse::clone](../../src/type_universe/mod.rs) copies the type map,
warnings and mutex-protected pending diagnostics. The LLVM helper
[ensure_typed_value](../../src/backend/llvm/helpers.rs) takes an unused
`_universe` argument. In the scratch tree I passed None in place of
`self.ctx.type_universe.clone().as_ref()` and its backend equivalent at
21 direct sites in emit_expr, emit_stmt, emit_toplevel and intrinsics.
Two more sites bind the clone to a local first and stayed unchanged.
This isolates unnecessary argument evaluation without changing lifetimes.
The experiment does not cover useful clones or all possible borrow designs.

Alternating the change on, off, on, off took 26.74, 30.32, 27.75 and
34.15 s to rebuild the Rust binary. Child CPU was 22.99, 23.17, 23.12
and 25.19 s. The last link alone took 3.88 s versus 1.12–1.25 s for the
others. These are transitions in four source files and two samples per
direction. They cannot establish a stable clean-build benefit or extrapolate
to removing all clones. Both forms still need TypeUniverse::clone elsewhere.

### What changed when running brievc

I compiled three flat scripts using both debug binaries. Each initializes
an Int array of length N with values 0 through N−1, reads an index from
`get_env_int!("BOUND") % N` and prints the indexed element. Each size
used stock, modified, modified, stock, stock, modified in that order.
I measured fresh processes with `BRIEV_PHASE_TIMINGS=1`, LLVM output only,
and counted hits on the type map copy at line 119 separately under GDB.

| Elements | Clone hits stock → modified | Median backend seconds | Median whole command seconds |
|---:|---:|---:|---:|
| 8 | 229 → 189 | 1.119 → 1.173 | 3.145 → 3.019 |
| 256 | 725 → 189 | 1.272 → 1.150 | 3.381 → 3.166 |
| 1,024 | 2,261 → 189 | 1.505 → 1.320 | 3.338 → 3.122 |

All six LLVM files for each size had identical SHA-256 digests. For each
size and binary I linked one output using Clang O1 and the C runtime,
then checked the printed result at 0, 7, N−1 and N+1. All 24 checks passed.
The hit difference was exactly 2N + 24 on these probes. The 1,024-element
case saved 2,072 registry copies and about 12% of backend time. The
smallest case had a slower median backend. This shows a scaling problem
in the tested path. It does not predict release throughput, other programs
or the time to compile Rust. Removing the parameter would also remove
locking and the possibility of observing a poisoned mutex in this clone.
Check diagnostic behavior and all callers before landing such a change.

### Feedback alternatives and next decisions

1. **Use check for early feedback.** After warming the check cache,
   `cargo check --bin brievc` took 7.25 and 7.01 s after analysis edits.
   Its initial invocation took 62.21 s. It omits executable generation.
   Keep the required build and test gates.
2. **Trial limited debug information first for executable development.**
   At eight jobs with both outputs, `CARGO_PROFILE_DEV_DEBUG=1` gave
   102.90 s fresh, 0.56 s unchanged, 1.72 and 1.60 s CLI, 20.46 and
   15.66 s analysis. Analysis child CPU fell to 13.31 and 12.93 s.
   The rlib and static archive fell to 325 and 446 MiB. The tradeoff is
   loss of type and variable-level debugging. Keep full symbols available.
3. **Repeat on an idle host before changing defaults.** Interleave full
   and limited debug builds with and without the package static archive,
   using separate warmed targets. Include real private body and public
   signature changes, peak aggregate memory, storage writes and the same
   test selection. Reject a policy change if benefits disappear or required
   artifacts, debugging or checks suffer. Consider a crate boundary only
   if repeated profiles still show expensive unrelated work after edits.
4. **Measure test fan-out separately.** Building frontend_timings and
   cli_args_test together with cargo test --no-run took 104.63 s initially,
   then 24.74 and 21.92 s after analysis edits. The library took 19.90
   and 19.92 s. Both edits invoked four linkers for the two tests, tokens
   and brievc. Jobs overlap. These measurements cover compilation only.
   Count all links and compare the same executed test inventory before
   proposing consolidation.
5. **Remove the unused universe argument in a separate reviewed change.**
   Audit the two indirect clones alongside the 21 direct ones. Compare
   optimized compiler runs on the probes and a representative application,
   validate IR, diagnostics and native results, and run the repository
   gates. Keep graph ownership changes separate.

### Evidence and change history

- 2026-12-27T18:38:17+01:00 — Investigation planned before edits.
- 2026-12-27T19:01:21+01:00 — Completed the scratch experiments.
  Local evidence under cache key `briev-f8.Kju27qTx` includes the harnesses,
  Cargo HTML reports, linker records, rustc profiles, debugger counts and
  output hashes. Only the investigation and roadmap belong in the repository.
  No compiler, build configuration, language contract or test changes.
