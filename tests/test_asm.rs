//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

use std::fs;
use std::process::Command;

#[test]
fn inline_asm_transforms_a_runtime_operand() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("asm_round_trip.bv");
    fs::write(
        &source,
        r#"
defn main() [true][term >= 0] -> Int {
    let n: Int = get_env_int!("BRIEV_ASM_INPUT");
    let result: Int = Asm#("raw", "movq $1, $0; addq $$1, $0", n);
    println!(result);
    term 0;
};

node start [beginprogram][true] {
    main();
    endprogram 0;
}
"#,
    )
    .unwrap();

    let mut compiler = Command::new(env!("CARGO_BIN_EXE_brievc"));
    compiler
        .arg("build")
        .arg(&source)
        .arg("--out")
        .arg(dir.path());
    let linked = cfg!(all(target_os = "linux", target_arch = "x86_64"));
    if !linked {
        compiler.args(["--llvm", "--triple", "x86_64-unknown-linux-gnu"]);
    }
    let built = compiler.output().unwrap();
    assert!(built.status.success(), "{built:?}");

    let ir = fs::read_to_string(dir.path().join("asm_round_trip.ll")).unwrap();
    assert!(ir.contains(r#"asm sideeffect "movq $1, $0; addq $$1, $0""#));
    if linked {
        let run = Command::new(dir.path().join("asm_round_trip"))
            .env("BRIEV_ASM_INPUT", "41")
            .output()
            .unwrap();
        assert!(run.status.success(), "{run:?}");
        assert_eq!(run.stdout, b"42\n");
    }
}
