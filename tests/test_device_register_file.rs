//! 2026-12-09 (W1, plan 2026-12-09-hardware-closure-and-allocation.md):
//! Tests for the `device` register-file construct.
//!
//! The `device` construct declares an MMIO register file with per-field
//! read/write semantics. Reads/writes of fields emit volatile loads/stores at
//! the derived offset (base + field offset).
//!
//! 2026-12-10: this fixture lives in `tests/fixtures/`, NOT `tests/tier1/`.
//! `tests/tier1` is the RUN-EVERYTHING corpus (`tier1_corpus_compiles_links_and_runs`
//! builds, links and executes each program), and an MMIO program cannot run in a
//! hosted process: `0x40010000` is not mapped, so the deliberate volatile access
//! SIGSEGVs. Keeping it in tier1 made the corpus gate red for one commit
//! (2baf857ef). MMIO is verified by inspecting the emitted IR, which is what this
//! test does.

use std::path::{Path, PathBuf};
use std::process::Command;

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");

/// Compile the `.bv` fixture and verify the emitted IR contains volatile
/// accesses at the addresses derived from the device base + field offsets.
#[test]
fn device_register_file_compiles() {
    let fixture = Path::new(PROJECT_ROOT).join("tests/fixtures/device_register_file.bv");
    assert!(fixture.exists(), "fixture not found: {}", fixture.display());

    // 2026-12-10: use the test harness's own brievc binary. The original test ran
    // `cargo build --release` inside a `cargo test`, i.e. a nested build that
    // blocked the outer one and silently used a possibly stale binary.
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let out_dir: PathBuf = Path::new(PROJECT_ROOT).join("target/device_register_file_ir");
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).expect("create IR output dir");

    let out = Command::new(brievc)
        .args([
            "build",
            &fixture.to_string_lossy(),
            "--llvm",
            "--out",
            &out_dir.to_string_lossy(),
            "--stdlib-path",
            &format!("{PROJECT_ROOT}/lib/std"),
        ])
        .output()
        .expect("brievc failed to spawn");
    assert!(
        out.status.success(),
        "brievc build failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    // The IR is written into the requested output dir, never the source tree.
    let ir_path = out_dir.join("device_register_file.ll");
    assert!(
        ir_path.exists(),
        "IR file not produced: {}",
        ir_path.display()
    );
    let ir = std::fs::read_to_string(&ir_path).expect("IR not readable");

    assert!(
        ir.contains("store volatile"),
        "IR must contain 'store volatile' for device field writes"
    );
    assert!(
        ir.contains("load volatile"),
        "IR must contain 'load volatile' for device field reads"
    );

    // Offsets are derived, not hand-written: - data (offset 0): base + 0
    // - status (offset 8): base + 8
    // - ctrl (offset 16): base + 16
    let base: u64 = 0x4001_0000;
    for (field, offset) in [("data", 0), ("status", 8), ("ctrl", 16)] {
        let addr = base + offset;
        assert!(
            ir.contains(&format!("{addr}")),
            "IR must reference {field} register address {addr} (0x{addr:x})"
        );
    }

    let _ = std::fs::remove_dir_all(&out_dir);
}

// 2026-12-09 (W1): The `.ebv` fixture exercises the electronics surface. It
// lives in `tests/electronics/` — that directory is swept by
// `hir::electronics::tests::corpus_parity_for_ebv_fixtures`, which asserts
// HIR/AST netlist parity for every `.ebv` there. Before 2026-12-10 it sat in
// `tests/tier1/`, where nothing read it: the old comment here claimed it was
// "included in the conformance sweep", which was not true of any gate.
