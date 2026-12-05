//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
// Authored by Otto Westerlund (@odecode); adopted with attribution.
use super::{LlvmBackend, TypedRegister};
use crate::ast::{Expr, Type};

#[test]
fn stateless_calls_use_declared_integer_width() {
    let mut backend = LlvmBackend::new().with_int_bits(32);
    backend
        .ctx
        .defn_params
        .insert("accept".into(), vec![Type::bits(64)]);
    backend
        .ctx
        .defn_return_types
        .insert("accept".into(), vec![Type::bits(64)]);
    backend.ctx.defn_needs_state.insert("accept".into(), false);
    let mut output = String::new();
    let value = backend.emit_user_call(&mut output, "%result", "accept", &[Expr::Decimal(7)], "  ");
    assert_eq!(value.ty, Type::bits(64));
    assert!(output.contains("call i64 @accept(i64 "), "{output}");
    assert!(!output.contains("@accept(i32 "), "{output}");
}

#[test]
fn stateful_helpers_do_not_publish_partial_transactions() {
    let source = "let count: Int = 0; defn update() -> Int { count = count+1; term count; }; node run [count < 1][count == 1] { update(); term; };";
    let (items, universe) =
        crate::library::parse_and_check("scratch/helper_flush.bv", source).unwrap();
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .with_webstack(true)
        .generate(&items, None);
    let function = ir.split("define i64 @update(").nth(1).expect("live helper");
    let body = function.split("\n}").next().unwrap();
    assert!(
        body.contains("%state"),
        "helper must exercise stateful emission"
    );
    assert!(!body.contains("@__web_flush_state"), "{body}");
}

#[test]
fn boolean_match_literal_uses_native_boolean_width() {
    let (items, universe) = crate::library::parse_and_check(
        "scratch/match_bool.bv",
        "defn keep(flag: Bool) -> Bool { term flag; };",
    )
    .unwrap();
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    backend.generate(&items, None);
    let mut ir = String::new();
    let value = TypedRegister {
        name: "%flag".into(),
        ty: Type::bool_(),
    };
    backend.emit_pattern_condition(
        &crate::ast::Pattern::Literal(Expr::Bool(true)),
        &value.name,
        &value.ty,
        &mut ir,
        "  ",
    );
    assert!(!ir.contains("icmp eq i64 %flag"), "{ir}");
    assert!(ir.contains("icmp eq i8 %flag"), "{ir}");
}

#[test]
fn pooled_object_replacement_survives_reactor_firings() {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return;
    }
    let source = r#"
        obj Snapshot {
            ready: Bool; count: Int; weight: Float; title: String;
            defn value() -> Int { term count; };
        };
        defn initial_snapshot() -> Snapshot {
            term Snapshot { ready: true, count: 0, weight: 0.5, title: "alive" };
        };
        defn advance(value: Snapshot) -> Snapshot {
            term Snapshot { ready: true, count: value.count+1, weight: value.weight, title: value.title };
        };
        out let snapshot: Snapshot = initial_snapshot();
        out let iterations: Int = 0;
        out node step [true][false] {
            when !snapshot.ready || snapshot.weight != 0.5 || snapshot.title::Length != 5 { SysCall#(60,71); };
            snapshot = advance(snapshot);
            iterations += 1;
            when snapshot.count != iterations { SysCall#(60,72); };
            when iterations >= 3 { endprogram 0; };
            term;
        };
    "#;
    let (items, universe) =
        crate::library::parse_and_check("scratch/pooled_replace.bv", source).unwrap();
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .generate(&items, None);
    for optimization in ["-O0", "-O2"] {
        super::logical_tests::clang_ir(&ir, optimization, true);
    }
}

fn normalized_program(
    source: &str,
) -> (
    Vec<crate::ast::TopLevel>,
    crate::type_universe::TypeUniverse,
) {
    let (items, mut universe) =
        crate::library::parse_and_check("scratch/layout_regression.bv", source)
            .expect("checked layout regression");
    crate::backend::register_types::register_typedefs(&items, &mut universe, 64)
        .expect("resolved regression types");
    (items, universe)
}

#[test]
fn nested_object_enum_payload_fits_on_native_and_wasm_targets() {
    let source = r#"
        obj Stamp { epoch: String; account: Int; revision: String; };
        obj Receipt { stamp: Stamp; operation: String; };
        enum Event { Saved(Receipt), Empty };
        defn receipt() -> Receipt {
            term Receipt { stamp: Stamp { epoch: "epoch", account: 7, revision: "9" },
                operation: "operation" };
        };
        defn wrap() -> Event { term Saved(receipt()); };
        let current: Event = wrap();
    "#;
    let (items, universe) = normalized_program(source);
    for bits in [32, 64] {
        let mut backend = LlvmBackend::new()
            .with_type_universe(universe.clone())
            .with_int_bits(bits);
        if bits == 32 {
            backend = backend.with_target_triple("wasm32-unknown-wasi");
        }
        let ir = backend.generate(&items, None);
        assert!(!ir.is_empty(), "nested payload must reach code generation");
    }
}

#[test]
fn enum_field_constructor_uses_its_declared_layout_and_restores_context() {
    let source = r#"
        obj Stamp { epoch: String; account: Int; revision: String; };
        obj Tag { epoch: String; account: Int; revision: String; job: String; attempt: Int; generation: String; };
        enum Job { NoJob, Owned(Tag) };
        obj Record { job: Job; };
        enum Status { Success(Record), Failure(Stamp) };
    "#;
    let (items, universe) = normalized_program(source);
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    backend.generate(&items, None);
    let enclosing = Type::Custom("Status".into());
    backend.fun.expected_enum_type = Some(enclosing.clone());
    backend
        .fun
        .let_bindings
        .insert("input".into(), "%input".into());
    backend
        .fun
        .let_binding_types
        .insert("input".into(), Type::Custom("Tag".into()));
    let fields = vec![(
        "job".into(),
        Expr::Call("Owned".into(), vec![Expr::Identifier("input".into())], None),
    )];
    let mut ir = String::new();
    backend.emit_struct_literal(&mut ir, "%record", "Record", &fields, "  ");
    assert_eq!(backend.fun.expected_enum_type, Some(enclosing));
    assert!(
        !ir.is_empty(),
        "field construction must reach code generation"
    );
}
#[test]
fn extracted_enum_objects_survive_the_enum_result_frame() {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return;
    }
    let source = include_str!("../../../tests/tier1/enum_object_projection_lifetime.bv");
    let (items, universe) = normalized_program(source);
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .generate(&items, None);
    for optimization in ["-O0", "-O2"] {
        super::logical_tests::clang_ir(&ir, optimization, true);
    }
}

#[test]
fn callable_transaction_local_slots_are_inside_the_function() {
    let source = r#"
        let count: Int = 0;
        txn choose(value: Int) [value > 0][count == value] {
            let local: Int = 0;
            when value > 0 { local = value; };
            count = local;
            term;
        };
        node drive [count == 0][count > 0] { choose(3); term; };
    "#;
    let (items, universe) = crate::library::parse_and_check("scratch/callable_local.bv", source)
        .expect("checked callable transaction");
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .generate(&items, None);
    let mut in_function = false;
    for line in ir.lines() {
        if line.trim_start().starts_with(';') {
            continue;
        }
        if line.starts_with("define ") {
            in_function = true;
        }
        assert!(
            in_function || !line.contains(" = alloca "),
            "module-level allocation: {line}"
        );
        if line == "}" {
            in_function = false;
        }
    }
    assert!(ir.contains(" = alloca "), "exercise stack allocation");
    assert_unique_ssa_definitions(&ir);
}

#[test]
fn aggregate_value_arguments_marshal_handle_to_ptr() {
    // 2026-11-13 (BUGS.md aggregate-arg ABI): a struct/obj VALUE whose field
    // includes a collection/pointer (List, String) is an i{int_bits} handle in
    // SSA, but its Briev type's ABI is `ptr`. Passing such a value to a defn
    // used to forward the i64 handle as a `ptr` operand — invalid LLVM
    // (`%ac0` defined i64, expected ptr). Both the parameter handle and the
    // struct-literal handle are now recorded so the call boundary inttoptrs.
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return;
    }
    let str_source = r#"
        struct Named { n: Int; label: String; };
        defn double_n(x: Named) -> Int { term x.n * 2; };
        defn wrap(x: Named) -> Int { term double_n(x) + x.label::Length; };
        out let res: Int = 0;
        out let t: Int = 0;
        node main [t == 0][t == 1] {
            let x: Named = Named { n: 3, label: "hi" };
            res = wrap(x);
            t = 1;
            term;
        };
    "#;
    let (items, universe) = normalized_program(str_source);
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .generate(&items, None);
    for optimization in ["-O0", "-O2"] {
        super::logical_tests::clang_ir(&ir, optimization, true);
    }
}

#[test]
fn struct_returned_by_value_marshals_to_ptr_at_a_call() {
    // 2026-11-30 (#177): a by-value struct's return ABI packs the image as an
    // i{int_bits} handle (`llvm_ret_abi_type`), while its parameter ABI is
    // `ptr` (`llvm_type`). The call-result register's emitted width was never
    // recorded, so the marshaler fell back to `llvm_type(struct) == ptr` and
    // forwarded the i64 handle verbatim as a `ptr` operand — invalid IR
    // (`%tN` defined i64, used as ptr). Both halves are required: a struct
    // RETURNED from one defn AND accepted as a parameter by another. The
    // stateless-call path (no `%state`) is the one that lacked the conversion.
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return;
    }
    let source = r#"
        struct P { a: Int; n: Int; };
        defn mk(s: Int) -> P { term P { a: s, n: 1 }; };
        defn use_it(p: P) -> Int { term p.a; };
        defn forward(s: Int) -> Int { let x: P = mk(s); term use_it(x); };
        out let res: Int = 0;
        out let t: Int = 0;
        node main [t == 0][t == 1] {
            res = forward(7);
            t = 1;
            term;
        };
    "#;
    let (items, universe) = normalized_program(source);
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .generate(&items, None);
    for optimization in ["-O0", "-O2"] {
        super::logical_tests::clang_ir(&ir, optimization, true);
    }
}

#[test]
fn match_over_ptr_binding_phi_matches_the_value_representation() {
    // 2026-12-01 (#188 follow-up, F1): `match` over a `Ptr<T>` with a plain
    // binding. The merge phi must carry the Ptr VALUE representation (the
    // i{int_bits} handle), not `llvm_ret_abi_type(Ptr) == "ptr"`: the arm edge
    // is the i64 handle, so a `ptr` phi is invalid IR (`'%ac0' defined with
    // type 'i64' but expected 'ptr'`). The #188 binding-type change exposed it.
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return;
    }
    let source = r#"
        defn idPtr(p: Ptr<Int>) -> Ptr<Int> { term match p { q => q }; };
        out let res: Int = 0;
        out let t: Int = 0;
        node main [t == 0][t == 1] {
            let p: Ptr<Int> = Malloc#(8) as Ptr<Int>;
            VolatileStore#(p, 11 as Int);
            let q: Ptr<Int> = idPtr(p);
            res = VolatileLoad#(q) as Int;
            Free#(p as Ptr<Bit<8>>);
            t = 1;
            term;
        };
    "#;
    let (items, universe) = normalized_program(source);
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .generate(&items, None);
    let idptr = ir
        .split("define")
        .find(|function| function.contains("@idPtr("))
        .expect("idPtr definition must be emitted");
    assert!(
        !idptr.contains("phi ptr"),
        "the Ptr match merge phi must be the i{{int_bits}} handle, not `ptr`:\n{idptr}"
    );
    for optimization in ["-O0", "-O3"] {
        super::logical_tests::clang_ir(&ir, optimization, true);
    }
}

#[test]
fn match_arm_binding_and_projection_escape_to_the_scrutinee_image() {
    // 2026-12-01 (#190 follow-up, F2): a struct-returning `match` whose arm
    // value is the BINDING (`q => q`) or a PROJECTION of it (`q => q.first`)
    // must heap-place the scrutinee image. The arm-scope resolution used to
    // bind `q` into a child scope but walk the arm body in the outer scope, so
    // the escape never reached the scrutinee; the arm kept a frame `alloca`
    // and the returned handle pointed into a dead frame (silent at -O3). The
    // projection reaches the scrutinee through the field-load join.
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return;
    }
    let source = r#"
        struct Outer { a: String; n: Int; };
        struct Pair { first: Outer; second: Outer; };
        defn pick_bind(c: Int) -> Outer {
            let a: Outer = Outer { a: "zero", n: 0 };
            term match a { q => q };
        };
        defn pick_proj(c: Int) -> Outer {
            let p: Pair = Pair { first: Outer { a: "proj", n: 1 }, second: Outer { a: "x", n: 2 } };
            term match p { q => q.first };
        };
        out let res: Int = 0;
        out let t: Int = 0;
        node main [t == 0][t == 1] {
            res = pick_bind(0).n + pick_proj(0).n;
            t = 1;
            term;
        };
    "#;
    let (items, universe) = normalized_program(source);
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .generate(&items, None);
    // The scrutinee image must be HEAP-placed (no frame `alloca i8`): a frame
    // image's handle dangles once the returning defn's frame dies. This is the
    // deterministic signal the runtime crash only samples.
    for symbol in ["@pick_bind(", "@pick_proj("] {
        let function = ir
            .split("define")
            .find(|function| function.contains(symbol))
            .unwrap_or_else(|| panic!("{symbol} must be emitted"));
        assert!(
            !function.contains("alloca i8"),
            "{symbol} scrutinee image must be heap-placed, not a frame alloca:\n{function}"
        );
    }
    for optimization in ["-O0", "-O3"] {
        super::logical_tests::clang_ir(&ir, optimization, true);
    }
}

#[test]
fn chained_projection_escape_reaches_the_root_scrutinee() {
    // 2026-12-02 (#190 follow-up, F3): the projection-alias relation must be
    // TRANSITIVE through nested inline fields. `q.m.i` must reach the root
    // `Outer` image, and a `let`-bound intermediate must too. The round-2
    // single-level join left `q.m` typeless, so level 2 recorded no alias, the
    // `Outer` literal kept a frame `alloca`, and the returned handle pointed
    // into a dead frame — the caller printed garbage / read a stale slot
    // (silent at -O3; correct at -O0 by stack luck). Asserts the IR shape AND
    // the runtime value at both optimization levels.
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return;
    }
    let source = r#"
        struct Inner { x: Int; y: Int; };
        struct Mid { i: Inner; z: Int; };
        struct Outer { m: Mid; w: Int; };
        defn pick_chain(c: Int) -> Inner {
            let o: Outer = Outer { m: Mid { i: Inner { x: 5, y: 6 }, z: 7 }, w: 8 };
            term match o { q => q.m.i };
        };
        defn pick_let(c: Int) -> Inner {
            let o: Outer = Outer { m: Mid { i: Inner { x: 5, y: 6 }, z: 7 }, w: 8 };
            let mid: Mid = match o { q => q.m };
            term match mid { r => r.i };
        };
        out let t: Int = 0;
        node main [t == 0][t == 1] {
            let a: Inner = pick_chain(0);
            let b: Inner = pick_let(0);
            when a.x != 5 || a.y != 6 || b.x != 5 || b.y != 6 { endprogram 1; };
            t = 1;
            term;
        };
    "#;
    let (items, universe) = normalized_program(source);
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .generate(&items, None);
    // The root image must be HEAP-placed: a frame `alloca`'s handle dangles
    // once the returning defn's frame dies. This is the deterministic signal
    // the runtime wrong-value only samples.
    for symbol in ["@pick_chain(", "@pick_let("] {
        let function = ir
            .split("define")
            .find(|function| function.contains(symbol))
            .unwrap_or_else(|| panic!("{symbol} must be emitted"));
        assert!(
            !function.contains("alloca i8"),
            "{symbol} root image must be heap-placed, not a frame alloca:\n{function}"
        );
    }
    for optimization in ["-O0", "-O3"] {
        super::logical_tests::clang_ir(&ir, optimization, true);
    }
}

fn assert_unique_ssa_definitions(ir: &str) {
    let mut names = std::collections::HashSet::new();
    for line in ir.lines().map(str::trim) {
        if line.starts_with(';') {
            continue;
        }
        if line.starts_with("define ") {
            names.clear();
        }
        let Some((name, _)) = line.split_once(" = ") else {
            continue;
        };
        assert!(
            !name.starts_with('%') || names.insert(name),
            "duplicate local: {name}"
        );
    }
}

#[test]
fn inline_members_do_not_publish_the_enclosing_browser_transaction() {
    let source = r#"
        obj Counter {
            value: Int;
            defn read() -> Int { term value; };
        };
        let counter: Counter = Counter { value: 1 };
        let chosen: Int = 0;
        txn choose(value: Int) [value > 0][chosen == value] {
            let current: Int = counter.read();
            chosen = value+current-1;
            term;
        };
        node drive [chosen == 0][chosen > 0] { choose(1); term; };
    "#;
    let (items, universe) = normalized_program(source);
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi")
        .generate(&items, None);
    let function = ir
        .split("define void @choose(")
        .nth(1)
        .expect("callable transaction");
    let body = function.split("\n}").next().expect("function body");
    assert_eq!(
        body.matches("call void @__web_flush_state(").count(),
        1,
        "only the outer transaction may publish browser state: {body}"
    );
}

#[test]
fn guarded_tail_backedge_does_not_swallow_later_return() {
    let source = r#"
        defn identity(value: Int) -> Int { term value; };
        defn descend(n: Int) -> Int {
            when n > 0 { term descend(n-1); };
            term identity(7);
        };
        let answer: Int = descend(2);
    "#;
    let (items, universe) = crate::library::parse_and_check("scratch/tail_guard_return.bv", source)
        .expect("checked tail recursion");
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi")
        .generate(&items, None);
    let function = ir
        .split("define i32 @descend(")
        .nth(1)
        .expect("live recursive function");
    let body = function.split("\n}").next().expect("function body");
    assert!(
        body.contains(".tail_header_"),
        "must exercise tail-loop lowering: {body}"
    );
    assert!(
        body.contains("call i32 @identity("),
        "must exercise the later return: {body}"
    );
    assert!(
        !body.contains("ret i32 0"),
        "later call result was discarded: {body}"
    );
}

/// 2026-11-23 (#152): a collection member body is inlined at the call site, so
/// a local it declares before a loop and reassigns under a guard inside that
/// loop is invisible to the caller's entry-block reassigned-let
/// pre-declaration. The mutation then demoted the local at the ASSIGNMENT
/// site: the alloca and its seed store landed inside the guard while the read
/// sat after the loop, and LLVM rejected the module ("Instruction does not
/// dominate all uses!"). The inlined body's reassigned locals are now
/// pre-declared where the body starts.
#[test]
fn an_inlined_member_local_written_under_a_guard_dominates_its_read() {
    let source = "import { HashMap } from \"std/collections.bv\";\n\
                  node main [beginprogram][true] {\n\
                      let m: HashMap<Int, Int> = 0;\n\
                      let x: Int = m.get(1);\n\
                      endprogram x;\n\
                  };";
    let (items, universe) = crate::library::parse_and_check("scratch/inlined_guard.bv", source)
        .expect("program must type-check");
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .generate(&items, None);
    match crate::ir_verify::verify_llvm_ir(&ir, "scratch/inlined_guard.bv", "inlined_guard.ll") {
        crate::ir_verify::IrVerify::Ok { .. } => {}
        crate::ir_verify::IrVerify::Invalid(msg) => {
            panic!("inlined member body's guarded reassignment must dominate its read: {msg}")
        }
    }
}

#[test]
fn multi_pointer_payload_fields_are_unboxed_before_use() {
    // 2026-11-30 (issue #175): binding two or more pointer-typed payload fields
    // of a multi-field enum variant must unbox every element to its declared
    // representation. The multi-payload binding used to bind each element from a
    // raw `load i64` under the declared `String` type, so the concatenation
    // emitted `ptrtoint ptr <i64>` and LLVM rejected the module (the build
    // failed). `clang_ir` is the gate: it refuses that module.
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return;
    }
    let source = r#"
        enum Event {
            Pair(String, String),
            Triple(String, String, String),
            Flagged(Bool, String),
            Empty,
        };
        defn join3(a: String, b: String, c: String) -> String { term a + b + c; };
        defn render(e: Event) -> String {
            term match e {
                Pair(a, b) => a + b,
                Triple(a, b, c) => join3(a, b, c),
                Flagged(flag, s) => s,
                Empty => "",
            };
        };
        let tick: Int = 0;
        node run [tick < 1][tick == 1] {
            render(Pair("a", "b"));
            tick = 1;
            endprogram;
        };
    "#;
    let (items, universe) =
        crate::library::parse_and_check("scratch/issue175_multi_payload.bv", source)
            .expect("program must type-check");
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .generate(&items, None);
    // The bug's exact signature: a register defined by `load i64` is used as a
    // `ptr` operand. No payload word may be consumed as a pointer without an
    // intervening unbox. (`clang_ir` below is the whole-module gate.)
    let body = ir
        .split("define ptr @render(")
        .nth(1)
        .expect("render emitted")
        .split("\n}")
        .next()
        .unwrap();
    for line in body.lines() {
        let line = line.trim();
        let Some((name, rest)) = line.split_once(" = ") else {
            continue;
        };
        if !rest.starts_with("load i64,") {
            continue;
        }
        assert!(
            !body.contains(&format!("ptrtoint ptr {name}")),
            "payload word {name} is loaded i64 then used as a ptr (issue #175):\n{body}"
        );
    }
    assert!(
        body.contains("phi ptr"),
        "the String-returning match must merge through a ptr phi:\n{body}"
    );
    for optimization in ["-O0", "-O2"] {
        super::logical_tests::clang_ir(&ir, optimization, false);
    }
}

#[test]
fn a_returned_bool_parameter_narrows_to_the_declared_return_width() {
    // 2026-12-02 (issue #204): a boxed `Bool` parameter is the PROMOTED i64
    // word in the value model (`%ac0 = zext i8 %arg0 to i64`) while the declared
    // return ABI is `i8` (`llvm_type(Bool)`). The return path compared the
    // Briev type's lowering with the ABI, saw `i8 == i8`, and forwarded the
    // word register into `ret i8 %ac0` — invalid IR. The source width must come
    // from the EMISSION (the width channel), never from the type alone.
    //
    // The three shapes reach that one site: a direct `term def;`, a guard arm
    // (`when cond { term true; }; term def;`) and a `match` fallback arm
    // (`Flag(b) => b, Empty => def`) — the `json_get_value` shape. The match
    // shape additionally merged a boxed binding arm (reported `Int`) with an
    // unboxed payload arm (reported `Bool`) into a tagged union, whose payload
    // store mixed the `i8` arm with the union's `i64` slot and whose phi then
    // carried the union HANDLE. Scalar arms now merge at the first arm's
    // representation.
    let source = r#"
        enum Mode { Flag(Bool), Empty };
        defn echo_bool(def: Bool) -> Bool { term def; };
        defn guarded_bool(cond: Bool, def: Bool) -> Bool {
            when cond { term true; };
            term def;
        };
        defn match_bool(m: Mode, def: Bool) -> Bool {
            term match m { Flag(b) => b, Empty => def };
        };
        out let res: Bool = false;
        out let t: Int = 0;
        node main [t == 0][t == 1] {
            res = echo_bool(true) && guarded_bool(false, true) && match_bool(Empty(), true);
            t = 1;
            term;
        };
    "#;
    let (items, universe) = normalized_program(source);
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .generate(&items, None);
    for function in ["echo_bool", "guarded_bool", "match_bool"] {
        let body = ir
            .split(&format!("define i8 @{function}("))
            .nth(1)
            .unwrap_or_else(|| panic!("{function} must be emitted with the i8 ABI:\n{ir}"))
            .split("\n}")
            .next()
            .unwrap();
        // The defect's exact signature: the i64 word register returned at i8.
        assert!(
            !body.contains("ret i8 %ac"),
            "{function} returned the promoted i64 word at the i8 ABI (issue #204):\n{body}"
        );
        // A scalar arm must NOT be boxed into a tagged union: the phi would
        // then carry the union handle and the declared Bool consumer would read
        // a pointer's low byte.
        assert!(
            !body.contains("phi i64"),
            "{function} boxed scalar arms into a union (issue #204):\n{body}"
        );
    }
    match crate::ir_verify::verify_llvm_ir(&ir, "scratch/issue204.bv", "issue204.ll") {
        crate::ir_verify::IrVerify::Ok { .. } => {}
        crate::ir_verify::IrVerify::Invalid(msg) => panic!("issue #204 invalid IR: {msg}"),
    }
    for optimization in ["-O0", "-O2"] {
        super::logical_tests::clang_ir(&ir, optimization, false);
    }
}

#[test]
fn a_reassigned_struct_local_stores_the_image_address() {
    // 2026-12-02 (issue #205): a struct VALUE is the boxed word handle
    // (`llvm_ret_abi_type` → `i64`) while a struct local's slot holds the image
    // ADDRESS (`llvm_type` → `ptr`) — the convention a reassignable struct
    // PARAMETER is seeded with and the slot read uses. A local initialized from
    // a DEFN RETURN and then reassigned stored the `i64` handle into the `ptr`
    // slot (`store ptr %t14` with `%t14` defined `i64`), which LLVM rejects.
    let source = r#"
        struct T { ok: Bool; text: String; };
        defn mk(v: Bool) -> T { term T { ok: v, text: "x" }; };
        out let res: Bool = false;
        out let t: Int = 0;
        node main [t == 0][t == 1] {
            let e: T = mk(false);
            e = mk(true);
            res = e.ok;
            t = 1;
            term;
        };
    "#;
    let (items, universe) = normalized_program(source);
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .generate(&items, None);
    let body = ir
        .split("define i32 @main(")
        .nth(1)
        .expect("reactor main emitted")
        .split("\n}")
        .next()
        .unwrap();
    // The defect's exact signature: a `ptr` store whose operand is a bare call
    // result (`%t14 = call i64 @mk(...)` then `store ptr %t14`). Every store
    // into the slot must convert the handle to the image address first.
    for line in body.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("store ptr ") else {
            continue;
        };
        let operand = rest.split(',').next().unwrap_or("").trim();
        assert!(
            !body.contains(&format!("{operand} = call i64")),
            "the i64 handle {operand} was stored into a ptr slot (issue #205):\n{body}"
        );
    }
    assert!(
        body.contains("inttoptr i64"),
        "the struct handle must be converted to the slot's ptr type:\n{body}"
    );
    match crate::ir_verify::verify_llvm_ir(&ir, "scratch/issue205.bv", "issue205.ll") {
        crate::ir_verify::IrVerify::Ok { .. } => {}
        crate::ir_verify::IrVerify::Invalid(msg) => panic!("issue #205 invalid IR: {msg}"),
    }
    for optimization in ["-O0", "-O2"] {
        super::logical_tests::clang_ir(&ir, optimization, true);
    }
}

#[test]
fn a_fresh_pointer_producer_transfers_its_result_and_frees_its_internals() {
    // 2026-12-04 (#221/#220): a `Ptr` producer (`make`) owns its allocation but
    // hands the result to the caller. The region frees its internals at exit
    // and re-homes the returned pointer's record into the caller's frame, so
    // the caller owns (and frees) valid storage. Without this an allocation
    // that reached a `ptr` return refused the whole region, and the producer's
    // internals accumulated in the caller's (long-lived) region — a loop of
    // `build(k)::Length` grew linearly.
    let source = r#"
        defn make(n: Int) -> Ptr { term Malloc#(n); };
        defn use() -> Int { term make(32) as Int; };
        node entry [beginprogram][true] { let v: Int = use(); endprogram 0; };
    "#;
    let (items, universe) = normalized_program(source);
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .generate(&items, None);
    let body = function_body_text(&ir, "@make(");
    assert!(
        body.contains("__briev_region_enter"),
        "a fresh String producer must own its internals in a region:\n{body}"
    );
    assert!(
        body.contains("__briev_region_transfer"),
        "the returned pointer must be re-homed before the region leaves:\n{body}"
    );
    match crate::ir_verify::verify_llvm_ir(&ir, "scratch/transfer.bv", "transfer.ll") {
        crate::ir_verify::IrVerify::Ok { .. } => {}
        crate::ir_verify::IrVerify::Invalid(msg) => panic!("transfer IR invalid: {msg}"),
    }
    for optimization in ["-O0", "-O2"] {
        super::logical_tests::clang_ir(&ir, optimization, false);
    }
}

#[test]
fn a_self_tail_loop_region_frees_at_the_backedge() {
    // 2026-12-05 (#223): a direct self-tail-recursive defn that drops a fresh
    // allocation every iteration is an iteration region: the tail-loop
    // lowering enters the frame at the loop header and leaves at the
    // backedge, so the dropped value is reclaimed per iteration instead of
    // accumulating until process exit. The entry block must NOT enter (that
    // would leave the prologue frame active); the header does.
    let source = r#"
        defn drop_at(i: Int, n: Int, sink: Int)
            [i >= 0 && n >= 0][term >= i]
            -> Int
        {
            when i >= n { term i; };
            let p: Ptr = Malloc#(32);
            Store#(p, 7, 8);
            term drop_at(i + 1, n, sink + (Load#(p, 8) as Int));
        };
        node entry [beginprogram][true] {
            let v: Int = drop_at(0, 100000, 0);
            endprogram 0;
        };
    "#;
    let (items, universe) = normalized_program(source);
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .generate(&items, None);
    let body = function_body_text(&ir, "@drop_at(");
    let header = body
        .find(".tail_header")
        .unwrap_or_else(|| panic!("drop_at must be loop-lowered:\n{body}"));
    assert!(
        body.contains("__briev_region_enter"),
        "the loop header must enter the iteration frame:\n{body}"
    );
    assert!(
        body[header..].contains("__briev_region_enter"),
        "the enter must follow the header label:\n{body}"
    );
    assert!(
        !body[..header].contains("__briev_region_enter"),
        "the entry block must not enter an iteration frame:\n{body}"
    );
    assert!(
        body.contains("__briev_region_leave"),
        "the backedge and returns must leave the iteration frame:\n{body}"
    );
    match crate::ir_verify::verify_llvm_ir(&ir, "scratch/iteration.bv", "iteration.ll") {
        crate::ir_verify::IrVerify::Ok { .. } => {}
        crate::ir_verify::IrVerify::Invalid(msg) => panic!("iteration IR invalid: {msg}"),
    }
    for optimization in ["-O0", "-O2"] {
        super::logical_tests::clang_ir(&ir, optimization, true);
    }
}

fn function_body_text(ir: &str, sig: &str) -> String {
    let start = ir
        .find(sig)
        .and_then(|p| ir[..p].rfind("define "))
        .unwrap_or(0);
    let rest = &ir[start..];
    let end = rest.find("\n}").map(|e| e + 2).unwrap_or(rest.len());
    rest[..end].to_string()
}

#[test]
fn arena_injection_uses_the_field_list_not_the_name_map() {
    // 2026-12-04 (issue #221): a diamond import splices the same top-level
    // `let` twice — top-level lets carry no dedup key — so `field_index_map`
    // holds fewer entries than the parallel `field_types`/`field_briev_types`
    // vectors. The arena triples were injected at `field_index_map.len()`,
    // which reused a live field's index AND its width: with a tail `i8` field
    // in `%State` the i64 arena base landed on that slot and `store i8 <base>`
    // was invalid IR. The injection index must come from the field list.
    let source = r#"
        type Small: Int { spec Bits: 8; };
        let a: Int = 0;
        let a: Int = 0;
        let b: Int = 0;
        let b: Int = 0;
        let flag: Small = 0;
        node churn [a < 3 && flag == 0 && b == 0][a == 3] {
            let p: Int = Alloc#(64) as Int;
            Store#(p, a, 8);
            a = a + 1;
            term;
        };
    "#;
    let (items, universe) = normalized_program(source);
    let needs_arena: std::collections::HashSet<String> =
        ["churn".to_string()].into_iter().collect();
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .with_needs_arena(needs_arena)
        .generate(&items, None);
    assert!(
        ir.contains("aacheck_"),
        "the arena triple must be injected and used:\n{ir}"
    );
    match crate::ir_verify::verify_llvm_ir(&ir, "scratch/issue221.bv", "issue221.ll") {
        crate::ir_verify::IrVerify::Ok { .. } => {}
        crate::ir_verify::IrVerify::Invalid(msg) => panic!("issue #221 invalid IR: {msg}"),
    }
    for optimization in ["-O0", "-O2"] {
        super::logical_tests::clang_ir(&ir, optimization, false);
    }
}

#[test]
fn hosted_arena_is_mmap_backed_not_brk() {
    // 2026-12-04 (issue #221): the hosted arena must be an independent mmap
    // mapping. A brk-backed arena moves the program break libc `malloc`
    // manages, so the two corrupt each other ("malloc(): invalid size").
    let source = r#"
        let i: Int = 0;
        let sum: Int = 0;
        node churn [i < 3][i == 3] {
            let p: Int = Alloc#(64) as Int;
            Store#(p, i, 8);
            sum = sum + Load#(p, 8);
            i = i + 1;
            Print#(sum);
            term;
        };
    "#;
    let (items, universe) = normalized_program(source);
    let needs_arena: std::collections::HashSet<String> =
        ["churn".to_string()].into_iter().collect();
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .with_needs_arena(needs_arena)
        .generate(&items, None);
    // x86_64: mmap is syscall 9, brk is 12, munmap is 11. The arena must use
    // mmap/munmap and never brk.
    assert!(
        ir.contains("i64 9, i64 0, i64"),
        "the arena init must be an mmap syscall (SYS_mmap = 9):\n{ir}"
    );
    assert!(
        !ir.contains("(i64 12, i64"),
        "the hosted arena must not emit a brk syscall (SYS_brk = 12):\n{ir}"
    );
}

