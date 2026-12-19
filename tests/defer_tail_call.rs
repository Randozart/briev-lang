// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// #214: a `defer` in a block that exits via a tail call (`term f()`) must run
// at block exit — AFTER the boundary expression's side effects. The
// interpreter is the reference: eval.rs `Term(Some(v))` evaluates `v`, then
// `run_body_once` drains the defer stack. The native backend previously
// flushed the defer before the boundary call, so raw-mode setup was undone
// before the interactive loop ran (codebender `src/agent/tui.bv`).
//
// End-to-end: build + harness-exact clang link + run, on the raw stdout bytes.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");

const SRC: &str = r#"
import "std/io.bv";

defn inner() [true][term >= 0] -> Int {
    print_str("inner ");
    term 0;
};

defn outer_tail() [true][term >= 0] -> Int {
    print_str("enterA ");
    defer { print_str("[deferA]"); };
    term inner();
};

defn outer_bind() [true][term >= 0] -> Int {
    print_str("enterB ");
    defer { print_str("[deferB]"); };
    let r: Int = inner();
    term r;
};

node entry [beginprogram][true] {
    let a: Int = outer_tail();
    print_str("|");
    let b: Int = outer_bind();
    endprogram 0;
};
"#;

fn has(cmd: &str) -> bool {
    Command::new(cmd).arg("--version").output().is_ok()
}

/// Build `src`, link with the harness flags, run, and return (stdout, ir).
fn build_link_run(name: &str, src: &str) -> (String, String) {
    let dir: PathBuf = common::scratch_root("briev_defer_tail_call").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let bv = dir.join(format!("{name}.bv"));
    std::fs::write(&bv, src).unwrap();

    let build = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args([
            "build",
            &bv.to_string_lossy(),
            "--llvm",
            "--out",
            &dir.to_string_lossy(),
            "--stdlib-path",
            &format!("{PROJECT_ROOT}/lib/std"),
        ])
        .output()
        .expect("spawn brievc");
    assert!(
        build.status.success(),
        "{name}: build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );

    let ll = dir.join(format!("{name}.ll"));
    let ir = std::fs::read_to_string(&ll).unwrap();
    let exe = dir.join(name);
    let link = Command::new("clang")
        .args([
            "-O3",
            "-flto",
            "-march=native",
            "-ffast-math",
            "-fdata-sections",
            "-ffunction-sections",
            "-Wl,--gc-sections",
            &ll.to_string_lossy(),
            &format!("{PROJECT_ROOT}/lib/runtime/briev_rt.c"),
            "-o",
            &exe.to_string_lossy(),
        ])
        .output()
        .expect("spawn clang");
    assert!(
        link.status.success(),
        "{name}: link failed:\n{}",
        String::from_utf8_lossy(&link.stderr)
    );

    let run = Command::new(&exe).output().expect("run");
    assert!(run.status.success(), "{name}: run failed");
    (String::from_utf8_lossy(&run.stdout).to_string(), ir)
}

#[test]
fn defer_flushes_after_a_tail_call_boundary() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let (out, _ir) = build_link_run("defer_tail_call", SRC);
    // The tail-call shape (`term inner()`) and the binding shape
    // (`let r = inner(); term r`) both run inner first, then the defer.
    assert_eq!(
        out, "enterA inner [deferA]|enterB inner [deferB]",
        "a pending defer must flush after the boundary expression"
    );
}

#[test]
fn tail_call_ir_flushes_defer_after_the_callee() {
    if !has("clang") {
        eprintln!("SKIP: clang not available");
        return;
    }
    let (_out, ir) = build_link_run("defer_tail_call_ir", SRC);
    // Scope the assertion to `@outer_tail` so the helper bodies' own
    // ordering is irrelevant.
    let start = ir
        .find("define i64 @outer_tail")
        .expect("outer_tail emitted");
    let body = &ir[start..];
    let body = &body[..body.find("\n}").expect("outer_tail closed")];
    let call = body.find("call i64 @inner()").expect("inner call emitted");
    // The defer print is the LAST print in @outer_tail ("[deferA]").
    let defer = body
        .rfind("call i64 @print_str")
        .expect("defer print emitted");
    assert!(
        call < defer,
        "the defer print must follow the boundary call in @outer_tail:\n{body}"
    );
}

// 2026-12-14 (#226): a region restore after the self-call defeated LLVM
// tail elimination. Exercise both the return value and the receiver write.
#[test]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn publisher_tail_recursion_preserves_receiver_and_finishes() {
    let source = r#"
obj P {
    line: String;
    defn set_line(v: String) { line = v; };
};

defn scan(p: P, i: Int, n: Int)
    [i >= 0]
    [term >= i]
    -> Int
{
    when i >= n { p.set_line("done"); term i; };
    term scan(p, i + 1, n);
};

node main [beginprogram][true] {
    let p: P = P { line: "" };
    println!("r " + (scan(p, 0, 3000000) as String));
    println!(p.line);
    endprogram 0;
};
"#;
    let (stdout, _) = build_link_run("publisher_tail", source);
    assert_eq!(stdout, "r 3000000\ndone\n");
}
