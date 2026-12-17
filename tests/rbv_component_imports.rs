// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
use std::process::Command;

#[test]
fn component_binding_error_points_to_the_render_declaration() {
    let dir = tempfile::tempdir().unwrap();
    let component = dir.path().join("counter.rbv");
    let facade = dir.path().join("facade.rbv");
    let page = dir.path().join("page.rbv");
    let definition =
        "obj Counter { count: Int; }\n\nrender Counter { <span b-text=\"missing\">0</span> }\n";
    let view = "<view><Counter /></view>\n";
    std::fs::write(&component, definition).unwrap();
    std::fs::write(&facade, "export import { Counter } from \"counter.rbv\";\n").unwrap();
    let variants = [
        (
            format!("import {{ Counter }} from \"counter.rbv\";\n{view}"),
            "counter.rbv",
        ),
        (format!("{definition}{view}"), "page.rbv"),
        (
            format!("import {{ Counter }} from \"facade.rbv\";\n{view}"),
            "counter.rbv",
        ),
    ];
    for (source, expected_file) in variants {
        std::fs::write(&page, source).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .arg("build")
            .arg(&page)
            .arg("--out")
            .arg(dir.path().join("out"))
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{stderr}");
        assert!(
            stderr.lines().any(|line| {
                line.contains(&format!("{expected_file}:3:1:"))
                    && line.contains("render 'Counter' references field(s) 'missing'")
            }),
            "{stderr}"
        );
    }
}
