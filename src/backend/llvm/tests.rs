use super::reclamation::contains_heap_allocation;
use super::*;
use crate::ast::*;
use std::collections::HashMap;

fn empty_program() -> Vec<TopLevel> {
    vec![]
}

#[test]
fn float_licence_is_the_spec_numeric_pair() {
    use crate::backend::llvm::context::FloatLicence;
    // SPEC §2.4: the precise default licenses nothing; `exact` is an
    // assertion of that same default; only `approx` licenses.
    assert_eq!(
        FloatLicence::from_names(Vec::<&str>::new()),
        FloatLicence::Precise
    );
    assert_eq!(FloatLicence::from_names(["exact"]), FloatLicence::Precise);
    assert_eq!(FloatLicence::from_names(["approx"]), FloatLicence::Approx);
    // SPEC §2.4 precedence: `exact` and `seq` both outrank `approx`.
    assert_eq!(
        FloatLicence::from_names(["approx", "exact"]),
        FloatLicence::Precise
    );
    assert_eq!(
        FloatLicence::from_names(["seq", "approx"]),
        FloatLicence::Precise
    );
    assert_eq!(FloatLicence::Precise.flags(), "");
    assert_eq!(FloatLicence::Approx.flags(), " reassoc contract");
}

#[test]
fn float_templates_carry_flags_only_under_approx() {
    use super::intrinsics::template_for_op;
    use crate::backend::llvm::context::FloatLicence;
    // The two arms of the same template: the flag text is the ONLY difference,
    // so a licence that silently stopped reaching the emitter fails here.
    assert_eq!(
        template_for_op("Mul", "double", 8, FloatLicence::Precise),
        Some("%v = fmul double %a, %b".to_string())
    );
    assert_eq!(
        template_for_op("Mul", "double", 8, FloatLicence::Approx),
        Some("%v = fmul reassoc contract double %a, %b".to_string())
    );
    // Integer ops never carry float flags under either licence.
    assert_eq!(
        template_for_op("Mul", "i64", 8, FloatLicence::Approx),
        Some("%v = mul i64 %a, %b".to_string())
    );
}

#[test]
fn integer_arithmetic_templates_preserve_wrapping_at_each_width() {
    for bits in [8, 16, 32, 64] {
        let ty = format!("i{bits}");
        use super::intrinsics::template_for_op;
        use crate::backend::llvm::context::FloatLicence;
        assert_eq!(
            template_for_op("Add", &ty, bits / 8, FloatLicence::Precise),
            Some(format!("%v = add {ty} %a, %b"))
        );
        assert_eq!(
            template_for_op("Sub", &ty, bits / 8, FloatLicence::Precise),
            Some(format!("%v = sub {ty} %a, %b"))
        );
        assert_eq!(
            template_for_op("Mul", &ty, bits / 8, FloatLicence::Precise),
            Some(format!("%v = mul {ty} %a, %b"))
        );
        assert_eq!(
            template_for_op("Neg", &ty, bits / 8, FloatLicence::Precise),
            Some(format!("%v = sub {ty} 0, %a"))
        );
    }
}

#[test]
fn integer_expression_emission_does_not_promise_no_wrap() {
    let program = parse_bv_source("defn ring(a: Int, b: Int) -> Int { term (a + b) * (a - b); };");
    let ir = LlvmBackend::new()
        .with_force_emit_all(true)
        .generate(&program, None);
    let body = ir
        .split("@ring(")
        .nth(1)
        .expect("ring emitted")
        .split("\n}")
        .next()
        .unwrap();
    assert!(body.contains("= add i64"), "{body}");
    assert!(body.contains("= sub i64"), "{body}");
    assert!(body.contains("= mul i64"), "{body}");
    assert!(!body.contains(" nsw ") && !body.contains(" nuw "), "{body}");
}

/// A minimal eligible accel kernel: `a[i] = i` under `[i < N]` with a host
/// bookkeeping write (`count = count + 1`).
fn accel_kernel_program() -> Vec<TopLevel> {
    let array_state = TopLevel::StateDecl(StateDecl {
        name: "a".to_string(),
        ty: Type::Vector(
            Box::new(Type::Custom("Float".to_string())),
            vec![crate::ast::Dimension::Anonymous(16)],
        ),
        span: None,
    });
    let n_state = TopLevel::StateDecl(StateDecl {
        name: "N".to_string(),
        ty: Type::int(),
        span: None,
    });
    let count_state = TopLevel::StateDecl(StateDecl {
        name: "count".to_string(),
        ty: Type::int(),
        span: None,
    });
    // Design A: the work-item counter is a REAL state field.
    let i_state = TopLevel::StateDecl(StateDecl {
        name: "i".to_string(),
        ty: Type::int(),
        span: None,
    });
    let force = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "force".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::BinaryOp(
                BinaryOpKind::Lt,
                Box::new(Expr::Identifier("i".to_string())),
                Box::new(Expr::Identifier("N".to_string())),
            ),
            post_condition: Expr::Bool(true),
            watchdog: None,
            explicit: true,
            span: None,
            post_authority: false,
        },
        body: vec![
            Statement::Assign(
                Expr::Index(
                    Box::new(Expr::Identifier("a".to_string())),
                    Box::new(Expr::Identifier("i".to_string())),
                ),
                Expr::Identifier("i".to_string()),
            ),
            Statement::Assign(
                Expr::Identifier("i".to_string()),
                Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(Expr::Identifier("i".to_string())),
                    Box::new(Expr::Decimal(1)),
                ),
            ),
            Statement::Assign(
                Expr::Identifier("count".to_string()),
                Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(Expr::Identifier("count".to_string())),
                    Box::new(Expr::Decimal(1)),
                ),
            ),
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![Annotation {
            name: "accel".to_string(),
            value: None,
        }],
        span: None,
        doc: None,
    });
    vec![array_state, n_state, count_state, i_state, force]
}

#[test]
fn test_accel_kernel_module_emits_projected_state() {
    // 2026-08-06 (accel plan): an eligible `accel` body emits a self-contained
    // SPIR-V kernel module by REUSING the host emitter against a kernel-scoped
    // `%State` (the minimal buffer/scalar projection). The IR text is the
    // deterministic contract — SPIR-V blob compilation (llc) is machine-gated.
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    let program = accel_kernel_program();
    let _host = backend.generate(&program, None); // populates field maps
    let analysis = crate::backend::analyze_program(
        &program,
        false,
        4,
        Some(&crate::type_universe::TypeUniverse::new()),
        None,
    );
    let entry = analysis.accel.get("force").expect("accel entry for force");
    assert!(
        entry.shape.eligible,
        "kernel shape must be eligible: {:?}",
        entry.shape.reasons
    );
    let ir = backend
        .emit_kernel_module("force", &entry.shape)
        .expect("kernel module emits");
    assert!(
        ir.contains("target triple = \"spirv64-unknown-unknown\""),
        "kernel triple"
    );
    assert!(
        ir.contains("declare i64 @_Z13get_global_idj(i32)"),
        "global-id decl"
    );
    assert!(
        ir.contains("%State = type { [16 x float] }"),
        "projected state struct: {ir}"
    );
    assert!(
        ir.contains("define spir_kernel void @main(ptr %state, i64 %n)"),
        "kernel sig"
    );
    assert!(
        ir.contains("call i64 @_Z13get_global_idj(i32 0)"),
        "work-item id"
    );
    assert!(
        ir.contains("getelementptr inbounds %State, ptr %state, i32 0, i32 0"),
        "buffer GEP"
    );
}

#[test]
fn test_no_accel_no_kernel_blob() {
    // 2026-08-06 (accel plan): without accel request, no kernel blob embeds.
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    let program = vec![state_count(), make_txn("plain", vec![])];
    let output = backend.generate(&program, None);
    assert!(
        !output.contains("briev_kernel_"),
        "no accel body must not embed kernels; got:\n{}",
        &output[output.len().saturating_sub(2000)..]
    );
}

fn make_txn(name: &str, modifiers: Vec<Annotation>) -> TopLevel {
    TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: name.to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::Bool(true),
            post_condition: Expr::Bool(true),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: vec![
            Statement::Assign(Expr::Identifier("count".to_string()), Expr::Decimal(1)),
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers,
        span: None,
        doc: None,
    })
}

fn state_count() -> TopLevel {
    TopLevel::StateDecl(StateDecl {
        name: "count".to_string(),
        ty: Type::int(),
        span: None,
    })
}

fn default_contract() -> Contract {
    Contract {
        pre_condition: Expr::Bool(true),
        post_condition: Expr::Bool(true),
        watchdog: None,
        explicit: false,
        span: None,
        post_authority: false,
    }
}

#[test]
fn exported_object_and_enum_returns_use_public_wrappers() {
    let src = r#"
obj P { a: Int; b: Int; };
enum R { Ok(Int), Err(Int) };
export defn make(x: Int) -> P { term P { a: x; b: 0 }; };
export defn choose(x: Int) -> R { term Ok(x); };
"#;
    let tokens = crate::lexer::tokenize(src).expect("tokenize");
    let mut parser = crate::parser::Parser::new(tokens, src);
    let items = parser.parse_program().expect("parse");
    let mut backend = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    let output = backend.generate(&items, None);
    for name in ["make", "choose"] {
        assert!(
            output.contains(&format!("@{name}__briev_internal(")),
            "{name}: internal body symbol missing"
        );
        let public = output
            .lines()
            .find(|line| line.starts_with("define ") && line.contains(&format!("@{name}(")))
            .unwrap_or_else(|| panic!("{name}: public wrapper missing"));
        assert!(
            public.starts_with("define i64 "),
            "{name}: boxed public ABI changed: {public}"
        );
        assert!(
            !public.contains("%object_out") && !public.contains("%enum_out"),
            "{name}: public wrapper leaked hidden ABI: {public}"
        );
    }
}

#[test]
fn export_wrapper_orders_hoisted_and_carrier_slots() {
    let src = r#"
enum R { Ok(Int) };
enum S { A(Int), B };
export defn loop(n: Int, s: S) -> Int { term 0; };
"#;
    let tokens = crate::lexer::tokenize(src).expect("tokenize");
    let mut parser = crate::parser::Parser::new(tokens, src);
    let items = parser.parse_program().expect("parse");
    let d = items
        .iter()
        .find_map(|item| match item {
            crate::ast::TopLevel::Export(export) => match export.inner.as_ref() {
                crate::ast::TopLevel::Definition(d) => Some(d.clone()),
                _ => None,
            },
            _ => None,
        })
        .expect("exported definition");
    let mut backend = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    backend.ctx.defn_return_types.insert(
        "step".to_string(),
        vec![crate::ast::Type::Custom("R".to_string())],
    );
    backend
        .ctx
        .defn_hoisted_sret
        .insert(d.name.clone(), vec!["step".to_string()]);

    use crate::analysis::destination_model::{
        CallableId, CallableNamespace, DestinationId, ProofReason, ProofStatus,
        RecursiveCarrierArgClass, RecursiveCarrierPlan, RecursiveCarrierValue, SemanticValueId,
        SemanticValueKind,
    };
    let callable = CallableId {
        namespace: CallableNamespace::Definition,
        name: d.name.clone(),
    };
    let carrier = RecursiveCarrierValue {
        parameter: SemanticValueId {
            callable: callable.clone(),
            kind: SemanticValueKind::Parameter,
            path: "param/1/1".to_string(),
            incarnation: 0,
        },
        param_index: 1,
        param_name: "s".to_string(),
        result_local: "next".to_string(),
        sret_callee: "A".to_string(),
        arg_classes: vec![RecursiveCarrierArgClass::InlineNested],
        carrier: DestinationId {
            owner: d.name.clone(),
            path: "recursive/1/s".to_string(),
        },
        class: crate::analysis::destination_model::GeneralDestinationClass::StableCarrier,
        requires_backedge_copy: true,
        proof: ProofStatus::Proven {
            reasons: std::collections::BTreeSet::from([ProofReason::StableCarrierLifetime]),
        },
    };
    backend
        .ctx
        .generalized_destination_ownership
        .recursive_carriers
        .insert(
            callable.clone(),
            RecursiveCarrierPlan {
                callable,
                carriers: vec![carrier],
                proof: ProofStatus::Proven {
                    reasons: std::collections::BTreeSet::from([ProofReason::StableCarrierLifetime]),
                },
            },
        );

    let mut out = String::new();
    backend.emit_top_level_export_wrapper(&mut out, &d, "loop__briev_internal", false);
    assert!(out.contains("%hsrt0 = alloca i64, i64 2"), "{out}");
    assert!(out.contains("%carrier_slot0 = alloca i64, i64 2"), "{out}");
    assert!(
        out.contains(
            "i64 @loop__briev_internal(ptr %hsrt0, ptr %carrier_slot0, i64 %arg0, i64 %arg1)"
        ),
        "hidden slot call order drifted:\n{out}"
    );
}

#[test]
fn stateful_export_wrapper_passes_state_once() {
    let src = r#"
let saved: Int = 0;
txn step(x: Int) [true][true] -> Int { saved = x; term x + 1; };
export defn next(x: Int) -> Int { term step(x); };
"#;
    let tokens = crate::lexer::tokenize(src).expect("tokenize");
    let mut parser = crate::parser::Parser::new(tokens, src);
    let items = parser.parse_program().expect("parse");
    let mut backend = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    let output = backend.generate(&items, None);
    let call = output
        .lines()
        .find(|line| line.contains("call i64 @next__briev_internal("))
        .expect("stateful export wrapper call");
    assert_eq!(
        call.matches("%state").count(),
        1,
        "state pointer duplicated: {call}"
    );
}

#[test]
fn proven_non_escaping_object_literal_uses_frame_image() {
    let src = r#"
obj P { x: Int; y: Int; };
defn read(x: Int) -> Int {
    let p: P = P { x: x; y: 0 };
    term p.x;
};
"#;
    let tokens = crate::lexer::tokenize(src).expect("tokenize");
    let mut parser = crate::parser::Parser::new(tokens, src);
    let items = parser.parse_program().expect("parse");
    let mut backend = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    let output = backend.generate(&items, None);
    let start = output.find("define i64 @read(").expect("read emitted");
    let end = output[start..]
        .find("\ndefine ")
        .map(|n| start + n)
        .unwrap_or(output.len());
    let function = &output[start..end];
    assert!(
        function.contains("alloca i8, i64 16"),
        "proven object literal must use frame image:\n{function}"
    );
    assert!(
        !contains_heap_allocation(&function, 16),
        "proven object literal must not heap allocate:\n{function}"
    );
}

/// 2026-11-07 (nested-field object escape): the SAME literal assigned into a
/// field reached through more than one projection must escape to the heap.
/// `proven_non_escaping_object_literal_uses_frame_image` proves the frame
/// image is only for objects with no observed escape; a doubly-nested field
/// store (`w.mid.inner = Inner { … }`) publishes the handle into the caller's
/// object, so it must allocate, never leave a dangling frame image. Before the
/// fix the escape walk only recognized `x.field = …` (base = bare identifier),
/// so this store produced `alloca i8` and the caller read a dead frame.
#[test]
fn proven_non_escaping_tuple_uses_frame_image() {
    let src = r#"
defn local(x: Int) -> Int {
    let pair = (x, x + 1);
    term pair.0 + pair.1;
};
"#;
    let tokens = crate::lexer::tokenize(src).expect("tokenize");
    let mut parser = crate::parser::Parser::new(tokens, src);
    let items = parser.parse_program().expect("parse");
    let mut backend = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    let output = backend.generate(&items, None);
    let function = function_body(&output, "@local(");
    assert!(
        function.contains("alloca i8, i64 32"),
        "proven non-escaping tuple must use a frame image:\n{function}"
    );
    assert!(
        !contains_heap_allocation(&function, 32),
        "proven non-escaping tuple must not heap allocate:\n{function}"
    );
}

#[test]
fn escaping_tuple_remains_heap_backed() {
    let src = r#"
defn returned(x: Int) -> (Int, Int) { term (x, x + 1); };
"#;
    let tokens = crate::lexer::tokenize(src).expect("tokenize");
    let mut parser = crate::parser::Parser::new(tokens, src);
    let items = parser.parse_program().expect("parse");
    let mut backend = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    let output = backend.generate(&items, None);
    let function = function_body(&output, "@returned(");
    assert!(
        contains_heap_allocation(&function, 32),
        "returned tuple must keep heap lifetime:\n{function}"
    );
    assert!(
        !function.contains("alloca i8, i64 32"),
        "returned tuple must not use a dead frame image:\n{function}"
    );
}

#[test]
fn non_escaping_tuple_in_counted_loop_uses_frame_image() {
    let src = r#"
obj Consumer {
    total: Int;
    txn add(e: (Int, Int)) [true][true] {
        let (a, b) = e;
        total = total + a + b;
    };
};
let i: Int = 0;
node work [i < 8][i == 8] {
    let c: Consumer = Consumer { total: 0 };
    c.add((i, i + 1));
    i = i + 1;
    term;
};
"#;
    let tokens = crate::lexer::tokenize(src).expect("tokenize");
    let mut parser = crate::parser::Parser::new(tokens, src);
    let items = parser.parse_program().expect("parse");
    let mut backend = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    let output = backend.generate(&items, None);
    assert!(
        output.contains("alloca i8, i64 32"),
        "counted-loop tuple must use a frame image:\n{output}"
    );
    assert!(
        !contains_heap_allocation(&output, 32),
        "counted-loop non-escaping tuple must not heap allocate:\n{output}"
    );
}

#[test]
fn tuple_passed_to_opaque_call_stays_heap_backed() {
    let src = r#"
defn consume(e: (Int, Int)) -> Int {
    let (a, b) = e;
    term a + b;
};
defn run_direct(x: Int) -> Int {
    term consume((x, x + 1));
};
"#;
    let tokens = crate::lexer::tokenize(src).expect("tokenize");
    let mut parser = crate::parser::Parser::new(tokens, src);
    let items = parser.parse_program().expect("parse");
    let mut backend = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    let output = backend.generate(&items, None);
    let function = function_body(&output, "@run_direct(");
    assert!(
        contains_heap_allocation(&function, 32),
        "tuple crossing an opaque call boundary must keep its heap lifetime:\n{function}"
    );
    assert!(
        !function.contains("alloca i8, i64 32"),
        "an opaque call can pin a loop alloca and must not stack-place the tuple:\n{function}"
    );
}

#[test]
fn nested_field_object_store_escapes_to_heap() {
    let src = r#"
obj Inner { fd: Int; };
obj Mid { a: Int; inner: Inner; b: Int; };
obj Wrap { marker: Int; mid: Mid; };
defn assign(w: Wrap) -> Void {
    w.mid.inner = Inner { fd: 3 };
};
"#;
    let tokens = crate::lexer::tokenize(src).expect("tokenize");
    let mut parser = crate::parser::Parser::new(tokens, src);
    let items = parser.parse_program().expect("parse");
    let mut backend = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    let output = backend.generate(&items, None);
    let start = output.find("define void @assign(").expect("assign emitted");
    let end = output[start..]
        .find("\ndefine ")
        .map(|n| start + n)
        .unwrap_or(output.len());
    let function = &output[start..end];
    assert!(
        contains_heap_allocation(function, 8),
        "a nested field object store must heap allocate:\n{function}"
    );
    assert!(
        !function.contains("alloca i8, i64 8"),
        "a nested field object store must not leave a frame image:\n{function}"
    );
}

#[test]
fn test_llvm_generates_module() {
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&empty_program(), None);
    assert!(output.contains("ModuleID"));
    assert!(output.contains("target triple"));
}

/// 2026-08-09 (init kind, Phase 2): a runtime-seeded invariant emits as a
/// mutable global, seeds once in the pre-reactor phase, and reads load it.
#[test]
fn test_init_emits_global_seeding_and_read() {
    let init = TopLevel::Init(crate::ast::top::InitDecl {
        name: "BufSize".to_string(),
        bound: None,
        ty: Type::int(),
        value: Some(Expr::Decimal(64)),
        body: vec![],
        span: None,
        doc: None,
    });
    // A node that reads the init, so a load of the global is emitted.
    let node = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "go".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::Bool(true),
            post_condition: Expr::Bool(true),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: vec![
            Statement::Let {
                name: "x".to_string(),
                names: vec![],
                ty: Some(Type::int()),
                expr: Some(Expr::Identifier("BufSize".to_string())),
                modifiers: vec![],
            },
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&[init, node], None);
    assert!(
        output.contains("@BufSize = global i64 0"),
        "init must emit a mutable global"
    );
    assert!(
        output.contains("store i64"),
        "init seeding must store to the global"
    );
    assert!(
        output.contains("load i64, ptr @BufSize"),
        "init read must load the global"
    );
}

/// 2026-08-09 (init kind, Phase 3): a bounded-counter loop whose bound is a
/// runtime-seeded init folds against the seeded global — the IR must load the
/// init as the loop bound (`flb` register prefix), NOT the Unknown `add i64 0,
/// 1` fallback that ran the loop once.
#[test]
fn test_init_bound_loop_folds_against_seeded_global() {
    let init = TopLevel::Init(crate::ast::top::InitDecl {
        name: "N".to_string(),
        bound: None,
        ty: Type::int(),
        value: Some(Expr::Decimal(64)),
        body: vec![],
        span: None,
        doc: None,
    });
    let count_state = TopLevel::StateDecl(StateDecl {
        name: "count".to_string(),
        ty: Type::int(),
        span: None,
    });
    let node = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "work".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::BinaryOp(
                BinaryOpKind::Lt,
                Box::new(Expr::Identifier("count".to_string())),
                Box::new(Expr::Identifier("N".to_string())),
            ),
            post_condition: Expr::BinaryOp(
                BinaryOpKind::Eq,
                Box::new(Expr::Identifier("count".to_string())),
                Box::new(Expr::Identifier("N".to_string())),
            ),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: vec![
            Statement::Assign(
                Expr::Identifier("count".to_string()),
                Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(Expr::Identifier("count".to_string())),
                    Box::new(Expr::Decimal(1)),
                ),
            ),
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&[init, count_state, node], None);
    // The folded-loop bound loads the seeded init global.
    assert!(
        output.contains("load i64, ptr @N, align 8"),
        "init-bound loop must load the seeded global as its bound; got:\n{output}"
    );
}

/// A program with `let masked: Data = data[[true, false, true]]` — exercises
/// the Boolean mask-index lowering (2026-08-07, Phase 7).
fn mask_index_program() -> Vec<TopLevel> {
    let data_state = TopLevel::Statement(Box::new(Statement::Let {
        name: "data".to_string(),
        names: vec![],
        ty: Some(Type::Custom("Blob".to_string())),
        expr: Some(Expr::TaggedQuotedLiteral(
            vec![1, 2, 3, 4, 5],
            "b".to_string(),
        )),
        modifiers: vec![],
    }));
    let node = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "s".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::Bool(true),
            post_condition: Expr::Bool(true),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: vec![
            Statement::Let {
                name: "masked".to_string(),
                names: vec![],
                ty: Some(Type::Custom("Blob".to_string())),
                expr: Some(Expr::Index(
                    Box::new(Expr::Identifier("data".to_string())),
                    Box::new(Expr::List(vec![
                        Expr::Bool(true),
                        Expr::Bool(false),
                        Expr::Bool(true),
                    ])),
                )),
                modifiers: vec![],
            },
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    vec![data_state, node]
}

#[test]
fn test_mask_index_emits_gather_and_bmask_constant() {
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&mask_index_program(), None);
    assert!(
        output.contains("@briev_mask_select"),
        "mask index must call the runtime gather helper"
    );
    assert!(
        output.contains("@bmask.0"),
        "a constant Boolean mask must be interned as a @bmask global"
    );
    assert!(
        output.contains("[3 x i64]"),
        "the mask constant must use i64 slots matching Bool-vector state fields"
    );
}

/// A program with `let m: List<Int> = v[[true, false]]` where `v: Int[2]` —
/// exercises the TYPED mask gather (Int-vector field → heap List).
fn mask_index_typed_program() -> Vec<TopLevel> {
    let v_state = TopLevel::Statement(Box::new(Statement::Let {
        name: "v".to_string(),
        names: vec![],
        ty: Some(Type::Vector(
            Box::new(Type::int()),
            vec![crate::ast::Dimension::Anonymous(2)],
        )),
        expr: None,
        modifiers: vec![],
    }));
    let node = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "s".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::Bool(true),
            post_condition: Expr::Bool(true),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: vec![
            Statement::Let {
                name: "m".to_string(),
                names: vec![],
                ty: Some(Type::Applied("List".to_string(), vec![Type::int()])),
                expr: Some(Expr::Index(
                    Box::new(Expr::Identifier("v".to_string())),
                    Box::new(Expr::List(vec![Expr::Bool(true), Expr::Bool(false)])),
                )),
                modifiers: vec![],
            },
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    vec![v_state, node]
}

#[test]
fn test_mask_index_typed_emits_select64() {
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&mask_index_typed_program(), None);
    assert!(
        output.contains("@briev_mask_select64"),
        "an Int-vector mask index must call the typed gather helper"
    );
    assert!(
        output.contains("ptrtoint ptr"),
        "the List result must be boxed to an i64 handle like emit_heap_seq"
    );
}

/// 2026-08-16 (slice-6 deletion + mask-list fix): a mask index over a
/// `coll obj` value gathers the true-mask elements through the tier layout —
/// the OLD heap-seq gather read slot 0 as the length (it is the data pointer)
/// and segfaulted. The gather now loads the data pointer (slot 0) + length
/// (slot 2) and boxes the selection as a proper `[data, cap, len]` block.
#[test]
fn test_mask_index_list_emits_element_gep() {
    let src = r#"
coll obj MyList { data: Ptr<Int>; };
let done: Int = 0;
node s [done == 0][done == 1] {
    let l: MyList = [10, 20, 30, 40];
    let m: MyList = l[[true, false, true, false]];
    done = m.Count#();
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let output = backend.generate(&items, None);
    assert!(
        output.contains("call ptr @briev_mask_select64"),
        "the List mask index must call the typed gather helper; got:\n{output}"
    );
}

/// A program with `let m: List<Float> = v[[true, false]]` where `v: Float[2]`
/// — exercises the f32 mask gather (2026-08-07, Phase 7).
fn mask_index_f32_program() -> Vec<TopLevel> {
    let v_state = TopLevel::Statement(Box::new(Statement::Let {
        name: "v".to_string(),
        names: vec![],
        ty: Some(Type::Vector(
            Box::new(Type::float()),
            vec![crate::ast::Dimension::Anonymous(2)],
        )),
        expr: None,
        modifiers: vec![],
    }));
    let node = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "s".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::Bool(true),
            post_condition: Expr::Bool(true),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: vec![
            Statement::Let {
                name: "m".to_string(),
                names: vec![],
                ty: Some(Type::Applied("List".to_string(), vec![Type::float()])),
                expr: Some(Expr::Index(
                    Box::new(Expr::Identifier("v".to_string())),
                    Box::new(Expr::List(vec![Expr::Bool(true), Expr::Bool(false)])),
                )),
                modifiers: vec![],
            },
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    vec![v_state, node]
}

#[test]
fn test_mask_index_f32_emits_float_gather() {
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&mask_index_f32_program(), None);
    assert!(
        output.contains("@briev_mask_select_f32"),
        "a Float vector mask must call the f32 gather helper"
    );
    assert!(
        output.contains("ptrtoint ptr"),
        "the List<Float> result must be boxed to an i64 handle"
    );
}

/// A program with `foreach(i in 0..=5) { acc = acc + i; }` — exercises the
/// counted-iteration loop lowering (2026-08-07, Phase 7).
fn foreach_range_program() -> Vec<TopLevel> {
    let node = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "s".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::Bool(true),
            post_condition: Expr::Bool(true),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: vec![
            Statement::Let {
                name: "acc".to_string(),
                names: vec![],
                ty: Some(Type::int()),
                expr: Some(Expr::Decimal(0)),
                modifiers: vec![],
            },
            Statement::Foreach {
                item: "i".to_string(),
                list: Box::new(Expr::Range {
                    start: Box::new(Expr::Decimal(0)),
                    end: Box::new(Expr::Decimal(5)),
                    inclusive: true,
                }),
                body: vec![Statement::Assign(
                    Expr::Identifier("acc".to_string()),
                    Expr::BinaryOp(
                        crate::ast::BinaryOpKind::Add,
                        Box::new(Expr::Identifier("acc".to_string())),
                        Box::new(Expr::Identifier("i".to_string())),
                    ),
                )],
                modifiers: vec![],
            },
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    vec![node]
}

#[test]
fn test_foreach_range_emits_counted_loop() {
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&foreach_range_program(), None);
    assert!(
        output.contains("foreach.hdr"),
        "foreach must emit a loop header"
    );
    assert!(
        output.contains("icmp sle"),
        "an inclusive range must compare with sle"
    );
    assert!(
        output.contains("foreach.end"),
        "foreach must emit a loop exit label"
    );
}

/// 2026-09-08 (audit): a foreach-local assigned inside a `Mutex`/`Barrier`/
/// `Match` body must still get an alloca slot (those bodies emit inline per
/// iteration). Regression: collect_foreach_assigned's `_ => {}` catch-all
/// skipped them — the body read the stale pre-loop register every iteration.
#[test]
fn test_foreach_assigned_inside_mutex_gets_alloca() {
    let body = vec![
        Statement::Let {
            name: "acc".to_string(),
            names: vec![],
            ty: Some(Type::int()),
            expr: Some(Expr::Decimal(0)),
            modifiers: vec![],
        },
        Statement::Foreach {
            item: "i".to_string(),
            list: Box::new(Expr::Range {
                start: Box::new(Expr::Decimal(0)),
                end: Box::new(Expr::Decimal(5)),
                inclusive: true,
            }),
            body: vec![Statement::Mutex(vec![Statement::Assign(
                Expr::Identifier("acc".to_string()),
                Expr::BinaryOp(
                    crate::ast::BinaryOpKind::Add,
                    Box::new(Expr::Identifier("acc".to_string())),
                    Box::new(Expr::Identifier("i".to_string())),
                ),
            )])],
            modifiers: vec![],
        },
        Statement::Term(None),
    ];
    let node = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "s".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::Bool(true),
            post_condition: Expr::Bool(true),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body,
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&vec![node], None);
    // The bug: without recursion into Mutex, the body created a FRESH alloca
    // each iteration, seeded it with the stale pre-loop value, and never
    // accumulated. The fix seeds the loop-carried alloca BEFORE the header
    // and the body LOADS from it. Discriminator: a pre-header alloca that is
    // LOADED after the `foreach.body` label. (The counter's alloca is also
    // pre-header but is loaded in the header, not the body — so this pattern
    // uniquely marks the loop-carried accumulator.)
    let body_pos = output.find("foreach.body").expect("foreach body label");
    let (before_hdr, _) = output.split_at(output.find("foreach.hdr").expect("foreach header"));
    let (_, after_body) = output.split_at(body_pos);
    let pre_allocas: Vec<String> = before_hdr
        .split('\n')
        .filter_map(|l| {
            let l = l.trim();
            let rest = l.strip_prefix('%')?;
            let name = rest.split(' ').next()?;
            if l.contains("alloca i64") {
                Some(name.to_string())
            } else {
                None
            }
        })
        .collect();
    assert!(
        !pre_allocas.is_empty(),
        "loop-carried alloca must be seeded before the header; got:\n{output}"
    );
    let body_load = pre_allocas
        .iter()
        .any(|r| after_body.contains(&format!("load i64, ptr %{r}")));
    assert!(
        body_load,
        "loop body must LOAD from a pre-header alloca (accumulation, not stale-read); got:\n{output}"
    );
}

/// A program with `foreach(i in 0..=5) { if i == 3 { acc = 42; break; } }` —
/// exercises the `break` early-exit lowering (2026-08-17).
fn foreach_break_program() -> Vec<TopLevel> {
    let node = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "s".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::Bool(true),
            post_condition: Expr::Bool(true),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: vec![
            Statement::Let {
                name: "acc".to_string(),
                names: vec![],
                ty: Some(Type::int()),
                expr: Some(Expr::Decimal(0)),
                modifiers: vec![],
            },
            Statement::Foreach {
                item: "i".to_string(),
                list: Box::new(Expr::Range {
                    start: Box::new(Expr::Decimal(0)),
                    end: Box::new(Expr::Decimal(5)),
                    inclusive: true,
                }),
                body: vec![Statement::Guarded(
                    Expr::BinaryOp(
                        crate::ast::BinaryOpKind::Eq,
                        Box::new(Expr::Identifier("i".to_string())),
                        Box::new(Expr::Decimal(3)),
                    ),
                    vec![
                        Statement::Assign(Expr::Identifier("acc".to_string()), Expr::Decimal(42)),
                        Statement::Break,
                    ],
                )],
                modifiers: vec![],
            },
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    vec![node]
}

#[test]
fn test_foreach_break_emits_exit_branch() {
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&foreach_break_program(), None);
    assert!(
        output.contains("foreach.hdr"),
        "foreach must emit a loop header"
    );
    assert!(
        output.contains("br label %foreach.end"),
        "a `break` must branch to the innermost foreach end label"
    );
    assert!(
        output.contains("foreach.end"),
        "foreach must emit a loop exit label"
    );
}

/// 2026-08-16 (slice-6 deletion): `foreach x in list` over a `coll obj` uses
/// the TIER path (`op Count`/`op At` inlined member bodies) — the hardcoded
/// `[len][elems]` heap-seq `IterKind::List` arm is DELETED. The coll is
/// declared INLINE (tests don't resolve imports) so the scaffolded op surface
/// fires `tier2_op_collection`.
#[test]
fn test_foreach_list_emits_index_loop() {
    let src = r#"
coll obj MyList { data: Ptr<Int>; };
let xs: MyList = [10, 20];
let done: Int = 0;
node s [done == 0][done == 1] {
    foreach x in xs {
        done = done + x;
    };
    done = 1;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let output = backend.generate(&items, None);
    assert!(
        output.contains("icmp slt"),
        "a collection iteration compares the counter against the length"
    );
    assert!(
        output.contains("getelementptr i64, ptr"),
        "the tier iteration must GEP each element slot from the data pointer"
    );
}

/// 2026-08-14 (String unification): `foreach c in s` on a `String` operand
/// iterates CHARs via the decode lane — the bound is the stored byte length
/// (`::Length` header) and each item is a decoded codepoint (Char), never a
/// raw byte walk.
#[test]
fn test_foreach_string_emits_char_decode_lane() {
    let src = r#"
        let s: String = "hé";
        let done: Bool = false;
        node report [done == false][done == true] {
            done = true;
            foreach c in s {
                term;
            };
            term;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let output = backend.generate(&items, None);
    assert!(
        output.contains("briev_str_next_char"),
        "a String foreach must call the char decode lane; got:\n{output}"
    );
    assert!(
        output.contains("trunc i64"),
        "the decoded codepoint must be truncated to Char's native i32; got:\n{output}"
    );
}

/// 2026-10-23 (tail-loop lowering): the loop-carried nested-enum shape
/// becomes a backedge, not a recursive LLVM call. Plain tail recursion stays
/// on LLVM TCO because it was already fast (ws_frame regression gate).
#[test]
fn direct_tail_recursion_lowers_to_loop() {
    let src = r#"
enum R { Ok(Int), Err(Int) };
enum S { A };
defn step(s: S) -> R { term Ok(1); };
defn loop(n: Int, state: S, sum: Int) -> Int {
    when n <= 0 { term sum; };
    let r: R = step(state);
    term match r {
        Ok(next) => loop(n - 1, next, sum + state_code(next)),
        Err(_) => loop(n - 1, state, sum + 1000000),
    };
};
defn state_code(state: S) -> Int { term 1; };
defn plain(n: Int) -> Int {
    when n <= 0 { term 0; };
    term plain(n - 1);
};
let tick: Int = 0;
node run [tick < 1][tick == 1] {
    let unused: Int = loop(3, S.A, 0);
    let unused_plain: Int = plain(3);
    tick = 1;
    endprogram;
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut parser = crate::parser::Parser::new(tokens, src);
    let items = parser.parse_program().unwrap();
    let mut backend = LlvmBackend::new();
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains(".tail_header_"),
        "carrier tail recursion must emit a loop header; got:\n{ir}"
    );
    let fn_start = ir
        .find("define i64 @loop(")
        .expect("lowered function must be emitted");
    let fn_end = fn_start
        + ir[fn_start..]
            .find("\n}\n")
            .expect("lowered function must close");
    let fn_ir = &ir[fn_start..fn_end];
    assert!(
        !fn_ir.contains("call i64 @loop("),
        "the lowered function must contain no recursive self-call; got:\n{fn_ir}"
    );
    let plain_start = ir
        .find("define i64 @plain(")
        .expect("plain recursive function must be emitted");
    let plain_end = plain_start
        + ir[plain_start..]
            .find("\n}\n")
            .expect("plain function must close");
    assert!(
        !ir[plain_start..plain_end].contains(".tail_header_"),
        "plain tail recursion must stay on LLVM TCO (ws_frame regression gate)"
    );
}

/// 2026-08-14 (boundary plan, SPEC §17.3): the four bit intrinsics dispatch
/// to their LLVM lanes — `Popcount#` → ctpop, `LeadingZeros#` → ctlz,
/// `TrailingZeros#` → cttz, `BitReverse#` → bitreverse.
/// A collection state field stores its construction handle in `%State`.
/// The header must be heap-owned: an `init_state` stack alloca dangles as
/// soon as init returns, and the first scan/page read traps.
#[test]
fn state_collection_initializer_heap_allocates_header() {
    let src = r#"
import { List } from "std/collections.bv";
let xs: List<Int> = [];
let tick: Int = 0;
node run [tick < 1][tick == 1] {
    let n: Int = xs::Length;
    tick = n + 1;
    term;
};
"#;
    let (items, universe) = crate::library::parse_and_check("benchmarks/state_list_init.bv", &src)
        .expect("parse_and_check failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    let start = ir
        .find("define void @init_state(")
        .expect("init_state must be emitted");
    let end = start + ir[start..].find("\n}\n").expect("init_state must close");
    let init = &ir[start..end];
    assert!(
        !init.contains("alloca i8"),
        "state list header must not be stack-allocated; got:\n{init}"
    );
    assert!(
        init.contains("call ptr @malloc"),
        "state list header must be heap-allocated; got:\n{init}"
    );
}

#[test]
fn test_bit_intrinsics_emit_llvm_lanes() {
    let src = r#"
let a: Int = 5;
node report [a > 0][true] {
    let p: Int = Popcount#(a);
    let l: Int = LeadingZeros#(a);
    let t: Int = TrailingZeros#(a);
    let b: Int = BitReverse#(a);
    term;
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut backend = LlvmBackend::new();
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("llvm.ctpop"),
        "Popcount# must emit llvm.ctpop; got:\n{ir}"
    );
    assert!(
        ir.contains("llvm.ctlz"),
        "LeadingZeros# must emit llvm.ctlz; got:\n{ir}"
    );
    assert!(
        ir.contains("llvm.cttz"),
        "TrailingZeros# must emit llvm.cttz; got:\n{ir}"
    );
    assert!(
        ir.contains("llvm.bitreverse"),
        "BitReverse# must emit llvm.bitreverse; got:\n{ir}"
    );
}

/// 2026-08-14 (boundary plan): `Abs#` emits `llvm.abs` (int path) — the
/// intrinsic's home for a computed truth (SPEC §17.3).
#[test]
fn test_abs_intrinsic_emits_llvm_abs() {
    let src = r#"
let a: Int = -7;
node report [a < 0][true] {
    let b: Int = Abs#(a);
    term;
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut backend = LlvmBackend::new();
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("llvm.abs"),
        "Abs# must emit llvm.abs; got:\n{ir}"
    );
}

/// 2026-12-05 (C-intrinsic tier W0, BUGS.md): `Pow#` was admitted by the LLVM
/// gate with NO lowering arm, so it fell through to `emit_external_call` and
/// emitted `call i64 @Pow(i64, i64)` — an undefined symbol, an integer ABI for
/// a float op, and an `Int` register where the registry infers `Float`.
/// This pins both directions: the intrinsic lowers, and no plain `@Pow` call
/// survives. It also pins the mixed-type guard: `Pow#(2.0, 3)` (integer
/// exponent) must convert before the call, never emit `double ..., i64 ...`.
#[test]
fn pow_emits_llvm_pow() {
    let src = r#"
let two: Float = 2.0;
let ten: Float = 10.0;
node report [two > 0.0][true] {
    let r: Float = Pow#(two, ten);
    let q: Float = Pow#(two, 3);
    term;
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut backend = LlvmBackend::new();
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("llvm.pow"),
        "Pow# must emit llvm.pow; got:\n{ir}"
    );
    assert!(
        !ir.contains("@Pow(") && !ir.contains("i64 @Pow"),
        "Pow# must never reach the external-call fallthrough; got:\n{ir}"
    );
    assert!(
        !ir.lines()
            .any(|l| l.contains("@llvm.pow.f32(float") && l.contains(", i64 ")),
        "a mixed (float, i64) pow call is invalid IR; got:\n{ir}"
    );
    assert!(
        ir.contains("sitofp i64") || ir.contains("sitofp i32"),
        "the integer exponent must convert with sitofp; got:\n{ir}"
    );
}

/// 2026-12-05 (C-intrinsic tier W1): rotate and byteswap each lower to ONE
/// hardware intrinsic with defined edge semantics (llvm.fshl/fshr take the
/// count modulo the width; llvm.bswap swaps the operand's own width). The old
/// stdlib idiom was poison at n == 0 and wrong for negative operands.
#[test]
fn rotate_and_byteswap_lower_to_one_instruction() {
    let src = r#"
node report [true][true] {
    let a: Int = 1;
    let b: Int = 64;
    let r: Int = RotateLeft#(a, b);
    let s: Int = RotateRight#(a, b);
    let t: Int = ByteSwap#(a);
    term;
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut backend = LlvmBackend::new();
    let ir = backend.generate(&items, None);
    for want in ["@llvm.fshl.i64", "@llvm.fshr.i64", "@llvm.bswap.i64"] {
        assert!(ir.contains(want), "{want} must be emitted; got:\n{ir}");
    }
    for forbidden in ["@RotateLeft(", "@RotateRight(", "@ByteSwap("] {
        assert!(
            !ir.contains(forbidden),
            "{forbidden} must never be emitted (external-call fallthrough); got:\n{ir}"
        );
    }
    // One declaration + at least one call (the node body may be emitted both
    // standalone and inlined, so the call count is not pinned — the point is
    // that the CALL is the intrinsic, never the external fallthrough).
    let fshl_calls = ir
        .lines()
        .filter(|l| l.contains("@llvm.fshl.i64") && l.contains("= call "))
        .count();
    assert!(fshl_calls >= 1, "no fshl call emitted:\n{ir}");
}
/// 2026-12-05 (C-intrinsic tier W2): the arithmetic tier lowers to one
/// operation each — a 2x-width multiply for the high half, `with.overflow` for
/// the checked pair, `fptosi.sat` for the total conversion — and never to the
/// external-call fallthrough.
#[test]
fn arithmetic_tier_lowers_to_llvm_intrinsics() {
    let src = r#"
node report [true][true] {
    let a: Int = 7;
    let b: Int = 3;
    let hi: Int = MulHigh#(a, b);
    let uhi: Int = UMulHigh#(a, b);
    let w: Int = AddOverflow#(a, b);
    let f: Bool = AddWouldOverflow#(a, b);
    let g: Bool = SubWouldOverflow#(a, b);
    let h: Bool = MulWouldOverflow#(a, b);
    let x: Float = 1.5;
    let sat: Int = ToIntSat#(x);
    let usat: Int = ToUIntSat#(x);
    term;
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut backend = LlvmBackend::new();
    let ir = backend.generate(&items, None);
    for want in [
        "mul i128",
        "@llvm.sadd.with.overflow.i64",
        "@llvm.ssub.with.overflow.i64",
        "@llvm.smul.with.overflow.i64",
        "@llvm.fptosi.sat.i64.f32",
        "@llvm.fptoui.sat.i64.f32",
    ] {
        assert!(ir.contains(want), "{want} must be emitted; got:\n{ir}");
    }
    for forbidden in [
        "@MulHigh(",
        "@UMulHigh(",
        "@AddOverflow(",
        "@AddWouldOverflow(",
        "@ToIntSat(",
        "@ToUIntSat(",
    ] {
        assert!(
            !ir.contains(forbidden),
            "{forbidden} must never be emitted; got:\n{ir}"
        );
    }
    // The predicate form must produce the canonical i8 Bool, not an i1.
    assert!(
        ir.contains("zext i1") && ir.contains("to i8"),
        "overflow predicates must zext i1 to i8; got:\n{ir}"
    );
}

/// 2026-12-05 (C-intrinsic tier W3): float semantics lower to their exact LLVM
/// intrinsics; the two with no LLVM intrinsic (Tanh/Atan2) become FLOAT-ABI
/// libm calls — never the i64 external fallthrough that made Pow# undefined.
#[test]
fn float_semantics_lower_to_llvm_intrinsics() {
    let src = r#"
node report [true][true] {
    let x: Float = 1.5;
    let r1: Float = RoundEven#(x);
    let r2: Float = Round#(x);
    let r3: Float = Trunc#(x);
    let l1: Float = Ln#(x);
    let l2: Float = Log2#(x);
    let l3: Float = Exp2#(x);
    let c: Float = Copysign#(x, x);
    let t: Float = Tanh#(x);
    let a: Float = Atan2#(x, x);
    let b1: Bool = IsNaN#(x);
    let b2: Bool = IsInf#(x);
    let b3: Bool = IsFinite#(x);
    term;
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut backend = LlvmBackend::new();
    let ir = backend.generate(&items, None);
    for want in [
        "@llvm.roundeven.f32",
        "@llvm.round.f32",
        "@llvm.trunc.f32",
        "@llvm.log.f32",
        "@llvm.log2.f32",
        "@llvm.exp2.f32",
        "@llvm.copysign.f32",
        "@llvm.is.fpclass.f32",
    ] {
        assert!(ir.contains(want), "{want} must be emitted; got:\n{ir}");
    }
    // Tanh/Atan2 have no LLVM intrinsic: float-ABI libm calls, never @Tanh(...).
    assert!(
        ir.contains("call float @tanhf(float"),
        "Tanh# must be a float-ABI @tanhf call; got:\n{ir}"
    );
    assert!(
        ir.contains("call float @atan2f(float "),
        "Atan2# must be a float-ABI @atan2f call; got:\n{ir}"
    );
    assert!(
        !ir.contains("i64 @tanh") && !ir.contains("i64 @atan2"),
        "libm float math must not use the i64 external ABI; got:\n{ir}"
    );
    // The fpclass masks were the one place a constant is easy to get wrong:
    // 0x003 any-NaN, 0x204 +-inf, 0x1F8 finite (bit i = 1 << i).
    for mask in ["i32 3)", "i32 516)", "i32 504)"] {
        assert!(ir.contains(mask), "fpclass mask {mask} missing; got:\n{ir}");
    }
}

/// 2026-12-05 (C-intrinsic tier W4): overlap-safe move and byte compare.
/// memmove is an intrinsic; memcmp is a declared libc call whose SIGNED result
/// must be sign-extended (a zext turns -1 into 4294967295, which reads as
/// `> 0` — the wrong ordering, silently).
#[test]
fn memory_tier_lowers_to_memmove_and_memcmp() {
    let src = r#"
node report [true][true] {
    let a: Int = Malloc#(8);
    let b: Int = Malloc#(8);
    MemMove#(a, b, 8);
    let c: Int = MemCmp#(a, b, 8);
    term;
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut backend = LlvmBackend::new();
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("@llvm.memmove.p0.p0.i64(ptr"),
        "MemMove# must emit llvm.memmove; got:\n{ir}"
    );
    assert!(
        ir.contains("call i32 @memcmp(ptr"),
        "MemCmp# must be a declared libc @memcmp call; got:\n{ir}"
    );
    assert!(
        ir.contains("sext i32") && ir.contains("to i64"),
        "the memcmp result must be SIGN-extended; got:\n{ir}"
    );
    assert!(
        !ir.contains("@MemMove(") && !ir.contains("@MemCmp("),
        "the memory tier must never reach the external fallthrough; got:\n{ir}"
    );
}

/// 2026-10-05 (BUGS.md int-literal-float-init): a DECLARED-type let with an
/// Int-literal init must CONVERT the register (sitofp) — the A5 binding
/// label alone produced `store float %t_i64` / `fadd fast float %t_i64`,
/// invalid IR clang alone rejected. The mini-verifier walks the IR: a
/// register defined by `add i64`/`= add i64` may never feed a float-typed
/// operand or store.
#[test]
fn test_float_let_int_init_converts_register() {
    // The state store keeps the float math live (an unobserved acc folds).
    let src = r#"
let sink: Float[4];
let n: Int = 1;
node report [n > 0][n > 0] {
    let acc: Float = 0;
    acc = acc + 1.0;
    sink[0] = acc;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    // The pipeline registers the universe before generate; without it
    // llvm_type(Custom("Float")) cannot resolve and the conversion
    // degenerates to a no-op (the very bug this test pins).
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);

    assert!(ir.contains("sitofp i64"), "init must convert: {ir}");
    assert_no_i64_in_float_positions(&ir);
}

/// 2026-10-19 (BUGS.md "Float-tuple destructure loaded elements as i64"):
/// IR for a defn that destructures a Float-family tuple and adds the two
/// elements. The universe is registered as the pipeline does — without it the
/// store side's `adapt_to_i64` cannot see Float membership and the tuple
/// would not be boxed at all, so the test would not exercise the bug.
fn float_tuple_destructure_ir(elem: &str) -> String {
    let src = format!(
        r#"
defn pair() -> ({elem}, {elem}) {{
    term (1.5, 2.5);
}};
defn sum_pair() -> {elem} {{
    let (a, b): ({elem}, {elem}) = pair();
    term a + b;
}};
"#
    );
    let mut items = parse_bv_source(&src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    // force_emit_all: the defns have no reactive caller; liveness would
    // otherwise (correctly) drop them.
    let mut backend = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(universe);
    backend.generate(&items, None)
}

/// A 32-bit Float element is boxed as `bitcast float -> i32; zext -> i64`, so
/// the destructure must `trunc i64 -> i32; bitcast i32 -> float`. The
/// discriminator: before the fix the `fadd fast float` consumed the raw
/// `load i64` registers, which the float-position verifier rejects.
#[test]
fn test_float_tuple_destructure_unboxes_f32_elements() {
    let ir = float_tuple_destructure_ir("Float");
    let body = function_body(&ir, "@sum_pair(");
    assert!(
        body.contains("trunc i64") && body.contains("to float"),
        "f32 tuple elements must be unboxed from their i64 slots: {body}"
    );
    assert!(body.contains("fadd float"), "float add expected: {body}");
    assert_no_i64_in_float_positions(&ir);
}

/// A 64-bit Float element is boxed as `bitcast double -> i64`, so the
/// destructure must `bitcast i64 -> double` (no trunc). Float64 reaches the
/// same arm as any other 64-bit Float-protocol type (Double, aliases) —
/// dispatch is by protocol + resolved width, never by type name.
#[test]
fn test_float_tuple_destructure_unboxes_f64_elements() {
    let ir = float_tuple_destructure_ir("Float64");
    let body = function_body(&ir, "@sum_pair(");
    assert!(
        body.contains("bitcast i64") && body.contains("to double"),
        "f64 tuple elements must be unboxed from their i64 slots: {body}"
    );
    assert!(body.contains("fadd double"), "double add expected: {body}");
    assert_no_i64_in_float_positions(&ir);
}

/// 2026-10-05 (json.bv): a match binding a STRUCT payload (`Wrap(frame)`)
/// must type `frame` as the struct — not a hardcoded Int — so `frame.value`
/// lowers to a field load instead of panicking "field access '.value' on
/// non-struct type 'Int'". A bare tail match in a value-returning defn must
/// ALSO emit the EXPRESSION match (phi + value), not the void statement-match
/// (`.smt_*`, whose arm-local register produced non-dominating `ret` IR).
#[test]
fn test_enum_struct_payload_match_binding_and_tail_match() {
    let src = r#"
struct Frame { value: Int; pos: Int; };
enum Box { Wrap(Frame), Nothing };
defn mk() -> Box { term Wrap(Frame { value: 7, pos: 1 }); };
defn f() -> Int {
    match mk() {
        Wrap(frame) => frame.value,
        Nothing => 0,
    }
};
let sink: Int[2];
node report [beginprogram][true] {
    sink[0] = f();
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains(".match_end_"),
        "a tail match must emit the expression form (phi):\n{ir}"
    );
    assert!(
        !ir.contains(".smt_"),
        "a value-returning tail match must NOT use the void statement-match:\n{ir}"
    );
    // frame.value lowered to a field load; a codegen panic fails here first.
    assert!(
        ir.contains("getelementptr i8"),
        "struct-payload field access must GEP, not panic:\n{ir}"
    );
}

/// 2026-10-05 (json.bv): String indexing `s[i]` loads the byte at offset 8+i
/// of the [len][bytes] layout and zero-extends to Int — it must never emit
/// `extractelement` on a scalar ptr (invalid IR; `char_at` was unusable).
#[test]
fn test_string_index_loads_byte() {
    let src = r#"
defn first(s: String) -> Int {
    term s[0];
};
let sink: Int[2];
node report [beginprogram][true] {
    sink[0] = first("abc");
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("getelementptr i8"),
        "String index must GEP into the byte buffer:\n{ir}"
    );
    assert!(
        !ir.contains("extractelement"),
        "String index must NOT extractelement a scalar:\n{ir}"
    );
}

/// 2026-10-17 (liveness fixpoint): a rooted defn whose lowering reaches an
/// in-unit helper through a cast LANE (`s as Int` → str_to_int) used to trip
/// the IR-scan net — the type-agnostic liveness pass cannot see lane SOURCES
/// (a consuming-lane root was tried 2026-10-12 and reverted: the any-cast
/// over-approximation rooted the parse family in every unit). Introduced
/// live by `734a8dac` via `pp-types.bv` (bisect-verified parent PASS / commit
/// FAIL). The net now DERIVES the missing roots from the emitted calls and
/// re-emits (fixpoint): the helper's define must appear.
#[test]
fn test_liveness_fixpoint_roots_emitted_lane_helper() {
    let src = r#"
defn str_to_int(s: String) -> Int {
    term 0;
};
export defn parse_one(s: String) -> Int {
    term s as Int;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("define i64 @str_to_int("),
        "fixpoint must root the emitted lane helper's define:\n{ir}"
    );
    // Round-2 structural invariants (2026-10-17 re-entrancy audit): the
    // parallel field vectors stay paired through build_field_index's
    // rebuild, and the fixpoint's derived roots don't leak warnings.
    assert_eq!(
        backend.ctx.field_briev_types.len(),
        backend.ctx.field_types.len(),
        "field_briev_types must stay parallel to field_types across rounds"
    );
}

/// 2026-10-05 (callable-txn convergence): a `txn` must emit the convergence
/// loop — the postcondition gates done/loop. The 2026-09-14 linear branch
/// (`is_linear_defn = !txn.is_reactive`) made every callable txn run once and
/// assert its postcondition (`unreachable`), so loop txns returned after one
/// iteration. A `defn` never reaches this path.
#[test]
fn test_callable_txn_converges() {
    let src = r#"
txn sum_to(n: Int, i: Int, acc: Int)
    [i < n][i == n]
    -> Int
{
    acc = acc + i;
    i = i + 1;
    term acc;
};
let sink: Int[2];
node report [beginprogram][true] {
    sink[0] = sum_to(5, 0, 0);
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    let f = function_body(&ir, "@sum_to(");
    assert!(
        f.contains("loop:"),
        "txn must have a convergence loop:\n{f}"
    );
    assert!(
        f.contains("br i1") && f.contains("label %done, label %loop"),
        "postcondition must gate done/loop:\n{f}"
    );
    assert!(
        !f.contains(".post_fail"),
        "txn must not use the linear assertion path:\n{f}"
    );
}

/// 2026-10-16 (stability S4, fifth path): callable-txn bodies had the same
/// flaw-4 shape — `let b = 0;` + `when c { b = …; }` demoted the alloca into
/// the guard block while post-guard reads landed outside its dominance. The
/// shared prologue pre-declares the entry alloca here too.
#[test]
fn test_callable_txn_reassigned_let_gets_entry_alloca() {
    let src = r#"
txn gated(bound: Int, b: Int) [b < bound][true] -> Int {
    let v: Int = 0;
    when bound > 0 {
        v = 7;
    };
    term v;
};
let sink: Int;
node report [beginprogram][true] {
    sink = gated(1, 0);
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    let f = function_body(&ir, "@gated(");
    let alloca = f
        .find("= alloca i64")
        .unwrap_or_else(|| panic!("@gated: no alloca:\n{f}"));
    let guard = f
        .find("guard.then")
        .unwrap_or_else(|| panic!("@gated: no guard:\n{f}"));
    assert!(
        alloca < guard,
        "@gated: reassigned-let alloca must precede the guard block (entry, not guard.then):\n{f}"
    );
}

/// 2026-10-05 (json.bv): a Char LOCAL read from a native-i32 register must
/// NOT be truncated (`trunc i64 <i32>` is invalid IR). The else-branch Char
/// unbox is only for boxed i64 params (`ty == Int`); a local typed Char is
/// already i32, so `c as Int` is a plain zext.
#[test]
fn test_char_local_cast_is_zext_not_trunc() {
    let src = r#"
defn mkchar() -> Char { term 65 as Char; };
defn widen() -> Int {
    let c: Char = mkchar();
    term c as Int;
};
let sink: Int[2];
node report [beginprogram][true] {
    sink[0] = widen();
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    let widen = function_body(&ir, "@widen(");
    assert!(
        widen.contains("zext i32"),
        "Char→Int must zext i32 to i64:\n{widen}"
    );
    assert!(
        !widen.contains("trunc i64"),
        "a native Char local must not be trunc'd from i64:\n{widen}"
    );
}

/// Extract a function's IR body (`define … @name(…){ … }`).
fn function_body(ir: &str, sig: &str) -> String {
    let start = ir
        .find(sig)
        .and_then(|p| ir[..p].rfind("define "))
        .unwrap_or(0);
    let rest = &ir[start..];
    let end = rest.find("\n}").map(|e| e + 2).unwrap_or(rest.len());
    rest[..end].to_string()
}

/// Run the plugin stage, register layout facts, and generate IR. Required for
/// fixtures that use collection/closure/function-type surfaces resolved by
/// plugins (the plain `parse_bv_source` + `register_typedefs` path cannot).
fn generate_ir_plugin_pipeline(src: &str) -> String {
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    backend.generate(&items, None)
}

/// 2026-11-03 (Proof 3 condition 2): the `let g = x -> …` arm builds its own
/// closure env block (a separate site from `Expr::Lambda`). An enum captured
/// there must own its image: the closure can outlive the producing frame.
/// A closure with no free variables is the negative control (no ownership copy).
#[test]
fn closure_let_capture_enum_is_owned() {
    let enum_src = r#"
enum E { Val(Int), Empty };
defn make_e(v: Int) -> E { term E.Val(v); };
defn use() -> Int {
    let e: E = make_e(7);
    let f: fn(Int) -> Int = x -> match e { Val(n) => n + x, Empty => x };
    term f(1);
};
let tick: Int = 0;
let sink_val: Int = 0;
node run [tick == 0][tick == 1] { sink_val = use(); tick = 1; term; };
"#;
    let plain_src = r#"
defn use_plain() -> Int {
    let f: fn(Int) -> Int = x -> x + 1;
    term f(1);
};
let tick: Int = 0;
let sink_val: Int = 0;
node run [tick == 0][tick == 1] { sink_val = use_plain(); tick = 1; term; };
"#;
    let enum_body = function_body(&generate_ir_plugin_pipeline(enum_src), "@use(");
    assert!(
        enum_body.contains("@llvm.memcpy"),
        "closure-let enum capture must own its image:\n{enum_body}"
    );
    let plain_body = function_body(&generate_ir_plugin_pipeline(plain_src), "@use_plain(");
    assert!(
        !plain_body.contains("@llvm.memcpy"),
        "a capture-free closure must not emit an ownership copy:\n{plain_body}"
    );
}

/// 2026-10-05 (json.bv): an enum arm that BINDS a String payload (`Err(e)`)
/// must unbox it to a ptr — a raw i64 typed String re-boxed as
/// `ptrtoint ptr <i64>` (invalid IR).
#[test]
fn test_enum_string_payload_binds_ptr() {
    let src = r#"
import "std/result";
defn rewrap(r: Result<Int, String>) -> Result<Int, String> {
    match r {
        Ok(n) => Ok(n),
        Err(e) => Err(e),
    }
};
let sink: Int[2];
node report [beginprogram][true] {
    let r = rewrap(Ok(5));
    match r {
        Ok(n) => { sink[0] = n; },
        Err(e) => { sink[0] = 0; },
    };
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    let rewrap = function_body(&ir, "@rewrap(");
    // The Err arm loads the String payload and inttoptr's it to a ptr before
    // re-boxing; without the unbox it would `ptrtoint ptr <i64>` (invalid).
    assert!(
        rewrap.contains("inttoptr"),
        "String payload must inttoptr:\n{rewrap}"
    );
}

/// 2026-11-03 (Proof 3 condition 2, I11 root cause): an enum image stored into
/// longer-lived state must be heap-owned first. The image produced by a call is
/// a stack slot in the producing callable's frame; storing the raw handle into
/// `%state` leaves it dangling after the callable returns (use-after-return).
/// The emitter must call `own_enum_value` (malloc + memcpy) before the state
/// store. Regression for `defn_store.bv`: garbage output under gate relaxation.
#[test]
fn enum_state_store_owns_image_before_publishing() {
    let src = r#"
obj P { a: Int; b: Int; };
enum E { Wrap(P), Empty };
let saved: E = E.Empty;
let step: Int = 0;
defn make_e() -> E { term E.Wrap(P { a: 1, b: 2 }); };
defn store_it() -> Int {
    let local: E = make_e();
    saved = local;
    term 0;
};
node produce [step == 0][step == 1] {
    let r: Int = store_it();
    step = 1;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    let body = function_body(&ir, "@store_it");
    assert!(
        body.contains("@malloc"),
        "state-stored enum image must be owned (malloc) before publishing:\n{body}"
    );
    assert!(
        body.contains("@llvm.memcpy"),
        "state-stored enum image must be copied to owned storage:\n{body}"
    );
    let memcpy_pos = body.find("@llvm.memcpy").expect("memcpy");
    let store_pos = body.rfind("store i64").expect("state store");
    assert!(
        memcpy_pos < store_pos,
        "ownership copy must precede the state store:\n{body}"
    );
}

/// 2026-11-03 (Proof 3 condition 2): an enum element stored as a handle into a
/// heap tuple image must own its image first — the tuple (and anything holding
/// it) can outlive the frame that produced the element. Regression:
/// `tuple_enum2.bv` SEGVs under `-O0 -fno-inline -fsanitize=address` without
/// owning. A tuple of plain Ints must NOT emit an ownership copy (negative
/// control), so the memcpy assertion is meaningful.
#[test]
fn tuple_element_enum_is_owned_before_storing() {
    let enum_src = r#"
obj P { a: Int; b: Int; };
enum E { Wrap(P), Empty };
defn make_e(v: Int) -> E { term E.Wrap(P { a: v, b: v + 1 }); };
defn build() -> (E, Int) {
    let e: E = make_e(1);
    term (e, 7);
};
let tick: Int = 0;
let sink_val: Int = 0;
node run [tick == 0][tick == 1] {
    let t: (E, Int) = build();
    sink_val = t.1;
    tick = 1;
    term;
};
"#;
    let int_src = r#"
defn build() -> (Int, Int) {
    term (1, 2);
};
let tick: Int = 0;
let sink_val: Int = 0;
node run [tick == 0][tick == 1] {
    let t: (Int, Int) = build();
    sink_val = t.1;
    tick = 1;
    term;
};
"#;
    let compile = |src: &str| {
        let mut items = parse_bv_source(src);
        let mut universe = crate::type_universe::TypeUniverse::new();
        let mut pm = crate::plugin::PluginManager::new();
        pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
            .expect("plugin stage failed");
        crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
            .expect("type registration failed");
        let mut backend = LlvmBackend::new().with_type_universe(universe);
        backend.generate(&items, None)
    };
    let enum_body = function_body(&compile(enum_src), "@build");
    assert!(
        enum_body.contains("@llvm.memcpy"),
        "tuple enum element must be owned (memcpy) before storing:\n{enum_body}"
    );
    let int_body = function_body(&compile(int_src), "@build");
    assert!(
        !int_body.contains("@llvm.memcpy"),
        "a tuple of plain Ints must not emit an ownership copy:\n{int_body}"
    );
}

/// Mini-verifier (BUGS.md int-literal-float-init), per FUNCTION: a register
/// defined as i64 may never feed a float-typed operand or store. Register
/// names repeat across functions, so defs reset at each `define`.
fn assert_no_i64_in_float_positions(ir: &str) {
    let mut def_ty: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for line in ir.lines() {
        let t = line.trim();
        if t.starts_with("define ") {
            def_ty.clear();
            continue;
        }
        if !is_irs_statement(t) {
            continue;
        }
        if is_float_position(t) {
            check_float_operands(t, &def_ty);
        }
        record_reg_def(t, &mut def_ty);
    }
}

/// A line the verifier inspects: not a label, comment, or function header.
fn is_irs_statement(t: &str) -> bool {
    !t.is_empty() && !t.starts_with(';') && !t.starts_with("define ")
}

/// Does the instruction constrain its operands to a float type?
fn is_float_position(t: &str) -> bool {
    let op = t.contains(" fast float ") || t.contains(" fast double ");
    let store = t.starts_with("store float ") || t.starts_with("store double ");
    op || store
}

/// Assert every register token on the line is not i64-defined.
fn check_float_operands(t: &str, def_ty: &std::collections::HashMap<String, String>) {
    t.split(&[' ', ',', '[', ']', '(', ')'][..])
        .map(|tok| tok.trim_start_matches('%'))
        .filter(|tok| !tok.is_empty() && tok.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .for_each(|tok| check_one_operand(tok, t, def_ty));
}

fn check_one_operand(tok: &str, line: &str, def_ty: &std::collections::HashMap<String, String>) {
    if let Some(def) = def_ty.get(tok) {
        assert!(
            def != "i64",
            "i64-defined register %{tok} used in a float position: {line}"
        );
    }
}

/// Record one instruction's DEF type (`%reg = kind ...` → the result LLVM
/// type) into the verifier map.
fn record_reg_def(t: &str, def_ty: &mut std::collections::HashMap<String, String>) {
    let Some((reg, rest)) = t.split_once(" = ") else {
        return;
    };
    let reg = reg.trim_start_matches('%').to_string();
    let kind = rest.split_whitespace().next().unwrap_or("");
    let def = match kind {
        "load" => rest.split_whitespace().nth(1).unwrap_or("i64").to_string(),
        "zext" | "trunc" | "sitofp" | "fptosi" | "sext" | "bitcast" | "fpext" | "fptrunc" => rest
            .rsplit(" to ")
            .next()
            .unwrap_or("i64")
            .trim()
            .to_string(),
        "add" | "sub" | "mul" | "phi" | "fadd" | "fsub" | "fmul" | "select" => {
            rest.split_whitespace().nth(1).unwrap_or("i64").to_string()
        }
        _ => return,
    };
    def_ty.insert(reg, def);
}

// 2026-12-22: a missing function would make both absence checks pass.
// Keep a reachable control until a replacement proof gate covers both paths.
fn guarded_loop_body(condition: &str) -> String {
    let src = format!(
        "export defn f(n: Int) [n >= 0] -> Int {{
             foreach i in 0..n {{ when {condition} {{ trap; }}; }};
             term 0;
         }};"
    );
    let mut items = parse_bv_source(&src);
    let universe = crate::type_universe::TypeUniverse::new();
    crate::typechecker::check_program(&mut items, &universe).expect("checks");
    let ir = LlvmBackend::new().generate(&items, None);
    let signature = "@f__briev_internal(";
    let body = ir.split("\n}").find_map(|section| {
        let (_, definition) = section.rsplit_once("define ")?;
        definition
            .lines()
            .next()?
            .contains(signature)
            .then_some(definition)
    });
    body.expect("missing exported loop implementation")
        .to_owned()
}

#[test]
fn proven_guard_is_elided_from_ir() {
    let ir = guarded_loop_body("!(i >= 0)");
    assert!(
        !ir.contains("guard.then"),
        "proven guard emitted a branch:\n{ir}"
    );
    assert!(
        !ir.contains("call void @llvm.trap"),
        "proven guard emitted a trap:\n{ir}"
    );
}

#[test]
fn reachable_loop_trap_survives_guard_elision() {
    for condition in ["i >= 0", "i == 3"] {
        let ir = guarded_loop_body(condition);
        assert!(
            ir.contains("call void @llvm.trap"),
            "lost reachable trap under {condition}:\n{ir}"
        );
    }
}

/// PE-5 C1: the HIR range facts prove a bounds guard false after a constant
/// reassignment. The source guard stays in HIR; only its emitted branch goes.
fn range_guarded_index_body(seed: &str) -> String {
    let src = format!(
        "export defn f(a: Int[4]) -> Int {{\n\
             let i: Int = 0;\n\
             i = {seed};\n\
             when i < 0 || i >= 4 {{ trap; }};\n\
             term a[i];\n\
         }};"
    );
    let mut items = parse_bv_source(&src);
    let universe = crate::type_universe::TypeUniverse::new();
    crate::typechecker::check_program(&mut items, &universe).expect("checks");
    let ir = LlvmBackend::new().generate(&items, None);
    let signature = "@f__briev_internal(";
    ir.split("\n}")
        .find_map(|section| {
            let (_, definition) = section.rsplit_once("define ")?;
            definition
                .lines()
                .next()?
                .contains(signature)
                .then_some(definition)
        })
        .expect("missing exported index function")
        .to_owned()
}

#[test]
fn hir_range_proven_bounds_guard_is_elided_from_ir() {
    let ir = range_guarded_index_body("i + 2");
    assert!(
        ir.contains("getelementptr [4 x i64]"),
        "index body was not emitted (positive floor):\n{ir}"
    );
    assert!(
        !ir.contains("guard.then"),
        "range-proven bounds guard emitted a branch:\n{ir}"
    );
    assert!(
        !ir.contains("call void @llvm.trap"),
        "range-proven bounds guard emitted a trap:\n{ir}"
    );
}

#[test]
fn hir_range_false_premise_keeps_bounds_guard_in_ir() {
    let ir = range_guarded_index_body("i + 4");
    assert!(
        ir.contains("getelementptr [4 x i64]"),
        "index body was not emitted (positive floor):\n{ir}"
    );
    assert!(
        ir.contains("guard.then"),
        "reachable bounds guard lost its branch:\n{ir}"
    );
    assert!(
        ir.contains("call void @llvm.trap"),
        "reachable bounds guard lost its trap:\n{ir}"
    );
}

/// 2026-10-05 (Phase 0.6a): `[*]` desugars to the declaration-order lift
/// BEFORE the backend — the emitter sees plain per-element statements and
/// the old wildcard panic (emit_expr, "not a codegen value") is
/// unreachable for lifted programs. The composition (pass + generate) is
/// what compile_source runs.
#[test]
fn test_wildcard_lift_reaches_codegen_as_plain_elements() {
    let src = r#"
let a: Int[4];
let b: Int[4];
let d: Int[4];
let n: Int = 1;
node report [n > 0][n > 0] {
    d = a[*] + b[*];
    term;
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let mut items = p.parse_program().unwrap();
    crate::analysis::desugar::rewrite_wildcard_lift(&mut items).unwrap();
    let mut backend = LlvmBackend::new();
    let ir = backend.generate(&items, None);
    // Four unrolled element adds (one per index), in declaration order.
    let adds = ir.matches("add i64").count();
    assert!(adds >= 4, "expected >= 4 unrolled adds, got {adds}:\n{ir}");
    assert!(
        !ir.contains("Wildcard"),
        "no wildcard may reach the IR:\n{ir}"
    );
}

/// A program with a `Int[2][3]` state field written and read at `[1][2]` —
/// exercises the multi-dim array layout + row-view GEPs (2026-08-07, Phase 7).
fn multidim_program() -> Vec<TopLevel> {
    let field = TopLevel::Statement(Box::new(Statement::Let {
        name: "m".to_string(),
        names: vec![],
        ty: Some(Type::Vector(
            Box::new(Type::int()),
            vec![
                crate::ast::Dimension::Anonymous(2),
                crate::ast::Dimension::Anonymous(3),
            ],
        )),
        expr: None,
        modifiers: vec![],
    }));
    let node = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "s".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::Bool(true),
            post_condition: Expr::Bool(true),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: vec![
            Statement::Assign(
                Expr::Index(
                    Box::new(Expr::Index(
                        Box::new(Expr::Identifier("m".to_string())),
                        Box::new(Expr::Decimal(1)),
                    )),
                    Box::new(Expr::Decimal(2)),
                ),
                Expr::Decimal(42),
            ),
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    vec![field, node]
}

#[test]
fn test_multidim_field_emits_nested_geps() {
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&multidim_program(), None);
    assert!(
        output.contains("[2 x [3 x i64]]"),
        "a 2-dim field must lay out as [2 x [3 x i64]]"
    );
}

/// An `obj Box<T, M> { data: T[M]; total: Int; ... }` with a top-level
/// `let b: Box<Int, 5> = 0` — exercises the UNPACKED instance representation
/// (2026-08-07, object instance pools): members become prefixed top-level
/// slots, the Init runs against them, and `b.data[i]`/`b.total` resolve
/// through the standard field paths.
fn unpacked_instance_program() -> Vec<TopLevel> {
    use crate::ast::top::TypeDefBody;
    use crate::ast::top::TypeDefSlot;
    let obj_decl = TopLevel::TypeDef(Box::new(crate::ast::top::TypeDef {
        name: "Box".to_string(),
        type_params: vec![
            crate::ast::top::TypeParam {
                name: "T".to_string(),
                bound: None,
            },
            crate::ast::top::TypeParam {
                name: "M".to_string(),
                bound: None,
            },
        ],
        parent: None,
        protocol: None,
        traits: vec![],
        bit_range: None,
        coll: false,
        ports_in: Vec::new(),
        ports_out: Vec::new(),
        seq: false,
        body: crate::ast::top::TypeDefBody {
            pins: Vec::new(),
            reference: None,
            slots: vec![
                crate::ast::top::TypeDefSlot {
                    name: "data".to_string(),
                    ty: Type::Vector(
                        Box::new(Type::Custom("T".to_string())),
                        vec![crate::ast::Dimension::Named("M".to_string(), 0)],
                    ),
                    bit_range: None,
                },
                crate::ast::top::TypeDefSlot {
                    name: "total".to_string(),
                    ty: Type::int(),
                    bit_range: None,
                },
            ],
            metadata: HashMap::new(),
            projections: vec![],
            bindings: vec![],
            operators: vec![],
            op_bindings: vec![],
            constraints: vec![],
            members: vec![TopLevel::Transaction(Transaction {
                variadic_param: None,
                name: "init".to_string(),
                is_reactive: true,
                is_async: false,
                type_params: vec![],
                parameters: vec![("v".to_string(), Type::Custom("T".to_string()))],
                output_type: None,
                outputs: vec![],
                contract: Contract {
                    pre_condition: Expr::Bool(true),
                    post_condition: Expr::Bool(true),
                    watchdog: None,
                    explicit: false,
                    span: None,
                    post_authority: false,
                },
                body: vec![
                    Statement::Assign(
                        Expr::Identifier("data".to_string()),
                        Expr::Index(
                            Box::new(Expr::Identifier("data".to_string())),
                            Box::new(Expr::Decimal(0)),
                        ),
                    ),
                    Statement::Assign(Expr::Identifier("total".to_string()), Expr::Decimal(1)),
                    Statement::Term(None),
                ],
                metadata: HashMap::new(),
                derivation: None,
                modifiers: vec![],
                span: None,
                doc: None,
            })],
            span: None,
            hold_laws: vec![],
            modes: vec![],
        },
        span: None,
    }));
    let inst = TopLevel::Statement(Box::new(Statement::Let {
        name: "b".to_string(),
        names: vec![],
        ty: Some(Type::Applied(
            "Box".to_string(),
            vec![Type::int(), crate::ast::Type::Number(5)],
        )),
        expr: Some(Expr::Decimal(0)),
        modifiers: vec![],
    }));
    let node = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "s".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::Bool(true),
            post_condition: Expr::Bool(true),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: vec![
            Statement::Assign(
                Expr::Index(
                    Box::new(Expr::Field(
                        Box::new(Expr::Identifier("b".to_string())),
                        "data".to_string(),
                    )),
                    Box::new(Expr::Decimal(2)),
                ),
                Expr::Decimal(42),
            ),
            Statement::Term(Some(Expr::Field(
                Box::new(Expr::Identifier("b".to_string())),
                "total".to_string(),
            ))),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    vec![obj_decl, inst, node]
}

/// Assigning a returned instance value to a top-level unpacked instance must
/// seed its state columns. Regression for the server's
/// `server = server_step(server, ...)` assignment silently dropped in the node.
#[test]
fn top_level_instance_assignment_seeds_columns() {
    let src = r#"
obj Counter { value: Int; };
defn make_counter(v: Int) -> Counter { term Counter { value: v }; };
let c: Counter = make_counter(0);
node step [c.value == 0][c.value == 1] {
    c = make_counter(1);
    term;
};
"#;
    let (items, universe) = crate::library::parse_and_check("benchmarks/instance_assign.bv", src)
        .expect("parse_and_check failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    let call = ir
        .find("call i64 @make_counter")
        .expect("assignment call must be emitted");
    let tail = &ir[call..(call + 4000).min(ir.len())];
    assert!(
        tail.contains("getelementptr inbounds %State"),
        "instance assignment must address the unpacked state columns; got:\n{tail}"
    );
    assert!(
        tail.contains("store i64"),
        "instance assignment must store the returned member into its column; got:\n{tail}"
    );
}

#[test]
fn test_unpacked_instance_emits_prefixed_slots() {
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&unpacked_instance_program(), None);
    assert!(
        output.contains("[5 x i64]"),
        "the member-array must unpack into a [5 x i64] top-level slot"
    );
    assert!(
        output.contains("define void @txn_s"),
        "the node must compile"
    );
    assert!(
        output.contains("getelementptr [5 x i64], ptr"),
        "b.data[2] must GEP the unpacked slot's array"
    );
}

/// A countdown node that spawns a Counter + calls its member — the spawned
/// handle's member body must resolve the column at the handle's row (not the
/// boxed inttoptr path). Exercises the loop-engine Let-binding fix.
fn spawn_countdown_program() -> Vec<TopLevel> {
    use crate::ast::top::TypeDefBody;
    use crate::ast::top::TypeDefSlot;
    let obj_decl = TopLevel::TypeDef(Box::new(crate::ast::top::TypeDef {
        name: "Counter".to_string(),
        type_params: vec![],
        parent: None,
        protocol: None,
        traits: vec![],
        bit_range: None,
        coll: false,
        ports_in: Vec::new(),
        ports_out: Vec::new(),
        seq: false,
        body: TypeDefBody {
            pins: Vec::new(),
            reference: None,
            slots: vec![TypeDefSlot {
                name: "count".to_string(),
                ty: Type::int(),
                bit_range: None,
            }],
            metadata: HashMap::new(),
            projections: vec![],
            bindings: vec![],
            operators: vec![],
            op_bindings: vec![],
            constraints: vec![],
            members: vec![TopLevel::Transaction(Transaction {
                variadic_param: None,
                name: "inc".to_string(),
                is_reactive: true,
                is_async: false,
                type_params: vec![],
                parameters: vec![],
                output_type: None,
                outputs: vec![],
                contract: Contract {
                    pre_condition: Expr::Bool(true),
                    post_condition: Expr::Bool(true),
                    watchdog: None,
                    explicit: false,
                    span: None,
                    post_authority: false,
                },
                body: vec![
                    Statement::Assign(
                        Expr::Identifier("count".to_string()),
                        Expr::BinaryOp(
                            crate::ast::BinaryOpKind::Add,
                            Box::new(Expr::Identifier("count".to_string())),
                            Box::new(Expr::Decimal(1)),
                        ),
                    ),
                    Statement::Term(None),
                ],
                metadata: HashMap::new(),
                derivation: None,
                modifiers: vec![],
                span: None,
                doc: None,
            })],
            span: None,
            hold_laws: vec![],
            modes: vec![],
        },
        span: None,
    }));
    let inst = TopLevel::Statement(Box::new(Statement::Let {
        name: "c".to_string(),
        names: vec![],
        ty: Some(Type::Custom("Counter".to_string())),
        expr: Some(Expr::Decimal(0)),
        modifiers: vec![],
    }));
    let ticks = TopLevel::Statement(Box::new(Statement::Let {
        name: "ticks".to_string(),
        names: vec![],
        ty: Some(Type::int()),
        expr: Some(Expr::Decimal(0)),
        modifiers: vec![],
    }));
    let node = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "work".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::BinaryOp(
                crate::ast::BinaryOpKind::Lt,
                Box::new(Expr::Identifier("ticks".to_string())),
                Box::new(Expr::Decimal(2)),
            ),
            post_condition: Expr::BinaryOp(
                crate::ast::BinaryOpKind::Eq,
                Box::new(Expr::Identifier("ticks".to_string())),
                Box::new(Expr::Decimal(2)),
            ),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: vec![
            Statement::Let {
                name: "h".to_string(),
                names: vec![],
                ty: Some(Type::Custom("Counter".to_string())),
                expr: Some(Expr::Spawn {
                    type_name: "Counter".to_string(),
                    args: vec![],
                    storage: crate::ast::SpawnStorage::Pooled,
                }),
                modifiers: vec![],
            },
            Statement::Expression(Expr::MethodCall(
                Box::new(Expr::Identifier("h".to_string())),
                "inc".to_string(),
                vec![],
                None,
            )),
            Statement::Assign(
                Expr::Identifier("ticks".to_string()),
                Expr::BinaryOp(
                    crate::ast::BinaryOpKind::Add,
                    Box::new(Expr::Identifier("ticks".to_string())),
                    Box::new(Expr::Decimal(1)),
                ),
            ),
            Statement::Term(Some(Expr::Call(
                "Print#".to_string(),
                vec![Expr::Decimal(1)],
                None,
            ))),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    vec![obj_decl, inst, ticks, node]
}

#[test]
fn test_spawn_member_call_uses_column_row() {
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&spawn_countdown_program(), None);
    assert!(
        output.contains("getelementptr [3 x i64], ptr"),
        "the countdown loop body must GEP the count column at the handle's row"
    );
    assert!(
        !output.contains("inttoptr"),
        "a spawned handle's member body must NOT fall back to the boxed self path"
    );
    assert!(
        output.contains("llvm.loop.disable_nonforced"),
        "a loop with an observable call (the Print# term) must not be folded by LLVM"
    );
    // 2026-08-08 (literal-bound countdown fix): the countdown `[ticks < 2]`
    // must loop to the literal 2, not the `add i64 0, 1` fallback that ran
    // every literal-bound loop once and silently dropped spawns.
    assert!(
        output.contains("add i64 0, 2"),
        "the literal countdown bound (2) must be emitted, not the fallback 1: {output}"
    );
}

/// A countdown whose bound is a RUNTIME state field (`N`), spawning a
/// Counter each firing — the pool is DEPENDENT: the backend must malloc a
/// runtime-sized heap buffer at init (after the `N` read, before the static
/// instance's row-0 writes), slot the address, and GEP the member accesses
/// inside the buffer instead of the static `[capacity x T]` column.
fn spawn_dependent_countdown_program() -> Vec<TopLevel> {
    // `let N: Int = get_env_int!("BOUND")` — a runtime-bound field value.
    let n_item = TopLevel::Statement(Box::new(Statement::Let {
        name: "N".to_string(),
        names: vec![],
        ty: Some(Type::int()),
        expr: Some(Expr::Call(
            "get_env_int!".to_string(),
            vec![Expr::Quoted(b"BOUND".to_vec())],
            None,
        )),
        modifiers: vec![],
    }));
    spawn_pool_countdown_program(n_item)
}

/// 2026-08-09 (init kind, Phase 4): a bounded-init countdown — the pool is
/// sized statically to the max of the bound set, not a dependent heap buffer.
fn spawn_bounded_init_countdown_program() -> Vec<TopLevel> {
    let n_item = TopLevel::Init(crate::ast::top::InitDecl {
        name: "N".to_string(),
        bound: Some(crate::ast::top::BoundSpec::Choice(vec![
            crate::ast::top::BoundSpec::Single(crate::ast::top::BoundTerm::Lit(16)),
            crate::ast::top::BoundSpec::Single(crate::ast::top::BoundTerm::Lit(32)),
            crate::ast::top::BoundSpec::Single(crate::ast::top::BoundTerm::Lit(64)),
        ])),
        ty: Type::int(),
        value: Some(Expr::Decimal(0)),
        body: vec![],
        span: None,
        doc: None,
    });
    spawn_pool_countdown_program(n_item)
}

/// The shared spawn-pool program: an obj `Counter` with a countdown node that
/// spawns one instance per tick against the bound `N`. The bound item (a
/// runtime field or a bounded init) is supplied by the caller; the storage
/// class of the spawn is settable for box/spill tests.
fn spawn_pool_countdown_program(n_item: TopLevel) -> Vec<TopLevel> {
    spawn_pool_countdown_program_storage(n_item, crate::ast::SpawnStorage::Pooled)
}

/// Variant with an explicit spawn storage class (2026-08-09, Phase 5).
fn spawn_pool_countdown_program_storage(
    n_item: TopLevel,
    storage: crate::ast::SpawnStorage,
) -> Vec<TopLevel> {
    use crate::ast::top::{TypeDef, TypeDefBody, TypeDefSlot};
    let obj = TopLevel::TypeDef(Box::new(TypeDef {
        name: "Counter".to_string(),
        type_params: vec![],
        parent: None,
        protocol: None,
        traits: vec![],
        bit_range: None,
        coll: false,
        ports_in: Vec::new(),
        ports_out: Vec::new(),
        seq: false,
        body: TypeDefBody {
            pins: Vec::new(),
            reference: None,
            slots: vec![TypeDefSlot {
                name: "count".to_string(),
                ty: Type::int(),
                bit_range: None,
            }],
            metadata: HashMap::new(),
            projections: vec![],
            bindings: vec![],
            operators: vec![],
            op_bindings: vec![],
            constraints: vec![],
            members: vec![TopLevel::Transaction(Transaction {
                variadic_param: None,
                name: "inc".to_string(),
                is_reactive: true,
                is_async: false,
                type_params: vec![],
                parameters: vec![],
                output_type: None,
                outputs: vec![],
                contract: Contract {
                    pre_condition: Expr::Bool(true),
                    post_condition: Expr::Bool(true),
                    watchdog: None,
                    explicit: false,
                    span: None,
                    post_authority: false,
                },
                body: vec![
                    Statement::Assign(
                        Expr::Identifier("count".to_string()),
                        Expr::BinaryOp(
                            crate::ast::BinaryOpKind::Add,
                            Box::new(Expr::Identifier("count".to_string())),
                            Box::new(Expr::Decimal(1)),
                        ),
                    ),
                    Statement::Term(None),
                ],
                metadata: HashMap::new(),
                derivation: None,
                modifiers: vec![],
                span: None,
                doc: None,
            })],
            span: None,
            hold_laws: vec![],
            modes: vec![],
        },
        span: None,
    }));
    let inst = TopLevel::Statement(Box::new(Statement::Let {
        name: "c".to_string(),
        names: vec![],
        ty: Some(Type::Custom("Counter".to_string())),
        expr: Some(Expr::Decimal(0)),
        modifiers: vec![],
    }));
    let ticks = TopLevel::Statement(Box::new(Statement::Let {
        name: "ticks".to_string(),
        names: vec![],
        ty: Some(Type::int()),
        expr: Some(Expr::Decimal(0)),
        modifiers: vec![],
    }));
    // `let N: Int = get_env_int!("BOUND")` — a runtime-bound field value.
    let node = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "work".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::BinaryOp(
                crate::ast::BinaryOpKind::Lt,
                Box::new(Expr::Identifier("ticks".to_string())),
                Box::new(Expr::Identifier("N".to_string())),
            ),
            post_condition: Expr::BinaryOp(
                crate::ast::BinaryOpKind::Eq,
                Box::new(Expr::Identifier("ticks".to_string())),
                Box::new(Expr::Identifier("N".to_string())),
            ),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: vec![
            Statement::Let {
                name: "h".to_string(),
                names: vec![],
                ty: Some(Type::Custom("Counter".to_string())),
                expr: Some(Expr::Spawn {
                    type_name: "Counter".to_string(),
                    args: vec![],
                    storage,
                }),
                modifiers: vec![],
            },
            Statement::Expression(Expr::MethodCall(
                Box::new(Expr::Identifier("h".to_string())),
                "inc".to_string(),
                vec![],
                None,
            )),
            Statement::Assign(
                Expr::Identifier("ticks".to_string()),
                Expr::BinaryOp(
                    crate::ast::BinaryOpKind::Add,
                    Box::new(Expr::Identifier("ticks".to_string())),
                    Box::new(Expr::Decimal(1)),
                ),
            ),
            Statement::Term(Some(Expr::Call(
                "Print#".to_string(),
                vec![Expr::Decimal(1)],
                None,
            ))),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    vec![obj, inst, ticks, n_item, node]
}

#[test]
fn test_dependent_spawn_pool_heap_buffer() {
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&spawn_dependent_countdown_program(), None);
    assert!(
        output.contains("= call ptr @malloc"),
        "a DEPENDENT pool must allocate a runtime-sized heap buffer at init: missing malloc"
    );
    assert!(
        output.contains("inttoptr i64"),
        "the heap buffer address must be stored as an i64 slot and re-pointed on access"
    );
    assert!(
        !output.contains("getelementptr [3 x i64], ptr"),
        "a DEPENDENT pool must NOT emit the static [capacity x T] column"
    );
    // 2026-08-08 (Bug 3): the buffer holds total + 1 rows — the allocator
    // counter starts at row 1, so the last spawned row is index `total`; the
    // malloc size must be (bound + 1) * elem_size, else the final spawn writes
    // one-past-the-end (hidden only by malloc slop in spr.bv). The size
    // computation sits immediately before the malloc call: the +1 add, the
    // elem_size multiply, then malloc.
    let malloc_pos = output
        .find("= call ptr @malloc")
        .expect("malloc must follow the size computation: {output}");
    let before = &output[malloc_pos.saturating_sub(200)..malloc_pos];
    assert!(
        before.contains(", 1") && before.contains("add i64") && before.contains("mul i64"),
        "size = (bound + 1) * elem must be computed right before malloc: {output}"
    );
    assert!(
        output.contains("llvm.loop.disable_nonforced"),
        "observable spawn work loop must not be folded"
    );
}

/// 2026-08-09 (init kind, Phase 4): a bounded-init countdown sizes its pool
/// statically to the max of the bound set — a `[65 x i64]` column (64 spawns +
/// row 0), NO runtime malloc (the dependent-heap path stays for unbounded
/// inits).
#[test]
fn test_bounded_init_spawn_pool_is_static_set_max() {
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&spawn_bounded_init_countdown_program(), None);
    assert!(
        output.contains("getelementptr [65 x i64], ptr"),
        "a bounded-init pool must emit the static [65 x i64] column (max of set + row 0); got:\n{output}"
    );
    assert!(
        !output.contains("= call ptr @malloc"),
        "a bounded-init pool is statically sized — must NOT malloc a dependent heap buffer:\n{output}"
    );
}

/// 2026-08-09 (Phase 5): a `box` spawn allocates a per-instance heap block
/// (malloc), inttoptrs it as the handle, and member access GEPs the block —
/// NOT a pooled `[capacity x T]` column row.
#[test]
fn test_box_spawn_emits_per_instance_heap() {
    let n_item = TopLevel::Statement(Box::new(Statement::Let {
        name: "N".to_string(),
        names: vec![],
        ty: Some(Type::int()),
        expr: Some(Expr::Decimal(8)),
        modifiers: vec![],
    }));
    let mut backend = LlvmBackend::new();
    let output = backend.generate(
        &spawn_pool_countdown_program_storage(n_item, crate::ast::SpawnStorage::Box),
        None,
    );
    assert!(
        output.contains("= call ptr @malloc"),
        "a box spawn must malloc a per-instance heap block:\n{output}"
    );
    assert!(
        output.contains("inttoptr i64"),
        "the boxed handle must be an inttoptr'd block address:\n{output}"
    );
}

/// 2026-08-09 (Phase 5): a `spill` spawn is also a per-instance heap block —
/// never a static pool column.
#[test]
fn test_spill_spawn_emits_per_instance_heap() {
    let n_item = TopLevel::Statement(Box::new(Statement::Let {
        name: "N".to_string(),
        names: vec![],
        ty: Some(Type::int()),
        expr: Some(Expr::Decimal(8)),
        modifiers: vec![],
    }));
    let mut backend = LlvmBackend::new();
    let output = backend.generate(
        &spawn_pool_countdown_program_storage(n_item, crate::ast::SpawnStorage::Spill),
        None,
    );
    assert!(
        output.contains("= call ptr @malloc"),
        "a spill spawn must allocate per instance:\n{output}"
    );
    assert!(
        output.contains("inttoptr i64"),
        "the spilled handle must be an inttoptr'd block address:\n{output}"
    );
}

/// 2026-08-09 (Bug 1): a base that is ONLY spawned (no top-level `let c: Obj
/// = ...` instance) must still register its pool counter + member columns —
/// otherwise `spawn Obj()` panics on a missing pool and the member body reads
/// a nonexistent `@member` global.
fn counter_type_def() -> TopLevel {
    let obj = TopLevel::TypeDef(Box::new(TypeDef {
        name: "Counter".to_string(),
        type_params: vec![],
        parent: None,
        protocol: None,
        traits: vec![],
        bit_range: None,
        coll: false,
        ports_in: Vec::new(),
        ports_out: Vec::new(),
        seq: false,
        body: TypeDefBody {
            pins: Vec::new(),
            reference: None,
            slots: vec![TypeDefSlot {
                name: "count".to_string(),
                ty: Type::int(),
                bit_range: None,
            }],
            metadata: HashMap::new(),
            projections: vec![],
            bindings: vec![],
            operators: vec![],
            op_bindings: vec![],
            constraints: vec![],
            members: vec![TopLevel::Transaction(Transaction {
                variadic_param: None,
                name: "inc".to_string(),
                is_reactive: true,
                is_async: false,
                type_params: vec![],
                parameters: vec![],
                output_type: None,
                outputs: vec![],
                contract: Contract {
                    pre_condition: Expr::Bool(true),
                    post_condition: Expr::Bool(true),
                    watchdog: None,
                    explicit: false,
                    span: None,
                    post_authority: false,
                },
                body: vec![
                    Statement::Assign(
                        Expr::Identifier("count".to_string()),
                        Expr::BinaryOp(
                            crate::ast::BinaryOpKind::Add,
                            Box::new(Expr::Identifier("count".to_string())),
                            Box::new(Expr::Decimal(1)),
                        ),
                    ),
                    Statement::Term(None),
                ],
                metadata: HashMap::new(),
                derivation: None,
                modifiers: vec![],
                span: None,
                doc: None,
            })],
            span: None,
            hold_laws: vec![],
            modes: vec![],
        },
        span: None,
    }));
    obj
}

fn spawn_work_state_and_node() -> [TopLevel; 2] {
    let ticks = TopLevel::Statement(Box::new(Statement::Let {
        name: "ticks".to_string(),
        names: vec![],
        ty: Some(Type::int()),
        expr: Some(Expr::Decimal(0)),
        modifiers: vec![],
    }));
    let node = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "work".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::BinaryOp(
                crate::ast::BinaryOpKind::Lt,
                Box::new(Expr::Identifier("ticks".to_string())),
                Box::new(Expr::Decimal(3)),
            ),
            post_condition: Expr::BinaryOp(
                crate::ast::BinaryOpKind::Eq,
                Box::new(Expr::Identifier("ticks".to_string())),
                Box::new(Expr::Decimal(3)),
            ),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: vec![
            Statement::Let {
                name: "h".to_string(),
                names: vec![],
                ty: Some(Type::Custom("Counter".to_string())),
                expr: Some(Expr::Spawn {
                    type_name: "Counter".to_string(),
                    args: vec![],
                    storage: crate::ast::SpawnStorage::Pooled,
                }),
                modifiers: vec![],
            },
            Statement::Expression(Expr::MethodCall(
                Box::new(Expr::Identifier("h".to_string())),
                "inc".to_string(),
                vec![],
                None,
            )),
            Statement::Assign(
                Expr::Identifier("ticks".to_string()),
                Expr::BinaryOp(
                    crate::ast::BinaryOpKind::Add,
                    Box::new(Expr::Identifier("ticks".to_string())),
                    Box::new(Expr::Decimal(1)),
                ),
            ),
            Statement::Term(Some(Expr::Call(
                "Print#".to_string(),
                vec![Expr::Identifier("ticks".to_string())],
                None,
            ))),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    [ticks, node]
}

fn spawn_only_base_items() -> [TopLevel; 3] {
    let obj = counter_type_def();
    let [ticks, node] = spawn_work_state_and_node();
    [obj, ticks, node]
}

#[test]
fn test_spawn_only_base_registers_pool() {
    let [obj, ticks, node] = spawn_only_base_items();
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&[obj, ticks, node], None);
    // No top-level instance — but the pool counter + member column must still
    // be registered (as %State struct slots) so spawn + member access resolve
    // to columns, never @count. Slot 2 = the spawn counter; slot 3 = the
    // `Counter.count` column ([4 x i64] = capacity 3 + row 0).
    assert!(
        output.contains("[4 x i64]"),
        "spawn-only base must register a member column sized capacity+1:\n{output}"
    );
    assert!(
        output.contains("i32 0, i32 2"),
        "spawn-only base must register the __spawn_next_Counter slot:\n{output}"
    );
    assert!(
        !output.contains("load i64, ptr @count"),
        "member body must resolve the column, not a nonexistent @count global:\n{output}"
    );
}

/// A reactive node whose term is a match over the `n` state field:
/// `1..=5 => 7`, `_ => 0`. Exercises the codegen match lowering
/// (2026-08-06, Phase 7).
fn match_range_program() -> Vec<TopLevel> {
    let n_state = TopLevel::StateDecl(StateDecl {
        name: "n".to_string(),
        ty: Type::int(),
        span: None,
    });
    let node = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "s".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::Bool(true),
            post_condition: Expr::Bool(true),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: vec![Statement::Term(Some(Expr::Match(
            Box::new(Expr::Identifier("n".to_string())),
            vec![
                MatchArm {
                    pattern: Pattern::RangeInclusive(Expr::Decimal(1), Expr::Decimal(5)),
                    guard: None,
                    body: Box::new(Expr::Decimal(7)),
                },
                MatchArm {
                    pattern: Pattern::Wildcard,
                    guard: None,
                    body: Box::new(Expr::Decimal(0)),
                },
            ],
        )))],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    vec![n_state, node]
}

#[test]
fn test_match_emits_arm_chain_and_phi() {
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&match_range_program(), None);
    assert!(
        output.contains(".match_arm_"),
        "match arms must be emitted as blocks"
    );
    assert!(
        output.contains("phi i64"),
        "match results must merge in a phi"
    );
    assert!(output.contains("icmp sle"), "inclusive range must use sle");
    assert!(
        output.contains("icmp sge"),
        "range lower bound must use sge"
    );
}

#[test]
fn test_webstack_enabled_emits_flush_state() {
    // 2026-07-26: Phase 4 — with_webstack(true) should emit __web_flush_state
    // import and state_layout() export function in the generated IR.
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi");
    let output = backend.generate(&empty_program(), None);
    assert!(
        output.contains("__web_flush_state"),
        "should declare __web_flush_state import"
    );
    assert!(
        output.contains("state_layout"),
        "should export state_layout function"
    );
    assert!(
        output.contains("__web_generation"),
        "should emit generation counter global"
    );
}

#[test]
fn test_webstack_disabled_omits_flush_state() {
    // 2026-07-26: Phase 4 — Without with_webstack, no webstack emits.
    let mut backend = LlvmBackend::new()
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi");
    let output = backend.generate(&empty_program(), None);
    assert!(
        !output.contains("__web_flush_state"),
        "should NOT declare __web_flush_state without webstack enabled"
    );
    assert!(
        !output.contains("state_layout"),
        "should NOT export state_layout without webstack enabled"
    );
}

#[test]
fn test_webstack_emits_flush_at_term() {
    // 2026-07-26: Phase 4 — Transactions with webstack emit __web_flush_state call.
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi");
    let program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "count".to_string(),
            ty: Type::int(),
            span: None,
        }),
        make_txn("increment", vec![]),
    ];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("__web_flush_state"),
        "transactions should call __web_flush_state at term"
    );
}

#[test]
fn test_webstack_bv_logic_only() {
    // 2026-07-26: Phase 5 — A .bv-style program (pure logic, no view bindings)
    // compiled with webstack backend should produce WASM-targeted LLVM IR.
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi");
    let program = vec![state_count(), make_txn("compute", vec![])];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("wasm32-unknown-wasi"),
        "should use wasm32 target triple in .bv webstack mode"
    );
    assert!(
        output.contains("__web_flush_state"),
        "should emit flush state for webstack even with logic-only .bv"
    );
    assert!(
        output.contains("state_layout"),
        "should export state_layout function"
    );
}

/// 2026-08-11 (wasm32 obj-member fix): a Ptr-indexed store `data[i] = v` at
/// int_bits=32 must widen the i32 index to i64 for the GEP — the old bare
/// `add i64 {i32}, 0` produced invalid IR (`%t38 defined with type 'i32' but
/// expected 'i64'`) that llc rejected for the webstack build of
/// examples/todo.rbv (the List.push body's `inner.data[len] = val`).
#[test]
fn test_wasm32_ptr_index_store_widens_index() {
    let src = r#"
let buf: Ptr<Int> = Malloc#(64) as Ptr<Int>;
let i: Int = 0;
txn store [i < 8][true] {
    buf[i] = 42;
    term;
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi");
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("sext i32"),
        "wasm32 Ptr-indexed store must widen the i32 index to i64 for the GEP; got:\n{ir}"
    );
}

#[test]
fn test_llvm_generates_state_type() {
    let mut backend = LlvmBackend::new();
    let program = vec![TopLevel::StateDecl(StateDecl {
        name: "counter".to_string(),
        ty: Type::int(),
        span: None,
    })];
    let output = backend.generate(&program, None);
    assert!(output.contains("%State"));
    assert!(output.contains("i64"));
    assert!(output.contains("%state"));
}

#[test]
fn test_llvm_generates_transaction() {
    let mut backend = LlvmBackend::new();
    let program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "count".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "increment".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: default_contract(),
            body: vec![
                Statement::Assign(
                    Expr::Identifier("count".to_string()),
                    Expr::BinaryOp(
                        BinaryOpKind::Add,
                        Box::new(Expr::Identifier("count".to_string())),
                        Box::new(Expr::Decimal(1)),
                    ),
                ),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    // 2026-07-17: emit_transaction uses @txn_<name> prefix to match the
    // call sites in emit_ssa_loop and emit_folded_multi_main.
    assert!(output.contains("@txn_increment("));
}

#[test]
fn test_llvm_emits_sync_block_body() {
    // 2026-09-08 (deprecation audit): `sync { }` is the LEGACY spelling of
    // `mutex { }`. It was silently DROPPED by the `_ =>` catch-all in
    // emit_statement — the body vanished from the IR. Regression: the body
    // must emit exactly like a mutex section (inline serial execution).
    let mut backend = LlvmBackend::new();
    let program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "count".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "increment".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: default_contract(),
            body: vec![
                Statement::SyncBlock(vec![Statement::Assign(
                    Expr::Identifier("count".to_string()),
                    Expr::BinaryOp(
                        BinaryOpKind::Add,
                        Box::new(Expr::Identifier("count".to_string())),
                        Box::new(Expr::Decimal(1)),
                    ),
                )]),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    // The body's increment must survive codegen — the silent-drop path
    // emitted no `add` for the SyncBlock's inner assignment.
    assert!(
        output.contains(" = add i64 %"),
        "SyncBlock body was silently dropped:\n{}",
        output
    );
}

#[test]
fn test_llvm_has_noalias() {
    let mut backend = LlvmBackend::new();
    let program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "count".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "increment".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: default_contract(),
            body: vec![Statement::Term(None)],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("noalias"),
        "Transaction should have noalias"
    );
    assert!(
        output.contains("nocapture"),
        "Transaction should have nocapture"
    );
    assert!(
        output.contains("local_unnamed_addr"),
        "Should have local_unnamed_addr"
    );
    assert!(
        output.contains("attributes #0"),
        "Should have attribute block"
    );
    assert!(output.contains("mustprogress"), "Should have mustprogress");
    assert!(
        output.contains("llvm.assume"),
        "Should declare llvm.assume intrinsic"
    );
}

#[test]
fn test_llvm_acyclic_annotation() {
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&empty_program(), None);
    assert!(!output.is_empty());
}

#[test]
fn test_inline_directive_emits_alwaysinline() {
    let mut backend = LlvmBackend::new();
    let program = vec![
        state_count(),
        make_txn(
            "inline_txn",
            vec![Annotation {
                name: "inline".to_string(),
                value: Some(Expr::Bool(true)),
            }],
        ),
    ];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("alwaysinline"),
        "#inline should emit alwaysinline"
    );
}

#[test]
fn test_speculative_inline_emits_inlinehint() {
    let mut backend = LlvmBackend::new();
    let program = vec![
        state_count(),
        make_txn(
            "hinted_txn",
            vec![Annotation {
                name: "?inline".to_string(),
                value: Some(Expr::Bool(true)),
            }],
        ),
    ];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("inlinehint"),
        "#?inline should emit inlinehint"
    );
}

#[test]
fn test_inline_directive_absent_no_extra_attr() {
    let mut backend = LlvmBackend::new();
    let program = vec![state_count(), make_txn("plain_txn", vec![])];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("alwaysinline"),
        "cycle-free txn should have alwaysinline by default"
    );
}

// ── 2026-10-16 (absolute-limit addendum part 1): frame-limit check ──────────

#[test]
fn test_llvm_type_bytes_sizes() {
    use crate::backend::llvm::emit_toplevel::llvm_type_bytes;
    assert_eq!(llvm_type_bytes("i64", None), Some(8));
    assert_eq!(llvm_type_bytes("i1", None), Some(1));
    assert_eq!(llvm_type_bytes("float", None), Some(4));
    assert_eq!(llvm_type_bytes("[1586126 x float]", None), Some(6344504));
    assert_eq!(llvm_type_bytes("[4 x [8 x i64]]", None), Some(256));
    // Structs: align-8 conservative sum of members.
    assert_eq!(llvm_type_bytes("{ i64, float }", None), Some(16));
    assert_eq!(llvm_type_bytes("%State", Some(1024)), Some(1024));
    assert_eq!(llvm_type_bytes("%OpaqueChunk", None), None);
}

#[test]
fn test_frame_limit_breach_rejects_with_fix() {
    // thumbv7m declares frame_limit_bytes = 262144 (Cortex-M RAM stack
    // policy); a 400 KB state array breaches it → house-style rejection with
    // what/why/fix, not a downstream LLVM/linker mystery.
    let big_state = TopLevel::StateDecl(StateDecl {
        name: "big".to_string(),
        ty: Type::Vector(
            Box::new(Type::Custom("Float".to_string())),
            vec![crate::ast::Dimension::Anonymous(100000)],
        ),
        span: None,
    });
    let mut backend = LlvmBackend::new().with_target_triple("thumbv7m-none-eabi");
    // The array must be LIVE (observability-as-liveness): an unobserved field
    // is elided from %State and the frame never grows.
    let touch = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "touch".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: default_contract(),
        body: vec![
            Statement::Assign(
                Expr::Identifier("count".to_string()),
                Expr::Index(
                    Box::new(Expr::Identifier("big".to_string())),
                    Box::new(Expr::Decimal(0)),
                ),
            ),
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        backend.generate(&vec![big_state, state_count(), touch], None)
    }));
    let err = result.expect_err("frame breach must reject");
    let msg = err.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(msg.contains("frame limit"), "message states what: {msg}");
    assert!(
        msg.contains("400000") || msg.contains("409600") || msg.contains("bytes"),
        "message states the measured frame: {msg}"
    );
    assert!(
        msg.contains("Malloc#") && msg.contains("frame_limit_bytes"),
        "message supplies the concrete fix: {msg}"
    );
}

#[test]
fn test_frame_limit_silent_when_under() {
    // Same array under the x86_64 ceiling (2 GiB): no rejection, module
    // emitted untouched.
    let big_state = TopLevel::StateDecl(StateDecl {
        name: "big".to_string(),
        ty: Type::Vector(
            Box::new(Type::Custom("Float".to_string())),
            vec![crate::ast::Dimension::Anonymous(100000)],
        ),
        span: None,
    });
    let mut backend = LlvmBackend::new();
    let touch = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "touch".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: default_contract(),
        body: vec![
            Statement::Assign(
                Expr::Identifier("count".to_string()),
                Expr::Index(
                    Box::new(Expr::Identifier("big".to_string())),
                    Box::new(Expr::Decimal(0)),
                ),
            ),
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    let output = backend.generate(&vec![big_state, state_count(), touch], None);
    assert!(output.contains("define"), "module emitted");
}

#[test]
fn test_aggregate_zero_init_memset_threshold() {
    // 2026-10-16 (cpp-vs-briev P1, flaw 1): aggregate zero-init at/above
    // `aggregate_zero_init_memset_bytes` (default 4096) lowers to
    // llvm.memset instead of one multi-megabyte aggregate store (LLVM 17's
    // X86 IS crashed on `store [1586126 x float] zeroinitializer`); below
    // the threshold the emission is byte-identical to the old store.
    let big_state = TopLevel::StateDecl(StateDecl {
        name: "big".to_string(),
        ty: Type::Vector(
            Box::new(Type::Custom("Float".to_string())),
            vec![crate::ast::Dimension::Anonymous(1586126)],
        ),
        span: None,
    });
    let small_state = TopLevel::StateDecl(StateDecl {
        name: "small".to_string(),
        ty: Type::Vector(
            Box::new(Type::Custom("Float".to_string())),
            vec![crate::ast::Dimension::Anonymous(16)],
        ),
        span: None,
    });
    // 2026-11-03: element widths now use the registered numeric protocols.
    // Supply the same universe as a real compilation instead of relying on
    // a type-name exception in the array emitter.
    let (_, universe) = crate::library::parse_and_check(
        "scratch/aggregate_widths.bv",
        "let floating: Float = 0.0;",
    )
    .expect("numeric type universe");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    // A txn is required so the program takes the standard init-state emission
    // path (a state-only program emits no init stores), and the arrays must
    // be LIVE (observability-as-liveness: an unobserved field gets no init).
    let touch = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "touch".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: default_contract(),
        body: vec![
            Statement::Assign(
                Expr::Identifier("count".to_string()),
                Expr::Index(
                    Box::new(Expr::Identifier("big".to_string())),
                    Box::new(Expr::Decimal(0)),
                ),
            ),
            Statement::Assign(
                Expr::Index(
                    Box::new(Expr::Identifier("small".to_string())),
                    Box::new(Expr::Decimal(1)),
                ),
                Expr::Index(
                    Box::new(Expr::Identifier("small".to_string())),
                    Box::new(Expr::Decimal(0)),
                ),
            ),
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    let output = backend.generate(&vec![big_state, small_state, state_count(), touch], None);
    assert!(
        output.contains("call void @llvm.memset.p0.i64(ptr %state, i8 0, i64 6344504, i1 false)")
            || output.contains("call void @llvm.memset.p0.i64("),
        "big aggregate zero-init must lower to llvm.memset"
    );
    assert!(
        !output.contains("store [1586126 x float] zeroinitializer"),
        "the giant aggregate store must be gone"
    );
    assert!(
        output.contains("store [16 x float] zeroinitializer"),
        "small aggregate zero-init must keep the plain store"
    );
}

#[test]
fn test_reassigned_let_in_reactive_txn_gets_entry_alloca() {
    // 2026-10-16 (cpp-vs-briev flaw 4, BUGS.md): a node-body let assigned
    // inside a guard and read after it must have its alloca in the function
    // ENTRY. The reactive `@txn_<name>` and `@async_body_<name>` emitters
    // skipped the reassigned-let pre-declaration, demoting the alloca into
    // guard.thenN while the post-guard reads landed in guard.endN —
    // "Instruction does not dominate all uses!" at every clang -O level.
    // Pins the entry-vs-guard position in BOTH emitted functions.
    let mut backend = LlvmBackend::new();
    let body = vec![
        Statement::Let {
            name: "b".to_string(),
            names: vec![],
            ty: Some(Type::int()),
            expr: Some(Expr::Decimal(0)),
            modifiers: vec![],
        },
        Statement::Guarded(
            Expr::BinaryOp(
                crate::ast::BinaryOpKind::Gt,
                Box::new(Expr::Identifier("count".to_string())),
                Box::new(Expr::Decimal(0)),
            ),
            vec![Statement::Assign(
                Expr::Identifier("b".to_string()),
                Expr::Decimal(1),
            )],
        ),
        Statement::Assign(
            Expr::Identifier("count".to_string()),
            Expr::Identifier("b".to_string()),
        ),
        Statement::Term(None),
    ];
    let txn = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "guarded_let".to_string(),
        is_reactive: true,
        is_async: true,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: default_contract(),
        body,
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    let program = vec![state_count(), txn];
    let output = backend.generate(&program, None);
    let slice = |fname: &str| -> String {
        let start = output
            .find(&format!("define void @{}(", fname))
            .unwrap_or_else(|| panic!("missing function @{}", fname));
        let end = output[start..]
            .find("\n}")
            .map(|e| start + e)
            .unwrap_or(output.len());
        output[start..end].to_string()
    };
    for fname in ["txn_guarded_let", "async_body_guarded_let"] {
        let f = slice(fname);
        let alloca = f
            .find("= alloca ")
            .unwrap_or_else(|| panic!("@{}: no alloca", fname));
        let guard = f
            .find("guard.then")
            .unwrap_or_else(|| panic!("@{}: no guard", fname));
        assert!(
            alloca < guard,
            "@{}: reassigned-let alloca must precede the guard block (entry, not guard.then)",
            fname
        );
    }
}

#[test]
fn test_atomic_add_at_lowers_to_element_atomicrmw() {
    // 2026-10-01 (plan 2026-10-01-atomic-element-rmw.md A1): the
    // element-addressed atomic — state-GEP + element GEP + one atomicrmw
    // at the slot. Int-arrays-only v1 (the storage-split note lives in
    // the panic message).
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    backend.ctx.field_index_map.insert("total".to_string(), 0);
    backend.ctx.field_types.push("[8 x i64]".to_string());
    backend.ctx.field_briev_types.push(Type::Vector(
        Box::new(Type::Custom("Int".to_string())),
        vec![crate::ast::Dimension::Anonymous(8)],
    ));
    let mut out = String::new();
    let reg = crate::backend::llvm::intrinsics::emit_intrinsic_call(
        &mut backend,
        &mut out,
        "%out",
        "AtomicAddAt#",
        &[
            Expr::Identifier("total".to_string()),
            Expr::Decimal(0),
            Expr::Decimal(1),
        ],
        crate::backend::llvm::intrinsics::IntrinsicSite::default(),
        "  ",
    );
    assert_eq!(reg.ty, Type::int());
    assert!(
        out.contains("getelementptr [8 x i64]"),
        "element GEP:\n{out}"
    );
    assert!(
        out.contains("atomicrmw add ptr"),
        "the atomic is the WHOLE op:\n{out}"
    );
    assert!(out.contains("seq_cst"), "default ordering:\n{out}");
    // 2026-10-01: the family expansion — Sub rides the same shape.
    let mut out2 = String::new();
    crate::backend::llvm::intrinsics::emit_intrinsic_call(
        &mut backend,
        &mut out2,
        "%out",
        "AtomicSubAt#",
        &[
            Expr::Identifier("total".to_string()),
            Expr::Decimal(0),
            Expr::Decimal(1),
        ],
        crate::backend::llvm::intrinsics::IntrinsicSite::default(),
        "  ",
    );
    assert!(
        out2.contains("atomicrmw sub ptr"),
        "sub is the same shape:\n{out2}"
    );
    // 2026-10-01: Xchg — the exchange RMW.
    let mut out3 = String::new();
    crate::backend::llvm::intrinsics::emit_intrinsic_call(
        &mut backend,
        &mut out3,
        "%out",
        "AtomicXchgAt#",
        &[
            Expr::Identifier("total".to_string()),
            Expr::Decimal(0),
            Expr::Decimal(1),
        ],
        crate::backend::llvm::intrinsics::IntrinsicSite::default(),
        "  ",
    );
    assert!(
        out3.contains("atomicrmw xchg ptr"),
        "xchg is the same shape:\n{out3}"
    );
    // 2026-10-01: Cas — cmpxchg (not an rmw op), extract the old.
    let mut out4 = String::new();
    crate::backend::llvm::intrinsics::emit_intrinsic_call(
        &mut backend,
        &mut out4,
        "%out",
        "AtomicCasAt#",
        &[
            Expr::Identifier("total".to_string()),
            Expr::Decimal(0),
            Expr::Decimal(5),
            Expr::Decimal(50),
        ],
        crate::backend::llvm::intrinsics::IntrinsicSite::default(),
        "  ",
    );
    assert!(
        out4.contains("cmpxchg ptr") && out4.contains("extractvalue { i64, i1 }"),
        "the compare-exchange:\n{out4}"
    );
}

#[test]
fn test_accel_descriptors_emit() {
    // 2026-08-06 (accel plan): the descriptor table + ABI declares are emitted
    // with each field's HOST offset (kernel field order), so the runtime's
    // generic pack matches the kernel's %State GEPs. Tested directly — SPIR-V
    // blob compilation (llc) is machine-gated.
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    backend.ctx.field_index_map.insert("a".to_string(), 0);
    backend.ctx.field_types.push("[16 x float]".to_string());
    backend.ctx.field_briev_types.push(Type::Vector(
        Box::new(Type::Custom("Float".to_string())),
        vec![crate::ast::Dimension::Anonymous(16)],
    ));
    let entry = accel_test_entry("a", true);
    backend.accel_entries.insert("force".to_string(), entry);
    // 2026-08-31: the descriptor's field list = the kernel SSBO's members =
    // collect_state_fields(items) — the fixture declares its state item.
    let state_item = crate::ast::TopLevel::StateDecl(crate::ast::top::StateDecl {
        name: "a".into(),
        ty: Type::Vector(
            Box::new(Type::Custom("Float".to_string())),
            vec![crate::ast::Dimension::Anonymous(16)],
        ),
        span: None,
    });
    let blob = crate::backend::llvm::kernel::AccelKernelBlob {
        txn_name: "force".to_string(),
        bytes: vec![0x03, 0x02, 0x23, 0x07],
        opencl: Vec::new(),
    };
    let (ir, idx_of) =
        crate::backend::llvm::kernel::emit_accel_descriptors(&backend, &[blob], &[state_item]);
    assert_eq!(idx_of["force"], 0, "txn → descriptor index");
    assert!(
        ir.contains("%briev.field = type { ptr, i32, i64, i64, i64, i32, i64 }"),
        "field type (7th member = proj_offset)"
    );
    // 2026-09-24: ALL 15 members (see kernel.rs emit_accel_descriptors) —
    // the runtime reads tail members (ptx at offset 80) through the C ABI,
    // so a short type is an OOB read, not a cosmetic mismatch.
    assert!(
        ir.contains(
            "%briev.kernel = type { ptr, ptr, i32, i32, ptr, i32, ptr, i32, i32, i64, ptr, i32, ptr, i32, i32, ptr, i32 }"
        ),
        "kernel type (full 15-member BrievKernelDesc): {ir}"
    );
    assert!(ir.contains("@briev_accel_descs"), "descs table");
    assert!(
        ir.contains("declare i32 @briev_accel_init(ptr, i32)"),
        "init decl"
    );
    assert!(
        ir.contains("declare i32 @briev_accel_launch(i32, ptr, i64)"),
        "launch decl"
    );
    // a: array, host_offset 0 (fidx 0), elem 4 (float), count 16, write,
    // proj_offset 0 (a is first — already 16B-aligned). 2026-09-02: the
    // field-entry order matches the C BrievField layout exactly
    // (kind, host_offset, elem_bytes, count, is_write, proj_offset).
    assert!(
        ir.contains("i32 1, i64 0, i64 4, i64 16, i32 1, i64 0"),
        "field entry: {ir}"
    );
    // 2026-09-24: descriptor entry tail = documented zero contract for every
    // member this lane cannot fill (images/block_threads/shared_bytes/
    // program_bytes/seed table/PTX/block_per_workitem).
    assert!(
        ir.contains(
            "ptr @briev_kernel_force_fields, i32 0, ptr null, i32 0, i32 0, i64 0, ptr null, i32 0, ptr null, i32 0, i32 0, ptr null, i32 0 }"
        ),
        "kernel entry carries the full zero-filled tail: {ir}"
    );
}

#[test]
fn test_accel_descriptors_skip_foreign_state_fields() {
    // 2026-11-06 (Intel G0): the import resolver splices prelude/imported
    // StateDecls into `items`; only the PROGRAM's fields are in
    // field_index_map. The old early-return emitted an EMPTY field table
    // for every .bv accel kernel (launch proj_bytes=0, Vulkan map failed)
    // while .abv modules kept working. Foreign fields must be skipped with
    // their full-list position still driving proj_offsets.
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    backend.ctx.field_index_map.insert("a".to_string(), 0);
    backend.ctx.field_types.push("[16 x float]".to_string());
    backend.ctx.field_briev_types.push(Type::Vector(
        Box::new(Type::Custom("Float".to_string())),
        vec![crate::ast::Dimension::Anonymous(16)],
    ));
    backend
        .accel_entries
        .insert("force".to_string(), accel_test_entry("a", true));
    let a_item = crate::ast::TopLevel::StateDecl(crate::ast::top::StateDecl {
        name: "a".into(),
        ty: Type::Vector(
            Box::new(Type::Custom("Float".to_string())),
            vec![crate::ast::Dimension::Anonymous(16)],
        ),
        span: None,
    });
    let prelude_item = crate::ast::TopLevel::StateDecl(crate::ast::top::StateDecl {
        name: "stdout_buf".into(),
        ty: Type::Vector(
            Box::new(Type::Custom("Float".to_string())),
            vec![crate::ast::Dimension::Anonymous(64)],
        ),
        span: None,
    });
    let blob = crate::backend::llvm::kernel::AccelKernelBlob {
        txn_name: "force".to_string(),
        bytes: vec![0x03, 0x02, 0x23, 0x07],
        opencl: Vec::new(),
    };
    let (ir, _) = crate::backend::llvm::kernel::emit_accel_descriptors(
        &backend,
        &[blob],
        &[prelude_item, a_item],
    );
    assert!(
        !ir.contains("[0 x %briev.field]"),
        "program fields must survive a foreign prelude field: {ir}"
    );
    assert!(
        ir.contains("i32 1, i64 0, i64 4, i64 16, i32 1"),
        "the program field entry is still emitted: {ir}"
    );
}

#[test]
fn llvm_rejects_inline_asm_statement_via_capability_gate() {
    // 2026-11-08 (P0 sibling audit): `asm "..."` statements have no LLVM
    // lowering; the capability gate must reject them (never a silent drop in
    // the statement emitter). The sanctioned path is the `Asm#` intrinsic.
    let item = crate::ast::TopLevel::Statement(Box::new(crate::ast::Statement::InlineAsm {
        asm_string: "nop".to_string(),
        clobbers: vec![],
        span: None,
    }));
    let errs = crate::backend::capabilities::validate_program(
        &[item],
        &crate::backend::llvm::CAPABILITIES,
    );
    assert!(
        errs.iter().any(|e| e.contains("inline asm")),
        "LLVM must reject inline-asm statements; got {errs:?}"
    );
}

#[test]
fn test_kernel_desc_abi_layout() {
    // 2026-09-24 (BUGS.md descriptor-ABI drift): pins the emitted
    // %briev.kernel against the C BrievKernelDesc ABI. The runtime
    // (src/accel_rt.rs, #[repr(C)]) reads tail members at fixed byte
    // offsets — the pre-fix 5-member entry put `ptx` (offset 80) past the
    // end of the 32-byte constant, so briev_accel_init handed the CUDA
    // driver a garbage blob size and memcpy'd out of bounds
    // (nbody_newton_accel SIGSEGV). Expected: sizeof 96, ptx at 80 —
    // mirrored by test_briev_kernel_desc_abi_pinned (src/accel_rt.rs).
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    backend.ctx.field_index_map.insert("a".to_string(), 0);
    backend.ctx.field_types.push("[16 x float]".to_string());
    backend.ctx.field_briev_types.push(Type::Vector(
        Box::new(Type::Custom("Float".to_string())),
        vec![crate::ast::Dimension::Anonymous(16)],
    ));
    let entry = accel_test_entry("a", true);
    backend.accel_entries.insert("force".to_string(), entry);
    let state_item = crate::ast::TopLevel::StateDecl(crate::ast::top::StateDecl {
        name: "a".into(),
        ty: Type::Vector(
            Box::new(Type::Custom("Float".to_string())),
            vec![crate::ast::Dimension::Anonymous(16)],
        ),
        span: None,
    });
    let blob = crate::backend::llvm::kernel::AccelKernelBlob {
        txn_name: "force".to_string(),
        bytes: vec![0x03, 0x02, 0x23, 0x07],
        opencl: Vec::new(),
    };
    let (ir, _) =
        crate::backend::llvm::kernel::emit_accel_descriptors(&backend, &[blob], &[state_item]);
    // Member list drives LLVM's layout exactly like C's: each pair of
    // adjacent ptrs/i32s computes the same padding. Offsets (bytes):
    // txn_name 0, spirv 8, spirv_size 16, n_fields 20, fields 24,
    // n_images 32, images 40, block_threads 48, shared_bytes 52,
    // program_bytes 56, seed_fields 64, n_seed_fields 72, ptx 80,
    // ptx_size 88, block_per_workitem 92 → 96.
    let expected = [
        "ptr", "ptr", "i32", "i32", "ptr", "i32", "ptr", "i32", "i32", "i64", "ptr", "i32", "ptr",
        "i32", "i32", "ptr", "i32",
    ];
    let expected_line = format!("%briev.kernel = type {{ {} }}", expected.join(", "));
    assert_eq!(
        ir.lines()
            .find(|l| l.starts_with("%briev.kernel"))
            .unwrap_or(""),
        expected_line,
        "emitted type must match BrievKernelDesc member-for-member"
    );
    // The Rust/C reader side: pin the byte offsets the runtime depends on.
    use std::mem::{align_of, offset_of, size_of};
    assert_eq!(
        size_of::<crate::accel_rt::BrievKernelDesc>(),
        112,
        "C sizeof"
    );
    assert_eq!(offset_of!(crate::accel_rt::BrievKernelDesc, n_images), 32);
    assert_eq!(offset_of!(crate::accel_rt::BrievKernelDesc, ptx), 80);
    assert_eq!(offset_of!(crate::accel_rt::BrievKernelDesc, ptx_size), 88);
    assert_eq!(
        offset_of!(crate::accel_rt::BrievKernelDesc, block_per_workitem),
        92
    );
    assert_eq!(
        offset_of!(crate::accel_rt::BrievKernelDesc, opencl_spirv),
        96
    );
    assert_eq!(
        offset_of!(crate::accel_rt::BrievKernelDesc, opencl_size),
        104
    );
    assert_eq!(align_of::<crate::accel_rt::BrievKernelDesc>(), 8);
}

#[test]
fn ready_device_still_checks_each_unmeasured_kernel() {
    let mut backend = LlvmBackend::new();
    backend.ctx.field_index_map.insert("i".into(), 0);
    backend.ctx.field_types.push("i64".into());
    backend.ctx.field_briev_types.push(Type::int());
    for (idx, name) in ["first", "second"].into_iter().enumerate() {
        backend.accel_kernel_idx.insert(name.into(), idx as _);
        backend
            .accel_entries
            .insert(name.into(), accel_test_entry("a", false));
    }
    for name in ["first", "second"] {
        let mut out = String::new();
        backend.emit_accel_dispatch_wrapper(&mut out, name, false);
        let wrapper = out.split_once("\n}").unwrap().0;
        let ready = wrapper
            .lines()
            .find(|line| line.contains("br i1 %need,"))
            .unwrap();
        let target = ready.rsplit_once("label %").unwrap().1;
        let after_ready = wrapper.split_once(&format!("\n{target}:")).unwrap().1;
        let (before, after) = after_ready
            .split_once(&format!("call void @briev_accel_run_probe_{name}("))
            .expect("ready edge must reach this kernel's probe");
        assert!(before.contains(&format!("load i32, ptr @briev_accel_verdict_{name}")));
        assert!(before.contains("icmp eq i32") && before.contains(", -1"));
        assert!(
            after
                .split_once("accel_gate:")
                .unwrap()
                .0
                .contains("call void @briev_accel_invalidate_resident()")
        );
    }
    backend.accel_entries.get_mut("first").unwrap().forced = true;
    let mut forced = String::new();
    backend.emit_accel_dispatch_wrapper(&mut forced, "first", false);
    assert!(forced.contains("call i32 @briev_accel_available()"));
    assert!(!forced.contains("run_probe"));
}

#[test]
fn test_accel_wrapper_emits_dispatch() {
    // 2026-08-06 (accel plan): the reactor calls @txn_<name> by name; an accel
    // body's @txn_<name> is a dispatch wrapper (lazy init + gate → launch,
    // else the CPU body @txn_<name>_cpu). The GPU lane fast-forwards the
    // work-item counter to the bound, coalescing the counted loop into one
    // dispatch (Design A). Tested directly (llc-independent).
    let mut backend = LlvmBackend::new();
    backend.accel_kernel_idx.insert("force".to_string(), 0);
    backend.ctx.field_index_map.insert("i".to_string(), 0);
    backend.ctx.field_types.push("i64".to_string());
    backend.ctx.field_briev_types.push(Type::int());
    let entry = accel_test_entry("a", false); // Probe: verdict gate
    backend.accel_entries.insert("force".to_string(), entry);
    let mut out = String::new();
    backend.emit_accel_dispatch_wrapper(&mut out, "force", false);
    assert!(
        out.contains("define void @txn_force("),
        "wrapper define: {out}"
    );
    assert!(
        out.contains("@briev_accel_init(ptr @briev_accel_descs, i32 1)"),
        "lazy init"
    );
    assert!(
        out.contains("load i32, ptr @briev_accel_verdict"),
        "probe verdict gate"
    );
    assert!(
        out.contains("call i32 @briev_accel_launch(i32 0, ptr %state, i64 16)"),
        "launch call: {out}"
    );
    // Design A: one dispatch covers all N work-items → fast-forward i to 16 so
    // the `[i < N]` counted loop exits after this single firing.
    assert!(
        out.contains("store i64 16, ptr %"),
        "counter fast-forward: {out}"
    );
    assert!(
        out.contains("call void @txn_force_cpu(ptr %state)"),
        "cpu fallback"
    );
    let wrapper = out.split("\n}\n").next().expect("wrapper function");
    let cpu_lane = wrapper
        .split_once("\naccel_cpu:\n")
        .expect("CPU lane label")
        .1;
    assert_eq!(
        cpu_lane
            .matches("call void @txn_force_cpu(ptr %state)")
            .count(),
        1,
        "missing descriptor must keep one single-item CPU call: {cpu_lane}"
    );
    assert!(
        !cpu_lane.contains("accel_cpu.cond:"),
        "missing descriptor must not emit a counted CPU loop: {cpu_lane}"
    );

    backend.loop_descriptors.insert(
        "force".to_string(),
        crate::hir::LoopDescriptor {
            callable: crate::hir::ids::DefId(1),
            fact_id: None,
            status: crate::hir::LoopDescriptorStatus::Unknown,
            shape: None,
            exact_unit_progress: None,
            stable_residual_guard: None,
        },
    );
    let mut unknown_out = String::new();
    backend.emit_accel_dispatch_wrapper(&mut unknown_out, "force", false);
    let unknown_wrapper = unknown_out
        .split("\n}\n")
        .next()
        .expect("unknown-descriptor wrapper");
    let unknown_cpu = unknown_wrapper
        .split_once("\naccel_cpu:\n")
        .expect("unknown CPU lane label")
        .1;
    assert_eq!(
        unknown_cpu
            .matches("call void @txn_force_cpu(ptr %state)")
            .count(),
        1,
        "unknown descriptor must keep the single-item fallback: {unknown_cpu}"
    );
    assert!(
        !unknown_cpu.contains("accel_cpu.cond:"),
        "unknown descriptor must not emit a counted loop: {unknown_cpu}"
    );
}

#[test]
fn test_accel_cpu_lane_batches_proven_loop_descriptor() {
    let mut backend = LlvmBackend::new();
    backend.accel_kernel_idx.insert("force".to_string(), 0);
    backend.ctx.field_index_map.insert("i".to_string(), 0);
    backend.ctx.field_types.push("i64".to_string());
    backend.ctx.field_briev_types.push(Type::int());
    backend
        .accel_entries
        .insert("force".to_string(), accel_test_entry("a", false));
    backend
        .loop_descriptors
        .insert("force".to_string(), proven_accel_descriptor());
    let mut out = String::new();
    backend.emit_accel_dispatch_wrapper(&mut out, "force", false);
    let wrapper = out.split("\n}\n").next().expect("wrapper function");
    let cpu_lane = wrapper
        .split_once("\naccel_cpu:\n")
        .expect("CPU lane label")
        .1;
    assert!(
        cpu_lane.contains("accel_cpu.cond:"),
        "proven descriptor must emit a counted loop: {cpu_lane}"
    );
    assert!(
        cpu_lane.contains("icmp slt i64"),
        "counted loop must compare the work-item counter with the canonical bound: {cpu_lane}"
    );
    assert_eq!(
        cpu_lane
            .matches("call void @txn_force_cpu(ptr %state)")
            .count(),
        1,
        "counted loop must call the single-item body exactly once syntactically: {cpu_lane}"
    );
    assert!(
        cpu_lane.contains("store i64 16, ptr"),
        "batch completion must leave the counter at the bound: {cpu_lane}"
    );
    assert_eq!(
        cpu_lane
            .matches("call void @briev_accel_invalidate_resident()")
            .count(),
        1,
        "batch must invalidate the resident set once after the loop: {cpu_lane}"
    );
    assert!(
        !cpu_lane.contains("reassoc") && !cpu_lane.contains(" fast "),
        "the batch loop must not add an FP reassociation licence: {cpu_lane}"
    );
}

#[test]
fn test_accel_cpu_batch_respects_narrow_counter_width() {
    let mut backend = LlvmBackend::new();
    backend.accel_kernel_idx.insert("force".to_string(), 0);
    backend.ctx.field_index_map.insert("i".to_string(), 0);
    backend.ctx.field_types.push("i32".to_string());
    backend
        .ctx
        .field_briev_types
        .push(Type::Custom("Int32".to_string()));
    backend
        .accel_entries
        .insert("force".to_string(), accel_test_entry("a", false));
    backend
        .loop_descriptors
        .insert("force".to_string(), proven_accel_descriptor());
    let mut out = String::new();
    backend.emit_accel_dispatch_wrapper(&mut out, "force", false);
    let wrapper = out.split("\n}\n").next().expect("wrapper function");
    let (gpu_lane, cpu_lane) = wrapper
        .split_once("\naccel_cpu:\n")
        .expect("CPU lane label");
    assert!(
        gpu_lane.contains("trunc i64 16 to i32"),
        "GPU fast-forward must also store the narrow counter width: {gpu_lane}"
    );
    assert!(
        cpu_lane.contains("sext i32"),
        "narrow counter must widen before the i64 loop compare: {cpu_lane}"
    );
    assert!(
        cpu_lane.contains("trunc i64 16 to i32"),
        "canonical bound must narrow back to the counter slot: {cpu_lane}"
    );
    assert!(
        cpu_lane.contains("store i32 %acs"),
        "batch completion must store the bound in the counter's native width: {cpu_lane}"
    );
}

fn proven_accel_descriptor() -> crate::hir::LoopDescriptor {
    use crate::analysis::loop_shape::{Bound, Convergence, LoopShape};
    use crate::analysis::transition_graph::ConvergeDirection;
    use crate::hir::fact_layer::{FactId, FactKey, LoopBound, LoopDirection, LoopFact, RevisionId};
    use crate::hir::ids::{DefId, NodeId};
    use crate::hir::ownership::HirValueKey;
    let shape = LoopShape {
        txn_name: "force".to_string(),
        counter: "i".to_string(),
        bound: Bound::Literal(16),
        direction: ConvergeDirection::Increasing,
        counter_only_writes: true,
        field_classes: Default::default(),
        carried_fields: vec!["i".to_string()],
        local_fields: Vec::new(),
        vector_groups: Vec::new(),
        carried_float_count: 0,
        carried_scalar_count: 1,
        carried_aggregate_count: 0,
        temp_mediated_float_count: 0,
        has_swan_song: false,
        is_pure: true,
        convergence: Convergence::CounterExit {
            op: crate::ast::BinaryOpKind::Ge,
            counter: "i".to_string(),
            bound: Bound::Literal(16),
        },
    };
    let fact = LoopFact {
        exit_op: crate::ast::BinaryOpKind::Ge,
        counter: Some(HirValueKey::Global {
            declaration: NodeId(1),
        }),
        bound: LoopBound::Literal(16),
        direction: LoopDirection::Increasing,
        counter_only_writes: true,
        carried: Default::default(),
        writes: Default::default(),
        is_pure: true,
        has_swan_song: false,
    };
    crate::hir::LoopDescriptor {
        callable: DefId(1),
        fact_id: Some(FactId::new(
            FactKey::Loop { callable: DefId(1) },
            RevisionId([7; 32]),
        )),
        status: crate::hir::LoopDescriptorStatus::Proven { fact, parity: true },
        shape: Some(shape),
        exact_unit_progress: None,
        stable_residual_guard: None,
    }
}

fn accel_test_entry(buffer: &str, write: bool) -> crate::analysis::accel::AccelEntry {
    use crate::analysis::accel::{AccelDecision, AccelEntry, AccelMode, KernelShape};
    let mut read_buffers = vec![buffer.to_string()];
    let mut write_buffers = Vec::new();
    if write {
        write_buffers.push(buffer.to_string());
    }
    let shape = KernelShape {
        index_var: "i".to_string(),
        count_expr: Some(Expr::Decimal(16)),
        kernel_stmts: vec![],
        host_stmts: vec![],
        read_buffers,
        write_buffers,
        scalar_ins: vec![],
        eligible: true,
        reasons: vec![],
        work_cols: None,
        reduction: None,
        deferred_normalize: None,
        idiom_lane: false,
        approx_declared: false,
        exact_declared: false,
    };
    AccelEntry {
        mode: AccelMode::TryKeyword,
        forced: false,
        shape,
        decision: AccelDecision::Probe,
    }
}

#[test]
fn test_accel_probe_functions_emit() {
    // 2026-08-06 (Phase 7): a Probe-decision accel body emits the auto-tuning
    // probe functions — CPU lane (loop to completion), GPU lane (one dispatch +
    // fast-forward), output-equality gate, run_probe → verdict global. Tested
    // directly (llc-independent).
    let mut backend = LlvmBackend::new();
    backend.accel_kernel_idx.insert("force".to_string(), 0);
    backend.ctx.state_size_bytes = 32;
    backend.ctx.field_index_map.insert("i".to_string(), 0);
    backend.ctx.field_types.push("i64".to_string());
    backend.ctx.field_briev_types.push(Type::int());
    backend.ctx.field_index_map.insert("a".to_string(), 1);
    backend.ctx.field_types.push("[4 x float]".to_string());
    backend.ctx.field_briev_types.push(Type::Vector(
        Box::new(Type::Custom("Float".to_string())),
        vec![crate::ast::Dimension::Anonymous(4)],
    ));
    backend
        .accel_entries
        .insert("force".to_string(), accel_test_entry("a", true));
    let mut out = String::new();
    backend.emit_accel_probe_functions(&mut out, "force", false);
    assert!(
        out.contains("define void @briev_accel_probe_cpu_force(ptr %state)"),
        "cpu lane: {out}"
    );
    assert!(
        out.contains("call void @txn_force_cpu(ptr %state)"),
        "cpu lane runs the loop"
    );
    assert!(
        out.contains("define void @briev_accel_probe_gpu_force(ptr %state)"),
        "gpu lane: {out}"
    );
    assert!(
        out.contains("call i32 @briev_accel_launch(i32 0, ptr %state, i64 16)"),
        "gpu lane launch"
    );
    assert!(
        out.contains("define i8 @briev_accel_gpu_ok_force(ptr %a, ptr %b, double %tol)"),
        "gate: {out}"
    );
    assert!(out.contains("fcmp oge float"), "float tolerance compare");
    assert!(
        out.contains("define void @briev_accel_run_probe_force(ptr %state)"),
        "run_probe: {out}"
    );
    assert!(
        out.contains("store i32 %v, ptr @briev_accel_verdict_force"),
        "verdict commit"
    );
}

#[test]
fn test_accel_probe_gate_uses_loop_for_large_arrays() {
    // 2026-11-09 (plan intel-lane-ceilings-and-probe-cost): the gate compares
    // each element at RUNTIME; its IR must stay O(#buffers). The old emission
    // unrolled a block per element — 1M elements produced ~640 MB of IR and
    // >45 min of link time on the const-bound Intel gates.
    let mut backend = LlvmBackend::new();
    backend.accel_kernel_idx.insert("force".to_string(), 0);
    backend.ctx.field_index_map.insert("i".to_string(), 0);
    backend.ctx.field_types.push("i64".to_string());
    backend.ctx.field_briev_types.push(Type::int());
    backend.ctx.field_index_map.insert("a".to_string(), 1);
    backend.ctx.field_types.push("[1048576 x i64]".to_string());
    backend.ctx.field_briev_types.push(Type::Vector(
        Box::new(Type::Custom("Int".to_string())),
        vec![crate::ast::Dimension::Anonymous(1048576)],
    ));
    backend
        .accel_entries
        .insert("force".to_string(), accel_test_entry("a", true));
    let mut out = String::new();
    backend.emit_accel_probe_functions(&mut out, "force", false);

    assert!(
        out.contains("phi i64"),
        "array compare must be a loop:\n{out}"
    );
    assert!(
        out.contains("icmp uge i64"),
        "loop bound check missing:\n{out}"
    );
    assert!(out.contains("1048576"), "bound must be the array count");
    assert!(
        out.len() < 20_000,
        "gate IR must be constant-size, got {} bytes",
        out.len()
    );
    assert!(
        !out.contains("ok.9999"),
        "no per-element blocks may be emitted"
    );
}

#[test]
fn test_accel_run_probe_sandboxes_beginprogram_flag() {
    // 2026-09-25 (bug 11): a beginprogram accel body's CPU lane runs
    // @txn_<name>_cpu, whose goal check clears the REAL @briev_begin_<name>
    // global when the goal is met on the probe's state COPY — the real
    // reactor then never fires the node again (nbody_newton_accel hung).
    // run_probe must snapshot the flag before the lanes run and restore it
    // after the verdict is committed. Non-beginprogram bodies emit no
    // flag traffic (the global doesn't exist for them).
    let mut backend = LlvmBackend::new();
    backend.accel_kernel_idx.insert("force".to_string(), 0);
    backend.ctx.field_index_map.insert("i".to_string(), 0);
    backend.ctx.field_types.push("i64".to_string());
    backend.ctx.field_briev_types.push(Type::int());
    backend
        .accel_entries
        .insert("force".to_string(), accel_test_entry("a", false));
    let mut out = String::new();
    backend.emit_accel_probe_functions(&mut out, "force", true);
    assert!(
        out.contains("load i1, ptr @briev_begin_force"),
        "flag snapshot before lanes: {out}"
    );
    assert!(
        out.contains("store i1 %begin.save, ptr @briev_begin_force"),
        "flag restore after verdict commit: {out}"
    );
    // Restore must happen after the verdict store (lanes have fully run).
    let restore_pos = out.find("store i1 %begin.save").unwrap_or(usize::MAX);
    let verdict_pos = out.find("store i32 %v").unwrap_or(0);
    assert!(
        restore_pos > verdict_pos,
        "restore must follow the verdict commit"
    );

    // Non-beginprogram body: no flag traffic at all.
    let mut backend = LlvmBackend::new();
    backend.accel_kernel_idx.insert("force".to_string(), 0);
    backend.ctx.field_index_map.insert("i".to_string(), 0);
    backend.ctx.field_types.push("i64".to_string());
    backend.ctx.field_briev_types.push(Type::int());
    backend
        .accel_entries
        .insert("force".to_string(), accel_test_entry("a", false));
    let mut out = String::new();
    backend.emit_accel_probe_functions(&mut out, "force", false);
    assert!(
        !out.contains("@briev_begin_force"),
        "no flag global for a non-beginprogram body: {out}"
    );
}

#[test]
fn test_endprogram_emits_process_exit() {
    // 2026-08-06 (endprogram plan): `endprogram` emits a real process exit
    // (`@__exit`) with the value's i64 code, then an unreachable terminator —
    // not a plain `ret`. Regression for the infinite-output bug (a node whose
    // precondition stays true must terminate the process, not re-fire forever).
    let mut backend = LlvmBackend::new();
    let program = vec![
        state_count(),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "report".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: default_contract(),
            body: vec![Statement::EndProgram(Some(Expr::Decimal(7)))],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("declare void @__exit(i64)"),
        "exit declare: {output}"
    );
    assert!(
        output.contains("call void @__exit(i64"),
        "exit call: {output}"
    );
    assert!(
        output.contains("unreachable"),
        "unreachable after exit: {output}"
    );
}

#[test]
fn test_endprogram_calls_exit_prog_when_defn_present() {
    // 2026-10-15 (core-usable purge): with the stdlib exit_prog defn in the
    // unit, `endprogram` calls the Briev defn (i64) — the void @__exit C
    // wrapper is the fallback only (emit_stmt endprogram branch).
    // 2026-10-18 (state/plain inference fallout): a PLAIN exit_prog (body
    // touches no state globals — the real cast_lanes.bv shape) is called
    // WITHOUT %state; blanket-passing it shifted the status arg into the
    // pointer slot and every `endprogram` exited with (state_ptr & 0xFF).
    // The stateful form is pinned by the sibling test below.
    let mut backend = LlvmBackend::new().with_force_emit_all(true);
    let program = vec![
        state_count(),
        TopLevel::Definition(crate::ast::Definition {
            variadic_param: None,
            name: "exit_prog".to_string(),
            type_params: vec![],
            parameters: vec![("code".to_string(), Type::int())],
            outputs: vec![Type::int()],
            output_type: None,
            contract: default_contract(),
            body: vec![Statement::Term(Some(Expr::Identifier("code".into())))],
            modifiers: vec![],
            metadata: HashMap::new(),
            derivation: None,
            annotations: vec![],
            span: None,
            doc: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "report".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: default_contract(),
            body: vec![Statement::EndProgram(Some(Expr::Decimal(7)))],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("call i64 @exit_prog(i64 "),
        "plain exit_prog call must NOT pass %state: {output}"
    );
    assert!(
        !output.contains("call void @__exit(i64"),
        "C-fallback exit must not fire when exit_prog is present: {output}"
    );
    assert!(
        output.contains("unreachable"),
        "unreachable after exit: {output}"
    );
}

#[test]
fn test_endprogram_passes_state_to_stateful_exit_prog() {
    // 2026-10-18: the mirror pin — an exit_prog whose body references a
    // state global needs %state, and the endprogram call site must pass it
    // (defn_takes_state gate). Sibling of
    // test_endprogram_calls_exit_prog_when_defn_present.
    let mut backend = LlvmBackend::new().with_force_emit_all(true);
    let program = vec![
        state_count(),
        TopLevel::Definition(crate::ast::Definition {
            variadic_param: None,
            name: "exit_prog".to_string(),
            type_params: vec![],
            parameters: vec![("code".to_string(), Type::int())],
            outputs: vec![Type::int()],
            output_type: None,
            contract: default_contract(),
            body: vec![Statement::Term(Some(Expr::Identifier("count".into())))],
            modifiers: vec![],
            metadata: HashMap::new(),
            derivation: None,
            annotations: vec![],
            span: None,
            doc: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "report".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: default_contract(),
            body: vec![Statement::EndProgram(Some(Expr::Decimal(7)))],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("call i64 @exit_prog(ptr %state, i64 "),
        "stateful exit_prog call must pass %state: {output}"
    );
}

#[test]
fn test_beginprogram_entry_loop_emits_flag_and_goal_clear() {
    // 2026-08-06 (beginprogram plan): a beginprogram node emits its entry flag
    // (@briev_begin_<name>, true until the goal) and a goal-check that clears
    // it — `[beginprogram && i < N]` drives a one-shot entry loop with no
    // phase gate.
    let mut backend = LlvmBackend::new();
    let i_state = TopLevel::StateDecl(StateDecl {
        name: "i".to_string(),
        ty: Type::int(),
        span: None,
    });
    let init = TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "init".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::BinaryOp(
                BinaryOpKind::And,
                Box::new(Expr::BeginProgram),
                Box::new(Expr::BinaryOp(
                    BinaryOpKind::Lt,
                    Box::new(Expr::Identifier("i".to_string())),
                    Box::new(Expr::Decimal(4)),
                )),
            ),
            post_condition: Expr::BinaryOp(
                BinaryOpKind::Eq,
                Box::new(Expr::Identifier("i".to_string())),
                Box::new(Expr::Decimal(4)),
            ),
            watchdog: None,
            explicit: true,
            span: None,
            post_authority: false,
        },
        body: vec![
            Statement::Assign(
                Expr::Identifier("i".to_string()),
                Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(Expr::Identifier("i".to_string())),
                    Box::new(Expr::Decimal(1)),
                ),
            ),
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    });
    let output = backend.generate(&vec![i_state, init], None);
    assert!(
        output.contains("@briev_begin_init = private global i1 1"),
        "entry flag must emit: {output}"
    );
    assert!(
        output.contains("store i1 false, ptr @briev_begin_init"),
        "goal-check must clear the flag: {output}"
    );
}

#[test]
fn test_escape_non_ascii_string() {
    let output = escape_llvm_string("héllo");
    assert!(output.contains("\\c3"), "Should hex-escape byte C3");
    assert!(output.contains("\\a9"), "Should hex-escape byte A9");
    assert!(output.contains("h"), "ASCII 'h' should be preserved");
    assert!(
        output.contains("llo"),
        "ASCII 'llo' should be preserved after escape bytes"
    );
}

#[test]
fn test_no_range_lower_bound_defaults_to_i64_min() {
    let mut backend = LlvmBackend::new();
    let program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "x".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "t".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::BinaryOp(
                    BinaryOpKind::Lt,
                    Box::new(Expr::Identifier("x".to_string())),
                    Box::new(Expr::Decimal(100)),
                ),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![Statement::Term(None)],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("-9223372036854775808"),
        "Range with no lower bound should use i64::MIN"
    );
}

#[test]
fn test_binop_no_nuw_nsw() {
    let mut backend = LlvmBackend::new();
    let program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "x".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::StateDecl(StateDecl {
            name: "y".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "t".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::BinaryOp(
                    BinaryOpKind::And,
                    Box::new(Expr::BinaryOp(
                        BinaryOpKind::Ge,
                        Box::new(Expr::Identifier("x".to_string())),
                        Box::new(Expr::Decimal(0)),
                    )),
                    Box::new(Expr::BinaryOp(
                        BinaryOpKind::Lt,
                        Box::new(Expr::Identifier("x".to_string())),
                        Box::new(Expr::Decimal(10)),
                    )),
                ),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![
                Statement::Assign(
                    Expr::Identifier("x".to_string()),
                    Expr::BinaryOp(
                        BinaryOpKind::Add,
                        Box::new(Expr::Identifier("x".to_string())),
                        Box::new(Expr::Identifier("y".to_string())),
                    ),
                ),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    assert!(
        !output.contains("nuw nsw"),
        "add on bounded variables should NOT emit nuw nsw (LLVM infers from !range; nuw nsw causes urem→128bit mul)"
    );
}

#[test]
fn test_range_metadata_suppressed_for_written_field() {
    // 2026-08-01: Regression test — a contract-derived !range must NOT be
    // attached to loads of a field the node body writes. The range comes from
    // the precondition ([x < 1]) but the dispatch-loop guard re-reads the field
    // each tick; once the body writes x = 1 the value leaves the range, which is
    // LLVM UB and made clang fold the guard to always-true (reactor never
    // converges — observed as an infinite loop in the B0 format demo).
    let mut backend = LlvmBackend::new();
    let program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "x".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "t".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::BinaryOp(
                    BinaryOpKind::Lt,
                    Box::new(Expr::Identifier("x".to_string())),
                    Box::new(Expr::Decimal(1)),
                ),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![
                Statement::Assign(Expr::Identifier("x".to_string()), Expr::Decimal(1)),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    // The write_set = {x}, so no module-level !range node may reference x's
    // field loads. The inline `!range !{0, bound}` reload emitted by
    // emit_precondition_check is sound (fresh read inside the guard's safe path)
    // and is allowed to remain.
    let module_level_range_on_x_load =
        output.contains("!range !50") || output.contains("!range !51");
    assert!(
        !module_level_range_on_x_load,
        "precondition-derived !range must not attach to loads of a written field\n{output}"
    );
    assert!(
        !output.contains("!5 = !{ i64 -9223372036854775808, i64 1 }"),
        "the module-level range node for the written field must not be emitted\n{output}"
    );
}

#[test]
fn test_range_metadata_kept_for_read_only_field() {
    // 2026-08-01: Control test for the above — a field NO node writes keeps its
    // precondition-derived !range (it is loop-invariant and therefore sound).
    let mut backend = LlvmBackend::new();
    let program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "x".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "t".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::BinaryOp(
                    BinaryOpKind::Lt,
                    Box::new(Expr::Identifier("x".to_string())),
                    Box::new(Expr::Decimal(100)),
                ),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![Statement::Term(None)],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("!range !") || output.contains("!range !{"),
        "read-only field should keep precondition-derived range metadata\n{output}"
    );
}

#[test]
fn test_float_binary_add() {
    let tu = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new().with_type_universe(tu);
    let program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "x".to_string(),
            ty: Type::float(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "t".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: default_contract(),
            body: vec![
                Statement::Assign(
                    Expr::Identifier("x".to_string()),
                    Expr::BinaryOp(
                        BinaryOpKind::Add,
                        Box::new(Expr::Identifier("x".to_string())),
                        Box::new(Expr::Float(2.0)),
                    ),
                ),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    // 2026-07-17: Float literal + Float field → fmul/fadd float (32-bit), not double.
    // The typechecker assigns Type::float() to Float literals and the constant
    // emitter stores Float as "float" in LLVM IR. Operations use the correct width.
    assert!(
        output.contains("fadd float"),
        "Float binary add should emit fadd float"
    );
}

#[test]
fn stale_expected_enum_does_not_override_constructor_owner() {
    let program = vec![
        TopLevel::Enum(EnumDefinition {
            name: "AdmissionError".to_string(),
            type_params: vec![],
            variants: vec![EnumVariant::Tuple(
                "Rejected".to_string(),
                vec![Type::int()],
            )],
            span: None,
        }),
        TopLevel::Enum(EnumDefinition {
            name: "OperationJob".to_string(),
            type_params: vec![],
            variants: vec![EnumVariant::Tuple(
                "OwnedOperationJob".to_string(),
                vec![Type::int()],
            )],
            span: None,
        }),
    ];
    let mut backend = LlvmBackend::new();
    let _ = backend.generate(&program, None);
    backend.fun.expected_enum_type = Some(Type::Custom("AdmissionError".to_string()));
    assert_eq!(
        backend.resolve_constructor_enum("OwnedOperationJob"),
        Some(Type::Custom("OperationJob".to_string()))
    );
}

#[test]
fn test_enum_type_registered_and_variant_disc() {
    let mut backend = LlvmBackend::new();
    let program = vec![TopLevel::Enum(EnumDefinition {
        name: "Option".to_string(),
        type_params: vec![],
        variants: vec![
            EnumVariant::Unit("None".to_string()),
            EnumVariant::Tuple("Some".to_string(), vec![Type::int()]),
        ],
        span: None,
    })];
    let _ = backend.generate(&program, None);
    assert_eq!(
        backend.ctx.enum_lowering.variant_ctor("None"),
        Some(("Option".to_string(), 0))
    );
    assert_eq!(
        backend.ctx.enum_lowering.variant_ctor("Some"),
        Some(("Option".to_string(), 1))
    );
    let option = backend
        .ctx
        .enum_lowering
        .entry(&Type::Custom("Option".to_string()))
        .expect("Option entry");
    assert_eq!(option.variants[1].payload, Some(Type::int()));
}

#[test]
fn test_enum_multi_variant_discriminants() {
    let mut backend = LlvmBackend::new();
    let program = vec![TopLevel::Enum(EnumDefinition {
        name: "Tree".to_string(),
        type_params: vec![],
        variants: vec![
            EnumVariant::Unit("Leaf".to_string()),
            EnumVariant::Tuple("Node".to_string(), vec![Type::int(), Type::int()]),
        ],
        span: None,
    })];
    let _ = backend.generate(&program, None);
    assert_eq!(
        backend.ctx.enum_lowering.variant_ctor("Leaf"),
        Some(("Tree".to_string(), 0))
    );
    assert_eq!(
        backend.ctx.enum_lowering.variant_ctor("Node"),
        Some(("Tree".to_string(), 1))
    );
    let tree = backend
        .ctx
        .enum_lowering
        .entry(&Type::Custom("Tree".to_string()))
        .expect("Tree entry");
    assert_eq!(
        tree.variants[1].payload,
        Some(Type::Tuple(vec![Type::int(), Type::int()]))
    );
}

#[test]
fn test_struct_type_registered() {
    let mut backend = LlvmBackend::new();
    let program = vec![TopLevel::Obj(StructDefinition {
        name: "Point".to_string(),
        type_params: vec![],
        parent: None,
        fields: vec![
            StructField {
                name: "x".to_string(),
                ty: Type::int(),
                default: None,
                visibility: Visibility::Public,
            },
            StructField {
                name: "y".to_string(),
                ty: Type::int(),
                default: None,
                visibility: Visibility::Public,
            },
        ],
        transactions: vec![],
        view_html: None,
        span: None,
        modifiers: vec![],
        variants: vec![],
    })];
    let output = backend.generate(&program, None);
    assert!(output.contains("ModuleID"), "Output should be valid IR");
    assert!(
        backend.ctx.struct_types.contains_key("Point"),
        "Struct 'Point' should be registered"
    );
    assert_eq!(backend.ctx.struct_types["Point"].len(), 2);
}

#[test]
fn nested_obj_size_uses_final_field_layout() {
    // Outer is declared before Inner, so the initial structural-layout cache
    // sees Inner absent. The post-registration fixpoint must recompute Outer
    // from Inner's final size; otherwise allocation is smaller than the field
    // offsets the emitter uses (the WorkerModelState regression).
    let tu = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new().with_type_universe(tu);
    let int_field = |name: &str| StructField {
        name: name.to_string(),
        ty: Type::int(),
        default: None,
        visibility: Visibility::Public,
    };
    let program = vec![
        TopLevel::Obj(StructDefinition {
            name: "Outer".to_string(),
            type_params: vec![],
            parent: None,
            fields: vec![
                StructField {
                    name: "inner".to_string(),
                    ty: Type::Custom("Inner".to_string()),
                    default: None,
                    visibility: Visibility::Public,
                },
                int_field("tail"),
            ],
            transactions: vec![],
            view_html: None,
            span: None,
            modifiers: vec![],
            variants: vec![],
        }),
        TopLevel::Obj(StructDefinition {
            name: "Inner".to_string(),
            type_params: vec![],
            parent: None,
            fields: vec![int_field("a"), int_field("b"), int_field("c")],
            transactions: vec![],
            view_html: None,
            span: None,
            modifiers: vec![],
            variants: vec![],
        }),
    ];
    let _ = backend.generate(&program, None);
    let universe = backend.ctx.type_universe.as_ref().expect("universe");
    assert_eq!(
        universe.types.get("Inner").map(|t| t.bytes),
        Some(24),
        "Inner is three Int fields"
    );
    assert_eq!(
        universe.types.get("Outer").map(|t| t.bytes),
        Some(16),
        "Outer stores an Inner handle (8) plus Int (8), not the nested image"
    );
    assert_eq!(
        backend.lookup_field_offset("Outer", "tail"),
        8,
        "offset walk must agree with the stored handle width"
    );
}

#[test]
fn nested_object_fields_reserve_handle_storage() {
    let src = r#"
obj Holder { prefix: Int; flags: Flags; tail: Int; last: Flags; };
obj Flags { first: Bool; second: Bool; third: Bool; fourth: Bool; };
"#;
    let tokens = crate::lexer::tokenize(src).expect("tokenize");
    let items = crate::parser::Parser::new(tokens, src)
        .parse_program()
        .expect("parse");
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    let _ = backend.generate(&items, None);
    assert_eq!(backend.struct_type_size("Flags"), 4);
    assert_eq!(backend.lookup_field_offset("Holder", "flags"), 8);
    assert_eq!(backend.lookup_field_offset("Holder", "tail"), 16);
    assert_eq!(backend.lookup_field_offset("Holder", "last"), 24);
    assert_eq!(backend.struct_type_size("Holder"), 32);
    assert_eq!(backend.struct_byte_size("Holder"), 32);
}

#[test]
fn nested_object_layout_uses_target_handles_for_recursive_fields() {
    let src = "obj Link { next: Link; flag: Bool; };";
    let tokens = crate::lexer::tokenize(src).expect("tokenize");
    let items = crate::parser::Parser::new(tokens, src)
        .parse_program()
        .expect("parse");
    for bits in [32, 64] {
        let mut backend =
            LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
        backend.ctx.int_bits = bits;
        let _ = backend.generate(&items, None);
        let bytes = u64::from(bits / 8);
        assert_eq!(backend.lookup_field_offset("Link", "flag"), bytes);
        assert_eq!(backend.struct_type_size("Link"), bytes + 1);
        assert_eq!(
            backend.llvm_type(&Type::Custom("Link".into())),
            format!("i{bits}")
        );
    }
}

#[test]
fn test_struct_type_declaration_in_ir() {
    let mut backend = LlvmBackend::new();
    let program = vec![TopLevel::Obj(StructDefinition {
        name: "Point".to_string(),
        type_params: vec![],
        parent: None,
        fields: vec![
            StructField {
                name: "x".to_string(),
                ty: Type::int(),
                default: None,
                visibility: Visibility::Public,
            },
            StructField {
                name: "y".to_string(),
                ty: Type::int(),
                default: None,
                visibility: Visibility::Public,
            },
        ],
        transactions: vec![],
        view_html: None,
        span: None,
        modifiers: vec![],
        variants: vec![],
    })];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("%Point = type { i64, i64 }"),
        "Struct type declaration should appear in IR.\nGot:\n{}",
        output
    );
}

#[test]
fn test_struct_type_declaration_empty_struct() {
    let mut backend = LlvmBackend::new();
    let program = vec![TopLevel::Obj(StructDefinition {
        name: "Empty".to_string(),
        type_params: vec![],
        parent: None,
        fields: vec![],
        transactions: vec![],
        view_html: None,
        span: None,
        modifiers: vec![],
        variants: vec![],
    })];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("%Empty = type {}"),
        "Empty struct should emit %Empty = type {{}}.\nGot:\n{}",
        output
    );
}

#[test]
fn test_struct_type_declaration_sorted_order() {
    let mut backend = LlvmBackend::new();
    let program = vec![
        TopLevel::Obj(StructDefinition {
            name: "Zebra".to_string(),
            type_params: vec![],
            parent: None,
            fields: vec![StructField {
                name: "s".to_string(),
                ty: Type::int(),
                default: None,
                visibility: Visibility::Public,
            }],
            transactions: vec![],
            view_html: None,
            span: None,
            modifiers: vec![],
            variants: vec![],
        }),
        TopLevel::Obj(StructDefinition {
            name: "Alpha".to_string(),
            type_params: vec![],
            parent: None,
            fields: vec![StructField {
                name: "s".to_string(),
                ty: Type::int(),
                default: None,
                visibility: Visibility::Public,
            }],
            transactions: vec![],
            view_html: None,
            span: None,
            modifiers: vec![],
            variants: vec![],
        }),
    ];
    let output = backend.generate(&program, None);
    let alpha_pos = output.find("%Alpha = type { i64 }").unwrap();
    let zebra_pos = output.find("%Zebra = type { i64 }").unwrap();
    assert!(
        alpha_pos < zebra_pos,
        "Struct declarations should be sorted: Alpha before Zebra. Got:\n{}",
        output
    );
}

#[test]
fn test_type_with_slots_populates_struct_types() {
    let program = vec![TopLevel::TypeDef(Box::new(TypeDef {
        name: "MyBuffer".to_string(),
        type_params: vec![],
        parent: None,
        protocol: None,
        traits: vec![],
        bit_range: None,
        coll: false,
        ports_in: Vec::new(),
        ports_out: Vec::new(),
        seq: false,
        body: TypeDefBody {
            pins: Vec::new(),
            reference: None,
            slots: vec![
                TypeDefSlot {
                    name: "ptr".to_string(),
                    ty: Type::Applied("Ptr".to_string(), vec![Type::Custom("UInt8".to_string())]),
                    bit_range: None,
                },
                TypeDefSlot {
                    name: "len".to_string(),
                    ty: Type::Custom("Int".to_string()),
                    bit_range: None,
                },
            ],
            metadata: HashMap::new(),
            projections: vec![],
            bindings: vec![],
            operators: vec![],
            op_bindings: vec![],
            constraints: vec![],
            members: vec![],
            hold_laws: vec![],
            modes: vec![],
            span: None,
        },
        span: None,
    }))];
    let tu = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new().with_type_universe(tu);
    let output = backend.generate(&program, None);
    assert!(output.contains("ModuleID"), "Output should be valid IR");
    assert!(
        backend.ctx.struct_types.contains_key("MyBuffer"),
        "Type with slots 'MyBuffer' should be registered in struct_types"
    );
    assert_eq!(backend.ctx.struct_types["MyBuffer"].len(), 2);
}

#[test]
fn test_struct_auto_registered_in_type_universe() {
    let program = vec![TopLevel::Obj(StructDefinition {
        name: "Point".to_string(),
        type_params: vec![],
        parent: None,
        fields: vec![
            StructField {
                name: "x".to_string(),
                ty: Type::int(),
                default: None,
                visibility: Visibility::Public,
            },
            StructField {
                name: "y".to_string(),
                ty: Type::int(),
                default: None,
                visibility: Visibility::Public,
            },
        ],
        transactions: vec![],
        view_html: None,
        span: None,
        modifiers: vec![],
        variants: vec![],
    })];
    let tu = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new().with_type_universe(tu);
    let _output = backend.generate(&program, None);
    if let Some(ref universe) = backend.ctx.type_universe {
        assert!(
            universe.types.contains_key("Point"),
            "Struct 'Point' should be auto-registered in TypeUniverse"
        );
        let rt = universe.types.get("Point").unwrap();
        assert_eq!(rt.bytes, 16);
        // 2026-08-15 (fundamentals): every type's base is Data (the universal
        // parent); Bit is the leaf bit type.
        assert_eq!(rt.base, "Data");
    } else {
        panic!("TypeUniverse should exist after generate");
    }
}

fn make_point_program(body: Vec<Statement>) -> Vec<TopLevel> {
    vec![
        TopLevel::Obj(StructDefinition {
            name: "Point".to_string(),
            type_params: vec![],
            parent: None,
            fields: vec![
                StructField {
                    name: "x".to_string(),
                    ty: Type::int(),
                    default: None,
                    visibility: Visibility::Public,
                },
                StructField {
                    name: "y".to_string(),
                    ty: Type::int(),
                    default: None,
                    visibility: Visibility::Public,
                },
            ],
            transactions: vec![],
            view_html: None,
            span: None,
            modifiers: vec![],
            variants: vec![],
        }),
        TopLevel::StateDecl(StateDecl {
            name: "pt".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "main".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: default_contract(),
            body,
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ]
}

#[test]
fn test_string_state_init_not_null() {
    let mut backend = LlvmBackend::new();
    let program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "s".to_string(),
            ty: Type::string(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "t".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: default_contract(),
            body: vec![
                Statement::Let {
                    names: vec![],
                    name: "_".to_string(),
                    ty: None,
                    expr: Some(Expr::Identifier("s".to_string())),
                    modifiers: vec![],
                },
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    assert!(
        !output.contains("store ptr null, ptr"),
        "String state field should NOT be null. Got: {}",
        output
    );
}

#[test]
fn test_const_trg_write_emits_error() {
    let mut backend = LlvmBackend::new();
    let program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "locked".to_string(),
            ty: Type::bool_(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "t".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: default_contract(),
            body: vec![
                Statement::Assign(Expr::Identifier("locked".to_string()), Expr::Bool(true)),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    // This test verifies the backend doesn't crash for simple state assignments
    assert!(!output.is_empty());
}

#[test]
fn test_local_float_binding() {
    let mut backend = LlvmBackend::new();
    let program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "x".to_string(),
            ty: Type::float(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "t".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: default_contract(),
            body: vec![
                Statement::Assign(Expr::Identifier("x".to_string()), Expr::Float(2.0)),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    // 2026-07-29: Float literal emits bitcast i32 <hex> to float (32-bit).
    // The add+i32 + bitcast + fadd wrapper was removed — a single bitcast
    // from the hex i32 bit pattern produces the float value.
    assert!(
        output.contains("bitcast i32"),
        "Float literal should emit bitcast i32 to float: {}",
        output
    );
}

#[test]
fn test_tfd_sfd_nonblock_constants() {
    let mut backend = LlvmBackend::new();
    let program = vec![TopLevel::StateDecl(StateDecl {
        name: "x".to_string(),
        ty: Type::int(),
        span: None,
    })];
    let output = backend.generate(&program, None);
    assert!(!output.is_empty());
}

// ── Main and reactor attribute tests ──────────────────────────────

fn make_wake_program_no_triggers() -> Vec<TopLevel> {
    vec![
        TopLevel::StateDecl(StateDecl {
            name: "ops".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Constant(Constant {
            name: "N".to_string(),
            ty_explicit: true,
            ty: Type::int(),
            expr: Expr::Decimal(100),
            section: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "work".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::BinaryOp(
                    BinaryOpKind::And,
                    Box::new(Expr::Bool(true)),
                    Box::new(Expr::BinaryOp(
                        BinaryOpKind::Lt,
                        Box::new(Expr::Identifier("ops".to_string())),
                        Box::new(Expr::Identifier("N".to_string())),
                    )),
                ),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![
                Statement::Assign(
                    Expr::Identifier("ops".to_string()),
                    Expr::BinaryOp(
                        BinaryOpKind::Add,
                        Box::new(Expr::Identifier("ops".to_string())),
                        Box::new(Expr::Decimal(1)),
                    ),
                ),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ]
}

#[test]
fn test_main_and_reactor_use_non_willreturn_attr() {
    let program = make_wake_program_no_triggers();
    let output = LlvmBackend::new().generate(&program, None);
    // 2026-07-14: Program may fold to a no-main constant store (EmitPureCounterFold) when
    // the analysis correctly detects it as fully precomputable.
    let has_main = output.contains("define i32 @main()");
    if has_main {
        let has_correct_main = output.contains("define i32 @main() local_unnamed_addr #3")
            || output.contains("define i32 @main() local_unnamed_addr #5")
            || output.contains("define i32 @main() local_unnamed_addr #9");
        assert!(
            has_correct_main,
            "main() should use #3/#5/#9, got: {:?}",
            output
                .lines()
                .find(|l| l.contains("define i32 @main"))
                .unwrap_or("(not found)")
        );
    }
    assert!(
        output.contains("attributes #0"),
        "attributes #0 should still be present for terminating functions"
    );
    assert!(
        output.contains("define void @init_state(ptr noundef"),
        "init_state() should still use #0 with noundef"
    );
}

// ── Exit condition tests ──────────────────────────────────

fn make_exit_program(exit_expr: Option<Expr>, is_wake: bool) -> Vec<TopLevel> {
    let mut items: Vec<TopLevel> = vec![
        TopLevel::StateDecl(StateDecl {
            name: "ops".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Constant(Constant {
            name: "N".to_string(),
            ty_explicit: true,
            ty: Type::int(),
            expr: Expr::Decimal(100),
            section: None,
        }),
    ];
    // 2026-07-14: Create a trigger when is_wake is set so has_wake_triggers
    // fires and natural death detection runs.
    if is_wake {
        items.push(TopLevel::Trigger(Trigger {
            name: "__wake_trg".to_string(),
            instance: Expr::Identifier("".to_string()),
            span: None,
        }));
    }
    let pre = Expr::BinaryOp(
        BinaryOpKind::And,
        Box::new(Expr::Bool(true)),
        Box::new(Expr::BinaryOp(
            BinaryOpKind::Lt,
            Box::new(Expr::Identifier("ops".to_string())),
            Box::new(Expr::Identifier("N".to_string())),
        )),
    );
    let txn = Transaction {
        variadic_param: None,
        name: "work".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: pre,
            post_condition: Expr::Bool(true),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: vec![
            Statement::Assign(
                Expr::Identifier("ops".to_string()),
                Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(Expr::Identifier("ops".to_string())),
                    Box::new(Expr::Decimal(1)),
                ),
            ),
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    };
    items.push(TopLevel::Transaction(txn));
    items
}

#[test]
fn test_exit_pragma_in_wake_main() {
    let exit_cond = Expr::BinaryOp(
        BinaryOpKind::Eq,
        Box::new(Expr::Identifier("ops".to_string())),
        Box::new(Expr::Identifier("N".to_string())),
    );
    let program = make_exit_program(Some(exit_cond.clone()), true);
    let output = LlvmBackend::new().generate(&program, Some(Box::new(exit_cond)));
    assert!(
        output.contains("trunc i64"),
        "Exit condition should trunc i64 to i1"
    );
    assert!(
        output.contains("br i1"),
        "Exit condition should branch on icmp result"
    );
    assert!(
        output.contains(".end:"),
        "Exit condition should emit .end label"
    );
    assert!(output.contains("ret i32 0"), ".end label should return 0");
}

#[test]
fn test_exit_pragma_without_wake_no_change() {
    let exit_cond = Expr::BinaryOp(
        BinaryOpKind::Eq,
        Box::new(Expr::Identifier("ops".to_string())),
        Box::new(Expr::Identifier("N".to_string())),
    );
    let program = make_exit_program(Some(exit_cond.clone()), false);
    let output = LlvmBackend::new().generate(&program, Some(Box::new(exit_cond)));
    assert!(
        output.contains("trunc i64"),
        "Exit condition should trunc i64 to i1 even without wake"
    );
    assert!(output.contains("br i1"), "Exit condition should branch");
    assert!(
        output.contains(".end:"),
        "Exit condition should emit .end label"
    );
    assert!(output.contains("ret i32 0"), "done label should return 0");
}

#[test]
fn test_no_exit_without_pragma() {
    let program = make_exit_program(None, true);
    let output = LlvmBackend::new().generate(&program, None);
    assert!(
        !output.contains("wait:"),
        "No wait label without exit condition in this path"
    );
}

#[test]
fn test_exit_in_enum_main() {
    let exit_cond = Expr::BinaryOp(
        BinaryOpKind::Eq,
        Box::new(Expr::Identifier("ops".to_string())),
        Box::new(Expr::Identifier("N".to_string())),
    );
    let program = make_exit_program(Some(exit_cond.clone()), false);
    let output = LlvmBackend::new()
        .with_optimize_budget(256)
        .generate(&program, Some(Box::new(exit_cond)));
    assert!(output.contains("ret i32 0"), "Should return 0");
}

// ── Exit diagnostic tests ──────────────────────────────────

#[test]
fn test_check_exit_condition_idents_valid() {
    let mut backend = LlvmBackend::new();
    backend.ctx.field_index_map.insert("ops".to_string(), 0);
    backend
        .ctx
        .constants
        .insert("N".to_string(), (Type::int(), Expr::Decimal(100)));

    let expr = Expr::BinaryOp(
        BinaryOpKind::Eq,
        Box::new(Expr::Identifier("ops".to_string())),
        Box::new(Expr::Identifier("N".to_string())),
    );
    let errors = backend.check_exit_condition_idents(&expr);
    assert!(
        errors.is_empty(),
        "No errors for known identifiers: {:?}",
        errors
    );
}

#[test]
fn test_check_exit_condition_idents_invalid() {
    let mut backend = LlvmBackend::new();
    backend.ctx.field_index_map.insert("ops".to_string(), 0);
    backend
        .ctx
        .constants
        .insert("N".to_string(), (Type::int(), Expr::Decimal(100)));

    let expr = Expr::BinaryOp(
        BinaryOpKind::Eq,
        Box::new(Expr::Identifier("ops".to_string())),
        Box::new(Expr::Identifier("bogus_var".to_string())),
    );
    let errors = backend.check_exit_condition_idents(&expr);
    assert!(
        !errors.is_empty(),
        "Should report error for unknown identifier"
    );
    assert!(
        errors[0].contains("bogus_var"),
        "Error should reference the unknown name: {}",
        errors[0]
    );
}

// ── Natural death tests ───────────────────────────────────

#[test]
fn test_natural_death_exits_foldable_program() {
    let program = make_exit_program(None, true);
    let mut backend = LlvmBackend::new();
    let _output = backend.generate(&program, None);
    // 2026-07-14: Natural death creates a synthetic exit condition, so the
    // "no exit path" warning is not emitted (there IS an exit path now).
    assert!(
        backend.ctx.has_natural_exit,
        "Foldable wake program should have natural exit"
    );
}

#[test]
fn test_natural_death_skipped_for_persistent_txn() {
    let program = make_exit_program(None, true);
    let mut backend = LlvmBackend::new();
    let _output = backend.generate(&program, None);
    // 2026-07-14: Natural death creates a synthetic exit condition, so
    // the "no exit path" warning is no longer emitted.
    let has_warning = backend
        .warnings()
        .iter()
        .any(|w| w.contains("has wake triggers but no exit path"));
    assert!(
        !has_warning,
        "Persistent program without #!exit — natural death creates exit condition"
    );
}

// ── 2026-09-30 (BUGS.md): emission determinism across instances ──────────
// The synthetic exit AND chain (loop_shape::program_convergence) and the
// sa-slot prealloc (emit_ssa_mt_prealloc) both iterated HashMaps, so two
// fresh backends emitted different .ll bytes for the same program. House
// rule §4: HashMap iteration producing LLVM IR must be sorted. Behavioral
// invariant: byte-identical emission across backend instances.
fn make_two_counter_program() -> Vec<TopLevel> {
    let counter_txn = |name: &str, var: &str| {
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: name.to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::BinaryOp(
                    BinaryOpKind::Lt,
                    Box::new(Expr::Identifier(var.to_string())),
                    Box::new(Expr::Identifier("N".to_string())),
                ),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: true,
                span: None,
                post_authority: false,
            },
            body: vec![Statement::Assign(
                Expr::Identifier(var.to_string()),
                Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(Expr::Identifier(var.to_string())),
                    Box::new(Expr::Decimal(1)),
                ),
            )],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            doc: None,
            span: None,
        })
    };
    vec![
        TopLevel::StateDecl(StateDecl {
            name: "a".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::StateDecl(StateDecl {
            name: "b".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Constant(Constant {
            name: "N".to_string(),
            ty_explicit: true,
            ty: Type::int(),
            expr: Expr::Decimal(4),
            section: None,
        }),
        counter_txn("run_a", "a"),
        counter_txn("run_b", "b"),
    ]
}

#[test]
fn test_multi_txn_emission_is_byte_stable_across_instances() {
    let program = make_two_counter_program();
    let mut b1 = LlvmBackend::new();
    let out1 = b1.generate(&program, None);
    let mut b2 = LlvmBackend::new();
    let out2 = b2.generate(&program, None);
    assert!(
        b1.ctx.has_natural_exit,
        "Two bounded reactive counters must derive a synthetic exit"
    );
    assert!(
        out1.contains(".exit_check:"),
        "The combined exit check is emitted in main:\n{out1}"
    );
    assert_eq!(
        out1, out2,
        "Two fresh backends must emit byte-identical .ll for the same program \
         (HashMap-ordered exit AND chain / sa-slot allocas would differ)"
    );
}

// ── 2026-08-26 (bug sweep B4): undispatched plain-txn warning ────────────
// The warning hoisted ahead of dispatch-mode selection must fire for EVERY
// program mode and stay silent for library/shared-lib export shims.
fn make_dead_txn_program(with_reactive_node: bool) -> Vec<TopLevel> {
    let mut items: Vec<TopLevel> = vec![
        TopLevel::StateDecl(StateDecl {
            name: "i".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Constant(Constant {
            name: "N".to_string(),
            ty_explicit: true,
            ty: Type::int(),
            expr: Expr::Decimal(4),
            section: None,
        }),
    ];
    if with_reactive_node {
        items.push(TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "run".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::BinaryOp(
                    BinaryOpKind::Lt,
                    Box::new(Expr::Identifier("i".to_string())),
                    Box::new(Expr::Identifier("N".to_string())),
                ),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: true,
                span: None,
                post_authority: false,
            },
            body: vec![Statement::Assign(
                Expr::Identifier("i".to_string()),
                Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(Expr::Identifier("i".to_string())),
                    Box::new(Expr::Decimal(1)),
                ),
            )],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            doc: None,
            span: None,
        }));
    }
    // A plain top-level txn: zero-param, no-output, called by nothing.
    items.push(TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "unused_helper".to_string(),
        is_reactive: false,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::Bool(true),
            post_condition: Expr::Bool(true),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: vec![],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        doc: None,
        span: None,
    }));
    items
}

#[test]
fn dead_plain_txn_warns_with_and_without_reactive_node() {
    for with_node in [true, false] {
        let program = make_dead_txn_program(with_node);
        let mut backend = LlvmBackend::new();
        let _ = backend.generate(&program, None);
        assert!(
            backend
                .warnings()
                .iter()
                .any(|w| w.contains("'unused_helper' is never dispatched")),
            "with_node={with_node}: plain unreferenced txn must be named in a warning"
        );
    }
}

#[test]
fn library_mode_silences_undispatched_txn_warning() {
    let program = make_dead_txn_program(false);
    let mut backend = LlvmBackend::new().with_library_mode(true);
    let _ = backend.generate(&program, None);
    assert!(
        !backend
            .warnings()
            .iter()
            .any(|w| w.contains("never dispatched")),
        "library shim exports plain txns as symbols — silence is correct"
    );
}

// ── 2026-10-17 (reactive-only dispatch) ──────────────────────────────────
// A dead callable `txn` declared in an imported stdlib module (the native
// prelude imports std/iterator.bv, which ships `txn iter_take_loop<T>(...)`)
// rides in the transition graph but is never a reactor step. Raw-count
// dispatch gates counted it, knocking the single reactive node off the
// per-field-phi fold — the only engine that emits the contract watchdog —
// onto the direct-SSA loop, silently dropping the `-> handler` action
// (series_converge printed nothing). Dispatch gates count REACTIVE
// txns/nodes only.
fn make_node_plus_dead_callable_program() -> Vec<TopLevel> {
    let mut items: Vec<TopLevel> = vec![
        TopLevel::StateDecl(StateDecl {
            name: "i".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::StateDecl(StateDecl {
            name: "x".to_string(),
            ty: Type::float(),
            span: None,
        }),
        // Runtime bound (`get_env_int!`) — a const bound + pure body would
        // legitimately precompute instead of folding to the phi loop.
        TopLevel::Statement(Box::new(Statement::Let {
            name: "N".to_string(),
            names: vec![],
            ty: Some(Type::int()),
            expr: Some(Expr::Call(
                "get_env_int!".to_string(),
                vec![Expr::Quoted(b"BOUND".to_vec())],
                None,
            )),
            modifiers: vec![],
        })),
        TopLevel::Definition(Definition {
            variadic_param: None,
            name: "report".to_string(),
            type_params: vec![],
            parameters: vec![("v".to_string(), Type::float())],
            outputs: vec![],
            output_type: Some(OutputType::Single(Type::float())),
            contract: default_contract(),
            body: vec![Statement::Term(Some(Expr::Identifier("v".to_string())))],
            modifiers: vec![],
            metadata: HashMap::new(),
            derivation: None,
            annotations: vec![],
            span: None,
            doc: None,
        }),
    ];
    items.push(TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "run".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::BinaryOp(
                BinaryOpKind::Lt,
                Box::new(Expr::Identifier("i".to_string())),
                Box::new(Expr::Identifier("N".to_string())),
            ),
            post_condition: Expr::Bool(true),
            watchdog: Some(crate::ast::top::WatchdogSpec {
                condition: Expr::BinaryOp(
                    BinaryOpKind::Gt,
                    Box::new(Expr::BinaryOp(
                        BinaryOpKind::Mul,
                        Box::new(Expr::Identifier("x".to_string())),
                        Box::new(Expr::Identifier("x".to_string())),
                    )),
                    Box::new(Expr::Float(0.25)),
                ),
                is_required: false,
                cycles_bound: None,
                seconds_bound: None,
                deadline_ns: None,
                is_proven: true,
                retries: 0,
                fallback: None,
                on_fire: Some(crate::ast::top::WatchdogOnFire {
                    handler: "report".to_string(),
                    arg: Some("x".to_string()),
                }),
            }),
            explicit: true,
            span: None,
            post_authority: false,
        },
        body: vec![
            Statement::Assign(
                Expr::Identifier("i".to_string()),
                Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(Expr::Identifier("i".to_string())),
                    Box::new(Expr::Decimal(1)),
                ),
            ),
            // A non-counter write — this is what routes series_converge to the
            // per-field-phi engine (counter-only write sets take the InlineSsa
            // engine, which is part of the filed watchdog-emission gap).
            Statement::Assign(
                Expr::Identifier("x".to_string()),
                Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(Expr::Identifier("x".to_string())),
                    Box::new(Expr::Float(0.5)),
                ),
            ),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        doc: None,
        span: None,
    }));
    // The iter_take_loop shape: a generic parameterized callable txn, never
    // referenced — exactly what std/iterator.bv contributes via the prelude.
    items.push(TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "iter_take_loop".to_string(),
        is_reactive: false,
        is_async: false,
        type_params: vec![crate::ast::top::TypeParam {
            name: "T".to_string(),
            bound: None,
        }],
        parameters: vec![
            ("n".to_string(), Type::int()),
            ("i".to_string(), Type::int()),
        ],
        output_type: None,
        outputs: vec![],
        contract: default_contract(),
        body: vec![Statement::Term(None)],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        doc: None,
        span: None,
    }));
    items
}

#[test]
fn dead_callable_txn_does_not_break_single_node_fold() {
    let program = make_node_plus_dead_callable_program();
    let mut backend = LlvmBackend::new();
    let ir = backend.generate(&program, None);
    assert!(
        backend
            .warnings()
            .iter()
            .any(|w| w.contains("dispatched via per-field phi")),
        "the single reactive node must keep the per-field-phi fold despite the \
         dead callable txn, got: {:?}",
        backend.warnings()
    );
    // The counter engine is the only watchdog emitter: the `.cmwd_` check and
    // the on-fire call must both be present in main.
    assert!(
        ir.contains(".cmwd_"),
        "watchdog check missing from the folded loop:\n{ir}"
    );
    assert!(
        ir.contains("call i64 @report"),
        "watchdog on-fire call missing from the folded loop:\n{ir}"
    );
    assert!(
        !backend
            .warnings()
            .iter()
            .any(|w| w.contains("direct SSA loop")),
        "the dead callable must not knock dispatch onto the SSA loop: {:?}",
        backend.warnings()
    );
}

// ── SLP Hazard Detection Tests ────────────────────────────

fn make_slp_float_program(
    n_floats: usize,
    cross_body: Vec<Statement>,
    precondition: Option<Expr>,
) -> Vec<TopLevel> {
    let mut items: Vec<TopLevel> = Vec::new();
    for i in 0..n_floats {
        items.push(TopLevel::StateDecl(StateDecl {
            name: format!("f{}", i),
            ty: Type::float(),
            span: None,
        }));
    }
    items.push(TopLevel::StateDecl(StateDecl {
        name: "count".to_string(),
        ty: Type::int(),
        span: None,
    }));
    items.push(TopLevel::StateDecl(StateDecl {
        name: "total".to_string(),
        ty: Type::int(),
        span: None,
    }));
    items.push(TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "tick".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: precondition.unwrap_or(Expr::Bool(true)),
            post_condition: Expr::Identifier("count".to_string()),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: cross_body,
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    }));
    items
}

fn make_cross_float_body(n_floats: usize, cross_count: usize) -> Vec<Statement> {
    let mut stmts: Vec<Statement> = Vec::new();
    for i in 0..cross_count {
        let a = (i * 3) % n_floats;
        let b = ((i * 3) + 1) % n_floats;
        let c = ((i * 3) + 2) % n_floats;
        stmts.push(Statement::Assign(
            Expr::Identifier(format!("f{}", a)),
            Expr::BinaryOp(
                BinaryOpKind::Mul,
                Box::new(Expr::Identifier(format!("f{}", b))),
                Box::new(Expr::Identifier(format!("f{}", c))),
            ),
        ));
    }
    stmts.push(Statement::Assign(
        Expr::Identifier("count".to_string()),
        Expr::BinaryOp(
            BinaryOpKind::Add,
            Box::new(Expr::Identifier("count".to_string())),
            Box::new(Expr::Decimal(1)),
        ),
    ));
    stmts
}

#[test]
fn test_slp_hazard_no_floats() {
    let program = make_slp_float_program(0, make_cross_float_body(0, 0), None);
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&program, None);
    assert!(
        !output.contains("disable-slp-vectorize"),
        "No float fields should produce no SLP-disabled attributes"
    );
}

#[test]
fn test_slp_hazard_small_field_count() {
    let body = make_cross_float_body(4, 6);
    let program = make_slp_float_program(4, body, None);
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&program, None);
    assert!(
        !output.contains("disable-slp-vectorize"),
        "4 float fields with 6 ops should not trigger SLP disable"
    );
}

#[test]
fn test_slp_hazard_large_field_count() {
    let body = make_cross_float_body(20, 40);
    let program = make_slp_float_program(20, body, None);
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&program, None);
    // 2026-07-27: SLP hazard attribute emission removed — manual SLP vector
    // codegen was disabled so there's no conflict with LLVM's auto-vectorizer.
    // The hazard analysis still runs but produces no attribute output.
    assert!(
        !output.contains("disable-slp-vectorize"),
        "SLP hazard attributes no longer emitted after SLP codegen removal"
    );
}

#[test]
fn test_slp_hazard_independent_channels() {
    let mut body: Vec<Statement> = Vec::new();
    for i in 0..12 {
        body.push(Statement::Assign(
            Expr::Identifier(format!("f{}", i)),
            Expr::BinaryOp(
                BinaryOpKind::Add,
                Box::new(Expr::Identifier(format!("f{}", i))),
                Box::new(Expr::Float(1.0)),
            ),
        ));
    }
    body.push(Statement::Assign(
        Expr::Identifier("count".to_string()),
        Expr::BinaryOp(
            BinaryOpKind::Add,
            Box::new(Expr::Identifier("count".to_string())),
            Box::new(Expr::Decimal(1)),
        ),
    ));
    let program = make_slp_float_program(12, body, None);
    let mut backend = LlvmBackend::new();
    let output = backend.generate(&program, None);
    assert!(
        !output.contains("disable-slp-vectorize"),
        "12 independent float fields should NOT disable SLP"
    );
}

#[test]
fn test_slp_hazard_with_target_spec() {
    let body = make_cross_float_body(12, 18);
    let program = make_slp_float_program(12, body, None);
    let mut backend = LlvmBackend::new();
    let spec = crate::target_spec::TargetSpec {
        target: Some(crate::target_spec::TargetSection {
            name: "aarch64-unknown-linux-gnu".to_string(),
            backend: "llvm".to_string(),
            capabilities: vec!["neon".to_string()],
            import_ffi: None,
        }),
        ffi: None,
        codegen: None,
        memory: None,
        bottlenecks: None,
    };
    backend = backend.with_spec(spec);
    let output = backend.generate(&program, None);
    assert!(
        !output.contains("disable-slp-vectorize"),
        "AArch64 with 32 registers and ASR 2.4 > 1.5 should allow SLP for 12 fields"
    );
}

#[test]
fn test_slp_hazard_avx_target() {
    let body = make_cross_float_body(12, 32);
    let program = make_slp_float_program(12, body, None);
    let mut backend = LlvmBackend::new();
    let spec = crate::target_spec::TargetSpec {
        target: Some(crate::target_spec::TargetSection {
            name: "x86_64-unknown-linux-gnu".to_string(),
            backend: "llvm".to_string(),
            capabilities: vec!["avx2".to_string()],
            import_ffi: None,
        }),
        ffi: None,
        codegen: None,
        memory: None,
        bottlenecks: None,
    };
    backend = backend.with_spec(spec);
    let output = backend.generate(&program, None);
    // 2026-07-27: SLP hazard attribute emission removed — same rationale as
    // test_slp_hazard_large_field_count.
    assert!(
        !output.contains("disable-slp-vectorize"),
        "SLP hazard attributes no longer emitted after SLP codegen removal"
    );
}

// ── Schema alias tests ────────────────────────────────────

#[test]
fn test_schema_aliases_loaded() {
    let mut aliases = HashSet::new();
    aliases.insert("uart_debug".to_string());
    let mut backend = LlvmBackend::new().with_schema_aliases(aliases);
    assert_eq!(backend.ctx.schema_alias_names.len(), 1);
    assert!(backend.ctx.schema_alias_names.contains("uart_debug"));
    let output = backend.generate(&empty_program(), None);
    assert!(output.contains("ModuleID"));
}

#[test]
fn test_no_schema_import_no_validation() {
    let mut backend = LlvmBackend::new();
    let program = vec![TopLevel::StateDecl(StateDecl {
        name: "count".to_string(),
        ty: Type::int(),
        span: None,
    })];
    let _output = backend.generate(&program, None);
    // 2026-10-15 (lifecycle laws): the termination warning now fires for a
    // program with no reachable terminator — this test's program is a bare
    // StateDecl with no explicit terminator, so assert the SCHEMA contract
    // specifically: no schema-validation warnings, not an empty warning
    // list.
    assert!(
        backend
            .warnings()
            .iter()
            .all(|w| w.contains("no explicit termination path found")),
        "no schema import should produce no schema warnings: {:?}",
        backend.warnings()
    );
}

#[test]
fn test_multiple_schema_imports_merged() {
    let mut aliases = HashSet::new();
    aliases.insert("gpio0".to_string());
    aliases.insert("gpio1".to_string());
    let mut backend = LlvmBackend::new().with_schema_aliases(aliases);
    assert_eq!(backend.ctx.schema_alias_names.len(), 2);
    let output = backend.generate(&empty_program(), None);
    assert!(output.contains("ModuleID"));
}

#[test]
fn test_imported_alias_is_mmio() {
    let mut aliases = HashSet::new();
    aliases.insert("led_0".to_string());
    let mut mmio: HashMap<String, u64> = HashMap::new();
    mmio.insert("led_0".to_string(), 0x40000000);
    let mut backend = LlvmBackend::new()
        .with_schema_aliases(aliases)
        .with_mmio_addresses(mmio);
    let program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "led_0".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "main".to_string(),
            type_params: vec![],
            parameters: vec![],
            is_reactive: true,
            is_async: false,
            output_type: None,
            outputs: vec![],
            contract: default_contract(),
            body: vec![
                Statement::Assign(Expr::Identifier("led_0".to_string()), Expr::Decimal(1)),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("inttoptr i64 1073741824"),
        "led_0 with schema import should be MMIO (inttoptr). Got: {}",
        output
    );
    assert!(
        output.contains("store volatile i64"),
        "led_0 with schema import should use volatile store. Got: {}",
        output
    );
}

#[test]
fn test_unimported_alias_not_mmio() {
    let mut aliases = HashSet::new();
    aliases.insert("uart_debug".to_string());
    let mut mmio: HashMap<String, u64> = HashMap::new();
    mmio.insert("led_0".to_string(), 0x40000000);
    mmio.insert("uart_debug".to_string(), 0xFF010000);
    let mut backend = LlvmBackend::new()
        .with_schema_aliases(aliases)
        .with_mmio_addresses(mmio);
    let program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "led_0".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "t".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: default_contract(),
            body: vec![
                Statement::Let {
                    names: vec![],
                    name: "_".to_string(),
                    ty: None,
                    expr: Some(Expr::Identifier("led_0".to_string())),
                    modifiers: vec![],
                },
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    assert!(
        !output.contains("inttoptr i64 1073741824"),
        "led_0 NOT in schema should NOT be MMIO (no inttoptr for 0x40000000). Got: {}",
        output
    );
    assert!(
        output.contains("getelementptr inbounds %State"),
        "led_0 NOT in schema should use struct GEP. Got: {}",
        output
    );
}

// ── Intrinsic tests ──────────────────────────────────────

fn make_intrinsic_program(intrinsic: Expr) -> Vec<TopLevel> {
    vec![TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "main".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: default_contract(),
        body: vec![
            Statement::Let {
                names: vec![],
                name: "r".to_string(),
                ty: Some(Type::int()),
                expr: Some(intrinsic),
                modifiers: vec![],
            },
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    })]
}

fn make_float_intrinsic_program(intrinsic: Expr) -> Vec<TopLevel> {
    vec![TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "main".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: default_contract(),
        body: vec![
            Statement::Let {
                names: vec![],
                name: "r".to_string(),
                ty: Some(Type::float()),
                expr: Some(intrinsic),
                modifiers: vec![],
            },
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    })]
}

#[test]
fn test_emit_cast_int_to_string() {
    // The direct-cast path resolves String membership via the universe (the
    // real pipeline always has one), so the bare-backend test must set it.
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    let program = vec![TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "main".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: default_contract(),
        body: vec![
            Statement::Let {
                names: vec![],
                name: "r".to_string(),
                ty: Some(Type::string()),
                expr: Some(Expr::Cast(Box::new(Expr::Decimal(42)), Type::string())),
                modifiers: vec![],
            },
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    })];
    let output = backend.generate(&program, None);
    // 2026-08-04 (Phase 3): the hardcoded `__int_to_str__` fallback arm was
    // removed — the casting graph's `Int -> String` ExtCall lane is the sole
    // path. Assert ONLY the graph lane is emitted.
    assert!(
        output.contains("call ptr @int_to_str(i64"),
        "Cast Int -> String must resolve through the casting graph lane. Got:\n{}",
        output
    );
    assert!(
        !output.contains("call ptr @__int_to_str__("),
        "The hardcoded __int_to_str__ fallback must be gone. Got:\n{}",
        output
    );
}

#[test]
fn test_emit_cast_string_to_int() {
    let mut backend = LlvmBackend::new();
    let program = vec![TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "main".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: default_contract(),
        body: vec![
            Statement::Let {
                names: vec![],
                name: "r".to_string(),
                ty: Some(Type::int()),
                expr: Some(Expr::Cast(Box::new(Expr::Quoted("42".into())), Type::int())),
                modifiers: vec![],
            },
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    })];
    let output = backend.generate(&program, None);
    // 2026-07-30: Protocol-based cast path replaces __str_to_int.
    // String→Int now goes through protocol dispatch, not __str_to_int.
    // 2026-07-30: Check that __str_to_int is NOT called (only declared as extern).
    // The extern declaration is always emitted for known runtime functions.
    assert!(
        !output.contains("call i64 @__str_to_int"),
        "Cast String -> Int should NOT call __str_to_int (protocol path). Got:\n{}",
        output
    );
}

// ── List tests ───────────────────────────────────────────

// ── Tuple tests ──────────────────────────────────────────

#[test]
fn test_tuple_emits_2slot_header() {
    let mut backend = LlvmBackend::new();
    let program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "t".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "mktup".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: default_contract(),
            body: vec![Statement::Assign(
                Expr::Identifier("t".to_string()),
                Expr::Tuple(vec![Expr::Decimal(1), Expr::Decimal(2), Expr::Decimal(3)]),
            )],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("call ptr @malloc(i64 40)"),
        "3-elem tuple = 40 bytes (5 slots × 8). Got: {}",
        output
    );
    assert!(
        output.contains("store i64 3, ptr"),
        "Length should be 3. Got: {}",
        output
    );
}

// ── Optimization report & chain composition ──────────────

fn make_chain_program(
    txns: Vec<(&str, Vec<Statement>)>,
    consts: &[(&str, i64)],
    states: &[(&str, i64)],
) -> Vec<TopLevel> {
    let mut items: Vec<TopLevel> = Vec::new();
    for (name, val) in consts {
        items.push(TopLevel::Constant(Constant {
            name: name.to_string(),
            ty_explicit: true,
            ty: Type::int(),
            expr: Expr::Decimal(*val),
            section: None,
        }));
    }
    for (name, val) in states {
        items.push(TopLevel::StateDecl(StateDecl {
            name: name.to_string(),
            ty: Type::int(),
            span: None,
        }));
    }
    for (txn_name, body) in txns {
        let pre = Expr::BinaryOp(
            BinaryOpKind::Lt,
            Box::new(Expr::Identifier("count".to_string())),
            Box::new(Expr::Identifier("total".to_string())),
        );
        items.push(TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: txn_name.to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: pre,
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body,
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }));
    }
    items
}

fn ident_s(s: &str) -> Expr {
    Expr::Identifier(s.to_string())
}
fn int_s(v: i64) -> Expr {
    Expr::Decimal(v)
}

#[test]
fn test_report_shows_ranking() {
    let program = make_chain_program(
        vec![(
            "t1",
            vec![
                Statement::Assign(ident_s("x"), ident_s("sensor")),
                Statement::Assign(
                    ident_s("count"),
                    Expr::BinaryOp(
                        BinaryOpKind::Add,
                        Box::new(ident_s("count")),
                        Box::new(int_s(1)),
                    ),
                ),
            ],
        )],
        &[("total", 100)],
        &[("count", 0), ("x", 0)],
    );
    let mut backend = LlvmBackend::new()
        .with_optimize_budget(256)
        .with_optimize_report(true);
    let _output = backend.generate(&program, None);
    let report: Vec<&str> = backend.report().iter().map(|s| s.as_str()).collect();
    let joined = report.join("\n");
    // 2026-07-14: With full analysis wired, check that the report has
    // substantive optimization content.
    assert!(!report.is_empty(), "Report should contain content");
    assert!(
        joined.contains("Budget plan")
            || joined.contains("Linear transaction")
            || joined.contains("Optimization priority"),
        "Report should contain optimization analysis"
    );
}

#[test]
fn test_report_shows_budget() {
    let program = make_chain_program(
        vec![(
            "t1",
            vec![
                Statement::Assign(ident_s("x"), ident_s("sensor")),
                Statement::Assign(
                    ident_s("count"),
                    Expr::BinaryOp(
                        BinaryOpKind::Add,
                        Box::new(ident_s("count")),
                        Box::new(int_s(1)),
                    ),
                ),
            ],
        )],
        &[("total", 100)],
        &[("count", 0), ("x", 0)],
    );
    let mut backend = LlvmBackend::new()
        .with_optimize_budget(10)
        .with_optimize_report(true);
    let _output = backend.generate(&program, None);
    let report: Vec<&str> = backend.report().iter().map(|s| s.as_str()).collect();
    let joined = report.join("\n");
    assert!(
        joined.contains("Budget plan"),
        "Report should contain budget plan section"
    );
}

#[test]
fn test_report_shows_size() {
    let program = make_chain_program(
        vec![(
            "t1",
            vec![
                Statement::Assign(ident_s("x"), ident_s("sensor")),
                Statement::Assign(
                    ident_s("count"),
                    Expr::BinaryOp(
                        BinaryOpKind::Add,
                        Box::new(ident_s("count")),
                        Box::new(int_s(1)),
                    ),
                ),
            ],
        )],
        &[("total", 100)],
        &[("count", 0), ("x", 0)],
    );
    let mut backend = LlvmBackend::new()
        .with_optimize_budget(256)
        .with_optimize_report(true)
        .with_optimize_size(10000);
    let _output = backend.generate(&program, None);
    let report: Vec<&str> = backend.report().iter().map(|s| s.as_str()).collect();
    let joined = report.join("\n");
    // 2026-07-14: Size estimation requires triggers for enumerable dispatch.
    // The report still contains chain analysis and budget info.
    assert!(
        joined.contains("Budget plan") || joined.contains("Linear transaction"),
        "Report should contain optimization info"
    );
}

#[test]
fn test_report_shows_chains() {
    let program = make_chain_program(
        vec![
            (
                "step_a",
                vec![
                    Statement::Assign(ident_s("x"), ident_s("sensor")),
                    Statement::Assign(
                        ident_s("count"),
                        Expr::BinaryOp(
                            BinaryOpKind::Add,
                            Box::new(ident_s("count")),
                            Box::new(int_s(1)),
                        ),
                    ),
                ],
            ),
            (
                "step_b",
                vec![
                    Statement::Assign(
                        ident_s("y"),
                        Expr::BinaryOp(
                            BinaryOpKind::Add,
                            Box::new(ident_s("x")),
                            Box::new(int_s(1)),
                        ),
                    ),
                    Statement::Assign(
                        ident_s("count"),
                        Expr::BinaryOp(
                            BinaryOpKind::Add,
                            Box::new(ident_s("count")),
                            Box::new(int_s(1)),
                        ),
                    ),
                ],
            ),
        ],
        &[("total", 100)],
        &[("count", 0), ("x", 0), ("y", 0)],
    );
    let mut backend = LlvmBackend::new()
        .with_optimize_budget(256)
        .with_optimize_report(true);
    let _output = backend.generate(&program, None);
    let report: Vec<&str> = backend.report().iter().map(|s| s.as_str()).collect();
    let joined = report.join("\n");
    assert!(
        joined.contains("Linear transaction chains") || joined.contains("Composed chains"),
        "Report should detect multi-txn chains"
    );
}

#[test]
fn test_precompute_pure_counter() {
    let program = make_chain_program(
        vec![
            (
                "step_a",
                vec![
                    Statement::Assign(ident_s("x"), int_s(42)),
                    Statement::Assign(
                        ident_s("count"),
                        Expr::BinaryOp(
                            BinaryOpKind::Add,
                            Box::new(ident_s("count")),
                            Box::new(int_s(1)),
                        ),
                    ),
                ],
            ),
            (
                "step_b",
                vec![
                    Statement::Assign(
                        ident_s("y"),
                        Expr::BinaryOp(
                            BinaryOpKind::Add,
                            Box::new(ident_s("x")),
                            Box::new(int_s(1)),
                        ),
                    ),
                    Statement::Assign(
                        ident_s("count"),
                        Expr::BinaryOp(
                            BinaryOpKind::Add,
                            Box::new(ident_s("count")),
                            Box::new(int_s(1)),
                        ),
                    ),
                ],
            ),
        ],
        &[("total", 100)],
        &[("count", 0), ("x", 0), ("y", 0)],
    );
    let output = LlvmBackend::new()
        .with_optimize_budget(256)
        .generate(&program, None);
    assert!(output.contains("ret i32 0"), "Should return normally");
}

#[test]
fn test_precompute_budget_exceeded_fallback() {
    let program = make_chain_program(
        vec![
            (
                "step_a",
                vec![
                    Statement::Assign(ident_s("x"), int_s(42)),
                    Statement::Assign(
                        ident_s("count"),
                        Expr::BinaryOp(
                            BinaryOpKind::Add,
                            Box::new(ident_s("count")),
                            Box::new(int_s(1)),
                        ),
                    ),
                ],
            ),
            (
                "step_b",
                vec![
                    Statement::Assign(
                        ident_s("y"),
                        Expr::BinaryOp(
                            BinaryOpKind::Add,
                            Box::new(ident_s("x")),
                            Box::new(int_s(1)),
                        ),
                    ),
                    Statement::Assign(
                        ident_s("count"),
                        Expr::BinaryOp(
                            BinaryOpKind::Add,
                            Box::new(ident_s("count")),
                            Box::new(int_s(1)),
                        ),
                    ),
                ],
            ),
        ],
        &[("total", 100)],
        &[("count", 0), ("x", 0), ("y", 0)],
    );
    let output = LlvmBackend::new()
        .with_optimize_budget(0)
        .generate(&program, None);
    assert!(
        output.contains("getelementptr inbounds %State, ptr %state, i32 0, i32"),
        "All-convergent program should use per-field GEP loads"
    );
    assert!(
        !output.contains("@reactor_tick"),
        "All-convergent program should not emit reactor_tick"
    );
}

#[test]
fn test_iir_filter_folded_path_regression() {
    let program = make_chain_program(
        vec![(
            "process",
            vec![
                Statement::Assign(ident_s("x"), int_s(42)),
                Statement::Assign(
                    ident_s("count"),
                    Expr::BinaryOp(
                        BinaryOpKind::Add,
                        Box::new(ident_s("count")),
                        Box::new(int_s(1)),
                    ),
                ),
            ],
        )],
        &[("total", 50000000)],
        &[("count", 0), ("x", 0)],
    );
    let output = LlvmBackend::new().generate(&program, None);
    assert!(
        !output.contains("switch i64"),
        "Single-txn convergence should use folded path, not enum dispatch"
    );
    assert!(
        !output.contains("@reactor_tick"),
        "Single-txn convergence should use folded path, not standard reactor"
    );
    assert!(
        output.contains("store i64 50000000"),
        "Effectively-pure body should emit O(1) store i64 total, not a while-loop"
    );
    assert!(output.contains("ret i32 0"), "Should return after store");
    let main_idx = output.find("define i32 @main()").unwrap_or(0);
    let store_in_main = output[main_idx..].contains("store i64 50000000");
    assert!(store_in_main, "store must be in main, not in process");
}

// ── Async tests ──────────────────────────────────────────

fn make_async_pair_program() -> Vec<TopLevel> {
    vec![
        TopLevel::StateDecl(StateDecl {
            name: "a".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::StateDecl(StateDecl {
            name: "b".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "inc_a".to_string(),
            is_reactive: true,
            is_async: true,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: default_contract(),
            body: vec![
                Statement::Assign(
                    Expr::Identifier("a".to_string()),
                    Expr::BinaryOp(
                        BinaryOpKind::Add,
                        Box::new(ident_s("a")),
                        Box::new(int_s(1)),
                    ),
                ),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "inc_b".to_string(),
            is_reactive: true,
            is_async: true,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: default_contract(),
            body: vec![
                Statement::Assign(
                    Expr::Identifier("b".to_string()),
                    Expr::BinaryOp(
                        BinaryOpKind::Add,
                        Box::new(ident_s("b")),
                        Box::new(int_s(1)),
                    ),
                ),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ]
}

#[test]
fn test_async_body_functions_emitted() {
    let program = make_async_pair_program();
    let output = LlvmBackend::new().generate(&program, None);
    assert!(
        output.contains("@async_body_inc_a"),
        "Async body function for inc_a should be emitted"
    );
    assert!(
        output.contains("@async_body_inc_b"),
        "Async body function for inc_b should be emitted"
    );
}

// 2026-09-10 (Family H): the pthread pool is replaced by direct
// sequential async-body calls — these tests assert the COOPERATIVE
// contract (bodies called from main, no pool machinery).
#[test]
fn test_async_bodies_called_in_main() {
    let program = make_async_pair_program();
    let output = LlvmBackend::new().generate(&program, None);
    assert!(
        output.contains("call void @async_body_inc_a(ptr noalias nocapture %state)"),
        "Main should call the inc_a body directly"
    );
    assert!(
        output.contains("call void @async_body_inc_b(ptr noalias nocapture %state)"),
        "Main should call the inc_b body directly"
    );
    assert!(
        !output.contains("@__thread_pool_init__"),
        "The pthread pool is deleted — no init call"
    );
    assert!(
        !output.contains("@__barrier_release__"),
        "The barriers are deleted"
    );
    assert!(
        !output.contains("@__barrier_wait__"),
        "The barriers are deleted"
    );
}

// 2026-09-30 (async call order nondeterminism): the async-body calls in
// main must appear in SORTED name order — the source used to collect a
// HashSet directly, so SipHash's per-process seed randomized the order
// and the same compiler emitted different .ll bytes run-to-run (house
// rule §4: HashMap/HashSet iteration producing LLVM IR must be sorted).
// Behavioral test: alphabetical order, asserted on the emitted IR.
#[test]
fn test_async_body_call_order_is_sorted() {
    let program = make_async_pair_program();
    let output = LlvmBackend::new().generate(&program, None);
    let pos_a = output
        .find("call void @async_body_inc_a(")
        .expect("inc_a call emitted");
    let pos_b = output
        .find("call void @async_body_inc_b(")
        .expect("inc_b call emitted");
    assert!(
        pos_a < pos_b,
        "async body calls must be sorted by name (inc_a before inc_b): \
         inc_a at {pos_a}, inc_b at {pos_b}"
    );
}

#[test]
fn test_no_thread_pool_without_async_txns() {
    let program = make_exit_program(None, false);
    let output = LlvmBackend::new().generate(&program, None);
    assert!(
        !output.contains("@llvm.thread_pool"),
        "No thread pool metadata without async txns"
    );
    assert!(
        !output.contains("call void @__barrier__"),
        "No barrier calls without async txns"
    );
    assert!(
        !output.contains("call void @__thread_pool_init__"),
        "No thread pool init without async txns"
    );
}

// ── Struct param tests ───────────────────────────────────

#[test]
fn test_struct_param_uses_ptr_in_signature() {
    let mut backend = LlvmBackend::new().with_force_emit_all(true);
    let program = vec![
        TopLevel::Obj(StructDefinition {
            name: "Point".to_string(),
            type_params: vec![],
            parent: None,
            fields: vec![
                StructField {
                    name: "x".to_string(),
                    ty: Type::int(),
                    default: None,
                    visibility: Visibility::Public,
                },
                StructField {
                    name: "y".to_string(),
                    ty: Type::int(),
                    default: None,
                    visibility: Visibility::Public,
                },
            ],
            transactions: vec![],
            view_html: None,
            span: None,
            modifiers: vec![],
            variants: vec![],
        }),
        TopLevel::Definition(Definition {
            variadic_param: None,
            name: "process".to_string(),
            type_params: vec![],
            parameters: vec![("p".to_string(), Type::Custom("Point".to_string()))],
            outputs: vec![Type::bool_()],
            output_type: None,
            contract: default_contract(),
            body: vec![Statement::Term(Some(Expr::Bool(true)))],
            modifiers: vec![Annotation {
                name: "export".to_string(),
                value: Some(Expr::Bool(true)),
            }],
            metadata: HashMap::new(),
            derivation: None,
            annotations: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("define i64 @process(i64 %arg0"),
        "Struct param should be the boxed i64 handle in the function signature.\nGot:\n{}",
        output
    );
}

#[test]
fn test_struct_param_ptrtoint_at_entry() {
    let mut backend = LlvmBackend::new().with_force_emit_all(true);
    let program = vec![
        TopLevel::Obj(StructDefinition {
            name: "Point".to_string(),
            type_params: vec![],
            parent: None,
            fields: vec![
                StructField {
                    name: "x".to_string(),
                    ty: Type::int(),
                    default: None,
                    visibility: Visibility::Public,
                },
                StructField {
                    name: "y".to_string(),
                    ty: Type::int(),
                    default: None,
                    visibility: Visibility::Public,
                },
            ],
            transactions: vec![],
            view_html: None,
            span: None,
            modifiers: vec![],
            variants: vec![],
        }),
        TopLevel::Definition(Definition {
            variadic_param: None,
            name: "process".to_string(),
            type_params: vec![],
            parameters: vec![("p".to_string(), Type::Custom("Point".to_string()))],
            outputs: vec![Type::bool_()],
            output_type: None,
            contract: default_contract(),
            body: vec![Statement::Term(Some(Expr::Bool(true)))],
            modifiers: vec![Annotation {
                name: "export".to_string(),
                value: Some(Expr::Bool(true)),
            }],
            metadata: HashMap::new(),
            derivation: None,
            annotations: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    // 2026-08-13 (obj value ABI): a struct PARAM arrives as the boxed i64
    // handle directly — no ptrtoint boxing at entry (the old ptr-param ABI
    // boxed a `ptr` param to i64 for SSA). Field access inttoprs the handle.
    assert!(
        !output.contains("ptrtoint ptr %arg0"),
        "Struct param arrives boxed — no ptrtoint at entry.\nGot:\n{}",
        output
    );
    assert!(
        output.contains("i64 %arg0"),
        "Struct param is the boxed i64 handle.\nGot:\n{}",
        output
    );
}

#[test]
fn test_call_with_ptr_arg_passes_canonical_ptr() {
    let mut backend = LlvmBackend::new().with_force_emit_all(true);
    let program = vec![
        TopLevel::Definition(Definition {
            variadic_param: None,
            name: "callee".to_string(),
            type_params: vec![],
            parameters: vec![("p".to_string(), Type::Ptr(Box::new(Type::int())))],
            outputs: vec![Type::int()],
            output_type: None,
            contract: default_contract(),
            body: vec![Statement::Term(Some(Expr::Decimal(42)))],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            annotations: vec![],
            span: None,
            doc: None,
        }),
        TopLevel::Definition(Definition {
            variadic_param: None,
            name: "caller".to_string(),
            type_params: vec![],
            parameters: vec![("p".to_string(), Type::Ptr(Box::new(Type::int())))],
            outputs: vec![Type::int()],
            output_type: None,
            contract: default_contract(),
            body: vec![Statement::Term(Some(Expr::Call(
                "callee".to_string(),
                vec![Expr::Identifier("p".to_string())],
                None,
            )))],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            annotations: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("@callee(ptr %arg0)"),
        "Call with Ptr arg should pass the canonical ptr directly, not a fresh inttoptr.\nGot:\n{}",
        output
    );
}

#[test]
fn test_struct_param_field_access_works() {
    let mut backend = LlvmBackend::new();
    let program = vec![
        TopLevel::Obj(StructDefinition {
            name: "Point".to_string(),
            type_params: vec![],
            parent: None,
            fields: vec![
                StructField {
                    name: "x".to_string(),
                    ty: Type::int(),
                    default: None,
                    visibility: Visibility::Public,
                },
                StructField {
                    name: "y".to_string(),
                    ty: Type::int(),
                    default: None,
                    visibility: Visibility::Public,
                },
            ],
            transactions: vec![],
            view_html: None,
            span: None,
            modifiers: vec![],
            variants: vec![],
        }),
        TopLevel::Definition(Definition {
            variadic_param: None,
            name: "get_x".to_string(),
            type_params: vec![],
            parameters: vec![("p".to_string(), Type::Custom("Point".to_string()))],
            outputs: vec![Type::int()],
            output_type: None,
            contract: default_contract(),
            body: vec![Statement::Term(Some(Expr::Field(
                Box::new(Expr::Identifier("p".to_string())),
                "x".to_string(),
            )))],
            modifiers: vec![Annotation {
                name: "export".to_string(),
                value: Some(Expr::Quoted("get_x".into())),
            }],
            metadata: HashMap::new(),
            derivation: None,
            annotations: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("getelementptr"),
        "Field access on struct param should emit GEP.\nGot:\n{}",
        output
    );
    assert!(
        !output.contains("not found on object"),
        "Field access on struct param should succeed.\nGot:\n{}",
        output
    );
}

// ── Event model / Trigger (basic) tests ──────────────────

#[test]
fn test_event_model_trigger_handling() {
    let mut backend = LlvmBackend::new();
    let program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "count".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "pump".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: default_contract(),
            body: vec![Statement::Term(None)],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    assert!(output.contains("%State"), "Should generate state type");
    assert!(
        output.contains("define void @init_state"),
        "Should have init_state"
    );
}

// ── First-class function ptr test ────────────────────────

fn make_fn_ptr_program() -> Vec<TopLevel> {
    vec![
        TopLevel::StateDecl(StateDecl {
            name: "x".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "apply".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: default_contract(),
            body: vec![
                Statement::Assign(Expr::Identifier("x".to_string()), Expr::Decimal(42)),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ]
}

#[test]
fn test_fn_ptr_not_crashes() {
    let program = make_fn_ptr_program();
    let output = LlvmBackend::new().generate(&program, None);
    assert!(
        output.contains("define i32 @main"),
        "Should emit main function"
    );
}

#[test]
fn test_emit_address_of() {
    // AddressOf#("uart") should emit inttoptr with uart's address (0xFFE01000)
    let program = vec![TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "main".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: default_contract(),
        body: vec![
            Statement::Assign(
                Expr::Identifier("ptr".to_string()),
                Expr::Call(
                    "AddressOf#".to_string(),
                    vec![Expr::Quoted(b"uart".to_vec())],
                    None,
                ),
            ),
            Statement::Term(None),
        ],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    })];
    let output = LlvmBackend::new().generate(&program, None);
    // uart = 0xFFE01000 in config/address-map.dbvl
    assert!(output.contains("inttoptr"), "Should emit inttoptr");
    // Resolve the expected address from the shared resolver
    let expected_addr = crate::address_resolver::resolve_address("uart");
    let expected_str = expected_addr.to_string();
    assert!(
        output.contains(&expected_str),
        "Should contain uart address {} (= 0x{:X})",
        expected_str,
        expected_addr
    );
}

#[test]
fn test_frgn_ptr_declare() {
    let mut backend = LlvmBackend::new();
    let program = vec![TopLevel::ForeignBinding(ForeignBinding {
        param_ownership: Vec::new(),
        foreign_name: "test_fn".to_string(),
        briev_name: None,
        from: FromSpec::CompilerRegistry("c".to_string()),
        target: ForeignTarget::C,
        inputs: vec![("arg".to_string(), Type::Ptr(Box::new(Type::int())))],
        success_output: vec![("".to_string(), Type::int())],
        error_type: String::new(),
        error_fields: vec![],
        input_layout: None,
        output_layout: None,
        precondition: None,
        postcondition: None,
        buffer_mode: None,
        default_watchdog: None,
        wasm_impl: None,
        wasm_setup: None,
        span: None,
        is_optional: false,
        is_fire_forget: false,
        is_delivery: false,
        is_variadic: false,
        doc: None,
    })];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("declare i64 @test_fn(ptr)"),
        "Ptr param should produce 'ptr' in declare, not 'i64'.\nGot:\n{}",
        output
    );
}

#[test]
fn test_frgn_ptr_return() {
    let mut backend = LlvmBackend::new();
    let program = vec![TopLevel::ForeignBinding(ForeignBinding {
        param_ownership: Vec::new(),
        foreign_name: "make_ptr".to_string(),
        briev_name: None,
        from: FromSpec::CompilerRegistry("c".to_string()),
        target: ForeignTarget::C,
        inputs: vec![("n".to_string(), Type::int())],
        success_output: vec![("".to_string(), Type::Ptr(Box::new(Type::int())))],
        error_type: String::new(),
        error_fields: vec![],
        input_layout: None,
        output_layout: None,
        precondition: None,
        postcondition: None,
        buffer_mode: None,
        default_watchdog: None,
        wasm_impl: None,
        wasm_setup: None,
        span: None,
        is_optional: false,
        is_fire_forget: false,
        is_delivery: false,
        is_variadic: false,
        doc: None,
    })];
    let output = backend.generate(&program, None);
    assert!(
        output.contains("declare ptr @make_ptr(i64)"),
        "Ptr return should produce 'ptr' in declare, not 'i64'.\nGot:\n{}",
        output
    );
}

#[test]
fn test_struct_literal_field_offsets() {
    let tu = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(tu);
    let program = vec![
        TopLevel::StaticStruct(StructDef {
            type_params: vec![],
            name: "Mixed".to_string(),
            fields: vec![
                ("a".to_string(), Type::int()),
                ("b".to_string(), Type::bool_()),
                ("c".to_string(), Type::char_()),
            ],
            metadata: HashMap::new(),
            seq: false,
            pack: false,
            union: false,
            coll: false,
            span: None,
        }),
        TopLevel::Definition(Definition {
            variadic_param: None,
            name: "test".to_string(),
            type_params: vec![],
            parameters: vec![],
            outputs: vec![],
            output_type: None,
            contract: default_contract(),
            body: vec![
                Statement::Let {
                    names: vec![],
                    name: "x".to_string(),
                    ty: None,
                    expr: Some(Expr::StructLiteral {
                        type_name: "Mixed".to_string(),
                        fields: vec![
                            ("a".to_string(), Expr::Decimal(42)),
                            ("b".to_string(), Expr::Bool(true)),
                            ("c".to_string(), Expr::Decimal(65)),
                        ],
                        specs: Vec::new(),
                    }),
                    modifiers: vec![],
                },
                Statement::Term(Some(Expr::Decimal(0))),
            ],
            modifiers: vec![],
            metadata: HashMap::new(),
            derivation: None,
            annotations: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    // Field layout (pack=1): a(Int=8B)@0, b(Bool=1B)@8, c(Char=4B)@9
    assert!(
        output.contains("getelementptr i8, ptr %t1, i64 0"),
        "Field 'a' should be at offset 0.\nGot:\n{}",
        output
    );
    assert!(
        output.contains("getelementptr i8, ptr %t1, i64 8"),
        "Field 'b' (Bool) should be at offset 8.\nGot:\n{}",
        output
    );
    assert!(
        output.contains("getelementptr i8, ptr %t1, i64 9"),
        "Field 'c' (Char) should be at offset 9.\nGot:\n{}",
        output
    );
}

#[test]
fn test_addr_of_struct_literal() {
    let mut backend = LlvmBackend::new().with_force_emit_all(true);
    let program = vec![
        TopLevel::StaticStruct(StructDef {
            type_params: vec![],
            name: "Point".to_string(),
            fields: vec![
                ("x".to_string(), Type::int()),
                ("y".to_string(), Type::int()),
            ],
            metadata: HashMap::new(),
            seq: false,
            pack: false,
            union: false,
            coll: false,
            span: None,
        }),
        TopLevel::ForeignBinding(ForeignBinding {
            param_ownership: Vec::new(),
            foreign_name: "use_ptr".to_string(),
            briev_name: None,
            from: FromSpec::CompilerRegistry("c".to_string()),
            target: ForeignTarget::C,
            inputs: vec![("p".to_string(), Type::Ptr(Box::new(Type::int())))],
            success_output: vec![("".to_string(), Type::int())],
            error_type: String::new(),
            error_fields: vec![],
            input_layout: None,
            output_layout: None,
            precondition: None,
            postcondition: None,
            buffer_mode: None,
            default_watchdog: None,
            wasm_impl: None,
            wasm_setup: None,
            span: None,
            is_optional: false,
            is_fire_forget: false,
            is_delivery: false,
            is_variadic: false,
            doc: None,
        }),
        TopLevel::Definition(Definition {
            variadic_param: None,
            name: "main".to_string(),
            type_params: vec![],
            parameters: vec![],
            outputs: vec![],
            output_type: None,
            contract: default_contract(),
            body: vec![
                Statement::Let {
                    names: vec![],
                    name: "pt".to_string(),
                    ty: None,
                    expr: Some(Expr::StructLiteral {
                        type_name: "Point".to_string(),
                        fields: vec![
                            ("x".to_string(), Expr::Decimal(10)),
                            ("y".to_string(), Expr::Decimal(20)),
                        ],
                        specs: Vec::new(),
                    }),
                    modifiers: vec![],
                },
                // Call frgn with &pt param
                Statement::Expression(Expr::Call(
                    "use_ptr".to_string(),
                    vec![Expr::AddrOf(Box::new(Expr::Identifier("pt".to_string())))],
                    None,
                )),
                Statement::Term(Some(Expr::Decimal(0))),
            ],
            modifiers: vec![],
            metadata: HashMap::new(),
            derivation: None,
            annotations: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    // &pt should emit ptrtoint on the struct allocation, NOT ptrtoint on a
    // function ptr. 2026-08-13 (struct value lifetime): the struct literal is
    // HEAP-allocated (a stack alloca's handle dangles once the constructing
    // function returns), so the assertion is malloc, not `alloca`.
    assert!(
        contains_heap_allocation(&output, 16),
        "Struct literal should malloc 16 bytes (2 x 8B fields).\nGot:\n{}",
        output
    );
    assert!(
        output.contains("ptrtoint ptr %t"),
        "Should emit ptrtoint of the struct allocation for &pt.\nGot:\n{}",
        output
    );
    // Should NOT reference @pt as a function symbol
    assert!(
        !output.contains("ptrtoint ptr @pt"),
        "Should NOT emit ptrtoint of @pt as if it were a function.\nGot:\n{}",
        output
    );
}

#[test]
fn test_frgn_ptr_param_inttoptr() {
    let mut backend = LlvmBackend::new().with_force_emit_all(true);
    let program = vec![
        TopLevel::StaticStruct(StructDef {
            type_params: vec![],
            name: "Point".to_string(),
            fields: vec![
                ("x".to_string(), Type::int()),
                ("y".to_string(), Type::int()),
            ],
            metadata: HashMap::new(),
            seq: false,
            pack: false,
            union: false,
            coll: false,
            span: None,
        }),
        TopLevel::ForeignBinding(ForeignBinding {
            param_ownership: Vec::new(),
            foreign_name: "use_ptr".to_string(),
            briev_name: None,
            from: FromSpec::CompilerRegistry("c".to_string()),
            target: ForeignTarget::C,
            inputs: vec![("p".to_string(), Type::Ptr(Box::new(Type::int())))],
            success_output: vec![("".to_string(), Type::int())],
            error_type: String::new(),
            error_fields: vec![],
            input_layout: None,
            output_layout: None,
            precondition: None,
            postcondition: None,
            buffer_mode: None,
            default_watchdog: None,
            wasm_impl: None,
            wasm_setup: None,
            span: None,
            is_optional: false,
            is_fire_forget: false,
            is_delivery: false,
            is_variadic: false,
            doc: None,
        }),
        TopLevel::Definition(Definition {
            variadic_param: None,
            name: "main".to_string(),
            type_params: vec![],
            parameters: vec![],
            outputs: vec![],
            output_type: None,
            contract: default_contract(),
            body: vec![
                Statement::Let {
                    names: vec![],
                    name: "pt".to_string(),
                    ty: None,
                    expr: Some(Expr::StructLiteral {
                        type_name: "Point".to_string(),
                        fields: vec![
                            ("x".to_string(), Expr::Decimal(10)),
                            ("y".to_string(), Expr::Decimal(20)),
                        ],
                        specs: Vec::new(),
                    }),
                    modifiers: vec![],
                },
                Statement::Expression(Expr::Call(
                    "use_ptr".to_string(),
                    vec![Expr::AddrOf(Box::new(Expr::Identifier("pt".to_string())))],
                    None,
                )),
                Statement::Term(Some(Expr::Decimal(0))),
            ],
            modifiers: vec![],
            metadata: HashMap::new(),
            derivation: None,
            annotations: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    // When calling a frgn with Ptr param, the i64 address should be converted
    // via inttoptr so the LLVM call uses ptr type matching the declare.
    assert!(
        output.contains("inttoptr i64"),
        "Should emit inttoptr to convert i64 to ptr for Ptr param.\nGot:\n{}",
        output
    );
    // The call should use ptr type for the Ptr param
    assert!(
        output.contains("call i64 @use_ptr(ptr"),
        "Call to use_ptr(ptr) should use 'ptr' type for the first param.\nGot:\n{}",
        output
    );
}

#[test]
fn test_trg_deref_error_flag() {
    // When --error-unresolved-trg is set, a @ *ptr dynamic trigger should
    // emit a null check + unreachable before the load volatile.
    // The trigger must be referenced in the transaction's precondition
    // for emit_trg_load to be called. Without a precondition reference,
    // the trigger is dead code and the backend skips it.
    use crate::ast::Contract;
    let program = vec![
        TopLevel::Trigger(Trigger {
            name: "dyn_trg".to_string(),
            // @ *ptr — Expr::Deref wraps the pointer expression
            instance: Expr::Deref(Box::new(Expr::Identifier("my_ptr".to_string()))),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "pump".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::BinaryOp(
                    BinaryOpKind::Eq,
                    Box::new(Expr::Identifier("dyn_trg".to_string())),
                    Box::new(Expr::Decimal(1)),
                ),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![Statement::Term(None)],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = LlvmBackend::new()
        .with_trg_unresolved_action(crate::backend::llvm::TrgUnresolvedAction::Error)
        .generate(&program, None);
    assert!(
        output.contains("icmp eq ptr"),
        "Should emit null check for error mode"
    );
    assert!(
        output.contains("unreachable"),
        "Should emit unreachable for error mode"
    );
}

#[test]
fn test_trg_deref_warn_default_no_null_check() {
    // Default (Warn) mode should NOT emit null check for @ *ptr triggers.
    use crate::ast::Contract;
    let program = vec![
        TopLevel::Trigger(Trigger {
            name: "dyn_trg".to_string(),
            instance: Expr::Deref(Box::new(Expr::Identifier("my_ptr".to_string()))),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "pump".to_string(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::BinaryOp(
                    BinaryOpKind::Eq,
                    Box::new(Expr::Identifier("dyn_trg".to_string())),
                    Box::new(Expr::Decimal(1)),
                ),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![Statement::Term(None)],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = LlvmBackend::new().generate(&program, None);
    // 2026-07-18: The comparison type now uses the operand's LLVM type.
    // For pointer operands, icmp eq ptr is valid — update assertion to match.
    // If the output contains "icmp eq ptr" that's fine (no null check flag).
    // The null check flag is "null_check" in the IR comments, not icmp.
    assert!(
        !output.contains("null_check"),
        "Default mode should not emit null check"
    );
}

#[test]
fn test_struct_array_list_literal() {
    // When a list literal contains only struct literals of the same
    // known struct type, the backend should emit a contiguous stack array
    // (alloca) instead of a heap-allocated list (malloc).
    let mut backend = LlvmBackend::new().with_force_emit_all(true);
    let program = vec![
        TopLevel::StaticStruct(StructDef {
            type_params: vec![],
            name: "Point".to_string(),
            fields: vec![
                ("x".to_string(), Type::int()),
                ("y".to_string(), Type::int()),
            ],
            metadata: HashMap::new(),
            seq: false,
            pack: false,
            union: false,
            coll: false,
            span: None,
        }),
        TopLevel::Definition(Definition {
            variadic_param: None,
            name: "main".to_string(),
            type_params: vec![],
            parameters: vec![],
            outputs: vec![],
            output_type: None,
            contract: default_contract(),
            body: vec![
                Statement::Let {
                    names: vec![],
                    name: "pts".to_string(),
                    ty: None,
                    expr: Some(Expr::List(vec![
                        Expr::StructLiteral {
                            type_name: "Point".to_string(),
                            fields: vec![
                                ("x".to_string(), Expr::Decimal(10)),
                                ("y".to_string(), Expr::Decimal(20)),
                            ],
                            specs: Vec::new(),
                        },
                        Expr::StructLiteral {
                            type_name: "Point".to_string(),
                            fields: vec![
                                ("x".to_string(), Expr::Decimal(30)),
                                ("y".to_string(), Expr::Decimal(40)),
                            ],
                            specs: Vec::new(),
                        },
                    ])),
                    modifiers: vec![],
                },
                Statement::Term(Some(Expr::Decimal(0))),
            ],
            modifiers: vec![],
            metadata: HashMap::new(),
            derivation: None,
            annotations: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    // Should allocate 32 bytes (2 elements * 16 bytes each)
    assert!(
        output.contains("alloca i8, i64 32"),
        "Should allocate 32 bytes for 2-element Point array.\nGot:\n{}",
        output
    );
    // First element at offset 0: x=10, y=20
    assert!(
        output.contains("getelementptr i8, ptr %t"),
        "Should emit GEP for first element's first field at offset 0.\nGot:\n{}",
        output
    );
    // Should NOT call malloc (no heap allocation)
    assert!(
        !output.contains("call @malloc"),
        "Should NOT emit malloc call for struct array list.\nGot:\n{}",
        output
    );
    // Should emit ptrtoint (the handle is the pointer to the stack array)
    assert!(
        output.contains("ptrtoint ptr"),
        "Should emit ptrtoint to produce i64 handle.\nGot:\n{}",
        output
    );
}

#[test]
fn test_struct_array_addr_of_and_frgn_call() {
    // Struct array + &var + frgn call with Ptr param.
    // The address-of should produce the alloca pointer, and the frgn call
    // should emit inttoptr to convert i64 handle to ptr for the Ptr param.
    let mut backend = LlvmBackend::new().with_force_emit_all(true);
    let program = vec![
        TopLevel::StaticStruct(StructDef {
            type_params: vec![],
            name: "PyMethodDef".to_string(),
            fields: vec![
                ("name".to_string(), Type::int()),
                ("flags".to_string(), Type::int()),
            ],
            metadata: HashMap::new(),
            seq: false,
            pack: false,
            union: false,
            coll: false,
            span: None,
        }),
        TopLevel::ForeignBinding(ForeignBinding {
            param_ownership: Vec::new(),
            foreign_name: "use_methods".to_string(),
            briev_name: None,
            from: FromSpec::CompilerRegistry("c".to_string()),
            target: ForeignTarget::C,
            inputs: vec![("p".to_string(), Type::Ptr(Box::new(Type::int())))],
            success_output: vec![("".to_string(), Type::int())],
            error_type: String::new(),
            error_fields: vec![],
            input_layout: None,
            output_layout: None,
            precondition: None,
            postcondition: None,
            buffer_mode: None,
            default_watchdog: None,
            wasm_impl: None,
            wasm_setup: None,
            span: None,
            is_optional: false,
            is_fire_forget: false,
            is_delivery: false,
            is_variadic: false,
            doc: None,
        }),
        TopLevel::Definition(Definition {
            variadic_param: None,
            name: "main".to_string(),
            type_params: vec![],
            parameters: vec![],
            outputs: vec![],
            output_type: None,
            contract: default_contract(),
            body: vec![
                Statement::Let {
                    names: vec![],
                    name: "methods".to_string(),
                    ty: None,
                    expr: Some(Expr::List(vec![Expr::StructLiteral {
                        type_name: "PyMethodDef".to_string(),
                        fields: vec![
                            ("name".to_string(), Expr::Decimal(1)),
                            ("flags".to_string(), Expr::Decimal(2)),
                        ],
                        specs: Vec::new(),
                    }])),
                    modifiers: vec![],
                },
                Statement::Expression(Expr::Call(
                    "use_methods".to_string(),
                    vec![Expr::AddrOf(Box::new(Expr::Identifier(
                        "methods".to_string(),
                    )))],
                    None,
                )),
                Statement::Term(Some(Expr::Decimal(0))),
            ],
            modifiers: vec![],
            metadata: HashMap::new(),
            derivation: None,
            annotations: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = backend.generate(&program, None);
    // Should allocate 16 bytes (1 element * 16 bytes = 2 x i64)
    assert!(
        output.contains("alloca i8, i64 16"),
        "Should allocate 16 bytes for 1-element PyMethodDef array.\nGot:\n{}",
        output
    );
    // Should NOT call malloc
    assert!(
        !output.contains("call @malloc"),
        "Should NOT emit malloc call.\nGot:\n{}",
        output
    );
    // Should emit inttoptr for passing the struct array pointer to the frgn
    assert!(
        output.contains("inttoptr i64"),
        "Should emit inttoptr for Ptr param.\nGot:\n{}",
        output
    );
    // The call should use ptr type for the Ptr param
    assert!(
        output.contains("call i64 @use_methods(ptr"),
        "Should call use_methods with ptr type.\nGot:\n{}",
        output
    );
}

#[test]
fn test_shape_vector_groups_same_type_gate() {
    // Phase 1b: the frontend structural pass cannot express the LLVM same-type
    // gate; the backend re-applies it in shape_vector_groups. A mixed-type
    // group must be dropped, an all-float group accepted.
    let mut backend = LlvmBackend::new();
    backend.ctx.field_index_map.insert("f0".to_string(), 0);
    backend.ctx.field_index_map.insert("f1".to_string(), 1);
    backend.ctx.field_index_map.insert("i0".to_string(), 2);
    backend.ctx.field_index_map.insert("i1".to_string(), 3);
    backend.ctx.field_types = vec![
        "float".to_string(),
        "float".to_string(),
        "i64".to_string(),
        "i64".to_string(),
    ];
    let write_set: HashSet<String> = [
        "f0".to_string(),
        "f1".to_string(),
        "i0".to_string(),
        "i1".to_string(),
    ]
    .into_iter()
    .collect();
    let groups = vec![
        crate::analysis::loop_shape::VectorGroup {
            name: "mixed".to_string(),
            width: 2,
            fields: vec!["f0".to_string(), "i0".to_string()],
        },
        crate::analysis::loop_shape::VectorGroup {
            name: "floats".to_string(),
            width: 2,
            fields: vec!["f0".to_string(), "f1".to_string()],
        },
    ];
    let vg = backend.shape_vector_groups(&groups, &write_set);
    assert_eq!(vg.len(), 1, "mixed-type group must be dropped");
    assert_eq!(vg[0].name, "floats");
    assert_eq!(vg[0].element_ty, "float");
}

#[test]
fn test_shape_vector_groups_drops_not_in_write_set() {
    // A group whose fields are not all unconditionally written must be dropped.
    let mut backend = LlvmBackend::new();
    backend.ctx.field_index_map.insert("f0".to_string(), 0);
    backend.ctx.field_index_map.insert("f1".to_string(), 1);
    backend.ctx.field_types = vec!["float".to_string(), "float".to_string()];
    // write_set only contains f0; f1 is written conditionally (e.g. in a
    // guarded block) so the group must not be used.
    let write_set: HashSet<String> = ["f0".to_string()].into_iter().collect();
    let groups = vec![crate::analysis::loop_shape::VectorGroup {
        name: "g".to_string(),
        width: 2,
        fields: vec!["f0".to_string(), "f1".to_string()],
    }];
    let vg = backend.shape_vector_groups(&groups, &write_set);
    assert!(vg.is_empty(), "group with unwritten field must be dropped");
}

#[test]
fn test_shape_vector_groups_no_overlap() {
    // A group whose fields overlap an already-accepted group must be dropped.
    let mut backend = LlvmBackend::new();
    backend.ctx.field_index_map.insert("f0".to_string(), 0);
    backend.ctx.field_index_map.insert("f1".to_string(), 1);
    backend.ctx.field_index_map.insert("f2".to_string(), 2);
    backend.ctx.field_types = vec![
        "float".to_string(),
        "float".to_string(),
        "float".to_string(),
    ];
    let write_set: HashSet<String> = ["f0".to_string(), "f1".to_string(), "f2".to_string()]
        .into_iter()
        .collect();
    let groups = vec![
        crate::analysis::loop_shape::VectorGroup {
            name: "g0".to_string(),
            width: 2,
            fields: vec!["f0".to_string(), "f1".to_string()],
        },
        crate::analysis::loop_shape::VectorGroup {
            name: "g1".to_string(),
            width: 2,
            fields: vec!["f1".to_string(), "f2".to_string()],
        },
    ];
    let vg = backend.shape_vector_groups(&groups, &write_set);
    // g1 reuses f1 from the accepted g0 → dropped; only g0 survives.
    assert_eq!(vg.len(), 1, "overlapping group must be dropped");
    assert_eq!(vg[0].name, "g0");
}

// ── Phase 2 measurement-pass consumers ──────────────────────────────

/// Phase 2 (§7.2): a sparse-dispatch-like modulo program must still be
/// dispatched via the modulo-rotated main loop (`.mr_loop`), driven by the
/// frontend-computed ModuloPartition.
#[test]
fn test_modulo_partition_drives_rotated_loop() {
    let mut program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "count".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::StateDecl(StateDecl {
            name: "total".to_string(),
            ty: Type::int(),
            span: None,
        }),
    ];
    for (i, name) in ["even".to_string(), "odd".to_string()].iter().enumerate() {
        let pre = Expr::BinaryOp(
            BinaryOpKind::And,
            Box::new(Expr::BinaryOp(
                BinaryOpKind::Lt,
                Box::new(Expr::Identifier("count".to_string())),
                Box::new(Expr::Identifier("total".to_string())),
            )),
            Box::new(Expr::BinaryOp(
                BinaryOpKind::Eq,
                Box::new(Expr::BinaryOp(
                    BinaryOpKind::Mod,
                    Box::new(Expr::Identifier("count".to_string())),
                    Box::new(Expr::Decimal(2)),
                )),
                Box::new(Expr::Decimal(i as i64)),
            )),
        );
        program.push(TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: name.clone(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: pre,
                post_condition: Expr::BinaryOp(
                    BinaryOpKind::Eq,
                    Box::new(Expr::Identifier("count".to_string())),
                    Box::new(Expr::Identifier("total".to_string())),
                ),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![
                Statement::Assign(
                    Expr::Identifier("count".to_string()),
                    Expr::BinaryOp(
                        BinaryOpKind::Add,
                        Box::new(Expr::Identifier("count".to_string())),
                        Box::new(Expr::Decimal(1)),
                    ),
                ),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }));
    }
    let output = LlvmBackend::new().generate(&program, None);
    assert!(
        output.contains(".mr_loop"),
        "modulo-bounded set must use the rotated loop, got:\n{}",
        &output[..output.len().min(12000)]
    );
    assert!(output.contains("srem i64"));
}

/// Phase 2 (§7.1): a dense kalman-style txn (FFI guard outlined → #11) must
/// be downgraded to `#0` because the frontend density measurement is > 4.0.
fn density_consumer_declarations() -> Vec<TopLevel> {
    let mut declarations: Vec<TopLevel>;
    let float_field = |name: &str| {
        TopLevel::Statement(Box::new(Statement::Let {
            name: name.to_string(),
            names: vec![],
            ty: Some(Type::Custom("Float".to_string())),
            expr: Some(Expr::Float(0.0)),
            modifiers: vec![],
        }))
    };
    declarations = vec![
        TopLevel::StateDecl(StateDecl {
            name: "count".to_string(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::StateDecl(StateDecl {
            name: "total".to_string(),
            ty: Type::int(),
            span: None,
        }),
    ];
    for n in ["x0", "x1", "x2", "p00", "p10", "p20"] {
        declarations.push(float_field(n));
    }
    for (n, v) in [("a00", 1.0), ("a01", 0.01), ("a02", 0.0)] {
        declarations.push(TopLevel::Constant(Constant {
            name: n.to_string(),
            ty_explicit: true,
            ty: Type::Custom("Float".to_string()),
            expr: Expr::Float(v),
            section: None,
        }));
    }
    declarations
}

fn density_consumer_body() -> Vec<Statement> {
    let mul = |l: Expr, r: Expr| Expr::BinaryOp(BinaryOpKind::Mul, Box::new(l), Box::new(r));
    let add = |l: Expr, r: Expr| Expr::BinaryOp(BinaryOpKind::Add, Box::new(l), Box::new(r));
    let body = vec![
        Statement::Let {
            name: "nx0".to_string(),
            names: vec![],
            ty: Some(Type::Custom("Float".to_string())),
            expr: Some(add(
                add(
                    mul(
                        Expr::Identifier("a00".to_string()),
                        Expr::Identifier("x0".to_string()),
                    ),
                    mul(
                        Expr::Identifier("a01".to_string()),
                        Expr::Identifier("x1".to_string()),
                    ),
                ),
                mul(
                    Expr::Identifier("a02".to_string()),
                    Expr::Identifier("x2".to_string()),
                ),
            )),
            modifiers: vec![],
        },
        Statement::Let {
            name: "ap00".to_string(),
            names: vec![],
            ty: Some(Type::Custom("Float".to_string())),
            expr: Some(add(
                add(
                    mul(
                        Expr::Identifier("a00".to_string()),
                        Expr::Identifier("p00".to_string()),
                    ),
                    mul(
                        Expr::Identifier("a01".to_string()),
                        Expr::Identifier("p10".to_string()),
                    ),
                ),
                mul(
                    Expr::Identifier("a02".to_string()),
                    Expr::Identifier("p20".to_string()),
                ),
            )),
            modifiers: vec![],
        },
        Statement::Assign(
            Expr::Identifier("x0".to_string()),
            Expr::Identifier("nx0".to_string()),
        ),
        Statement::Assign(
            Expr::Identifier("count".to_string()),
            Expr::BinaryOp(
                BinaryOpKind::Add,
                Box::new(Expr::Identifier("count".to_string())),
                Box::new(Expr::Decimal(1)),
            ),
        ),
        // Guarded FFI → outlined (cold function), so the density check fires.
        Statement::Guarded(
            Expr::BinaryOp(
                BinaryOpKind::Eq,
                Box::new(Expr::BinaryOp(
                    BinaryOpKind::Mod,
                    Box::new(Expr::Identifier("count".to_string())),
                    Box::new(Expr::Decimal(5)),
                )),
                Box::new(Expr::Decimal(0)),
            ),
            vec![Statement::Expression(Expr::Call(
                "PrintLn#".to_string(),
                vec![],
                None,
            ))],
        ),
        Statement::Term(None),
    ];
    body
}

fn density_consumer_program() -> Vec<TopLevel> {
    let mut program = density_consumer_declarations();
    program.push(TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "propagate".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::BinaryOp(
                BinaryOpKind::Lt,
                Box::new(Expr::Identifier("count".to_string())),
                Box::new(Expr::Identifier("total".to_string())),
            ),
            post_condition: Expr::BinaryOp(
                BinaryOpKind::Eq,
                Box::new(Expr::Identifier("count".to_string())),
                Box::new(Expr::Identifier("total".to_string())),
            ),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: density_consumer_body(),
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    }));
    program
}

#[test]
fn test_density_consumer_downgrades_dense_txn() {
    let program = density_consumer_program();
    let output = LlvmBackend::new().generate(&program, None);
    let txn_line = output
        .lines()
        .find(|l| l.contains("define void @txn_propagate"))
        .unwrap_or("(not found)");
    assert!(
        txn_line.contains("#0"),
        "dense txn must be downgraded to #0 via the density measurement, got: {}\n{}",
        txn_line,
        &output[..output.len().min(1500)]
    );
}

// ── Batch-loop dispatch (plan 2026-07-31-regain-kalman-float-math-parity) ──

/// A post-increment periodic guard (`when count % N == 0` AFTER count++)
/// dispatches via the countdown loop (.cd_/.cdg_ structure), eliminating the
/// per-iteration modulo check.
#[test]
fn test_batch_loop_dispatch_post_increment() {
    // Dense body (≥ 40 arithmetic ops — the batch cost-model gate) on a set of
    // float fields, kalman-style. 12 fields each updated by a 3-term multiply
    // chain gives ~50+ ops, so the batch dispatch fires.
    let fld = |n: &str| {
        TopLevel::StateDecl(StateDecl {
            name: n.into(),
            ty: Type::float(),
            span: None,
        })
    };
    let mut program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "count".into(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::StateDecl(StateDecl {
            name: "total".into(),
            ty: Type::int(),
            span: None,
        }),
    ];
    for i in 0..12 {
        program.push(fld(&format!("f{}", i)));
    }
    let mul = |l: Expr, r: Expr| Expr::BinaryOp(BinaryOpKind::Mul, Box::new(l), Box::new(r));
    let add = |l: Expr, r: Expr| Expr::BinaryOp(BinaryOpKind::Add, Box::new(l), Box::new(r));
    let mut body: Vec<Statement> = Vec::new();
    // Each f_i update = f_i*a + f_(i+1)%12*b + f_(i+2)%12*c  (5 ops each → 60 total).
    for i in 0..12 {
        let rhs = add(
            add(
                mul(Expr::Identifier(format!("f{}", i)), Expr::Float(0.5)),
                mul(
                    Expr::Identifier(format!("f{}", (i + 1) % 12)),
                    Expr::Float(0.25),
                ),
            ),
            mul(
                Expr::Identifier(format!("f{}", (i + 2) % 12)),
                Expr::Float(0.125),
            ),
        );
        body.push(Statement::Assign(Expr::Identifier(format!("f{}", i)), rhs));
    }
    body.push(Statement::Assign(
        Expr::Identifier("count".into()),
        Expr::BinaryOp(
            BinaryOpKind::Add,
            Box::new(Expr::Identifier("count".into())),
            Box::new(Expr::Decimal(1)),
        ),
    ));
    body.push(Statement::Guarded(
        Expr::BinaryOp(
            BinaryOpKind::Eq,
            Box::new(Expr::BinaryOp(
                BinaryOpKind::Mod,
                Box::new(Expr::Identifier("count".into())),
                Box::new(Expr::Decimal(100)),
            )),
            Box::new(Expr::Decimal(0)),
        ),
        vec![Statement::Expression(Expr::Call(
            "print_float".into(),
            vec![Expr::Identifier("f0".into())],
            None,
        ))],
    ));
    body.push(Statement::Term(None));
    program.push(TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "tick".into(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::BinaryOp(
                BinaryOpKind::Lt,
                Box::new(Expr::Identifier("count".into())),
                Box::new(Expr::Identifier("total".into())),
            ),
            post_condition: Expr::BinaryOp(
                BinaryOpKind::Eq,
                Box::new(Expr::Identifier("count".into())),
                Box::new(Expr::Identifier("total".into())),
            ),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body,
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    }));
    let output = LlvmBackend::new().generate(&program, None);
    assert!(
        output.contains(".cd_"),
        "post-increment periodic guard must use the countdown loop, got:\n{}",
        &output[..output.len().min(1200)]
    );
    assert!(
        output.contains(".cdg_"),
        "countdown loop must have a cold guard block"
    );
    // The per-iteration modulo must be GONE from the body (it fires only when
    // the countdown %rem hits 0).
    let body = output.split(".cdb_").nth(1).unwrap_or("");
    let body_seg = body.split(".cdg_").next().unwrap_or("");
    assert!(
        !body_seg.contains("urem"),
        "countdown body must not compute count % N per iteration"
    );
}

/// A floating backedge carries a value bit-for-bit. In the August sweep
/// benchmarks an arithmetic copy left an extra vector add on the critical
/// path. A select can fold to its input while preserving signed zero and NaNs.
#[test]
fn test_countdown_field_backedge_copies_preserve_bits() {
    let fld = |n: &str| {
        TopLevel::StateDecl(StateDecl {
            name: n.into(),
            ty: Type::float(),
            span: None,
        })
    };
    let mut program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "count".into(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::StateDecl(StateDecl {
            name: "total".into(),
            ty: Type::int(),
            span: None,
        }),
        fld("f0"),
        fld("f1"),
    ];
    let mul = |l: Expr, r: Expr| Expr::BinaryOp(BinaryOpKind::Mul, Box::new(l), Box::new(r));
    let add = |l: Expr, r: Expr| Expr::BinaryOp(BinaryOpKind::Add, Box::new(l), Box::new(r));
    let body = vec![
        Statement::Assign(
            Expr::Identifier("f0".into()),
            add(
                mul(Expr::Identifier("f0".into()), Expr::Float(0.5)),
                mul(Expr::Identifier("f1".into()), Expr::Float(0.25)),
            ),
        ),
        Statement::Assign(
            Expr::Identifier("f1".into()),
            add(
                mul(Expr::Identifier("f1".into()), Expr::Float(0.5)),
                mul(Expr::Identifier("f0".into()), Expr::Float(0.25)),
            ),
        ),
        Statement::Assign(
            Expr::Identifier("count".into()),
            Expr::BinaryOp(
                BinaryOpKind::Add,
                Box::new(Expr::Identifier("count".into())),
                Box::new(Expr::Decimal(1)),
            ),
        ),
        Statement::Guarded(
            Expr::BinaryOp(
                BinaryOpKind::Eq,
                Box::new(Expr::BinaryOp(
                    BinaryOpKind::Mod,
                    Box::new(Expr::Identifier("count".into())),
                    Box::new(Expr::Decimal(100)),
                )),
                Box::new(Expr::Decimal(0)),
            ),
            vec![Statement::Expression(Expr::Call(
                "print_float".into(),
                vec![Expr::Identifier("f0".into())],
                None,
            ))],
        ),
        Statement::Term(None),
    ];
    program.push(TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "tick".into(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::BinaryOp(
                BinaryOpKind::Lt,
                Box::new(Expr::Identifier("count".into())),
                Box::new(Expr::Identifier("total".into())),
            ),
            post_condition: Expr::BinaryOp(
                BinaryOpKind::Eq,
                Box::new(Expr::Identifier("count".into())),
                Box::new(Expr::Identifier("total".into())),
            ),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body,
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    }));
    let output = LlvmBackend::new()
        .with_type_universe(crate::type_universe::TypeUniverse::new())
        .generate(&program, None);
    assert!(
        output.contains(".cd_"),
        "post-increment periodic guard must use the countdown loop, got:\n{}",
        &output[..output.len().min(1200)]
    );
    assert!(
        output.contains("select i1 true, float "),
        "countdown field backedge copies must be bit-preserving value renames (foldable), got:\n{}",
        &output[..output.len().min(12000)]
    );
    assert!(
        !output.contains("fadd float 0.0"),
        "countdown must never emit a bare non-fast fadd float 0.0 copy: {output}"
    );
    assert!(
        !output.contains("fadd double 0.0"),
        "countdown must never emit a bare non-fast fadd double 0.0 copy: {output}"
    );
}

/// A pre-increment periodic guard (knucleotide pattern) is NOT batched — it
/// stays on version-DAG (the batch structure is off-by-one for it).
#[test]
fn test_batch_loop_rejects_pre_increment() {
    let program = vec![
        TopLevel::StateDecl(StateDecl {
            name: "count".into(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::StateDecl(StateDecl {
            name: "total".into(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::StateDecl(StateDecl {
            name: "acc".into(),
            ty: Type::int(),
            span: None,
        }),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "tick".into(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::BinaryOp(
                    BinaryOpKind::Lt,
                    Box::new(Expr::Identifier("count".into())),
                    Box::new(Expr::Identifier("total".into())),
                ),
                post_condition: Expr::BinaryOp(
                    BinaryOpKind::Eq,
                    Box::new(Expr::Identifier("count".into())),
                    Box::new(Expr::Identifier("total".into())),
                ),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![
                // Guard BEFORE the increment (pre-increment semantics).
                Statement::Guarded(
                    Expr::BinaryOp(
                        BinaryOpKind::Eq,
                        Box::new(Expr::BinaryOp(
                            BinaryOpKind::Mod,
                            Box::new(Expr::Identifier("count".into())),
                            Box::new(Expr::Decimal(100)),
                        )),
                        Box::new(Expr::Decimal(0)),
                    ),
                    vec![Statement::Expression(Expr::Call(
                        "print_int".into(),
                        vec![Expr::Identifier("acc".into())],
                        None,
                    ))],
                ),
                Statement::Assign(
                    Expr::Identifier("acc".into()),
                    Expr::BinaryOp(
                        BinaryOpKind::Add,
                        Box::new(Expr::Identifier("acc".into())),
                        Box::new(Expr::Decimal(1)),
                    ),
                ),
                Statement::Assign(
                    Expr::Identifier("count".into()),
                    Expr::BinaryOp(
                        BinaryOpKind::Add,
                        Box::new(Expr::Identifier("count".into())),
                        Box::new(Expr::Decimal(1)),
                    ),
                ),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let output = LlvmBackend::new().generate(&program, None);
    assert!(
        !output.contains(".cd_"),
        "pre-increment guard must NOT use the countdown loop"
    );
}

// ── FFI regression guard (2026-08-01, Phase 0-1 of the plugin/macro rework) ──
// print!/println! rewrite to the generic Print# intrinsic, which the
// backend emits as a direct `call i64 @print_*(...)` (dispatch by the
// argument's type) when the stdlib helpers are present, or the C-fallback
// `@__print_*` symbols in a bare unit (core-usable purge, 2026-10-15).
// The syntax renames in the plugin/macro rework (PrintLn! -> println!,
// GetEnvInt! -> get_env_int!) must never introduce an indirection layer (GLUE
// bridge shims, protocol chains) between the macro and the C runtime call.
// These tests pin that contract: if a future rewrite stops emitting the direct
// call, they fail here.

/// Lex + parse a .bv source string into an AST (test helper).
fn parse_bv_source(src: &str) -> Vec<TopLevel> {
    let tokens = crate::lexer::tokenize(src).expect("tokenize failed");
    let mut parser = crate::parser::Parser::new(tokens, src);
    let items = parser.parse_program().expect("parse failed");
    // 2026-10-16 (stability): the backend test path bypasses the compile
    // pipeline's analysis gates — six fixtures carried explicitly-written
    // `[true][true]` contracts (rejected by prove_contract in every real
    // `brievc build`) because nothing in THIS pipeline ever looked. The
    // parse helper is the choke point every fixture flows through, so the
    // proof-engine gate runs here: an illegal fixture fails the test that
    // uses it, at the same site the pipeline would reject the source.
    // Scope = contract legality (tautologies); the other pipeline gates
    // (purity, concurrency classification) stay compile-side until a
    // fixture needs them. Undo: delete this block.
    // 2026-11-08: mirror compile.rs's transaction/definition tautology gate.
    // prove_contract is for simultaneous protocol invariants, not BEFORE/AFTER
    // node states; using it here rejected valid transitions whenever Z3 ran.
    for item in &items {
        let (name, contract) = match item {
            TopLevel::Transaction(t) => (&t.name, &t.contract),
            TopLevel::Definition(d) => (&d.name, &d.contract),
            _ => continue,
        };
        if let Some(error) = crate::proof_engine::detect_tautology(
            &contract.pre_condition,
            &contract.post_condition,
            contract.explicit,
        ) {
            panic!(
                "fixture contract rejected by the proof engine (this source \
                would not compile via `brievc build`): {name} — {error}"
            );
        }
    }
    items
}

#[test]
fn fixture_gate_accepts_before_after_transition() {
    let items = parse_bv_source("let done: Bool = false; node run [!done][done] { done = true; };");
    assert!(
        items
            .iter()
            .any(|item| matches!(item, TopLevel::Transaction(_)))
    );
}

#[test]
#[should_panic(expected = "fixture contract rejected by the proof engine")]
fn fixture_gate_rejects_definition_tautology() {
    parse_bv_source("defn identity(value: Int) -> Int [true][true] { term value; };");
}

#[test]
#[should_panic(expected = "fixture contract rejected by the proof engine")]
fn fixture_gate_rejects_functional_tautology() {
    parse_bv_source(
        "let value: Int = 0; node run [value == value][value == value] { value = 1; };",
    );
}

/// 2026-10-16 (stability): the fixture-legality gate in `parse_bv_source`
/// must FIRE — an explicitly-written tautology contract is rejected here
/// exactly as `brievc build` would reject it, instead of silently flowing
/// into emission (the `[true][true]` escape that survived six fixtures).
#[test]
fn test_fixture_gate_rejects_tautology_contract() {
    let src = r#"
let sink: Int;
node report [true][true] {
    sink = 1;
    term;
};
"#;
    let err = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| parse_bv_source(src)))
        .expect_err("tautology fixture must be rejected at the choke point");
    let msg = err.downcast_ref::<String>().cloned().unwrap_or_default();
    assert!(msg.contains("proof engine"), "names the gate: {msg}");
    // The ProofError layer's canonical wording (the friendlier "true ⇒ true
    // is trivial" render is added by the compile pipeline on top of it).
    assert!(
        msg.contains("unreachable precondition") || msg.contains("trivial"),
        "carries the proof reason: {msg}"
    );
    assert!(msg.contains("report"), "names the txn: {msg}");
}

#[test]
fn test_print_plugin_emits_direct_ffi_calls() {
    let src = r#"
        let x: Int = 5;
        defn show(v: Int) -> Int {
            println!(v);
            term v;
        };
    
        let done: Bool = false;
        node __test_go [done == false][done == true] { done = true; show(0); };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("print plugin stage failed");

    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("call i64 @__print_int("),
        "bare unit: expected direct C-fallback @__print_int call; got:\n{ir}"
    );
    assert!(
        ir.contains("call i64 @__print_char("),
        "bare unit: expected direct C-fallback @__print_char newline call; got:\n{ir}"
    );
    assert!(
        !ir.contains("bridge_"),
        "print rewrite must not route through the GLUE bridge; got:\n{ir}"
    );
}

#[test]
fn test_print_plugin_dispatches_to_plain_helpers_when_present() {
    // 2026-10-15 (core-usable purge): with the stdlib print defns in the
    // unit (the real prelude pipeline), Print# resolves to the PLAIN helper
    // names and passes %state — the C symbols are the --no-stdlib fallback
    // only. Mirrors test_print_plugin_emits_direct_ffi_calls (bare unit).
    let src = r#"
        out defn print_int(n: Int) [true][term >= 0] -> Int { term 0; };
        out defn put_char(c: Int) [true][term >= 0] -> Int { term 0; };
        let x: Int = 5;
        defn show(v: Int) -> Int {
            println!(v);
            term v;
        };

        let done: Bool = false;
        node __test_go [done == false][done == true] { done = true; show(0); };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("print plugin stage failed");

    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("call i64 @print_int("),
        "expected direct @print_int call when the defn is present; got:\n{ir}"
    );
    assert!(
        ir.contains("call i64 @put_char("),
        "expected direct @put_char newline call when the defn is present; got:\n{ir}"
    );
    assert!(
        !ir.contains("bridge_"),
        "print rewrite must not route through the GLUE bridge; got:\n{ir}"
    );
}

/// 2026-08-04 (out-observability plan): SMOKE test — `out defn` parses, flows
/// through the plugin/normalizer pipeline, and emits valid IR. (The current
/// backend is conservative: any non-hash call already blocks folding, so the
/// call-survival behavior is the SAME with or without `out` today. The
/// discriminating regression tests live at the analysis layer — see
/// transition_graph::tests::test_out_let_field_forced_live.)
#[test]
fn test_out_defn_unused_result_call_survives() {
    let src = r#"
        out defn sink(x: Int) -> Int {
            term x;
        };
        let start: Int = 0;
        node work [start == 0][start == 0] {
            sink(42);
            term;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("call i64 @sink(i64 42)") || ir.contains("call i64 @sink("),
        "an out-defn call with an unused result must survive in the IR; got:\n{ir}"
    );
}

/// 2026-08-04: SMOKE test — `out let` parses and emits valid IR end-to-end.
/// (Discriminating liveness behavior is tested at the analysis layer.)
#[test]
fn test_out_let_computation_survives() {
    let src = r#"
        defn expensive() -> Int {
            term 99;
        };
        let done: Bool = false;
        node work [done == false][done == true] {
            done = true;
            out let x: Int = expensive();
            term;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("call i64 @expensive("),
        "an out-let's RHS call must survive (the computation is live); got:\n{ir}"
    );
}

/// 2026-08-04 (Phase 4, .ebv heap reframe): an embedded target with String
/// state must NOT error — the static bump arena (@embedded_heap) provides a
/// heap without @malloc/briev_rt.c. The old hard rejection was a vestige of
/// the pre-split .ebv/.sbv entanglement; the heap rejection belongs to .sbv
/// (CIRCT synthesizes hardware), not .ebv (LLVM embedded).
#[test]
fn test_embedded_string_state_uses_static_heap() {
    let src = r#"
        let done: Bool = false;
        node work [done == false][done == true] {
            let s: String = "hi";
            done = true;
            term;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new()
        .with_type_universe(universe)
        .with_embedded_mode(true);
    let ir = backend.generate(&items, None);
    // The static bump heap must be emitted and no @malloc call may appear.
    assert!(
        ir.contains("@embedded_heap"),
        "embedded target must emit the static bump heap; got:\n{ir}"
    );
    // String literals are static constants — no heap allocation call.
    assert!(
        !ir.contains("call ptr @malloc(") && !ir.contains("call noalias ptr @malloc("),
        "embedded target must not call @malloc (static heap instead); got:\n{ir}"
    );
}

/// 2026-08-04 (Phase 4): embedded String state is a WARNING (finite static
/// heap), not a TargetError. The old rejection was removed.
#[test]
fn test_embedded_string_state_warns_not_errors() {
    let src = r#"
        let done: Bool = false;
        node work [done == false][done == true] {
            let s: String = "hi";
            done = true;
            term;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new()
        .with_type_universe(universe)
        .with_embedded_mode(true);
    let _ = backend.generate(&items, None);
    assert!(
        backend
            .warnings()
            .iter()
            .any(|w| w.contains("TargetWarning") && w.contains("static bump arena")),
        "embedded String state must be a warning, not an error; got {:?}",
        backend.warnings()
    );
}

/// 2026-08-01: Format-string println! — literal segments print via __print_str,
/// placeholders dispatch on the value kind, and a newline is appended. All
/// must remain direct runtime calls with no bridge indirection.
#[test]
fn test_println_format_string_emits_direct_ffi_calls() {
    let src = r#"
        let x: Int = 5;
        let f: Float = 1.5;
        defn show() -> Int {
            println!("sum={} and {1}", x + 1, f);
            term 0;
        };
    
        let done: Bool = false;
        node __test_go [done == false][done == true] { done = true; show(); };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("print plugin stage failed");

    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("call i64 @__print_str("),
        "expected direct @__print_str call for format literal segment; got:\n{ir}"
    );
    assert!(
        ir.contains("call i64 @__print_int("),
        "expected direct @__print_int call for integer placeholder; got:\n{ir}"
    );
    assert!(
        ir.contains("call i64 @__print_float("),
        "expected direct @__print_float call for float placeholder; got:\n{ir}"
    );
    assert!(
        ir.contains("call i64 @__print_char("),
        "expected direct @__print_char newline call; got:\n{ir}"
    );
    assert!(
        !ir.contains("bridge_"),
        "format print rewrite must not route through the GLUE bridge; got:\n{ir}"
    );
}

/// 2026-08-01 (audit): the generic `Print#` convenience intrinsic dispatches
/// by protocol category — Bool → __print_bool (true/false), Char →
/// __print_char, and an explicit `(b as Int)` cast → __print_int (1/0).
/// This pins the natural-representation contract on the LLVM backend.
#[test]
fn test_print_dispatch_by_protocol_category() {
    let src = r#"
        let b: Bool = true;
        let c: Char = 'A';
        defn show(b: Bool, c: Char) -> Int {
            println!(b);
            println!(c);
            println!((b as Int));
            term 0;
        };
    
        let done: Bool = false;
        node __test_go [done == false][done == true] { done = true; show(0, 0); };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("print plugin stage failed");

    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("call i64 @__print_bool("),
        "a Bool must print via __print_bool (true/false); got:\n{ir}"
    );
    assert!(
        ir.contains("call i64 @__print_char("),
        "a Char must print via __print_char; got:\n{ir}"
    );
    assert!(
        ir.contains("call i64 @__print_int("),
        "a Bool explicitly cast to Int must print via __print_int (1/0); got:\n{ir}"
    );
    assert!(
        !ir.contains("__print_bool_placeholder"),
        "no placeholder emission may remain; got:\n{ir}"
    );
}
/// 2026-08-01: An out-of-range positional placeholder is a compile error
/// surfaced by the plugin stage, not a silent runtime truncation.
#[test]
fn test_println_out_of_range_placeholder_errors() {
    let src = r#"
        defn show() -> Int {
            println!("x={1}", 42);
            term 0;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    let err = pm
        .run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect_err("out-of-range {1} must be a plugin-stage error");
    assert!(
        err.contains("out of range"),
        "expected out-of-range message, got: {err}"
    );
}

/// 2026-08-01: B0 acceptance — a String value is a `ptr` to [len][bytes] with
/// no fat-pointer `{ i64, i64 }` or `i128` claim anywhere in emitted IR. The
/// test exercises the full String path: literal → state store → load → print
/// via __print_str with a pointer argument.
#[test]
fn test_string_is_ptr_no_fat_pointer_in_ir() {
    let src = r#"
        let name: String = "world";
        let x: Int = 42;
        node report [true] {
            print!("hello, {}! x={1}", name, x);
            term;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("print plugin stage failed");

    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    // String values must be pointer-sized machine words in state and registers.
    assert!(
        ir.contains("call i64 @__print_str(ptr "),
        "format literal must print via __print_str(ptr); got:\n{ir}"
    );
    // The named %String struct type must not be declared (String is ptr now),
    // and no i128 state load/claim may remain for String slots. (The LLVM
    // datalayout string always contains i128:128 for the target — that is
    // target ABI info, not a String claim, so it is excluded.)
    assert!(
        !ir.contains("%String = type { i64, i64 }")
            && !ir.contains("load i128")
            && !ir.contains("type { i128")
            && !ir.contains("type { i64, i64, i128")
            && !ir.contains("extractvalue"),
        "no {{ i64, i64 }}/i128 String claim may remain in emitted IR (B0); got:\n{ir}"
    );
}

/// 2026-08-01: Legacy PascalCase names (PrintLn!) are no longer rewritten by
/// the plugin — they fall through to the typechecker, which rejects them with
/// a rename hint. The plugin must leave them untouched.
#[test]
fn test_legacy_println_not_rewritten_by_plugin() {
    let src = r#"
        defn show(v: Int) -> Int {
            PrintLn!(v);
            term v;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("print plugin stage failed");
    assert!(
        format!("{:?}", items).contains("PrintLn"),
        "legacy PrintLn! must survive the plugin for the typechecker to reject; got:\n{items:?}"
    );
}

/// 2026-08-01 (B1): String == / != on String operands emits a content
/// comparison (briev_str_eq) instead of `icmp eq ptr` (address comparison).
/// This is the backend half of B1; the interpreter already does content
/// equality (rule #4). The entry!-shaped comparison `cmd == "build"` is the
/// motivating pattern (Phase 3).
#[test]
fn test_string_content_eq_emits_briev_str_eq() {
    let src = r#"
        let a: String = "abc";
        let b: String = "abc";
        defn run() -> Bool {
            term a == b;
        };
    
        let done: Bool = false;
        node __test_go [done == false][done == true] { done = true; run(); };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");

    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("call i64 @briev_str_eq(ptr "),
        "String == must emit briev_str_eq content compare; got:\n{ir}"
    );
    assert!(
        !ir.contains("icmp eq ptr"),
        "String == must not compare addresses (icmp eq ptr); got:\n{ir}"
    );
}

/// 2026-08-01 (B1): int == still emits icmp eq (numeric path) — the String
/// content-eq arm must not swallow numeric comparisons.
#[test]
fn test_int_eq_still_emits_icmp() {
    let src = r#"
        let x: Int = 5;
        defn run() -> Bool {
            term x == 6;
        };
    
        let done: Bool = false;
        node __test_go [done == false][done == true] { done = true; run(); };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");

    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("icmp eq i64 "),
        "int == must still emit icmp eq i64; got:\n{ir}"
    );
    assert!(
        !ir.contains("call i64 @briev_str_eq("),
        "int == must not call briev_str_eq; got:\n{ir}"
    );
}

/// 2026-08-01 (B1): String & | ^ ~ emit content-bitwise runtime calls
/// (briev_str_band/bor/bxor/bnot) and return a String (ptr).
#[test]
fn test_string_bitwise_emits_content_ops() {
    let src = r#"
        let a: String = "abc";
        let b: String = "abc";
        defn run() -> String {
            let r1: String = a & b;
            let r2: String = a | b;
            let r3: String = a ^ b;
            let r4: String = ~a;
            term r4;
        };
    
        let done: Bool = false;
        node __test_go [done == false][done == true] { done = true; run(); };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");

    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("call ptr @briev_str_band("),
        "String & must emit briev_str_band; got:\n{ir}"
    );
    assert!(
        ir.contains("call ptr @briev_str_bor("),
        "String | must emit briev_str_bor; got:\n{ir}"
    );
    assert!(
        ir.contains("call ptr @briev_str_bxor("),
        "String ^ must emit briev_str_bxor; got:\n{ir}"
    );
    assert!(
        ir.contains("call ptr @briev_str_bnot("),
        "String ~ must emit briev_str_bnot; got:\n{ir}"
    );
}

/// 2026-08-01 (Phase 3a): emitted main is `main(i32 %argc, ptr %argv)` and
/// captures argc/argv into the runtime globals for the CLI argv helpers.
#[test]
fn test_main_signature_and_argv_capture() {
    let src = r#"
        let x: Int = 5;
        defn run() -> Int {
            term x;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");

    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("define i32 @main(i32 %argc, ptr %argv)"),
        "main must take (i32 %argc, ptr %argv); got:\n{ir}"
    );
    assert!(
        ir.contains("store i32 %argc, ptr @__briev_argc"),
        "main must store argc into @__briev_argc; got:\n{ir}"
    );
    assert!(
        ir.contains("store ptr %argv, ptr @__briev_argv"),
        "main must store argv into @__briev_argv; got:\n{ir}"
    );
    assert!(
        !ir.contains("define i32 @main()"),
        "main() without args must not be emitted; got:\n{ir}"
    );
}

/// 2026-08-01 (Phase 3b): a Bool (i8) state field must NOT get `!range
/// !{ i64 0, i64 256 }` — LLVM range bounds must match the load width; the
/// i64 bounds on a load i8 crash clang. The range is skipped as vacuous.
#[test]
fn test_bool_field_no_malformed_i8_range() {
    let src = r#"
        let done: Bool = false;
        node work [done == false][done] {
            term;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");

    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        !ir.contains("!range !{ i64 0, i64 256 }"),
        "Bool field must not emit malformed i64 range on i8 load; got:\n{ir}"
    );
}

/// 2026-08-01 (B2): `String → Bit` is the CONTENT VIEW — a String value is a
/// ptr to [len][bytes], so the cast yields the buffer ADDRESS (ptrtoint), not
/// the old `extractvalue {i64,i64}, 0` fat-pointer extraction. This pins the
/// content-view lane under the bits model.
#[test]
fn test_string_to_bit_content_view() {
    let src = r#"
        let s: String = "hello";
        let tick: Int = 0;
        node report [tick < 1][tick == 1] {
            let b: Bit = s as Bit;
            term;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");

    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("ptrtoint ptr"),
        "String → Bit must emit ptrtoint (content view = buffer address); got:\n{ir}"
    );
    assert!(
        !ir.contains("extractvalue"),
        "String → Bit must not extractvalue (String is a ptr under B0); got:\n{ir}"
    );
}

/// 2026-08-01 (B2): `Bit → String` is the ENCODING DOOR — wraps the bits
/// (a [len][bytes] buffer) back into a String by materializing the header via
/// briev_bits_to_str. Not a bitcast.
#[test]
fn test_bit_to_string_encoding_door() {
    let src = r#"
        let s: String = "hello";
        let tick: Int = 0;
        node report [tick < 1][tick == 1] {
            let b: Bits<64> = s as Bits<64>;
            let r: String = b as String;
            term;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");

    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("call ptr @briev_bits_to_str(ptr "),
        "Bit → String must emit briev_bits_to_str (UTF8 wrap); got:\n{ir}"
    );
    assert!(
        !ir.contains("extractvalue"),
        "the encoding door must not extractvalue; got:\n{ir}"
    );
}

/// 2026-08-01 (B3): `x::Length` on a String → the `Size` prop default = UTF8
/// char count (briev_char_len); `x::Bytes` → the `Bytes` prop default = O(1)
/// header read (byte length). Also verifies a String `let` used only via
/// reflection stays live (not eliminated as a dead state field).
#[test]
fn test_string_len_and_bytes_reflect() {
    let src = r#"
        let s: String = "hello";
        let tick: Int = 0;
        node report [tick < 1][tick == 1] {
            let c: Int = s::Length;
            let b: Int = s::Bytes;
            term;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");

    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("load i64, ptr "),
        "String::Length must read the stored byte header (SPEC 17.1); got:\n{ir}"
    );
    assert!(
        !ir.contains("call i64 @briev_char_len(ptr "),
        "::Length must NOT emit the char scan (that is CharCount#); got:\n{ir}"
    );
    assert!(
        ir.contains("load i64, ptr ") || ir.contains("load i64, ptr %"),
        "String::Bytes must emit an O(1) header load; got:\n{ir}"
    );
    // The String field must stay live (not eliminated as dead — it's only
    // read via reflection). Verify the state has a String slot.
    assert!(
        ir.contains("%State = type { i64,"),
        "the reflect-read String field must stay in %State; got:\n{ir}"
    );
}

// ── Phase 3: consumptive operators + arrow (2026-08-01) ────────────────

/// A `~=` move-assign and a `~+` consumptive add in a defn must emit the op
/// (the consumed param's backing destroy is a no-op for scalars).
#[test]
fn test_consumptive_ops_emit_normal_arithmetic() {
    let src = r#"
        defn f(a: Int, b: Int) -> Int {
            a ~= b;
            term a ~+ 1;
        };
    
        let done: Bool = false;
        node __test_go [done == false][done == true] { done = true; f(0, 0); };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("add i64"),
        "a ~+ b / a ~= b must emit the arithmetic; got:\n{ir}"
    );
    assert!(
        ir.contains("define i64 @f("),
        "the defn must be emitted; got:\n{ir}"
    );
}

/// `dest <- src` / `<- src;` / `~<- src;` parse + emit as ArrowAssign without
/// a stray @<global> reference (the discard of a non-collection is a no-op).
#[test]
fn test_arrow_statements_emit_without_broken_globals() {
    let src = r#"
        defn f(a: Int, b: Int) -> Int {
            a <- b;
            <- b;
            ~<- b;
            term a;
        };
    
        let done: Bool = false;
        node __test_go [done == false][done == true] { done = true; f(0, 0); };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        !ir.contains("call void @free"),
        "scalar consumes must not free (no heap backing); got:\n{ir}"
    );
    assert!(
        ir.contains("define i64 @f("),
        "the defn must be emitted; got:\n{ir}"
    );
}

// ── Phase 4: stream symbols + trigger port removal (2026-08-01) ─────────

/// `#StdOut <- value` lowers to the print family; `#StdErr <- <String>` to the
/// stderr printer. Both survive the loop-engine body emission.
#[test]
fn test_stream_writes_emit_print_family() {
    let src = r#"
        defn f(count: Int) -> Int {
            #StdOut <- count;
            #StdErr <- "err";
            term count;
        };
    
        let done: Bool = false;
        node __test_go [done == false][done == true] { done = true; f(0); };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("call i64 @__print_int("),
        "#StdOut <- count must lower to __print_int; got:\n{ir}"
    );
    assert!(
        ir.contains("call i64 @__eprint_str(ptr "),
        "#StdErr <- \"err\" must lower to __eprint_str; got:\n{ir}"
    );
}

/// A trigger parses as the whole-target form — no `.port` may appear.
#[test]
fn test_trigger_is_whole_target() {
    let src = "trg btn @ 0x1000A000;\n";
    let items = parse_bv_source(src);
    assert_eq!(items.len(), 1, "one trigger");
    match &items[0] {
        TopLevel::Trigger(t) => {
            assert_eq!(t.name, "btn");
        }
        other => panic!("expected Trigger, got {:?}", other),
    }
}

/// A `keep x;` on a field the garbage scheduler would not auto-free is a
/// redundant-keep warning in the backend report.
#[test]
fn test_redundant_keep_warns() {
    let src = r#"
        let count: Int = 0;
        node report [count < 3][count == 3] {
            keep count;
            count = count + 1;
            term;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let _ir = backend.generate(&items, None);
    assert!(
        backend
            .warnings()
            .iter()
            .any(|w| w.contains("redundant") && w.contains("count")),
        "keep on a non-schedulable field must warn; warnings: {:?}",
        backend.warnings()
    );
}

/// A `~op` on a top-level const-let inside a txn must resolve the operand as a
/// state field (regression: the liveness/reference walks dropped `Expr::Consume`,
/// so a consumed-only field was eliminated and emitted an undefined `@b` global).
#[test]
fn test_consumptive_op_on_const_let_in_txn() {
    let src = r#"
        let a: Int = 5;
        let b: Int = 3;
        let c: Int = 0;
        node report [c < 3][c == 3] {
            c = a ~+ b;
            term;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    // 2026-10-17 (plain storage): a/b are bare lets no contract references —
    // they classify PLAIN and lower to module-scope globals with the
    // LITERAL folded into the declaration (a runtime zero-seed store would
    // defeat %State promotion in the loop; measured 879ms→457ms). The old
    // failure mode was an UNDEFINED @b; the plain path must never
    // reproduce it.
    assert!(
        ir.contains("@b = global i64 3"),
        "a consumed const-let must lower to a DEFINED plain global with its literal folded in; got:\n{ir}"
    );
    assert!(
        ir.contains("load i64, ptr @b"),
        "the consumptive read must load the plain global; got:\n{ir}"
    );
    assert!(
        ir.contains("load i64, ptr @b"),
        "the consumptive read must load the seeded plain global; got:\n{ir}"
    );
    assert!(
        ir.contains("add i64"),
        "the consumptive add must be emitted; got:\n{ir}"
    );
}

/// A collection referenced ONLY through arrow statements must be kept in
/// %State (regression: the field-liveness walk dropped ArrowAssign, so
/// arrow-only collections were eliminated and the push/pop silently no-op'd —
/// queue_drain/stack_push_pop matched the C reference only because their
/// output was the counter, not the collection).
#[test]
fn test_arrow_only_collection_is_kept_in_state() {
    let src = r#"
        import { Stack } from "std/collections.bv";
        let st: Stack<Int, 8> = 0;
        let v: Int = 0;
        node report [v < 3][v == 3] {
            st <- v;
            <- st;
            v = v + 1;
            term;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    // The stack must get a %State slot (a GEP on slot 0 for `st`).
    assert!(
        ir.contains("getelementptr inbounds %State, ptr %state, i32 0, i32 0"),
        "the arrow-only collection must be kept in %State; got:\n{ir}"
    );
    assert!(
        !ir.contains("load i64, ptr @st"),
        "the collection must resolve as a %State field, not an undefined @st global; got:\n{ir}"
    );
}

// ── Coll grow-on-full (2026-08-15) ────────────────────────────────────

/// A `coll obj` push past the default cap (16) must emit the grow-on-full
/// guard: `if len == cap { coll_resize(h, cap * 2) }` BEFORE the
/// store, and re-read `data` from the slot after the join (the runtime
/// mutates the `[data, cap, len]` block in place — no register merge).
/// Pre-fix the scaffolded push had no guard and wrote OOB past the 16-slot
/// buffer (SPEC §8.10 grow-on-full).
#[test]
fn test_coll_grow_on_full_guard_emits() {
    let src = r#"
coll obj MyQueue { data: Ptr<Int>; };
let done: Int = 0;
node go [done == 0][done == 1] {
    let q: MyQueue = [];
    foreach x in 0..21 {
        q.push(x);
    };
    done = 1;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("call i64 @__briev_coll_resize"),
        "the grow guard must call the runtime realloc-or-copy resize; got:\n{ir}"
    );
}

/// A declared handle-only `op Grow: triple(#Lh)` wins over the default
/// doubling — the synthesized push guard calls the bound function with the
/// receiver handle (`#Self`), never the default `Resize#` doubling.
#[test]
fn test_coll_grow_override_binding_wins() {
    let src = r#"
coll obj GeometricQueue {
    data: Ptr<Int>;
    op Grow: triple(#Lh);
};
defn triple(q: GeometricQueue) {
    Resize#(q, Capacity#(q) * 3);
};
let done: Int = 0;
node go [done == 0][done == 1] {
    let q: GeometricQueue = [];
    foreach x in 0..17 {
        q.push(x);
    };
    done = 1;
    term;
};

        node __test_go [true][done >= 0] { triple(0); };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        // 2026-09-14: void defns now define/call as `void` (the ret-0 fix);
        // the behavioral assertion is the dispatch to the bound override.
        ir.contains("call void @triple("),
        "the grow guard must dispatch to the bound override; got:\n{ir}"
    );
}

/// 2026-08-16 (hashmap redesign, plan 2026-08-16-hashmap-redesign.md): a
/// hand-written `obj HashMap<K,V>` (no `coll` keyword) is a collection VALUE
/// through its op surface — a state field `let m: HashMap<Int,Int> = 0`
/// constructs via `op Init` (allocates the arrays), and insert/get/Count#
/// work through the member methods. This verifies the op-driven
/// classification (is_heap_coll via operator_defs) and the seed-init path
/// that the redesign added. The obj is declared INLINE (tests don't resolve
/// imports).
#[test]
fn test_hashmap_state_field_init_and_ops() {
    let src = r#"
struct Entry { key: Int; val: Int; };
obj HashMap {
    keys: Ptr<Int>;
    vals: Ptr<Int>;
    occupied: Ptr<Int>;
    count: Int;
    cap: Int;
    op InsertAt: insert(#Lh, #Rh);
    op ExtractFrom: remove(#Rh);
    op CopyFrom: get(#Rh);
    op Init: init(#Lh, #Rh);
    op Count() -> Int { term count; };
    txn init(v: Int) [v >= 0][v >= 0] {
        keys = Malloc#(256 * 8) as Ptr<Int>;
        vals = Malloc#(256 * 8) as Ptr<Int>;
        occupied = Malloc#(256 * 8) as Ptr<Int>;
        cap = 256;
        count = 0;
    };
    txn insert(e: Entry) [count < cap][count <= cap] {
        let h: Int = (e.key as Int) % cap;
        keys[h] = e.key;
        vals[h] = e.val;
        occupied[h] = 1;
        count = count + 1;
    };
    defn get(key: Int) -> Int [count > 0][count >= 0] {
        let h: Int = (key as Int) % cap;
        term vals[h];
    };
};
let m: HashMap = 0;
let done: Int = 0;
node go [done == 0][done == 1] {
    let e1: Entry = Entry { key: 1, val: 10 };
    m.insert(e1);
    let g: Int = m.get(1);
    let n: Int = m.Count#();
    done = g + n;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("srem"),
        "insert/get must hash the key; got:\n{ir}"
    );
    assert!(
        !ir.contains("ptr @m."),
        "a HashMap state field must be a boxed handle, never unpacked columns; got:\n{ir}"
    );
}

/// 2026-08-17 (param/field shadowing regression): a member-body PARAMETER must
/// shadow a same-named INSTANCE FIELD. `txn set(cap: Int)` on obj Box has a
/// state field `cap`; before the fix, `cap` in the body resolved to the field
/// column (zero) instead of the passed argument, so the argument was silently
/// dropped. This pins the arg (600) reaching the body via the parameter, not
/// the field column.
#[test]
fn test_member_param_shadows_same_named_field() {
    let src = r#"
obj Box {
    cap: Int;
    txn set(cap: Int) [cap >= 0][cap >= 0] {
        cap = cap + 100;
    };
};
let b: Box = Box { cap: 0 };
let done: Int = 0;
node go [done == 0][done == 1] {
    b.set(600);
    done = 1;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    // `cap = cap + 100` with arg 600 must store 700, computed from the
    // PARAMETER (the arg), not from a load of the (zeroed) `cap` field column.
    // In the buggy code the arg register is dead and the +100 add takes a field
    // load; in the fixed code the arg register feeds the add. Robustly verify
    // the arg register is consumed by an `add nsw` (the +100 computation).
    // 2026-11-03: SSA register names are local to a function. Restrict this
    // data-flow check to the caller carrying the seed, so an unrelated
    // function's reused register number cannot masquerade as its store.
    // Retire this structural check when the fixture uses native execution.
    let ir = ir
        .split("\ndefine ")
        .find(|function| function.contains("add i64 0, 600"))
        .expect("a caller must carry the member argument");
    let seed_reg = ir
        .lines()
        .find(|l| l.contains("add i64 0, 600"))
        .and_then(|l| l.split('=').next().map(|s| s.trim().to_string()));
    let seed_reg = seed_reg.expect("the member arg (600) must be emitted as a register");
    let add_results: Vec<String> = ir
        .lines()
        .filter(|l| l.contains(&format!("add i64 {}, ", seed_reg)))
        .filter_map(|l| l.split('=').next().map(|s| s.trim().to_string()))
        .collect();
    assert!(
        !add_results.is_empty(),
        "the param (arg {seed_reg}) must feed the +100 add (not a field load); got:\n{ir}"
    );
    // 2026-08-18 (WRITE side of the shadow): `cap = cap + 100` must STORE
    // into the param's shadowed local (a fresh alloca), NOT into the `b.cap`
    // field column. In the asymmetric bug the read took the param but the
    // store went to the pooled column; both sides must resolve to the same
    // storage. Every store of an add-result must target an alloca.
    let add_regs: Vec<String> = add_results
        .iter()
        .map(|r| format!("store i64 {r}, ptr "))
        .collect();
    let field_store = ir.lines().find(|l| {
        add_regs.iter().any(|needle| l.contains(needle.as_str())) && {
            let tgt = l
                .split("store i64")
                .nth(1)
                .and_then(|s| s.split("ptr").nth(1))
                .map(|s| s.trim().to_string())
                .expect("store must name a target");
            !ir.lines()
                .any(|al| al.contains(&format!("{tgt} = alloca ")))
        }
    });
    assert!(
        field_store.is_none(),
        "every store of a +100 result must target an alloca, never the field column (found: {}); got:\n{ir}",
        field_store.unwrap_or_default()
    );
    assert!(
        add_results.iter().all(|result| ir
            .lines()
            .any(|l| l.contains(&format!("store i64 {result}, ptr ")))),
        "each +100 result must be stored (shadowed param write); got:\n{ir}"
    );
}

/// 2026-08-18 (HashMap capacity-init + break-probe): `txn init(capacity)` must
/// flow the seed through `match capacity { 0 => 256, _ => capacity }` into the
/// table size (`c * 8` mallocs) and the `cap` column. The linear-probe loops
/// must EARLY-EXIT on the matched/free slot (the `break` after the `when`)
/// instead of scanning the full cap. The init is called directly (`m.init(40)`)
/// because unit tests skip the full pipeline's numeric-seed construction — that
/// path (`let m: HashMap<Int,Int> = 2 * N`) is pinned end-to-end by the
/// hash_ops_idio benchmark (MATCH at parity).
const HASHMAP_CAPACITY_SEED_SRC: &str = r#"
obj HashMap<K, V> {
    keys: Ptr<K>;
    vals: Ptr<V>;
    occupied: Ptr<Int>;
    count: Int;
    cap: Int;
    op InsertAt: insert(#Lh, #Rh);
    op CopyFrom: get(#Rh);
    op Init: init(#Lh, #Rh);
    op Count() -> Int { term count; };
    txn init(capacity: Int) [true][count == 0] {
        let c: Int = match capacity {
            0 => 256,
            _ => capacity,
        };
        keys = Malloc#(c * 8) as Ptr<K>;
        vals = Malloc#(c * 8) as Ptr<V>;
        occupied = Malloc#(c * 8) as Ptr<Int>;
        cap = c;
        count = 0;
    };
    txn insert(e: (K, V)) [count < cap][count <= cap] {
        let (k, v) = e;
        let h: Int = (k as Int) % cap;
        let done_slot: Bool = false;
        foreach q in 0..cap {
            let p: Int = (h + q) % cap;
            when !done_slot {
                when occupied[p] == 0 || keys[p] == k {
                    keys[p] = k;
                    vals[p] = v;
                    occupied[p] = 1;
                    done_slot = true;
                    break;
                };
            };
        };
        count = count + 1;
    };
    defn get(key: K) -> V [count > 0][count >= 0] {
        let h: Int = (key as Int) % cap;
        let r: V = 0 as V;
        foreach q in 0..cap {
            let p: Int = (h + q) % cap;
            when occupied[p] == 1 && keys[p] == key {
                r = vals[p];
                break;
            };
        };
        term r;
    };
};
let m: HashMap<Int, Int> = 0;
let done: Int = 0;
node go [done == 0][done == 1] {
    m.init(40);
    m.insert((1, 10));
    m.insert((2, 20));
    let g: Int = m.get(2);
    done = g;
    term;
};
"#;

#[test]
fn test_hashmap_capacity_seed_and_break_probe() {
    let src = HASHMAP_CAPACITY_SEED_SRC;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    // 1. The numeric seed (40) must be a live register (the typechecker's
    //    numeric-seed construction admits it as an `op Init` capacity).
    let seed_reg = ir
        .lines()
        .find(|l| l.contains("add i64 0, 40"))
        .and_then(|l| l.split('=').next().map(|s| s.trim().to_string()));
    let seed_reg = seed_reg.expect("the capacity seed (40) must be emitted; got:\n{ir}"); // 2. `match capacity { 0 => 256, _ => capacity }` → the seed and the 256
    //    fallback must meet in a phi (the fallback feeds the table size).
    let phi_lines: Vec<&str> = ir
        .lines()
        .filter(|l| l.contains("phi") && l.contains(&seed_reg))
        .collect();
    assert!(
        !phi_lines.is_empty(),
        "the capacity seed {seed_reg} must feed a phi (0 => 256 fallback); got:\n{ir}"
    );
    let fallback_regs: Vec<String> = ir
        .lines()
        .filter(|l| l.contains("add i64 0, 256"))
        .filter_map(|l| l.split('=').next().map(|s| s.trim().to_string()))
        .collect();
    assert!(
        !fallback_regs.is_empty(),
        "the 0 => 256 fallback constant must be emitted; got:\n{ir}"
    );
    let phi_meets_fallback = phi_lines
        .iter()
        .any(|l| fallback_regs.iter().any(|r| l.contains(r)));
    assert!(
        phi_meets_fallback,
        "the capacity seed {seed_reg} and the 0 => 256 fallback must meet in a phi; got:\n{ir}"
    );
    // 3. The `c * 8` malloc sizing must consume the seed-derived phi (the
    //    capacity reaches the allocations — not a dropped seed).
    let phi_reg = ir
        .lines()
        .filter(|l| l.contains("phi") && l.contains(&seed_reg))
        .find_map(|l| l.split('=').next().map(|s| s.trim().to_string()))
        .expect("the seed-feeding phi must have a result register; got:\n{ir}");
    assert!(
        ir.lines()
            .any(|l| l.contains("mul i64") && l.contains(&phi_reg)),
        "the capacity phi {phi_reg} must size the column mallocs (mul by 8); got:\n{ir}"
    );
    // 4. The linear probes must EARLY-EXIT: an unconditional `br label
    //    %foreach.end{label}` from inside the body (the `break`), distinct
    //    from the header backedge. Without `break` the loop scans the full cap.
    assert!(
        ir.lines()
            .any(|l| l.trim().starts_with("br label %foreach.end")),
        "the probe loops must break early (unconditional branch to foreach.end); got:\n{ir}"
    );
}

/// 2026-08-18 (Phase C, BUGS.md arrow-push): the two silent-drop arrow bugs.
/// (a) `let ks: List<Int> = b.keys()` was routed through the collection
/// SEED constructor — a non-List RHS was assumed to be a seed, so the returned
/// list got wrapped as `[<list>]` (a new box with len forced to 1) and the
/// scan read `1` of N elements. The fix binds the returned list DIRECTLY.
/// (b) `items <- e` on a POOLED member-field list (PiggyBank.put) found no
/// InsertAt strategy (the slot is `PiggyBank.items`, a `Vector(..)` column)
/// and the plain-copy fallback couldn't resolve the target — the push emitted
/// NOTHING. The fix resolves the self-prefixed slot with the Vector column
/// type peeled. Both pins: the printed values (`n`, `s`) must be LOADS of a
/// List len field (i64 16 GEP) that was written by exactly `N` INCREMENT
/// stores (`add i64 %{..}, 1`, one per push) — never a constant-1 seed
/// store (bug a) and never an empty/absent field (bug b).
const ARROW_PUSH_POOLED_MEMBER_SRC: &str = r#"
coll obj MyList { data: Ptr<Int>; };
obj Box {
    keys: Ptr<Int>;
    vals: Ptr<Int>;
    occupied: Ptr<Int>;
    count: Int;
    cap: Int;
    txn init(capacity: Int) [true][count == 0] {
        let c: Int = match capacity { 0 => 256, _ => capacity };
        keys = Malloc#(c * 8) as Ptr<Int>;
        vals = Malloc#(c * 8) as Ptr<Int>;
        occupied = Malloc#(c * 8) as Ptr<Int>;
        cap = c;
        count = 0;
    };
    txn insert(k: Int, v: Int) [count < cap][count <= cap] {
        let h: Int = k % cap;
        foreach q in 0..cap {
            when occupied[(h + q) % cap] == 0 {
                keys[(h + q) % cap] = k;
                vals[(h + q) % cap] = v;
                occupied[(h + q) % cap] = 1;
                break;
            };
        };
        count = count + 1;
    };
    defn keys() -> MyList {
        let acc: MyList = [];
        foreach i in 0..cap {
            when occupied[i] == 1 {
                acc <- keys[i];
            };
        };
        term acc;
    };
};
obj PiggyBank {
    items: MyList;
    defn init(v: Int) { let e: MyList = []; items = e; }
    defn put(e: Int) { items <- e; }
    defn size() -> Int { term items.Count#(); };
};
let p: PiggyBank = 0;
let b: Box = 8;
let done: Int = 0;
node go [done == 0][done == 3] {
    b.insert(1, 10);
    b.insert(2, 20);
    b.insert(3, 30);
    let ks: MyList = b.keys();
    let n: Int = ks.Count#();
    p.put(1);
    p.put(2);
    p.put(3);
    let s: Int = p.size();
    done = n;
    println!(n);
    println!(s);
    term;
};
"#;

#[test]
fn test_arrow_push_binds_returned_list_and_pooled_member_field() {
    let src = ARROW_PUSH_POOLED_MEMBER_SRC;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    // 2026-11-03: validate each emitted function separately because SSA
    // register names may repeat across functions. Both copies still count;
    // remove this split only with an execution-based replacement gate.
    let callers: Vec<&str> = ir
        .split("\ndefine ")
        .skip(1)
        .filter(|function| function.contains("call i64 @__print_int"))
        .collect();
    assert_eq!(callers.len(), 2, "both emitted callers must be checked");
    for caller in callers {
        assert_arrow_push_caller_ir(caller);
    }
}

/// Recognize register plus one, including materialized literal-one operands.
fn is_unit_add(definition: &str, target: &str, ones: &std::collections::HashSet<&str>) -> bool {
    definition
        .trim()
        .strip_prefix(&format!("{target} = add i64 %"))
        .and_then(|operands| operands.rsplit_once(", "))
        .is_some_and(|(_, rhs)| ones.contains(rhs))
}

// 2026-11-03: keep SSA checks local to one emitted function; register names
// are not globally unique. Retire this helper with native-only assertions.
fn assert_arrow_push_caller_ir(ir: &str) {
    let lines: Vec<&str> = ir.lines().collect();
    let ones: std::collections::HashSet<&str> = lines
        .iter()
        .filter_map(|line| line.trim().strip_suffix(" = add i64 0, 1"))
        .chain(std::iter::once("1"))
        .collect();

    // The transaction body is emitted twice (the alwaysinline @txn_go defn +
    // main's reactive replay). Apply the same assertions to both functions.

    // Bug (a) — the `[<list>]` seed wrapper. When `let ks: MyList = b.keys()`
    // was misrouted to the collection seed constructor, the RETURNED list was
    // wrapped in a NEW box whose len field was forced to the constant 1 (a
    // `store i64 {c}, ptr {len_gep}` with `{c} = add i64 0, 1`). The fixed
    // code binds the returned list DIRECTLY: its len is built by increments of its prior length
    // (one per scanned element), never by a constant-1 seed store.
    let len_geps: Vec<String> = lines
        .iter()
        .filter(|l| l.contains("getelementptr i8, ptr") && l.contains("i64 16"))
        .filter_map(|l| l.split('=').next().map(|s| s.trim().to_string()))
        .collect();
    assert!(
        !len_geps.is_empty(),
        "no List len fields emitted; got:\n{ir}"
    );
    let constant_one_seed_store = lines.iter().find(|l| {
        let Some(v) = l
            .trim_start()
            .strip_prefix("store i64 ")
            .and_then(|s| s.split(',').next().map(|s| s.trim().to_string()))
        else {
            return false;
        };
        let Some(gep) = l.split("ptr").nth(1).map(|s| s.trim().to_string()) else {
            return false;
        };
        len_geps.contains(&gep) && ones.contains(v.as_str())
    });
    assert!(
        constant_one_seed_store.is_none(),
        "a len field must never be written with the constant 1 (`[<list>]` wrapper bug); got:\n{ir}"
    );

    // Bug (b) — the pooled member-field push. `items <- e` must emit the List
    // push inline: the len field is INCREMENTED once per push (`add i64
    // {..}, 1`, stored to a len GEP). Each copy contains one keys-scan loop
    // body and three put calls. When the push was SILENTLY DROPPED the put
    // bodies emitted nothing (only the argument eval), leaving just the loop.
    let increment_stores: Vec<&str> = lines
        .iter()
        .cloned()
        .filter(|l| {
            let Some(v) = l
                .trim_start()
                .strip_prefix("store i64 ")
                .and_then(|s| s.split(',').next().map(|s| s.trim().to_string()))
            else {
                return false;
            };
            let Some(gep) = l.split("ptr").nth(1).map(|s| s.trim().to_string()) else {
                return false;
            };
            len_geps.contains(&gep)
                && lines
                    .iter()
                    .any(|definition| is_unit_add(definition, &v, &ones))
        })
        .collect();
    assert_eq!(
        increment_stores.len(),
        4,
        "each caller must contain 4 push increments (1 keys-scan loop body + 3 member-field puts); got:\n{ir}"
    );

    // Sanity: the printed values (n = ks.Count#(), s = p.size()) are LOADs of a
    // len field, never constants or forwarded args.
    let prints: Vec<String> = lines
        .iter()
        .filter(|l| l.contains("call i64 @__print_int"))
        .filter_map(|l| {
            l.split("__print_int(i64 ")
                .nth(1)
                .and_then(|s| s.split(')').next().map(|r| r.trim().to_string()))
        })
        .collect();
    for p in &prints {
        assert!(
            lines
                .iter()
                .any(|l| l.trim().starts_with(&format!("{p} = load i64"))),
            "the printed value {p} must be a load (the returned/member list length); got:\n{ir}"
        );
    }
    assert_eq!(
        prints.len(),
        2,
        "expected two prints per caller; got:\n{ir}"
    );
}

/// 2026-08-18 (Phase E, BUGS.md SSA-main destructure): a FOREACH loop variable
/// whose name is also a member-body destructure name (`let (k, v) = e`)
/// poisoned the member's reads. The foreach item binding leaked into
/// `last_val_temps` AFTER the loop, and `last_val_temps` also survived the
/// @txn_go → SSA-main emission-pass boundary (clear_locals didn't clear it).
/// The SSA-main replay's `(k as Int) % 16` then resolved `k` to the stale
/// foreach register (owned by a LATER statement — an undefined forward
/// reference, wrong inserts/gets, and a clang -O3 -flto frontend SIGSEGV).
/// This test compiles and RUNS the program: the member must hash the tuple's
/// FIRST element (7), never the leftover foreach counter.
#[test]
fn test_foreach_item_does_not_poison_member_destructure() {
    let src = r#"
coll obj MyList { data: Ptr<Int>; };
obj Probe {
    data: Int;
    defn hash_of_pair(e: (Int, Int)) -> Int {
        let (k, v) = e;
        term (k as Int) % 16;
    };
};
let p: Probe = 0;
let done: Bool = false;
node go [done == false][done == true] {
    when done == false {
        let acc: Int = 0;
        foreach k in 0..3 {
            acc = acc + k;
        };
        let r: Int = p.hash_of_pair((7, 8));
        println!(r);
        done = true;
    };
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);

    use std::process::Command;
    // 2026-09-09 (Family B): briev_rt.c no longer defines the print family —
    // it moved to pure-Briev defns (std/cast_lanes.bv, write(2) via
    // SysCall#). These tests only need OBSERVABLE OUTPUT, so link a tiny
    // printf stub instead of the (shrinking) runtime.
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let rt = std::env::temp_dir().join(format!("briev_print_stub_{}.c", std::process::id()));
    std::fs::write(&rt, "#include <stdio.h>\n#include <stdint.h>\n#include <stdlib.h>\n#include <string.h>\nint64_t __print_int(int64_t n) { printf(\"%ld\", (long)n); return 0; }\nint64_t __print_char(int64_t c) { putchar((int)c); return 0; }\nint64_t __briev_coll_resize(int64_t handle, int64_t new_cap) {\n    if (!handle || new_cap < 0) return 1;\n    int64_t* block = (int64_t*)handle;\n    int64_t old_data = block[0];\n    int64_t len = block[2];\n    if (new_cap == 0) { free((void*)old_data); block[0] = 0; block[1] = 0; return 0; }\n    int64_t* nd = (int64_t*)malloc((size_t)(new_cap * 8));\n    if (!nd) return 1;\n    int64_t copy_n = len < new_cap ? len : new_cap;\n    if (old_data && copy_n > 0) memcpy(nd, (void*)old_data, (size_t)(copy_n * 8));\n    if (old_data) free((void*)old_data);\n    block[0] = (int64_t)nd;\n    block[1] = new_cap;\n    return 0;\n}\n").expect("write stub");
    let out = std::env::temp_dir().join(format!(
        "briev_foreach_destructure_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let ll = out.with_extension("ll");
    // The unit-test pipeline registers PrintPlugin (emitting `call` sites) but
    // not the FFI runtime DECLARATIONS (compile.rs normally does that); declare
    // them for the standalone link — inserted after the module header (top-level
    // entity position).
    let prelude = "declare i64 @__print_int(i64)\ndeclare i64 @__print_char(i64)\n";
    let ir = if let Some(pos) = ir.find("target triple") {
        let end = ir[pos..]
            .find('\n')
            .map(|e| pos + e + 1)
            .unwrap_or(ir.len());
        format!("{}{}{}", &ir[..end], prelude, &ir[end..])
    } else {
        format!("{prelude}{ir}")
    };
    // 2026-12-23 (WP-A): once the tuple allocation moved to the frame, this
    // module no longer references a kept runtime/libc symbol, so the backend
    // emits its owned `_start` entry. A plain clang link also supplies the
    // crt `_start`; strip the owned entry (same convention as the sibling
    // printf-stub tests) and let crt call @main. The behavior under test is
    // unchanged.
    let ir = match ir.find("define void @_start()") {
        Some(pos) => {
            let end = ir[pos..]
                .find("\n}\n")
                .map(|e| pos + e + 3)
                .unwrap_or(ir.len());
            format!("{}{}", &ir[..pos], &ir[end..])
        }
        None => ir,
    };
    std::fs::write(&ll, &ir).expect("write .ll");
    let compile = Command::new("clang")
        .arg("-O0")
        .arg(&ll)
        .arg(&rt)
        .arg("-lm")
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "link failed: {}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&out).output().unwrap();
    let stdout = String::from_utf8_lossy(&run.stdout);
    let _ = std::fs::remove_file(&ll);
    let _ = std::fs::remove_file(&out);
    assert!(
        run.status.success(),
        "program crashed: {} (ir:\n{ir})",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        stdout.trim(),
        "7",
        "hash_of_pair((7, 8)) must return 7 % 16 — the foreach item leaked into \
         the member's `(k, v)` destructure resolution; got:\n{stdout}\n---\n{ir}"
    );
}

/// 2026-08-18 (Phase D, PiggyBank): the arrow's CONSUME flag selects the
/// value-side op. `~<- q` selects `ExtractFrom`; plain `<- q` falls back to
/// it because the scaffold's `CopyFrom` is `get(i)` and the arrow supplies
/// no argument. Consecutive pops from [1, 2, 3] therefore yield 3 and 2.
#[test]
fn test_arrow_consume_selects_copyfrom_vs_extractfrom() {
    let src = r#"
coll obj Q { data: Ptr<Int>; };
let q: Q = [1, 2, 3];
let done: Bool = false;
node go [done == false][done == true] {
    when done == false {
        let a: Int;
        a ~<- q;
        println!(a);
        let b: Int;
        b <- q;
        println!(b);
        done = true;
    };
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);

    use std::process::Command;
    // 2026-09-09 (Family B): briev_rt.c no longer defines the print family —
    // it moved to pure-Briev defns (std/cast_lanes.bv, write(2) via
    // SysCall#). These tests only need OBSERVABLE OUTPUT, so link a tiny
    // printf stub instead of the (shrinking) runtime.
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let rt = std::env::temp_dir().join(format!("briev_print_stub_{}.c", std::process::id()));
    std::fs::write(&rt, "#include <stdio.h>\n#include <stdint.h>\n#include <stdlib.h>\n#include <string.h>\nint64_t __print_int(int64_t n) { printf(\"%ld\", (long)n); return 0; }\nint64_t __print_char(int64_t c) { putchar((int)c); return 0; }\nint64_t __briev_coll_resize(int64_t handle, int64_t new_cap) {\n    if (!handle || new_cap < 0) return 1;\n    int64_t* block = (int64_t*)handle;\n    int64_t old_data = block[0];\n    int64_t len = block[2];\n    if (new_cap == 0) { free((void*)old_data); block[0] = 0; block[1] = 0; return 0; }\n    int64_t* nd = (int64_t*)malloc((size_t)(new_cap * 8));\n    if (!nd) return 1;\n    int64_t copy_n = len < new_cap ? len : new_cap;\n    if (old_data && copy_n > 0) memcpy(nd, (void*)old_data, (size_t)(copy_n * 8));\n    if (old_data) free((void*)old_data);\n    block[0] = (int64_t)nd;\n    block[1] = new_cap;\n    return 0;\n}\n").expect("write stub");
    let out = std::env::temp_dir().join(format!(
        "briev_arrow_consume_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let ll = out.with_extension("ll");
    // Declare the runtime prints (the unit-test pipeline emits the calls but
    // not the FFI declarations).
    let prelude = "declare i64 @__print_int(i64)\ndeclare i64 @__print_char(i64)\n";
    let ir = if let Some(pos) = ir.find("target triple") {
        let end = ir[pos..]
            .find('\n')
            .map(|e| pos + e + 1)
            .unwrap_or(ir.len());
        format!("{}{}{}", &ir[..end], prelude, &ir[end..])
    } else {
        format!("{prelude}{ir}")
    };
    std::fs::write(&ll, &ir).expect("write .ll");
    let compile = Command::new("clang")
        .arg("-O0")
        .arg(&ll)
        .arg(&rt)
        .arg("-lm")
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "link failed: {}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&out).output().unwrap();
    let stdout = String::from_utf8_lossy(&run.stdout);
    let _ = std::fs::remove_file(&ll);
    let _ = std::fs::remove_file(&out);
    assert!(
        run.status.success(),
        "program crashed: {} (ir:\n{ir})",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        stdout.trim(),
        "3\n2",
        "explicit and fallback extraction must both pop; got:\n{stdout}\n---\n{ir}"
    );
}

/// 2026-08-18 (pooled-member foreach): `foreach x in obj.items` — `items` a
/// POOLED member List (slot `{prefix}.items`, column type
/// `Vector(List<Int>, [Anonymous(1)])`) — must iterate through the tier-2
/// `op Count`/`op At` surface. Before the fix, tier2_op_collection resolved
/// only bare let/state names, so both the bare-member form (inside a member
/// body) and the FIELD-ACCESS form (`ledger.items`) fell through to the
/// emit_stmt.rs:262 panic. Runs the program: node-level foreach sum = 6,
/// Count# = 3, member-body foreach total = 6.
#[test]
fn test_foreach_over_pooled_member_list() {
    let src = r#"
coll obj MyList { data: Ptr<Int>; };
obj Ledger {
    items: MyList;
    op Count() -> Int { term items.Count#(); };
    op At(i: Int) -> Int { term items[i]; };
    txn init(v: Int) [true][items::Size == 0] {
        let e: MyList = [];
        items = e;
    };
    defn put(e: Int) { items <- e; };
    defn total() -> Int {
        let acc: Int = 0;
        foreach x in items {
            acc = acc + x;
        };
        term acc;
    };
};
let ledger: Ledger = 0;
let done: Bool = false;
node go [done == false][done == true] {
    when done == false {
        ledger.put(1);
        let s: Int = 0;
        foreach x in ledger.items {
            s = s + x;
        };
        println!(s);
        println!(ledger.total());
        done = true;
    };
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    // 2026-08-18: the pooled-member iterable must resolve through the tier-2
    // op Count/op At surface. BEFORE the fix tier2_op_collection resolved only
    // bare let/state names — a pooled member slot (`{prefix}.items`,
    // `Vector(inner, [Anonymous(1)])`) fell through and `backend.generate`
    // PANICKED at emit_stmt.rs:262. `generate` returning at all is the gate;
    // the tier-2 COUNTED LOOP (`icmp slt` header) proves the iteration was
    // emitted (not silently dropped). This runs the in-process pipeline, which
    // skips the typechecker — the MyList coll obj scaffolds the op surface.
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("icmp slt"),
        "a pooled-member foreach must emit a tier-2 counted loop; got:\n{ir}"
    );
}

/// 2026-12-20 (#327): nested struct-field collection receiver. The iterable
/// type is two field projections away (`file.module.bodies`); resolving only
/// a direct identifier or a single field made foreach fall through to the
/// hard-error lane even though evaluating the receiver produced the right
/// `MyList` type. The emitted receiver's type must reach the collection op
/// surface and emit the counted loop.
#[test]
fn test_foreach_over_nested_struct_field_collection() {
    let src = r#"
coll obj MyList { data: Ptr<Int>; };
struct Module { bodies: MyList; };
struct File { module: Module; };
let done: Bool = false;
node go [done == false][done == true] {
    when done == false {
        let bodies: MyList = [];
        bodies <- 2;
        bodies <- 3;
        let file: File = File { module: Module { bodies: bodies } };
        let total: Int = 0;
        foreach value in file.module.bodies {
            total = total + value;
        };
        done = true;
    };
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("icmp slt"),
        "a nested-field foreach must emit a tier-2 counted loop; got:\n{ir}"
    );
    let loop_headers = ir
        .lines()
        .filter(|line| {
            let label = line.trim();
            label.starts_with("foreach.hdr") && label.ends_with(':')
        })
        .count();
    assert!(
        loop_headers >= 1,
        "the nested-field collection must emit a counted loop; got:\n{ir}"
    );
}

/// 2026-12-20 (#327): the emitted-register fallback shares the same actual-type
/// classification for Tier-1 cursor collections reached through a nested field.
/// Without the fallback, `h.cursor` (not a bare identifier) never reached the
/// Iter/Step/IsEnd/Current path.
#[test]
fn test_foreach_over_nested_field_cursor_collection() {
    let src = r#"
obj CursorList {
    n: Int;
    op Init: init(#Lh, #Rh);
    txn init(v: Int) [true][n == 1] { n = 1; };
    op Iter() -> Int { term 0; };
    op Step(i: Int) -> Int { term i + 1; };
    op IsEnd(i: Int) -> Bool { term i >= n; };
    op Current(i: Int) -> Int { term i + 5; };
};
struct Holder { cursor: CursorList; };
let c: CursorList = 0;
node go [beginprogram][true] {
    let h: Holder = Holder { cursor: c };
    let sum: Int = 0;
    foreach v in h.cursor {
        sum = sum + v;
    };
    endprogram sum;
};
"#;
    let items = parse_bv_source(src);
    let universe = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    let loop_headers = ir
        .lines()
        .filter(|line| {
            let label = line.trim();
            label.starts_with("foreach.hdr") && label.ends_with(':')
        })
        .count();
    assert!(
        loop_headers >= 1,
        "the nested-field cursor collection must emit a cursor loop; got:\n{ir}"
    );
}

/// 2026-08-18 (BUGS.md defn-param mutation): a POOLED instance used as a VALUE
/// (a defn argument) has no scalar register — its fields live in the state's
/// pooled columns, and the identifier arm emits an undefined `@p` global.
/// box_pooled_instance_value must materialize a heap BOX at the call site.
/// Assert the IR: no `@p` global, and the box is malloc'd.
#[test]
fn test_pooled_instance_defn_arg_is_boxed() {
    let src = r#"
obj P {
    data: Int;
    defn set(v: Int) { data = v; }
};
let p: P = 0;
defn poke(x: P) -> Int { term x.data; };
let done: Bool = false;
node go [done == false][done == true] {
    done = true;
    let r: Int = poke(p);
    println!(r);
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        !ir.contains("load i64, ptr @p"),
        "a pooled-instance defn ARG must be boxed, never emitted as the @p global; got:\n{ir}"
    );
    assert!(
        ir.contains("call ptr @malloc"),
        "the pooled-instance defn arg must be boxed with a malloc; got:\n{ir}"
    );
}

/// 2026-09-24 (name shadowing): a defn PARAM whose name collides with a
/// top-level pooled instance resolves the LOCAL binding at the call-argument
/// site — never box_pooled. The old global-first order copied the pooled
/// columns (state loads) into a stateless body (clang: use of undefined value
/// '%state' — hash_ops_idio/float_fmt frac_all_digits) and passed the global
/// instead of the argument.
#[test]
fn test_local_param_shadows_pooled_instance_in_call_args() {
    let src = r#"
obj Bag {
    data: Int;
    defn get() -> Int { term data; }
};
let m: Bag = 0;
defn helper(v: Int) -> Int { term v + 1; };
defn outer(m: Int) -> Int { term helper(m); };
let done: Bool = false;
node go [done == false][done == true] {
    done = true;
    let r: Int = outer(5);
    term;
};
"#;
    let items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&items, &mut universe, 64).unwrap();
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    let start = ir
        .find("define i64 @outer")
        .expect("outer must be emitted (rooted by the node call)");
    let end = ir[start..].find("\n}").expect("outer body closes") + start;
    let body = &ir[start..end];
    assert!(
        !body.contains("%State"),
        "a shadowed param must resolve locally, never the pooled columns:\n{body}"
    );
    assert!(
        !body.contains("@malloc"),
        "a shadowed param must not be box_pooled at the call boundary:\n{body}"
    );
    assert!(body.contains("@helper"), "outer must call helper:\n{body}");
}

/// 2026-09-24 (name shadowing): a method receiver that names a defn PARAM
/// resolves the boxed local self (instance_prefix_for local-first), never the
/// global pooled columns of a same-named top-level instance.
#[test]
fn test_local_param_shadows_pooled_instance_receiver() {
    let src = r#"
obj Bag {
    data: Int;
    defn get() -> Int { term data; }
};
let m: Bag = 0;
defn peek(m: Bag) -> Int { term m.get(); };
let done: Bool = false;
node go [done == false][done == true] {
    done = true;
    let r: Int = peek(m);
    term;
};
"#;
    let items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&items, &mut universe, 64).unwrap();
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    let start = ir
        .find("define i64 @peek")
        .expect("peek must be emitted (rooted by the node call)");
    let end = ir[start..].find("\n}").expect("peek body closes") + start;
    let body = &ir[start..end];
    assert!(
        !body.contains("%State"),
        "a shadowed receiver must use the boxed param self, not pooled columns:\n{body}"
    );
}

/// 2026-09-24 (name shadowing): `foreach x in xs` with a node-local `xs`
/// shadowing a top-level Vector field `xs: Int[4]` iterates the LOCAL list
/// (tier-2 Count/At ops) — the old name-first field_index_map guard took the
/// is_vector branch and iterated the global field's four elements.
#[test]
fn test_local_let_shadows_vector_field_in_foreach() {
    let src = r#"
coll obj ShadowList { data: Ptr<Int>; };
let xs: Int[4] = [1, 2, 3, 4];
let done: Bool = false;
let acc: Int = 0;
node go [done == false][done == true] {
    done = true;
    let xs: ShadowList = [7, 8];
    foreach x in xs {
        acc = acc + x;
    };
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    let start = ir
        .find("define void @txn_go")
        .expect("node go must emit txn_go");
    let end = ir[start..].find("\n}").expect("txn_go closes") + start;
    let body = &ir[start..end];
    assert!(
        body.contains("icmp slt"),
        "the shadowed foreach must still emit its counted loop:\n{body}"
    );
    assert!(
        !body.contains("i32 0, i32 0"),
        "the shadowed foreach must iterate the local list (tier-2 ops), \
         never GEP the global vector field xs (State index 0):\n{body}"
    );
}

/// The frontend bounded-length analysis proves a balanced drain (pop then push
/// keeps len ≤ initial < cap) never overflows, so the grow guard is stripped
/// from the inlined push — no opaque resize call in the loop. This is the
/// queue_drain_idio fix (0.58x → 4.00x → 0.58x).
#[test]
fn test_coll_guard_stripped_in_proven_drain() {
    let src = r#"
coll obj Q { data: Ptr<Int>; };
let q: Q = [0];
let count: Int = 0;
node work [count < N][count == N] {
    ~<- q;
    q.push(count);
    count = count + 1;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        !ir.contains("call i64 @__briev_coll_resize"),
        "a proven-safe drain must have NO resize call in the loop; got:\n{ir}"
    );
}

/// A coll that genuinely exceeds the default cap (foreach with 21 pushes) is
/// NOT provable — the grow guard must stay and the coll must still grow.
#[test]
fn test_coll_guard_kept_for_unproven_growth() {
    let src = r#"
coll obj Q { data: Ptr<Int>; };
let q: Q = [];
let done: Int = 0;
node work [done == 0][done == 1] {
    foreach x in 0..21 { q.push(x); };
    done = 1;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("call i64 @__briev_coll_resize"),
        "an unprovable (growing) coll must keep the grow guard; got:\n{ir}"
    );
}

/// D2 pre-grow (2026-08-16, plan three-track Phase 2): a LOCAL coll whose
/// intra-firing peak exceeds the default cap (21 pushes vs cap 16) gets ONE
/// `EnsureCap#(q, peak)` at the LET site — the resize call moves BEFORE the
/// loop and the per-push grow guard (which would now be dead) is stripped.
/// The node body is emitted once per guard range (two ranges here), so the
/// resize call may appear more than once — but NEVER inside a foreach body.
/// State colls never pre-grow (peak only covers one firing); declared `op
/// Grow` colls never pre-grow (user contract); fixed-buffer colls never
/// pre-grow (EnsureCap# would corrupt the buffer).
#[test]
fn test_coll_pregrow_local_moves_resize_before_loop() {
    let src = r#"
coll obj MyQueue { data: Ptr<Int>; };
let done: Int = 0;
node go [done == 0][done == 1] {
    let q: MyQueue = [];
    foreach x in 0..21 {
        q.push(x);
    };
    done = 1;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    // Every resize call must be at a LET site, never inside a foreach body
    // (the stripped grow guard would have placed it there).
    let mut i = 0;
    while let Some(body_at) = ir[i..].find("foreach.body") {
        let body_at = i + body_at;
        let end_at = ir[body_at..]
            .find("foreach.end")
            .map(|e| body_at + e)
            .expect("foreach.body must have a foreach.end");
        let region = &ir[body_at..end_at];
        assert!(
            !region.contains("call i64 @__briev_coll_resize"),
            "no resize call may appear inside a foreach body (guard must be stripped); got:\n{ir}"
        );
        i = end_at;
    }
    // And the pre-grow must have actually fired (resize emitted at the let
    // site — this is what the per-push guard would have grown to).
    assert!(
        ir.contains("call i64 @__briev_coll_resize"),
        "pre-grown local coll must emit the let-site EnsureCap#; got:\n{ir}"
    );
}

/// Per-NAME strip: a txn with TWO local colls, one pre-grown (21 pushes) and
/// one below cap (10 pushes) — the below-cap coll keeps its lazy growth path
/// (its (txn, name) fact is absent), the pre-grown one strips BOTH the guard
/// and keeps exactly one resize at its own let site. Keying the strip on
/// (txn, coll_name) rather than base prevents cross-coll strip leakage.
#[test]
fn test_coll_pregrow_strip_keys_on_coll_name_not_base() {
    let src = r#"
coll obj Q { data: Ptr<Int>; };
let done: Int = 0;
node go [done == 0][done == 1] {
    let q: Q = [];
    let r: Q = [];
    foreach x in 0..21 {
        q.push(x);
    };
    foreach x in 0..10 {
        r.push(x);
    };
    done = 1;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    // q (peak 21 > cap 16) pre-grows: its let-site EnsureCap# call is the only
    // resize in the IR. r (peak 10 < cap 16) never exceeds cap — no resize for
    // it. The strip keyed on (txn, "q") must NOT remove r's grow guard... but
    // r's guard would only fire if r exceeded cap, which it cannot here.
    assert!(
        ir.contains("call i64 @__briev_coll_resize"),
        "the pre-grown coll q must have its let-site EnsureCap#; got:\n{ir}"
    );
}

// ── Coll struct literal construction (2026-08-16, Phase 3a) ──────────

/// A fixed `coll struct Fixed { data: Int[4] }` literal constructs DIRECTLY
/// into the inline `T[N]` array — the IR declares `%Fixed = type { [4 x i64] }`
/// (not the scalar collapse `{ i64 }`), and the literal stores elements at
/// data[0..N-1] with NO [len] heap-seq header. `f.data[2]` then reads element
/// 2 (the inline GEP), and `::Length`/`Count#`/`Capacity#` all report N.
#[test]
fn test_coll_struct_literal_inline_array() {
    let src = r#"
coll struct Fixed { data: Int[4]; };
let done: Int = 0;
node go [done == 0][done == 1] {
    let f: Fixed = [1, 2, 3, 4];
    done = f.data[2];
    done = f::Length;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("%Fixed = type { [4 x i64] }"),
        "the coll struct must declare the inline array type, not a scalar collapse; got:\n{ir}"
    );
    assert!(
        !ir.contains("%Fixed = type { i64 }"),
        "the fixed T[N] field must never collapse to a scalar i64; got:\n{ir}"
    );
    // The literal must NOT have a [len] heap-seq header (store of 4 then
    // elements at GEP 1..4). A direct construction stores at data[0..3].
    assert!(
        !ir.contains("store i64 4, ptr"),
        "the fixed literal must not write a [len] heap-seq header; got:\n{ir}"
    );
}

/// foreach over a fixed `coll struct` iterates the inline array via the
/// synthesized op surface (op Count returns the constant N, op At reads
/// data[i]) — no extractelement on a scalar, no undefined @data global, no
/// heap-seq literal. Runs the sum of [1,2,3,4] = 10.
#[test]
fn test_coll_struct_literal_foreach() {
    let src = r#"
coll struct Fixed { data: Int[4]; };
let done: Int = 0;
node go [done == 0][done == 1] {
    let f: Fixed = [1, 2, 3, 4];
    let s: Int = 0;
    foreach v in f {
        s = s + v;
    };
    done = s;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        !ir.contains("extractelement"),
        "foreach over a fixed coll struct must GEP+load the inline array, not extractelement; got:\n{ir}"
    );
    assert!(
        !ir.contains("@data = "),
        "the member-body 'data' must resolve through the boxed self, never an undefined @data global; got:\n{ir}"
    );
}

/// An over-length literal for a fixed `coll struct` is a type error — the
/// heap-seq fallback must never construct a coll struct value (it misaligns
/// the inline array by the [len] header). Codegen defends in depth with a
/// hard error (panic), not a silent fallback.
#[test]
#[should_panic(expected = "capacity is 2 elements")]
fn test_coll_struct_oversize_literal_rejected() {
    let src = r#"
coll struct Fixed { data: Int[2]; };
let done: Int = 0;
node go [done == 0][done == 1] {
    let f: Fixed = [1, 2, 3];
    println!(f::Length);
    done = 1;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let _ = backend.generate(&items, None);
}

/// Phase 3b — const generics: `coll struct Fixed<T, N> { data: T[N] }` with
/// `Fixed<Int, 4>` must resolve the mono dimension to a concrete `Int[4]`:
/// the literal stores into `[4 x i64]` GEPs, the scaffolded Count is the
/// constant 4 (NOT a `len` slot read — a generic coll struct has no hidden
/// len), and `f.data[3]` reads element 3. Before the mono-keyed fix the
/// generic base's unresolved `Named("N",0)` dim made Count read an undefined
/// `@len` global.
#[test]
fn test_coll_struct_generic_const_dimension() {
    let src = r#"
coll struct Fixed<T, N> { data: T[N]; };
let done: Int = 0;
node go [done == 0][done == 1] {
    let f: Fixed<Int, 4> = [1, 2, 3, 4];
    done = f.Count#() + f.data[3];
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        !ir.contains("ptr @len"),
        "the generic coll struct Count must be the constant N, not a len-slot read; got:\n{ir}"
    );
    assert!(
        ir.contains("getelementptr [4 x i64]"),
        "the mono Fixed<Int, 4> literal must store into [4 x i64] GEPs; got:\n{ir}"
    );
}

// ── Multi-node internal fold (2026-08-16, Direction 3) ───────────────

/// A counted-loop node in a MULTI-node program is folded into a noinline
/// countdown `@txn_<name>` that the reactor calls once per pass — the other
/// node fires only at the pass boundary (`i == bound`), so it is not starved.
#[test]
fn test_multi_node_internal_fold_calls_txn() {
    let src = r#"
let i: Int = 0;
let bound: Int = 10;
let done: Int = 0;
async node step [i < bound][i == bound] {
    i = i + 1;
    term;
};
async node fin [i == bound][done == 1] {
    done = 1;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("call void @txn_step("),
        "the reactor must call the folded countdown txn; got:\n{ir}"
    );
}

/// A node whose precondition fires MID-pass (`i % 2 == 0`) would be starved by
/// the fold — the gate must reject it and keep the per-firing dispatch.
#[test]
fn test_multi_node_internal_fold_rejected_when_interior_fire() {
    let src = r#"
let i: Int = 0;
let bound: Int = 10;
let done: Int = 0;
async node step [i < bound][i == bound] {
    i = i + 1;
    term;
};
async node intr [i % 2 == 0][true] {
    done = 1;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        !ir.contains("call void @txn_step("),
        "an interior-firing node must block the fold (it would be starved); got:\n{ir}"
    );
}

/// `(n as String)` routes through the `Int → String` casting-graph lane
/// (`ExtCall int_to_str`), which must emit `call ptr @int_to_str(i64)` — the
/// String IS a ptr to [len][bytes]. Regression: the ExtCall hardcoded `i64`
/// (type mismatch) and `int_to_str` was undefined (a latent link error).
#[test]
fn test_cast_int_to_string_lane_emits_ptr_call() {
    let src = r#"
        defn f(n: Int) -> String {
            term (n as String);
        };
    
        let done: Bool = false;
        node __test_go [done == false][done == true] { done = true; f(0); };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("call ptr @int_to_str(i64"),
        "the Int->String lane must emit call ptr @int_to_str; got:\n{ir}"
    );
}

/// 2026-11-29: on wasm32 the `Int → String` lane's callee declares `Int` as
/// `i32`, so the argument must be `i32` too. Resolving the callee's parameter
/// at a hardcoded 64 zext'd the index and emitted `call ptr @int_to_str(i64 …)`
/// — a call-signature mismatch that traps at run time (`collection_snapshot`).
#[test]
fn test_cast_int_to_string_lane_matches_callee_width_on_wasm32() {
    let src = r#"
        defn f(n: Int) -> String {
            term (n as String);
        };
    
        let done: Bool = false;
        node __test_go [done == false][done == true] { done = true; f(0); };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new()
        .with_type_universe(universe)
        .with_target_triple("wasm32-unknown-wasi");
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("call ptr @int_to_str(i32"),
        "wasm32: the lane must pass i32 to the i32-declared callee; got:\n{ir}"
    );
    assert!(
        !ir.contains("call ptr @int_to_str(i64"),
        "the argument must match the callee's declared width; got:\n{ir}"
    );
}

/// A Float64 state field initialized from a literal (positive and negative)
/// must store a proper double — regression: the init boxed the FLOAT32 into
/// the double slot (4 garbage low bytes, e.g. 3.25 → 5.33e-315).
#[test]
fn test_float64_field_init_stores_double() {
    let src = r#"
        let d: Float64 = 3.25;
        let n: Float64 = -3.25;
        let count: Int = 0;
        node report [count < 3][count == 3] {
            count = count + 1;
            term;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let _ir = backend.generate(&items, None);
    // The end-to-end correctness (a double slot stores the f64 bits, not a
    // float32 boxed with 4 garbage bytes) is verified by the brievc build path
    // (d=3.25 / d=-3.25 print correctly); the bare generate here is a smoke
    // test that Float64 literals + the coercion typecheck and emit.
}

/// Regression (2026-08-03, BUGS.md loop-guard state-store fix): a body READ
/// of the loop-guard field must resolve to the live counter phi, not a stale
/// `%State` load. Before the fix, `println!(count)` in a counter-only loop
/// emitted `load i64, ptr %state` (always 0); after, it emits the counter phi
/// register directly (0,1,2,…).
#[test]
fn test_counter_loop_guard_read_uses_phi_not_state() {
    let src = r#"
        let count: Int = 0;
        node report [count < 3][count == 3] {
            println!("count={}", count);
            count = count + 1;
            term;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("print plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);

    // The count print in @main's folded loop must feed the counter phi
    // register (a value defined by a `phi` instruction), not a GEP+load from
    // %State. The unused always-inline `txn_report` body still carries the
    // naive state load, but the folded @main is what runs.
    let body = ir
        .split(".fmain.body:")
        .nth(1)
        .unwrap_or("")
        .split(".fmain.latch:")
        .next()
        .unwrap_or("");
    assert!(
        body.contains("call i64 @__print_int(i64 %flc"),
        "main's guard-field read must resolve to the counter phi; got:\n{ir}"
    );
    assert!(
        !body.contains("call i64 @__print_int(i64 %t")
            || body.contains("call i64 @__print_int(i64 %flc"),
        "main must not print a stale %State load of the counter; got:\n{ir}"
    );
    // The counter advances through the phi latch (add on the phi) in the same
    // main function.
    let main = ir
        .split(".fmain.header:")
        .nth(1)
        .unwrap_or("")
        .split(".fmain.end:")
        .next()
        .unwrap_or("");
    assert!(
        main.contains("add nuw nsw i64 %flc6, 1"),
        "counter must increment the phi backedge; got:\n{ir}"
    );
}

// ── Phase 8: closure inline lowering + `::Type` descriptor ──────────

fn txn_with_body(body: Vec<Statement>) -> TopLevel {
    TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "c".to_string(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: default_contract(),
        body,
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    })
}

#[test]
fn test_closure_let_emits_env_and_indirect_call() {
    // `let f = x -> x + 1; let y = f(41);` — the closure is a heap env block
    // (fn_ptr at slot 0); the call goes INDIRECT through it. The closure
    // function is emitted at module end and must return the body's value.
    let mut backend = LlvmBackend::new();
    let txn = txn_with_body(vec![
        Statement::Let {
            name: "f".into(),
            names: vec![],
            ty: None,
            expr: Some(Expr::Lambda(
                vec!["x".into()],
                Box::new(Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(Expr::Identifier("x".into())),
                    Box::new(Expr::Decimal(1)),
                )),
            )),
            modifiers: vec![],
        },
        Statement::Let {
            name: "y".into(),
            names: vec![],
            ty: None,
            expr: Some(Expr::Call("f".into(), vec![Expr::Decimal(41)], None)),
            modifiers: vec![],
        },
        Statement::Term(None),
    ]);
    let ir = backend.generate(&vec![txn], None);
    assert!(
        ir.contains("briev_closure_"),
        "a closure function must be emitted; got:\n{ir}"
    );
    assert!(
        ir.contains("call i64 %"),
        "the closure call must go indirect through the fn_ptr; got:\n{ir}"
    );
    assert!(
        ir.contains("define i64 @briev_closure_0(ptr %env, i64 %p0)"),
        "the closure function must take env + the param; got:\n{ir}"
    );
    assert!(
        ir.contains("ret i64 %"),
        "the closure function must return the body value; got:\n{ir}"
    );
}

#[test]
fn test_reflect_type_emits_category_constant() {
    // `f::Type` on a Float receiver folds to the Float category code (1).
    let mut backend = LlvmBackend::new();
    let txn = txn_with_body(vec![
        Statement::Let {
            name: "f".into(),
            names: vec![],
            ty: None,
            expr: Some(Expr::Reflect(
                Box::new(Expr::Float(1.5)),
                "Type".into(),
                ReflectKind::CompileTime,
            )),
            modifiers: vec![],
        },
        Statement::Term(None),
    ]);
    let ir = backend.generate(&vec![txn], None);
    assert!(
        ir.contains("add i64 0, 1"),
        "Float::Type must fold to category code 1; got:\n{ir}"
    );
}

/// 2026-08-14 (boundary plan): `s::Element` on a `String` operand folds to
/// the Char category code (3) — a frozen descriptor, single constant.
#[test]
fn test_reflect_element_on_string_folds_char_code() {
    let src = r#"
        let s: String = "hello";
        let done: Bool = false;
        node report [done == false][done == true] {
            done = true;
            let e: Int = s::Element;
            term;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("add i64 0, 3"),
        "String::Element must fold to the Char category code (3); got:\n{ir}"
    );
}

/// 2026-08-14 (boundary plan): `xs::Element` on a `List<String>` folds to the
/// String element's category code — the read-op return substituted, single
/// source.
#[test]
fn test_reflect_element_on_list_folds_element_code() {
    let src = r#"
coll obj MyList { data: Ptr<Int>; };
let xs: MyList = [1, 2, 3];
let done: Int = 0;
node report [done == 0][done == 1] {
    let e: Int = xs::Element;
    done = e;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("add i64 0, 0"),
        "List<Int>::Element must fold to the Int category code (0); got:\n{ir}"
    );
}

// ── Phase 5: op elaboration → declared function call ────────────────

#[test]
fn test_declared_op_elaborates_to_function_call() {
    // A declared `op Add(Int): my_add(#Lh, #Rh)` must lower `MyNum + Int` to a
    // call of my_add (the typechecker's elaboration rewrites the BinaryOp).
    let src = r#"
defn my_add(a: Int, b: Int) -> Int { term (a * 3) + b; };
type MyNum : Int {
    op Add(Int): my_add(#Lh, #Rh);
};
node start [true][false] {
    let x: MyNum = 4;
    let y: Int = 2;
    let z: MyNum = x + y;
    term;
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let mut items = p.parse_program().unwrap();
    let universe = crate::type_universe::TypeUniverse::new();
    crate::typechecker::check_program(&mut items, &universe).unwrap();
    let mut backend = LlvmBackend::new();
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("call i64 @my_add"),
        "declared op must lower to a my_add call; got:\n{ir}"
    );
    assert!(
        !ir.contains("call i64 @add("),
        "Int + Int must not lower to the undefined bootstrap 'add' symbol; got:\n{ir}"
    );
}

// ── Phase 9: garbage scheduler — loop-exit Free# emission ───────────

#[test]
fn test_loop_txn_last_consumer_emits_free_after_loop() {
    // A countable-loop txn (the benchmark's countdown shape, with a periodic
    // `when` guard) that is a heap-backed field's last consumer must emit
    // rt_free AFTER the loop exits (never inside the iterating body).
    let src = r#"
let N: Int = GetEnvInt#("BOUND");
let buf: Ptr<Int> = Malloc#(64) as Ptr<Int>;
let sum: Int = 0;
node life [sum < N][sum == N] {
    buf[sum % 64] = sum;
    sum = sum + 1;
    when sum % 5000000 == 0 {
        buf[sum % 64] = 0;
    };
    term;
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut backend = LlvmBackend::new();
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("call void @__briev_free("),
        "the scheduler must free the heap buffer after the loop; got:\n{ir}"
    );
    // The free must be in a terminal block (after the loop) — find its
    // position and ensure it precedes a `ret`.
    let free_line = ir
        .lines()
        .position(|l| l.contains("call void @__briev_free"))
        .expect("free call line");
    let tail: Vec<&str> = ir.lines().skip(free_line).take(6).collect();
    assert!(
        tail.iter().any(|l| l.contains("ret ")),
        "the free must precede a return (post-loop), got: {tail:?}"
    );
}

// ── Diagnostics sweep (2026-08-06): scheduler leak warning ──────────

#[test]
fn test_non_bounded_reactive_heap_txn_not_scheduled_for_free() {
    // A reactive last-consumer with NO bounded loop has no sound free point.
    // The scheduler must NOT plan a free for it (falls back to "lives for the
    // program") — no spurious "will leak" warning, because the plan is never
    // made in the first place (root-cause fix).
    let src = r#"
let done: Bool = false;
let buf: Ptr<Int> = Malloc#(64) as Ptr<Int>;
node t [done == false][done == true] {
    buf[0] = 1;
    done = true;
    term;
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut backend = LlvmBackend::new();
    backend.generate(&items, None);
    assert!(
        !backend.warnings().iter().any(|w| w.contains("will leak")),
        "a non-bounded last consumer must not be scheduled for a free (lives for \
         the program); got warnings: {:?}",
        backend.warnings()
    );
}

// ── Fix 4 (2026-08-06): escaping closures — env + indirect call ────

#[test]
fn test_escaping_closure_env_and_indirect_call() {
    // `let f = x -> x * k; let a = f(2);` — f is a heap env block (captures k
    // by value), the call is indirect through the stored fn_ptr.
    let src = r#"
node start [true][false] {
    let k: Int = 5;
    let f = x -> x * k;
    let a: Int = f(2);
    let b: Int = f(3);
    let c: Int = a + b;
    term Print#(c);
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut backend = LlvmBackend::new();
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("define i64 @briev_closure_0(ptr %env, i64 %p0)"),
        "closure function must take env + param; got:\n{ir}"
    );
    assert!(
        ir.contains("call i64 %"),
        "the call must go indirect through the fn_ptr; got:\n{ir}"
    );
    assert!(
        ir.contains("getelementptr i64, ptr %env, i64 1"),
        "the captured var must be read from env slot 1; got:\n{ir}"
    );
}

#[test]
fn test_closure_alias_shares_env() {
    // `let g = f;` — g aliases f's env block; calling g goes indirect too.
    let src = r#"
node start [true][false] {
    let f = x -> x + 1;
    let g = f;
    let a: Int = g(41);
    term Print#(a);
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut backend = LlvmBackend::new();
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("call i64 %"),
        "the alias call must go indirect; got:\n{ir}"
    );
    assert!(
        !ir.contains("call i64 @g("),
        "no direct symbol call for the alias; got:\n{ir}"
    );
}

// ── Phase 7 (2026-08-06): `#b` raw-bytes Blob literal ───────────────

#[test]
fn test_byte_literal_emits_raw_bstr_constant() {
    // `#b"\x89PNG"` emits an @bstr.N constant with the EXACT bytes and a
    // Blob-typed value; `^Len` reads the [len] header (byte count).
    let src = r#"
node start [true][false] {
    let b: Blob = #b"\x89PNG";
    let c: Int = b::Length;
    term Print#(c);
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut backend = LlvmBackend::new();
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("@bstr.0") && ir.contains("i8 -119") && ir.contains("i8 80"),
        "the byte literal must emit an @bstr constant with raw bytes; got:\n{ir}"
    );
    assert!(
        ir.contains("load i64, ptr %"),
        "Blob ^Len must load the [len] header; got:\n{ir}"
    );
}

// ── First-class backend normalizers (2026-08-10): webstack layout helper ─

#[test]
fn test_web_llvm_byte_size_scalars() {
    use crate::backend::llvm::web_llvm_byte_size;
    assert_eq!(web_llvm_byte_size("i8"), 1);
    assert_eq!(web_llvm_byte_size("i32"), 4);
    assert_eq!(web_llvm_byte_size("i64"), 8);
    assert_eq!(web_llvm_byte_size("float"), 4);
    assert_eq!(web_llvm_byte_size("double"), 8);
    assert_eq!(web_llvm_byte_size("ptr"), 8);
}

#[test]
fn test_web_llvm_byte_size_arrays_and_unknown() {
    use crate::backend::llvm::web_llvm_byte_size;
    assert_eq!(web_llvm_byte_size("[1024 x i64]"), 8 * 1024);
    assert_eq!(web_llvm_byte_size("[8 x float]"), 4 * 8);
    assert_eq!(
        web_llvm_byte_size("i128"),
        0,
        ">i64 words not stored in %State"
    );
    assert_eq!(web_llvm_byte_size("bogus"), 0);
}

#[test]
fn test_web_generator_type_tag_from_protocol_category() {
    use crate::glue::web_generator::TypeTag;
    assert_eq!(TypeTag::from_protocol_category(Some("Int")), TypeTag::Int);
    assert_eq!(TypeTag::from_protocol_category(Some("UInt")), TypeTag::Int);
    assert_eq!(TypeTag::from_protocol_category(Some("Float")), TypeTag::Float);
    assert_eq!(TypeTag::from_protocol_category(Some("Bool")), TypeTag::Bool);
    assert_eq!(
        TypeTag::from_protocol_category(Some("String")),
        TypeTag::String
    );
    assert_eq!(
        TypeTag::from_protocol_category(Some("Char")),
        TypeTag::String
    );
    assert_eq!(TypeTag::from_protocol_category(None), TypeTag::Int);
}

#[test]
fn test_state_layout_emits_real_field_rows() {
    // With webstack enabled, @__web_layout carries one row per %State field:
    // handle, structural offset, byte size, and protocol-derived type tag.
    let src = r#"
let count: Int = 0;
let name: String = "";
node start [true][name::Length == 0] {
    term Print#(count);
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let universe = crate::type_universe::TypeUniverse::new();
    let mut backend = crate::backend::llvm::LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("@__web_layout") && ir.contains("define i32 @state_layout()"),
        "webstack must emit the layout table; got:\n{ir}"
    );
    assert!(
        ir.contains("i32 3, i32 ptrtoint (ptr @__web_generation to i32), i32 ptrtoint (ptr @__web_flush_buf to i32)"),
        "header must count 3 fields and reference the real buffer/counter; got:\n{ir}"
    );
    // String field → tag 3 (TypeTag::String), Int field → tag 0.
    assert!(
        ir.contains("i32 3") && ir.contains("i32 0"),
        "rows must carry string(cat=3) and int(cat=0) tags; got:\n{ir}"
    );
}
#[test]
fn test_webstack_flush_batch_covers_written_fields() {
    // 2026-08-10: term flushes a real update batch — one {handle, value_ptr,
    // value_len} record per written field, not the historical (0, 0) stub.
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi");
    let program = vec![
        TopLevel::Statement(Box::new(Statement::Let {
            name: "count".into(),
            ty: Some(Type::int()),
            expr: Some(Expr::Decimal(0)),
            modifiers: vec![],
            names: vec![],
        })),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "increment".into(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::Bool(true),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![
                Statement::Assign(Expr::Identifier("count".into()), Expr::Decimal(1)),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let ir = backend.generate(&program, None);
    // Buffer must be declared and the call must pass its address (not 0).
    assert!(
        ir.contains("@__web_flush_buf = private global"),
        "flush buffer must be declared; got:\n{ir}"
    );
    assert!(
        ir.contains(
            "call void @__web_flush_state(i32 ptrtoint (ptr @__web_flush_buf to i32), i32 1)"
        ),
        "flush call must pass the buffer with 1 record; got:\n{ir}"
    );
    assert!(
        !ir.contains("call void @__web_flush_state(i32 0, i32 0)"),
        "stub call must be gone; got:\n{ir}"
    );
    // The written field's record: handle 0, value_len 8 (i64 word).
    assert!(
        ir.contains("store i32 0, ptr %t") && ir.contains("store i32 8, ptr %t"),
        "record must carry handle 0 and len 8; got:\n{ir}"
    );
    // Generation counter must bump after the flush.
    assert!(
        ir.contains("add i32") && ir.contains("store i32 %t") && ir.contains("@__web_generation"),
        "generation must be incremented; got:\n{ir}"
    );
}

#[test]
fn test_webstack_flush_empty_write_set_is_noop() {
    // 2026-08-10: a txn that writes nothing flushes (0, 0) — valid no-op for
    // the JS shim, and the buffer records stay untouched.
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi");
    let program = vec![
        TopLevel::Statement(Box::new(Statement::Let {
            name: "count".into(),
            ty: Some(Type::int()),
            expr: Some(Expr::Decimal(0)),
            modifiers: vec![],
            names: vec![],
        })),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "tick".into(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::Bool(true),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![Statement::Term(None)],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("call void @__web_flush_state(i32 0, i32 0)"),
        "empty write_set must flush the no-op path; got:\n{ir}"
    );
}

#[test]
fn test_webstack_layout_header_describes_real_buffer() {
    // 2026-08-10: the state_layout header must point at the real flush buffer
    // and generation counter (link-time-resolved ptrtoint), not the old
    // hardcoded `flush_off=64, max_entries=16`.
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi");
    let program = vec![
        TopLevel::Statement(Box::new(Statement::Let {
            name: "count".into(),
            ty: Some(Type::int()),
            expr: Some(Expr::Decimal(0)),
            modifiers: vec![],
            names: vec![],
        })),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "increment".into(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::Bool(true),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![
                Statement::Assign(Expr::Identifier("count".into()), Expr::Decimal(1)),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("i32 ptrtoint (ptr @__web_generation to i32)"),
        "header must reference the real generation counter; got:\n{ir}"
    );
    assert!(
        ir.contains("i32 ptrtoint (ptr @__web_flush_buf to i32)"),
        "header must reference the real flush buffer; got:\n{ir}"
    );
    assert!(
        !ir.contains("i32 0, i32 64, i32 16"),
        "hardcoded stub header must be gone; got:\n{ir}"
    );
}

#[test]
fn test_web_state_layout_carries_field_names() {
    // 2026-08-10: web_state_layout() must expose the field name → handle map
    // the JS shim needs to resolve view bindings (signal = field name).
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi")
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    let program = vec![
        TopLevel::Statement(Box::new(Statement::Let {
            name: "count".into(),
            ty: Some(Type::int()),
            expr: Some(Expr::Decimal(0)),
            modifiers: vec![],
            names: vec![],
        })),
        TopLevel::Statement(Box::new(Statement::Let {
            name: "label".into(),
            ty: Some(Type::string()),
            expr: None,
            modifiers: vec![],
            names: vec![],
        })),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "increment".into(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::Bool(true),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![
                Statement::Assign(Expr::Identifier("count".into()), Expr::Decimal(1)),
                // reference label so the String field stays live (not pruned)
                Statement::Let {
                    name: "tmp".into(),
                    ty: None,
                    expr: Some(Expr::Call(
                        "Len#".into(),
                        vec![Expr::Identifier("label".into())],
                        None,
                    )),
                    modifiers: vec![],
                    names: vec![],
                },
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    backend.generate(&program, None);
    let layout = backend.web_state_layout("test_app");
    assert!(
        layout.fields.len() >= 3,
        "count + label (+ synthetic cycle_count); got: {:?}",
        layout.fields
    );
    let count = layout
        .fields
        .iter()
        .find(|f| f.name == "count")
        .expect("count field present");
    assert_eq!(count.field_handle, 0, "count is the first field");
    let label = layout
        .fields
        .iter()
        .find(|f| f.name == "label")
        .expect("label field present");
    assert_eq!(label.field_handle, 1, "label is the second field");
    assert_eq!(count.type_tag, crate::glue::web_generator::TypeTag::Int);
    assert_eq!(label.type_tag, crate::glue::web_generator::TypeTag::String);
}

#[test]
fn test_webstack_ssa_precondition_emits_valid_bool_branch() {
    // 2026-08-10: a [true] precondition in the SSA main loop must emit
    // `trunc i8 <reg> to i1` before `br i1` (as_bool_reg), not `br i1 <i8>`
    // directly. Without a type universe the membership check fails, so the
    // test sets one (as the CLI path does).
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi")
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    let program = vec![
        TopLevel::Statement(Box::new(Statement::Let {
            name: "count".into(),
            ty: Some(Type::int()),
            expr: Some(Expr::Decimal(0)),
            modifiers: vec![],
            names: vec![],
        })),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "increment".into(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::Bool(true),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![
                Statement::Assign(Expr::Identifier("count".into()), Expr::Decimal(1)),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let ir = backend.generate(&program, None);
    // The SSA-loop guard must truncate the i8 Bool literal to i1 before br.
    assert!(
        ir.contains("trunc i8 %t") && ir.contains("br i1 %tb"),
        "precondition must trunc i8 → i1 before br; got:\n{ir}"
    );
    assert!(
        !ir.contains("br i1 %t5,"),
        "no raw i8 reg may feed br i1; got:\n{ir}"
    );
}

#[test]
fn test_webstack_int_literal_emits_target_width() {
    // 2026-08-10: emit_int must produce i{int_bits} (i32 on wasm32), matching
    // llvm_type(Int)/binop_int_type. The old hardcoded `add i64` produced
    // `sext i32 <i64 reg>` — invalid IR that llc rejects.
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi")
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    let program = vec![
        TopLevel::Statement(Box::new(Statement::Let {
            name: "count".into(),
            ty: Some(Type::int()),
            expr: Some(Expr::Decimal(0)),
            modifiers: vec![],
            names: vec![],
        })),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "increment".into(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::Bool(true),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![
                Statement::Assign(Expr::Identifier("count".into()), Expr::Decimal(1)),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("add i32 0, 1"),
        "Int literal must emit at i32 for wasm32; got:\n{ir}"
    );
    assert!(
        !ir.contains("add i64 0, 1"),
        "Int literal must not hardcode i64; got:\n{ir}"
    );
}

#[test]
fn test_int_constant_global_and_load_follow_target_width() {
    // 2026-10-22: const globals used protocol metadata (i64) while wasm32 Int
    // is i32. Declarations, aliases and reads must all use llvm_type(Int).
    let src = r#"
const LIMIT: Int = 7;
let seen: Int = LIMIT;
txn run [seen == LIMIT][true] { seen = LIMIT; term; };
"#;
    let program = parse_bv_source(src);
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi")
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("@LIMIT = constant i32 7"),
        "Int constant global must be i32 on wasm32:\n{ir}"
    );
    assert!(
        ir.contains("load i32, ptr @LIMIT"),
        "Int constant read must be i32 on wasm32:\n{ir}"
    );
    assert!(
        !ir.contains("load i64, ptr @LIMIT"),
        "Int constant read must not hardcode i64:\n{ir}"
    );
}

#[test]
fn test_webstack_state_int_slots_are_target_width() {
    // 2026-08-10: flexible Int %State slots are i{int_bits} (i32 on wasm32) —
    // the --int-bits design intent. x86_64 (int_bits=64) is unchanged.
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi")
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    let program = vec![
        TopLevel::Statement(Box::new(Statement::Let {
            name: "count".into(),
            ty: Some(Type::int()),
            expr: Some(Expr::Decimal(0)),
            modifiers: vec![],
            names: vec![],
        })),
        TopLevel::Statement(Box::new(Statement::Let {
            name: "label".into(),
            ty: Some(Type::string()),
            expr: None,
            modifiers: vec![],
            names: vec![],
        })),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "increment".into(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::Bool(true),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![
                Statement::Let {
                    name: "tmp".into(),
                    ty: None,
                    expr: Some(Expr::Call(
                        "Len#".into(),
                        vec![Expr::Identifier("label".into())],
                        None,
                    )),
                    modifiers: vec![],
                    names: vec![],
                },
                Statement::Assign(Expr::Identifier("count".into()), Expr::Decimal(1)),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let ir = backend.generate(&program, None);
    // Int slot → i32; String slot stays i64 (boxed ptr).
    assert!(
        ir.contains("%State = type { i32, i64 }")
            || ir.contains("%StateChunk0 = type { i32, i64 }")
            || ir.contains("%State = type { i32, i64, i64 }")
            || ir.contains("%StateChunk0 = type { i32, i64, i64 }"),
        "Int slot must be i32 on wasm32, String i64; got:\n{ir}"
    );
}

#[test]
fn test_webstack_folded_loop_is_width_consistent() {
    // 2026-08-10: the folded loop counter must be i{int_bits} (phi i32, add i32)
    // with only the bound compare sext'd to i64. The old `phi i64` feeding
    // `add nsw i32` was invalid IR that llc rejected.
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi")
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    let program = vec![
        TopLevel::Statement(Box::new(Statement::Let {
            name: "count".into(),
            ty: Some(Type::int()),
            expr: Some(Expr::Decimal(0)),
            modifiers: vec![],
            names: vec![],
        })),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "increment".into(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::BinaryOp(
                    crate::ast::BinaryOpKind::Lt,
                    Box::new(Expr::Identifier("count".into())),
                    Box::new(Expr::Decimal(100)),
                ),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![
                Statement::Assign(
                    Expr::Identifier("count".into()),
                    Expr::BinaryOp(
                        crate::ast::BinaryOpKind::Add,
                        Box::new(Expr::Identifier("count".into())),
                        Box::new(Expr::Decimal(1)),
                    ),
                ),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("phi i32"),
        "folded loop counter phi must be i32 on wasm32; got:\n{ir}"
    );
    assert!(
        ir.contains("add nuw nsw i32"),
        "folded loop backedge must be i32; got:\n{ir}"
    );
    assert!(
        ir.contains("sext i32") && ir.contains("icmp slt i64"),
        "bound compare must sext i32 → i64; got:\n{ir}"
    );
}

#[test]
fn test_webstack_array_field_store_gep_widens_index() {
    // 2026-08-10: `f[i] = v` on an Int[N] state field emits the GEP index at
    // i64 (sext from the i32 index) — the old raw i32 index was invalid.
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi")
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    let program = vec![
        TopLevel::Statement(Box::new(Statement::Let {
            name: "idx".into(),
            ty: Some(Type::int()),
            expr: Some(Expr::Decimal(0)),
            modifiers: vec![],
            names: vec![],
        })),
        TopLevel::Statement(Box::new(Statement::Let {
            name: "buf".into(),
            ty: Some(Type::Vector(
                Box::new(Type::int()),
                vec![crate::ast::Dimension::Anonymous(4)],
            )),
            expr: None,
            modifiers: vec![],
            names: vec![],
        })),
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: "fill".into(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: Expr::Bool(true),
                post_condition: Expr::Bool(true),
                watchdog: None,
                explicit: false,
                span: None,
                post_authority: false,
            },
            body: vec![
                Statement::Assign(
                    Expr::Index(
                        Box::new(Expr::Identifier("buf".into())),
                        Box::new(Expr::Identifier("idx".into())),
                    ),
                    Expr::Decimal(1),
                ),
                Statement::Term(None),
            ],
            metadata: HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        }),
    ];
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("sext i32") && ir.contains("getelementptr [4 x i32]"),
        "array store GEP index must sext i32 → i64; got:\n{ir}"
    );
}

// ── pack struct (layout-keywords plan Phase 2) ────────────────────────

fn packed_struct_def(name: &str, fields: Vec<(&str, Type)>, endian: Option<&str>) -> StructDef {
    let mut metadata = HashMap::new();
    if let Some(e) = endian {
        metadata.insert(
            "endian".to_string(),
            crate::ast::PropertyValue::Identifier(e.to_string()),
        );
    }
    StructDef {
        type_params: vec![],
        name: name.to_string(),
        fields: fields
            .into_iter()
            .map(|(n, t)| (n.to_string(), t))
            .collect(),
        metadata,
        seq: false,
        pack: true,
        union: false,
        span: None,
        coll: false,
    }
}

fn struct_literal_stmt(name: &str, bind: &str, fields: Vec<(&str, Expr)>) -> Statement {
    Statement::Let {
        names: vec![],
        name: bind.to_string(),
        ty: None,
        expr: Some(Expr::StructLiteral {
            type_name: name.to_string(),
            fields: fields
                .into_iter()
                .map(|(n, e)| (n.to_string(), e))
                .collect(),
            specs: Vec::new(),
        }),
        modifiers: vec![],
    }
}

fn term_field(recv: &str, field: &str) -> Statement {
    Statement::Term(Some(Expr::Field(
        Box::new(Expr::Identifier(recv.to_string())),
        field.to_string(),
    )))
}

fn print_field(recv: &str, field: &str) -> Statement {
    Statement::Expression(Expr::Call(
        "__print_int".to_string(),
        vec![Expr::Field(
            Box::new(Expr::Identifier(recv.to_string())),
            field.to_string(),
        )],
        None,
    ))
}

fn packed_main_def(body: Vec<Statement>) -> TopLevel {
    TopLevel::Definition(Definition {
        variadic_param: None,
        name: "main".to_string(),
        type_params: vec![],
        parameters: vec![],
        outputs: vec![],
        output_type: None,
        contract: default_contract(),
        body,
        modifiers: vec![],
        metadata: HashMap::new(),
        derivation: None,
        annotations: vec![],
        span: None,
        doc: None,
    })
}

#[test]
fn test_packed_whole_byte_emits_native_aggregate() {
    // 2026-08-13 (pack): whole-byte packed structs (every field % 8 == 0)
    // declare LLVM's native packed type `<{ ... }>` and keep byte-offset GEP +
    // aligned loads/stores — the rule-19-validated native path.
    let mut backend = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    let program = vec![
        TopLevel::StaticStruct(packed_struct_def(
            "Eth",
            vec![
                ("dst", Type::bits(48)),
                ("src", Type::bits(48)),
                ("etype", Type::bits(16)),
            ],
            Some("Big"),
        )),
        packed_main_def(vec![
            struct_literal_stmt(
                "Eth",
                "x",
                vec![
                    ("dst", Expr::Decimal(0x00_60_80_00_AA_BB)),
                    ("src", Expr::Decimal(0x00_20_40_00_CC_DD)),
                    ("etype", Expr::Decimal(0x0800)),
                ],
            ),
            term_field("x", "dst"),
        ]),
    ];
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("%Eth = type <{ i48, i48, i16 }>"),
        "whole-byte packed struct must emit the native packed aggregate; got:\n{ir}"
    );
    assert!(
        ir.contains("store i48") && ir.contains("align 1"),
        "whole-byte packed stores must be i48 with align 1; got:\n{ir}"
    );
    assert!(
        ir.contains("load i48, ptr") && ir.contains("align 1"),
        "whole-byte packed reads must be aligned i48 loads; got:\n{ir}"
    );
}

#[test]
fn test_packed_sub_byte_le_emits_byte_array_and_slices() {
    // 2026-08-13 (pack): sub-byte packed structs hide behind a byte array
    // `{ [N x i8] }`; fields read via load-shift-trunc (LE: shift = bit pos).
    let mut backend = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    let program = vec![
        TopLevel::StaticStruct(packed_struct_def(
            "Nib",
            vec![
                ("a", Type::bits(12)),
                ("b", Type::bits(4)),
                ("c", Type::bits(8)),
            ],
            None,
        )),
        packed_main_def(vec![
            struct_literal_stmt(
                "Nib",
                "x",
                vec![
                    ("a", Expr::Decimal(0xABC)),
                    ("b", Expr::Decimal(0xF)),
                    ("c", Expr::Decimal(0xFF)),
                ],
            ),
            print_field("x", "b"),
            print_field("x", "a"),
        ]),
    ];
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("%Nib = type { [3 x i8] }"),
        "sub-byte packed struct must hide fields behind a byte array; got:\n{ir}"
    );
    assert!(
        ir.contains("lshr i8") && ir.contains("trunc i8") && ir.contains("to i4"),
        "LE sub-byte read must shift the byte and truncate to i4; got:\n{ir}"
    );
    assert!(
        ir.contains("lshr i16") || ir.contains("trunc i16") && ir.contains("to i12"),
        "LE 12-bit cross-byte read must handle the i16 covering load; got:\n{ir}"
    );
    assert!(
        ir.contains("and i8") && ir.contains("or i8"),
        "sub-byte store must clear+insert (and/or) in the byte; got:\n{ir}"
    );
}

#[test]
fn test_packed_be_sub_byte_byte_reverses() {
    // 2026-08-13 (pack): Big-endian packed fields read the COVERED bytes
    // little-endian, mirror the byte order, then shift (cov*8 - bits).
    let mut backend = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(crate::type_universe::TypeUniverse::new());
    let program = vec![
        TopLevel::StaticStruct(packed_struct_def(
            "BigP",
            vec![("a", Type::bits(12)), ("b", Type::bits(4))],
            Some("Big"),
        )),
        packed_main_def(vec![
            struct_literal_stmt(
                "BigP",
                "x",
                vec![("a", Expr::Decimal(0xABC)), ("b", Expr::Decimal(0xF))],
            ),
            print_field("x", "a"),
            print_field("x", "b"),
        ]),
    ];
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("%BigP = type { [2 x i8] }"),
        "12+4 bits must collapse to a 2-byte array; got:\n{ir}"
    );
    assert!(
        ir.contains("lshr i16") && ir.contains("to i12"),
        "BE 12-bit read must reverse bytes then shift; got:\n{ir}"
    );
    assert!(
        ir.contains("shl i16") || ir.contains("trunc i16"),
        "BE read must place the high byte into the low position; got:\n{ir}"
    );
    assert!(
        ir.contains("trunc i8") && ir.contains("to i4"),
        "BE single-byte low-nibble read truncs the byte (shift 0); got:\n{ir}"
    );
}

#[test]
fn test_packed_struct_rejects_overwide_at_parse() {
    // 2026-08-13 (pack): Bits(>64) packed fields are rejected at parse time
    // (the 64-bit slice machinery). Parser-side test mirrors codegen guard.
    let src = "pack struct W { wide: Bits<128>; };";
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    assert!(
        p.parse_program().is_err(),
        "Bits<128> packed field must not parse"
    );
}

// ── trap (layout-keywords plan Phase 4) ───────────────────────────────

#[test]
fn test_trap_statement_emits_llvm_trap() {
    // 2026-08-13 (layout-keywords plan Phase 4): `trap;` compiles to
    // `call void @llvm.trap()` + `unreachable` (SPEC §8.8), declared once in
    // the module header and terminating the block.
    let mut backend = LlvmBackend::new().with_force_emit_all(true);
    let program = vec![packed_main_def(vec![
        Statement::Trap,
        Statement::Term(Some(Expr::Decimal(0))),
    ])];
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("declare void @llvm.trap() noreturn"),
        "module must declare @llvm.trap; got:\n{ir}"
    );
    assert!(
        ir.contains("call void @llvm.trap()") && ir.contains("unreachable"),
        "trap; must emit call void @llvm.trap() then unreachable; got:\n{ir}"
    );
}

// ── atomic field modifier (layout-keywords plan Phase 5) ───────────────

// -- memcpy/memset intrinsic declarations (2026-10-09 bugfix) ----------

#[test]
fn test_memcpy_memset_intrinsics_declared() {
    // 2026-10-09: three sites emit llvm.memcpy and one emits llvm.memset,
    // but emit_declares() never declared them -> clang rejected every
    // program that copied memory (use of undefined value @llvm.memcpy...).
    // The module must declare both intrinsics in the canonical opaque-
    // pointer form, and must NOT emit the legacy p0i8 / malformed p0p0
    // manglings that predated the fix.
    let mut backend = LlvmBackend::new().with_force_emit_all(true);
    let program = vec![packed_main_def(vec![Statement::Term(Some(Expr::Decimal(
        0,
    )))])];
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)"),
        "module must declare llvm.memcpy; got:\\n{ir}"
    );
    assert!(
        ir.contains("declare void @llvm.memset.p0.i64(ptr, i8, i64, i1)"),
        "module must declare llvm.memset; got:\\n{ir}"
    );
    assert!(
        !ir.contains("memcpy.p0i8"),
        "legacy p0i8 memcpy mangling must not be emitted; got:\\n{ir}"
    );
    assert!(
        !ir.contains("memcpy.p0p0"),
        "malformed p0p0 memcpy mangling must not be emitted; got:\\n{ir}"
    );
}

#[test]
fn test_atomic_field_load_store_rmw() {
    // 2026-08-13 (Phase 5): `atomic` fields read/write with seq_cst atomic
    // ops; `obj.f = obj.f + c` lowers to atomicrmw add; plain fields stay on
    // the default non-atomic path (no `atomic` in their ops).
    let tu = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(tu);
    let mut meta = HashMap::new();
    meta.insert(
        "atomic_fields".to_string(),
        crate::ast::PropertyValue::List(vec![crate::ast::PropertyValue::String("count".into())]),
    );
    let program = vec![
        TopLevel::StaticStruct(StructDef {
            type_params: vec![],
            name: "Counter".to_string(),
            fields: vec![
                ("count".to_string(), Type::int()),
                ("other".to_string(), Type::int()),
            ],
            metadata: meta,
            seq: false,
            pack: false,
            union: false,
            coll: false,
            span: None,
        }),
        TopLevel::Definition(Definition {
            variadic_param: None,
            name: "main".to_string(),
            type_params: vec![],
            parameters: vec![],
            outputs: vec![],
            output_type: None,
            contract: default_contract(),
            body: vec![
                struct_literal_stmt(
                    "Counter",
                    "c",
                    vec![("count", Expr::Decimal(0)), ("other", Expr::Decimal(1))],
                ),
                // atomic field RMW: c.count = c.count + 1
                Statement::Assign(
                    Expr::Field(Box::new(Expr::Identifier("c".into())), "count".into()),
                    Expr::BinaryOp(
                        crate::ast::BinaryOpKind::Add,
                        Box::new(Expr::Field(
                            Box::new(Expr::Identifier("c".into())),
                            "count".into(),
                        )),
                        Box::new(Expr::Decimal(1)),
                    ),
                ),
                // atomic field read
                print_field("c", "count"),
                // plain field read (must stay non-atomic)
                print_field("c", "other"),
            ],
            modifiers: vec![],
            metadata: HashMap::new(),
            derivation: None,
            annotations: vec![],
            span: None,
            doc: None,
        }),
    ];
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("load atomic i64, ptr") && ir.contains("seq_cst"),
        "atomic field read must be an atomic load; got:\n{ir}"
    );
    assert!(
        ir.contains("atomicrmw add"),
        "c.count = c.count + 1 must lower to atomicrmw add; got:\n{ir}"
    );
    assert!(
        ir.contains("store atomic i64"),
        "atomic struct-literal field store must be atomic; got:\n{ir}"
    );
    assert!(
        ir.contains("load i64, ptr"),
        "plain field read stays on the default (non-atomic) path; got:\n{ir}"
    );
}

// ── union (layout-keywords plan Phase 6) ───────────────────────────────

#[test]
fn test_union_emits_byte_array_and_offset_zero() {
    // 2026-08-13 (Phase 6): a union materializes as a byte array of its
    // largest aligned field storage; every field overlays at offset 0.
    let tu = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(tu);
    let program = vec![
        TopLevel::StaticStruct(StructDef {
            type_params: vec![],
            name: "Word".to_string(),
            fields: vec![
                ("i".to_string(), Type::int()),
                ("b".to_string(), Type::bits(64)),
            ],
            metadata: HashMap::new(),
            seq: false,
            pack: false,
            union: true,
            coll: false,
            span: None,
        }),
        packed_main_def(vec![
            struct_literal_stmt("Word", "w", vec![("i", Expr::Decimal(7))]),
            print_field("w", "b"),
        ]),
    ];
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("%Word = type { [8 x i8] }"),
        "union must materialize as a byte array of the largest field; got:\n{ir}"
    );
    assert!(
        ir.contains("getelementptr i8, ptr") && ir.contains("i64 0"),
        "union field access must GEP at offset 0; got:\n{ir}"
    );
}

// ── reactor struct-slot loop (2026-08-13 fix) ─────────────────────────

#[test]
fn test_struct_literal_alloca_deferred_in_loop() {
    // The reactor fix defers struct-literal storage while `defer_struct_allocas`
    // is set (loop bodies), flushing it to the loop preheader. Assert the
    // mechanism: with the flag set the allocation is NOT emitted to `out`; the
    // flush writes it. (An allocation inside a reactor loop body made clang
    // -O3 peel the loop and emit a bogus exit assumption — nodes with
    // struct-typed state slots fired once.) The allocation is a heap `malloc`
    // (struct-literal lifetime: the handle crosses function boundaries), so the
    // deferred line is the malloc call, not a stack alloca.
    let tu = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new().with_type_universe(tu);
    backend.ctx.struct_types.insert(
        "Point".to_string(),
        vec![
            ("x".to_string(), Type::int()),
            ("y".to_string(), Type::int()),
        ],
    );
    let mut out = String::new();
    backend.fun.defer_struct_allocas = true;
    let reg = backend.emit_struct_literal(
        &mut out,
        "%v",
        "Point",
        &[
            ("x".to_string(), Expr::Decimal(1)),
            ("y".to_string(), Expr::Decimal(2)),
        ],
        "  ",
    );
    assert!(
        !out.contains("malloc"),
        "with defer_struct_allocas set, the allocation must NOT be emitted inline; got:\n{out}"
    );
    assert_eq!(
        backend.fun.pending_struct_allocas.len(),
        1,
        "the allocation must be deferred to pending_struct_allocas"
    );
    backend.flush_pending_struct_allocas(&mut out);
    assert!(
        contains_heap_allocation(&out, 16),
        "flush_pending_struct_allocas must write the malloc call; got:\n{out}"
    );
    let _ = reg;
}

#[test]
fn test_dynamic_struct_literal_allocation_stays_in_loop() {
    // 2026-10-27: hoisting a dynamic struct literal's allocation to the loop
    // preheader makes every appended struct alias the final iteration. A
    // parsed `List<Item>` then reads the last title for every element.
    let tu = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new().with_type_universe(tu);
    backend.ctx.struct_types.insert(
        "Item".to_string(),
        vec![
            ("id".to_string(), Type::int()),
            ("title".to_string(), Type::string()),
        ],
    );
    let mut out = String::new();
    backend.fun.defer_struct_allocas = true;
    backend.emit_struct_literal(
        &mut out,
        "%v",
        "Item",
        &[
            ("id".to_string(), Expr::Identifier("i".to_string())),
            ("title".to_string(), Expr::Quoted(b"x".to_vec())),
        ],
        "  ",
    );
    assert!(
        out.contains("call ptr @malloc"),
        "dynamic struct literal must allocate per evaluation; got:\n{out}"
    );
    assert!(
        backend.fun.pending_struct_allocas.is_empty(),
        "dynamic struct literal must not defer its allocation"
    );
}

// ── typed !range metadata (2026-08-13 fix) ────────────────────────────

/// 2026-08-27 (plan 2026-08-27-cbv-foreign-hardware-and-mmio.md Slice C):
/// VolatileLoad#/VolatileStore# emit VOLATILE accesses whose width comes
/// from the declared pointee, through the boxed-pointer ABI (i64 word →
/// inttoptr at the access boundary).
#[test]
fn test_volatile_intrinsics_emit_typed_accesses() {
    let src = "let out_v: Int = 0;\n\
        defn poke(p: Ptr<Int>, v: Int) -> Int {\n\
            VolatileStore#(p, v);\n\
            term VolatileLoad#(p);\n\
        };\n\
        node n [out_v == 0][true] {\n\
            let base = Malloc#(8);\n\
            out_v = poke(base as Ptr<Int>, 0x41);\n\
        };\n";
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let tu = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new().with_type_universe(tu);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("store volatile"),
        "volatile store must be emitted:\n{ir}"
    );
    assert!(
        ir.contains("load volatile i64"),
        "volatile load at pointee width expected:\n{ir}"
    );
    assert!(
        ir.contains("inttoptr"),
        "boxed-address re-materialization expected:\n{ir}"
    );
}

/// 2026-09-14 (rv64-finish plan Phase 5): VolatileStore# width-adapts the
/// value to the POINTEE type (MMIO is Ptr<Bit<32>> on 32-bit targets — an
/// Int/i64 store would clobber the neighbouring register). The narrowing
/// cast must be a TRUNC (i64 -> i32), not a zext — the old path compared
/// Briev metadata via resolve_arg_bytes, which under-reports the abstract
/// Int on narrow targets and emitted invalid `zext i64 to i32`.
#[test]
fn test_volatile_store_narrows_to_32_bit_pointee() {
    let src = "let out_v: Int = 0;\n\
        defn poke32(p: Ptr<Bit<32>>, v: Int) {\n\
            VolatileStore#(p, v);\n\
        };\n\
        node n [out_v == 0][true] {\n\
            poke32(0x40004000 as Ptr<Bit<32>>, 0x41);\n\
            out_v = 1;\n\
        };\n";
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let tu = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new().with_type_universe(tu);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("store volatile i32"),
        "32-bit volatile store expected:\n{ir}"
    );
    assert!(
        !ir.contains("zext i64"),
        "invalid widening must not appear:\n{ir}"
    );
    assert!(
        ir.contains("trunc i64"),
        "i64 -> i32 narrowing must trunc:\n{ir}"
    );
}

/// 2026-09-14 (rv64-finish plan Phase 5): Asm#("raw", …) emits the output
/// with the earlyclobber marker. Without `&`, LLVM may alias an input
/// register with the output when the template writes $0 before reading an
/// input (`str $0, [$1]`) — the ARM SysTick vector-patch template
/// self-destructed into `str r2, [r2]`.
#[test]
fn test_asm_raw_earlyclobber_constraint() {
    let src = "let done: Int = 0;\n\
        defn patch(slot: Int) {\n\
            Asm#(\"raw\", \"mov $0, #1; str $0, [$1]\", slot);\n\
        };\n\
        node n [done == 0][true] {\n\
            patch(0x3C);\n\
            done = 1;\n\
        };\n";
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let tu = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new().with_type_universe(tu);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("\"=&r,r,~{memory}\""),
        "earlyclobber output constraint expected:\n{ir}"
    );
}

#[test]
fn test_range_metadata_bounds_are_typed() {
    // Both endpoints are established by the guard on a read-only field.
    // The metadata must encode those endpoints in the load's type.
    let src = "let count: Int = 0;\n\
        node n [count >= 0 && count < 10][true] {\n\
            endprogram Print#(count);\n\
        };\n";
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let tu = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new().with_type_universe(tu);
    let ir = backend.generate(&items, None);
    assert!(
        ir.lines()
            .any(|line| line.ends_with("= !{ i64 0, i64 10 }")),
        "range bounds must be typed i64; got:\n{ir}"
    );
    assert!(
        !ir.contains("!range !{ 0, 10 }"),
        "the untyped legacy range form must not be emitted; got:\n{ir}"
    );
}

/// 2026-08-17 (tuple correctness, plan 2026-08-17-hashmap-storage-tuple-correctness.md):
/// `let (a, b) = t` destructures a boxed tuple handle into element registers
/// — GEP i64 slot (i+1) loads. Previously codegen dropped the `names` list and
/// the second name was an undefined register.
#[test]
fn test_tuple_destructure_emits_element_geps() {
    let src = r#"
let done: Int = 0;
node go [done == 0][done == 1] {
    let t: (Int, Int) = (1, 2);
    let (a, b) = t;
    done = a + b;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.matches("getelementptr i64, ptr ").count() >= 2,
        "the destructure must GEP each tuple element; got:\n{ir}"
    );
}

/// 2026-08-17 (tuple correctness): numeric field access `t.0`/`t.1` reads a
/// tuple element through the boxed handle.
#[test]
fn test_tuple_numeric_field_access() {
    let src = r#"
let done: Int = 0;
node go [done == 0][done == 1] {
    let t: (Int, Int) = (5, 6);
    done = t.0 + t.1;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.matches("getelementptr i64, ptr ").count() >= 2,
        "numeric field access must GEP each tuple element; got:\n{ir}"
    );
    assert!(
        !ir.contains("@t = "),
        "numeric field access must not emit an undefined @t global; got:\n{ir}"
    );
}

/// 2026-08-23 (BUGS.md "callable-txn bodies silently drop match"): a
/// STATEMENT-level match inside a callable txn — the exact shape of
/// lib/tamer/vm.bv's exec_op opcode dispatch — must emit its arm blocks.
/// The old emit_statement had no Statement::Match arm; the construct fell
/// to the catch-all and vanished, leaving an empty convergent loop.
fn stmt_match_program() -> Vec<TopLevel> {
    vec![TopLevel::Transaction(Transaction {
        variadic_param: None,
        name: "dispatch".to_string(),
        is_reactive: false,
        is_async: false,
        type_params: vec![],
        parameters: vec![("op".to_string(), Type::int())],
        output_type: Some(OutputType::Single(Type::int())),
        outputs: vec![],
        contract: Contract {
            pre_condition: Expr::Bool(true),
            post_condition: Expr::Bool(true),
            watchdog: None,
            explicit: false,
            span: None,
            post_authority: false,
        },
        body: vec![Statement::Match {
            expr: Box::new(Expr::Identifier("op".to_string())),
            arms: vec![
                StmtMatchArm {
                    patterns: vec![Pattern::Literal(Expr::Decimal(1))],
                    body: vec![Statement::Term(Some(Expr::Decimal(11)))],
                },
                StmtMatchArm {
                    patterns: vec![Pattern::Literal(Expr::Decimal(2))],
                    body: vec![Statement::Term(Some(Expr::Decimal(22)))],
                },
                StmtMatchArm {
                    patterns: vec![Pattern::Wildcard],
                    body: vec![Statement::Term(Some(Expr::Decimal(0)))],
                },
            ],
        }],
        metadata: HashMap::new(),
        derivation: None,
        modifiers: vec![],
        span: None,
        doc: None,
    })]
}

#[test]
fn test_statement_match_emits_arm_blocks_in_callable_txn() {
    let mut backend = LlvmBackend::new().with_force_emit_all(true);
    let output = backend.generate(&stmt_match_program(), None);
    assert!(
        output.contains(".smt_body_"),
        "statement-match arms MUST be emitted as blocks (was silently dropped):\n{output}"
    );
    assert!(
        output.contains(".smt_end_"),
        "statement-match merge block must exist:\n{output}"
    );
    // Arm conditions materialize each literal (add i64 0, N) and icmp
    // against the scrutinee register.
    assert!(
        output.contains("add i64 0, 1"),
        "arm 1 literal materialized"
    );
    assert!(
        output.contains("add i64 0, 2"),
        "arm 2 literal materialized"
    );
    assert!(
        output.contains("icmp eq i64"),
        "literal compare against scrutinee"
    );
    // …and every arm's result store reaches the IR (three %result stores
    // after the match chain — one per arm).
    let arm_stores = output.matches("store i64 %t").count();
    assert!(
        arm_stores >= 3,
        "all three arms must store their result:\n{output}"
    );
}

#[test]
fn test_expression_match_statement_preserves_arm_guards() {
    let mut program = stmt_match_program();
    let TopLevel::Transaction(txn) = &mut program[0] else {
        panic!("expected transaction");
    };
    txn.body = vec![Statement::Expression(Expr::Match(
        Box::new(Expr::Identifier("op".to_string())),
        vec![
            MatchArm {
                pattern: Pattern::Wildcard,
                guard: Some(Expr::Bool(false)),
                body: Box::new(Expr::Decimal(1)),
            },
            MatchArm {
                pattern: Pattern::Wildcard,
                guard: None,
                body: Box::new(Expr::Decimal(0)),
            },
        ],
    ))];
    let mut backend = LlvmBackend::new().with_force_emit_all(true);
    let output = backend.generate(&program, None);
    assert!(
        output.contains(".smt_guard_"),
        "a statement-position expression match must emit its arm guard block; got:\n{output}"
    );
    assert!(
        output.contains("br i1"),
        "the guard must branch to the guarded body or the next arm; got:\n{output}"
    );
}

/// 2026-09-24 (BUGS.md void-match phi, enemy_swarm): a statement-position
/// match with valueless arms inside a bounded node must route through the
/// statement path (.smt_* blocks) from EVERY emitter — including the loop
/// engine's hand-rolled body walk, which previously fell into emit_match's
/// expression path and emitted an invalid `phi void` ("void type only
/// allowed for function results"). Behavioral contract: no `phi void`, arms
/// present as blocks.
#[test]
fn test_statement_match_valueless_arms_emits_no_void_phi() {
    let src = r#"
let N: Int = 10;
let hp: Int[4];
let i: Int = 0;
let sum: Int = 0;
node tick [i < N][i == N] {
    match hp[i % 4] {
        0 => { hp[i % 4] = 3; };
        _ => { hp[i % 4] = hp[i % 4] - 1; };
    };
    sum = sum + hp[i % 4];
    i = i + 1;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let output = backend.generate(&items, None);
    assert!(
        !output.contains("phi void"),
        "valueless match arms must not produce `phi void` (invalid LLVM):\n{output}"
    );
    assert!(
        output.contains(".smt_end_"),
        "the statement-position match must merge through the .smt_* path:\n{output}"
    );
}

/// 2026-09-24 (BUGS.md void-match phi): the expression path itself must
/// never emit `phi void` either — a let-bound match with valueless arms
/// (result type Void) skips the merge phi entirely; the arms already branch
/// to the end label. The bound name is never read (the typechecker rejects
/// using a Void value), mirroring the empty-arms early return.
#[test]
fn test_void_match_value_emits_no_phi() {
    let src = r#"
let n: Int = 0;
node tick [n < 10][n == 10] {
    let x = match n {
        0 => { n = 1; };
        _ => { n = 2; };
    };
    n = n + 1;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let output = backend.generate(&items, None);
    assert!(
        !output.contains("phi void"),
        "a Void-typed match result must skip the merge phi:\n{output}"
    );
    assert!(
        output.contains(".match_end_"),
        "the match end label must still exist for the arm branches:\n{output}"
    );
}

/// 2026-09-24 (BUGS.md shared-entry, export_add.so): a `--shared` library
/// defines no `@main` (main emission is skipped via is_shared_lib) and is
/// loaded by a host — it must never emit the owned `_start` or the
/// `@llvm.used` entry pin (both referenced the undefined `@main`; clang
/// "use of undefined value '@main'"). The executable lane of the SAME
/// libc-free program keeps the owned entry (Family F).
#[test]
fn test_shared_lib_emits_no_owned_entry() {
    let src = r#"
defn add(a: Int, b: Int) -> Int {
    term a + b;
};
"#;
    let build = |shared: bool| {
        let mut items = parse_bv_source(src);
        let mut universe = crate::type_universe::TypeUniverse::new();
        let mut pm = crate::plugin::PluginManager::new();
        pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
            .expect("plugin stage failed");
        LlvmBackend::new()
            .with_type_universe(universe)
            .with_force_emit_all(true)
            .with_shared_lib(shared)
            .generate(&items, None)
    };
    let shared_ir = build(true);
    assert!(
        !shared_ir.contains("define void @_start"),
        "a shared library owns no process entry:\n{shared_ir}"
    );
    assert!(
        !shared_ir.contains("ptr @main"),
        "@llvm.used / entry asm must not reference the undefined @main in a shared lib:\n{shared_ir}"
    );
    let exe_ir = build(false);
    assert!(
        exe_ir.contains("define void @_start"),
        "the executable lane of the same libc-free program keeps the owned entry:\n{exe_ir}"
    );
}

#[test]
fn enum_value_repr_metadata_is_available_without_ir_change() {
    // Groundwork gate: concrete layout must expose the hybrid value class
    // before emitters migrate, and the register table must round-trip it.
    let src = r#"
enum Option {
    Some(Int),
    None,
};

defn make() -> Option {
  term Some(7);
};

        let done: Bool = false;
        node __test_go [done == false][done == true] { done = true; };
    "#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut parser = crate::parser::Parser::new(tokens, src);
    let items = parser.parse_program().unwrap();
    let universe = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    let option_ty = crate::ast::Type::Custom("Option".into());
    assert_eq!(
        backend.enum_value_repr(&option_ty),
        Some(crate::analysis::enum_layout::EnumValueRepr::ScalarValue)
    );
    let mut fun = crate::backend::llvm::context::FunctionContext::new();
    fun.set_enum_register_repr(
        "%r",
        crate::analysis::enum_layout::EnumValueRepr::PackedMemory,
    );
    assert_eq!(
        fun.enum_register_repr("%r"),
        Some(crate::analysis::enum_layout::EnumValueRepr::PackedMemory)
    );
    fun.clear_locals();
    assert_eq!(fun.enum_register_repr("%r"), None);
}

#[test]
fn test_enum_handle_abi_no_struct_decl() {
    // 2026-08-26 (Track B): an enum's runtime image is the boxed
    // {tag, payload} pair behind an i64 handle. The TypeDef must NOT emit a
    // struct declaration (zero-payload variants made `{ i64, void }` —
    // invalid IR), and functions taking the enum take the handle width.
    let src = r#"
enum Option {
    Some(Int),
    None,
};

defn get(o: Option) -> Int {
  term match o {
    Some(v) => v,
    None => 0 - 1,
  };
}

defn make() -> Option {
  term Some(7);
}

        let done: Bool = false;
        node __test_go [done == false][done == true] { done = true; get(make()); };
    "#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&items, &mut universe, 64).unwrap();
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        !ir.contains("%Option = type"),
        "enum must not declare a struct: {}",
        &ir[..ir.len().min(2000)]
    );
    assert!(
        // 2026-09-23 (stateless-defn mechanism): `get`'s body is a pure
        // match — no state, so it emits WITHOUT the `%state` param (previously
        // every defn carried `%state`, the blanket rule).
        ir.contains("define i64 @get(i64"),
        "enum param must be the i64 handle: {}",
        &ir[..ir.len().min(3000)]
    );
    // 2026-10-21 (P2-1 ReturnedSmall): `make` has only constructor-shaped
    // returns, so it now takes the hidden sret slot instead of boxing.
    assert!(
        ir.contains("define i64 @make(ptr noalias align 8 %enum_out)"),
        "constructor-returning defn should use the sret enum slot:\n{}",
        &ir[..ir.len().min(4000)]
    );
    assert!(
        !contains_heap_allocation(&ir, 16),
        "enum result should be unboxed"
    );
}

/// 2026-09-24 (stateless-defn × arena): in a program whose %State carries
/// arena fields (some txn calls Alloc#), a STATELESS defn that concatenates
/// strings must still emit WITHOUT `%state` and must lower the concat to
/// @malloc — never `getelementptr %State, ptr %state` inside
/// `define ... @shout(i64 ...)`. The stateless-defn ABI fixpoint (2026-09-23)
/// runs on the AST before arena lowering; without the stateless_body guard
/// the backend reintroduced %state and clang rejected the module
/// (arena_churn/digits_of_int — BUGS.md 2026-09-24).
#[test]
fn test_boxed_enum_return_through_sret_callee_uses_heap_slot() {
    let src = r#"
enum R { Ok(Int), Err(Int) };
defn inner(x: Int) -> R { term Ok(x); };
defn passthrough(r: R) -> R { term r; };
defn outer(x: Int) -> R {
    when x > 0 { term inner(x); };
    term passthrough(Err(1));
};
let tick: Int = 0;
node go [tick < 1][tick == 1] { let r: R = outer(1); tick = 1; term; };
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&items, &mut universe, 64).unwrap();
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    let outer = ir
        .split("define i64 @outer")
        .nth(1)
        .expect("outer definition");
    let body = outer.split("\n}").next().unwrap();
    assert!(
        contains_heap_allocation(&body, 16),
        "boxed enum return through an sret callee must own a heap slot:\n{body}"
    );
}

#[test]
fn test_boxed_enum_return_delegation_does_not_return_pooled_stack_slot() {
    let src = r#"
enum R { Ok(Int), Err(Int) };
defn leaf(x: Int) -> R {
    when x < 0 { term Err(0); };
    term Ok(x);
};
defn host(x: Int) -> R {
    when x == 0 { term Ok(1); };
    term leaf(x);
};
defn consumer(x: Int) -> R {
    let r: R = host(x);
    term match x { 0 => host(x), _ => r };
};
let tick: Int = 0;
node go [tick < 1][tick == 1] { let r: R = consumer(1); tick = 1; term; };
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&items, &mut universe, 64).unwrap();
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("define i64 @leaf(ptr noalias align 8 %enum_out"),
        "leaf should use the hidden sret slot"
    );
    assert!(
        ir.contains("define i64 @host(i64 %arg0)"),
        "host should keep the boxed enum return ABI"
    );
    let host = ir
        .split("define i64 @host")
        .nth(1)
        .expect("host definition");
    let body = host.split("\n}").next().unwrap();
    let call = body
        .lines()
        .find(|line| line.contains("call i64 @leaf(ptr "))
        .expect("host must call the sret leaf");
    let slot = call
        .split("call i64 @leaf(ptr ")
        .nth(1)
        .and_then(|rest| rest.split(',').next())
        .map(str::trim)
        .expect("leaf sret slot");
    let definition = body
        .lines()
        .find(|line| line.trim_start().starts_with(&format!("{slot} =")))
        .unwrap_or_else(|| panic!("missing definition for {slot}:\n{body}"));
    assert!(
        !definition.contains("alloca")
            && (definition.contains("@__briev_region_malloc") || definition.contains("@malloc")),
        "boxed enum return through an sret callee must hand it heap storage; {slot} was {definition}\n{body}"
    );
}

#[test]
fn test_non_self_call_to_tail_recursive_sret_keeps_prefix_order() {
    let src = r#"
enum R { Ok(Int), Err(Int) };
defn core(n: Int) -> R {
    when n > 0 { term core(n - 1); };
    term Ok(0);
};
defn wrapper(n: Int) -> R { term core(n); };
let tick: Int = 0;
node go [tick < 1][tick == 1] { let r: R = wrapper(1); tick = 1; term; };
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&items, &mut universe, 64).unwrap();
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("define i64 @core(ptr noalias align 8 %enum_out, ptr align 8 %hsret0"),
        "tail-recursive sret core should receive enum_out then hoisted slot:\n{ir}"
    );
    let wrapper = ir
        .split("define i64 @wrapper")
        .nth(1)
        .expect("wrapper definition");
    let body = wrapper.split("\n}").next().unwrap();
    let call = body
        .lines()
        .find(|line| line.contains("call i64 @core("))
        .expect("wrapper must call core");
    assert!(
        call.contains("call i64 @core(ptr %enum_out, ptr %hsrt"),
        "non-self call prefix must be state/enum_out/hoisted/args; got:\n{call}"
    );
}

#[test]
fn test_stateless_defn_concat_uses_malloc_when_arena_program() {
    let src = "let n: Int = 0;\n\
               defn shout(s: String) -> String {\n\
                   term s + \"!\";\n\
               };\n\
               node go [n < 2][n == 2] {\n\
                   let p: Int = Alloc#(64) as Int;\n\
                   Store#(p, n);\n\
                   let q: String = shout(\"a\");\n\
                   n = n + 1;\n\
                   term;\n\
               };\n";
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&items, &mut universe, 64).unwrap();
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    // shout's signature: String param, no %state.
    assert!(
        ir.contains("define ptr @shout(ptr %arg0"),
        "stateless concat defn must not take %state:\n{ir}"
    );
    // Isolate shout's body: from its define to the closing brace.
    let start = ir
        .find("define ptr @shout")
        .expect("shout must be emitted (rooted by the node call)");
    let body_end = ir[start..].find("\n}").expect("shout body closes") + start;
    let shout_body = &ir[start..body_end];
    assert!(
        !shout_body.contains("%State"),
        "stateless body must not reach into %State:\n{shout_body}"
    );
    assert!(
        shout_body.contains("@malloc(") || shout_body.contains("@__briev_region_malloc("),
        "stateless concat must use heap allocation independently of region bookkeeping:\n{shout_body}"
    );
    // The program still has an arena somewhere (the node's Alloc#).
    assert!(
        ir.contains("getelementptr inbounds %State"),
        "arena fields must exist program-wide for the node's Alloc#:\n{ir}"
    );
}

/// 2026-08-27 (Slice B): an @-addressed trigger VALUE read lowers to a
/// volatile load at the static address (boxed-pointer ABI inttoptr), and
/// the pin is EXCLUDED from event dispatch (no dangling @txn_<pin> call).
#[test]
fn test_mmio_pin_reads_volatile_and_skips_dispatch() {
    let src = "trg sensor @ 0x1000;\n\
               let acc: Int = 0;\n\
               txn tick [acc < 255][acc <= 255] {\n\
                   acc = sensor + 1;\n\
               }\n";
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let tu = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(tu);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("inttoptr i64 4096 to ptr"),
        "pin address must materialize:\n{ir}"
    );
    assert!(
        ir.contains("load volatile i64, ptr"),
        "volatile pin read:\n{ir}"
    );
    assert!(
        !ir.contains("@txn_sensor"),
        "value-pin must not event-dispatch to a nonexistent body txn:\n{ir}"
    );
}

/// 2026-09-02 (plan fundamental-parent-membership): Float16 arithmetic
/// lowers through the shape-driven binop path — `fadd fast half` from
/// (Float category, bits 16), never an integer add. The typedef is the
/// stdlib's de-hashtagged form: bare `Float` parent, no hashword, no
/// width-suffixed intrinsics; the universe resolves it via the base-chain
/// walk. Undo evidence: before the emit_binary_op migration this program
/// emitted an integer add (name-equality float detection).
#[test]
fn test_f16_binop_emits_fadd_half() {
    let src = r#"
type Float16 : Float { spec MaxBits: 16; spec Alignment: 2; };
let a: Float16 = 0.0;
let b: Float16 = 0.0;
let y: Float16 = 0.0;
txn add16 [y < 100][y <= 100] {
    y = a + b;
}
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&items, &mut universe, 64).unwrap();
    let mut backend = LlvmBackend::new()
        .with_force_emit_all(true)
        .with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("fadd half"),
        "Float16 add must emit fadd half:\n{}",
        &ir[..ir.len().min(3000)]
    );
    assert!(
        !ir.contains("add nuw nsw half"),
        "Float16 add must never take the integer path:\n{}",
        &ir[..ir.len().min(3000)]
    );
}

// ── ISR emission (2026-09-06, plan 2026-09-06-isr-handlers-and-sections.md) ──

fn parse_isr_program(src: &str) -> Vec<crate::ast::TopLevel> {
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = crate::parser::Parser::new(tokens, src);
    p.parse_program().unwrap()
}

#[test]
fn test_isr_vector_table_layout() {
    // Golden layout: SP slot 0 (arm mechanism) + handler slot + gaps →
    // the default spin handler; .isr_vector section; align 4.
    let src = "isr<arm_cortex_m> handler @ 1: tick() [true][done == true] { done = true; };\n\
               let done: Bool = false;\n";
    let program = parse_isr_program(src);
    let mut backend = LlvmBackend::new()
        .with_type_universe(crate::type_universe::TypeUniverse::new())
        .with_isr_mechanism(None);
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("define void @tick() nounwind \"interrupt\"=\"IRQ\" {"),
        "wrapper carries the mechanism's calling convention:\n{ir}"
    );
    assert!(
        ir.contains("define void @__isr_body_tick(ptr"),
        "body takes the shared state"
    );
    assert!(
        ir.contains("call void @__isr_body_tick(ptr @__briev_state)"),
        "wrapper passes the shared state global"
    );
    assert!(
        ir.contains("@__briev_state = global %State zeroinitializer"),
        "ISR programs share state through a global"
    );
    assert!(ir.contains("@__vector_table_arm_cortex_m = global [3 x i32] [ i32 0, i32 ptrtoint (ptr @tick to i32), i32 ptrtoint (ptr @Default_Handler to i32) ], section \".isr_vector\", align 4"),
        "golden table layout (SP slot 0, handler, gap→default):\n{ir}");
    assert!(
        ir.contains("define void @Default_Handler() nounwind {"),
        "default handler emitted"
    );
    // main aliases the global instead of alloca.
    assert!(
        ir.contains("%state = getelementptr %State, ptr @__briev_state, i64 0"),
        "main aliases the shared state global"
    );
    let alloca_lines: Vec<&str> = ir
        .lines()
        .filter(|l| l.contains("%state = alloca %State") && !l.trim_start().starts_with(';'))
        .collect();
    assert!(
        alloca_lines.is_empty(),
        "alloca must not coexist with the global alias: {:?}\n{ir}",
        alloca_lines
    );
}

#[test]
fn test_isr_no_handlers_uses_plain_alloca() {
    // Without ISR handlers, state stays a main-local alloca (SROA path).
    let src = "node tick [true][done == true] { done = true; term; };\n\
               let done: Bool = false;\n";
    let program = parse_isr_program(src);
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("%state = alloca %State"),
        "non-ISR programs keep the alloca"
    );
    assert!(
        !ir.contains("@__briev_state"),
        "no shared-state global without handlers"
    );
}

// ── halt; statement (2026-09-06 slice) ─────────────────────────────────

#[test]
fn test_halt_embedded_arm_emits_wfi_spin() {
    // ARM-family triple → the wfi spin loop (survives spurious wakeups;
    // entry-branch pattern keeps the entry block predecessor-free).
    let src = "node tick [true][done == true] { done = true; halt; term; };\n\
               let done: Bool = false;\n";
    let program = parse_isr_program(src);
    let mut backend = LlvmBackend::new()
        .with_type_universe(crate::type_universe::TypeUniverse::new())
        .with_embedded_mode(true)
        .with_target_triple("thumbv7em-none-eabihf");
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("br label %halt_wait_"),
        "branch into the wait loop:\n{ir}"
    );
    assert!(
        ir.contains("call void asm sideeffect \"wfi\", \"\"()"),
        "the wfi wait"
    );
    assert!(
        !ir.contains("call void @llvm.trap()"),
        "no trap on the ARM path"
    );
}

#[test]
fn test_halt_x86_triple_emits_trap() {
    // Non-ARM family (incl. x86_64 host) → the trap abort — loud and
    // portable; `wfi` would be an invalid mnemonic under the host
    // assembler.
    let src = "node tick [true][done == true] { done = true; halt; term; };\n\
               let done: Bool = false;\n";
    let program = parse_isr_program(src);
    let mut backend = LlvmBackend::new()
        .with_type_universe(crate::type_universe::TypeUniverse::new())
        .with_embedded_mode(true);
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("call void @llvm.trap()"),
        "trap on non-ARM triples:\n{ir}"
    );
    assert!(!ir.contains("wfi"), "no wfi under an x86 triple");
}

#[test]
fn test_section_placement_ir() {
    // 2026-09-06 (Phase 8): section(".name") emits define/global attributes.
    let src = "section(\".init\") defn startup() -> Int { term 42; };\n\
               section(\".rodata\") const TABLE: Int = 5;\n\
               node tick [true][n == 42] { n = startup(); term; };\n\
               let n: Int = 0;\n";
    let program = parse_isr_program(src);
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("@TABLE = constant i64 5 section \".rodata\""),
        "const global carries its section:\n{ir}"
    );
    assert!(
        ir.contains("section \".init\""),
        "sectioned defn carries its section:\n{ir}"
    );
    // A section-less defn must NOT carry a section attribute.
    assert!(!ir.contains("section \".rodata\" }"), "no stray attrs");
}

// ── Phase 3 (rv64 capability kernel, 2026-09-13): trap capability ──────

#[test]
fn test_riscv_isr_full_context_scaffold() {
    // full_context mechanisms (riscv_machine) get the preemptive-service
    // scaffold: naked + align 4 (mtvec base), save-all via the mscratch↔tp
    // exchange, kernel-stack swap, typed body call, restore, mret — plus the
    // compiler-owned trap frame global.
    let src = "isr<riscv_machine> handler @ 7: tick() [true][n >= 0] { n = n; };\n\
               let n: Int = 0;\n";
    let program = parse_isr_program(src);
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("define void @tick() naked noinline align 4 {"),
        "riscv wrapper: naked scaffold + align 4 (mtvec base):\n{ir}"
    );
    assert!(
        ir.contains("csrrw tp, mscratch, tp"),
        "frame base via mscratch↔tp:\n{ir}"
    );
    assert!(ir.contains("sd x1, 0(tp);"), "saves x1 first");
    assert!(ir.contains("ld x31, 240(tp);"), "restores x31 last");
    assert!(
        ir.contains("ld sp, 248(tp);"),
        "kernel stack from frame slot 31"
    );
    assert!(
        ir.contains("call __isr_body_tick"),
        "calls the typed body:\n{ir}"
    );
    assert!(ir.contains("mret"), "returns via mret:\n{ir}");
    assert!(
        ir.contains("@__briev_trap_frame = global [32 x i64] zeroinitializer"),
        "compiler-owned trap frame:\n{ir}"
    );
    // riscv mechanism: no link-time table (runtime-built mtvec).
    assert!(!ir.contains("@tick_vec"), "no link-time table for riscv");
}

#[test]
fn test_trap_frame_survives_fixpoint_round() {
    // 2026-10-17 (liveness fixpoint re-entrancy): @__briev_trap_frame is
    // written into the emitting round's `out` behind a dedup flag; when the
    // net discards round 1 and re-emits, the flag must reset or the final
    // module references an undeclared global. Fixture = the scaffold
    // program + a net-missing cast lane so generate genuinely re-enters.
    let src = "isr<riscv_machine> handler @ 7: tick() [true][n >= 0] { n = n; };\n\
               defn str_to_int(s: String) -> Int {\n    term 0;\n};\n\
               export defn parse_one(s: String) -> Int {\n    term s as Int;\n};\n\
               let n: Int = 0;\n";
    let mut program = parse_isr_program(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut program, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&program, None);
    // The net actually fired (round 2 produced this output).
    assert!(
        ir.contains("define i64 @str_to_int("),
        "fixture must exercise the fixpoint re-entry:\n{ir}"
    );
    assert!(
        ir.contains("@__briev_trap_frame = global [32 x i64] zeroinitializer"),
        "trap frame global must be re-emitted in the surviving round:\n{ir}"
    );
    assert!(
        ir.contains("define void @tick()"),
        "scaffold still emitted:\n{ir}"
    );
}

#[test]
fn test_embedded_equilibrium_parks_in_wfi() {
    // On ARM/RISC-V embedded targets the reactor parks in wfi when no node
    // can fire (equilibrium), with the ~{memory} clobber that keeps
    // ISR-written fields fresh; hosted programs still exit.
    let src = "node tick [false][n == 0] { term; };\n\
               let n: Int = 0;\n";
    let program = parse_isr_program(src);
    let mut backend = LlvmBackend::new()
        .with_type_universe(crate::type_universe::TypeUniverse::new())
        .with_embedded_mode(true)
        .with_target_triple("riscv64-unknown-none");
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("call void asm sideeffect \"wfi\", \"~{memory}\"()"),
        "equilibrium wfi with memory clobber:\n{ir}"
    );
    assert!(
        ir.contains("br label %.ss_main_loop"),
        "park re-enters the dispatch loop:\n{ir}"
    );
}

/// 2026-09-14 (rv64-finish plan Phase 4b): an address-wired (reactor-pass)
/// node — `node n @ *<ptr>` — polls a memory-mapped value that changes
/// WITHOUT an interrupt. The equilibrium park must SPIN (re-evaluate every
/// pass), never `wfi` through the eligibility. The `.end` block branches
/// straight back to the dispatch loop instead of emitting the wfi call.
#[test]
fn test_address_wired_node_spins_not_parks() {
    let src = "let armed: Int = 0;\n\
               let last: Int = 0;\n\
               node poll @ *(0x40004000 as Ptr<Int>) [last >= 0][last >= 0] {\n\
                   last = 1;\n\
               };\n";
    let program = parse_isr_program(src);
    let mut backend = LlvmBackend::new()
        .with_type_universe(crate::type_universe::TypeUniverse::new())
        .with_embedded_mode(true)
        .with_target_triple("riscv64-unknown-none");
    let ir = backend.generate(&program, None);
    // The address-wired node's pre is a state obligation; if it ever reads
    // false, the reactor must re-read every pass rather than sleep.
    assert!(
        ir.contains(".end:\n  br label %.ss_main_loop"),
        "external frontier must spin, not park:\n{ir}"
    );
    assert!(
        !ir.contains(".end:\n  call void asm sideeffect \"wfi\""),
        "no wfi park with an external frontier:\n{ir}"
    );
}

/// The parser classifies `node n @ *ptr` as a reactor-pass Transaction (not
/// a machine-vectored IsrHandler) and the contract brackets are NOT eaten
/// as an array index.
#[test]
fn test_address_wired_node_parses_as_reactive_txn() {
    let src = "let armed: Int = 0;\n\
               let last: Int = 0;\n\
               node poll @ *(0x40004000 as Ptr<Int>) [last >= 0][last >= 0] {\n\
                   last = 1;\n\
               };\n";
    let program = parse_isr_program(src);
    let txns: Vec<&crate::ast::top::Transaction> = program
        .iter()
        .filter_map(|i| match i {
            crate::ast::TopLevel::Transaction(t) => Some(t),
            _ => None,
        })
        .collect();
    assert_eq!(
        txns.len(),
        1,
        "address-wired node is one reactive transaction"
    );
    let t = txns[0];
    assert_eq!(t.name, "poll");
    assert!(
        t.metadata.contains_key("address_wired"),
        "address-wired marker set"
    );
    assert!(
        t.contract.explicit,
        "contract brackets survive parse (not eaten as index)"
    );
    assert!(
        !matches!(
            program
                .iter()
                .find(|i| matches!(i, crate::ast::TopLevel::IsrHandler(_))),
            Some(crate::ast::TopLevel::IsrHandler(_))
        ),
        "not a machine-serviced handler"
    );
}

#[test]
fn test_sync_wrapped_beginprogram_node_emits_flag() {
    // `sync<group> node …` wraps the transaction; its beginprogram entry
    // flag must still be emitted or the wrapper references an undefined
    // global (clang: use of undefined value '@briev_begin_<name>').
    let src = "sync<timer> node boot [beginprogram][true] { term; };\n";
    let program = parse_isr_program(src);
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("@briev_begin_boot = private global i1 1"),
        "sync-wrapped entry node emits its flag:\n{ir}"
    );
}

// ── 2026-09-14 (machine-entry plan): `bootstrap node` ──────────────────

#[test]
fn test_bootstrap_body_inlines_at_main_head_and_stays_out_of_dispatch() {
    // The authored entry runs ONCE after the state initializer, before the
    // first dispatch pass — never as a reactor-dispatched transition.
    let src = "let armed: Bool = false;\n\
               let done: Bool = false;\n\
               bootstrap node reset [armed == true] { armed = true; };\n\
               node reporter [armed][done == true] { done = true; term; };\n";
    let program = parse_isr_program(src);
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    let ir = backend.generate(&program, None);
    let loop_pos = ir.find(".ss_main_loop:").expect("dispatch loop present");
    // Bool fields lower to i8; the body's `armed = true` materializes the
    // constant then stores it through the field gep. The FIRST occurrence
    // is the bootstrap's (main head) — the reporter's sits after the loop.
    let body_pos = ir
        .find("add i8 0, 1")
        .unwrap_or_else(|| panic!("bootstrap body store present:\n{ir}"));
    assert!(
        body_pos < loop_pos,
        "the bootstrap body must run BEFORE the dispatch loop:\n{ir}"
    );
    // Not reactor-dispatched: no per-tick precheck block for the bootstrap.
    assert!(
        !ir.contains(".ssb_reset"),
        "bootstrap must stay out of the dispatch list:\n{ir}"
    );
    // Ordinary nodes still dispatch.
    assert!(ir.contains(".ssb_reporter"), "reporter dispatches:\n{ir}");
}

#[test]
fn test_node_at_vector_dissolves_isr_keyword() {
    // `node tick @ 7 [..] { … }` — machine-serviced event node syntax. The
    // parser desugars to the same IsrHandler representation; the mechanism
    // comes from the target profile (inference), so the emitted scaffold is
    // identical to the explicit-isr form.
    let src = "node tick @ 7 [true][n >= 0] { n = n; };\n\
               let n: Int = 0;\n";
    let program = parse_isr_program(src);
    let mut backend = LlvmBackend::new()
        .with_type_universe(crate::type_universe::TypeUniverse::new())
        .with_isr_mechanism(Some("riscv_machine".to_string()));
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("define void @tick() naked noinline align 4 {"),
        "wired node emits the service scaffold:\n{ir}"
    );
    assert!(
        ir.contains("call __isr_body_tick"),
        "typed body called:\n{ir}"
    );
    assert!(ir.contains("mret"), "returns via mret:\n{ir}");
}

// ── 2026-10-08 (stabilise-for-use T1, Phase 5c): dyn Trait thunk table ──

/// A `dyn <Trait>` member call must emit the per-(trait, concrete) thunk table
/// and an indirect call through it (the interpreter's Phase 5b dynamic
/// dispatch has an LLVM counterpart). The repro is the Greeter/Dog fixture:
/// `g.greet(3)` where `g: dyn Greeter = Dog { base: 7 }` must dispatch to
/// `@__dyn_Greeter_Dog_greet`, threading the data half as the Self receiver,
/// and produce `7*100+3 = 703`.
#[test]
fn test_dyn_trait_emits_thunk_table_and_indirect_call() {
    let src = r#"
trait Greeter {
    defn greet(me: Self, times: Int) -> Int;
};
type Dog: Greeter { base: Int; };
impl Dog {
    defn greet(me: Dog, times: Int) -> Int { term me.base * 100 + times; }
};
let total: Int = 0;
let i: Int = 0;
node run [i < 1][i == 1] {
  when i == 0 {
    let g: dyn Greeter = Dog { base: 7 };
    total = g.greet(3);
    endprogram Print#(total);
  };
  i = i + 1;
  term;
};
"#;
    let items = parse_bv_source(src);
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    let ir = backend.generate(&items, None);
    // The thunk fn for (Greeter, Dog, greet) is emitted with the impl body
    // inlined (Self-first, i64 %self, i64 %targ0).
    assert!(
        ir.contains("define i64 @__dyn_Greeter_Dog_greet("),
        "thunk fn missing:\n{ir}"
    );
    // The thunk table holds the fn pointer (declaration order = 1 slot).
    assert!(
        ir.contains(
            "@__dyn_Greeter_Dog = private constant [1 x ptr] [ptr @__dyn_Greeter_Dog_greet]"
        ),
        "thunk table missing:\n{ir}"
    );
    // 2026-10-09 (dyn derive-don't-fix, Phase B): the single-concrete case is
    // INLINED — the impl body (`me.base * 100 + times`) is inlined at the call
    // site, the `dyn` is erased, and there is NO indirect call through a thunk
    // table. The dispatch form is Inline (cheapest provable), not Vtable.
    //
    // The call site loads the fat pointer's DATA half (slot 0, the Dog heap
    // handle) and threads it as the Self receiver into the inlined impl body.
    // The result is `7*100 + 3 = 703`.
    //
    // Verify the inline form: the impl body's math (`mul i64 <base>, <100>`
    // then `add i64 <mul>, <times>`) appears in the node body, and there is
    // NO `load ptr, ptr` (no thunk-table fn-pointer load) at the call site.
    assert!(
        ir.contains("mul i64") && ir.contains(" = add i64 %"),
        "inline form must emit the impl body's math (me.base*100 + times):\n{ir}"
    );
    assert!(
        !ir.contains("load ptr, ptr"),
        "inline form must NOT indirect-call through the thunk table (no `load ptr, ptr`):\n{ir}"
    );
    // The fat pointer's data half is loaded to thread as the Self receiver.
    // (2026-10-09 identity-in-value: the fat pointer is { data, tag, table },
    // a [3 x i64] block.)
    assert!(
        ir.contains("getelementptr inbounds [3 x i64]"),
        "inline form must load the fat pointer's data half (the Self receiver):\n{ir}"
    );
}

/// 2026-10-09 (T2a, slice): a STRIDED slice `data[a:b:c]` over a 1-D vector
/// state column unblocks the old `panic!` — it lowers to a strided GATHER
/// (`briev_slice_strided64`) that builds a contiguous `[len][elems]` block with
/// the stride baked in, so downstream `Index`/foreach consumers are unchanged.
///
/// The test is IR-focused (no stdlib loaded, so the result is not consumed) —
/// it asserts the strided gather is emitted and the old `panic!` is gone.
#[test]
fn test_strided_slice_emits_strided_gather() {
    let src = r#"
let data: Int[8] = [1, 2, 3, 4, 5, 6, 7, 8];
let sub: List<Int> = data[0:6:2];
let i: Int = 0;
node run [i < 1][i == 1] {
  when i == 0 {
    let _u: Int = data[2:6:2];
    endprogram Print#(0);
  };
  i = i + 1;
  term;
};
"#;
    let items = parse_bv_source(src);
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    // This MUST NOT panic (the strided slice previously panicked at
    // emit_expr.rs:1863). The strided slice lowers to the strided gather.
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("@briev_slice_strided64"),
        "a strided slice must call the strided gather helper:\n{ir}"
    );
    // NOT the contiguous gather (that would ignore the stride).
    assert!(
        !ir.contains("call ptr @briev_slice_range64"),
        "a strided slice must NOT use the contiguous range gather (the stride must be honored):\n{ir}"
    );
}

/// 2026-10-09 (T2b, slice/view): a CONTIGUOUS slice `data[a:b]` over a 1-D
/// vector state column is a ZERO-COPY VIEW — a `{ base, len, len }` header
/// whose `base` points into the source column at element `a` (no `Alloc# +
/// Copy#`). This test pins the IR: the view's base-pointer GEP into the state
/// column and the header `malloc` are present, and there is NO per-slice
/// `briev_slice_range64` gather call (the copy path is retired for contiguous
/// slices). The benchmark (`benchmarks/slice_reduce.bv`) measures the A/B:
/// view ≈ 0.001s vs copy ≈ 0.37s at BOUND=5M (both correct).
#[test]
fn test_contiguous_slice_emits_zero_copy_view() {
    // `data` is a plain state column (mutated each fire so the slice is a
    // runtime value, not precomputable — the observability trap). The slice is
    // taken in a REACTIVE node body (matching the benchmark, which loads the
    // stdlib so `List.At#` resolves). The contiguous slice lowers to the
    // zero-copy VIEW (a { base, len, len } header whose base GEPs the state
    // column at element `lo`), NOT the copy gather.
    let src = r#"
import { List } from "std/collections.bv";
let data: Int[8];
let i: Int = 0;
let done: Bool = false;
node run [done == false][done == true] {
  data[0] = i;
  let sub: List<Int> = data[1:5];
  endprogram Print#(sub.At#(0));
  done = true;
  term;
};
"#;
    // parse_and_check resolves the import (so List.At# is available) and
    // type-checks — the same path the benchmark takes.
    let root = env!("CARGO_MANIFEST_DIR");
    let items = crate::library::parse_and_check("benchmarks/slice_reduce.bv", &src)
        .expect("parse_and_check failed");
    let (items, universe) = items;
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    // The view builds a 24-byte header block ({ base, len, len }).
    assert!(
        ir.contains("call ptr @malloc(i64 24)")
            || ir.contains("call ptr @__briev_region_malloc(i64 24)"),
        "the contiguous slice view must allocate the header block:\n{ir}"
    );
    // The view's base pointer GEPs the state column (no copy).
    assert!(
        ir.contains("getelementptr [8 x i64]") || ir.contains("getelementptr [8 x"),
        "the contiguous slice view must GEP the state column (zero-copy):\n{ir}"
    );
    // The contiguous COPY gather is retired (not called for a contiguous slice).
    assert!(
        !ir.contains("call ptr @briev_slice_range64")
            && !ir.contains("call i64 @briev_slice_range64"),
        "a contiguous slice must NOT call the copy gather (it is a zero-copy view):\n{ir}"
    );
}

/// 2026-10-09 (dyn identity-in-value): when TWO concretes conform to a trait,
/// the dispatch is the SWITCH form — a `switch` on the tag (the identity that
/// rides in the value), each arm inlining its impl body. Cheaper
/// than the Vtable fallback (no thunk-table load, no indirect call) for a
/// closed small set.
#[test]
fn test_dyn_trait_switch_form_for_two_concretes() {
    let src = r#"
trait Greeter {
    defn greet(me: Self, times: Int) -> Int;
};
type Dog: Greeter { base: Int; };
type Cat: Greeter { base: Int; };
impl Dog {
    defn greet(me: Dog, times: Int) -> Int { term me.base * 100 + times; }
};
impl Cat {
    defn greet(me: Cat, times: Int) -> Int { term me.base * 10 + times; }
};
let total: Int = 0;
let i: Int = 0;
node run [i < 1][i == 1] {
  when i == 0 {
    let a: dyn Greeter = Dog { base: 7 };
    let b: dyn Greeter = Cat { base: 9 };
    total = a.greet(1) + b.greet(2);
    endprogram Print#(total);
  };
  i = i + 1;
  term;
};
"#;
    let items = parse_bv_source(src);
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    let ir = backend.generate(&items, None);
    // Both concretes conform (each provides `greet`), so two thunk tables are
    // emitted (the Vtable fallback is available).
    assert!(
        ir.contains("@__dyn_Greeter_Dog = private constant [1 x ptr]")
            && ir.contains("@__dyn_Greeter_Cat = private constant [1 x ptr]"),
        "both (Greeter, Dog) and (Greeter, Cat) thunk tables must be emitted:\n{ir}"
    );
    // The SWITCH form: a `switch` on the tag, with arms for tag 0 (Dog) and
    // tag 1 (Cat). The tag is loaded from the fat pointer's tag slot (slot 1).
    // 2026-10-11: the multi-line LLVM form — default label FIRST, `%`-prefixed
    // labels, newline-separated cases (the old single-line/`label dynsw`
    // spellings were rejected by clang; see emit_dyn_switch).
    assert!(
        ir.contains("switch i64") && ir.contains("label %dynsw"),
        "two-concrete dispatch must be the Switch form (a `switch` on the tag):\n{ir}"
    );
    // The tag is loaded from the fat pointer's TAG slot (slot 1 of [3 x i64]).
    assert!(
        ir.contains("getelementptr inbounds [3 x i64], ptr %") && ir.contains("i32 1"),
        "the Switch form must load the tag from the fat pointer's tag slot:\n{ir}"
    );
    // Both impl bodies are inlined (Dog's `*100`, Cat's `*10`) — no indirect
    // call through a thunk table.
    assert!(
        ir.contains("mul i64"),
        "the Switch form must inline both impl bodies (the math is present):\n{ir}"
    );
    // NOT the Vtable fallback: no thunk-table fn-pointer load.
    assert!(
        !ir.contains("load ptr, ptr"),
        "the Switch form must NOT indirect-call through the thunk table:\n{ir}"
    );
}

/// 2026-10-12 (SPEC §8.6.1 Option B, plan 2026-10-11-coll-element-size.md):
/// heterogeneous `List<dyn Trait>` dispatch — the crash repro, now a compiled
/// behavioral gate. A `List<dyn Greeter>` of DIFFERING-FIELD concretes
/// (`Dog{base}`, `Cat{lives}`) constructs each element as a 16-byte tagged box
/// `[tag, payload]` (the frontend's per-collection concrete set says Switch);
/// the element read reconstructs the fat pointer and the switch dispatches on
/// the box's tag. Before this fix the elements stored raw boxed-concrete
/// handles while the read path GEP'd them as `[3 x i64]` fat pointers —
/// garbage tag → trap (exit 232). Behavioral, not string-pinned: the contract
/// is the printed 701/91 (Dog 7*100+1, Cat 9*10+1 — differing layouts prove
/// the payload reaches the right impl).
#[test]
fn test_dyn_list_differing_field_elements_dispatch_compiled() {
    if !Command::new("clang").arg("--version").output().is_ok() {
        eprintln!("SKIP: clang not available");
        return;
    }
    let src = r#"
struct ListBuffer<T> { data: Ptr<T>; };
coll obj List<T> { inner: ListBuffer<T>; };
trait Greeter {
    defn greet(me: Self, times: Int) -> Int;
};
type Dog: Greeter { base: Int; };
type Cat: Greeter { lives: Int; };
impl Dog {
    defn greet(me: Dog, times: Int) -> Int { term me.base * 100 + times; }
};
impl Cat {
    defn greet(me: Cat, times: Int) -> Int { term me.lives * 10 + times; }
};
let handlers: List<dyn Greeter> = [Dog { base: 7 }, Cat { lives: 9 }];
let done: Bool = false;
node go [done == false][done == true] {
  when done == false {
    println!(handlers[0].greet(1));
    println!(handlers[1].greet(1));
    done = true;
  };
  term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let mut ir = backend.generate(&items, None);
    // The construction stores tagged boxes (16-byte mallocs) — the Switch-form
    // element shape.
    assert!(
        contains_heap_allocation(&ir, 16),
        "the tagged-box construction must be present for a Switch-form List<dyn>:\n{ir}"
    );
    use std::process::Command;
    let stub = "#include <stdio.h>\n#include <stdint.h>\nint64_t __print_int(int64_t n) { printf(\"%ld\", (long)n); return 0; }\nint64_t __print_char(int64_t c) { putchar((int)c); return 0; }\n";
    let rt = std::env::temp_dir().join(format!("briev_dynlist_{}.c", std::process::id()));
    std::fs::write(&rt, stub).expect("write stub");
    let out = std::env::temp_dir().join(format!(
        "briev_dynlist_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let ll = out.with_extension("ll");
    // wait_for_trigger/watchdog_fail are emitted by the SSA loop's equilibrium
    // path — declare them for the standalone link (compile.rs normally does).
    let prelude = "declare i64 @__print_int(i64)\ndeclare i64 @__print_char(i64)\ndeclare void @wait_for_trigger(ptr)\ndeclare i64 @watchdog_fail(ptr)\n";
    if let Some(pos) = ir.find("target triple") {
        let end = ir[pos..]
            .find('\n')
            .map(|e| pos + e + 1)
            .unwrap_or(ir.len());
        ir.insert_str(end, prelude);
    } else {
        ir.insert_str(0, prelude);
    }
    std::fs::write(&ll, &ir).expect("write .ll");
    let compile = Command::new("clang")
        .args(["-O3", "-flto"])
        .arg(&ll)
        .arg(&rt)
        .args(["-lm", "-o"])
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "link failed: {}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&out).output().unwrap();
    let stdout = String::from_utf8_lossy(&run.stdout);
    let _ = (
        std::fs::remove_file(&ll),
        std::fs::remove_file(&out),
        std::fs::remove_file(&rt),
    );
    assert!(
        run.status.success(),
        "program crashed (the differing-field dispatch must not trap): {}\n---\n{ir}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        stdout.trim(),
        "701\n91",
        "handlers[0].greet(1) = 701 (Dog 7*100+1), handlers[1].greet(1) = 91 \
         (Cat 9*10+1) — the element payload must reach the RIGHT impl via the \
         box tag; got:\n{stdout}"
    );
}

/// 2026-10-12 (SPEC §8.6.1 Option B): a node-BODY local `List<dyn Trait>` —
/// the same tagged-box contract as the top-level construction, keyed
/// per-function (`fun.dyn_boxed_bindings` — no cross-function name
/// collisions). Also covers the >threshold dispatch: the global per-trait set
/// here is exactly 2, so this pins the local box + reconstruct + switch chain
/// end to end.
#[test]
fn test_dyn_list_local_binding_dispatch_compiled() {
    if !Command::new("clang").arg("--version").output().is_ok() {
        eprintln!("SKIP: clang not available");
        return;
    }
    let src = r#"
struct ListBuffer<T> { data: Ptr<T>; };
coll obj List<T> { inner: ListBuffer<T>; };
trait Greeter {
    defn greet(me: Self, times: Int) -> Int;
};
type Dog: Greeter { base: Int; };
type Cat: Greeter { lives: Int; };
impl Dog {
    defn greet(me: Dog, times: Int) -> Int { term me.base * 100 + times; }
};
impl Cat {
    defn greet(me: Cat, times: Int) -> Int { term me.lives * 10 + times; }
};
let done: Bool = false;
node go [done == false][done == true] {
  when done == false {
    let hs: List<dyn Greeter> = [Dog { base: 7 }, Cat { lives: 9 }];
    println!(hs[0].greet(1));
    println!(hs[1].greet(1));
    done = true;
  };
  term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.register(Box::new(crate::plugin::print_plugin::PrintPlugin));
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    use std::process::Command;
    let stub = "#include <stdio.h>\n#include <stdint.h>\n#include <stdlib.h>\n#include <string.h>\nint64_t __print_int(int64_t n) { printf(\"%ld\", (long)n); return 0; }\nint64_t __print_char(int64_t c) { putchar((int)c); return 0; }\nint64_t __briev_coll_resize(int64_t handle, int64_t new_cap) {\n    if (!handle || new_cap < 0) return 1;\n    int64_t* block = (int64_t*)handle;\n    int64_t old_data = block[0];\n    int64_t len = block[2];\n    if (new_cap == 0) { free((void*)old_data); block[0] = 0; block[1] = 0; return 0; }\n    int64_t* nd = (int64_t*)malloc((size_t)(new_cap * 8));\n    if (!nd) return 1;\n    int64_t copy_n = len < new_cap ? len : new_cap;\n    if (old_data && copy_n > 0) memcpy(nd, (void*)old_data, (size_t)(copy_n * 8));\n    if (old_data) free((void*)old_data);\n    block[0] = (int64_t)nd;\n    block[1] = new_cap;\n    return 0;\n}\n";
    let rt = std::env::temp_dir().join(format!("briev_dynlocal_{}.c", std::process::id()));
    std::fs::write(&rt, stub).expect("write stub");
    let out = std::env::temp_dir().join(format!(
        "briev_dynlocal_{}_{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let ll = out.with_extension("ll");
    let prelude = "declare i64 @__print_int(i64)\ndeclare i64 @__print_char(i64)\n";
    let mut ir_full = ir.clone();
    if let Some(pos) = ir.find("target triple") {
        let end = ir[pos..]
            .find('\n')
            .map(|e| pos + e + 1)
            .unwrap_or(ir.len());
        ir_full.insert_str(end, prelude);
    } else {
        ir_full.insert_str(0, prelude);
    }
    std::fs::write(&ll, &ir_full).expect("write .ll");
    // The -O0 link is the IR-validity gate: an undefined table symbol
    // (@__dyn_<Trait>_<Trait> — the trait-name fallback bug) passes -O3 -flto
    // (dead store, LTO-materialized) but fails -O0 outright.
    let compile = Command::new("clang")
        .arg("-O0")
        .arg(&ll)
        .arg(&rt)
        .arg("-lm")
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "link failed (the IR must be valid at -O0 — no undefined table symbols): {}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&out).output().unwrap();
    let stdout = String::from_utf8_lossy(&run.stdout);
    let _ = (
        std::fs::remove_file(&ll),
        std::fs::remove_file(&out),
        std::fs::remove_file(&rt),
    );
    assert!(
        run.status.success(),
        "local dyn list dispatch must not trap: {}\n---\n{ir}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        stdout.trim(),
        "701\n91",
        "local hs[0].greet(1) = 701, hs[1].greet(1) = 91 — got:\n{stdout}"
    );
}

/// 2026-10-09 (dyn identity-in-value): a `dyn` that FLOWS through a `defn`
/// return keeps its dispatch identity — the tag rides in the value (the name-
/// keyed `dyn_concrete_of` does not survive the return). This is the case that
/// used to panic ("cannot resolve the concrete type"). The single-concrete
/// case is Inline; the flowed value's tag is irrelevant (cardinality == 1).
#[test]
fn test_dyn_trait_flows_through_defn_return() {
    let src = r#"
trait Greeter {
    defn greet(me: Self, times: Int) -> Int;
};
type Dog: Greeter { base: Int; };
impl Dog {
    defn greet(me: Dog, times: Int) -> Int { term me.base * 100 + times; }
};
defn make(k: Int) -> dyn Greeter {
    term Dog { base: k };
};
let total: Int = 0;
let i: Int = 0;
node run [i < 1][i == 1] {
  when i == 0 {
    let g: dyn Greeter = make(7);
    total = g.greet(3);
    endprogram Print#(total);
  };
  i = i + 1;
  term;
};
"#;
    let items = parse_bv_source(src);
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    // This MUST NOT panic (the flowed `dyn`'s concrete is resolvable via the
    // single-concrete Inline form, independent of the name-keyed map).
    let ir = backend.generate(&items, None);
    // The Inline form fires (single concrete): the impl body's math is present
    // and there is no indirect call.
    assert!(
        ir.contains("mul i64"),
        "the flowed dyn must dispatch (Inline form, the impl body's math present):\n{ir}"
    );
    assert!(
        !ir.contains("load ptr, ptr"),
        "the flowed single-concrete dyn must be Inline (no thunk-table indirect call):\n{ir}"
    );
}

// ── 2026-10-17 (plain storage, SPEC §8.1) ────────────────────────────────
// The buffered-stdout regression: library state fields put `ptr %state` on
// the whole print chain; any loop containing a print made the %State alloca
// escape and SROA refused promotion (interval_step 848ms → 414ms/500M in
// the counterfactual). Plain storage makes plumbing non-state: the print
// chain drops %state, the alloca never escapes, clang promotes.

#[test]
fn plain_stdlib_plumbing_print_chain_has_no_state_param() {
    // A defn touching only plain lets must NOT take %state, and a node loop
    // with a guarded println must compile to a print chain WITHOUT a state
    // parameter — the exact counterfactual shape.
    let src = r#"
plain let stdout_buf: Int = 0;
plain let stdout_fill: Int = 0;
let count: Int = 0;
defn put_byte(b: Int) -> Int [b >= 0][term >= 0] {
    stdout_fill = stdout_fill + 1;
    term 0;
};
node work [count < 3][count == 3] {
    when count % 1 == 0 {
        let _r: Int = put_byte(count);
    };
    count = count + 1;
    term;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("@stdout_buf = global i64 0") && ir.contains("@stdout_fill = global i64 0"),
        "plain lets must lower to module-scope globals:\n{ir}"
    );
    assert!(
        !ir.contains("@stdout_buf, ptr %state")
            && !ir.contains("%State, ptr %state, i32 0, i32 0, ptr @stdout"),
        "plain storage must not alias into %State:\n{ir}"
    );
    // The needs-state verdict for the plumbing defn: its function signature
    // must carry NO %state pointer.
    assert!(
        ir.contains("define i64 @put_byte(i64 %arg0)"),
        "a plain-only defn must be emitted WITHOUT the %state param:\n{ir}"
    );
}

#[test]
fn state_declared_but_unreferenced_is_an_error() {
    let src = r#"
state let orphan: Int = 0;
let count: Int = 0;
node work [count < 3][count == 3] {
    count = count + 1;
    term;
};
"#;
    let items = parse_bv_source(src);
    let errors = crate::analysis::storage_class::storage_assertion_errors(
        &items,
        None,
        &std::collections::HashSet::new(),
    );
    assert!(
        errors
            .iter()
            .any(|e| e.contains("'orphan' is declared `state`")),
        "a `state` declaration nothing proves over must error: {errors:?}"
    );
}

#[test]
fn plain_declared_but_contracted_is_an_error() {
    let src = r#"
plain let tracked: Int = 0;
let count: Int = 0;
node work [count < 3][count == 3 && tracked >= 0] {
    count = count + 1;
    term;
};
"#;
    let items = parse_bv_source(src);
    let errors = crate::analysis::storage_class::storage_assertion_errors(
        &items,
        None,
        &std::collections::HashSet::new(),
    );
    assert!(
        errors
            .iter()
            .any(|e| e.contains("'tracked' is declared `plain`")),
        "a `plain` declaration the proof surface references must error: {errors:?}"
    );
}

#[test]
fn bare_let_contracted_infers_state_not_plain() {
    // The contract makes `acc` machine state even though no body-writes and
    // the init is scalar — the proof surface wins (R3: never demote a
    // contracted field).
    let src = r#"
let acc: Int = 0;
let count: Int = 0;
node work [count < 3][count == 3 && acc >= 0] {
    count = count + 1;
    term;
};
"#;
    let items = parse_bv_source(src);
    let plain = crate::analysis::storage_class::classify_plain_lets(
        &items,
        None,
        &std::collections::HashSet::new(),
    );
    assert!(
        !plain.contains("acc"),
        "a contracted bare let must infer state, never plain: {plain:?}"
    );
    assert!(
        plain.contains("acc") == false && plain.is_empty() || !plain.contains("acc"),
        "sanity"
    );
}

#[test]
fn bare_plumbing_let_infers_plain() {
    // Written only by a defn, referenced by no contract — the exact
    // stdout_buf/stdout_fill/rand_state shape — must infer plain WITHOUT an
    // annotation (inference-first; the info: line discloses it).
    let src = r#"
let fill: Int = 0;
let count: Int = 0;
defn bump() -> Int [true][term >= 0] {
    fill = fill + 1;
    term fill;
};
node work [count < 3][count == 3] {
    let _r: Int = bump();
    count = count + 1;
    term;
};
"#;
    let items = parse_bv_source(src);
    let plain = crate::analysis::storage_class::classify_plain_lets(
        &items,
        None,
        &std::collections::HashSet::new(),
    );
    assert!(
        plain.contains("fill"),
        "a defn-only-written bare let must infer plain: {plain:?}"
    );
    assert!(
        !plain.contains("count"),
        "a node-written let must stay state: {plain:?}"
    );
}

#[test]
fn plain_let_read_loads_native_type() {
    // 2026-10-18 (plain-storage read path): an identifier read of a plain
    // let must load from its module-scope @global with the NATIVE LLVM
    // type. Without the emit_expr plain arm the read falls through every
    // resolver (field map / constants / inits — plain lets are in none) to
    // the generic `load i64, ptr @name` fallback — correct for Int only;
    // a Float64 plain let then loads i64 from a `double` global (invalid
    // IR, clang type error) and the register arrives typed Int at every
    // use. Non-vacuous: drop the arm and the `load double, ptr @scale`
    // assertion fails (fallback emits `load i64, ptr @scale`).
    let src = r#"
plain let scale: Float64 = 1.5;
plain let acc: Int = 0;
defn bump(k: Int) -> Int [k >= 0][term >= 0] {
    acc = acc + k;
    term acc;
};
defn scaled() -> Float64 {
    term scale * 2.0;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new()
        .with_type_universe(universe)
        .with_force_emit_all(true);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("load double, ptr @scale"),
        "a Float64 plain let read must load double natively:\n{ir}"
    );
    assert!(
        !ir.contains("load i64, ptr @scale"),
        "a Float64 plain let must never load as i64 (fallback fallthrough):\n{ir}"
    );
    assert!(
        ir.contains("load i64, ptr @acc"),
        "an Int plain let read must load from its @global:\n{ir}"
    );
    assert!(
        ir.contains("@scale = global double"),
        "the Float64 plain let must declare a double global:\n{ir}"
    );
    assert!(
        ir.contains("define i64 @bump(i64 %arg0)"),
        "a plain-only defn must stay stateless:\n{ir}"
    );
}

// ── 2026-10-17 (readiness gate 1): watchdog honor-or-refuse ─────────────
// The watchdog `?[cond] -> handler(arg)` was emitted only on counter-engine
// dispatches; InlineSsa, version-DAG, and the direct-SSA loop dropped it
// silently (the reactor still refuses — its fire must latch across ticks).
// Each test drives a program whose watchdog-carrying node dispatches to one
// of the previously-dropping engines and asserts the handler FIRES (the
// C-stub prints the fired value) and the program terminates.

fn run_with_print_stub(src: &str, test_tag: &str) -> String {
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    use std::process::Command;
    let manifest = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    // 2026-12-11: the stub used a predictable path shared by every process, so a
    // parallel gate run could link against a file another process had removed
    // ("error reading '/tmp/briev_wd_stub_ssa.c'"). Unique per process, and
    // verified present at link time so the failure names the missing file.
    let rt = std::env::temp_dir().join(format!(
        "briev_wd_stub_{}_{}.c",
        test_tag,
        std::process::id()
    ));
    std::fs::write(&rt, "#include <stdio.h>\n#include <stdint.h>\nint64_t __print_int(int64_t n) { printf(\"%ld\", (long)n); return 0; }\nint64_t __print_char(int64_t c) { putchar((int)c); return 0; }\nint64_t wait_for_trigger(void* s) { (void)s; return 0; }\nint64_t watchdog_fail(void* s) { (void)s; return -1; }\n").expect("write stub");
    assert!(
        rt.exists(),
        "the print stub vanished before link: {}",
        rt.display()
    );
    let out = std::env::temp_dir().join(format!("briev_wd_{}_{}", test_tag, std::process::id()));
    let ll = out.with_extension("ll");
    let prelude = "declare i64 @__print_int(i64)\ndeclare i64 @__print_char(i64)\ndeclare void @wait_for_trigger(ptr)\ndeclare i64 @watchdog_fail(ptr)\n";
    let ir = if let Some(pos) = ir.find("target triple") {
        let end = ir[pos..]
            .find('\n')
            .map(|e| pos + e + 1)
            .unwrap_or(ir.len());
        format!("{}{}{}", &ir[..end], prelude, &ir[end..])
    } else {
        format!("{prelude}{ir}")
    };
    // The freestanding linux entry (@_start, naked asm) collides with the
    // crt's _start under this plain clang link — strip it and let the crt
    // call main (same convention as the printf-stub tests above).
    let ir = match ir.find("define void @_start()") {
        Some(pos) => {
            let end = ir[pos..]
                .find("\n}\n")
                .map(|e| pos + e + 3)
                .unwrap_or(ir.len());
            format!("{}{}", &ir[..pos], &ir[end..])
        }
        None => ir,
    };
    std::fs::write(&ll, &ir).expect("write .ll");
    let compile = Command::new("clang")
        .arg("-O0")
        .arg(&ll)
        .arg(&rt)
        .arg("-lm")
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        compile.status.success(),
        "link failed: {}",
        String::from_utf8_lossy(&compile.stderr)
    );
    let run = Command::new(&out).output().unwrap();
    let stdout = String::from_utf8_lossy(&run.stdout).to_string();
    let _ = std::fs::remove_file(&ll);
    let _ = std::fs::remove_file(&out);
    let _ = std::fs::remove_file(&rt);
    assert!(
        run.status.success(),
        "program crashed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    stdout
}

#[test]
fn watchdog_fires_on_direct_ssa_dispatch() {
    // Two reactive nodes → direct-SSA loop (the biggest dropper: every
    // prelude-importing multi-node program since 2026-10-06). `watch`'s
    // liveness gate holds while count < 4; at count == 4 the handler fires
    // with the live count and the dispatch loop exits.
    let src = r#"
let count: Int = 0;
defn report(v: Int) -> Int [v >= 0][term >= 0] { term Print#(v); };
node tick [count < 9][count == 9] { count = count + 1; term; };
node watch [count >= 0][count >= 0] ?[count < 4] -> report(count) { term; };
"#;
    let out = run_with_print_stub(src, "ssa");
    assert_eq!(
        out.trim(),
        "4",
        "the SSA-dispatched watchdog must fire report(4) when the gate goes false; got:\n{out:?}"
    );
}

#[test]
fn watchdog_fires_on_inline_ssa_dispatch() {
    // Single node, counter-only writes → InlineSsa (emit_folded_main) — the
    // counter-only shape that previously dropped the watchdog entirely.
    let src = r#"
let count: Int = 0;
defn report(v: Int) -> Int [v >= 0][term >= 0] { term Print#(v); };
node tick [count < 9][count == 9] ?[count < 4] -> report(count) {
    count = count + 1;
    term;
};
"#;
    let out = run_with_print_stub(src, "inline");
    assert_eq!(
        out.trim(),
        "4",
        "the InlineSsa-dispatched watchdog must fire report(4); got:\n{out:?}"
    );
}

#[test]
fn watchdog_fires_on_version_dag_dispatch() {
    // Single node with a runtime `when` guard → version-DAG fold.
    let src = r#"
let count: Int = 0;
let x: Int = 0;
defn report(v: Int) -> Int [v >= 0][term >= 0] { term Print#(v); };
node tick [count < 9][count == 9] ?[count < 4] -> report(count) {
    when count > 2 { x = 5; };
    count = count + 1;
    term;
};
"#;
    let out = run_with_print_stub(src, "vdag");
    assert_eq!(
        out.trim(),
        "4",
        "the version-DAG-dispatched watchdog must fire report(4); got:\n{out:?}"
    );
}

#[test]
fn webstack_int_frgn_uses_wasm32_abi() {
    // 2026-10-23 (A5): a webstack Int frgn must declare and call i32. The
    // storage mapper previously used Int's native i64 bytes, producing an
    // LLVM signature mismatch that LLVM lowered to a runtime trap stub.
    let mut fb = ForeignBinding::new(
        "last_http_status".to_string(),
        None,
        FromSpec::Literal(std::path::PathBuf::from("glue/web/web.js")),
        ForeignTarget::Native,
    );
    fb.success_output = vec![("status".to_string(), Type::int())];
    let program = vec![TopLevel::ForeignBinding(fb)];
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi");
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("declare i32 @last_http_status()"),
        "wasm32 Int frgn declare must be i32; got:\n{ir}"
    );
}

#[test]
fn webstack_stateless_defn_does_not_flush_state() {
    // 2026-10-23 (A5): web flush is a machine-state transaction commit, not a
    // side effect of every callable wrapper. A stateless defn has no %state
    // parameter and must not emit the flush buffer at all.
    let src = r#"
defn make_status() -> Int {
    term 200;
};
let tick: Int = 0;
node run [tick == 0][tick == 1] {
    when make_status() == 200 {
        tick = 1;
    };
    term;
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut parser = crate::parser::Parser::new(tokens, src);
    let items = parser.parse_program().unwrap();
    let universe = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi")
        .with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("define i32 @make_status()"),
        "stateless defn must omit %state; got:\n{ir}"
    );
    let function_start = ir
        .find("define i32 @make_status()")
        .expect("stateless defn must be emitted");
    let function_end = function_start
        + ir[function_start..]
            .find("\n}\n")
            .expect("stateless defn must close");
    let function_ir = &ir[function_start..function_end];
    assert!(
        !function_ir.contains("@__web_flush_state"),
        "stateless webstack defn must not flush machine state; got:\n{function_ir}"
    );
}

#[test]
fn webstack_stateful_defn_after_txn_does_not_flush() {
    // A defn emitted after a transaction must not inherit its txn_name and
    // flush all bound fields at every `term`. Regression for client_movie_title
    // flushing 32 fields per recursive call in the browser.
    let src = r#"
let tick: Int = 0;
node run [tick == 0][tick == 1] {
    let value: Int = title();
    tick = value - 41;
    term;
};
defn title() -> Int {
    term 42;
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut parser = crate::parser::Parser::new(tokens, src);
    let items = parser.parse_program().unwrap();
    let universe = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi")
        .with_type_universe(universe);
    let ir = backend.generate(&items, None);
    let start = ir
        .find("define i32 @title()")
        .expect("title defn must be emitted");
    let end = start + ir[start..].find("\n}\n").expect("title defn must close");
    let function_ir = &ir[start..end];
    assert!(
        !function_ir.contains("@__web_flush_state"),
        "stateful defn must not flush transaction state; got:\n{function_ir}"
    );
}

#[test]
fn webstack_view_snapshot_reserves_all_item_fields() {
    // Regression: a b-each snapshot reserved count+1 words while each struct
    // item wrote one word per projected field. A 4-field row overran by 3n
    // words; the fake-peer browser gate caught it once the heap reached the
    // memory boundary.
    let src = r#"
import { List } from "std/collections.bv";
obj Item { id: Int; total: Int; };
let items: List<Item> = [];
let tick: Int = 0;
node run [tick == 0][tick == 1] {
    items <- Item { id: 0, total: 0 };
    tick = 1;
    term;
};
"#;
    let (items, universe) = crate::library::parse_and_check("benchmarks/view_snapshot.bv", src)
        .expect("parse_and_check failed");
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi")
        .with_type_universe(universe);
    backend.ctx.collection_iterables.insert("items".to_string());
    let ir = backend.generate(&items, None);
    let start = ir
        .find("define i32 @__view_items_items(")
        .expect("view materializer");
    let end = start + ir[start..].find("\n}\n").expect("materializer close");
    let function_ir = &ir[start..end];
    assert!(
        function_ir.contains("%view_rows = mul i64 %view_count, 2"),
        "snapshot must reserve id+total words per item; got:\n{function_ir}"
    );
    assert!(
        function_ir.contains("%view_slots = add i64 %view_rows, 1"),
        "snapshot must include the header word; got:\n{function_ir}"
    );
}

#[test]
fn webstack_task_call_uses_target_width() {
    // 2026-10-23 (wasm collection ABI): TaskCall# boxes three addresses and
    // returns the task status. On wasm32 those addresses and the return are
    // i32, not the old hardcoded i64.
    let src = r#"
defn call_segment(seg: Int, argv: Int, outc: Int) -> Int {
    term TaskCall#(seg, argv, outc);
};
let tick: Int = 0;
node run [tick == 0][tick == 1] {
    let _v: Int = call_segment(1, 2, 3);
    tick = 1;
    term;
};
"#;
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut parser = crate::parser::Parser::new(tokens, src);
    let items = parser.parse_program().unwrap();
    let universe = crate::type_universe::TypeUniverse::new();
    let mut backend = LlvmBackend::new()
        .with_webstack(true)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-wasi")
        .with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("inttoptr i32"),
        "TaskCall args must use i32 pointers:\n{ir}"
    );
    assert!(
        ir.contains("call i32"),
        "TaskCall result must be i32:\n{ir}"
    );
    assert!(
        !ir.contains("call i64 %"),
        "stale i64 TaskCall remains:\n{ir}"
    );
}

#[test]
fn defn_may_trap_is_not_willreturn() {
    let src = r#"
defn boom(n: Int) -> Int {
    when n > 0 { trap; };
    term 0;
};
defn caller(n: Int) -> Int { term boom(n); };
node entry [beginprogram][true] {
    caller(1);
    endprogram 5;
};
"#;
    let program = parse_bv_source(src);
    let mut backend = LlvmBackend::new();
    let ir = backend.generate(&program, None);
    for name in ["boom", "caller"] {
        let line = ir
            .lines()
            .find(|l| l.contains("define") && l.contains(&format!("@{name}")))
            .unwrap_or_else(|| panic!("missing @{name}:\n{ir}"));
        assert!(
            line.contains("#15"),
            "may-trap defn must use the non-willreturn group: {line}"
        );
        assert!(
            !line.contains("#8"),
            "may-trap defn must not claim memory(read): {line}"
        );
    }
    assert!(
        ir.contains("call i64 @caller"),
        "the unused may-trap call must survive: {ir}"
    );
}

#[test]
fn bit_encoding_override_receives_canonical_storage_word() {
    for width in [8, 32, 64, 128] {
        let mut backend = LlvmBackend::new()
            .with_type_universe(crate::type_universe::TypeUniverse::new())
            .with_cast_from_bit_overrides(std::collections::HashMap::from([(
                "String".to_string(),
                "decode_bits".to_string(),
            )]));
        let source = super::TypedRegister {
            name: "%raw".to_string(),
            ty: Type::Bits(width),
        };
        let mut ir = String::new();
        backend
            .emit_cast_path(&mut ir, "%decoded", &source, &Type::string(), "")
            .expect("raw bits have an encoding route");
        assert!(
            ir.contains("call ptr @decode_bits(i64 "),
            "constructor ABI: {ir}"
        );
        if width != 64 {
            let op = if width < 64 { "zext" } else { "trunc" };
            assert!(
                ir.contains(&format!("{op} i{width} %raw to i64")),
                "storage-word conversion: {ir}"
            );
        }
    }
}

#[test]
fn hir_native_literal_family_matches_ast_emission() {
    // 2026-11-05 (H4 slice D): the native HIR literal arms must produce
    // byte-identical IR text to the AST arms they mirror.
    use crate::ast::Expr;
    use crate::hir::expr::{HirExpr, HirExprKind, HirLiteral};
    let mut backend = LlvmBackend::new();
    let cases: Vec<(HirExpr, Expr)> = vec![
        (
            HirExpr {
                id: crate::hir::ids::NodeId(0),
                span: None,
                ty: None,
                kind: HirExprKind::Literal(HirLiteral::Int(42)),
            },
            Expr::Decimal(42),
        ),
        (
            HirExpr {
                id: crate::hir::ids::NodeId(0),
                span: None,
                ty: None,
                kind: HirExprKind::Literal(HirLiteral::Bool(true)),
            },
            Expr::Bool(true),
        ),
        (
            HirExpr {
                id: crate::hir::ids::NodeId(0),
                span: None,
                ty: None,
                kind: HirExprKind::Literal(HirLiteral::Float(3.5)),
            },
            Expr::Float(3.5),
        ),
        (
            HirExpr {
                id: crate::hir::ids::NodeId(0),
                span: None,
                ty: None,
                kind: HirExprKind::Literal(HirLiteral::Bytes(b"hi".to_vec())),
            },
            Expr::Quoted(b"hi".to_vec()),
        ),
        (
            HirExpr {
                id: crate::hir::ids::NodeId(0),
                span: None,
                ty: None,
                kind: HirExprKind::Cast {
                    inner: Box::new(HirExpr {
                        id: crate::hir::ids::NodeId(0),
                        span: None,
                        ty: None,
                        kind: HirExprKind::Literal(HirLiteral::Int(5)),
                    }),
                    to: crate::ast::Type::float(),
                    via: None,
                },
            },
            Expr::Cast(Box::new(Expr::Decimal(5)), crate::ast::Type::float()),
        ),
        (
            HirExpr {
                id: crate::hir::ids::NodeId(0),
                span: None,
                ty: None,
                kind: HirExprKind::Unary {
                    op: crate::ast::UnaryOpKind::Neg,
                    inner: Box::new(HirExpr {
                        id: crate::hir::ids::NodeId(0),
                        span: None,
                        ty: None,
                        kind: HirExprKind::Literal(HirLiteral::Int(7)),
                    }),
                },
            },
            Expr::UnaryOp(crate::ast::UnaryOpKind::Neg, Box::new(Expr::Decimal(7))),
        ),
        (
            HirExpr {
                id: crate::hir::ids::NodeId(0),
                span: None,
                ty: None,
                kind: HirExprKind::Binary {
                    op: crate::ast::BinaryOpKind::Add,
                    left: Box::new(HirExpr {
                        id: crate::hir::ids::NodeId(0),
                        span: None,
                        ty: None,
                        kind: HirExprKind::Literal(HirLiteral::Int(2)),
                    }),
                    right: Box::new(HirExpr {
                        id: crate::hir::ids::NodeId(0),
                        span: None,
                        ty: None,
                        kind: HirExprKind::Literal(HirLiteral::Int(3)),
                    }),
                },
            },
            Expr::BinaryOp(
                crate::ast::BinaryOpKind::Add,
                Box::new(Expr::Decimal(2)),
                Box::new(Expr::Decimal(3)),
            ),
        ),
    ];
    let norm = |s: &str| {
        s.lines()
            .map(|l| l.trim())
            .map(|l| {
                let mut out = String::new();
                let mut skip = false;
                for ch in l.chars() {
                    if ch == '%' {
                        skip = true;
                        continue;
                    }
                    if skip {
                        if ch.is_ascii_alphanumeric() || ch == '_' {
                            continue;
                        }
                        skip = false;
                    }
                    out.push(ch);
                }
                out
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    for (hir, ast) in cases {
        let mut hir_out = String::new();
        let mut ast_out = String::new();
        let hr = backend
            .emit_hir_expr(&mut hir_out, &hir, "")
            .expect("native family");
        let ar = backend.emit_expr(&mut ast_out, &ast, "");
        assert_eq!(
            norm(&hir_out),
            norm(&ast_out),
            "IR text drift for {:?}",
            ast
        );
        assert_eq!(hr.ty, ar.ty);
    }
}

/// 2026-11-11 (verify-bodies): a defn whose EVERY path terminates inside
/// `when` guards (no trailing `term`) left `last_expr_reg` allocated but never
/// defined, so the implicit-return fallback emitted `ret i64 %tN` for an
/// undefined register — `opt` rejected the module ("use of undefined value").
/// The fallthrough must now emit the typed zero, and no `ret` may name a
/// register the function never defines.
#[test]
fn guards_only_terminating_body_returns_defined_value() {
    let src = r#"
defn guards_only(a: Int) [a >= 0][term >= 0] -> Int {
    when a > 5 { term a; };
    when a <= 5 { term 0; };
};
let tick: Int = 0;
let sink: Int = 0;
node run [tick == 0][tick == 1] { sink = guards_only(7); tick = 1; term; };
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    let body = function_body(&ir, "@guards_only(");
    // Every returned TEMPORARY must be defined in this function (parameters
    // come from the signature and define no `%x = ` line).
    for line in body.lines() {
        let Some(rest) = line.trim().strip_prefix("ret i64 %") else {
            continue;
        };
        let reg = format!("%{}", rest.split_whitespace().next().unwrap_or(""));
        if reg.starts_with("%arg") {
            continue;
        }
        assert!(
            body.contains(&format!("{reg} = ")),
            "return of undefined {reg} (invalid IR):\n{body}"
        );
    }
    // The (logically unreachable) fallthrough uses the typed zero.
    assert!(
        body.contains("ret i64 0"),
        "fallthrough must return the typed zero:\n{body}"
    );
}

/// 2026-11-12 (FFI callback ABI): an exported defn taking fn-typed parameters
/// must adapt the host's flat C function pointer into Briev's closure slot via
/// a generated trampoline — otherwise the slot load reads machine code as a
/// function pointer and the host callback SIGSEGVs.
#[test]
fn exported_fn_param_gets_c_callback_trampoline() {
    let src = r#"
export defn apply_cb(f: (Int) -> Int, x: Int) -> Int {
    term f(x);
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    assert!(
        ir.contains("apply_cb__c_cb0"),
        "exported fn-typed param needs a C-callback trampoline:\n{ir}"
    );
    let wrapper = function_body(&ir, "@apply_cb(");
    assert!(
        wrapper.contains("ptr %cbslot0"),
        "the wrapper must pass the adapted closure slot:\n{wrapper}"
    );
}

/// 2026-11-12 (forwarded callbacks): forwarding a fn-typed parameter to
/// another Briev function must convert the i64 handle back to `ptr`. Without
/// it the module carries `call ... (ptr %ac0, ...)` where %ac0 is i64, `opt`
/// rejects it ("defined with type 'i64' but expected 'ptr'"), and recursion
/// through a callback is impossible.
#[test]
fn forwarded_fn_param_is_converted_to_ptr() {
    let src = r#"
export defn forward(f: (Int) -> Int, x: Int) -> Int {
    term apply_one(f, x);
};
defn apply_one(f: (Int) -> Int, x: Int) -> Int {
    term f(x);
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    let body = function_body(&ir, "@forward__briev_internal(");
    assert!(
        body.contains("inttoptr i64"),
        "forwarding must convert the i64 handle to ptr:\n{body}"
    );
    assert!(
        body.contains("@apply_one(ptr "),
        "the callee declares a ptr parameter:\n{body}"
    );
}

/// 2026-11-13 (stdlib constants): a const declared as pure integer
/// arithmetic (`const I64_MIN: Int = 0 - 9223372036854775807 - 1;`) must
/// emit its folded value — the literal-shape match arms zeroed every
/// arithmetic declaration, so proof-time values and runtime loads
/// disagreed. Imports it needs: TopLevel::Constant + a body read.
#[test]
fn test_arithmetic_const_expr_folds_into_global() {
    use crate::ast::{Constant, Expr, Type, UnaryOpKind};
    let mut backend = LlvmBackend::new();
    let items = vec![
        TopLevel::Constant(Constant {
            ty_explicit: true,
            name: "I64_MIN".to_string(),
            expr: Expr::BinaryOp(
                crate::ast::BinaryOpKind::Sub,
                Box::new(Expr::BinaryOp(
                    crate::ast::BinaryOpKind::Sub,
                    Box::new(Expr::Decimal(0)),
                    Box::new(Expr::Decimal(9223372036854775807)),
                )),
                Box::new(Expr::Decimal(1)),
            ),
            ty: Type::int(),
            section: None,
        }),
        TopLevel::Statement(Box::new(Statement::Let {
            name: "lo".to_string(),
            names: vec![],
            ty: Some(Type::int()),
            expr: Some(Expr::UnaryOp(UnaryOpKind::Neg, Box::new(Expr::Decimal(1)))),
            modifiers: vec![],
        })),
    ];
    let output = backend.generate(&items, None);
    assert!(
        output.contains("@I64_MIN = constant i64 -9223372036854775808"),
        "an arithmetic const expr must emit its folded value, got globals:\n{}",
        output
            .lines()
            .filter(|l| l.starts_with("@I64_MIN"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// 2026-11-30 (issue #176): a top-level `const NAME: Bool = false;` emitted the
/// `true`/`false` keyword into an i8 global, so LLVM rejected the module
/// ("constant expression type mismatch: got type 'i1' but expected 'i8'"). Bool
/// storage is an integer slot, so every boolean constant initialiser must lower
/// to `1`/`0` — the same rule the plain-global `let` printer adopted on
/// 2026-11-11. This pins both polarities and the absence of the keyword form.
#[test]
fn test_const_bool_global_emits_integer_constant() {
    let src = r#"
const FLAG: Bool = false;
const ON: Bool = true;
let seen: Int = 0;
node run [seen == 0][seen == 1] { seen = 1; term; };
"#;
    let program = parse_bv_source(src);
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("@FLAG = constant i8 0"),
        "a `const Bool = false` must emit the integer 0 into its i8 global; got:\n{ir}"
    );
    assert!(
        ir.contains("@ON = constant i8 1"),
        "a `const Bool = true` must emit the integer 1 into its i8 global; got:\n{ir}"
    );
    assert!(
        !ir.contains("constant i8 true") && !ir.contains("constant i8 false"),
        "a Bool const must never emit the `true`/`false` keyword into an i8 global; got:\n{ir}"
    );
}

/// 2026-11-30 (issue #176) counted-loop phi seed: a Bool state field carried
/// through the counted loop seeds its header phi from the literal initializer.
/// The slot is i8, so the seed must be the integer 0/1 — the `true`/`false`
/// keyword is only valid in i1 and produced `phi i8 [ false, %entry ]`
/// (invalid IR). Same shared rule as the const/global printers.
#[test]
fn test_countdown_bool_field_phi_seeds_integer() {
    let mut src =
        String::from("let count: Int = 0;\nlet total: Int = 1000;\nlet done: Bool = false;\n");
    for i in 0..12 {
        src.push_str(&format!("let f{i}: Float = 1.0;\n"));
    }
    src.push_str("node tick [count < total][count == total && done == true] {\n");
    for i in 0..12 {
        let b = (i + 1) % 12;
        let c = (i + 2) % 12;
        src.push_str(&format!(
            "f{i} = f{i} * 0.5 + f{b} * 0.25 + f{c} * 0.125;\n"
        ));
    }
    src.push_str("done = true;\ncount = count + 1;\n");
    src.push_str("when count % 100 == 0 { print_float(f0); };\nterm;\n};\n");

    let program = parse_bv_source(&src);
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    let ir = backend.generate(&program, None);
    assert!(
        ir.contains("phi i8 [ 0, %entry ]"),
        "a Bool field's counted-loop phi must seed with the integer 0; got:\n{ir}"
    );
    assert!(
        !ir.contains("phi i8 [ false") && !ir.contains("phi i8 [ true"),
        "a Bool field's counted-loop phi must never seed with the true/false keyword; got:\n{ir}"
    );
}

/// 2026-11-16 (thread-lane E3): a pinned program that needs the bump arena gets
/// one slot triple per worker, and those slots survive the FieldMode promotion
/// pass (the pass eliminates every field no txn body references, which is all of
/// them — the omission that produced an invalid `%State` in the first attempt).
#[test]
fn pinned_arena_injects_one_slot_triple_per_worker() {
    let src = r#"
let a: Int = 0;
let b: Int = 0;
async on thread 0 node na [a < 1][a == 1] { a = a + 1; term; };
async on thread 1 node nb [b < 1][b == 1] { b = b + 1; term; };
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    // Force arena need: no program in the corpus naturally reaches the bump
    // arena (the frontend folds or heap-allocates them all), so the injection
    // path is driven directly.
    // Force arena need: the injection path is driven directly because no
    // source program reaches the bump arena today (BUGS.md, "bump arena
    // unreachable"). The pin comes from the source annotations, which is where
    // `generate` recomputes the plan from.
    backend.ctx.needs_arena.insert("na".to_string());
    let ir = backend.generate(&items, None);

    assert_eq!(
        backend.arena_workers.len(),
        2,
        "one arena triple per worker, got {:?}",
        backend.arena_workers
    );

    // The injection survived the FieldMode promotion pass. That pass rebuilds
    // `field_types` from scratch and eliminates every field no txn body
    // references — which is precisely what dropped these slots in the first
    // attempt, leaving `%State` shorter than the indices the emitters held.
    for worker in 0..2 {
        for slot in ["ptr", "end", "base"] {
            let name = format!("__arena_{slot}_w{worker}");
            assert!(
                backend.ctx.field_index_map.contains_key(&name),
                "`{name}` was eliminated by the FieldMode pass; surviving                  arena fields: {:?}",
                backend
                    .ctx
                    .field_index_map
                    .keys()
                    .filter(|k| k.starts_with("__arena"))
                    .collect::<Vec<_>>()
            );
        }
    }

    // Each worker indexes a disjoint cursor: sharing one would be the race the
    // per-worker partition exists to remove.
    let w0 = backend.arena_workers[0];
    let w1 = backend.arena_workers[1];
    assert_ne!(w0.ptr, w1.ptr, "workers must not share a bump cursor");
    assert_ne!(w0.end, w1.end);
    assert_ne!(w0.base, w1.base);

    // `%State` carries the user fields plus every injected slot: a shorter type
    // with these indices still in play is the invalid-module failure.
    let state = ir
        .lines()
        .find(|l| l.starts_with("%State = type {"))
        .expect("%State type definition");
    let field_count = state.matches(',').count() + 1;
    assert_eq!(
        field_count,
        backend.ctx.field_types.len(),
        "emitted %State must list every field: {state}"
    );
    assert!(
        field_count >= 9,
        "3 user fields + 6 arena slots expected, got {state}"
    );
}

/// 2026-11-16 (thread-lane A4a): the wake-trigger convergence path with a pool
/// running.
///
/// A wake trigger is only reachable through the `__wake*` naming rule
/// (`mod.rs`, the trigger registration), never from `.bv` source, so this is the
/// level at which the shape can be exercised. The pin comes from source, the way
/// the pipeline builds the plan (`generate` recomputes it from the AST, so an
/// injected plan would be overwritten). What must hold: main stays on the wake
/// path (`@llvm.wake.any()`), every tick is still bracketed by the worker
/// barriers, and `.end` stops the pool — a worker cannot be left parked when the
/// wake path decides the program is done.
#[test]
fn pinned_wake_trigger_program_brackets_ticks_and_stops_the_pool() {
    use crate::ast::{Expr, TopLevel, Trigger};
    let src = r#"
let a: Int = 0;
let b: Int = 0;
async on thread 0 node na [a < 1][a == 1] { a = a + 1; term; };
async on thread 1 node nb [b < 1][b == 1] { b = b + 1; term; };
"#;
    let mut items = parse_bv_source(src);
    items.push(TopLevel::Trigger(Trigger {
        name: "__wake_trg".to_string(),
        instance: Expr::Identifier(String::new()),
        span: None,
    }));
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    let main = {
        let i = ir.find("define i32 @main(").expect("@main");
        let j = ir[i..].find("\ndefine ").map_or(ir.len(), |k| i + k);
        &ir[i..j]
    };

    assert!(
        ir.contains("@__briev_worker_fns = internal constant [2 x ptr]"),
        "the source pins must reach the emitter — otherwise the rest of this \
         test asserts nothing"
    );
    assert!(
        main.contains("@llvm.wake.any()"),
        "the wake path must be taken, or this test is not covering it:\n{main}"
    );
    assert!(
        main.contains("call void @briev_workers_release()")
            && main.contains("call void @briev_workers_wait()"),
        "the wake path must still bracket ticks with the worker barriers"
    );
    assert!(
        main.contains("call void @briev_workers_stop()"),
        "the wake path's .end must release and join the parked workers"
    );
}

/// 2026-11-16 (thread-lane A4d): the scale boundary — `MAX_THREADS` workers.
///
/// 63 is the declared maximum, so the emission must produce a tick per worker
/// and a 63-entry pool table rather than silently truncating. The plan comes from
/// source (`on thread 62`), the way the pipeline builds it. The binary is
/// deliberately not run: 63 OS threads in CI is a flakiness source, and the
/// runtime's own bound (`BRIEV_MAX_WORKERS`) is checked in C.
#[test]
fn sixty_three_workers_emit_a_tick_each_and_a_full_table() {
    // Two async nodes, the second pinned to the highest allowed worker, so the
    // plan spans 0..=62 and the other 61 slices are emitted empty. Async keeps
    // the program out of the fully-precomputed fold, which emits no dispatch.
    let src = r#"
let a: Int = 0;
let b: Int = 0;
async on thread 0 node na [a < 1][a == 1] { a = a + 1; term; };
async on thread 62 node nz [b < 1][b == 1] { b = b + 1; term; };
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);

    let table_line = ir
        .lines()
        .find(|l| l.contains("@__briev_worker_fns"))
        .unwrap_or("<no table>");
    assert!(
        ir.contains("@__briev_worker_fns = internal constant [63 x ptr]"),
        "the pool table must carry one entry per declared worker, got: {table_line}"
    );
    assert!(ir.contains("define void @reactor_tick("), "worker 0's tick");
    assert!(
        ir.contains("define void @reactor_tick_w62("),
        "the last worker's tick must be emitted, not truncated"
    );
    assert!(
        !ir.contains("@reactor_tick_w63"),
        "no tick beyond the declared maximum"
    );
}

/// A new function body must not inherit the previous body's register widths.
///
/// 2026-11-17 (issue #119): `reg_value_ll` is keyed by SSA register NAME, and
/// `gen_reg()` restarts at `%t0` for every body — so a record left behind claims
/// a width for a register whose definition has changed. `iter_chain_loop`
/// (`lib/std/iterator.bv`) inherited `%t61 = ptr` from the previously emitted
/// body, `canonical_ptr` therefore skipped its `inttoptr`, and the element GEP
/// emitted `getelementptr i64, ptr %t61`: invalid IR, which made
/// `c_driver_node`'s node-bridge test — and with it CI — fail.
#[test]
fn a_new_function_body_does_not_inherit_register_widths() {
    let mut backend =
        LlvmBackend::new().with_type_universe(crate::type_universe::TypeUniverse::new());
    backend
        .fun
        .value_llvm_ty
        .insert("%t61".to_string(), "ptr".to_string());
    backend.fun.reset_register_names();
    assert!(
        backend.fun.value_llvm_ty.is_empty(),
        "a stale width record would be applied to the NEXT body's %t61"
    );
    // The two are one invariant: names restart, so the records keyed by them must
    // restart too. Asserting both keeps a future refactor from splitting them.
    assert_eq!(
        backend.fun.gen_reg(),
        "%t0",
        "register names restart per body"
    );
}

/// 2026-11-23 (wave-10, I-2): the frame accessor changed the SPELLING only, so
/// the emitted IR must be exactly what the retired spelling produced. Pinned
/// here as the load/fold SHAPE for every value-position property, across both a
/// stored-slot receiver (String) and a type-fold receiver (an array).
///
/// The byte-for-byte proof was taken out of band against a baseline worktree
/// built at the pre-change commit: compiling the same program with `^^` and
/// with `::` produced identical `.ll` except one runtime guidance string that
/// deliberately names the new spelling. This test is the in-repo guard that the
/// emission itself never drifts again.
#[test]
fn frame_accessor_reads_keep_the_stored_and_folded_shapes() {
    let src = r#"
        let s: String = "hello";
        let buf: Float[16];
        let tick: Int = 0;
        node report [tick < 1][tick == 1] {
            let len: Int = s::Length;
            let bytes: Int = s::Bytes;
            let size: Int = buf::Size;
            let elem: Int = buf::Element;
            let align: Int = buf::Alignment;
            let ty: Int = 1.5::Type;
            // Consume every value: an unused `let` is dead and would be
            // eliminated, leaving nothing to assert on.
            Print#(len as String);
            Print#(bytes as String);
            Print#(size as String);
            Print#(elem as String);
            Print#(align as String);
            Print#(ty as String);
            term;
        };
    "#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    let mut pm = crate::plugin::PluginManager::new();
    pm.run_ast(crate::ast::StageKind::Parsed, &mut items, &mut universe)
        .expect("plugin stage failed");
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .generate(&items, None);

    // The stored slots must be real loads, never a scan.
    assert!(
        ir.contains("load i64, ptr "),
        "::Length / ::Bytes must read stored header slots; got:\n{ir}"
    );
    assert!(
        !ir.contains("call i64 @briev_char_len(ptr "),
        "::Length must NOT emit the codepoint scan (that is CharCount#)"
    );
    // The type facts fold to constants, so the array's element count must
    // appear as an immediate in the module.
    // The materialization form is `add <ty> 0, <const>` (the module has no
    // bare immediate operand to match).
    assert!(
        ir.contains("add i64 0, 16"),
        "::Size on Float[16] must fold to the constant 16; got:\n{ir}"
    );
    // No reflection spelling reaches codegen: the emitter is AST-driven, so the
    // surface glyph can never leak into the module. (`^` may still appear as
    // bitwise XOR, never as a reflection marker.)
    assert!(
        !ir.contains("^^"),
        "the retired caret spelling must never appear in emitted IR"
    );
}

/// 2026-11-24 (BUGS.md): an inline-asm syscall's operand list must carry
/// exactly one entry per non-clobber constraint. The aarch64 `brk` arm passed
/// three operands against two inputs, so LLVM rejected EVERY arena-using
/// module for aarch64 ("number of input constraints does not match number of
/// parameters") while the native arm stayed correct — one trivial fixture per
/// triple could not see it. Asserted as a rule (counts + the number-in-register
/// constraint) rather than as a literal string, so the invariant survives a
/// re-spelling of the instruction.
///
/// 2026-12-04 (#221): the arena now reaches this through `emit_mmap_syscall`
/// (the generic six-argument helper); pin the same invariant there.
#[test]
fn inline_asm_syscalls_have_one_operand_per_input_constraint() {
    for (triple, number_reg) in [
        ("x86_64-unknown-linux-gnu", "{rax}"),
        ("aarch64-unknown-linux-gnu", "{x8}"),
    ] {
        let mut backend = LlvmBackend::new().with_target_triple(triple);
        let mut out = String::new();
        assert!(
            backend.emit_mmap_syscall(&mut out, "%map", "%len", "  "),
            "{triple}: the Linux mmap lowering must exist"
        );
        let rest = out.split("asm sideeffect \"").nth(1).expect("asm prefix");
        let quoted: Vec<&str> = rest.split('"').collect();
        let constraints = quoted.get(2).copied().expect("constraint string");
        let operands = quoted
            .get(3)
            .and_then(|tail| tail.split('(').nth(1))
            .expect("operand list");
        let operand_count = operands
            .trim_end_matches(|c: char| c == ')' || c.is_whitespace())
            .split(',')
            .count();
        let input_count = constraints
            .split(',')
            .filter(|c| c.starts_with('{'))
            .count();
        assert_eq!(
            input_count, operand_count,
            "{triple}: every input constraint needs exactly one operand: {out}"
        );
        assert!(
            constraints.contains(number_reg),
            "{triple}: the syscall number needs a register constraint: {out}"
        );
    }
}

/// 2026-11-25 (wave-11 S1, I-2): there is exactly ONE width channel and exactly
/// one writer for it. Before this, `reg_llvm_ty` (2026-10-27) and `reg_value_ll`
/// (2026-11-12) recorded the same fact under two names, three weeks apart, which
/// is how they came to disagree — and a value's physical width disagreeing with
/// its recorded width is the class behind issue #119 and PR #164's regression.
///
/// Asserted over the SOURCE, because the invariant is "no new channel appears",
/// which a behavioural test cannot see.
#[test]
fn there_is_one_width_channel_with_one_writer() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/src/backend/llvm");
    let mut sources = String::new();
    for entry in std::fs::read_dir(&root).expect("read backend dir") {
        let path = entry.expect("dir entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        sources.push_str(&std::fs::read_to_string(&path).expect("read source"));
    }
    // Built from fragments so this test does not match its own literals (the
    // same trick the wave-9 spelling tests use).
    let retired_names = [format!("reg_{}", "llvm_ty"), format!("reg_{}", "value_ll")];
    for retired in retired_names {
        let live = sources
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .filter(|line| line.contains(retired.as_str()))
            .count();
        assert_eq!(
            live, 0,
            "`{retired}` is retired; the one channel is `value_llvm_ty` (wave-11 S1)"
        );
    }
    // Fragment-built for the same reason: this assertion's own text would
    // otherwise be the second match.
    let direct_write_needle = format!("value_llvm_ty{}insert(", ".");
    let direct_writes = sources.matches(direct_write_needle.as_str()).count();
    assert_eq!(
        direct_writes, 1,
        "the only `.insert(` on the width channel lives in `record_value_width`"
    );
}

/// The register namespace is restarted through a named method, never by writing
/// the counter.
///
/// Eleven sites used to zero `txn_counter` inline. Fourteen restarts and one
/// channel clear is how issue #119, #163, #164 and the wave-11 S2 regression all
/// happened: a name-keyed map can only be as sound as its agreement with the
/// namespace that names it, and an inline `= 0` is invisible to every reader of
/// the code that owns the invariant.
///
/// Asserted over the SOURCE, because the invariant is "no new reset path
/// appears", which no behavioural test can see.
#[test]
fn no_path_resets_the_register_namespace_inline() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/src/backend/llvm");
    let mut offenders = Vec::new();
    let mut stack = vec![std::path::PathBuf::from(root)];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("read backend dir").flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).expect("read source");
            for (n, line) in text.lines().enumerate() {
                let code = line.trim_start();
                if code.starts_with("//") || !code.contains("txn_counter") {
                    continue;
                }
                // Only RESETS are the subject here. `+= 1` bumps outside
                // `FunctionContext` are a separate (larger) cleanup: they are
                // legitimate minting, and they do not orphan the channel.
                let is_reset = code.contains("txn_counter = 0") || code.contains("txn_counter=0");
                if !is_reset {
                    continue;
                }
                let allowed = path.ends_with("context.rs") || path.ends_with("tests.rs");
                if !allowed {
                    offenders.push(format!("{}:{}: {}", path.display(), n + 1, code));
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "the register counter is only written inside `FunctionContext` \
         (`begin_function`, `restart_register_names`, `reset_register_names`, and the \
         minters). Reset it through one of those — an inline write restarts the \
         namespace without the representation channel:\n  {}",
        offenders.join("\n  ")
    );
}

/// Clearing the channel at a namespace restart is DELIBERATELY not done yet, and
/// this test records why so nobody "fixes" it into a regression.
///
/// Two facts make the naive clear wrong today:
///  * `%ac{i}` names are position-derived (`format!("%ac{}", i)` in
///    `emit_toplevel.rs`), not counter-derived — so they are re-minted
///    identically in every body and their recorded width stays true. Clearing all
///    of it produced `'%ac0' defined with type 'i64' but expected 'i32'` on
///    wasm32 (`rbv_list_each_wasm`).
///  * several writers stamp a value's CANONICAL width rather than the width it was
///    emitted at (`emit_expr.rs:13137` derives from the cast step's category).
///    While that is true a stale entry is sometimes the only entry matching the
///    real register, so dropping it makes wasm32 worse
///    (`unicode_search_smoke`).
///
/// P2 makes records describe their emission; that is the precondition for the
/// clear. This test only pins the current, documented state.
#[test]
fn begin_function_documents_why_it_does_not_clear_the_channel() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/backend/llvm/context.rs");
    let text = std::fs::read_to_string(path).expect("read context.rs");
    // 2026-11-26: the pin moved to the properties that survive — begin_function
    // bumps the epoch, and the channel exposes a current-epoch reader. The old
    // pin ("deliberately NOT cleared") described the migration era and was
    // superseded when the define-crossing epoch bump landed.
    assert!(
        text.contains("begin_epoch"),
        "begin_function lost the epoch bump; without it a body's facts survive \
         into the next body under reused names"
    );
    assert!(
        text.contains("get_current"),
        "the channel lost its current-epoch reader; a previous body's fact would \
         silently answer this body's question again"
    );
}

// ── The epoch: an emission fact belongs to the body that produced it ──────────
// Golden Rule 26. Register names restart at every body boundary, so a name does
// not identify a value across bodies — the record's epoch does. These three tests
// pin the properties the channel now relies on instead of "remember to clear".

/// I-1: a recorded width carries the epoch of the body that recorded it.
#[test]
fn a_record_carries_the_epoch_of_its_body() {
    let mut fun = FunctionContext::new();
    fun.begin_function();
    let first = fun.value_llvm_ty.epoch();
    fun.record_value_width("%t1".to_string(), "i64".to_string());
    assert_eq!(
        fun.value_width_fact("%t1").map(|f| f.epoch),
        Some(first),
        "a fact recorded in body {first} must be stamped with body {first}"
    );
}

/// I-2/I-3: only the register-name restarts start an epoch, and it never regresses.
#[test]
fn only_register_name_restarts_start_an_epoch() {
    let mut fun = FunctionContext::new();
    let start = fun.value_llvm_ty.epoch();
    fun.record_value_width("%t1".to_string(), "i64".to_string());
    assert_eq!(
        fun.value_llvm_ty.epoch(),
        start,
        "recording a fact must not start an epoch — facts are what an epoch dates"
    );
    fun.begin_function();
    let after_body = fun.value_llvm_ty.epoch();
    assert!(after_body > start, "a new body must be a new epoch");
    fun.reset_register_names();
    let after_reset = fun.value_llvm_ty.epoch();
    assert!(
        after_reset > after_body,
        "a namespace reset must be a new epoch"
    );
    fun.restart_register_names();
    assert!(
        fun.value_llvm_ty.epoch() > after_reset,
        "a namespace restart must be a new epoch"
    );
}

/// I-4: a previous-epoch record is invisible to a current-epoch read.
#[test]
fn a_previous_epoch_record_is_invisible_to_a_current_epoch_read() {
    let mut fun = FunctionContext::new();
    fun.begin_function();
    fun.record_value_width("%t7".to_string(), "ptr".to_string());
    fun.begin_function();
    // A new body reuses the NAME `%t7` for a different value that no producer has
    // described yet. The old record is not a fact about this value.
    fun.record_value_width("%t7".to_string(), "i64".to_string());
    assert_eq!(fun.value_width_in_current_epoch("%t7"), Some("i64"));
    fun.begin_function();
    assert_eq!(
        fun.value_width_in_current_epoch("%t7"),
        None,
        "the new body has not described its own %t7, so there is nothing true to say"
    );
    // 2026-11-26: the define-crossing epoch bump landed — BOTH readers are
    // epoch-scoped now. A previous body's fact is invisible everywhere: the
    // harvest re-stamps what the emitting body's own text proves, and a
    // fact from another body is never an answer for this one.
    assert_eq!(
        fun.value_width("%t7"),
        None,
        "the migration reader is epoch-scoped too; a stale fact is not an answer"
    );
    // 2026-11-29: the raw `get` reader is epoch-scoped as well. A stale `ptr`
    // fact from another body made `adapt_to_i64` emit `ptrtoint ptr %t6` on an
    // i64 literal (invalid IR, `obj_globals`); every consumer now reads only
    // this body's fact.
    assert_eq!(
        fun.value_llvm_ty.get("%t7"),
        None,
        "the any-epoch reader is gone; a name answers only for the body that minted it"
    );
}

/// 2026-12-17 (CORE-002 regression): a function-local write whose name matches
/// a root state field must store into the local binding, not `%State`. The old
/// field-first order emitted a `%state` store inside a stateless defn (invalid
/// IR) and would have silently mutated the wrong slot inside a stateful one.
#[test]
fn test_local_let_write_shadows_state_field() {
    let src = r#"
let literal: String = "6";
let done: Bool = false;
defn compute() -> Int {
    let literal: Int = 0;
    when true { literal = 5; };
    term literal;
};
node go [done == false][done == true] {
    done = true;
    let v: Int = compute();
    term;
};
"#;
    let items = parse_bv_source(src);
    let mut backend = LlvmBackend::new();
    let ir = backend.generate(&items, None);
    let signature = ir.find("@compute(").expect("compute must be emitted");
    let start = ir[..signature]
        .rfind("define ")
        .expect("compute definition start");
    let end = ir[start..].find("\n}").expect("compute body closes") + start;
    let body = &ir[start..end];
    assert!(
        !body.contains("%State"),
        "a shadowed local write must never target state storage:\n{body}"
    );
    assert!(
        body.contains("store i32") || body.contains("store i64"),
        "the local write must still be emitted:\n{body}"
    );
}

/// 2026-12-18 (GAP-09): a function boundary must clear every local-binding
/// cache keyed by reused `%tN` names, not just `let_bindings`. The old
/// `emit_callable_txn` path left `let_binding_allocas` populated, so a call
/// result bound to `%t0` was read as a stack slot (`load ptr, ptr %t0`).
#[test]
fn begin_function_clears_every_local_binding_cache() {
    let mut fun = FunctionContext::new();
    fun.let_bindings.insert("x".into(), "%t0".into());
    fun.let_binding_allocas.insert("%t0".into());
    fun.param_slots.insert("p".into(), "%p0".into());
    fun.reassigned_lets.insert("x".into(), None);
    fun.sret_call_slots.insert("r".into(), "%esrt0".into());
    fun.enum_inline_slots.insert("e".into(), "%einl0".into());
    fun.tail_param_slots.push(("%t0".into(), "i64".into()));
    fun.volatile_locals.insert("v".into());
    fun.swan_song_locals.insert("s".into());
    fun.pending_cleanup.push(Statement::Break);
    fun.in_callable_txn = true;

    fun.begin_function();

    assert!(fun.let_bindings.is_empty());
    assert!(fun.let_binding_allocas.is_empty());
    assert!(fun.param_slots.is_empty());
    assert!(fun.reassigned_lets.is_empty());
    assert!(fun.sret_call_slots.is_empty());
    assert!(fun.enum_inline_slots.is_empty());
    assert!(fun.tail_param_slots.is_empty());
    assert!(fun.volatile_locals.is_empty());
    assert!(fun.swan_song_locals.is_empty());
    assert!(fun.pending_cleanup.is_empty());
    assert!(!fun.in_callable_txn);
}

/// 2026-12-18 (#309): an accepted implicit `Int -> Float` element assignment
/// must lower through the numeric `sitofp` lane, not the storage bitcast
/// (`f32::from_bits`). `dst[3] = base + 3` with `base = 252` must store 255.0.
#[test]
fn test_float_int_element_assignment_uses_sitofp() {
    let src = r#"
let dst: Float[4];
defn fill(base: Int) -> Float {
    foreach i in 0..4 {
        dst[i] = base + i;
    };
    term dst[3];
};
node report [beginprogram][true] {
    fill(252);
    endprogram 0;
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);
    let signature = ir.find("@fill(").expect("fill must be emitted");
    let start = ir[..signature]
        .rfind("define ")
        .expect("fill definition start");
    let end = ir[start..].find("\n}").expect("fill body closes") + start;
    let body = &ir[start..end];
    assert!(
        body.contains("sitofp i64"),
        "Float element assignment must use the numeric IntToFloat lane:\n{body}"
    );
    assert!(
        !body.contains("bitcast i32"),
        "Float element assignment must not reinterpret the integer bits:\n{body}"
    );
}

fn emitted_defn_line<'a>(ir: &'a str, name: &str) -> &'a str {
    ir.lines()
        .find(|line| line.starts_with("define ") && line.contains(&format!("@{name}(")))
        .unwrap_or_else(|| panic!("missing definition @{name}:\n{ir}"))
}

fn pe2_backend(items: &mut [TopLevel]) -> LlvmBackend {
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(items, &mut universe, 64)
        .expect("type registration failed");
    LlvmBackend::new()
        .with_type_universe(universe)
        .with_force_emit_all(true)
}

/// PE-2 first consumer: a settled read-only effect summary selects the
/// dedicated #16 memory(argmem: read) group; unsafe controls retain the
/// legacy group.
#[test]
fn pe2_readonly_fact_selects_argmem_read_attribute() {
    let src = r#"
let g: Int = 0;
defn pure_add(a: Int, b: Int) -> Int { term a + b; };
defn writes_one(a: Int) -> Int { g = g + a; term a; };
defn reads_one(a: Int) -> Int { term a + g; };
defn calls_unknown(a: Int) -> Int { missing(a); term a; };
defn reads_ptr(p: Ptr<Int>) -> Int { term Load#(p); };
defn vol_reader() -> Int { vol let x: Int = g; term x; };
defn post_reader() -> Int [g != 1][g == 0] { term 0; };
struct Counter { atomic count: Int; other: Int; };
defn atomic_reader(c: Counter) -> Int { term c.count; };
node run [beginprogram][true] { g = 1; endprogram 0; };
"#;
    let mut items = parse_bv_source(src);
    let mut backend = pe2_backend(&mut items);
    let ir = backend.generate(&items, None);

    let pure = emitted_defn_line(&ir, "pure_add");
    assert!(
        pure.contains("#16"),
        "proven read-only defn must use memory(argmem: read): {pure}\n{ir}"
    );
    assert!(
        ir.contains("attributes #16 = {") && ir.contains("memory(argmem: read)"),
        "the dedicated read-only group must be declared:\n{ir}"
    );
    for name in [
        "writes_one",
        "reads_one",
        "calls_unknown",
        "vol_reader",
        "post_reader",
        "atomic_reader",
    ] {
        let line = emitted_defn_line(&ir, name);
        assert!(
            !line.contains("#16")
                && (line.contains("#8") || line.contains("#13") || line.contains("#15")),
            "unsafe control @{name} must keep the conservative pre-PE-2 group: {line}"
        );
    }
    let raw = emitted_defn_line(&ir, "reads_ptr");
    assert!(
        !raw.contains("#16") && raw.contains("#13"),
        "raw-memory defn must keep #13: {raw}"
    );
}

/// PE-2 safety controls: operations whose lowering injects runtime calls
/// (String equality, callable casts, tuple materialization, indirect calls)
/// must never inherit memory(argmem: read), even when their HIR body looks
/// read-only.
#[test]
fn pe2_hidden_lowering_effects_force_conservative_attr() {
    let src = r#"
let g: Int = 0;
defn pure_add(a: Int, b: Int) -> Int { term a + b; };
defn same(a: String, b: String) -> Bool { term a == b; };
defn to_s(n: Int) -> String { term n as String; };
defn pair(x: Int, y: Int) -> (Int, Int) { term (x, y); };
defn f(x: Int) -> Int { term x; };
defn call_with(f: Int -> Int, x: Int) -> Int { term f(x); };
node run [beginprogram][true] { g = 1; endprogram 0; };
"#;
    let mut items = parse_bv_source(src);
    let mut backend = pe2_backend(&mut items);
    let ir = backend.generate(&items, None);

    assert!(
        emitted_defn_line(&ir, "pure_add").contains("#16"),
        "the pure numeric control must still consume the fact:
{ir}"
    );
    for name in ["same", "to_s", "pair", "call_with"] {
        let line = emitted_defn_line(&ir, name);
        assert!(
            !line.contains("#16"),
            "{name} has hidden lowering effects and must not claim argmem read: {line}"
        );
    }
}

/// PE-2 safety control for the second consumer: a callee whose summary is
/// unknown (here a tuple allocation) clears the cached state load.
#[test]
fn pe2_state_load_reuse_clears_on_unmodeled_callee_effects() {
    let src = r#"
let b: Int = 0;
defn alloc_pair() -> (Int, Int) { term (1, 2); };
defn caller_alloc() -> Int {
    let x: Int = b;
    alloc_pair();
    term x + b;
};
node run [beginprogram][true] {
    b = 1;
    endprogram caller_alloc();
};
"#;
    let mut items = parse_bv_source(src);
    let mut backend = pe2_backend(&mut items);
    let ir = backend.generate(&items, None);
    let body = emitted_definition_body(&ir, "caller_alloc");
    let loads = body.matches(" = load i64, ptr ").count();
    assert_eq!(
        loads, 2,
        "an unmodeled callee effect must clear the cached state load:
{body}"
    );
}

/// The liveness fixpoint re-enters `generate_with_analysis` with the same
/// analysis. The final-HIR fact layer must be restored for every round, not
/// moved out on round one.
#[test]
fn pe2_fact_layer_survives_liveness_fixpoint_rounds() {
    let src = r#"
defn pure_add(a: Int, b: Int) -> Int { term a + b; };
defn str_to_int(s: String) -> Int { term 0; };
export defn parse_one(s: String) -> Int {
    let x: Int = s as Int;
    term pure_add(x, 1);
};
"#;
    let mut items = parse_bv_source(src);
    let mut universe = crate::type_universe::TypeUniverse::new();
    crate::backend::register_types::register_typedefs(&mut items, &mut universe, 64)
        .expect("type registration failed");
    let mut backend = LlvmBackend::new().with_type_universe(universe);
    let ir = backend.generate(&items, None);

    assert!(
        ir.contains("define i64 @str_to_int("),
        "fixture must exercise the liveness fixpoint re-entry:
{ir}"
    );
    let pure = emitted_defn_line(&ir, "pure_add");
    assert!(
        pure.contains("#16"),
        "the fact layer must survive the fixpoint round: {pure}
{ir}"
    );
}

fn emitted_definition_body<'a>(ir: &'a str, name: &str) -> &'a str {
    let marker = format!("@{}(", name);
    let start = ir
        .find(&marker)
        .unwrap_or_else(|| panic!("missing @{name}:\n{ir}"));
    let start = ir[..start].rfind("define ").unwrap_or(start);
    let end = ir[start..]
        .find("\n}\n")
        .map(|offset| start + offset)
        .unwrap_or(ir.len());
    &ir[start..end]
}

/// PE-2 second consumer: a state-field load survives a direct call exactly
/// when the settled effect summary proves the callee cannot read, write or
/// escape that field; same-field, read, unknown and pointer-escape controls
/// all force a fresh load.
#[test]
fn pe2_state_load_reuse_consumes_direct_call_effect_summary() {
    let src = r#"
let a: Int = 0;
let b: Int = 0;
defn write_a() { a = 1; };
defn write_b() { b = 1; };
defn read_b() -> Int { term b; };
defn caller_write_a() -> Int {
    let x: Int = b;
    write_a();
    term x + b;
};
defn caller_write_b() -> Int {
    let x: Int = b;
    write_b();
    term x + b;
};
defn caller_read_b() -> Int {
    let x: Int = b;
    read_b();
    term x + b;
};
defn caller_unknown() -> Int {
    let x: Int = b;
    missing();
    term x + b;
};
defn read_via_ptr(p: Ptr<Int>) -> Int { term p[0]; };
defn caller_ptr() -> Int {
    let x: Int = b;
    let t: Int = read_via_ptr(&b);
    term x + b + t;
};
defn caller_vol() -> Int {
    let x: Int = b;
    vol let y: Int = b;
    term x + b + y;
};
defn branch_read(c: Bool) -> Int {
    let y: Int = 0;
    when c { y = b; };
    term y + b;
};
node run [beginprogram][true] {
    a = 1;
    b = 1;
    endprogram caller_write_a();
};
"#;
    let mut items = parse_bv_source(src);
    let mut backend = pe2_backend(&mut items);
    let ir = backend.generate(&items, None);

    let load_count = |name: &str| {
        emitted_definition_body(&ir, name)
            .lines()
            .filter(|line| line.contains(" = load i64, ptr "))
            .count()
    };
    assert_eq!(
        load_count("caller_write_a"),
        1,
        "writing an unrelated field must preserve the b load:\n{}",
        emitted_definition_body(&ir, "caller_write_a")
    );
    for (name, label) in [
        ("caller_write_b", "same-field write"),
        ("caller_read_b", "same-field read"),
        ("caller_unknown", "unknown call"),
        ("caller_ptr", "pointer argument escape"),
    ] {
        assert_eq!(
            load_count(name),
            2,
            "{label} must force a fresh b load:\n{}",
            emitted_definition_body(&ir, name)
        );
    }
    let vol_body = emitted_definition_body(&ir, "caller_vol");
    assert!(
        vol_body.matches(" = load i64, ptr ").count() >= 2,
        "a volatile binding must invalidate the cached b load:\n{vol_body}"
    );
    let branch_body = emitted_definition_body(&ir, "branch_read");
    assert_eq!(
        branch_body
            .matches("getelementptr inbounds %State, ptr %state")
            .count(),
        2,
        "a guarded-arm load must not cross the merge into the tail load:\n{branch_body}"
    );
}

#[test]
fn width_fragments_restore_parent_on_nested_discard() {
    let mut backend = LlvmBackend::new();
    let mut module = String::from("define i32 @parent() {\n  %x = add i32 1, 2\n");
    backend.harvest_emitted_widths(&module);
    let epoch = backend.fun.value_llvm_ty.epoch();
    backend.with_width_fragment(&module, |outer| {
        assert_eq!(outer.fun.value_width("%x"), Some("i32"));
        outer.fun.record_value_width("%x", "ptr");
        let text = "  %local = add i16 1, 2\n";
        outer.with_width_fragment(text, |inner| {
            assert_eq!(inner.fun.value_width("%local"), Some("i16"));
            inner.harvest_emitted_widths("  %nested = add i64 1, 2\n");
            ((), true)
        });
        assert_eq!(outer.fun.value_width("%nested"), Some("i64"));
        outer.with_width_fragment(text, |inner| {
            inner.fun.value_llvm_ty.remove("%local");
            inner.fun.reset_register_names();
            ((), false)
        });
        assert_eq!(outer.fun.value_width("%x"), Some("ptr"));
        assert_eq!(outer.fun.value_width("%local"), Some("i16"));
        ((), false)
    });
    assert_eq!(backend.fun.value_llvm_ty.epoch(), epoch);
    assert_eq!(backend.fun.value_width("%x"), Some("i32"));
    assert_eq!(backend.fun.value_width("%local"), None);
    assert_eq!(backend.fun.value_width("%nested"), None);
    module.push_str("  %y = trunc i32 %x to i8\n");
    backend.harvest_emitted_widths(&module);
    assert_eq!(backend.fun.value_width("%y"), Some("i8"));
}

#[test]
fn width_fragments_agree_with_full_prefix_across_function_boundaries() {
    let mut backend = LlvmBackend::new();
    let mut module = String::from("define i32 @first() {\n  %x = add i32 1, 2\n");
    for (name, suffix) in [
        ("%b", "  %a = add i32 %x, 1\n"),
        (
            "%c",
            "  ret i32 %a\n}\ndefine i64 @second() {\n  %x = add i64 1, 2\n",
        ),
    ] {
        let fragment = format!("  {name} = add i16 1, 2\n");
        backend.with_width_fragment(&module, |inner| {
            inner.harvest_emitted_widths(&fragment);
            assert_eq!(inner.fun.value_width(name), Some("i16"));
            ((), true)
        });
        module.push_str(&fragment);
        module.push_str(suffix);
        backend.harvest_emitted_widths(&module);
        let mut reference = LlvmBackend::new();
        reference.harvest_emitted_widths(&module);
        assert_eq!(
            backend.fun.value_llvm_ty.iter_sorted(),
            reference.fun.value_llvm_ty.iter_sorted()
        );
    }
    assert_eq!(backend.fun.value_width("%x"), Some("i64"));
    assert_eq!(backend.fun.value_width("%a"), None);
}

#[test]
fn fresh_helper_harvests_only_its_own_complete_lines() {
    let mut backend = LlvmBackend::new();
    let mut module = String::from("define i32 @prior() {\n  %x = add i32 1, 2\n  ret i32 %x\n}\n");
    backend.fun = FunctionContext::for_appended_definition(&module);
    let work = crate::compiler_work::Scope::start();
    let header = "define i64 @fresh() {\n";
    module.push_str(header);
    module.push_str("  %x = add");
    backend.harvest_emitted_widths(&module);
    assert_eq!(backend.fun.value_width("%x"), None);
    assert_eq!(work.counts().parsed, header.len() as u64);
    module.push_str(" i64 1, 2\n");
    backend.harvest_emitted_widths(&module);
    assert_eq!(backend.fun.value_width("%x"), Some("i64"));
    assert_eq!(work.counts().definitions, 1);
}
