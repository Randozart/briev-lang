# Gate Speedup Plan

## Findings

### Current state
- **4476 tests** in `quick` mode
- **~20 min wall-clock** (interrupted by 1800s timeout)
- **8 CPUs** on this box
- nextest runs with `-j 4` (parallelism 4)

### The bottleneck: `daily_use_smoke`
This suite compiles, links, and runs the entire `tests/tier1/` corpus:
- **159 `.bv` files**, **157 `.golden` sidecars**
- Each program: ~1.3s (brievc build) + ~0.6s (clang link) + ~0.002s (run) = **~2s per program**
- **Serial execution**: 159 × 2s = **~5 min** for the corpus sweep alone

The `sweep_fixtures` function (tests/daily_use_smoke.rs:582) loops over all fixtures serially:
```rust
for name in fixtures {
    // build + link + run one program
}
```

### Other slow suites
- `bv_stress`: 50 random programs, similar serial sweep
- `memory_campaign`: ASan builds (slower, ~3s per program)
- `benchmark_compile`: compiles all harness benchmarks (~5 min)

## Proposed changes

### 1. Parallelize `daily_use_smoke` corpus sweep
**File:** `tests/daily_use_smoke.rs`

Replace the serial loop in `sweep_fixtures` with a parallel version using `std::thread::scope` (no new dependencies):

```rust
fn sweep_fixtures(dir: &std::path::Path, fixtures: &[String]) -> Sweep {
    let mut ran = 0;
    let mut lib = 0;
    let mut pinned = 0;
    let mut failures: Vec<String> = Vec::new();

    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for name in fixtures {
            let name = name.clone();
            let dir = dir.to_path_buf();
            handles.push(scope.spawn(move || {
                let src = std::fs::read_to_string(dir.join(format!("{name}.bv"))).unwrap();
                if is_library_surface(&src) {
                    match try_build_library_in(&dir, &name) {
                        Ok(_) => Ok((0, 1, String::new())),
                        Err(e) => Err(format!("{name}: {e}")),
                    }
                } else {
                    match try_build_link_run_in(&dir, &name, "corpus", &[("BOUND", "5")]) {
                        Ok(out) => {
                            // golden check
                            let golden = dir.join(format!("{name}.golden"));
                            if let Ok(expect) = std::fs::read_to_string(&golden) {
                                let expect = expect.strip_suffix('\n').unwrap_or(&expect).to_string();
                                let out = out.strip_suffix('\n').unwrap_or(&out).to_string();
                                if out != expect {
                                    return Err(format!(
                                        "{name}: stdout drifted from {} (got {:?})",
                                        golden.display(), out
                                    ));
                                }
                            }
                            Ok((1, 0, out))
                        }
                        Err(e) => Err(format!("{name}: {e}")),
                    }
                }
            }));
        }

        for handle in handles {
            match handle.join() {
                Ok(result) => {
                    match result {
                        Ok((r, l, _)) => {
                            ran += r;
                            lib += l;
                        }
                        Err(e) => failures.push(e),
                    }
                }
                Err(_) => failures.push("thread panicked".to_string()),
            }
        }
    });

    Sweep { ran, lib, pinned, failures }
}
```

**Expected speedup:** 5 min → ~1 min on 8 CPUs

### 2. Bump nextest parallelism from `-j 4` to `-j 8`
**File:** `scripts/gate_selection.py`

```python
command += [
    "-j",
    "8",  # was "4"
    ...
]
```

**Expected speedup:** ~20% across all suites

### 3. (Optional) Parallelize `bv_stress` corpus sweep
**File:** `tests/bv_stress.rs`

The `bv_stress_per_commit` test has a `Gate` struct with mutable state, so parallelization is harder. Skip this for now — the `daily_use_smoke` parallelization gives enough speedup.

**Not doing this now.**

### 4. (Optional) Cache compiled binaries
If a `.bv` file hasn't changed since the last build, skip recompilation. This is a bigger change but would help iterative development.

**Not doing this now** — the parallelization gives enough speedup.

## Verification results

**Before:** 23m 21s wall-clock (baseline, 3 failures from division work)
**After:** 16m 22s wall-clock (30% speedup, 0 failures)

**All 4476 tests pass.** The 3 baseline failures were from the division work (uncommitted changes in the worktree from the parallel session), not from the gate speedup work.

## Risks

- **Race conditions:** The `sweep_fixtures` function uses a unique `slot` per fixture (`corpus`), so there's no race on the output directory. Each fixture gets its own subdirectory (`target/briev_daily_use_smoke/{name}__corpus`).
- **Memory:** 8 parallel clang processes, each using ~100-200MB, is fine on this box (32GB RAM).
- **No new dependencies:** Uses `std::thread::scope`, which is in the standard library.

## Out of scope

- **`memory_campaign` ASan builds:** Slower due to ASan instrumentation, but the parallelization helps.
- **`benchmark_compile`:** Compiles all benchmarks serially. Could be parallelized, but it's only ~5 min and not the main bottleneck.
- **`ir_skeleton` refresh:** Already fast (~17s).

## Next steps

1. Implement #1 (parallelize `daily_use_smoke`)
2. Implement #2 (bump `-j 8`)
3. Run the gate and verify the speedup
4. Record the new wall-clock time in `benchmarks/RUNS.md`
