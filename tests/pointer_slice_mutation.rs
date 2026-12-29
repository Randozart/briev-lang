//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! #274: typed pointer/slice mutation across a call boundary.

use briev_compiler::analysis::resource_effects::analyze_resource_effects;
use briev_compiler::analysis::thread_plan::run_thread_gate;
use briev_compiler::ast::{Expr, TopLevel, Type};
use briev_compiler::backend::llvm::LlvmBackend;
use briev_compiler::config_tuning::{
    ContractGatePolicy, install_thread_local_contract_gate_policy,
};
use briev_compiler::interpreter::Interpreter;
use briev_compiler::lexer::tokenize;
use briev_compiler::library::parse_and_check;
use briev_compiler::parser::Parser;
use std::collections::HashSet;
use std::process::Command;

fn parse_items(source: &str) -> Vec<TopLevel> {
    let tokens = tokenize(source).unwrap();
    Parser::new(tokens, source).parse_program().unwrap()
}

fn type_error(source: &str) -> String {
    install_thread_local_contract_gate_policy(Some(ContractGatePolicy::Deny));
    let result = parse_and_check("pointer_slice_probe.bv", source);
    install_thread_local_contract_gate_policy(None);
    match result {
        Ok(_) => panic!("program must be rejected:\n{source}"),
        Err(error) => error,
    }
}

fn eval_i64(interp: &mut Interpreter, expr: &Expr) -> i64 {
    interp
        .eval_expr(expr)
        .unwrap()
        .as_i64()
        .expect("integer value")
}

fn eval_f64(interp: &mut Interpreter, expr: &Expr) -> f64 {
    interp
        .eval_expr(expr)
        .unwrap()
        .as_f64()
        .expect("float value")
}

fn build_native_output(source: &str, name: &str, hir_mode: Option<&str>) -> String {
    let project = tempfile::tempdir().expect("temp dir");
    let source_path = project.path().join(format!("{name}.bv"));
    std::fs::write(&source_path, source).unwrap();
    let out_dir = project.path().join("out");
    let mut build = Command::new(env!("CARGO_BIN_EXE_brievc"));
    build
        .args([
            "build",
            &source_path.to_string_lossy(),
            "--out",
            &out_dir.to_string_lossy(),
        ])
        .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"));
    if let Some(mode) = hir_mode {
        build.env("BRIEV_HIR_EMIT", mode);
    }
    let build = build.output().expect("run brievc build");
    assert!(
        build.status.success(),
        "build failed:\n{}\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(out_dir.join(name))
        .output()
        .expect("run compiled probe");
    assert!(
        run.status.success(),
        "probe failed: {:?}\n{}",
        run.status,
        String::from_utf8_lossy(&run.stderr)
    );
    String::from_utf8_lossy(&run.stdout).into_owned()
}

#[test]
fn parser_roundtrips_pointer_and_slice_type_spellings() {
    let source = r#"
defn f(a: Ptr<Float>, b: Ptr<const Float>, c: &Float[4], d: Slice<Float>) { term; };
"#;
    let items = parse_items(source);
    let TopLevel::Definition(def) = &items[0] else {
        panic!("expected definition");
    };
    let types: Vec<Type> = def.parameters.iter().map(|(_, ty)| ty.clone()).collect();
    assert_eq!(types[0], Type::ptr(Type::float()));
    assert_eq!(types[1], Type::ptr_const(Type::float()));
    assert_eq!(types[2], Type::fixed_slice(Type::float(), 4));
    assert_eq!(types[3], Type::slice(Type::float()));
    assert_eq!(types[0].to_string(), "Ptr<Float>");
    assert_eq!(types[1].to_string(), "Ptr<const Float>");
    assert_eq!(types[2].to_string(), "&Float[4]");
    assert_eq!(types[3].to_string(), "Slice<Float>");
}

#[test]
fn interpreter_pointer_and_slice_mutation_reaches_caller() {
    let source = r#"
let scratch: Float[4] = [0.0, 0.0, 0.0, 0.0];

defn fill_ptr(p: Ptr<Float>) {
    p[0] = 1.0;
    p[1] = 2.0;
};

defn fill_fixed(s: &Float[4]) {
    s[2] = 3.0;
};

defn fill_runtime(s: Slice<Float>) {
    s[3] = 4.0;
};
"#;
    let (items, _) = parse_and_check("pointer_slice_interpreter.bv", source).expect("typecheck");
    let mut interp = Interpreter::new();
    interp.load_program(&items);
    for item in &items {
        if let TopLevel::Statement(stmt) = item {
            interp.exec_stmt(stmt).expect("seed top-level let");
        }
    }

    let ptr = interp
        .eval_expr(&Expr::AddrOf(Box::new(Expr::Index(
            Box::new(Expr::Identifier("scratch".into())),
            Box::new(Expr::Decimal(0)),
        ))))
        .expect("&scratch[0]");
    interp.call_function("fill_ptr", &[ptr]).expect("fill ptr");

    let slice = interp
        .eval_expr(&Expr::AddrOf(Box::new(Expr::Identifier("scratch".into()))))
        .expect("&scratch");
    interp
        .call_function("fill_fixed", &[slice.clone()])
        .expect("fill fixed slice");
    interp
        .call_function("fill_runtime", &[slice.clone()])
        .expect("fill runtime slice");

    for (index, expected) in [1.0, 2.0, 3.0, 4.0].into_iter().enumerate() {
        let read = Expr::Index(
            Box::new(Expr::Identifier("scratch".into())),
            Box::new(Expr::Decimal(index as i64)),
        );
        assert_eq!(eval_f64(&mut interp, &read), expected);
    }
    let len = Expr::Field(
        Box::new(Expr::AddrOf(Box::new(Expr::Identifier("scratch".into())))),
        "len".into(),
    );
    assert_eq!(eval_i64(&mut interp, &len), 4);
}

#[test]
fn interpreter_field_address_mutates_the_original_struct() {
    let source = r#"
obj Holder { p: Float; }
defn bump(x: Ptr<Float>) { *x = *x + 1.0; };
defn run() -> Float {
    let h: Holder = Holder { p: 1.0 };
    bump(&h.p);
    term h.p;
};
"#;
    let (items, _) = parse_and_check("pointer_slice_field.bv", source).expect("typecheck");
    let mut interp = Interpreter::new();
    interp.load_program(&items);
    let value = interp.call_function("run", &[]).expect("run");
    assert_eq!(value.as_f64(), Some(2.0));
}

#[test]
fn const_pointer_reads_and_writes_are_directional() {
    let ok = r#"
let scratch: Float[4];
defn read_only(p: Ptr<const Float>) -> Float { term p[0]; };
defn read_deref(p: Ptr<const Float>) -> Float { term *p; };
defn call() -> Float { term read_only(&scratch[0]) + read_deref(&scratch[0]); };
"#;
    parse_and_check("pointer_slice_const_ok.bv", ok).expect("Ptr<T> may coerce to Ptr<const T>");

    let bad = r#"
defn bad(p: Ptr<const Float>) { p[0] = 1.0; };
"#;
    let message = type_error(bad);
    assert!(message.contains("const pointer"), "{message}");
}

#[test]
fn fixed_slice_length_must_match_a_known_caller_length() {
    let bad = r#"
let scratch: Float[3];
defn take(s: &Float[4]) { term; };
defn call() { take(&scratch); };
"#;
    let message = type_error(bad);
    assert!(message.contains("&Float[4]"), "{message}");
    assert!(message.contains("&Float[3]"), "{message}");
}

#[test]
fn fixed_slice_bounds_are_contract_obligations() {
    let unproved = r#"
let arr: Float[4];
defn fill(s: &Float[4], i: Int) [i >= 0 && i < 4][true] {
    s[i] = 1.0;
};
defn bad() { fill(&arr, 5); };
"#;
    let message = type_error(unproved);
    assert!(message.contains("contract is REFUTED"), "{message}");

    let literal_oob = r#"
defn bad(s: &Float[4]) { s[4] = 1.0; };
"#;
    let message = type_error(literal_oob);
    assert!(
        message.contains("outside the fixed slice bound"),
        "{message}"
    );

    let guarded = r#"
let arr: Float[4];
defn fill(s: &Float[4], i: Int) [i >= 0 && i < 4][true] {
    s[i] = 1.0;
};
defn good() { fill(&arr, 2); };
"#;
    install_thread_local_contract_gate_policy(Some(ContractGatePolicy::Deny));
    let proved = parse_and_check("pointer_slice_bounds_ok.bv", guarded);
    install_thread_local_contract_gate_policy(None);
    proved.expect("proved index contract");
}

#[test]
fn escaping_local_storage_and_overlapping_aliases_are_rejected() {
    let escape_return = r#"
defn bad() -> Ptr<Float> {
    let local: Float[4];
    term &local[0];
};
"#;
    let message = type_error(escape_return);
    assert!(message.contains("dangling pointer error"), "{message}");
    assert!(message.contains("local"), "{message}");

    let escape_store = r#"
let pointer: Ptr<Float> = 0 as Ptr<Float>;
defn bad() {
    let local: Float[4];
    pointer = &local[0];
};
"#;
    let message = type_error(escape_store);
    assert!(message.contains("dangling pointer error"), "{message}");

    let overlap = r#"
let arr: Float[4];
defn bad() {
    let p: Ptr<Float> = &arr[0];
    let q: Ptr<Float> = &arr[0];
    p[0] = 1.0;
    q[0] = 2.0;
};
"#;
    let message = type_error(overlap);
    assert!(message.contains("overlap"), "{message}");

    let disjoint = r#"
let arr: Float[4];
defn okay() {
    let p: Ptr<Float> = &arr[0];
    let q: Ptr<Float> = &arr[1];
    p[0] = 1.0;
    q[1] = 2.0;
};
"#;
    parse_and_check("pointer_slice_disjoint.bv", disjoint).expect("constant disjoint writes");
}

#[test]
fn reassigned_and_aggregate_pointer_escapes_are_rejected() {
    let reassigned = r#"
defn bad() -> Ptr<Float> {
    let local: Float[4];
    let p: Ptr<Float> = 0 as Ptr<Float>;
    p = &local[0];
    term p;
};
"#;
    let message = type_error(reassigned);
    assert!(message.contains("dangling pointer error"), "{message}");
    assert!(message.contains("'local'"), "{message}");

    let aggregate = r#"
obj Holder { p: Ptr<Float>; }
defn bad() -> Holder {
    let local: Float[4];
    let h: Holder = Holder { p: &local[0] };
    term h;
};
"#;
    let message = type_error(aggregate);
    assert!(message.contains("dangling pointer error"), "{message}");
    assert!(message.contains("'local'"), "{message}");

    let returned = r#"
obj Holder { p: Ptr<Float>; }
defn make(p: Ptr<Float>) -> Holder { term Holder { p: p }; };
defn bad() -> Holder {
    let local: Float[4];
    term make(&local[0]);
};
"#;
    let message = type_error(returned);
    assert!(message.contains("dangling pointer error"), "{message}");

    let stored_param = r#"
let saved: Ptr<Float> = 0 as Ptr<Float>;
defn stash(p: Ptr<Float>) { saved = p; };
"#;
    let message = type_error(stored_param);
    assert!(message.contains("pointer parameter"), "{message}");

    let safe = r#"
defn read(p: Ptr<Float>) -> Int { term p[0] as Int; };
defn good() -> Int {
    let local: Float[4] = [7.0, 0.0, 0.0, 0.0];
    let value: Int = read(&local[0]);
    term value;
};
"#;
    parse_and_check("pointer_slice_safe_read.bv", safe).expect("scalar call result is safe");
}

#[test]
fn call_boundaries_require_provably_distinct_pointer_roots() {
    let same_root = r#"
let arr: Float[4];
defn fill(p: Ptr<Float>, q: Ptr<Float>) { p[0] = 1.0; q[0] = 2.0; };
defn bad() { fill(&arr[0], &arr[1]); };
"#;
    let message = type_error(same_root);
    assert!(message.contains("multiple mutable pointers"), "{message}");

    let self_call = r#"
defn recurse(p: Ptr<Float>, q: Ptr<Float>) {
    recurse(p, p);
    p[0] = 1.0;
    q[0] = 2.0;
};
"#;
    let message = type_error(self_call);
    assert!(message.contains("multiple mutable pointers"), "{message}");

    let distinct = r#"
let left: Float[4];
let right: Float[4];
defn fill(p: Ptr<Float>, q: Ptr<Float>) { p[0] = 1.0; q[0] = 2.0; };
defn good() { fill(&left[0], &right[0]); };
"#;
    parse_and_check("pointer_slice_distinct_roots.bv", distinct).expect("distinct roots");
}

#[test]
fn address_of_temporaries_is_rejected() {
    let literal = r#"
defn bad() {
    let p: Ptr<Float> = &(1.0 + 2.0);
};
"#;
    let message = type_error(literal);
    assert!(message.contains("temporary value"), "{message}");

    let call = r#"
defn make() -> Float { term 1.0; };
defn bad() {
    let p: Ptr<Float> = &make();
};
"#;
    let message = type_error(call);
    assert!(message.contains("temporary value"), "{message}");

    let computed_projection = r#"
let scratch: Float[4];
defn bad() {
    let s: Slice<Float> = &scratch;
    let p: Ptr<Ptr<Float>> = &s.data;
};
"#;
    let message = type_error(computed_projection);
    assert!(message.contains("temporary value"), "{message}");
}

fn gate_errors(source: &str) -> Vec<String> {
    let items = parse_items(source);
    let resources = analyze_resource_effects(&items, &HashSet::new());
    run_thread_gate(&items, &resources).errors
}

#[test]
fn four_workers_with_disjoint_slices_are_accepted() {
    let source = r#"
let scratch0: Float[4];
let scratch1: Float[4];
let scratch2: Float[4];
let scratch3: Float[4];
let phase0: Int = 0;
let phase1: Int = 0;
let phase2: Int = 0;
let phase3: Int = 0;

defn decode(s: &Float[4]) { s[0] = 1.0; };

async on thread 0 node w0 [phase0 == 0][true] { decode(&scratch0); phase0 = 1; term; };
async on thread 1 node w1 [phase1 == 0][true] { decode(&scratch1); phase1 = 1; term; };
async on thread 2 node w2 [phase2 == 0][true] { decode(&scratch2); phase2 = 1; term; };
async on thread 3 node w3 [phase3 == 0][true] { decode(&scratch3); phase3 = 1; term; };
"#;
    let errors = gate_errors(source);
    assert!(errors.is_empty(), "disjoint workers rejected: {errors:?}");
}

#[test]
fn thread_gate_rejects_overlapping_and_opaque_pointer_writes() {
    let overlap = r#"
let scratch: Float[4];
let phase0: Int = 0;
let phase1: Int = 0;
defn decode(s: &Float[4]) { s[0] = 1.0; };
async on thread 0 node w0 [phase0 == 0][true] { decode(&scratch); phase0 = 1; term; };
async on thread 1 node w1 [phase1 == 0][true] { decode(&scratch); phase1 = 1; term; };
"#;
    let errors = gate_errors(overlap);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("scratch"), "{errors:?}");

    let opaque = r#"
let scratch: Float[4];
let phase0: Int = 0;
let phase1: Int = 0;
defn decode(p: Ptr<Float>) { p[0] = 1.0; };
async on thread 0 node w0 [phase0 == 0][true] {
    let p: Ptr<Float> = 0 as Ptr<Float>;
    decode(p);
    phase0 = 1;
    term;
};
async on thread 1 node w1 [phase1 == 0][true] {
    decode(&scratch[0]);
    phase1 = 1;
    term;
};
"#;
    let errors = gate_errors(opaque);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].contains("underlying state root is not statically known"),
        "{errors:?}"
    );
}

#[test]
fn slice_data_projection_preserves_the_state_root_for_the_thread_gate() {
    let source = r#"
let scratch0: Float[4];
let scratch1: Float[4];
let scratch2: Float[4];
let scratch3: Float[4];
let phase0: Int = 0;
let phase1: Int = 0;
let phase2: Int = 0;
let phase3: Int = 0;
defn decode(s: Slice<Float>) { s.data[0] = 1.0; };
async on thread 0 node w0 [phase0 == 0][true] { decode(&scratch0); phase0 = 1; term; };
async on thread 1 node w1 [phase1 == 0][true] { decode(&scratch1); phase1 = 1; term; };
async on thread 2 node w2 [phase2 == 0][true] { decode(&scratch2); phase2 = 1; term; };
async on thread 3 node w3 [phase3 == 0][true] { decode(&scratch3); phase3 = 1; term; };
"#;
    let errors = gate_errors(source);
    assert!(
        errors.is_empty(),
        "disjoint slice-data workers rejected: {errors:?}"
    );

    let overlap = source
        .replace("decode(&scratch1);", "decode(&scratch0);")
        .replace("decode(&scratch2);", "decode(&scratch0);")
        .replace("decode(&scratch3);", "decode(&scratch0);");
    let errors = gate_errors(&overlap);
    assert!(
        !errors.is_empty(),
        "overlapping slice-data writes must fail"
    );
    assert!(
        errors.iter().any(|error| error.contains("scratch0")),
        "{errors:?}"
    );
}

#[test]
fn state_pointer_projection_writes_are_opaque_to_the_thread_gate() {
    let source = r#"
obj Holder { p: Ptr<Float>; }
let scratch: Float[4];
let holder: Holder = Holder { p: &scratch[0] };
let phase0: Int = 0;
let phase1: Int = 0;
async on thread 0 node w0 [phase0 == 0][true] { holder.p[0] = 1.0; phase0 = 1; term; };
async on thread 1 node w1 [phase1 == 0][true] { holder.p[1] = 2.0; phase1 = 1; term; };
"#;
    let errors = gate_errors(source);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].contains("underlying state root is not statically known"),
        "{errors:?}"
    );
}

#[test]
fn native_pointer_and_slice_mutations_observe_in_caller() {
    let source = r#"
let scratch: Float[4];
let phase: Int = 0;

defn fill_ptr(p: Ptr<Float>) {
    p[0] = 1.0;
    p[1] = 2.0;
};

defn fill_fixed(s: &Float[4]) {
    s[2] = 3.0;
};

defn fill_runtime(s: Slice<Float>) {
    s[3] = 4.0;
};

node run [phase == 0][phase == 1] {
    fill_ptr(&scratch[0]);
    fill_fixed(&scratch);
    fill_runtime(&scratch);
    let view: Slice<Float> = &scratch;
    Print#(scratch[0]);
    Print#(" ");
    Print#(scratch[1]);
    Print#(" ");
    Print#(scratch[2]);
    Print#(" ");
    Print#(scratch[3]);
    Print#(" ");
    Print#(view.len);
    phase = 1;
    endprogram 0;
};
"#;
    let project = tempfile::tempdir().expect("temp dir");
    let source_path = project.path().join("pointer_slice_native.bv");
    std::fs::write(&source_path, source).unwrap();
    let out_dir = project.path().join("out");
    let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args([
            "build",
            &source_path.to_string_lossy(),
            "--out",
            &out_dir.to_string_lossy(),
        ])
        .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run brievc build");
    assert!(
        build.status.success(),
        "build failed:\n{}\n{}",
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(out_dir.join("pointer_slice_native"))
        .output()
        .expect("run compiled probe");
    assert!(
        run.status.success(),
        "probe failed: {:?}\n{}",
        run.status,
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), "1 2 3 4 4");
}

#[test]
fn native_state_slices_local_arrays_and_loop_writes_match_in_both_emitters() {
    let source = r#"
obj Holder { p: Float; }
let scratch: Float[4];
let view: Slice<Float> = &scratch;
let phase: Int = 0;

defn fill_ptr(p: Ptr<Float>) {
    *p = 1.0;
    p[1] = 2.0;
};

defn fill_fixed(s: &Float[4]) {
    s[2] = 3.0;
};

defn fill_runtime(s: Slice<Float>) {
    s.data[3] = 4.0;
};

defn pass_view(s: Slice<Float>) -> Slice<Float> {
    term s;
};

defn increment(p: Ptr<Float>) {
    *p = *p + 1.0;
};

node run [phase == 0][phase == 1] {
    fill_ptr(&scratch[0]);
    fill_fixed(&scratch);
    fill_runtime(view);
    let returned: Slice<Float> = pass_view(view);
    view[0] = view[0] + 10.0;
    let local: Float[4];
    fill_fixed(&local);
    let holder: Holder = Holder { p: 5.0 };
    increment(&holder.p);
    Print#(scratch[0]);
    Print#(" ");
    Print#(scratch[1]);
    Print#(" ");
    Print#(scratch[2]);
    Print#(" ");
    Print#(scratch[3]);
    Print#(" ");
    Print#(returned.len);
    Print#(" ");
    Print#(local[2]);
    Print#(" ");
    Print#(holder.p);
    phase = 1;
    endprogram 0;
};
"#;
    for mode in ["0", "1"] {
        let output = build_native_output(source, "pointer_slice_state_views", Some(mode));
        assert_eq!(output, "11 2 3 4 4 3 6", "HIR mode {mode}");
    }
}

#[test]
fn slice_abi_verifies_on_wasm32() {
    let source = r#"
let scratch: Float[4];
let phase: Int = 0;
defn fill_ptr(p: Ptr<Float>) { p[0] = 1.0; };
defn fill_fixed(s: &Float[4]) { s[1] = 2.0; };
defn fill_runtime(s: Slice<Float>) { s[2] = 3.0; };
node main [phase == 0][phase == 1] {
    fill_ptr(&scratch[0]);
    fill_fixed(&scratch);
    fill_runtime(&scratch);
    phase = 1;
    endprogram scratch[0] as Int;
};
"#;
    let (items, universe) = parse_and_check("pointer_slice_wasm.bv", source).expect("typecheck");
    let ir = LlvmBackend::new()
        .with_type_universe(universe)
        .with_int_bits(32)
        .with_target_triple("wasm32-unknown-unknown")
        .generate(&items, None);
    assert!(
        ir.contains("extractvalue { ptr, i64 }"),
        "slice ABI must lower as a two-word fat pointer:\n{ir}"
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("pointer_slice_wasm.ll");
    std::fs::write(&path, &ir).unwrap();
    let verify = Command::new("opt")
        .args(["-passes=verify", "-disable-output"])
        .arg(&path)
        .output()
        .expect("spawn opt");
    assert!(
        verify.status.success(),
        "opt rejected wasm32 slice IR:\n{}",
        String::from_utf8_lossy(&verify.stderr)
    );
}

#[test]
fn copied_local_load_returns_contents_but_address_carriers_still_escape() {
    let source = "defn sample() -> Int {
        let x: Int = 1;
        let p: Ptr<const Int> = &x;
        let q: Ptr<const Int> = p;
        let old: Int = *q;
        x = 9;
        term old + x;
    }";
    parse_and_check("copied_load.bv", source).expect("returning two integer values");
    for (result, tail) in [
        ("Ptr<const Int>", "term q;"),
        ("Int", "term q as Int;"),
        ("Ptr<const Int>", "let pp = &q; term *pp;"),
    ] {
        let bad = format!(
            "defn bad() -> {result} {{
                let x: Int = 1;
                let p: Ptr<const Int> = &x;
                let q: Ptr<const Int> = p;
                {tail}
            }}"
        );
        let message = type_error(&bad);
        assert!(
            message.contains("dangling pointer error"),
            "{bad}: {message}"
        );
    }
}

#[test]
fn structured_scalar_returns_follow_values_across_loop_iterations() {
    let source = "defn check_count(n: Int) -> Int {
        let x: Int = 1;
        let p: Ptr<const Int> = &x;
        let q: Ptr<const Int> = p;
        foreach i in 0..n {
            when i < 2 { x = *q + 2; }
        }
        let y: Int = x;
        x = 9;
        term x + y;
    }";
    parse_and_check("structured_load.bv", source).expect("return a computed integer");
    let program = format!(
        "{source}
        node start [beginprogram][true] {{
            Print#(check_count(0)); Print#(\" \");
            Print#(check_count(1)); Print#(\" \");
            Print#(check_count(3)); endprogram;
        }}"
    );
    for mode in ["0", "1"] {
        let output = build_native_output(&program, "structured_load", Some(mode));
        assert_eq!(output, "10 12 14", "HIR mode {mode}");
    }
}

#[test]
fn structured_returns_reject_address_carriers_on_any_path() {
    for (result, tail) in [
        ("Ptr<const Int>", "let pp = &q; term *pp;"),
        ("Int", "term q as Int;"),
        ("Int", "let z: Int = *q; z = q as Int; term z;"),
        ("Int", "when n > 1 { term q as Int; } term x;"),
        ("Int", "term match n { 0 => *q, _ => q as Int };"),
    ] {
        let bad = format!(
            "defn bad(n: Int) -> {result} {{
                let x: Int = 1;
                let p: Ptr<const Int> = &x;
                let q: Ptr<const Int> = p;
                foreach i in 0..n {{ when i < 2 {{ x = *q + 2; }} }}
                {tail}
            }}"
        );
        let message = type_error(&bad);
        assert!(
            message.contains("dangling pointer error"),
            "{bad}: {message}"
        );
    }
}

#[test]
fn match_values_preserve_local_address_provenance() {
    for tail in [
        "term match n { 0 => 0, _ => { let r = q; r as Int } };",
        "term match q { r => r as Int };",
        "term match n { r => { foreach i in 0..1 { let r: Int = q as Int; term r; } 0 } };",
        "term match n { r => { when n > 0 { let r: Int = q as Int; term r; } 0 } };",
        "let r: Int = 0; term match q { r => r as Int };",
        "term match n { 0 => { let y = 4; (&y) as Int }, _ => 0 };",
        "let y: Int = 0; match n { 0 => { y = q as Int; }, _ => {} }; term y;",
        "match n { 0 => { term q as Int; }, _ => {} }; term 0;",
    ] {
        let bad = format!(
            "defn bad(n: Int) -> Int {{
                let x: Int = 3; let q: Ptr<const Int> = &x;
                {tail}
            }}"
        );
        let message = type_error(&bad);
        assert!(
            message.contains("dangling pointer error"),
            "{bad}: {message}"
        );
    }
    for result in [
        "match n { 0 => *q, _ => 0 }",
        "match n { 0 => { let y = *q; y }, _ => 0 }",
        "match *q { 0 => 1, _ => 2 }",
    ] {
        let source = format!(
            "defn select_value(n: Int) -> Int {{
                let x: Int = 3; let q: Ptr<const Int> = &x; term {result};
            }}"
        );
        parse_and_check("scalar_match.bv", &source).expect("integer arms");
    }
}

#[test]
fn match_bindings_do_not_taint_enclosing_declarations() {
    for branch in [
        "match q { r => { let seen = *r; } };",
        "match n { 0 => { let r = q; let seen = *r; }, _ => {} };",
    ] {
        let source = format!(
            "defn f(n: Int) -> Int {{
                let r: Int = 7; let x: Int = 1; let q: Ptr<const Int> = &x;
                {branch} term r;
            }}"
        );
        parse_and_check("outer_scalar.bv", &source).expect("return the outer integer");
    }
}

#[test]
fn overflowing_alias_offsets_do_not_prove_disjointness() {
    for access in [
        "p[9223372036854775807] = 1.0;",
        "let r: Ptr<Float> = &p[9223372036854775807]; r[0] = 1.0;",
    ] {
        let source = format!(
            "let a: Float[4];
             defn bad() {{
                let p: Ptr<Float> = &a[1];
                let q: Ptr<Float> = &a[0];
                {access}
                q[0] = 2.0;
             }}"
        );
        let message = type_error(&source);
        assert!(message.contains("overlap"), "{message}");
    }
}

#[test]
fn guarded_pointer_shadow_does_not_escape_as_outer_integer() {
    let source = "defn read_outer(n: Int) -> Int {
        let x: Int = 2; let q: Ptr<const Int> = &x;
        let r: Int = 7; when n > 0 { let r = q; } term r;
    }";
    parse_and_check("outer_integer.bv", source).expect("shadow ends with guard");
    let run = format!(
        "{source}\nnode start [beginprogram][true] {{ Print#(read_outer(0)); Print#(\" \"); Print#(read_outer(1)); endprogram; }}"
    );
    for mode in ["0", "1"] {
        assert_eq!(
            build_native_output(&run, "outer_integer", Some(mode)),
            "7 7"
        );
    }
}

#[test]
fn expired_shadow_cannot_hide_a_state_escape() {
    for branch in [
        "when n > 0 { let saved: Int = 0; }",
        "foreach saved in 0..n { let seen = saved; }",
        "match n { saved => { let seen = saved; } };",
    ] {
        let source = format!(
            "let saved: Int = 0;
            defn bad(n: Int) {{
                let x: Int = 2; let q: Ptr<const Int> = &x;
                {branch} saved = q as Int;
            }}"
        );
        let message = type_error(&source);
        assert!(
            message.contains("dangling pointer error") && message.contains("in state"),
            "{message}"
        );
    }
}

#[test]
fn address_of_pointee_and_container_places_are_distinguished() {
    let container = r#"
defn bad(p: Ptr<const Int>) -> Ptr<Ptr<const Int>> {
    let arr: Ptr<const Int>[1] = [p];
    term &arr[0];
};
"#;
    let message = type_error(container);
    assert!(
        message.contains("dangling pointer error") && message.contains("'arr'"),
        "{message}"
    );

    let field = r#"
obj Holder { p: Ptr<const Int>; }
defn bad(p: Ptr<const Int>) -> Ptr<Ptr<const Int>> {
    let h: Holder = Holder { p: p };
    term &h.p;
};
"#;
    let message = type_error(field);
    assert!(
        message.contains("dangling pointer error") && message.contains("'h'"),
        "{message}"
    );

    for source in [
        r#"
defn pointee(p: Ptr<const Int>) -> Ptr<const Int> {
    term &p[0];
};
"#,
        r#"
defn copied(p: Ptr<const Int>) -> Ptr<const Int> {
    let q: Ptr<const Int> = p;
    term &q[0];
};
"#,
    ] {
        parse_and_check("pointer_pointee_place.bv", source)
            .expect("a pointer place addresses the caller-owned pointee");
    }

    let local = r#"
defn bad() -> Ptr<const Int> {
    let x: Int = 1;
    let q: Ptr<const Int> = &x;
    term &q[0];
};
"#;
    let message = type_error(local);
    assert!(
        message.contains("dangling pointer error") && message.contains("'x'"),
        "{message}"
    );
}
#[test]
fn expired_guarded_shadow_does_not_poison_later_alias_overlap() {
    // False negative: the shadow makes overlapping outer aliases look disjoint.
    let missed = r#"
let arr: Float[4];
defn bad(flag: Int) {
    let p: Ptr<Float> = &arr[0];
    let q: Ptr<Float> = &arr[0];
    when flag > 0 { let p: Ptr<Float> = &arr[1]; }
    p[0] = 1.0;
    q[0] = 2.0;
};
"#;
    let message = type_error(missed);
    assert!(message.contains("overlap"), "{message}");

    // False positive: the shadow makes disjoint outer aliases look overlapping.
    let invented = r#"
let arr: Float[4];
defn good(flag: Int) {
    let p: Ptr<Float> = &arr[0];
    let q: Ptr<Float> = &arr[1];
    when flag > 0 { let p: Ptr<Float> = &arr[1]; }
    p[0] = 1.0;
    q[0] = 2.0;
};
"#;
    parse_and_check("expired_guard_alias_fp.bv", invented)
        .expect("guarded shadow expires before the later alias writes");
}

#[test]
fn expired_guarded_shadow_does_not_poison_later_call_overlap() {
    // False negative: the outer aliases reach the callee as overlapping pointers.
    let missed = r#"
let arr: Float[4];
let other: Float[4];
defn fill(p: Ptr<Float>, q: Ptr<Float>) {
    p[0] = 1.0;
    q[0] = 2.0;
};
defn bad(flag: Int) {
    let p: Ptr<Float> = &arr[0];
    let q: Ptr<Float> = &arr[0];
    when flag > 0 { let p: Ptr<Float> = &other[0]; }
    fill(p, q);
};
"#;
    let message = type_error(missed);
    assert!(message.contains("multiple mutable pointers"), "{message}");

    // False positive: the callee actually receives pointers into distinct roots.
    let invented = r#"
let arr: Float[4];
let other: Float[4];
defn fill(p: Ptr<Float>, q: Ptr<Float>) {
    p[0] = 1.0;
    q[0] = 2.0;
};
defn good(flag: Int) {
    let p: Ptr<Float> = &arr[0];
    let q: Ptr<Float> = &other[0];
    when flag > 0 { let p: Ptr<Float> = &other[0]; }
    fill(p, q);
};
"#;
    parse_and_check("expired_guard_call_fp.bv", invented)
        .expect("guarded shadow expires before the later call");
}

#[test]
fn conditional_rebinding_retains_each_possible_root() {
    for use_site in ["p[0] = 1; q[0] = 2;", "fill(p, q);"] {
        for root in ["a", "b"] {
            let source = format!(
                "defn fill(x: Ptr<Int>, y: Ptr<Int>) {{ x[0] = 1; y[0] = 2; }}
                defn probe(c: Int) {{
                    let a: Int[2]; let b: Int[2];
                    let p: Ptr<Int> = &a[0];
                    when c > 0 {{ p = &b[0]; }}
                    let q: Ptr<Int> = &{root}[0];
                    {use_site}
                }}"
            );
            let message = type_error(&source);
            assert!(message.contains("overlap"), "{message}");
        }
    }
}

#[test]
fn guarded_pointer_writes_agree_with_interpreter_and_both_emitters() {
    use briev_compiler::interpreter::Value;
    let source = r#"
defn probe(n: Int) -> Int {
    let a: Int[2] = [0, 0];
    let p: Ptr<Int> = &a[0];
    let q: Ptr<Int> = &a[1];
    when n > 0 { let p: Ptr<Int> = &a[1]; }
    p[0] = 3; q[0] = 7;
    term a[0] * 10 + a[1];
}"#;
    let (items, _) = parse_and_check("shadow_writes.bv", source).expect("distinct elements");
    let mut interpreter = Interpreter::new();
    interpreter.load_program(&items);
    for input in [0, 1] {
        let result = interpreter
            .call_function("probe", &[Value::int(input)])
            .unwrap();
        assert_eq!(result.as_i64(), Some(37));
    }
    let run = format!(
        "{source}\nnode start [beginprogram][true] {{ Print#(probe(0)); Print#(\" \"); Print#(probe(1)); endprogram; }}"
    );
    for mode in ["0", "1"] {
        assert_eq!(
            build_native_output(&run, "shadow_writes", Some(mode)),
            "37 37"
        );
    }
}

#[test]
fn match_and_block_aliases_retain_the_selected_root() {
    for branch in [
        "match p { r => { fill(r, p); } };",
        "let q: Ptr<Int> = match n { 0 => p, _ => &b[0] }; fill(q, p);",
        "match n { 0 => { let q = p; q[0] = 4; }, _ => {} }; p[0] = 2;",
    ] {
        let source = format!(
            "defn fill(x: Ptr<Int>, y: Ptr<Int>) {{ x[0] = 1; y[0] = 2; }}
            defn probe(n: Int) {{
                let a: Int[2]; let b: Int[2];
                let p: Ptr<Int> = &a[0];
                {branch}
            }}"
        );
        let message = type_error(&source);
        assert!(message.contains("overlap"), "{message}");
    }
}

#[test]
fn forwarding_and_address_roundtrips_preserve_possible_overlap() {
    for bindings in [
        "let q: Ptr<Int> = forward(p);",
        "let i: Int = p as Int; let j: Int = i; let q: Ptr<Int> = j as Ptr<Int>;",
    ] {
        let source = format!(
            "defn forward(t: Ptr<Int>) -> Ptr<Int> {{ term t; }}
            defn probe() {{
                let a: Int[2]; let p: Ptr<Int> = &a[0];
                {bindings}
                p[0] = 1; q[0] = 2;
            }}"
        );
        let message = type_error(&source);
        assert!(message.contains("overlap"), "{message}");
    }
}

#[test]
fn return_carrier_summaries_do_not_depend_on_declaration_order() {
    let ptr = "defn project(p: Ptr<Int>) -> Ptr<Int> { term p; }";
    let scalar = "defn project() -> Int { term 42; }";
    let leak = "defn leak() -> Ptr<Int> { let local: Int[2] = [1,2]; term project(&local[0]); }";
    for declarations in [format!("{ptr}\n{scalar}"), format!("{scalar}\n{ptr}")] {
        let items = parse_items(&format!("{declarations}\n{leak}"));
        let errors = briev_compiler::analysis::pointer_safety::check(&items);
        assert!(
            errors
                .iter()
                .any(|e| e.to_string().contains("dangling pointer error")),
            "{declarations}: {errors:?}"
        );
    }
}

#[test]
fn scalar_annotation_cannot_hide_a_local_address_behind_another_arity() {
    let source = "defn project(p: Ptr<Int>) -> Ptr<Int> { term p; }
        defn project() -> Int { term 42; }
        defn leak() -> Int { let local: Int[2] = [1,2]; term project(&local[0]); }";
    assert!(type_error(source).contains("dangling pointer error"));
}

#[test]
fn scalar_return_with_distinct_arity_does_not_inherit_address_taint() {
    let items = parse_items(
        "defn project(p: Ptr<Int>) -> Int { term 42; }
        defn project(p: Ptr<Int>, n: Int) -> Ptr<Int> { term p; }
        defn safe() -> Int { let local: Int[2] = [1,2]; term project(&local[0]); }",
    );
    let errors = briev_compiler::analysis::pointer_safety::check(&items);
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn exported_callable_cannot_return_a_local_address() {
    let items = parse_items(
        "export defn leak() -> Ptr<Int> { let local: Int[2] = [1,2]; term &local[0]; }",
    );
    let errors = briev_compiler::analysis::pointer_safety::check(&items);
    assert!(
        errors
            .iter()
            .any(|e| e.to_string().contains("dangling pointer error")),
        "{errors:?}"
    );
}

fn pointer_diagnostics(source: &str) -> String {
    briev_compiler::analysis::pointer_safety::check(&parse_items(source))
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn declaration_effects_survive_reordering_and_forwarding() {
    let both = "defn fill(p: Ptr<Int>, q: Ptr<Int>) { p[0] = 1; q[0] = 2; }";
    let one = "defn fill(p: Ptr<Int>, q: Ptr<Int>, r: Ptr<Int>) { p[0] = 3; }";
    for pair in [format!("{both}\n{one}"), format!("{one}\n{both}")] {
        let base = format!(
            "let a: Int[2]; let b: Int[2]; {pair}
            defn relay(p: Ptr<Int>, q: Ptr<Int>, r: Ptr<Int>) {{ fill(r, p); }}"
        );
        let effects = analyze_resource_effects(&parse_items(&base), &HashSet::new());
        assert_eq!(effects.param_writes("relay"), [0, 2].into());
        for call in ["fill(&a[0], &a[0])", "relay(&a[0], &b[0], &a[0])"] {
            let errors = pointer_diagnostics(&format!("{base} defn bad() {{ {call}; }}"));
            assert!(
                errors.contains("multiple mutable pointers"),
                "{call}: {errors}"
            );
        }
        let errors = pointer_diagnostics(&format!(
            "{base} defn good() {{
            fill(&a[0], &a[0], &a[0]); relay(&a[0], &a[0], &b[0]); }}"
        ));
        assert!(errors.is_empty(), "{errors}");
    }
}

#[test]
fn declaration_effects_include_exports_and_ambiguous_candidates() {
    let both = "defn fill(p: Ptr<Int>, q: Ptr<Int>) { p[0] = 1; q[0] = 2; }";
    for decl in [
        format!("export {both}"),
        format!("{both} defn fill(p: Ptr<Int>, q: Ptr<Int>) {{ p[0] = 3; }}"),
    ] {
        let errors = pointer_diagnostics(&format!(
            "let a: Int[2]; {decl} defn bad() {{ fill(&a[0], &a[0]); }}"
        ));
        assert!(errors.contains("multiple mutable pointers"), "{errors}");
    }
}

#[test]
fn declaration_effects_separate_receivers_and_free_functions() {
    let base = "let a: Int[2];
        obj Writer { x: Int; defn paint(p: Ptr<Int>, q: Ptr<Int>) { p[0] = 1; q[0] = 2; } }
        obj Reader { x: Int; defn paint(p: Ptr<Int>, q: Ptr<Int>) { p[0] = 1; } }
        defn paint(p: Ptr<Int>, q: Ptr<Int>) { p[0] = 3; }";
    let bad = pointer_diagnostics(&format!(
        "{base} defn bad(w: Writer) {{ w.paint(&a[0], &a[0]); }}"
    ));
    assert!(bad.contains("multiple mutable pointers"), "{bad}");
    let good = pointer_diagnostics(&format!(
        "{base} defn good(w: Reader) {{ w.paint(&a[0], &a[0]); paint(&a[0], &a[0]); }}"
    ));
    assert!(good.is_empty(), "{good}");
}

#[test]
fn declaration_effects_distinguish_fresh_and_forwarded_storage() {
    let source = "let shared: Int[2];
        defn make(n: Int) -> Ptr<Int> {
            let buf: Ptr<Int> = Malloc#(n * 8) as Ptr<Int>;
            foreach j in 0..n { buf[j] = 0; }
            term buf;
        }
        defn use_buffers() {
            let p: Ptr<Int> = make(2);
            let q: Ptr<Int> = make(2);
            p[0] = 1; q[0] = 2;
        }";
    let good = pointer_diagnostics(source);
    assert!(good.is_empty(), "{good}");
    for result in [
        "term &shared[0];",
        "when n > 1 { term &shared[0]; } term buf;",
        "buf = &shared[0]; term buf;",
    ] {
        let errors = pointer_diagnostics(&source.replace("term buf;", result));
        assert!(errors.contains("overlap"), "{result}: {errors}");
    }
}

#[test]
fn declaration_effects_use_the_receiver_in_forwarded_calls() {
    let source = "
        obj Writer { x: Int; defn paint(w: Writer, p: Ptr<Int>, q: Ptr<Int>) { p[0] = 1; q[0] = 2; } }
        obj Reader { x: Int; defn paint(p: Ptr<Int>, q: Ptr<Int>) { p[0] = 1; } }
        defn route(w: Reader, p: Ptr<Int>, q: Ptr<Int>) { w.paint(q, p); }
        defn route_both(w: Writer, p: Ptr<Int>, q: Ptr<Int>) { w.paint(q, p); }
        defn mixed(w: Reader, other: Writer, p: Ptr<Int>, q: Ptr<Int>) {
            when p[0] > 0 { let w: Writer = other; w.paint(q,p); }
            w.paint(p,q);
        }";
    let effects = analyze_resource_effects(&parse_items(source), &HashSet::new());
    assert_eq!(effects.param_writes("route"), [2].into());
    assert_eq!(effects.param_writes("route_both"), [1, 2].into());
    assert_eq!(effects.param_writes("mixed"), [2, 3].into());
}

#[test]
fn declaration_effects_follow_parameter_identity_after_shadowing() {
    let source = "let a: Int[2]; let b: Int[2];
        defn write(p: Ptr<Int>, q: Ptr<Int>) {
            when q[0] > 0 { let p: Ptr<Int> = &b[0]; p[0] = 2; }
            p[0] = 3; q[0] = 1;
        }
        defn bad() { write(&a[0], &a[0]); }";
    let errors = pointer_diagnostics(source);
    assert!(errors.contains("multiple mutable pointers"), "{errors}");
    let effects = analyze_resource_effects(&parse_items(source), &HashSet::new());
    assert_eq!(effects.param_writes("write"), [0, 1].into());
}

#[test]
fn receiver_return_and_lexical_shadow_control_address_escape() {
    let source = "
        obj Reader { n: Int; defn pick(p: Ptr<Int>) -> Int { term p[0]; } }
        obj Holder { n: Int; defn pick(p: Ptr<Int>) -> Ptr<Int> { term p; } }
        defn pick(p: Ptr<Int>) -> Int { term p[0]; }
        defn probe(r: Reader, h: Holder) -> Int {
            let local: Int[2] = [1,2];
            when local[0] == 0 { let r: Holder = h; }
            term r.pick(&local[0]);
        }";
    let safe = pointer_diagnostics(source);
    assert!(safe.is_empty(), "{safe}");
    let leak = pointer_diagnostics(&source.replace("term r.pick", "term h.pick"));
    assert!(leak.contains("dangling pointer error"), "{leak}");
    let hidden = pointer_diagnostics(
        "defn pick(p: Ptr<Int>) -> Int { term p[0]; }
        defn probe(pick: Ptr<Int> -> Ptr<Int>) -> Ptr<Int> {
            let local: Int[2] = [1,2]; term pick(&local[0]);
        }",
    );
    assert!(hidden.contains("dangling pointer error"), "{hidden}");
}

#[test]
fn bounded_rest_and_repeated_call_effects_stay_declaration_relative() {
    let source = "defn pick(p: Ptr<Int>, ...args: Int[<=1]) -> Ptr<Int> { term p; }
        defn pick(p: Ptr<Int>, x: Int, y: Int) -> Int { term x; }
        defn probe() -> Int { let local: Int[2] = [1,2]; term pick(&local[0], 1, 2); }";
    let safe = pointer_diagnostics(source);
    assert!(safe.is_empty(), "{safe}");
    let leak = pointer_diagnostics(&source.replace("], 1, 2);", "], 1);"));
    assert!(leak.contains("dangling pointer error"), "{leak}");
    let effects = analyze_resource_effects(
        &parse_items(
            "
        let a: Int[4];
        defn store(p: Ptr<Int>) { p[0] = 4; }
        defn store() { a[3] = 5; }
        defn cycle(p: Ptr<Int>, q: Ptr<Int>) { cycle(q,p); store(p); }
        defn outer() { store(&a[0]); }",
        ),
        &HashSet::new(),
    );
    assert_eq!(effects.param_writes("cycle"), [0, 1].into());
    assert!(effects.of("cycle").writes.is_empty());
    assert!(effects.of("outer").writes.contains("a"));
    assert!(!effects.of("outer").regions_complete);
    assert!(!effects.of("store").regions_complete);
}

#[test]
fn checked_receiver_distinguishes_inferred_locals_and_nested_results() {
    let source = "
        obj Reader { n: Int; defn paint(p: Ptr<Int>, q: Ptr<Int>) { p[0] = 1; } }
        obj Writer { n: Int; defn paint(p: Ptr<Int>, q: Ptr<Int>) { p[0] = 1; q[0] = 2; } }
        defn identity(r: Reader) -> Reader { term r; }
        defn probe(r: Reader, w: Writer, p: Ptr<Int>) {
            let inferred = r;
            inferred.paint(p,p);
            identity(r).paint(p,p);
        }";
    parse_and_check("reader.bv", source).expect("only the first pointer can be written");
    let bad = source.replace("inferred = r", "inferred = w");
    let error = type_error(&bad);
    assert!(error.contains("multiple mutable pointers"), "{error}");
}

#[test]
fn checked_callback_cannot_inherit_free_function_effects() {
    let source = "
        defn paint(p: Ptr<Int>, q: Ptr<Int>) { p[0] = 1; }
        defn probe(paint: (Ptr<Int>, Ptr<Int>) -> Void, p: Ptr<Int>, q: Ptr<Int>) {
            paint(p,q);
        }";
    parse_and_check("callback.bv", source).expect("separate parameters");
    let error = type_error(&source.replace("paint(p,q)", "paint(p,p)"));
    assert!(error.contains("multiple mutable pointers"), "{error}");
    let effects = analyze_resource_effects(&parse_items(source), &HashSet::new());
    assert_eq!(effects.param_writes("probe"), [1, 2].into());
    assert!(!effects.of("probe").regions_complete);
}

#[test]
fn checked_indirect_accesses_follow_signature_and_forwarding() {
    let source = "
        defn apply(cb: (Ptr<Int>, Ptr<const Int>, Int) -> Void, dst: Ptr<Int>, src: Ptr<const Int>) {
            let alias = cb;
            alias(dst,src,1);
        }
        defn relay(cb: (Ptr<Int>, Ptr<const Int>, Int) -> Void, src: Ptr<const Int>, dst: Ptr<Int>) {
            apply(cb,dst,src);
        }";
    parse_and_check("relay.bv", source).expect("one writable pointer");
    let effects = analyze_resource_effects(&parse_items(source), &HashSet::new());
    let relay = effects.of("relay");
    assert_eq!(relay.param_reads, [1, 2].into());
    assert_eq!(relay.param_writes, [2].into());
    assert!(relay.observable);
    assert!(!relay.regions_complete);
    for args in ["dst,src", "dst,src,1,1"] {
        let error = type_error(&source.replace("alias(dst,src,1)", &format!("alias({args})")));
        assert!(error.contains("requires 3 arguments"), "{error}");
    }
}

#[test]
fn checked_callback_cannot_return_a_local_through_a_shadowed_scalar_function() {
    let source = "
        defn pick(p: Ptr<Int>) -> Int { term p[0]; }
        defn leak(pick: (Ptr<Int>) -> Ptr<Int>) -> Ptr<Int> {
            let local: Int[2] = [1, 2];
            let escaped: Ptr<Int> = pick(&local[0]);
            term escaped;
        }";
    let errors = pointer_diagnostics(source);
    assert!(errors.contains("dangling pointer"), "{errors}");
}

#[test]
fn checked_inferred_receiver_preserves_return_provenance() {
    let source = "
        obj Reader { n: Int; defn pick(p: Ptr<Int>) -> Int { term p[0]; } }
        obj Holder { n: Int; defn pick(p: Ptr<Int>) -> Ptr<Int> { term p; } }
        defn probe(r: Reader, h: Holder) -> Int {
            let local: Int[2] = [1,2];
            let inferred = r;
            term inferred.pick(&local[0]);
        }";
    parse_and_check("reader.bv", source).expect("a scalar can leave the frame");
    let bad = source
        .replace("inferred = r", "inferred = h")
        .replace("h: Holder) -> Int", "h: Holder) -> Ptr<Int>");
    let error = type_error(&bad);
    assert!(error.contains("dangling pointer"), "{error}");
}

#[test]
fn cell_members_keep_checked_receiver_effects() {
    for kind in ["txn", "defn"] {
        let source = format!(
            "obj Reader {{ n: Int; defn paint(p: Ptr<Int>, q: Ptr<Int>) {{ p[0] = 1; }} }}
             obj Writer {{ n: Int; defn paint(p: Ptr<Int>, q: Ptr<Int>) {{ p[0] = 1; q[0] = 2; }} }}
             cell Worker {{
                 {kind} probe(r: Reader, w: Writer, p: Ptr<Int>, n: Int) [n > 0][n >= 0] {{
                     let inferred = r;
                     inferred.paint(p,p);
                 }};
             }};"
        );
        parse_and_check("cell.bv", &source).unwrap_or_else(|e| panic!("{kind}: {e:?}"));
        let error = type_error(&source.replace("inferred = r", "inferred = w"));
        assert!(
            error.contains("multiple mutable pointers"),
            "{kind}: {error}"
        );
    }
}

#[test]
fn named_function_value_preserves_only_proven_effects() {
    let source = "
        defn first(p: Ptr<Int>, q: Ptr<Int>) -> Int { p[0] = 1; term 1; }
        defn both(p: Ptr<Int>, q: Ptr<Int>) -> Int { p[0] = 1; q[0] = 2; term 2; }
        defn probe(p: Ptr<Int>, q: Ptr<Int>) -> Int {
            let f = first;
            let g = f;
            term g(p,q);
        }";
    let safe = source.replace("g(p,q)", "g(p,p)");
    parse_and_check("alias.bv", &safe).expect("only first writes");
    for replacement in ["let f = both;", "let f = first; f = both;"] {
        let error = type_error(&safe.replace("let f = first;", replacement));
        assert!(error.contains("multiple mutable pointers"), "{error}");
    }
    let effects = analyze_resource_effects(&parse_items(source), &HashSet::new());
    assert_eq!(effects.param_writes("probe"), [0].into());
    let changed = source.replace("let f = first;", "let f = first; f = both;");
    let effects = analyze_resource_effects(&parse_items(&changed), &HashSet::new());
    assert_eq!(effects.param_writes("probe"), [0, 1].into());
}

#[test]
fn resource_reads_follow_lexical_hir_bindings() {
    let source = "
        let shared: Int = 1;
        defn local(shared: Int) -> Int { term shared; }
        defn initial() -> Int { let shared = shared; term shared; }
        defn forward() -> Int { let f = initial; term f(); }";
    let effects = analyze_resource_effects(&parse_items(source), &HashSet::new());
    assert!(effects.of("local").reads.is_empty());
    assert!(effects.of("initial").reads.contains("shared"));
    assert!(effects.of("forward").reads.contains("shared"));
}

#[test]
fn copied_function_value_executes_on_both_native_routes() {
    let source = r#"
        defn first(p: Ptr<Int>, q: Ptr<Int>) -> Int { p[0] = 7; term 2; }
        defn probe(p: Ptr<Int>) -> Int {
            let f = first;
            let g = f;
            term g(p,p);
        }
        let data: Int[2] = [0,0];
        node run [beginprogram][true] {
            let result = probe(&data[0]);
            println!("{}", result + data[0]);
        }"#;
    for mode in ["0", "1"] {
        assert_eq!(build_native_output(source, "alias", Some(mode)).trim(), "9");
    }
}

#[test]
fn function_alias_never_captures_a_shadowing_parameter_or_duplicate() {
    let source = "
        defn pick(p: Ptr<Int>, q: Ptr<Int>) -> Int { p[0] = 1; term 1; }
        defn apply(pick: (Ptr<Int>, Ptr<Int>) -> Int, p: Ptr<Int>) -> Int {
            let f = pick;
            term f(p,p);
        }";
    let error = type_error(source);
    assert!(error.contains("multiple mutable pointers"), "{error}");
    let duplicate = "
        defn pick() -> Int { term 1; }
        defn pick() -> Int { term 2; }
        defn apply() -> Int { let f = pick; term f(); }";
    let effects = analyze_resource_effects(&parse_items(duplicate), &HashSet::new());
    assert!(effects.of("apply").observable);
    assert!(!effects.of("apply").regions_complete);
}

#[test]
fn pointer_reads_keep_both_roots_after_conditional_reassignment() {
    let source = "
        defn load(a: Ptr<Int>, b: Ptr<Int>, flag: Bool) -> Int {
            let p = a;
            when flag { p = b; }
            term p[0];
        }
        defn relay(flag: Bool, y: Ptr<Int>, x: Ptr<Int>) -> Int {
            term load(x, y, flag);
        }";
    let effects = analyze_resource_effects(&parse_items(source), &HashSet::new());
    assert_eq!(effects.of("load").param_reads, [0, 1].into());
    assert_eq!(effects.of("relay").param_reads, [1, 2].into());
}

#[test]
fn lexical_writes_distinguish_local_storage_from_shared_storage() {
    let source = "
        let shared: Int = 0;
        let values: Int[2];
        defn private_write() {
            let shared = 1;
            let values: Int[2];
            shared = 2;
            values[0] = shared;
        }
        defn visible_write(n: Int) {
            when n > 0 { let shared = 3; shared = 4; }
            shared = n;
            values[0] = n;
        }";
    let effects = analyze_resource_effects(&parse_items(source), &HashSet::new());
    assert!(effects.of("private_write").writes.is_empty());
    assert_eq!(
        effects.of("visible_write").writes,
        ["shared".into(), "values".into()].into()
    );
}

#[test]
fn expression_block_writes_reach_callers() {
    let source = "
        let shared: Int = 0;
        defn write(n: Int) -> Int {
            term match n { 0 => { shared = 2; 1 }, _ => 0 };
        }
        defn relay(n: Int) -> Int { term write(n); }";
    let effects = analyze_resource_effects(&parse_items(source), &HashSet::new());
    assert!(effects.of("relay").writes.contains("shared"));
}

#[test]
fn uncertain_pointer_access_cannot_hide_behind_another_region_on_the_same_array() {
    let source = "
        let data: Int[4];
        let flag: Bool = false;
        defn worker() {
            let p = &data[1];
            when flag { p = &data[2]; }
            data[0] = 3;
            p[0] = 7;
        }
        defn other() { data[2] = 8; }";
    let map = analyze_resource_effects(&parse_items(source), &HashSet::new());
    let worker = map.of("worker");
    assert!(worker.writes.contains("data"));
    assert!(worker.races_with(&map.of("other")).is_some(), "{worker:?}");
}

#[test]
fn conditional_pointer_reads_require_complete_regions() {
    let source = "
        let data: Int[4];
        let flag: Bool = false;
        defn worker() -> Int {
            let p = &data[1];
            when flag { p = &data[2]; }
            term data[0] + p[0];
        }
        defn other() { data[2] = 8; }";
    for (program, conflict) in [
        (source.to_owned(), true),
        (source.replace("when flag { p = &data[2]; }", ""), false),
    ] {
        let map = analyze_resource_effects(&parse_items(&program), &HashSet::new());
        let worker = map.of("worker");
        assert_eq!(
            worker.races_with(&map.of("other")).is_some(),
            conflict,
            "{worker:?}"
        );
    }
}

#[test]
fn expression_block_pointer_rebinding_reaches_callers() {
    let source = "
        let a: Int[4];
        let b: Int[4];
        defn write(x: Ptr<Int>, y: Ptr<Int>, n: Int) -> Int {
            let p = x;
            let v = match n { 0 => { p = y; 1 }, _ => 0 };
            p[0] = v;
            term v;
        }
        defn relay(n: Int) -> Int { term write(&a[0], &b[0], n); }";
    let effects = analyze_resource_effects(&parse_items(source), &HashSet::new());
    assert_eq!(effects.of("relay").writes, ["a".into(), "b".into()].into());
}

#[test]
fn guarded_expression_writes_invalidate_outer_pointer_offsets() {
    let source = "
        let data: Int[4];
        let flag: Bool = false;
        defn worker() {
            let p = &data[1];
            when flag {
                let v = match flag { true => { p = &data[2]; 1 }, _ => 0 };
            }
            p[0] = 7;
        }
        defn other() { data[2] = 8; }";
    let map = analyze_resource_effects(&parse_items(source), &HashSet::new());
    let worker = map.of("worker");
    assert!(worker.races_with(&map.of("other")).is_some(), "{worker:?}");
}

#[test]
fn private_array_access_preserves_shared_region_precision() {
    let source = "
        let data: Int[4];
        defn worker() {
            let scratch: Int[4];
            scratch[0] = 1;
            data[1] = scratch[0];
        }
        defn other() { data[2] = 8; }";
    let map = analyze_resource_effects(&parse_items(source), &HashSet::new());
    let worker = map.of("worker");
    assert!(worker.regions_complete, "{worker:?}");
    assert!(worker.races_with(&map.of("other")).is_none());
}

#[test]
fn region_loop_entry_accounts_for_later_iterations() {
    for (binding, access, rebind) in [
        ("let p = &data[0];", "p[0] = 4;", "p = &data[2];"),
        ("let k = 0;", "data[k] = 4;", "k = 2;"),
        ("let k = 0;", "let v = data[k];", "when i == 0 { k = 2; }"),
    ] {
        let program = format!(
            "let data: Int[4];
            defn worker() {{ {binding} foreach i in 0..2 {{ {access} {rebind} }} }}
            defn other() {{ data[2] = 8; }}"
        );
        let map = analyze_resource_effects(&parse_items(&program), &HashSet::new());
        let worker = map.of("worker");
        assert!(
            worker.races_with(&map.of("other")).is_some(),
            "{program} {worker:?}"
        );
    }
}

#[test]
fn region_joins_preserve_outer_offsets_when_inner_names_are_written() {
    let source = "
        let data: Int[4];
        let flag: Bool = false;
        defn worker() {
            let p = &data[0];
            let k = 1;
            when flag { let p = &data[1]; p = &data[2]; }
            foreach i in 0..2 { let k = i; k = 2; }
            p[0] = data[k];
        }
        defn other() { data[2] = 8; }";
    let map = analyze_resource_effects(&parse_items(source), &HashSet::new());
    let worker = map.of("worker");
    assert!(worker.regions_complete, "{worker:?}");
    assert!(worker.races_with(&map.of("other")).is_none(), "{worker:?}");
}

#[test]
fn region_casts_cannot_reuse_source_indices_without_conversion_evidence() {
    let source = "
        let data: Int[512];
        defn worker() { data[256 as UInt8] = 4; }
        defn other() { data[0] = 8; }";
    let map = analyze_resource_effects(&parse_items(source), &HashSet::new());
    let worker = map.of("worker");
    assert!(worker.races_with(&map.of("other")).is_some(), "{worker:?}");
}

#[test]
fn region_pointer_casts_and_choices_do_not_hide_accesses() {
    for stmt in [
        "let p = &data[0] as Ptr<UInt8>; p[1] = 4;",
        "let p = match flag { true => &data[0], _ => &data[1] }; *p = 4;",
    ] {
        let program = format!(
            "let data: Int[4]; let flag: Bool = false;
            defn worker() {{ data[3] = 1; {stmt} }}
            defn other() {{ data[0] = 8; }}"
        );
        let map = analyze_resource_effects(&parse_items(&program), &HashSet::new());
        let worker = map.of("worker");
        assert!(
            worker.races_with(&map.of("other")).is_some(),
            "{program} {worker:?}"
        );
    }
}
