//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use std::fs;
use std::process::Command;

fn check_native(source: &str, expected: &[u8], build_flags: &[&str]) {
    for mode in ["0", "1"] {
        let directory = tempfile::tempdir().unwrap();
        let input = directory.path().join("probe.bv");
        fs::write(&input, source).unwrap();
        let compiled = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .env("BRIEV_HIR_EMIT", mode)
            .arg("build")
            .arg(&input)
            .arg("--out")
            .arg(directory.path())
            .args(build_flags)
            .output()
            .unwrap();
        assert!(compiled.status.success(), "mode {mode}: {compiled:?}");
        let result = Command::new("timeout")
            .args(["15", "prlimit", "--stack=8388608", "--"])
            .arg(directory.path().join("probe"))
            .env("BOUND", "2097152")
            .env("INDEX", "2097151")
            .output()
            .unwrap();
        assert!(result.status.success(), "mode {mode}: {result:?}");
        assert_eq!(result.stdout, expected, "mode {mode}");
    }
}

#[test]
fn global_reads_observe_the_loop_exit_value() {
    check_native(
        r#"
let g: Int = 0;
defn advance(n: Int) -> Int {
    g = 7;
    foreach i in 0..n { g = g + 1; };
    term g;
};
defn main() [true][term >= 0] -> Int {
    let a: Int = advance(0);
    println!(a);
    let b: Int = advance(3);
    println!(b);
    println!(g);
    term 0;
};

node start [beginprogram][true] {
    main();
    endprogram 0;
}
"#,
        b"7\n10\n10\n",
        &[],
    );
}

#[test]
fn large_host_state_survives_an_eight_mib_stack_limit() {
    check_native(
        r#"
let cells: Int[2097152];
defn main() [true][term >= 0] -> Int {
    let n: Int = get_env_int!("BOUND");
    foreach i in 0..n { cells[i] = i + 37; };
    let i: Int = get_env_int!("INDEX");
    println!(cells[i]);
    term 0;
};

node start [beginprogram][true] {
    main();
    endprogram 0;
}
"#,
        b"2097188\n",
        &[],
    );
}

#[test]
fn threaded_safe_mode_has_no_large_state_snapshot_on_stack() {
    check_native(
        r#"
let cells: Int[2097152];
let n: Int = get_env_int!("BOUND");
let index: Int = get_env_int!("INDEX");
let filled: Bool = false;
async on thread 0 node write [!filled][filled] {
    foreach i in 0..n { cells[i] = i + 37; };
    filled = true;
    term;
};
async on thread 0 node read [filled][true] {
    println!(cells[index]);
    endprogram 0;
};
"#,
        b"2097188\n",
        &["--safe"],
    );
}
