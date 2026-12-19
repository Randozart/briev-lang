# Cache linked test executables

Baseline: Codebender `scripts/test.sh -j 8` took 327.45 s cold and 310.13 s warm, with 25/37 executable hits. Record actual linker file choices and missed search candidates, declining reuse on incomplete evidence. Exercise library replacement with a private archive in tier2_test_runner, document the boundary in docs/architecture/test-runner.md, and repeat both timings with a release compiler.

## Measurement

Built with `cargo build --release --bin brievc -j 6`. From the Codebender root, with an empty `target/briev_test`, ran twice:

```sh
export BRIEVC=$(realpath ../briev-lang)/target/release/brievc BRIEV_STDLIB_PATH=$(realpath ../briev-lang/lib)
/usr/bin/time -f 'elapsed=%e user=%U system=%S status=%x' scripts/test.sh -j 8
```

Cold: `elapsed=327.41 user=2238.61 system=40.69 status=0`.
Warm: `elapsed=4.66 user=9.85 system=3.02 status=0`.
Both runs passed 37 files and 39 interpreter blocks. All 37 executable paths, inodes and modification times matched. One cold/warm pair, excluding the compiler build. `cargo test --test tier2_test_runner`: 5 passed, 0 failed.
