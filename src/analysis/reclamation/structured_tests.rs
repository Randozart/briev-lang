//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
use super::*;

fn plan(source: &str) -> ReclamationPlan {
    let source = format!("import \"std/cast_lanes.bv\"; import \"std/collections.bv\";\n{source}");
    let (items, universe) =
        crate::library::parse_and_check("scratch/structured_lifetimes.bv", &source).unwrap();
    let live = crate::analysis::defn_liveness::DefnLiveness::build(&items);
    analyze(&items, &live.live, Some(&universe))
}

#[test]
fn enum_payloads_and_intrinsic_methods_license_local_consumers() {
    let plan = plan(
        r#"
        enum Payload { Values(List<Int>), Empty };
        defn inspect(text: String) -> Bool {
            let value: Payload = Values([1,2]);
            match value { Values(items) => items.Count#() == 2, Empty => false }
        };
        let done: Bool = false;
        node main [!done][done] { let valid: Bool = inspect("[1,2]"); done = true; endprogram; };
    "#,
    );
    assert!(plan.regions.contains("inspect"), "{plan:?}");
    assert!(!plan.barriers.contains("inspect"));
}

#[test]
fn escaping_slices_keep_backing_storage_alive() {
    let plan = plan(
        r#"
        obj Saved { text: String; };
        defn retain(saved: Saved, text: String) -> Int {
            let combined: String = text+"suffix";
            saved.text = combined[1:3];
            term 1;
        };
        let done: Bool = false;
        node main [!done][done] { let saved: Saved = Saved { text: "" }; retain(saved,"prefix"); done = true; endprogram; };
    "#,
    );
    assert!(!plan.regions.contains("retain"), "{plan:?}");
}

#[test]
fn slices_and_indexed_casts_are_reclaimed_by_scalar_consumers() {
    let plan = plan(
        r#"
        defn inspect(text: String) -> Int {
            let slice: String = text[1:3];
            let character: Char = slice[0] as Char;
            term character as Int;
        };
        let done: Bool = false;
        node main [!done][done] { let value: Int = inspect("abcd"); done = true; endprogram; };
    "#,
    );
    assert!(plan.regions.contains("inspect"), "{plan:?}");
    assert!(!plan.barriers.contains("inspect"));
}

#[test]
fn scalar_constant_bytes_do_not_alias_constant_storage() {
    let plan = plan(
        r#"
        const FLAG: Int = 4;
        defn inspect() -> Int {
            let memory: Ptr = Malloc#(16);
            let other: Ptr = Malloc#(32);
            Store#(memory,FLAG,8);
            let value: Int = Load#(memory,8);
            // 2026-11-18 (issue #133 follow-up): `other + value` is Ptr + Int,
            // which is not a defined operation — the expression sat inside a
            // `Store#(...)` argument, where arguments were never inferred, so
            // the ill-typed arithmetic was never reported. Spell the pointer
            // offset the way the language defines it.
            let slot: Ptr = ((other as Int) + value) as Ptr;
            Store#(slot,memory,8);
            term 0;
        };
        let done: Bool = false;
        node main [!done][done] { let value: Int = inspect(); done = true; endprogram; };
    "#,
    );
    assert!(!plan.barriers.contains("inspect"), "{plan:?}");
    assert!(plan.regions.contains("inspect"), "{plan:?}");
}

#[test]
fn single_bindings_do_not_alias_their_collection_elements() {
    let plan = plan(
        r#"
        defn inspect() -> Int {
            let values: List<Ptr> = [];
            let pointer: Ptr = Malloc#(8);
            Store#(pointer,42,8);
            values <- pointer;
            // 2026-12-04 (#218): a borrowing write no longer escapes, so read
            // the element's contents and pass them to a capturing sink; this
            // still fails if a single binding aliases its collection elements.
            term SysCall#(999999,1,Load#(values[0],8),8);
        };
        let done: Bool = false;
        node main [!done][done] { inspect(); done = true; endprogram; };
    "#,
    );
    assert!(!plan.barriers.contains("inspect"), "{plan:?}");
    assert!(plan.regions.contains("inspect"), "{plan:?}");
}

#[test]
fn indexed_user_operations_remain_conservative() {
    let plan = plan(
        r#"
        defn inspect(value: Stack<Int,8>) -> Int { term value[0]; };
    "#,
    );
    assert!(plan.barriers.contains("inspect"), "{plan:?}");
    assert!(!plan.regions.contains("inspect"));
}

#[test]
fn overwrite_proof_indexes_only_candidates_in_an_active_entry_region() {
    let source = include_str!("../../../tests/fixtures/load/reclamation_global_entry.bv");
    let (items, universe) =
        crate::library::parse_and_check("scratch/overwrite.bv", source).unwrap();
    let live = crate::analysis::defn_liveness::DefnLiveness::build(&items);
    let ast = AstAnalysis::new(&items, &live.live, Some(&universe));
    let mut entry = ReclamationPlan::default();
    assert!(ast.overwrite_loops(&entry).is_empty());
    assert!(ast.index.get().is_none());

    entry.post_init_entry_region = true;
    let loops = ast.overwrite_loops(&entry);
    assert_eq!(loops.len(), 1);
    let output = &loops[&("entry".to_owned(), 3)];
    assert_eq!((&*output.receiver, &*output.field), ("reply", "field"));

    let empty = AstAnalysis::new(&[], &live.live, Some(&universe));
    assert!(empty.overwrite_loops(&entry).is_empty());
    assert!(empty.index.get().is_none());
}
