//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! #254: process-global initializer ownership, explicit foreign boundaries,
//! and the managed-exit reclamation proof.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn write_source(dir: &Path, name: &str, source: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, source).unwrap();
    path
}

fn run_brievc(args: &[&str], out: &Path, envs: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_brievc"));
    command
        .current_dir(root())
        .args(args)
        .args(["--stdlib-path", root().join("lib").to_str().unwrap()])
        .args(["--config-dir", root().join("config").to_str().unwrap()])
        .env("XDG_CACHE_HOME", out.join("cache"));
    std::fs::create_dir_all(out.join("cache")).unwrap();
    for (key, value) in envs {
        command.env(key, value);
    }
    command.output().expect("spawn brievc")
}

fn build_with_mode(source: &Path, out: &Path, mode: &str) -> Output {
    run_brievc(
        &[
            "build",
            source.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ],
        out,
        &[("BRIEV_HIR_EMIT", mode)],
    )
}

fn link_and_run_leak_probe(ir: &Path, bin: &Path, wrapper: &Path) -> (Output, i64) {
    let runtime = root().join("lib/runtime/briev_rt.c");
    let link = Command::new("clang")
        .args([
            "-O0",
            "-Wl,--wrap=malloc",
            "-Wl,--wrap=free",
            "-Wl,--wrap=realloc",
            ir.to_str().unwrap(),
            runtime.to_str().unwrap(),
            wrapper.to_str().unwrap(),
            "-lm",
            "-ldl",
            "-lpthread",
            "-o",
            bin.to_str().unwrap(),
        ])
        .output()
        .expect("link leak probe");
    assert!(
        link.status.success(),
        "leak-probe link failed:\n{}",
        String::from_utf8_lossy(&link.stderr)
    );
    let run = Command::new(bin).output().expect("run leak probe");
    assert!(run.status.success(), "leak probe failed: {:?}", run.status);
    let stderr = String::from_utf8_lossy(&run.stderr);
    let live = stderr
        .lines()
        .find_map(|line| line.strip_prefix("LIVE="))
        .and_then(|value| value.parse::<i64>().ok())
        .unwrap_or_else(|| panic!("leak probe printed no LIVE count:\n{stderr}"));
    (run, live)
}

const LEAK_WRAPPER: &str = r#"
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
static long live;
void *__real_malloc(size_t);
void __real_free(void *);
void *__real_realloc(void *, size_t);
void *__wrap_malloc(size_t n) { void *p = __real_malloc(n); if (p) ++live; return p; }
void __wrap_free(void *p) { if (p) --live; __real_free(p); }
void *__wrap_realloc(void *p, size_t n) {
    void *q = __real_realloc(p, n);
    if (!p && q) ++live;
    else if (p && n == 0 && !q) --live;
    return q;
}
__attribute__((destructor)) static void report_live(void) {
    fprintf(stderr, "LIVE=%ld\n", live);
}
"#;

#[test]
fn private_global_initializer_is_reclaimed_on_normal_and_early_exits() {
    let dir = tempfile::tempdir().unwrap();
    let wrapper = write_source(dir.path(), "leak_wrap.c", LEAK_WRAPPER);
    let baseline = write_source(dir.path(), "baseline.bv", "let count: Int = 0;\n");
    let private = write_source(dir.path(), "private.bv", "let queue: List<Int> = [17];\n");

    for mode in ["0", "1"] {
        let base_out = dir.path().join(format!("baseline-{mode}"));
        let base_built = build_with_mode(&baseline, &base_out, mode);
        assert!(
            base_built.status.success(),
            "HIR={mode} baseline build failed:\n{}",
            String::from_utf8_lossy(&base_built.stderr)
        );
        let out = dir.path().join(format!("private-{mode}"));
        let built = build_with_mode(&private, &out, mode);
        assert!(
            built.status.success(),
            "HIR={mode} build failed:\n{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let ir = std::fs::read_to_string(out.join("private.ll")).unwrap();
        assert!(
            !ir.contains("briev.region.initializing"),
            "HIR={mode} must keep the entry frame active while initializing:\n{ir}"
        );

        let (_, baseline_live) = link_and_run_leak_probe(
            &base_out.join("baseline.ll"),
            &dir.path().join(format!("baseline-{mode}-bin")),
            &wrapper,
        );
        let (_, live) = link_and_run_leak_probe(
            &out.join("private.ll"),
            &dir.path().join(format!("private-{mode}-bin")),
            &wrapper,
        );
        assert_eq!(
            live, baseline_live,
            "HIR={mode} process-global initializer leaked {live} blocks (baseline {baseline_live})"
        );
    }

    // The issue's early endprogram path uses __briev_region_finish at the
    // semantic process boundary.
    let early = write_source(
        dir.path(),
        "early.bv",
        r#"
let bound: Int = get_env_int!("BOUND");
let queue: List<Int> = [17];
node run [beginprogram][true] {
    let v: Int;
    v ~<- queue;
    println!(v + bound);
    endprogram 0;
};
"#,
    );
    for mode in ["0", "1"] {
        let out = dir.path().join(format!("early-{mode}"));
        let built = build_with_mode(&early, &out, mode);
        assert!(
            built.status.success(),
            "HIR={mode} early-exit build failed:\n{}",
            String::from_utf8_lossy(&built.stderr)
        );
        let ir = std::fs::read_to_string(out.join("early.ll")).unwrap();
        assert!(
            !ir.contains("briev.region.initializing"),
            "HIR={mode} early-exit initializer must be tracked:\n{ir}"
        );
        let binary = out.join("early");
        let run = Command::new(&binary).env("BOUND", "1").output().unwrap();
        assert!(run.status.success(), "early-exit run failed: {run:?}");
        assert_eq!(run.stdout, b"18\n", "HIR={mode}");
    }
}

#[test]
fn unannotated_foreign_boundary_is_diagnosed_and_consume_keeps_pointer_alive() {
    let dir = tempfile::tempdir().unwrap();
    let unannotated = write_source(
        dir.path(),
        "unannotated.bv",
        r#"
let buf: Ptr<Byte> = Malloc#(8) as Ptr<Byte>;
frgn retain(value: Ptr<Byte>) -> Int from "libretain.so";
node run [beginprogram][true] {
    let rc: Int = retain(buf);
    endprogram rc;
};
"#,
    );
    let out = dir.path().join("check");
    let checked = run_brievc(&["check", unannotated.to_str().unwrap()], &out, &[]);
    let stderr = String::from_utf8_lossy(&checked.stderr);
    assert!(
        !checked.status.success(),
        "unannotated boundary must fail check"
    );
    assert!(
        stderr.contains("parameter 'value'"),
        "diagnostic must name the foreign parameter:\n{stderr}"
    );
    assert!(
        stderr.contains("`borrow`") && stderr.contains("`consume`"),
        "diagnostic must offer both ownership choices:\n{stderr}"
    );

    let retain_c = write_source(
        dir.path(),
        "retain.c",
        r#"
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
static unsigned char *saved;
static void check(void) { printf("retained=%d\n", saved ? (int)*saved : -1); }
int64_t retain(unsigned char *p) { saved = p; if (p) *p = 41; atexit(check); return 0; }
"#,
    );
    let consume = write_source(
        dir.path(),
        "consume.bv",
        &format!(
            r#"
let buf: Ptr<Byte> = Malloc#(8) as Ptr<Byte>;
frgn retain(consume value: Ptr<Byte>) -> Int from "{}";
node run [beginprogram][true] {{
    let rc: Int = retain(buf);
}};
"#,
            retain_c.display()
        ),
    );
    let out = dir.path().join("consume");
    let built = build_with_mode(&consume, &out, "1");
    assert!(
        built.status.success(),
        "consume build failed:\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let run = Command::new(out.join("consume"))
        .env("MALLOC_PERTURB_", "165")
        .output()
        .unwrap();
    assert!(run.status.success(), "consume run failed: {run:?}");
    assert_eq!(
        run.stdout, b"retained=41\n",
        "consume must transfer ownership and leave the foreign pointer valid"
    );

    // `borrow` licenses reclamation and keeps the call valid.
    let peek_c = write_source(
        dir.path(),
        "peek.c",
        "#include <stdint.h>\nint64_t peek(unsigned char *p) { return p ? 7 : -1; }\n",
    );
    let borrow = write_source(
        dir.path(),
        "borrow.bv",
        &format!(
            r#"
let buf: Ptr<Byte> = Malloc#(8) as Ptr<Byte>;
frgn peek(borrow value: Ptr<Byte>) -> Int from "{}";
node run [beginprogram][true] {{
    let rc: Int = peek(buf);
    println!(rc);
}};
"#,
            peek_c.display()
        ),
    );
    let out = dir.path().join("borrow");
    let built = build_with_mode(&borrow, &out, "1");
    assert!(
        built.status.success(),
        "borrow build failed:\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let run = Command::new(out.join("borrow")).output().unwrap();
    assert!(run.status.success(), "borrow run failed: {run:?}");
    assert_eq!(run.stdout, b"7\n");
}

#[test]
fn leak_probe_detects_disabled_initializer_reclamation() {
    let dir = tempfile::tempdir().unwrap();
    let wrapper = write_source(dir.path(), "leak_wrap.c", LEAK_WRAPPER);
    let baseline = write_source(
        dir.path(),
        "baseline.bv",
        r#"
let count: Int = 0;
node run [beginprogram && count < 1][count == 1] {
    println!(17);
    count = count + 1;
};
"#,
    );
    // An initializer whose provenance is not yet a direct allocation leaves
    // the historical suspend boundary in place. The same probe must report
    // that storage, proving the private-initializer assertion is not vacuous.
    let fallback = write_source(
        dir.path(),
        "fallback.bv",
        r#"
let first: List<Int> = [17];
let second: List<Int> = first;
let count: Int = 0;
node run [beginprogram && count < 1][count == 1] {
    let v: Int;
    v ~<- second;
    println!(v);
    count = count + 1;
};
"#,
    );
    let base_out = dir.path().join("base");
    let fallback_out = dir.path().join("fallback");
    assert!(build_with_mode(&baseline, &base_out, "1").status.success());
    assert!(
        build_with_mode(&fallback, &fallback_out, "1")
            .status
            .success()
    );
    let (_, base_live) = link_and_run_leak_probe(
        &base_out.join("baseline.ll"),
        &dir.path().join("base-bin"),
        &wrapper,
    );
    let (_, fallback_live) = link_and_run_leak_probe(
        &fallback_out.join("fallback.ll"),
        &dir.path().join("fallback-bin"),
        &wrapper,
    );
    assert!(
        fallback_live > base_live,
        "leak probe must observe the leak when initializer reclamation is disabled: \
         fallback={fallback_live}, baseline={base_live}"
    );
}
