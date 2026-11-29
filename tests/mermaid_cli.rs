// ===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// ===----------------------------------------------------------------------===//

use std::process::{Command, Output};

fn run(dir: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("mermaid")
        .args(args)
        .current_dir(dir)
        .env("BRIEV_HOME", env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("run brievc mermaid")
}

fn vertex_id<'a>(graph: &'a str, label: &str) -> &'a str {
    let label = format!("[\"{label}\"]");
    graph
        .lines()
        .find_map(|line| line.trim().strip_suffix(&label))
        .unwrap_or_else(|| panic!("missing vertex {label} in {graph}"))
}

#[test]
fn exports_checked_reactor_without_backend_artifacts() {
    let dir = tempfile::tempdir().expect("temporary project");
    std::fs::write(
        dir.path().join("counter.bv"),
        r#"
$(Parsed) { EmitInfo$("graph diagnostic"); };
let count: Int = 0;
let step: Int = 1;
node increment [count < 3][count == 3] {
    count = count + step;
    println!(count);
    term;
};
"#,
    )
    .expect("write source");
    let first = run(dir.path(), &["counter.bv"]);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(String::from_utf8_lossy(&first.stderr).contains("graph diagnostic"));
    let graph = String::from_utf8(first.stdout.clone()).expect("UTF-8 diagram");
    assert!(graph.starts_with("flowchart LR\n"), "{graph}");
    assert!(
        graph.contains("node increment") && graph.contains("#60; 3") && graph.contains("Goal:"),
        "{graph}"
    );
    assert!(!graph.contains("graph diagnostic"), "{graph}");
    let count = vertex_id(&graph, "state count");
    assert!(
        graph.contains(&format!("{count} -->|guard refers to| n0")),
        "{graph}"
    );
    assert!(
        graph.contains(&format!("n0 -->|assignment| {count}")),
        "{graph}"
    );
    let step_id = vertex_id(&graph, "state step");
    assert!(
        graph.contains(&format!("{step_id} -->|body refers to| n0")),
        "{graph}"
    );
    let repeated = run(dir.path(), &["counter.bv"]);
    assert!(repeated.status.success());
    assert_eq!(first.stdout, repeated.stdout);
    assert_eq!(
        std::fs::read_dir(dir.path())
            .expect("project contents")
            .count(),
        1
    );
}

#[test]
fn invalid_sources_and_variants_do_not_emit_diagrams() {
    let dir = tempfile::tempdir().expect("temporary project");
    std::fs::write(dir.path().join("invalid.bv"), "let broken: Int = \"wat\";")
        .expect("write invalid source");
    for file in ["invalid.bv", "missing.bv", "counter.rbv"] {
        let result = run(dir.path(), &[file]);
        assert!(!result.status.success(), "{file}");
        assert!(result.stdout.is_empty(), "{file}");
        assert!(!result.stderr.is_empty(), "{file}");
    }
}

#[test]
fn includes_external_triggers_and_grouped_nodes() {
    let dir = tempfile::tempdir().expect("temporary project");
    std::fs::write(
        dir.path().join("event.bv"),
        r#"
trg requested @ 0x1000;
let handled: Bool = false;
sync<workers> node handle [requested > 0 && !handled][handled] {
    handled = true;
    term;
};
"#,
    )
    .expect("write event source");
    let result = run(dir.path(), &["event.bv"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let graph = String::from_utf8(result.stdout).expect("UTF-8 diagram");
    assert!(graph.contains("node handle"), "{graph}");
    let trigger = vertex_id(&graph, "trigger requested");
    assert!(
        graph.contains(&format!("{trigger} -->|guard refers to| n0")),
        "{graph}"
    );
}
