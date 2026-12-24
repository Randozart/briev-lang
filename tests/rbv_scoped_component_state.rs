// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! End-to-end component-scope regression: two mounts own independent `count`
//! state and one writer route each; out-of-scope member writes are rejected.

use std::path::Path;
use std::process::Command;

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

fn has(cmd: &str) -> bool {
    Command::new(cmd).arg("--version").output().is_ok()
}

fn build(source: &Path, out: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_brievc"))
        .current_dir(ROOT)
        .env("BRIEV_HOME", ROOT)
        .arg("build")
        .arg(source)
        .arg("--out")
        .arg(out)
        .args(["--stdlib-path", "lib", "--config-dir", "config"])
        .output()
        .expect("spawn brievc build")
}

#[test]
fn component_mounts_own_independent_bind_routes_and_reject_foreign_writes() {
    if !has("node") || !has("llc") || !has("wasm-ld") {
        eprintln!("SKIP: node, llc or wasm-ld unavailable");
        return;
    }
    let root =
        std::env::temp_dir().join(format!("rbv_scoped_component_state_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();

    let fixture = Path::new(ROOT).join("tests/fixtures/rbv_scoped_component_state.rbv");
    let built = build(&fixture, &root.join("out"));
    assert!(
        built.status.success(),
        "component fixture build failed:\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let html = std::fs::read_to_string(root.join("out/rbv_scoped_component_state.html")).unwrap();
    assert!(
        html.contains("Counter.0.count"),
        "mount 0 binding missing:\n{html}"
    );
    assert!(
        html.contains("Counter.1.count"),
        "mount 1 binding missing:\n{html}"
    );
    assert!(
        html.contains("set_count_0"),
        "mount 0 writer route missing:\n{html}"
    );
    assert!(
        html.contains("set_count_1"),
        "mount 1 writer route missing:\n{html}"
    );

    let harness = Path::new(ROOT).join("tests/rbv_scoped_component_state_browser.mjs");
    let browser = Command::new("node")
        .arg(&harness)
        .arg(root.join("out/rbv_scoped_component_state.html"))
        .env(
            "PLAYWRIGHT_MODULE",
            std::env::var("PLAYWRIGHT_MODULE").unwrap_or_else(|_| "playwright".to_string()),
        )
        .output()
        .expect("spawn headless browser harness");
    if browser.status.code() == Some(3) {
        eprintln!(
            "SKIP: browser assertions unavailable:\n{}",
            String::from_utf8_lossy(&browser.stdout)
        );
    } else {
        assert!(
            browser.status.success(),
            "component-scope browser regression failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&browser.stdout),
            String::from_utf8_lossy(&browser.stderr)
        );
    }

    let foreign = root.join("foreign_write.rbv");
    std::fs::write(
        &foreign,
        r#"let shared: Int = 0;
obj Counter {
    count: Int;
    txn set_shared(next: Int) [true][shared == next] {
        shared = next;
        term;
    };
};
render Counter {
    <button b-trigger:click="set_shared">go</button>
};
render Root {
    <Counter />
    <Counter />
};
"#,
    )
    .unwrap();
    let rejected = build(&foreign, &root.join("foreign-out"));
    assert!(
        !rejected.status.success(),
        "foreign member write must fail build"
    );
    let stderr = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        stderr.contains("outside its component scope")
            && stderr.contains("member transaction 'set_shared'")
            && stderr.contains("'shared'"),
        "foreign write diagnostic must identify the component, txn and state:\n{stderr}"
    );

    let ambiguous = root.join("two_writers.rbv");
    std::fs::write(
        &ambiguous,
        r#"obj Counter {
    count: Int;
    txn set_a(next: Int) [true][count == next] { count = next; term; };
    txn set_b(next: Int) [true][count == next] { count = next; term; };
};
render Counter {
    <input b-bind:value="count" />
    <button b-trigger:click="set_a">a</button>
    <button b-trigger:click="set_b">b</button>
};
render Root {
    <Counter />
};
"#,
    )
    .unwrap();
    let rejected = build(&ambiguous, &root.join("two-writers-out"));
    assert!(
        !rejected.status.success(),
        "two writers in one component scope must fail"
    );
    let stderr = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        stderr.contains("ambiguous")
            && stderr.contains("Counter.0.count")
            && stderr.contains("set_a_0")
            && stderr.contains("set_b_0"),
        "ambiguous write diagnostic must name the qualified binding and both writers:\n{stderr}"
    );

    std::fs::write(
        root.join("controllers.bv"),
        r#"let count: Int = 0;
export txn bump_a(next: Int) [true][count == next] { count = next; term; };
export txn bump_b(next: Int) [true][count == next] { count = next; term; };
"#,
    )
    .unwrap();
    let controller_conflict = root.join("controller_conflict.rbv");
    std::fs::write(
        &controller_conflict,
        r#"import { bump_a } from "./controllers.bv";
let ready: Bool = true;
<view><main>ok</main></view>
"#,
    )
    .unwrap();
    let rejected = build(&controller_conflict, &root.join("controller-conflict-out"));
    assert!(
        !rejected.status.success(),
        "two exported controllers over one private module state must fail without a b-bind"
    );
    let stderr = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        stderr.contains("exports multiple controller transactions")
            && stderr.contains("private state 'count'")
            && stderr.contains("bump_a")
            && stderr.contains("bump_b")
            && stderr.contains("controllers.bv"),
        "controller diagnostic must name the module, private state and both exported controllers:\n{stderr}"
    );
}
