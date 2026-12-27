// ===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// ===----------------------------------------------------------------------===//

use briev_compiler::interpreter::{Interpreter, Value};
use briev_compiler::library::parse_and_check;

const SHADOW: &str = r#"
defn shadow(n: Int) -> Int {
    let value: Int = n;
    when n > 0 {
        let value: Int = n - 1;
        Print#(value); Print#("\n");
    };
    term value;
};
"#;

const WRITE_BEFORE_SHADOW: &str = r#"
defn write_before_shadow(n: Int) -> Int {
    let value: Int = n;
    when n > 0 {
        value = n + 4;
        let value: Bool = value == n + 4;
        Print#(value); Print#("\n");
    };
    term value;
};
"#;

#[test]
fn guarded_assignment_updates_its_outer_binding_in_the_interpreter() {
    let source = r#"
defn update(n: Int) -> Int {
    let value: Int = n;
    when n > 0 { value = n + 4; };
    term value;
};
"#;
    let (items, _) = parse_and_check("<scope>", source).expect("ordinary guarded assignment");
    let mut interpreter = Interpreter::new();
    interpreter.load_program(&items);
    for (input, expected) in [(1, 5), (-1, -1)] {
        let result = interpreter.call_function("update", &[Value::int(input)]);
        assert_eq!(result.unwrap().as_i64(), Some(expected));
    }
}

#[test]
fn interpreter_keeps_outer_binding_after_a_guard_shadows_it() {
    let (items, _) = parse_and_check("<scope>", SHADOW).expect("shadowing is valid source");
    let mut interpreter = Interpreter::new();
    interpreter.load_program(&items);
    for input in [-1, 1] {
        let result = interpreter.call_function("shadow", &[Value::int(input)]);
        assert_eq!(result.unwrap().as_i64(), Some(input));
    }
}

#[test]
fn checker_rejects_a_guarded_local_read_after_scope_exit() {
    let source = r#"
defn escape(flag: Bool) -> Int {
    when flag { let local_value: Int = 1; };
    term local_value;
};
"#;
    let error = match parse_and_check("<scope>", source) {
        Ok(_) => panic!("a branch-local binding escaped its lexical scope"),
        Err(error) => error,
    };
    assert!(
        error.contains("undefined variable 'local_value'"),
        "{error}"
    );
}

#[test]
fn checker_accepts_a_different_type_for_the_guarded_shadow() {
    let result = parse_and_check("<scope>", WRITE_BEFORE_SHADOW);
    assert!(result.is_ok(), "valid typed shadow: {:?}", result.err());
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_guard_branches_preserve_lexical_binding_identity() {
    assert_native_branches(SHADOW, "shadow", "-1\n", "0\n1\n");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_guarded_assignment_before_a_shadow_updates_the_outer_binding() {
    assert_native_branches(
        WRITE_BEFORE_SHADOW,
        "write_before_shadow",
        "-1\n",
        "true\n5\n",
    );
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn native_nested_guarded_shadowing_restores_each_enclosing_binding() {
    let source = r#"
defn nested_shadow(n: Int) -> Int {
    let value: Int = n;
    when n > 0 {
        let value: Int = value + 10;
        when value > 10 {
            let value: Int = value + 10;
            Print#(value); Print#("\n");
        };
        Print#(value); Print#("\n");
    };
    term value;
};
"#;
    assert_native_branches(source, "nested_shadow", "-1\n", "21\n11\n1\n");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn assert_native_branches(source: &str, callable: &str, on_false: &str, on_true: &str) {
    use std::{fs, process::Command};

    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("scope.bv");
    fs::write(
        &input,
        format!(
            "{source}\nnode start [beginprogram][true] {{\n \
             let n: Int = get_env_int!(\"BOUND\");\n \
             Print#({callable}(n)); Print#(\"\\n\");\n endprogram 0;\n}};"
        ),
    )
    .unwrap();
    for mode in ["0", "1"] {
        let compile = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .env("BRIEV_HIR_EMIT", mode)
            .arg("build")
            .arg(&input)
            .arg("--out")
            .arg(dir.path())
            .output()
            .unwrap();
        assert!(
            compile.status.success(),
            "mode {mode}: {}",
            String::from_utf8_lossy(&compile.stderr)
        );
        for (bound, expected) in [("-1", on_false), ("1", on_true)] {
            let run = Command::new(dir.path().join("scope"))
                .env("BOUND", bound)
                .output()
                .unwrap();
            assert!(run.status.success(), "mode {mode}, bound {bound}: {run:?}");
            assert_eq!(
                run.stdout,
                expected.as_bytes(),
                "mode {mode}, bound {bound}"
            );
        }
    }
}

#[test]
fn interpreter_restores_guard_declarations_after_unwind() {
    use briev_compiler::ast::{BinaryOpKind, Expr, Statement};

    let mut interpreter = Interpreter::new();
    let name = "value".to_string();
    interpreter.state.insert(name.clone(), Value::int(1));
    let value = Expr::Identifier(name.clone());
    let guard = Statement::Guarded(
        Expr::Bool(true),
        vec![
            Statement::Assign(value.clone(), Expr::Decimal(3)),
            Statement::Let {
                name: name.clone(),
                names: vec![name.clone()],
                ty: None,
                expr: Some(Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(value.clone()),
                    Box::new(Expr::Decimal(10)),
                )),
                modifiers: vec![],
            },
            Statement::Term(Some(value)),
        ],
    );
    let returned = interpreter.exec_stmt(&guard);
    assert!(
        matches!(returned, Err(briev_compiler::errors::RuntimeError::TermReturn(v)) if v.as_i64() == Some(13))
    );
    assert_eq!(interpreter.state[&name].as_i64(), Some(3));
}

#[test]
fn interpreter_guarded_tuple_bindings_restore_distinct_storage() {
    let source = r#"
defn tuple_shadow(n: Int) -> Int {
    let a: Int = n;
    let b: Int = 0;
    let outer = &a;
    when n > 0 {
        a = n + 4;
        let (a, b) = (a, 8);
        a = a + b;
        when *outer != n + 4 { term -99; };
    };
    term a + b;
};
"#;
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    assert_native_branches(source, "tuple_shadow", "-1\n", "5\n");
    let (items, _) = parse_and_check("<scope>", source).expect("ordinary tuple shadow");
    let mut interpreter = Interpreter::new();
    interpreter.load_program(&items);
    for (input, expected) in [(1, 5), (-1, -1)] {
        let result = interpreter.call_function("tuple_shadow", &[Value::int(input)]);
        assert_eq!(result.unwrap().as_i64(), Some(expected));
    }
}

#[test]
fn interpreter_match_pattern_shadows_an_equal_outer_value() {
    use briev_compiler::ast::{Expr, MatchArm, Pattern, Statement};

    let mut interpreter = Interpreter::new();
    let name = "value".to_string();
    interpreter.state.insert(name.clone(), Value::int(1));
    let expr = Expr::Match(
        Box::new(Expr::Decimal(1)),
        vec![MatchArm {
            pattern: Pattern::Binding(name.clone()),
            guard: None,
            body: Box::new(Expr::Block(vec![Statement::Assign(
                Expr::Identifier(name.clone()),
                Expr::Decimal(9),
            )])),
        }],
    );
    interpreter.eval_expr(&expr).unwrap();
    assert_eq!(interpreter.state[&name].as_i64(), Some(1));
}

fn check_guard_bounds(source: &str) -> Result<(), String> {
    use briev_compiler::config_tuning::{
        ContractGatePolicy, install_thread_local_contract_gate_policy,
    };

    install_thread_local_contract_gate_policy(Some(ContractGatePolicy::Deny));
    let result = parse_and_check("<scope>", source).map(|_| ());
    install_thread_local_contract_gate_policy(None);
    result
}

#[test]
fn guarded_write_does_not_export_the_taken_paths_bound() {
    let source = r#"
defn positive(x: Int) -> Int [x > 0][term > 0] {
    term x;
}
defn lookup(flag: Bool) -> Int {
    let index: Int = 0;
    when flag {
        index = positive(1);
    };
    check index > 0;
    term index;
}
"#;
    for source in [
        source.to_owned(),
        source.replace(
            "index = positive(1);",
            "index = positive(1); Print#(index);",
        ),
    ] {
        let err = check_guard_bounds(&source).expect_err("the skipped path leaves index at zero");
        assert!(err.contains("check 'index > 0'"), "{err}");
    }
}

#[test]
fn a_discarded_guard_expression_does_not_make_the_guard_exit() {
    let source = r#"
defn lookup(flag: Bool) -> Int {
    let n: Int = 0;
    when flag {
        n = 3;
        Print#(n);
    };
    check n < 2;
    term n;
}
"#;
    let err = check_guard_bounds(source).expect_err("the taken path can reach the check");
    assert!(err.contains("check 'n < 2'"), "{err}");
}

#[test]
fn terminating_guard_preserves_the_bound_on_the_skipped_path() {
    let source = r#"
defn lookup(flag: Bool, initial: Int) [initial == 0] -> Int {
    let index: Int = initial;
    when flag {
        index = 3;
        term index;
    };
    check index < 2;
    term index;
}
"#;
    check_guard_bounds(source).expect("only the unmodified index reaches the check");
}

#[test]
fn guarded_write_preserves_a_bound_proven_on_both_paths() {
    let source = r#"
defn replacement(value: Int) -> Int [value >= 0][term >= 0] {
    term value;
}
defn lookup(flag: Bool, initial: Int) [initial >= 0] -> Int {
    let index: Int = initial;
    when flag {
        index = replacement(1);
    };
    check index >= 0;
    term index;
}
"#;
    check_guard_bounds(source).expect("both paths establish a nonnegative index");
}

#[test]
fn guarded_consumption_tracks_each_continuing_outer_binding() {
    for body in [
        "a ~= b; when flag { b = 5; };",
        "when flag { a ~= b; let b: Int = 5; };",
        "when flag { a ~= b; let b: Int = b; };",
    ] {
        let source = format!("defn sample(flag: Bool, a: Int, b: Int) -> Int {{ {body} term b; }}");
        let err = parse_and_check("<scope>", &source)
            .err()
            .expect("possible use after move");
        assert!(err.contains("consumed"), "{source}: {err}");
    }
}

#[test]
fn guarded_local_moves_and_exiting_paths_leave_the_outer_value_live() {
    for body in [
        "when flag { let b: Int = 5; a ~= b; };",
        "when flag { a ~= b; term a; };",
        "when flag { let b: Int = b + 1; when b > 1 { let b: Int = b + 2; a ~= b; }; };",
    ] {
        let source = format!("defn sample(flag: Bool, a: Int, b: Int) -> Int {{ {body} term b; }}");
        parse_and_check("<scope>", &source).unwrap_or_else(|e| panic!("{source}: {e}"));
    }
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn nested_guard_initializers_see_the_previous_declaration() {
    assert_native_branches(
        r#"
defn nested(n: Int) -> Int {
    let v: Int = n;
    when n > 0 {
        let v: Int = v + 1;
        when v > 1 {
            v = v + 2;
            let v: Int = v + 4;
            Print#(v); Print#("\n");
        };
        Print#(v); Print#("\n");
    };
    term v;
};
"#,
        "nested",
        "-1\n",
        "8\n4\n1\n",
    );
}

const LOOP_SHADOW: &str = r#"
defn loop_shadow(n: Int) -> Int {
    let value: Int = n;
    foreach i in 2 {
        let value: Bool = n > i;
        Print#(value); Print#("\n");
        break;
    };
    term value;
};
"#;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn loop_break_restores_the_outer_binding_in_both_emitters() {
    assert_native_branches(LOOP_SHADOW, "loop_shadow", "false\n-1\n", "true\n1\n");
}

#[test]
fn loop_break_restores_the_outer_binding_in_the_interpreter() {
    let (items, _) = parse_and_check("<scope>", LOOP_SHADOW).expect("loop shadow");
    let mut interpreter = Interpreter::new();
    interpreter.load_program(&items);
    for n in [-1, 1] {
        let value = interpreter
            .call_function("loop_shadow", &[Value::int(n)])
            .unwrap();
        assert_eq!(value.as_i64(), Some(n));
    }
}

const LOOP_ITEM: &str = r#"
defn loop_item(n: Int) -> Int {
    let i: Int = n;
    let acc: Int = 0;
    foreach i in 2 {
        acc = acc + i;
        foreach i in 2 {
            acc = acc + i;
        };
        acc = acc + i;
    };
    term i + acc;
};
"#;

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
fn nested_foreach_restores_items_and_keeps_writes() {
    assert_native_branches(LOOP_ITEM, "loop_item", "3\n", "5\n");
}

#[test]
fn interpreter_restores_items_and_keeps_writes() {
    let (items, _) = parse_and_check("<scope>", LOOP_ITEM).expect("nested foreach");
    let mut interpreter = Interpreter::new();
    interpreter.load_program(&items);
    let value = interpreter
        .call_function("loop_item", &[Value::int(7)])
        .unwrap();
    assert_eq!(value.as_i64(), Some(11));
}

#[test]
fn loop_declarations_cannot_escape_an_empty_iteration_space() {
    for name in ["i", "local"] {
        let source = format!(
            "defn f() -> Int {{ foreach i in 0 {{ let local: Int = i; }}; term {name}; }};"
        );
        let error = parse_and_check("<scope>", &source)
            .err()
            .expect("scope error");
        assert!(
            error.contains(&format!("undefined variable '{name}'")),
            "{error}"
        );
    }
}
