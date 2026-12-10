//! 2026-12-09 (W1, plan 2026-12-09-hardware-closure-and-allocation.md):
//! Tests for the `device` register-file construct.
//!
//! The `device` construct declares an MMIO register file with per-field
//! read/write semantics. Reads/writes of fields emit volatile loads/stores
//! at the derived offset (base + field offset).

use std::path::Path;
use std::process::Command;

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");

/// Compile the `.bv` fixture and verify it produces valid IR with volatile accesses.
#[test]
fn device_register_file_compiles() {
    let fixture = Path::new("tests/tier1/device_register_file.bv");
    assert!(fixture.exists(), "fixture not found: {}", fixture.display());

    let out = Command::new("cargo")
        .args(["build", "--release"])
        .current_dir(PROJECT_ROOT)
        .output()
        .expect("cargo build failed");
    assert!(
        out.status.success(),
        "cargo build failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );

    let ir_path = Path::new("tests/tier1/device_register_file.ll");
    let out = Command::new(format!("{}/target/release/brievc", PROJECT_ROOT))
        .args(["build", "tests/tier1/device_register_file.bv", "--llvm"])
        .current_dir(PROJECT_ROOT)
        .output()
        .expect("brievc failed");

    assert!(
        out.status.success(),
        "brievc build failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        ir_path.exists(),
        "IR file not produced: {}",
        ir_path.display()
    );

    let ir = std::fs::read_to_string(ir_path).expect("IR not readable");
    assert!(
        ir.contains("store volatile"),
        "IR must contain 'store volatile' for device field writes"
    );
    assert!(
        ir.contains("load volatile"),
        "IR must contain 'load volatile' for device field reads"
    );

    // Verify the offsets are correct:
    // - data (offset 0): base + 0 = 0x40010000
    // - status (offset 8): base + 8 = 0x40010008
    // - ctrl (offset 16): base + 16 = 0x40010010
    let base: u64 = 0x40010000;
    let data_addr = base + 0;
    let status_addr = base + 8;
    let ctrl_addr = base + 16;
    assert!(
        ir.contains(&format!("{}", data_addr)),
        "IR must reference data register address {} (0x{:x})",
        data_addr,
        data_addr
    );
    assert!(
        ir.contains(&format!("{}", status_addr)),
        "IR must reference status register address {} (0x{:x})",
        status_addr,
        status_addr
    );
    assert!(
        ir.contains(&format!("{}", ctrl_addr)),
        "IR must reference ctrl register address {} (0x{:x})",
        ctrl_addr,
        ctrl_addr
    );
}

// 2026-12-09 (W1): The `.ebv` fixture (electronics surface) has different
// liveness requirements than the LLVM surface. The device declaration is
// exercised by the `.bv` test above; the `.ebv` fixture exists for
// documentation purposes and is included in the conformance sweep.
