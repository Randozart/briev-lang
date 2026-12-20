//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! #328: raw memory intrinsics take an integer address or typed pointer.
//!
//! A fixed array is a value, not an address: its storage is not part of its
//! canonical representation. Passing it directly to `Copy#` therefore must not
//! reach codegen as an `inttoptr [N x T] ... to ptr`. The explicit spellings
//! are `&arr[0]` (typed pointer) and `(&arr).data` (slice base pointer).

use briev_compiler::backend::llvm::LlvmBackend;
use briev_compiler::ir_verify::{IrVerify, verify_llvm_ir};
use briev_compiler::library::parse_and_check;
use std::fs;
use std::process::Command;

fn main_program(call: &str) -> String {
    format!(
        r#"
type Byte : UInt8 {{ spec Bits: 8; }};
let aw: Byte[1024];
defn main() [true][term >= 0] -> Int {{
    {call};
    endprogram 0;
}};
node start [beginprogram][true] {{ main(); endprogram 0; }}
"#
    )
}

fn check(source: &str, name: &str) -> Result<(), String> {
    let (items, _universe) = parse_and_check(&format!("scratch/{name}.bv"), source)?;
    let _ = items;
    Ok(())
}

#[test]
fn copy_rejects_array_and_slice_values_with_the_explicit_address_fix() {
    let cases = [
        ("Copy#(aw, 0, 1024)", "address argument 1 of 'Copy#'"),
        ("Copy#(0, aw, 1024)", "address argument 2 of 'Copy#'"),
        ("Copy#(&aw, 0, 1024)", "address argument 1 of 'Copy#'"),
        ("Fill#(aw, 0, 1024)", "address argument 1 of 'Fill#'"),
        ("MemMove#(aw, 0, 1024)", "address argument 1 of 'MemMove#'"),
        ("MemCmp#(aw, 0, 1024)", "address argument 1 of 'MemCmp#'"),
        ("Load#(aw)", "address argument 1 of 'Load#'"),
        ("Store#(aw, 0, 1)", "address argument 1 of 'Store#'"),
        ("Copy#(1.0, 0, 8)", "found Float"),
    ];
    for (i, (call, expected)) in cases.iter().enumerate() {
        let error = check(&main_program(call), &format!("copy_address_negative_{i}"))
            .expect_err("non-address raw-memory operand must be rejected");
        assert!(
            error.contains("type mismatch") && error.contains(expected),
            "wrong diagnostic for {call}: {error}"
        );
        if *call == "Copy#(aw, 0, 1024)" {
            assert!(error.contains("found Byte[1024]"), "{error}");
            assert!(error.contains("&arr[0]"), "{error}");
            assert!(error.contains("(&arr).data"), "{error}");
        }
    }
}

#[test]
fn explicit_array_addresses_are_accepted() {
    for i in 0..3 {
        let call = match i {
            0 => "Copy#(&aw[0], 0, 1024)",
            1 => "Copy#((&aw).data, 0, 1024)",
            _ => "Copy#((&aw[0]) as Int, 0, 1024)",
        };
        check(&main_program(call), &format!("copy_address_positive_{i}"))
            .unwrap_or_else(|error| panic!("{call} must typecheck: {error}"));
    }
}

#[test]
fn explicit_array_copy_survives_native_codegen_and_execution() {
    let source = r#"
let source: Int[4];
let first: Int[4];
let second: Int[4];
defn main() [true][term >= 0] -> Int {
    source[0] = 11;
    source[1] = 22;
    source[2] = 33;
    source[3] = 44;
    Copy#(&first[0], &source[0], 32);
    Copy#((&second).data, (&source).data, 32);
    println!(first[2]);
    println!(second[3]);
    term 0;
};
node start [beginprogram][true] { main(); endprogram 0; }
"#;
    for mode in ["0", "1"] {
        let dir = tempfile::tempdir().unwrap();
        let input = dir.path().join("copy_address.bv");
        fs::write(&input, source).unwrap();
        let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .env("BRIEV_HIR_EMIT", mode)
            .arg("build")
            .arg(&input)
            .arg("--out")
            .arg(dir.path())
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "native build mode {mode} failed:\n{}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new(dir.path().join("copy_address"))
            .output()
            .unwrap();
        assert!(run.status.success(), "run mode {mode}: {run:?}");
        assert_eq!(run.stdout, b"33\n44\n", "mode {mode}");
    }
}

#[test]
fn explicit_array_copy_verifies_on_wasm32() {
    let source = r#"
let source: Int[4];
let dest: Int[4];
defn main() [true][term >= 0] -> Int {
    Copy#(&dest[0], &source[0], 16);
    Copy#((&dest).data, (&source).data, 16);
    endprogram 0;
};
node start [beginprogram][true] { main(); endprogram 0; }
"#;
    let (items, universe) =
        parse_and_check("scratch/issue328_copy_wasm.bv", source).expect("typecheck");
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi")
        .generate(&items, None);
    match verify_llvm_ir(
        &ir,
        "scratch/issue328_copy_wasm.bv",
        "issue328_copy_wasm.ll",
    ) {
        IrVerify::Ok { .. } => {}
        IrVerify::Invalid(message) => {
            panic!("issue #328 emitted invalid wasm32 IR: {message}\n{ir}")
        }
    }
}
