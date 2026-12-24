// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! PE-2 end-to-end evidence: interpreter/native agreement and the linked
//! load-count delta under the benchmark link flags.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

fn brievc() -> &'static str {
    env!("CARGO_BIN_EXE_brievc")
}

fn scratch(name: &str) -> PathBuf {
    let dir = common::scratch_root("pe2-effect-consumer").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create PE-2 scratch");
    dir
}

fn run_checked(command: &mut Command, what: &str) -> String {
    let output = command.output().unwrap_or_else(|e| panic!("{what}: {e}"));
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        output.status.success(),
        "{what} failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    stdout
}

fn build_ir(dir: &Path, stem: &str, source: &str) -> String {
    let src = dir.join(format!("{stem}.bv"));
    std::fs::write(&src, source).expect("write fixture");
    let out = dir.join("ir");
    std::fs::create_dir_all(&out).expect("create IR dir");
    let mut cmd = Command::new(brievc());
    cmd.args(["build", "--llvm", "--no-std", "--keep-all-defns", "--out"])
        .arg(&out)
        .arg(&src);
    run_checked(&mut cmd, &format!("compile {stem} to IR"));
    let ll = out.join(format!("{stem}.ll"));
    std::fs::read_to_string(&ll).expect("read emitted IR")
}

fn load_count_in_caller(asm: &str) -> usize {
    let start = asm
        .find("<caller__briev_internal>:")
        .expect("caller__briev_internal symbol must survive the measurement link");
    let block = &asm[start..];
    let end = block.find("\n\n").unwrap_or(block.len());
    block[..end]
        .lines()
        .filter(|line| {
            let source = line.split(',').next().unwrap_or("");
            source.contains('(') && !line.contains("nop")
        })
        .count()
}

#[test]
fn pe2_interpreter_and_native_agree_on_consumed_effect_fixture() {
    let dir = scratch("parity");
    let src = dir.join("parity.bv");
    std::fs::write(
        &src,
        r#"
let a: Int = 0;
let b: Int = 3;

defn write_a() { a = 1; };

defn caller() -> Int {
    let x: Int = b;
    write_a();
    term x + b;
};

test pe2_reuse {
    expect caller() == 6;
};

node run [beginprogram][true] {
    let got: Int = caller();
    endprogram got - 6;
};
"#,
    )
    .expect("write parity fixture");
    let mut cmd = Command::new(brievc());
    cmd.arg("test").arg(&src);
    let stdout = run_checked(&mut cmd, "brievc test parity fixture");
    assert!(
        stdout.contains("TEST pe2_reuse#1 PASS") && stdout.contains("1/1 files passed"),
        "interpreter test block and native program must both pass:\n{stdout}"
    );
}

#[test]
fn pe2_state_load_reuse_removes_load_in_linked_assembly() {
    if Command::new("clang").arg("--version").output().is_err()
        || Command::new("objdump").arg("--version").output().is_err()
    {
        eprintln!("SKIP: clang/objdump not available");
        return;
    }

    let good_src = r#"
let a: Int = 0;
let b: Int = 0;
defn write_a() { a = 1; };
export defn caller() -> Int {
    let x: Int = b;
    write_a();
    term x + b;
};
node run [beginprogram][true] {
    a = 1;
    b = 2;
    endprogram caller();
};
"#;
    let bad_src = r#"
let a: Int = 0;
let b: Int = 0;
defn write_b() { b = 1; };
export defn caller() -> Int {
    let x: Int = b;
    write_b();
    term x + b;
};
node run [beginprogram][true] {
    a = 1;
    b = 2;
    endprogram caller();
};
"#;

    let dir = scratch("linked-asm");
    let mut good = build_ir(&dir, "good", good_src);
    let mut bad = build_ir(&dir, "bad", bad_src);
    // Measurement-only noinline: keep the direct-call boundary visible so the
    // assembly delta names the same call the IR tests pin. `-O3 -flto` below
    // is otherwise the benchmark pipeline's exact command.
    for ir in [&mut good, &mut bad] {
        *ir = ir.replace(
            "attributes #8 = {\n    mustprogress",
            "attributes #8 = {\n    noinline mustprogress",
        );
        if let Some(pos) = ir.find("define void @_start()") {
            let end = ir[pos..]
                .find("\n}\n")
                .map(|offset| pos + offset + 3)
                .unwrap_or(ir.len());
            ir.replace_range(pos..end, "");
        }
    }

    let stub = dir.join("stub.c");
    std::fs::write(
        &stub,
        "#include <stdint.h>\n#include <stdlib.h>\n_Noreturn void __exit(int64_t code) { exit((int)code); }\n",
    )
    .unwrap();
    let keep = dir.join("keep.c");
    std::fs::write(
        &keep,
        r#"#include <stdint.h>
extern int64_t caller(void *state);
static uint64_t state_words[3];
__attribute__((used, noinline, constructor)) static void keep_caller(void) {
    volatile int64_t result = caller(state_words);
    (void)result;
}
"#,
    )
    .unwrap();

    let mut counts = Vec::new();
    for (stem, ir) in [("good", good), ("bad", bad)] {
        let ll = dir.join(format!("{stem}.measure.ll"));
        std::fs::write(&ll, ir).unwrap();
        let bin = dir.join(format!("{stem}.bin"));
        let mut cmd = Command::new("clang");
        cmd.args([
            "-O3",
            "-flto",
            "-march=native",
            "-ffp-contract=off",
            "-fdata-sections",
            "-ffunction-sections",
            "-Wl,--gc-sections",
        ])
        .arg(&ll)
        .arg("lib/runtime/briev_rt.c")
        .arg(&stub)
        .arg(&keep)
        .args(["-lm", "-o"])
        .arg(&bin);
        run_checked(&mut cmd, &format!("link {stem} measurement binary"));
        let asm = run_checked(
            Command::new("objdump")
                .args(["-d", "--no-show-raw-insn"])
                .arg(&bin),
            &format!("disassemble {stem} measurement binary"),
        );
        counts.push(load_count_in_caller(&asm));
    }
    assert_eq!(
        counts,
        vec![1, 2],
        "unrelated write must leave one load; same-field write must reload"
    );
}
