// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! End-to-end #269: build-time Markdown inclusion in RBV views.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

fn toolchain_available() -> bool {
    ["llc", "wasm-ld"]
        .iter()
        .all(|tool| Command::new(tool).arg("--version").output().is_ok())
}

fn write_project(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let docs = dir.join("docs");
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::write(
        docs.join("guide.md"),
        r#"# Hello, World!

A literal comparison `{a < b}` and Unicode ≤ α.

| Name | Value |
| --- | --- |
| alpha | `b-text="count"` |
| beta | 2 |

- one
- two

```text
<script>alert(1)</script>
b-trigger:click="bump"
```

<div b-text="count" b-trigger:click="bump">literal HTML</div>

<div b-text="markdown_only_signal" b-trigger:click="markdown_only_txn">never a binding</div>

[other](other.md)

## Details

Detailed section text.
"#,
    )
    .unwrap();
    std::fs::write(docs.join("other.md"), "# Other\n").unwrap();
    let page = dir.join("page.rbv");
    std::fs::write(
        &page,
        r#"let count: Int = 0;

txn bump() [count < 100][true] {
    count = count + 1;
    term;
};

<view>
  <section b-markdown="docs/guide.md"></section>
  <span id="authored" b-text="count">0</span>
  <button b-trigger:click="bump">+</button>
</view>
"#,
    )
    .unwrap();
    (page, dir.join("out"))
}

#[test]
fn markdown_inclusion_renders_initial_html_and_keeps_reactivity() {
    if !toolchain_available() {
        eprintln!("SKIP: llc or wasm-ld unavailable");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (page, out) = write_project(dir.path());
    let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("build")
        .arg(&page)
        .args(["--split", "--out"])
        .arg(&out)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&build.stderr);
    assert!(build.status.success(), "{stderr}");

    let html = std::fs::read_to_string(out.join("page.html")).unwrap();
    assert!(
        html.contains("<h1 id=\"hello-world\">Hello, World!</h1>"),
        "{html}"
    );
    assert!(
        html.contains("<table>") && html.contains("<td>alpha</td>"),
        "{html}"
    );
    assert!(
        html.contains("<ul>") && html.contains("<li>one</li>"),
        "{html}"
    );
    assert!(
        html.contains("<pre><code class=\"language-text\">"),
        "{html}"
    );
    assert!(html.contains("Unicode ≤ α"), "{html}");
    assert!(html.contains("{a &lt; b}"), "{html}");
    assert!(
        html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "{html}"
    );
    assert!(!html.contains("<script>alert(1)</script>"), "{html}");
    assert!(
        html.contains(
            "&lt;div b-text=\"count\" b-trigger:click=\"bump\"&gt;literal HTML&lt;/div&gt;"
        ),
        "{html}"
    );
    assert!(
        html.contains(
            "&lt;div b-text=\"markdown_only_signal\" b-trigger:click=\"markdown_only_txn\"&gt;"
        ),
        "{html}"
    );
    assert!(html.contains("href=\"../docs/other.md\""), "{html}");
    assert!(
        html.contains("id=\"authored\" b-text=\"count\">0</span>"),
        "{html}"
    );
    assert!(html.contains("b-trigger:click=\"bump\""), "{html}");
    assert!(
        !html.contains("<!--briev-markdown-include:"),
        "placeholder leaked: {html}"
    );

    let shim = std::fs::read_to_string(out.join("page.mjs")).unwrap();
    assert!(
        shim.contains("document.getElementById(\"authored\")"),
        "{shim}"
    );
    assert!(shim.contains("this._txn(\"bump\")"), "{shim}");
    assert!(
        !shim.contains("markdown_only_signal") && !shim.contains("markdown_only_txn"),
        "Markdown text created an RBV binding: {shim}"
    );
    assert!(
        !html.to_lowercase().contains("pulldown"),
        "browser parser leaked"
    );
}

#[test]
fn markdown_fragment_prefix_collision_and_missing_location() {
    let dir = tempfile::tempdir().unwrap();
    let docs = dir.path().join("docs");
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::write(
        docs.join("guide.md"),
        "# Hello\n\n## Details\n\nkeep\n\n## Next\n\nskip\n",
    )
    .unwrap();

    let fragment = dir.path().join("fragment.rbv");
    std::fs::write(
        &fragment,
        "let n: Int = 0;\n\n<view>\n<section b-markdown=\"docs/guide.md#details\" b-markdown-prefix=\"lesson\"></section>\n</view>\n",
    )
    .unwrap();
    let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("build")
        .arg(&fragment)
        .args(["--split", "--out"])
        .arg(dir.path().join("out"))
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let html = std::fs::read_to_string(dir.path().join("out/fragment.html")).unwrap();
    assert!(
        html.contains("<h2 id=\"lesson-details\">Details</h2>"),
        "{html}"
    );
    assert!(
        html.contains("keep") && !html.contains("skip") && !html.contains("Hello"),
        "{html}"
    );

    let duplicate = dir.path().join("duplicate.rbv");
    std::fs::write(
        &duplicate,
        "let n: Int = 0;\n\n<view>\n<section b-markdown=\"docs/guide.md\"></section>\n<section b-markdown=\"docs/guide.md\"></section>\n</view>\n",
    )
    .unwrap();
    let failed = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("build")
        .arg(&duplicate)
        .args(["--split", "--out"])
        .arg(dir.path().join("out"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(!failed.status.success(), "{stderr}");
    assert!(stderr.contains("duplicate heading anchor"), "{stderr}");
    assert!(stderr.contains("b-markdown-prefix"), "{stderr}");

    let missing = dir.path().join("missing.rbv");
    std::fs::write(
        &missing,
        "let n: Int = 0;\n\n<view>\n  <section b-markdown=\"docs/missing.md\"></section>\n</view>\n",
    )
    .unwrap();
    let failed = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("build")
        .arg(&missing)
        .args(["--split", "--out"])
        .arg(dir.path().join("out"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(!failed.status.success(), "{stderr}");
    assert!(stderr.contains("missing.rbv:4:3:"), "{stderr}");
    assert!(stderr.contains("docs/missing.md"), "{stderr}");
}

#[test]
fn markdown_url_schemes_are_validated() {
    let dir = tempfile::tempdir().unwrap();
    let docs = dir.path().join("docs");
    std::fs::create_dir_all(&docs).unwrap();
    std::fs::write(docs.join("bad.md"), "[bad](javascript:alert(1))\n").unwrap();
    let page = dir.path().join("page.rbv");
    std::fs::write(
        &page,
        "let n: Int = 0;\n\n<view><section b-markdown=\"docs/bad.md\"></section></view>\n",
    )
    .unwrap();
    let failed = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("build")
        .arg(&page)
        .arg("--out")
        .arg(dir.path().join("out"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(!failed.status.success(), "{stderr}");
    assert!(
        stderr.contains("URL scheme 'javascript' is not allowed"),
        "{stderr}"
    );
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_for(
    deadline: Instant,
    child: &mut ChildGuard,
    mut predicate: impl FnMut() -> bool,
) -> bool {
    while Instant::now() < deadline {
        if predicate() {
            return true;
        }
        if child.0.try_wait().ok().flatten().is_some() {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[test]
fn watch_rebuilds_only_the_page_that_depends_on_changed_markdown() {
    if !toolchain_available() {
        eprintln!("SKIP: llc or wasm-ld unavailable");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("shared.md");
    std::fs::write(&shared, "# Shared\n\noriginal marker\n").unwrap();
    std::fs::write(
        dir.path().join("folio.toml"),
        "[project]\nname = \"md-watch\"\nversion = \"0.1.0\"\nentry = \"a.rbv\"\n\n[web]\n[web.pages]\na = \"a.rbv\"\nb = \"b.rbv\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("a.rbv"),
        "let n: Int = 0;\n\n<view><section b-markdown=\"shared.md\"></section></view>\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("b.rbv"),
        "let n: Int = 0;\n\n<view><p id=\"independent\">independent</p></view>\n",
    )
    .unwrap();

    let child = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("watch")
        .arg(dir.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut child = ChildGuard(child);
    let a_html = dir.path().join("a.html");
    let b_html = dir.path().join("b.html");
    let nav_json = dir.path().join("nav.json");
    let ready_deadline = Instant::now() + Duration::from_secs(20);
    assert!(
        wait_for(ready_deadline, &mut child, || {
            a_html.exists() && b_html.exists() && nav_json.exists()
        }),
        "watch did not perform its initial build"
    );
    std::thread::sleep(Duration::from_millis(500));
    let b_before = std::fs::metadata(&b_html).unwrap().modified().unwrap();
    std::fs::write(&shared, "# Shared\n\nupdated marker 269\n").unwrap();

    let update_deadline = Instant::now() + Duration::from_secs(15);
    assert!(
        wait_for(update_deadline, &mut child, || {
            std::fs::read_to_string(&a_html).is_ok_and(|html| html.contains("updated marker 269"))
        }),
        "dependent page did not rebuild after Markdown changed"
    );
    let b_after = std::fs::metadata(&b_html).unwrap().modified().unwrap();
    assert_eq!(
        b_before, b_after,
        "unrelated page should not be rebuilt for a Markdown-only change"
    );
}

#[test]
fn markdown_in_an_imported_component_resolves_from_the_component_source() {
    if !toolchain_available() {
        eprintln!("SKIP: llc or wasm-ld unavailable");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let components = dir.path().join("components");
    std::fs::create_dir_all(&components).unwrap();
    std::fs::write(
        components.join("guide.md"),
        "# Component Guide\n\nfrom the component\n",
    )
    .unwrap();
    std::fs::write(
        components.join("counter.rbv"),
        r#"obj Counter {
    count: Int;
    txn inc [count < 100][true] { count += 1; term; };
};

render Counter {
    <section b-markdown="guide.md"></section>
    <span id="value" b-text="count">0</span>
    <button b-trigger:click="inc">+</button>
};
"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("page.rbv"),
        "import { Counter } from \"components/counter.rbv\";\nlet c: Counter = Counter { count: 0 };\n<view><c /></view>\n",
    )
    .unwrap();
    let out = dir.path().join("out");
    let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("build")
        .arg(dir.path().join("page.rbv"))
        .args(["--split", "--out"])
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    let html = std::fs::read_to_string(out.join("page.html")).unwrap();
    assert!(
        html.contains("<h1 id=\"component-guide\">Component Guide</h1>"),
        "{html}"
    );
    assert!(html.contains("from the component"), "{html}");
    assert!(
        html.contains("id=\"value\" b-text=\"c.count\">0</span>"),
        "{html}"
    );
    let shim = std::fs::read_to_string(out.join("page.mjs")).unwrap();
    assert!(shim.contains("getElementById(\"value\")"), "{shim}");
    assert!(shim.contains("this._txn(\"inc_c\")"), "{shim}");
}
