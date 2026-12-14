# Separate overwrite-loop proofs from AST reclamation

PR #236 follows Phase 1 of the December 13 open-work consolidation plan.
LLVM needs the overwrite-loop proof introduced by #234 even in release HIR builds.
The loop proof needs entry-region eligibility, a declaration index, and a graph
solve for each candidate. It previously obtained eligibility by solving every
AST ownership root.

The backend now passes the reclamation plan selected for emission to the loop
pass. Release HIR emission already has the two entry-region flags in that plan.
The AST pass registers declarations on first use and runs the independence
proof for candidate loops. AST emission and the debug or diagnostic oracle
can reuse the same index to solve all ownership roots. The loop recognizer,
independence conditions and LLVM consumer retain their existing roles.

## Build times

Three release compilers were built on the same Ryzen 7 3700U using
`cargo build --release --bin brievc`. The upstream baseline was `fac855563`.
The eager control used the revised production code with only `check_ast` set
to `true`, keeping worker parallelism enabled. The split used the normal
release path. The historical downstream Codebender timings in the PR used
a different toolchain.

| Input and timed endpoint | Upstream main | Eager control | Split |
| --- | ---: | ---: | ---: |
| Codebender 561aa1e, through the LLVM verifier error (one run) | 166.22 s | 64.06 s | 41.64 s |
| Overwrite-loop fixture, linked native executable (median of three) | 3.27 s | 2.61 s | 2.48 s |
| Recommender benchmark, linked native executable (median of three) | 1.86 s | 1.60 s | 1.53 s |

Each measurement invoked the release compiler from the revised checkout with
the same input, stdlib and config paths and default HIR emission. Each run
used its own empty output directory and FFI cache. The machine ran one build
at a time. Native trials rotated the compiler order between repetitions.

```sh
BRIEV_HOME="$PWD" XDG_CACHE_HOME="$fresh_cache" BRIEV_HIR_EMIT=1 \
  /usr/bin/time -f '%e %M' "$compiler" build "$input" \
  --stdlib-path "$PWD/lib" --config-dir "$PWD/config" --out "$fresh_output"
```

All three Codebender builds emitted byte-identical LLVM IR (SHA-256
`86bb1ad19dd128ed1544bf94c95c60313c073187dcb3a84ac9060587eaac91e9`).
LLVM rejected the same undefined string global `@str.520` in `tool_parameters`
in all three. Codebender peak RSS was 409 MiB upstream, 666 MiB with the
eager control and 630 MiB with the split. The split reduced elapsed time by
35% relative to the eager control at this common endpoint.

For the native rows, the sources were
`tests/fixtures/load/reclamation_global_entry.bv` and
`benchmarks/recommender.bv`. All 18 compilations succeeded. Both the LLVM IR
and native executable matched byte for byte within each workload.

## Correctness evidence

- The overwrite-loop fixture and the borrowed-alias fixture each matched upstream
  byte for byte in both HIR and AST emission, including their native executables.
  The overwrite-loop binary completed 50,000 updates under the 32 MiB address
  space cap in both modes.
- All 4,225 selected compiler library tests passed, including the overwrite
  proof's acceptance, rejection and lazy-index regressions. The broader quick
  gate was interrupted during integrations to prioritize the isolated timings.
