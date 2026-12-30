//! CLI contract for the `.bad` Portability Ledger.
//!
//! SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_brievc");

fn run(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("cannot run {BIN} {args:?}: {e}"))
}

fn assert_ok(output: &Output, context: &str) -> String {
    assert!(
        output.status.success(),
        "{context} failed: stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn json_ledger_has_positive_floors_and_required_contract_fields() {
    let stdout = assert_ok(
        &run(&["bad", "--portability", "--format", "json"]),
        "json ledger",
    );
    let value: serde_json::Value = serde_json::from_str(&stdout).expect("valid ledger JSON");
    assert_eq!(value["schema"], "bad-portability-ledger/v1");
    assert_eq!(value["strict_default"], true);
    assert!(value["external_optimizer"].is_null());

    let ops = value["ops"].as_array().expect("ops array");
    let targets = value["targets"].as_array().expect("targets array");
    let registers = value["registers"].as_array().expect("registers array");
    assert!(ops.len() >= 90, "expected full core ISA, got {}", ops.len());
    assert_eq!(targets.len(), 5);
    assert!(registers.len() >= 70, "register rows: {}", registers.len());

    let names: Vec<&str> = ops.iter().filter_map(|op| op["op"].as_str()).collect();
    for required in ["mov", "mul", "div", "mod", "shl", "sextb", "sexth", "arg"] {
        assert!(names.contains(&required), "missing op {required}");
    }
    assert!(ops.iter().any(|op| {
        op["lowerings"].as_array().is_some_and(|ls| {
            ls.iter()
                .any(|l| l["materializes_immediate"].as_bool() == Some(true))
        })
    }));
    assert!(
        value["declared_rewrites"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["op"] == "mul" && n["note"].as_str().unwrap().contains("power-of-two"))
    );
    assert!(
        value["caveats"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["op"] == "div" && n["note"].as_str().unwrap().contains("div.u64"))
    );

    let x86 = targets
        .iter()
        .find(|t| t["family"] == "x86_64")
        .expect("x86_64 target row");
    assert_eq!(x86["word_bits"], 64);
    assert_eq!(x86["scratch_int"], "r9");
    assert_eq!(x86["scratch_int2"], "r8");

    let r0 = registers
        .iter()
        .find(|r| r["register"] == "r0")
        .expect("r0 register row");
    assert!(
        r0["bindings"].as_array().unwrap().iter().any(|b| {
            b["target"] == "x86_64" && b["token"] == "%rax" && b["property"] == "caller"
        })
    );
}

#[test]
fn target_filter_narrows_lowerings_and_register_bindings() {
    let full: serde_json::Value = serde_json::from_str(&assert_ok(
        &run(&["bad", "--portability", "--format", "json"]),
        "full",
    ))
    .unwrap();
    let filtered: serde_json::Value = serde_json::from_str(&assert_ok(
        &run(&[
            "bad",
            "--portability",
            "--format",
            "json",
            "--target",
            "x86_64-unknown-linux-gnu",
        ]),
        "filtered",
    ))
    .unwrap();

    let targets = filtered["targets"].as_array().unwrap();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0]["family"], "x86_64");
    assert_eq!(
        filtered["ops"].as_array().unwrap().len(),
        full["ops"].as_array().unwrap().len()
    );
    for op in filtered["ops"].as_array().unwrap() {
        for lowering in op["lowerings"].as_array().unwrap() {
            assert_eq!(lowering["target"], "x86_64");
        }
    }
    for row in filtered["registers"].as_array().unwrap() {
        for binding in row["bindings"].as_array().unwrap() {
            assert_eq!(binding["target"], "x86_64");
        }
    }
    assert!(
        filtered["registers"].as_array().unwrap().len()
            < full["registers"].as_array().unwrap().len()
    );
}

#[test]
fn markdown_ledger_contains_policy_registers_lowerings_and_gaps() {
    let stdout = assert_ok(&run(&["bad", "--portability"]), "markdown ledger");
    for needle in [
        "# .bad Portability Ledger",
        "## Strict default selection policy",
        "## Portable register bindings",
        "## Addressing and allocation",
        "## Core operation semantics",
        "## Per-target lowerings",
        "## Availability gaps",
        "## Declared canonicalisation intent (inactive)",
        "## Target caveats and discrepancies",
        "`r0.w8`",
        "`f2`",
        "`sp`",
        "positive power-of-two",
        "div.u64",
        "register form after materialization",
    ] {
        assert!(stdout.contains(needle), "markdown missing {needle}");
    }
    assert!(!stdout.trim_start().starts_with('{'));
}

#[test]
fn unknown_format_and_target_fail_loudly() {
    let bad_format = run(&["bad", "--portability", "--format", "yaml"]);
    assert!(!bad_format.status.success());
    let stderr = String::from_utf8_lossy(&bad_format.stderr);
    assert!(stderr.contains("unknown format `yaml`"), "{stderr}");
    assert!(stderr.contains("use `markdown` or `json`"), "{stderr}");

    let bad_target = run(&["bad", "--portability", "--target", "mips64"]);
    assert!(!bad_target.status.success());
    let stderr = String::from_utf8_lossy(&bad_target.stderr);
    assert!(stderr.contains("unknown target `mips64`"), "{stderr}");
    assert!(stderr.contains("known target families"), "{stderr}");

    let stray_input = run(&["bad", "--portability", "probe.bad"]);
    assert!(!stray_input.status.success());
    let stderr = String::from_utf8_lossy(&stray_input.stderr);
    assert!(
        stderr.contains("unexpected argument `probe.bad`"),
        "{stderr}"
    );
}

#[test]
fn plain_bad_compile_still_emits_strict_assembly_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let source_path = dir.path().join("probe.bad");
    let source =
        "section .text\nglobal _start\n_start:\n    mov r0, 6\n    add r0, r0, r0\n    ret\n";
    std::fs::write(&source_path, source).unwrap();

    let out = run(&[
        "bad",
        source_path.to_str().unwrap(),
        "--target",
        "x86_64-unknown-linux-gnu",
        "--emit-asm",
    ]);
    let _ = assert_ok(&out, "plain bad compile");

    let emitted_path = dir.path().join("probe.s");
    let emitted = std::fs::read_to_string(&emitted_path).expect("emit-asm wrote probe.s");
    let expected = briev_compiler::backend::bad::generate(source, "x86_64-unknown-linux-gnu")
        .expect("library lowering");
    assert_eq!(emitted, expected, "plain .bad strict lowering drifted");
    assert!(emitted.contains("movq $6, %rax"));
    assert!(emitted.contains("leaq (%rax, %rax), %rax"));
}

fn scratch_probe(op: &str, target: &str, options: &[&str]) -> Result<String, String> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("probe.bad");
    std::fs::write(&path, format!("f:\n    {op}\n    ret\n")).unwrap();
    let mut args = vec![
        "bad",
        path.to_str().unwrap(),
        "--target",
        target,
        "--emit-asm",
    ];
    args.extend_from_slice(options);
    let output = run(&args);
    let asm = path.with_extension("s");
    if output.status.success() {
        return Ok(std::fs::read_to_string(asm).unwrap());
    }
    assert!(!asm.exists());
    Err(String::from_utf8_lossy(&output.stderr).into_owned())
}

#[test]
fn scratch_policy_controls_hidden_and_explicit_temporaries() {
    let none = &["--scratch=none"];
    for (target, op) in [
        ("riscv64", "mul r0, r1, 5"),
        ("riscv64", "fmov f0, 1.5"),
        ("aarch64", "mod r0, r0, r1"),
        ("thumbv7m", "mod r0, r1, r0"),
        ("x86_64", "shl r1, r2, r0"),
    ] {
        let err = scratch_probe(op, target, none).unwrap_err();
        assert!(err.contains("no free materialization"), "{err}");
    }
    let asm = scratch_probe("mod r0, r1, r2", "aarch64", none).unwrap();
    assert!(asm.contains("sdiv x0, x1, x2"));
    let asm = scratch_probe("writecr 768, r9", "riscv64", none).unwrap();
    assert!(asm.contains("csrw 768, t1") && !asm.contains("li "));
    let flags = &[
        "--scratch=reserved",
        "--reserve=r11",
        "--warn-unused-values",
    ];
    let asm = scratch_probe("fmov f0, 1.5", "riscv64", flags).unwrap();
    assert!(asm.contains("lla t3,"));
    let err = scratch_probe("mod r0, r0, 5", "aarch64", flags).unwrap_err();
    assert!(err.contains("need 2"), "{err}");
}

#[test]
fn invalid_scratch_options_fail_before_emission() {
    for flags in [
        vec!["--scratch=reserved"],
        vec!["--scratch=reserved", "--reserve=r11,r11"],
        vec!["--scratch=reserved", "--reserve=r0"],
        vec!["--scratch=none", "--reserve=r10"],
        vec!["--scratch=unknown"],
        vec!["--scratch=none", "--scratch=auto"],
    ] {
        let err = scratch_probe("nop", "aarch64", &flags).unwrap_err();
        assert!(
            err.contains("scratch") || err.contains("--reserve"),
            "{err}"
        );
    }
}

fn report(source: &str, target: &str) -> serde_json::Value {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("choice.bad");
    std::fs::write(&file, source).unwrap();
    let args = [
        "bad",
        "--portability",
        "--calls",
        file.to_str().unwrap(),
        "--target",
        target,
        "--format=json",
    ];
    let json = assert_ok(&run(&args), "call report");
    assert_eq!(json, assert_ok(&run(&args), "repeat"));
    assert!(!file.with_extension("s").exists());
    serde_json::from_str(&json).unwrap()
}

#[test]
fn shared_body_selection_matches_emitted_boundaries() {
    let source = include_str!("../examples/bad/call-choice.bad");
    for (target, selected) in [
        ("x86_64", "CALL"),
        ("aarch64", "CALL"),
        ("riscv64", "INLINE"),
    ] {
        let ledger = report(source, target);
        assert_eq!(ledger["schema"], "bad-call-ledger/v1");
        let group = &ledger["trials"][0];
        assert_eq!(group["offsets"].as_array().unwrap().len(), 3);
        assert_eq!(group["accepted"], selected == "CALL");
        let sites = ledger["sites"].as_array().unwrap();
        assert_eq!(sites.len(), 3);
        assert!(
            sites
                .iter()
                .all(|s| s["selected"] == selected && s["request"] == "auto")
        );
        let asm = briev_compiler::backend::bad::generate(source, target).unwrap();
        let calls = if selected == "CALL" { 3 } else { 0 };
        assert_eq!(ledger["cost"]["calls"], calls);
        assert_eq!(asm.matches(" __bad_fn_weigh").count(), calls);
    }
}

#[test]
fn explicit_sites_keep_their_own_offsets_and_boundaries() {
    let source =
        "defn f(x) {\r\nRET x\r\n}\r\n  MOV a,CALL f(1);  MOV b,INLINE f(a)\r\nendprogram f(b)";
    let ledger = report(source, "x86_64");
    let sites = &ledger["sites"];
    assert_eq!(sites[0]["offset"], source.find("MOV a").unwrap());
    assert_eq!(sites[1]["offset"], source.find("MOV b").unwrap());
    assert_eq!(sites[1]["line"], 4);
    assert_eq!(sites[0]["selected"], "CALL");
    assert_eq!(sites[1]["selected"], "INLINE");
    assert_eq!(sites[2]["selected"], "INLINE");
    assert_eq!(ledger["trials"].as_array().unwrap().len(), 1);
    let md =
        briev_compiler::backend::bad::call_selection::ledger(source, "x86_64", "markdown").unwrap();
    assert!(md.contains("explicit boundary") && md.contains("tried CALL"));
}

#[test]
fn illegal_alternative_and_trial_limit_leave_inline_sites_intact() {
    let source = "defn f(a,b,c,d,e,f,g) {\nRET a\n}\nendprogram f(1,2,3,4,5,6,7)";
    let ledger = report(source, "x86_64");
    assert!(ledger["trials"][0]["candidate"].is_null());
    assert!(
        ledger["trials"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("register arguments")
    );
    assert_eq!(ledger["sites"][0]["selected"], "INLINE");
    let mut calls = String::new();
    let mut defs = String::new();
    for i in 0..33 {
        defs.push_str(&format!("defn f{i}(x) {{\nRET x\n}}\n"));
        calls.push_str(&format!("MOV a,f{i}(1)\n"));
    }
    let ledger = report(&format!("{defs}{calls}endprogram a"), "x86_64");
    assert_eq!(ledger["trials"].as_array().unwrap().len(), 32);
    assert_eq!(
        ledger["sites"][32]["reason"],
        "trial limit, retained inline baseline"
    );
}
