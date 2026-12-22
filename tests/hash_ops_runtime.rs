//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Check the flat hash benchmark across both first visits and bucket reuse.
#![cfg(all(target_os = "linux", target_env = "gnu", target_arch = "x86_64"))]

use std::process::Command;

#[test]
fn bucket_sums_do_not_depend_on_allocator_contents() {
    let dir = tempfile::tempdir().unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args([
            "build",
            "benchmarks/hash_ops.bv",
            "--stdlib-path",
            "lib/std",
            "--out",
        ])
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(build.status.success(), "{build:?}");

    // 2026-12-22: force nonzero fresh pages on glibc. The odd multiplier
    // visits every bucket once before repeating, so the second pass adds
    // the initial prefix sum again. Revisit this oracle if the hash changes.
    let run = Command::new(dir.path().join("hash_ops"))
        .env("MALLOC_PERTURB_", "42")
        .env("BOUND", "20000000")
        .output()
        .unwrap();
    assert!(run.status.success(), "{run:?}");
    let sum = |n: u64| n * (n + 1) / 2;
    let expected: String = (1..=4)
        .map(|step| {
            let n = step * 5_000_000u64;
            let total = sum(n) + sum(n.saturating_sub(1 << 24));
            format!("{total}\n")
        })
        .collect();
    assert_eq!(String::from_utf8(run.stdout).unwrap(), expected);
}
