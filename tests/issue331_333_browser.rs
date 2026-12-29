//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

use std::path::Path;
use std::process::Command;

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

const GUARDED_TERM_FIXTURE: &str = r#"let blocked: Bool = false;
let count: Int = 0;
let increment: Int = 2;
let initial: Int = 0;
txn remember(value: Int) [true][initial == value] { initial = value; term; };
let fraction: Float = 2.5;
let caption: String = "Entrée";
let status: String = "Waiting";
txn describe(label: String, on: Bool, n: Float) [on && n > 2.0 && n < 4.0][status == label] {
    status = label;
    term;
};
txn bump [true][increment >= 2] { increment += 1; term; };
txn apply(value: Int) [true][count == value] { count = value; term; };

txn add [true][count >= 0] {
    when blocked { term; };
    count += 1;
    term;
};
txn toggle [true][count >= 0] {
    blocked = !blocked;
    term;
};
txn reset [blocked][true] {
    count = -1;
    term;
};

<view>
<div id="startup" b-window:load="remember(increment)" b-text="initial"></div>
<button b-on:click="add">Add</button>
<button b-on:click="toggle">Toggle</button>
<button b-on:click="reset">Reset</button>
<button b-trigger:click="apply(increment)">Read</button>
<button b-on:click="bump">Bump</button>
<button b-on:click="apply(el.disabled ? 0 : Math.max(4, 5))">Expression</button>
<button b-on:click="describe(caption, blocked, fraction)">Field</button>
<button b-on:click="describe('Æ, B: C', true, Math.max(2, 3))">Literal</button>
<span b-text="status"></span>
<output b-window:sample="apply(increment)" b-text="count"></output>
</view>
"#;

const TRUTH_FIXTURE: &str = r#"let feedback: String = "";

defn feedbackFor(predicted: Bool, number: Int) -> String {
    let allowed: Bool = number % 2 == 0;
    when (allowed == predicted) != (predicted == allowed) { term "Disagreement"; };
    term match predicted == allowed {
        true => "Correct",
        false => "Try again",
    };
};

txn predict(predicted: Bool, number: Int) [true][feedback::Length > 0] {
    feedback = feedbackFor(predicted, number);
    term;
};

<view>
<button b-on:click="predict(true, 4)">EvenTrue</button>
<button b-on:click="predict(false, 4)">EvenFalse</button>
<button b-on:click="predict(false, 3)">OddFalse</button>
<button b-on:click="predict(true, 3)">OddTrue</button>
<output b-text="feedback"></output>
</view>
"#;

const PROBE_FIXTURE: &str = r#"import { Result } from "std/result";
struct Rectangle { x: Int; };
struct Primitive { bounds: Rectangle; };

defn projectBounds(value: Primitive) -> Result<Rectangle, String> {
    term Ok(value.bounds);
};

let actual: Int = 0;
txn probe [true][actual >= 0] {
    let source: Primitive = Primitive { bounds: Rectangle { x: 7 } };
    let projected: Result<Rectangle, String> = projectBounds(source);
    actual = match projected { Ok(bounds) => bounds.x, Err(_) => 0 };
    term;
};
hold true { reside; };
<view>
<button b-on:click="probe">Probe</button>
<span b-text="actual"></span>
</view>
"#;

const KEYED_FIXTURE: &str = r#"struct Tile { id: String; color: String; label: String; };
let tiles: List<Tile> = [
    Tile { id: "one", color: "red", label: "Before" },
    Tile { id: "two", color: "green", label: "Sibling" }
];
txn recolor [true][tiles::Length == 2] {
    tiles = [
        Tile { id: "two", color: "green", label: "Sibling" },
        Tile { id: "one", color: "blue", label: "After" }
    ];
    term;
};
txn removeSibling [true][tiles::Length == 1] {
    tiles = [Tile { id: "one", color: "blue", label: "After" }];
    term;
};
hold true { reside; };
<view>
<button id="update" b-on:click="recolor">Update</button>
<button id="remove" b-on:click="removeSibling">Remove</button>
<div b-each:tile="tiles" b-key="tile.id">
<button class="chip" b-style="background-color: tile.color" b-attr="aria-label: tile.label">
<span b-text="tile.label"></span>
</button>
</div>
</view>
"#;

fn has(cmd: &str) -> bool {
    Command::new(cmd).arg("--version").output().is_ok()
}

fn build_fixture(brievc: &str, fixture: &Path, out: &Path) {
    let build = Command::new(brievc)
        .current_dir(ROOT)
        .env("BRIEV_HOME", ROOT)
        .arg("build")
        .arg(fixture)
        .arg("--out")
        .arg(out)
        .arg("--stdlib-path")
        .arg("lib")
        .output()
        .expect("spawn brievc");
    assert!(
        build.status.success(),
        "{} build failed:\nstdout:\n{}\nstderr:\n{}",
        fixture.display(),
        String::from_utf8_lossy(&build.stdout),
        String::from_utf8_lossy(&build.stderr)
    );
}

#[test]
fn issue331_333_browser_regressions() {
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let temp = tempfile::tempdir().expect("create tempdir");
    let root = temp.path();
    let source_dir = root.join("src");
    let out = root.join("out");
    std::fs::create_dir_all(&source_dir).unwrap();
    std::fs::create_dir_all(&out).unwrap();

    let truth_source = source_dir.join("issue335_truth.rbv");
    std::fs::write(&truth_source, TRUTH_FIXTURE).unwrap();
    build_fixture(brievc, &truth_source, &out);
    let truth_html = out.join("issue335_truth.html");
    assert!(truth_html.exists(), "missing issue #335 HTML bundle");

    let guarded_term_source = source_dir.join("issue336_guarded_term.rbv");
    std::fs::write(&guarded_term_source, GUARDED_TERM_FIXTURE).unwrap();
    build_fixture(brievc, &guarded_term_source, &out);
    let guarded_term_html = out.join("issue336_guarded_term.html");
    assert!(guarded_term_html.exists(), "missing issue #336 HTML bundle");

    let probe_source = source_dir.join("issue331_probe.rbv");
    let keyed_source = source_dir.join("issue333_keyed.rbv");
    std::fs::write(&probe_source, PROBE_FIXTURE).unwrap();
    std::fs::write(&keyed_source, KEYED_FIXTURE).unwrap();

    build_fixture(brievc, &probe_source, &out);
    build_fixture(brievc, &keyed_source, &out);

    let probe_html = out.join("issue331_probe.html");
    let keyed_html = out.join("issue333_keyed.html");
    assert!(
        probe_html.exists(),
        "missing issue #331 HTML bundle: {}",
        probe_html.display()
    );
    assert!(
        keyed_html.exists(),
        "missing issue #333 HTML bundle: {}",
        keyed_html.display()
    );

    if !has("node") {
        eprintln!("SKIP: node unavailable for browser assertions");
        return;
    }

    let browser_harness = Path::new(ROOT).join("tests/issue331_333_browser.mjs");
    let browser_run = Command::new("node")
        .arg(&browser_harness)
        .arg(&probe_html)
        .arg(&keyed_html)
        .arg(&truth_html)
        .arg(&guarded_term_html)
        .output()
        .expect("spawn headless browser harness");
    assert!(
        browser_run.status.code() != Some(1),
        "headless browser regression failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&browser_run.stdout),
        String::from_utf8_lossy(&browser_run.stderr)
    );
    if browser_run.status.code() == Some(3) {
        eprintln!(
            "SKIP: browser assertions unavailable ({}):\n{}",
            browser_harness.display(),
            String::from_utf8_lossy(&browser_run.stdout)
        );
    } else {
        assert!(
            browser_run.status.success(),
            "browser harness exited unexpectedly:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&browser_run.stdout),
            String::from_utf8_lossy(&browser_run.stderr)
        );
    }
}
