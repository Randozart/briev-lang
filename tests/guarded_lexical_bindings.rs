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
#[ignore = "open guarded binding identity defect: interpreter leaks the local after the guard"]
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
