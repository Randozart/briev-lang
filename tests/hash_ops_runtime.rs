//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Check native benchmark outputs against independent arithmetic oracles.
#![cfg(all(target_os = "linux", target_env = "gnu", target_arch = "x86_64"))]

use std::process::Command;

fn native_output(name: &str) -> String {
    let dir = tempfile::tempdir().unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "build",
            &format!("benchmarks/{name}.bv"),
            "--stdlib-path",
            "lib/std",
            "--out",
        ])
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(build.status.success(), "{build:?}");

    let run = Command::new(dir.path().join(name))
        .env("MALLOC_PERTURB_", "42")
        .env("BOUND", "20000000")
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    String::from_utf8(run.stdout).unwrap()
}

#[test]
fn bucket_sums_do_not_depend_on_allocator_contents() {
    // 2026-12-22: force nonzero fresh pages on glibc. The odd multiplier
    // visits every bucket once before repeating, so the second pass adds
    // the initial prefix sum again. Revisit this oracle if the hash changes.
    let sum = |n: u64| n * (n + 1) / 2;
    let expected: String = (1..=4)
        .map(|step| {
            let n = step * 5_000_000u64;
            let total = sum(n) + sum(n.saturating_sub(1 << 24));
            format!("{total}\n")
        })
        .collect();
    assert_eq!(native_output("hash_ops"), expected);
}

#[test]
fn seeded_fifo_drains_back_to_one_across_wraps() {
    // At tick n the seed and counters 0 through n-2 have been removed.
    let expected: String = (1..=4)
        .map(|step| {
            let n = step * 5_000_000u64;
            format!("{}\n1\n", (n - 2) * (n - 1) / 2)
        })
        .collect();
    assert_eq!(native_output("queue_drain"), expected);
}

#[test]
fn arena_ticks_sum_every_stored_counter() {
    let expected: String = (1..=4)
        .map(|step| {
            let n = step * 5_000_000u64;
            format!("{}\n", n * (n - 1) / 2)
        })
        .collect();
    assert_eq!(native_output("arena_churn"), expected);
}
