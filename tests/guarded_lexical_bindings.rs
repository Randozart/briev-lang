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
        Print#(value);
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
        Print#(value);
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
#[ignore = "open guarded binding identity defect: checker leaks branch-local declarations"]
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
#[ignore = "open guarded binding identity defect: a shadowed local changes the type and storage of its outer binding"]
fn checker_accepts_a_different_type_for_the_guarded_shadow() {
    let result = parse_and_check("<scope>", WRITE_BEFORE_SHADOW);
    assert!(result.is_ok(), "valid typed shadow: {:?}", result.err());
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
#[ignore = "open guarded binding identity defect: native LLVM emission fails dominance verification"]
fn native_guard_branches_preserve_lexical_binding_identity() {
    assert_native_branches(SHADOW, "shadow", "-1\n", "0\n1\n");
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
#[test]
#[ignore = "open guarded binding identity defect: a shadow must have independent storage"]
fn native_guarded_assignment_before_a_shadow_updates_the_outer_binding() {
    assert_native_branches(
        WRITE_BEFORE_SHADOW,
        "write_before_shadow",
        "-1\n",
        "true\n5\n",
    );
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
             Print#({callable}(n));\n endprogram 0;\n}};"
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
