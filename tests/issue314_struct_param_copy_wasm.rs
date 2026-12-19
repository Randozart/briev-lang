//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

use briev_compiler::backend::llvm::LlvmBackend;
use briev_compiler::ir_verify::{IrVerify, verify_llvm_ir};
use briev_compiler::library::parse_and_check;

#[test]
fn by_value_struct_parameter_copied_into_returned_struct_is_valid_wasm32_ir() {
    // 2026-12-19 (#314): copying a by-value struct parameter into a field of a
    // returned struct lost the parameter prologue's i64 width fact at the
    // body namespace restart. `pointer_from_handle` then fell back to the
    // wasm32 target word and emitted `inttoptr i32 %ac0` over an i64 handle.
    let source = r#"
        struct Inner { x: Int; }
        struct Outer { inner: Inner; value: Int; }

        defn build(inner: Inner, value: Int) -> Outer {
            term Outer { inner: inner, value: value };
        };

        node main [beginprogram][true] {
            let inner: Inner = Inner { x: 7 };
            let outer: Outer = build(inner, 9);
            let result: Int = outer.inner.x + outer.value;
            endprogram result;
        };
    "#;
    let (items, universe) = parse_and_check("scratch/issue314_struct_param_copy.bv", source)
        .expect("checked issue #314 source");
    let ir = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(universe)
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi")
        .generate(&items, None);

    assert!(
        !ir.contains("inttoptr i32 %ac0"),
        "the i64 struct parameter handle must be narrowed before inttoptr:\n{ir}"
    );
    assert!(
        ir.contains("trunc i64 %ac0 to i32"),
        "wasm32 must narrow the i64 struct handle to the 32-bit pointer word:\n{ir}"
    );
    match verify_llvm_ir(&ir, "scratch/issue314_struct_param_copy.bv", "issue314.ll") {
        IrVerify::Ok { .. } => {}
        IrVerify::Invalid(message) => panic!("issue #314 emitted invalid wasm32 IR: {message}"),
    }
}
