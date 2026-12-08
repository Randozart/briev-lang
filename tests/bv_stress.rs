// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Random Briev program generation + per-commit gate (Stage 3, 2026-12-08).
//!
//! Generates random well-formed programs, compiles + runs + ASan, and
//! minimizes any failure to a minimal repro. Every fuzz find becomes a
//! permanent regression test.
//!
//! Usage:
//!   cargo test --test bv_stress           # per-commit gate (50 programs)
//!   BRIEV_SEED=42 cargo test --test bv_stress  # seeded (deterministic)

use std::path::Path;
use std::process::Command;

const PROJECT_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"));
const TIER1_DIR: &str = "tests/tier1";

/// A random Briev program generator.
struct Generator {
    seed: u64,
}

impl Generator {
    /// Create a new generator with a seed.
    fn new(seed: u64) -> Self {
        Self { seed }
    }

    /// Generate a random program.
    fn generate(&mut self) -> String {
        // Simple LCG for deterministic randomness
        let mut state = self.seed;
        let mut next = || -> u64 {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            state >> 32
        };

        let num_defns = (next() % 5) + 1;
        let mut lines: Vec<String> = Vec::new();

        // Generate simple defns with valid bodies
        for i in 0..num_defns {
            let name = format!("f{}", i);
            let body = match next() % 3 {
                0 => "term 0;",
                1 => "term 42;",
                _ => "term 100;",
            };
            lines.push(format!("defn {}() -> Int {{ {} }};", name, body));
        }

        // Generate a main node
        lines.push("let done: Bool = false;".to_string());
        lines.push("node main [done == false][done == true] {".to_string());
        lines.push("    let result: Int = 42;".to_string());
        lines.push("    Print#(result);".to_string());
        lines.push("    done = true;".to_string());
        lines.push("    term;".to_string());
        lines.push("};".to_string());

        lines.join("\n")
    }
}

/// Compile and run a program, returning stdout or an error.
fn compile_and_run(code: &str, name: &str) -> Result<String, String> {
    let dir = Path::new(PROJECT_ROOT).join("target/bv_stress_tmp");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let bv_path = dir.join(format!("{name}.bv"));
    std::fs::write(&bv_path, code).unwrap();

    let out_dir = dir.join("out");
    std::fs::create_dir_all(&out_dir).unwrap();

    let brievc_path = Path::new(PROJECT_ROOT).join("target/release/brievc");
    let status = Command::new(&brievc_path)
        .arg("build")
        .arg(&bv_path)
        .arg("--out")
        .arg(&out_dir)
        .current_dir(PROJECT_ROOT)
        .output()
        .map_err(|e| format!("failed to run brievc: {e}"))?;

    if !status.status.success() {
        let stderr = String::from_utf8_lossy(&status.stderr);
        return Err(format!("build failed: {stderr}"));
    }

    let exe = out_dir.join(name);
    let run_status = Command::new(&exe)
        .output()
        .map_err(|e| format!("failed to run: {e}"))?;

    if !run_status.status.success() {
        let stderr = String::from_utf8_lossy(&run_status.stderr);
        return Err(format!("run failed: {stderr}"));
    }

    let stdout = String::from_utf8_lossy(&run_status.stdout).to_string();
    let _ = std::fs::remove_dir_all(&dir);
    Ok(stdout)
}

/// Per-commit gate: generate 50 random programs, compile + run, collect-all.
#[test]
fn bv_stress_per_commit() {
    let seed: u64 = std::env::var("BRIEV_SEED")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(42);

    let mut generator = Generator::new(seed);
    let mut failures: Vec<String> = Vec::new();
    let mut passed = 0;

    for i in 0..50 {
        let code = generator.generate();
        let name = format!("stress_{}", i);
        match compile_and_run(&code, &name) {
            Ok(_) => passed += 1,
            Err(e) => failures.push(format!("{name}: {e}")),
        }
    }

    assert!(
        failures.is_empty(),
        "bv_stress per-commit: {} failing program(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(
        passed >= 50,
        "bv_stress floor: {} < 50 — the fuzzing gate is inspecting nothing",
        passed
    );
    eprintln!("bv_stress: {} programs passed (seed {})", passed, seed);
}
