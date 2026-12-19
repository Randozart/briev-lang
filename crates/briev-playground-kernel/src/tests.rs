// Copyright 2026 Randy Smits-Schreuder Goedheijt
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

use super::*;

fn request(source: &str, format: SourceFormat) -> RunRequest {
    RunRequest {
        source: source.as_bytes().to_vec(),
        format,
        limits: RunLimits::default(),
    }
}

fn run_source(source: &str) -> RunResult {
    run(&request(source, SourceFormat::Bv))
}

#[test]
fn bv_greeting_matches_compiler_output() {
    let result = run_source("println!(\"Hello World\");");
    assert_eq!(
        result.status,
        RunStatus::Completed,
        "{:?}",
        result.diagnostics
    );
    assert_eq!(result.stdout, "Hello World\n");
}

#[test]
fn formatted_greeting_matches_compiler_output() {
    let result = run(&request("println!(\"Hello World\")", SourceFormat::FBv));
    assert_eq!(
        result.status,
        RunStatus::Completed,
        "{:?}",
        result.diagnostics
    );
    assert_eq!(result.stdout, "Hello World\n");
}

#[test]
fn empty_println_emits_exactly_one_newline() {
    let result = run_source("println!();");
    assert_eq!(
        result.status,
        RunStatus::Completed,
        "{:?}",
        result.diagnostics
    );
    assert_eq!(result.stdout, "\n");
}

#[test]
fn multi_argument_format_and_defn_and_callable_txn_execute() {
    let source = r#"
        defn twice(x: Int) -> Int { x * 2 }
        txn bump(x: Int) [x < 3][x >= 3] -> Int {
            x = x + 1;
            term x;
        };
        node entry [beginprogram][true] {
            println!("{} {}", twice(21), bump(0));
            endprogram 0;
        };
    "#;
    let result = run_source(source);
    assert_eq!(
        result.status,
        RunStatus::Completed,
        "{:?}",
        result.diagnostics
    );
    assert_eq!(result.stdout, "42 3\n");
}

#[test]
fn formatted_source_rejects_semicolon_with_location() {
    let result = run(&request("println!(\"Hello World\");", SourceFormat::FBv));
    assert_eq!(result.status, RunStatus::CompileError);
    let diagnostic = result.diagnostics.first().expect("diagnostic");
    assert!(
        diagnostic.message.contains("semicolon"),
        "{}",
        diagnostic.message
    );
    assert_eq!(diagnostic.line, Some(1), "{}", diagnostic.message);
    assert_eq!(diagnostic.column, Some(24), "{}", diagnostic.message);
}

#[test]
fn bv_invalid_terminator_is_a_compile_error() {
    let result = run_source("println!(\"Hello World\")");
    assert_eq!(result.status, RunStatus::CompileError);
    let diagnostic = result.diagnostics.first().expect("diagnostic");
    assert!(
        diagnostic.message.contains("expected Semicolon"),
        "{}",
        diagnostic.message
    );
}

#[test]
fn imports_are_denied() {
    let result = run_source("import \"std/io.bv\";");
    assert_eq!(result.status, RunStatus::Denied);
    assert!(result.diagnostics[0].message.contains("imports"));
}

#[test]
fn foreign_bindings_are_denied() {
    let result = run_source("frgn strlen(s: String) -> Int from \"libc.so.6\";");
    assert_eq!(result.status, RunStatus::Denied);
    assert!(result.diagnostics[0].message.contains("foreign bindings"));
}

#[test]
fn stage_blocks_and_host_macros_are_denied() {
    let stage = run_source("$(Typed @ normal) { let x: Int = 42; };");
    assert_eq!(stage.status, RunStatus::Denied, "{:?}", stage.diagnostics);
    assert!(stage.diagnostics[0].message.contains("stage macros"));

    let host_macro = run_source("let x: String = get_env!(\"HOME\");");
    assert_eq!(
        host_macro.status,
        RunStatus::Denied,
        "{:?}",
        host_macro.diagnostics
    );
    assert!(host_macro.diagnostics[0].message.contains("get_env!"));
}

#[test]
fn raw_memory_intrinsics_are_denied() {
    let result = run_source("let p: Int = Load#(0);");
    assert_eq!(result.status, RunStatus::Denied, "{:?}", result.diagnostics);
    assert!(result.diagnostics[0].message.contains("Load#"));
}

#[test]
fn host_capabilities_are_denied_at_the_runtime_seam() {
    let fixtures = [
        "let x: Int = Argc#();",
        "let x: Int = Args#();",
        "let x: Int = Environ#();",
        "let x: String = EnvGet#(\"HOME\");",
        "let x: String = SysQuery#(\"os\");",
        "let x: Int = TimeNow#();",
        "let x: String = HttpFetch#(\"https://example.com\");",
        "let x: String = ShellCmd#(\"true\");",
        "let x: Int = Spawn#(\"true\");",
        "let x: Int = SysCall#(60, 0);",
        "let x: Int = SysConf#();",
        "let p: Ptr<Bit<8>> = DlOpen#(0, 0);",
        "let p: Ptr<Bit<8>> = DlSym#(0, 0);",
        "let x: Int = DlClose#(0);",
        "let p: Ptr<Bit<8>> = AddressOf#(\"uart\");",
    ];
    for fixture in fixtures {
        let result = run_source(fixture);
        assert_eq!(
            result.status,
            RunStatus::Denied,
            "fixture `{fixture}` was not denied: {:?}",
            result
        );
        assert!(
            result.diagnostics[0]
                .message
                .contains("disabled in the sandboxed kernel"),
            "fixture `{fixture}` produced wrong diagnostic: {}",
            result.diagnostics[0].message
        );
    }
}

#[test]
fn macro_budget_exhaustion_is_deterministic() {
    let mut req = request("println!(\"Hello\");", SourceFormat::Bv);
    req.limits.max_macro_steps = 2;
    let result = run(&req);
    assert_eq!(
        result.status,
        RunStatus::MacroBudgetExhausted,
        "{:?}",
        result
    );
    assert!(
        result.diagnostics[0]
            .message
            .contains("instruction budget exceeded")
    );
}

#[test]
fn fuel_exhaustion_is_deterministic() {
    let mut req = request(
        "foreach i in 0..1000000 { let x: Int = i; };",
        SourceFormat::Bv,
    );
    req.limits.fuel_steps = 50;
    let result = run(&req);
    assert_eq!(
        result.status,
        RunStatus::FuelExhausted,
        "{:?}",
        result.diagnostics
    );
    assert!(result.diagnostics[0].message.contains("fuel exhausted"));
}

#[test]
fn call_depth_exhaustion_is_deterministic() {
    let mut req = request(
        "defn down(n: Int) -> Int { down(n + 1) };\nprintln!(\"{}\", down(0));",
        SourceFormat::Bv,
    );
    req.limits.max_call_depth = 10;
    let result = run(&req);
    assert_eq!(
        result.status,
        RunStatus::CallDepthExhausted,
        "{:?}",
        result.diagnostics
    );
    assert!(result.diagnostics[0].message.contains("call depth limit"));
}

#[test]
fn output_cap_preserves_utf8_and_reports_truncation() {
    let mut req = request("println!(\"ééé\");", SourceFormat::Bv);
    req.limits.max_output_bytes = 3;
    let result = run(&req);
    assert_eq!(
        result.status,
        RunStatus::OutputTruncated,
        "{:?}",
        result.diagnostics
    );
    assert_eq!(result.stdout, "é");
    assert!(result.stdout.is_char_boundary(result.stdout.len()));
    assert!(
        result
            .diagnostics
            .iter()
            .any(|d| d.message.contains("output truncated"))
    );
}

#[test]
fn input_and_limit_validation_is_enforced() {
    let mut too_large = request("println!(\"Hello\");", SourceFormat::Bv);
    too_large.limits.max_input_bytes = 4;
    let result = run(&too_large);
    assert_eq!(result.status, RunStatus::InputTooLarge);

    let invalid_utf8 = RunRequest {
        source: vec![0xff],
        format: SourceFormat::Bv,
        limits: RunLimits::default(),
    };
    let result = run(&invalid_utf8);
    assert_eq!(result.status, RunStatus::InvalidInput);

    let mut zero_fuel = request("println!(\"x\");", SourceFormat::Bv);
    zero_fuel.limits.fuel_steps = 0;
    assert_eq!(run(&zero_fuel).status, RunStatus::InvalidInput);

    let mut excessive = RunLimits::default();
    excessive.max_output_bytes = MAX_OUTPUT_BYTES + 1;
    assert_eq!(
        run(&RunRequest {
            source: b"println!(\"x\");".to_vec(),
            format: SourceFormat::Bv,
            limits: excessive,
        })
        .status,
        RunStatus::InvalidInput
    );
}

#[test]
fn json_bridge_round_trips_request_and_result() {
    let request = br#"{"protocol":1,"source":"println!(\"Hi\");","format":"bv"}"#;
    let wire = run_json_request(request);
    let result: RunResult = serde_json::from_slice(&wire).expect("result json");
    assert_eq!(result.protocol, PROTOCOL_VERSION);
    assert_eq!(result.status, RunStatus::Completed);
    assert_eq!(result.stdout, "Hi\n");
}

#[test]
fn denied_capabilities_restore_the_native_host_after_the_run() {
    let denied = run_source("let x: Int = Argc#();");
    assert_eq!(denied.status, RunStatus::Denied);
    // A normal run after a denied one still succeeds: guards restored the
    // previous host/output/limits slots.
    let ok = run_source("println!(\"ok\");");
    assert_eq!(ok.status, RunStatus::Completed);
    assert_eq!(ok.stdout, "ok\n");
}

#[test]
fn print_without_newline_and_utf8_output_rejection() {
    let result = run_source("print!(\"a\"); print!(\"b\");");
    assert_eq!(
        result.status,
        RunStatus::Completed,
        "{:?}",
        result.diagnostics
    );
    assert_eq!(result.stdout, "ab");

    let invalid = run_source("print!(#b\"\\xff\");");
    assert_eq!(invalid.status, RunStatus::RuntimeError, "{:?}", invalid);
    assert!(
        invalid.diagnostics[0].message.contains("not valid UTF-8"),
        "{:?}",
        invalid.diagnostics
    );
}

#[test]
fn a_failed_run_does_not_poison_the_next_run() {
    let mut req = request("println!(\"unbounded\");", SourceFormat::Bv);
    req.limits.fuel_steps = 1;
    assert_eq!(run(&req).status, RunStatus::FuelExhausted);
    let ok = run_source("println!(\"recovered\");");
    assert_eq!(ok.status, RunStatus::Completed, "{:?}", ok.diagnostics);
    assert_eq!(ok.stdout, "recovered\n");
}

#[test]
fn json_bridge_rejects_bad_protocol_and_malformed_json() {
    let malformed: RunResult =
        serde_json::from_slice(&run_json_request(b"{not json")).expect("result json");
    assert_eq!(malformed.status, RunStatus::InvalidInput);
    let wrong = br#"{"protocol":999,"source":"println!(\"x\");","format":"bv"}"#;
    let result: RunResult = serde_json::from_slice(&run_json_request(wrong)).expect("result json");
    assert_eq!(result.status, RunStatus::InvalidInput);
}
