// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Regression pin for upstream #211.
//!
//! An UNUSED `let` binding of a `Result` returned by a defn that frees a
//! handle, inside a nested `defn`, miscompiled into a `coll_destroy` of the
//! Result handle — the caller's stack `%esrt` image — which `free()`d a bogus
//! pointer: SIGSEGV at -O3, `double free or corruption` at -O0.
//!
//! The fix gates the ownership pass's `let` insert on `own_flag` (owned
//! storage: String/List), mirroring the `Assign` arm: a Result handle carries
//! freshness for `unwrap`, but is never itself released. This test compiles
//! the fixture with the exact benchmark link command (-O3 -flto), runs it to
//! completion, and asserts the emitted `consume` body has no `coll_destroy`.
//! It also links the same IR at -O0 as the crash companion.

use std::path::Path;
use std::process::Command;

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");

fn build_ll(slot: &str) -> std::path::PathBuf {
    let brievc = env!("CARGO_BIN_EXE_brievc");
    let out_dir = Path::new(PROJECT_ROOT)
        .join("target/briev_unused_result_free")
        .join(slot);
    let _ = std::fs::remove_dir_all(&out_dir);
    std::fs::create_dir_all(&out_dir).unwrap();

    let fixture = Path::new(PROJECT_ROOT).join("tests/tier1/unused_result_free.bv");
    let build = Command::new(brievc)
        .args([
            "build",
            &fixture.to_string_lossy(),
            "--llvm",
            "--out",
            &out_dir.to_string_lossy(),
            "--stdlib-path",
            &format!("{PROJECT_ROOT}/lib/std"),
        ])
        .output()
        .expect("run brievc build");
    assert!(
        build.status.success(),
        "build failed:\n{}",
        String::from_utf8_lossy(&build.stderr)
    );
    out_dir
}

/// The text of a defined function, from `define` to its closing brace.
fn function_text<'a>(ir: &'a str, sig: &str) -> &'a str {
    let start = ir
        .find(sig)
        .and_then(|p| ir[..p].rfind("define "))
        .unwrap_or(0);
    let rest = &ir[start..];
    let end = rest.find("\n}").map(|e| e + 2).unwrap_or(rest.len());
    &rest[..end]
}

fn link_and_run(out_dir: &Path, opt: &[&str]) -> std::process::Output {
    let ll = out_dir.join("unused_result_free.ll");
    let exe = out_dir.join("unused_result_free");
    let runtime = format!("{PROJECT_ROOT}/lib/runtime/briev_rt.c");
    let ll_s = ll.to_string_lossy().to_string();
    let exe_s = exe.to_string_lossy().to_string();
    let mut args: Vec<&str> = opt.to_vec();
    args.push(&ll_s);
    args.push(&runtime);
    args.push("-o");
    args.push(&exe_s);
    let link = Command::new("clang")
        .args(&args)
        .output()
        .expect("run clang");
    assert!(
        link.status.success(),
        "link failed:\n{}",
        String::from_utf8_lossy(&link.stderr)
    );
    Command::new(&exe).output().expect("run fixture")
}

#[test]
fn unused_result_binding_in_nested_defn_does_not_free_stack() {
    let out_dir = build_ll("harness");

    // The Result local must not be released as a collection: `consume` owns
    // nothing, so its body carries no coll_destroy.
    let ir = std::fs::read_to_string(out_dir.join("unused_result_free.ll")).unwrap();
    let consume = function_text(&ir, "@consume(");
    assert!(
        consume.contains("@consume("),
        "consume() missing from the emitted IR"
    );
    assert!(
        !consume.contains("coll_destroy"),
        "an unused Result local was released as a collection (frees the \
         caller's stack image):\n{consume}"
    );

    // Harness-exact pipeline (the LTO lesson): -O3 -flto.
    let run = link_and_run(
        &out_dir,
        &[
            "-O3",
            "-flto",
            "-march=native",
            "-ffast-math",
            "-fdata-sections",
            "-ffunction-sections",
            "-Wl,--gc-sections",
        ],
    );
    let stdout = String::from_utf8_lossy(&run.stdout);
    assert!(
        run.status.success(),
        "fixture crashed at -O3 (rc={:?}):\n{stdout}",
        run.status.code()
    );
    assert_eq!(
        stdout, "unused_result_free=0\n",
        "wrong stdout: {stdout:?}"
    );

    // The -O0 companion: the same defect aborted as "double free or
    // corruption" here, so a nonzero exit pins it too.
    let run0 = link_and_run(&out_dir, &["-O0"]);
    assert!(
        run0.status.success(),
        "fixture crashed at -O0 (rc={:?})",
        run0.status.code()
    );
}
