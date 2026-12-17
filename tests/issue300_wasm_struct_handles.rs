//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

use briev_compiler::ast::TopLevel;
use briev_compiler::backend::llvm::LlvmBackend;
use briev_compiler::backend::register_types::static_struct_resolved_ty;
use briev_compiler::ir_verify::{verify_llvm_ir, IrVerify};
use briev_compiler::library::parse_and_check;

#[test]
fn static_struct_state_slot_stays_a_boxed_word_when_resolved_as_aggregate() {
    // 2026-12-17 (#300): a StaticStruct's ResolvedType records its aggregate
    // byte size in min_bits/max_bits. If that entry is already present when
    // build_field_index runs, push_field_type treated a >8-byte struct such as
    // the imported Document as an i128 scalar slot. The value is a boxed handle
    // (llvm_ret_abi_type -> i64), so %State must hold one i64 word and the call
    // boundary must convert that word to the callee's ptr ABI.
    let source = r#"
        struct Document {
            revision: Int;
            nextId: Int64;
            definitionCount: Int64;
        };
        defn empty_document() -> Document {
            term Document { revision: 7, nextId: 8, definitionCount: 2 };
        };
        defn revision_of(d: Document) -> Int { term d.revision; };
        let document: Document = empty_document();
        let done: Int = 0;
        txn advance() [true][done == 1] {
            done = 1;
            endprogram revision_of(document);
        };
        node tick [done == 0][done == 1] { advance(); term; };
    "#;
    let (items, mut universe) =
        parse_and_check("scratch/issue300_struct_state.bv", source)
            .expect("checked issue #300 source");
    let document_def = items
        .iter()
        .find_map(|item| match item {
            TopLevel::StaticStruct(s) if s.name == "Document" => Some(s.clone()),
            _ => None,
        })
        .expect("Document static struct");
    let resolved = static_struct_resolved_ty(&document_def, &universe);
    assert!(
        resolved.max_bits > 64,
        "the regression requires aggregate width metadata above one scalar word, got {resolved:?}"
    );
    universe.types.insert(document_def.name.clone(), resolved);

    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi")
        .generate(&items, None);
    let state = ir
        .lines()
        .find(|line| line.starts_with("%State = type"))
        .expect("%State declaration");
    assert!(
        state.contains("i64"),
        "the static-struct state slot must be a boxed i64 word: {state}"
    );
    assert!(
        !state.contains("i128"),
        "aggregate size metadata must not become an i128 state slot: {state}"
    );
    assert!(
        !ir.contains("load i128") && !ir.contains("inttoptr i128"),
        "the call boundary must not consume an i128 struct carrier:\n{ir}"
    );
    assert!(
        ir.contains("inttoptr i64"),
        "the i64 handle must be converted to ptr at the callee boundary:\n{ir}"
    );
    match verify_llvm_ir(&ir, "scratch/issue300_struct_state.bv", "issue300.ll") {
        IrVerify::Ok { .. } => {}
        IrVerify::Invalid(msg) => panic!("issue #300 static-struct state invalid IR: {msg}"),
    }
}
