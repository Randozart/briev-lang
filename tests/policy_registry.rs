//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
use briev_compiler::ast::TopLevel;
use briev_compiler::lexer;
use briev_compiler::parser::Parser;
use briev_compiler::policy::PolicyRegistry;
use briev_compiler::type_universe::TypeUniverse;

const GOOD: &str = "defn pos(x: Int) -> Int [x > 0] { term x; };\n\
defn f() -> Int { let n: Int = 7; check n > 0; term pos(n); };";

const BAD: &str = "defn pos(x: Int) -> Int [x > 0] { term x; };\n\
defn f(y: Int) -> Int { term pos(y); };";

fn items(src: &str) -> Vec<TopLevel> {
    let tokens = lexer::tokenize(src).unwrap();
    Parser::new(tokens, src).parse_program().unwrap()
}

fn check_ok(reg: &PolicyRegistry, src: &str, names: &[&str]) -> bool {
    let mut items = items(src);
    let universe = TypeUniverse::new();
    reg.check_program(&mut items, &universe, names).is_ok()
}

const REGISTRY: &str = "as Setting { > strict; verification; contract_gate; deny; };
as Policy { strict: declaration; accumulate; };";

#[test]
fn scoped_gate_checks_calls_and_assertions_without_leaking() {
    use briev_compiler::config_tuning::{
        ContractGatePolicy, contract_gate_policy, install_thread_local_contract_gate_policy,
    };
    install_thread_local_contract_gate_policy(Some(ContractGatePolicy::Allow));
    let registry = PolicyRegistry::parse(REGISTRY).unwrap();
    assert!(check_ok(&registry, GOOD, &["strict"]));
    assert!(!check_ok(&registry, BAD, &["strict"]));
    assert!(!check_ok(
        &registry,
        "defn f(y: Int) -> Int { check y > 0; term y; };",
        &["strict"]
    ));
    assert_eq!(contract_gate_policy(), ContractGatePolicy::Allow);
    assert!(check_ok(&registry, BAD, &[]));
    install_thread_local_contract_gate_policy(Some(ContractGatePolicy::Deny));
    assert!(!check_ok(&registry, BAD, &[]));
    install_thread_local_contract_gate_policy(None);
}

#[test]
fn defaults_follow_project_names_and_reject_misspellings() {
    for name in ["requireChecks", "require_checks"] {
        let dbv = format!(
            "as Default {{ > {name}; }}; {}",
            REGISTRY.replace("strict", name)
        );
        let registry = PolicyRegistry::parse(&dbv).unwrap();
        assert!(check_ok(&registry, GOOD, &[name, name]));
        assert!(!check_ok(&registry, BAD, &[]));
        assert!(!check_ok(&registry, GOOD, &["strict"]));
        assert!(!check_ok(&registry, GOOD, &[&name.to_uppercase()]));
    }
}

#[test]
fn reject_unsupported_or_ambiguous_registrations() {
    for invalid in [
        REGISTRY.replace("deny", "allow"),
        REGISTRY.replace("contract_gate", "vectorise"),
        REGISTRY.replace("strict", "Strict"),
        REGISTRY.replace("accumulate", "local"),
        REGISTRY.replace("Setting", "Settings"),
        REGISTRY.replace("strict:", "other:"),
        format!("{REGISTRY}{REGISTRY}"),
        format!("{REGISTRY} as Default {{ > unknown; }};"),
        "as Policy { empty: declaration; accumulate; };".into(),
    ] {
        assert!(PolicyRegistry::parse(&invalid).is_err(), "{invalid}");
    }
}

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("policies.dbv"), REGISTRY).unwrap();
    dir
}

fn compile(dir: &tempfile::TempDir, source: &str) -> Result<(), String> {
    use briev_compiler::config_tuning::{
        ContractGatePolicy, install_thread_local_contract_gate_policy,
    };
    use briev_compiler::pipeline::{BuildOptions, compile_to_typed_checked};
    let path = dir.path().join("root.bv");
    std::fs::write(&path, source).unwrap();
    let opts = BuildOptions {
        file_path: path.display().to_string(),
        config_dir: Some(dir.path().display().to_string()),
        no_stdlib: true,
        ..Default::default()
    };
    install_thread_local_contract_gate_policy(Some(ContractGatePolicy::Allow));
    let result = compile_to_typed_checked(&opts.file_path, source, &opts).map(|_| ());
    install_thread_local_contract_gate_policy(None);
    result
}

const UNPROVEN: &str = "defn bad(x: Int) -> Int { check x > 0; term x; };";
#[test]
fn scoped_source_policies_reach_real_checker() {
    let dir = project();
    let good = "defn good() -> Int { check 1 > 0; term 1; };";
    compile(&dir, &format!("{UNPROVEN}\n#strict() #strict {good}")).unwrap();
    compile(&dir, &format!("#strict {good}\n{UNPROVEN}")).unwrap();
    for prefix in ["#!strict", "#strict", "#strict export"] {
        let error = compile(&dir, &format!("{prefix}\n{UNPROVEN}")).unwrap_err();
        assert!(error.contains("cannot be proven"), "{prefix}: {error}");
    }
    compile(&dir, UNPROVEN).unwrap();
    std::fs::write(
        dir.path().join("policies.dbv"),
        format!("{REGISTRY} as Default {{ > strict; }};"),
    )
    .unwrap();
    assert!(
        compile(&dir, UNPROVEN)
            .unwrap_err()
            .contains("cannot be proven")
    );
}

#[test]
fn import_defaults_flow_down_but_never_up_or_sideways() {
    let dir = project();
    let write = |name: &str, src: &str| std::fs::write(dir.path().join(name), src).unwrap();
    write("leaf.bv", UNPROVEN);
    write("middle.bv", "import \"./leaf.bv\";");
    write("strict.bv", "#!strict\nimport \"./middle.bv\";");
    write("other.bv", "import \"./middle\";");
    let plain = "import \"./other.bv\";";
    compile(&dir, plain).unwrap();
    let strict = "import \"./strict.bv\";";
    for src in [
        format!("#!strict\n{plain}"),
        format!("{strict}\n{plain}"),
        format!("{plain}\n{strict}"),
    ] {
        let error = compile(&dir, &src).unwrap_err();
        assert!(error.contains("cannot be proven"), "{src}: {error}");
    }
    write("strict.bv", "#!strict\ndefn accepted() -> Int { term 7; };");
    compile(
        &dir,
        &format!("{strict}\n{plain}\ndefn parent(y: Int) -> Int {{check y > 0; term y;}};"),
    )
    .unwrap();
}

#[test]
fn invalid_policy_placement_and_registry_edits_fail_closed() {
    let dir = project();
    for src in [
        "#strict",
        "#!strict;",
        "#strict; defn f() {};",
        "#strict let x: Int = 1;",
        "#strict(2) defn f() {};",
        "defn f() {}; #!strict",
        "#strict #!strict defn f() {};",
        "#! strict defn f() {};",
        "#pragma defn f() {};",
    ] {
        assert!(compile(&dir, src).is_err(), "{src}");
    }
    let source = "#strict defn ok() -> Int {term 1;};";
    compile(&dir, source).unwrap();
    std::fs::write(
        dir.path().join("policies.dbv"),
        REGISTRY.replace("strict", "audit"),
    )
    .unwrap();
    assert!(
        compile(&dir, source)
            .unwrap_err()
            .contains("Unknown policy")
    );
    compile(&dir, &source.replace("strict", "audit")).unwrap();
}

#[test]
fn format_policy_headers_and_exported_callables() {
    use briev_compiler::formatter::format_source;
    let src = "#!audit\n// retained\n#strict() #audit export defn f(x:Int)->Int{term x;};";
    let formatted = format_source(src).unwrap();
    assert!(formatted.starts_with("#!audit\n"), "{formatted}");
    assert!(formatted.contains("// retained"), "{formatted}");
    assert!(
        formatted.contains("#strict\n#audit\nexport defn"),
        "{formatted}"
    );
    assert_eq!(format_source(&formatted).unwrap(), formatted);
}

#[test]
fn source_policies_leave_no_runtime_modifiers() {
    use briev_compiler::pipeline::{BuildOptions, compile_to_typed_checked};
    let dir = project();
    let path = dir.path().join("test.bv");
    let opts = BuildOptions {
        file_path: path.display().to_string(),
        config_dir: Some(dir.path().display().to_string()),
        no_stdlib: true,
        ..Default::default()
    };
    for source in [
        "defn example() -> Int {term 7;};",
        "txn sample(x: Int) -> Int [x > 0][term > 0] {term x;};",
        "node start [beginprogram][true] { endprogram 0; };",
    ] {
        let checked =
            compile_to_typed_checked(&opts.file_path, &format!("#strict {source}"), &opts).unwrap();
        let plain =
            compile_to_typed_checked(&opts.file_path, &format!("        {source}"), &opts).unwrap();
        assert_eq!(checked.hir(), plain.hir(), "{source}");
    }
}

#[test]
fn cli_uses_the_same_registry_for_check_build_and_formatting() {
    let dir = project();
    let path = dir.path().join("entry.bv");
    let run = |command: &str, options: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_brievc"))
            .env("BRIEV_CONFIG_DIR", dir.path())
            .arg(command)
            .arg(&path)
            .args(options)
            .output()
            .unwrap()
    };
    let source = "#!strict\n#strict\ndefn double(x: Int) -> Int { term x * 2; };\nnode start [beginprogram][true] { endprogram double(2); };";
    std::fs::write(&path, source).unwrap();
    let out = dir.path().join("out");
    let build = ["--llvm", "--out", out.to_str().unwrap()];
    for result in [run("check", &[]), run("build", &build)] {
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    assert!(std::fs::metadata(out.join("entry.ll")).unwrap().len() > 0);
    let fmt = run("fmt", &["--stdout"]);
    assert!(fmt.status.success());
    assert!(
        String::from_utf8(fmt.stdout)
            .unwrap()
            .contains("#strict\ndefn double")
    );
    std::fs::write(
        dir.path().join("policies.dbv"),
        REGISTRY.replace("strict", "audit"),
    )
    .unwrap();
    for result in [run("check", &[]), run("build", &build)] {
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("Unknown policy"));
    }
}

#[test]
fn cell_contract_policy_scopes_member_checks() {
    let dir = project();
    let cell =
        format!("cell Meter(period: Int) -> reading: Event<Int> {{ total: Int; {UNPROVEN} }};");
    compile(&dir, &cell).unwrap();
    let strict = format!("#strict {cell}");
    let error = compile(&dir, &strict).unwrap_err();
    assert!(error.contains("cannot be proven"), "{error}");
    let good = strict.replace("check x > 0", "check 1 > 0");
    compile(&dir, &format!("{good}\n{UNPROVEN}")).unwrap();
    let formatted = briev_compiler::formatter::format_source(&good).unwrap();
    assert!(formatted.contains("#strict\ncell Meter"), "{formatted}");
    compile(&dir, &formatted).unwrap();
    assert!(
        compile(
            &dir,
            "#strict cell Empty(period: Int) -> reading: Event<Int> { total: Int; };"
        )
        .is_err()
    );
}

#[test]
fn cell_format_preserves_ports_pins_and_requirements() {
    use briev_compiler::formatter::format_source;
    let src = r#"#strict cell Meter<T: Int>(period: T) -> reading: Event<Int> {
        reference "U"; pin data[3] = 4: Io unit A;
        total: Int; trg changed @ total;
        defn add(x: Int) -> Int { check x > 0; term x; };
        txn tick(x: Int) -> Int { term x; };
    };
    extern DevicePort(a: Int) -> b: Int from "device.sv";"#;
    let text = format_source(src).unwrap();
    for piece in [
        "#strict\ncell Meter<T: Int>(period: T) -> reading: Event<Int>",
        "reference \"U\";",
        "pin data[3] = 4: Io unit A;",
        "trg changed @ total;",
        "check x > 0;",
        "txn tick",
        "from \"device.sv\";",
    ] {
        assert!(text.contains(piece), "{piece} missing in {text}");
    }
    assert_eq!(format_source(&text).unwrap(), text);
}

#[test]
fn object_policy_checks_members_and_tracks_import_edits() {
    let dir = project();
    let source = format!("obj Gauge {{ reading: Int; {UNPROVEN} }};");
    compile(&dir, &source).unwrap();
    let strict = format!("#strict {source}");
    let err = compile(&dir, &strict).unwrap_err();
    assert!(err.contains("cannot be proven"), "{err}");
    let good = strict.replace("check x > 0", "check 1 > 0");
    let formatted = briev_compiler::formatter::format_source(&good).unwrap();
    assert!(formatted.contains("#strict\nobj Gauge"), "{formatted}");
    compile(&dir, &format!("{formatted}\n{UNPROVEN}")).unwrap();
    assert!(compile(&dir, "#strict obj Empty { reading: Int; };").is_err());
    let root = "import \"./gauge.bv\";";
    for (text, reject) in [(&source, false), (&strict, true), (&source, false)] {
        std::fs::write(dir.path().join("gauge.bv"), text).unwrap();
        let result = compile(&dir, root);
        assert_eq!(result.is_err(), reject, "{result:?}");
    }
}

#[test]
fn object_policy_preserves_bindings_and_generic_headers() {
    let source = "#strict obj Box<T: Int>(input: T) -> output: T { value: T; defn get() -> T {term value;}; };";
    let formatted = briev_compiler::formatter::format_source(source).unwrap();
    assert!(
        formatted.contains("obj Box<T: Int>(input: T) -> output: T"),
        "{formatted}"
    );
    assert_eq!(
        briev_compiler::formatter::format_source(&formatted).unwrap(),
        formatted
    );
    let complex = "#strict obj Box { value: Int; op CopyFrom: peek(#Rh); defn peek() -> Int {term value;}; };";
    let retained = briev_compiler::formatter::format_source(complex).unwrap();
    assert!(retained.contains("op CopyFrom: peek(#Rh);") && retained.contains("defn peek"));
}
