//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! The `approx` licence reaches CPU codegen
//! (`.opencode/plans/2026-12-13-restore-loop-benchmarks.md`, S5).
//!
//! SPEC §2.4 makes the default PRECISE and lets `approx` license
//! reassociation/contraction. The declaration was parseable and consumed by the
//! GPU planner, but no LLVM consumer existed: every float instruction in every
//! emitted program was bare, so a float reduction could never vectorize no
//! matter what the author declared. These tests pin the two arms — the licence
//! must emit `reassoc contract`, and the precise default must emit nothing.
//!
//! Disproof (recorded 2026-12-13): with the emission disabled the `approx` arm
//! fails on its floor assertion while the precise arm stays green — the gate
//! distinguishes the licence rather than counting float ops in general.

mod common;

use std::path::PathBuf;
use std::process::Command;

/// Build `src` and return the emitted LLVM IR text.
fn ir_of(tag: &str, src: &str) -> String {
    let root_buf = common::scratch_root("float_licence");
    let root = root_buf.as_path();
    std::fs::create_dir_all(root).expect("create the scratch root");
    let source: PathBuf = root.join(format!("{tag}.bv"));
    std::fs::write(&source, src).expect("write program");
    let out = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args([
            "build",
            &source.to_string_lossy(),
            "--out",
            &root.to_string_lossy(),
            "--stdlib-path",
            "lib/std",
        ])
        .output()
        .expect("spawn brievc build");
    assert!(
        out.status.success(),
        "{tag}: build failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let ll = root.join(format!("{tag}.ll"));
    std::fs::read_to_string(&ll).unwrap_or_else(|e| panic!("{tag}: read {}: {e}", ll.display()))
}

/// A float accumulation with an observable sink, under the given prefix
/// modifiers ("", `approx`, `exact`).
fn accumulation(prefix: &str) -> String {
    format!(
        r#"{prefix} node main [beginprogram][true] {{
    let a: Float64 = 1.5;
    let b: Float64 = 2.5;
    let c: Float64 = a * b + a;
    Print#((c as Int) as String);
    endprogram 0;
}};
"#
    )
}

/// Count `fadd`/`fmul` instructions carrying any fast-math flag.
fn flagged_float_ops(ir: &str) -> usize {
    ir.lines()
        .filter(|l| l.contains(" = fadd ") || l.contains(" = fmul "))
        .filter(|l| l.contains("reassoc") || l.contains("contract"))
        .count()
}

/// Count bare float arithmetic instructions.
fn bare_float_ops(ir: &str) -> usize {
    ir.lines()
        .filter(|l| l.contains(" = fadd ") || l.contains(" = fmul "))
        .filter(|l| !l.contains("reassoc") && !l.contains("contract"))
        .count()
}

#[test]
fn approx_licenses_reassociation_and_contraction() {
    let ir = ir_of("approx", &accumulation("approx"));
    let flagged = flagged_float_ops(&ir);
    // Positive floor: the authors' float arithmetic must actually be present,
    // otherwise "no bare ops" would pass on an empty program.
    assert!(
        flagged >= 2,
        "approx must flag its float arithmetic (found {flagged}); IR:\n{ir}"
    );
    assert!(
        ir.contains("reassoc contract"),
        "the licence text is missing from the emitted IR:\n{ir}"
    );
}

#[test]
fn the_precise_default_licenses_nothing() {
    let ir = ir_of("precise", &accumulation(""));
    assert_eq!(
        flagged_float_ops(&ir),
        0,
        "the precise default must not emit fast-math flags:\n{ir}"
    );
    assert!(
        bare_float_ops(&ir) >= 2,
        "the fixture's float arithmetic is missing — the assertion above would \
         pass vacuously; IR:\n{ir}"
    );
}

#[test]
fn exact_is_an_assertion_of_the_precise_default() {
    let ir = ir_of("exact", &accumulation("exact"));
    assert_eq!(
        flagged_float_ops(&ir),
        0,
        "`exact` asserts source-order arithmetic, so it must emit no flags:\n{ir}"
    );
    assert!(
        bare_float_ops(&ir) >= 2,
        "the `exact` fixture's float arithmetic is missing:\n{ir}"
    );
}

#[test]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn optimized_native_link_preserves_subnormals() {
    let source = r#"
exact defn keep_subnormal(value: Float) -> Float {
    value * 1.5
}

node inspect [beginprogram][true] {
    let value: Float = (get_env_int!("BRIEV_SUBNORMAL_BITS") as Data) as Float;
    let result: Int = (keep_subnormal(value) as Data) as Int;
    println!(result);
    endprogram;
}
"#;
    let tag = "exact_subnormal";
    ir_of(tag, source);
    let output = Command::new(common::scratch_root("float_licence").join(tag))
        .env("BRIEV_SUBNORMAL_BITS", "2")
        .output()
        .expect("run the optimized native fixture");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "3");
}

#[test]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn float_constants_preserve_reinterpreted_bits() {
    let source = r#"
const WORD: Data = 0x7f801234 as Data;
const PAYLOAD: Float32 = WORD as Float32;
const COPY: Float32 = PAYLOAD;
const SUB: Float32 = (1 as Data) as Float32;
const NEG_ZERO: Float32 = (0x80000000 as Data) as Float32;
const DOUBLE_WORD: Data = 0x7ff0000000001234 as Data;
const DOUBLE_PAYLOAD: Float64 = DOUBLE_WORD as Float64;
const NUMERIC: Float32 = 1 as Float32;
node inspect [beginprogram][true] {
    println!((PAYLOAD as Data) as Int64);
    println!((COPY as Data) as Int64);
    println!((SUB as Data) as Int64);
    println!((NEG_ZERO as Data) as Int64);
    println!((DOUBLE_PAYLOAD as Data) as Int64);
    println!((NUMERIC as Data) as Int64);
    endprogram;
}
"#;
    let tag = "const_float_bits";
    let ir = ir_of(tag, source);
    assert!(ir.contains("bitcast (i32 2139099700 to float)"), "{ir}");
    assert!(
        ir.contains("bitcast (i64 9218868437227409972 to double)"),
        "{ir}"
    );
    let output = Command::new(common::scratch_root("float_licence").join(tag))
        .output()
        .expect("run the constant float fixture");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "2139099700\n2139099700\n1\n2147483648\n9218868437227409972\n1065353216\n"
    );
}
