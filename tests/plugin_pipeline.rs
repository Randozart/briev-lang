// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! 2026-11-10: plugin pipeline intent.
//! Portable plugins edit through Typed and observe later milestones.

use std::path::Path;
use std::process::Command;

fn compile(src: &str) -> (bool, String, String) {
    let dir = tempfile::tempdir().unwrap();
    compile_in(dir.path(), src, &[])
}

fn compile_in(dir: &Path, src: &str, flags: &[&str]) -> (bool, String, String) {
    let path = dir.join("plugin_e2e.bv");
    std::fs::write(&path, src).unwrap();
    let out = dir.join("out");
    let result = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args(["build"])
        .arg(&path)
        .args(["--llvm", "--out"])
        .arg(&out)
        .args(flags)
        .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("spawn brievc");
    let stdout = String::from_utf8_lossy(&result.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&result.stderr).into_owned();
    let ll = std::fs::read_to_string(out.join("plugin_e2e.ll")).unwrap_or_default();
    (result.status.success(), format!("{stdout}\n{stderr}"), ll)
}

fn assert_frontends(source: &str, success: bool, messages: &[&str]) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("typed_boundary.bv");
    std::fs::write(&path, source).unwrap();
    for frontend in ["build", "check", "test"] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_brievc"));
        command.arg(frontend).arg(&path);
        match frontend {
            "build" => {
                command.args(["--llvm", "--out"]).arg(dir.path());
            }
            "test" => {
                command.arg("--out").arg(dir.path().join("test"));
            }
            _ => {}
        }
        let output = command
            .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()
            .expect("spawn brievc");
        let log = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
        assert_eq!(output.status.success(), success, "{frontend}: {log}");
        for message in messages {
            assert!(
                log.contains(message),
                "{frontend}: missing {message:?}\n{log}"
            );
        }
    }
    assert_eq!(dir.path().join("typed_boundary.ll").exists(), success);
}

#[test]
fn typed_deletion_of_referenced_defn_is_rejected_by_all_frontends() {
    assert_frontends(
        r#"
$(Typed) { Named$("helper").Delete$(); };
defn helper(n: Int) -> Int { term n + 1; }
defn invoke(n: Int) -> Int { term helper(n); }
node start [beginprogram][true] { endprogram invoke(1); }
test frontends { expect invoke(1) == 2; }
"#,
        false,
        &[
            "after Typed plugin edits",
            "call to 'helper' in 'invoke'",
            "is not defined",
        ],
    );
}

#[test]
fn lifecycle_monitors_are_visible_during_legal_typed_edits() {
    assert_frontends(
        r#"
$(Parsed) { Named$("invalid").Delete$(); };
$(Typed) {
    when Named$("__briev_lifecycle_0").Count$() == 1 {
        Named$("unused").Delete$();
        EmitInfo$("typed-saw-monitor");
    };
};
defn invalid() -> Int { term undefined_name; }
defn unused() -> Int { term 42; }
let done: Bool = false;
hold done { endprogram; }
node update [!done][done] { done = true; }
test frontends { expect true; }
"#,
        true,
        &["typed-saw-monitor"],
    );
}

#[test]
fn typed_edit_invalidates_a_previous_guard_proof() {
    let source = r#"
$(Typed) {
    Named$("LIMIT").ReplaceWith$(Quote$("const LIMIT: Int = 0;"));
};
const LIMIT: Int = 1;
defn checked() -> Int {
    when !(LIMIT == 1) { trap; };
    term 42;
}
node start [beginprogram][true] { endprogram checked(); }
"#;
    let (ok, log, ir) = compile(source);
    assert!(ok, "build failed:\n{log}");
    let body = ir
        .split_once("define i64 @checked(")
        .and_then(|(_, rest)| rest.split_once("\n}"))
        .map(|(body, _)| body)
        .expect("checked function has an emitted body");
    assert!(body.contains("call void @llvm.trap()"), "{body}");
}

#[test]
fn typed_hold_conflicts_follow_the_edited_writers() {
    let source = r#"
$(Typed) {
    Named$("clear").ReplaceWith$(Quote$("defn clear() { WRITE }"));
};
let doorOpen: Bool = false;
let indicator: Bool = false;
hold doorOpen { indicator = true; }
defn clear() {}
node start [beginprogram][true] {
    doorOpen = true;
    clear();
    endprogram 0;
}
test law { expect true; }
"#;
    assert_frontends(
        &source.replace("WRITE", "indicator = false;"),
        false,
        &[
            "after Typed plugin edits",
            "indicator = true",
            "while its guard holds",
        ],
    );
    assert_frontends(
        &source.replace("WRITE", "when !doorOpen { indicator = false; }"),
        true,
        &[],
    );
}

#[test]
fn typed_inserted_writer_gets_its_hold_update() {
    let source = r#"
$(Typed) {
    Insert$(Named$("anchor").Before$(), Quote$("defn open_door() -> Bool { doorOpen = true; term indicator; }"));
    Named$("anchor").ReplaceWith$(Quote$("defn anchor() -> Bool { term open_door(); }"));
};
let doorOpen: Bool = false;
let indicator: Bool = false;
hold doorOpen { indicator = true; }
defn anchor() -> Bool { term false; }
node start [beginprogram][true] {
    let isOn = anchor();
    when isOn { endprogram 0; }
    endprogram 1;
}
test law { expect anchor(); }
"#;
    assert_frontends(source, true, &[]);
}

#[test]
fn typed_hold_initial_check_can_prove_the_entry_goal() {
    assert_frontends(
        r#"
$(Typed) {
    when TypeInfo$(Named$("value"), "output_type") == "Int" {
        EmitInfo$("typed-inferred-output");
    };
};
let doorOpen: Bool = false;
let indicator: Bool = false;
hold doorOpen { indicator = true; }
defn value() { term 42; }
node start [beginprogram][indicator == true] {
    doorOpen = true;
    endprogram 0;
}
test law { expect value() == 42; }
"#,
        true,
        &["typed-inferred-output"],
    );
}

#[test]
fn resolved_plugin_calls_are_specialized_by_all_frontends() {
    assert_frontends(
        r#"
$(Resolved) {
    Named$("value").ReplaceWith$(Quote$("defn value() -> Int { term sum(4, 5); }"));
};
defn sum(...args: Int[<=8]) -> Int {
    let total: Int = 0;
    foreach (arg in args) { total = total + arg; }
    term total;
}
defn value() -> Int { term 0; }
node start [beginprogram][true] {
    when value() == 9 { endprogram 0; }
    endprogram 1;
}
test resolved_call { expect value() == 9; }
"#,
        true,
        &[],
    );
}

#[test]
fn module_config_is_enforced_by_all_frontends() {
    assert_frontends(
        r#"
###
warn: deny;
###
irr node n [i < 1][i == 1] { i = i + 1; term; };
"#,
        false,
        &["`irr` is denied by this module's ### config"],
    );
}

#[test]
fn typed_ast_edit_reaches_the_final_checked_hir() {
    let source = r#"
$(Typed) {
    Named$("value").ReplaceWith$(Quote$("defn value() -> Int { term 41; }"));
};
defn value() -> Int { term 0; }
node start [beginprogram][true] {
    when value() == 41 { endprogram 0; }
    endprogram 1;
}
"#;
    let (ok, log, ir) = compile(source);
    assert!(ok, "build failed:\n{log}");
    let body = ir
        .split_once("define i64 @value(")
        .and_then(|(_, rest)| rest.split_once("\n}"))
        .map(|(body, _)| body)
        .expect("typed value() has an emitted body");
    assert!(
        body.contains("add i64 0, 41") || body.contains("ret i64 41"),
        "typed edit is missing from the emitted body:\n{body}"
    );
}

#[test]
fn editable_stages_reject_invalid_references() {
    for stage in ["Parsed", "Resolved", "Typed"] {
        let source = format!(
            r#"
$({stage}) {{
    Named$("value").ReplaceWith$(Quote$("defn value() -> Int {{ term missing; }}"));
}};
defn value() -> Int {{ term 0; }}
node start [beginprogram][true] {{
    when value() == 0 {{ endprogram 0; }}
    endprogram 1;
}}
"#
        );
        let (ok, log, _) = compile(&source);
        assert!(!ok, "{stage} accepted an invalid edit:\n{log}");
        assert!(
            log.contains("undefined variable 'missing'"),
            "{stage} did not report the edited reference:\n{log}"
        );
    }
}

#[test]
fn typed_edit_cannot_bypass_software_hold() {
    let source = r#"
$(Typed) {
    Named$("clear").ReplaceWith$(Quote$("defn clear() { indicator = false; }"));
};
let doorOpen: Bool = false;
let indicator: Bool = false;
hold doorOpen { indicator = true; }
defn clear() {}
node start [beginprogram][true] {
    doorOpen = true;
    clear();
    endprogram 0;
}
"#;
    let (ok, log, _) = compile(source);
    assert!(!ok, "Typed edit bypassed a software hold:\n{log}");
    assert!(log.contains("while its guard holds"), "{log}");
}

#[test]
fn typed_edit_rechecks_body_contracts() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
$(Typed) {
    Named$("value").ReplaceWith$(Quote$("defn value() [true][term == 42] -> Int { term 41; }"));
};
defn value() [true][term == 42] -> Int { term 42; }
node start [beginprogram][true] {
    when value() == 42 { endprogram 0; }
    endprogram 1;
}
"#;
    let (ok, log, _) = compile_in(dir.path(), source, &["--verify-bodies"]);
    assert!(!ok, "Typed edit bypassed body verification:\n{log}");
    assert!(log.contains("contradicts the contract"), "{log}");
}

#[test]
fn typed_edit_recomputes_thread_plan() {
    let dir = tempfile::tempdir().unwrap();
    let source = r#"
let shared: Int = 0;
let left: Int = 0;
let right: Int = 0;
$(Typed) {
    Named$("a").ReplaceWith$(Quote$("async on thread 0 node a [left < 1][left == 1] { shared = shared + 1; term; }"));
    Named$("b").ReplaceWith$(Quote$("async on thread 1 node b [right < 1][right == 1] { shared = shared + 2; term; }"));
};
async on thread 0 node a [left < 1][left == 1] { left = left + 1; term; };
async on thread 1 node b [right < 1][right == 1] { right = right + 1; term; };
"#;
    let (ok, log, _) = compile_in(dir.path(), source, &[]);
    assert!(!ok, "Typed edit bypassed the refreshed thread gate:\n{log}");
    assert!(log.contains("both touch 'shared'"), "{log}");
}

#[test]
fn typed_edit_rechecks_pointer_lifetimes() {
    let source = r#"
let pointer: Ptr<Int> = 0 as Ptr<Int>;
$(Typed) {
    Named$("start").ReplaceWith$(Quote$("node start [beginprogram][true] {
        let local: Int[2] = [0, 0];
        pointer = &local[0];
        endprogram 0;
    }"));
};
node start [beginprogram][true] { endprogram 0; }
"#;
    let (ok, log, _) = compile(source);
    assert!(!ok, "Typed edit let a pointer to a local escape:\n{log}");
    assert!(log.contains("dangling pointer error"), "{log}");
}

#[test]
fn file_plugin_registration_obeys_read_permission_and_runs_at_the_later_stage() {
    let dir = tempfile::tempdir().unwrap();
    let plugin = dir.path().join("later.bv");
    std::fs::write(
        &plugin,
        r#"$(Checked) { EmitInfo$("scheduled-plugin-ran"); };"#,
    )
    .unwrap();
    let path = serde_json::to_string(plugin.to_str().unwrap()).unwrap();
    let src = format!(
        r#"
        $(Parsed) {{ Stage$.Insert$({path}); }};
        export defn identity(n: Int) -> Int {{ term n; }};
    "#
    );
    let (ok, log, _) = compile_in(dir.path(), &src, &[]);
    assert!(
        !ok && log.contains("DiskRead") && !log.contains("scheduled-plugin-ran"),
        "{log}"
    );
    let (ok, log, ll) = compile_in(dir.path(), &src, &["--allow-read"]);
    assert!(
        ok && log.contains("scheduled-plugin-ran") && ll.contains("@identity("),
        "{log}"
    );
}

fn ordered(log: &str, markers: &[&str]) {
    let mut from = 0;
    for marker in markers {
        assert_eq!(
            log.matches(marker).count(),
            1,
            "{marker} must run once: {log}"
        );
        let at = log[from..]
            .find(marker)
            .unwrap_or_else(|| panic!("{marker:?} missing or out of order:\n{log}"));
        from += at + marker.len();
    }
}

fn run_check(src: &str) -> (bool, String) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("milestones.bv");
    std::fs::write(&path, src).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("check")
        .arg(&path)
        .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("spawn brievc");
    (
        output.status.success(),
        format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        ),
    )
}

const PORTABLE_MILESTONES: &str = r#"
$(Parsed)   { EmitInfo$("milestone:parsed"); };
$(Resolved) { EmitInfo$("milestone:resolved"); };
$(Typed)    { EmitInfo$("milestone:typed"); };
$(Checked)  { EmitInfo$("milestone:checked"); };
$(Realized) { EmitInfo$("milestone:realized"); };
$(Produced) { EmitInfo$("milestone:produced"); };

let done: Bool = false;
node main [done == false][done == true] {
    done = true;
    term;
};
"#;

#[test]
fn portable_milestone_observers_run_in_pipeline_order() {
    let (ok, log, _) = compile(PORTABLE_MILESTONES);
    assert!(ok, "build failed:\n{log}");
    ordered(
        &log,
        &[
            "milestone:parsed",
            "milestone:resolved",
            "milestone:typed",
            "milestone:checked",
            "milestone:realized",
            "milestone:produced",
        ],
    );
}

#[test]
fn check_runs_through_checked_and_stops_before_realized() {
    let (ok, log) = run_check(PORTABLE_MILESTONES);
    assert!(ok, "check failed:\n{log}");
    ordered(
        &log,
        &[
            "milestone:parsed",
            "milestone:resolved",
            "milestone:typed",
            "milestone:checked",
        ],
    );
    assert!(!log.contains("milestone:realized"), "{log}");
    assert!(!log.contains("milestone:produced"), "{log}");
}

#[test]
fn source_milestone_is_unavailable_to_inline_plugins() {
    let (ok, log, _) = compile(
        r#"
$(Source) { EmitInfo$("source-inline-ran"); };
let done: Bool = false;
node main [done == false][done == true] { done = true; term; };
"#,
    );
    assert!(!ok, "inline $(Source) must be rejected:\n{log}");
    assert!(log.contains("Source"), "{log}");
    assert!(log.contains("inline $(Source) is discovered"), "{log}");
}

#[test]
fn observers_respect_priority_source_order_and_errors() {
    let source = r#"
$(Checked @ 300) { EmitError$("stop-here"); };
$(Checked @ 200) { EmitWarning$("first-tie"); };
$(Checked @ 100) { EmitInfo$("early-marker"); };
$(Checked @ 200) { EmitInfo$("second-tie"); };
$(Checked @ 400) { EmitInfo$("never-reached"); };
$(Realized) { EmitInfo$("never-reached"); };
node start [beginprogram][true] { endprogram 0; }
"#;
    let (ok, log, ir) = compile(source);
    assert!(!ok && ir.is_empty(), "{log}");
    ordered(
        &log,
        &[
            "early-marker",
            "warning: first-tie",
            "second-tie",
            "stop-here",
        ],
    );
    assert!(!log.contains("never-reached"), "{log}");
}

#[test]
fn checked_is_observable_in_test_build_and_check() {
    assert_frontends(
        r#"$(Checked) { EmitError$("checked-observer-refusal"); };
        node start [beginprogram][true] { endprogram 0; }"#,
        false,
        &["checked-observer-refusal"],
    );
}

#[test]
fn failed_type_check_suppresses_observers() {
    let (ok, log) = run_check(&format!(
        "{PORTABLE_MILESTONES}\ndefn broken() -> Int {{ term missing_value; }}"
    ));
    assert!(!ok && log.contains("missing_value"), "{log}");
    assert!(!log.contains("info: milestone:checked"), "{log}");
}

#[test]
fn late_observers_reject_unsupported_operations() {
    for stage in ["Checked", "Realized", "Produced"] {
        let (ok, log, ir) = compile(&format!(
            r#"
            $({stage}) {{ Named$("start").Delete$(); }};
            node start [beginprogram][true] {{ endprogram 0; }}"#
        ));
        assert!(
            !ok && log.contains(&format!("$({stage}) is read-only")),
            "{log}"
        );
        assert_eq!(!ir.is_empty(), stage == "Produced", "{log}");
    }
}

#[test]
fn registered_source_transform_runs_before_parsing() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("lib")).unwrap();
    std::fs::create_dir_all(root.join("plugins/source")).unwrap();
    std::fs::write(root.join("plugins/source/rewrite.bv"),
        r#"$(Source) { Source$.Find$("INVALID_INPUT").ReplaceWith$("node start [beginprogram][true] { endprogram 0; }"); EmitInfo$("rewritten-input"); };"#).unwrap();
    let files = briev_compiler::macros::lockfile::discover_plugin_files(root.to_str());
    assert_eq!(files.len(), 1);
    let path = root.join("source.bv");
    std::fs::write(&path, "INVALID_INPUT").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("build")
        .arg(&path)
        .args(["--enable-plugin", "rewrite", "--llvm", "--out"])
        .arg(root)
        .env("BRIEV_HOME", root)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && log.contains("rewritten-input"),
        "{log}"
    );
}

#[test]
fn produced_waits_for_persistent_artifacts() {
    let dir = tempfile::tempdir().unwrap();
    let blocked = dir.path().join("file");
    std::fs::write(&blocked, "not a directory").unwrap();
    let source = format!(
        r#"
        $(Parsed) {{ FileWrite$("{}/result", "ok", true); }};
        $(Produced) {{ EmitInfo$("all-outputs-ready"); }};
        endprogram 0;"#,
        blocked.display()
    );
    let (ok, log, _) = compile_in(dir.path(), &source, &["--allow-write"]);
    assert!(!ok && log.contains("artifact publication"), "{log}");
    assert!(!log.contains("all-outputs-ready"), "{log}");
}

#[test]
fn priority_survives_formatting_and_rejects_overflow() {
    use briev_compiler::{lexer, parser::Parser};
    let text = "$(Checked @ 42) { };";
    let items = Parser::new(lexer::tokenize(text).unwrap(), text)
        .parse_program()
        .unwrap();
    let formatted = briev_compiler::ast::format_program(&items);
    let parsed = Parser::new(lexer::tokenize(&formatted).unwrap(), &formatted)
        .parse_program()
        .unwrap();
    assert!(
        matches!(&parsed[..], [briev_compiler::ast::TopLevel::StageBlock(block)] if block.priority == 42)
    );
    let (ok, log) = run_check("$(Checked @ 4294967296) { }; endprogram 0;");
    assert!(!ok && log.contains("priority out of range"), "{log}");
}

#[test]
fn retired_pass_names_are_diagnosed_instead_of_rescheduled() {
    for name in [
        "PreLex",
        "Normalized",
        "Verified",
        "Allocated",
        "Provenanced",
        "Generated",
        "Optimized",
        "Linked",
    ] {
        let (ok, log) = run_check(&format!(
            "$({name}) {{ EmitInfo$(\"obsolete-block-ran\"); }}; endprogram 0;"
        ));
        assert!(
            !ok && log.contains(&format!("stage '{name}' was retired"))
                && !log.contains("info: obsolete-block-ran"),
            "{name}: {log}"
        );
    }
}

#[test]
fn installed_legacy_plugin_cannot_disappear_silently() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::create_dir(root.join("lib")).unwrap();
    std::fs::create_dir_all(root.join("plugins/generated")).unwrap();
    let path = root.join("source.bv");
    std::fs::write(&path, "endprogram 0;").unwrap();
    for (folder, reason) in [
        ("generated", "retired plugin directory"),
        ("typed", "stage 'Generated' was retired"),
    ] {
        let folder = root.join("plugins").join(folder);
        std::fs::create_dir_all(&folder).unwrap();
        let plugin = folder.join("example.bv");
        std::fs::write(&plugin, "$(Generated) { };").unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .arg("check")
            .arg(&path)
            .env("BRIEV_HOME", root)
            .output()
            .unwrap();
        let log = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success() && log.contains(reason), "{log}");
        std::fs::remove_file(plugin).unwrap();
    }
}

#[test]
fn migrated_bridge_publishes_both_exports() {
    let dir = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("build")
        .arg(repo.join("lib/glue/test_bridge.bv"))
        .args(["--allow-write", "--llvm", "--out"])
        .arg(dir.path())
        .env("BRIEV_HOME", repo)
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let bridge = std::fs::read_to_string(dir.path().join("glue-out/bridge_pure.bv")).unwrap();
    assert!(
        bridge.contains("pybridge_add") && bridge.contains("pybridge_mul"),
        "{bridge}"
    );
}

#[test]
fn checking_validates_persistent_output_without_granting_write_access() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("artifact");
    let source = format!(
        r#"
        $(Typed) {{ FileWrite$("{}", "payload", true); EmitInfo$("evaluated-generator"); }};
        endprogram 0;"#,
        path.display()
    );
    let (ok, log) = run_check(&source);
    assert!(ok && log.contains("evaluated-generator"), "{log}");
    assert!(!path.exists());
    let (ok, log) = run_check(&source.replace(r#""payload""#, r#"FileRead$("private")"#));
    assert!(!ok && log.contains("DiskRead"), "{log}");
    assert!(!path.exists());
    let (ok, log, _) = compile(&source);
    assert!(!ok && log.contains("DiskWrite"), "{log}");
    assert!(!path.exists());
    let (ok, log, _) = compile_in(dir.path(), &source, &["--allow-write"]);
    assert!(ok, "{log}");
    assert_eq!(std::fs::read_to_string(path).unwrap(), "payload");
    let (ok, log) = run_check(&source.replace("\"payload\"", "Tag$(\"defn\")"));
    assert!(!ok && log.contains("FileWrite$"), "{log}");
}
