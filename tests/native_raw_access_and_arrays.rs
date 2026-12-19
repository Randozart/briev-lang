//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
#![cfg(all(target_os = "linux", target_arch = "x86_64"))]

use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::process::Command;

fn build(source: &str, mode: &str) -> (tempfile::TempDir, std::process::Output) {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("probe.bv");
    fs::write(&input, source).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .env("BRIEV_HIR_EMIT", mode)
        .arg("build")
        .arg(input)
        .arg("--out")
        .arg(dir.path())
        .output()
        .unwrap();
    (dir, result)
}

#[test]
fn raw_access_uses_exact_runtime_width() {
    let source = r#"
defn load_at(p: Ptr, width: Int) -> Int { term Load#(p, width); };
defn store_at(p: Ptr, value: Int, width: Int) { Store#(p, value, width); };
defn main() [true][term >= 0] -> Int {
    let width: Int = get_env_int!("WIDTH");
    let p: Ptr = Malloc#(16);
    let at: Ptr = PtrAdd#(p, 1);
    Store#(at, 72623859790382856);
    Store#(PtrAdd#(p, 9), 99, 1);
    println!(load_at(at, width));
    store_at(at, -1, width);
    println!(Load#(at as Int));
    println!(Load#(PtrAdd#(p, 9), 1));
    Free#(p);
    term 0;
};

node start [beginprogram][true] {
    main();
    endprogram 0;
}
"#;
    let seed = 0x0102_0304_0506_0708_u64;
    for mode in ["0", "1"] {
        let (dir, compiled) = build(source, mode);
        assert!(compiled.status.success(), "{compiled:?}");
        let mut run = Command::new(dir.path().join("probe"));
        for width in 1..=8 {
            let result = run.env("WIDTH", width.to_string()).output().unwrap();
            let mask = u64::MAX >> (64 - width * 8);
            let expected = format!("{}\n{}\n99\n", seed & mask, (seed | mask) as i64);
            assert!(result.status.success(), "{mode}/{width}: {result:?}");
            assert_eq!(result.stdout, expected.as_bytes(), "{mode}/{width}");
        }
        for width in ["0", "-1", "9"] {
            let result = run.env("WIDTH", width).output().unwrap();
            assert_eq!(
                result.status.signal(),
                Some(4),
                "{mode}/{width}: {result:?}"
            );
        }
    }
}

#[test]
fn atomic_add_returns_the_old_value() {
    let source = r#"
defn main() [true][term >= 0] -> Int {
    let count: Int = 0;
    let location = &count;
    let old = AtomicAdd#(location, 3);
    println!(old);
    println!(AtomicLoad#(location));
    term 0;
}

node start [beginprogram][true] {
    main();
    endprogram 0;
}
"#;
    for mode in ["0", "1"] {
        let (dir, compiled) = build(source, mode);
        assert!(compiled.status.success(), "{mode}: {compiled:?}");
        let result = Command::new(dir.path().join("probe")).output().unwrap();
        assert!(result.status.success(), "{mode}: {result:?}");
        assert_eq!(result.stdout, b"0\n3\n", "{mode}");
    }
}

#[test]
fn invalid_literal_width_is_diagnosed() {
    for mode in ["0", "1"] {
        for call in ["Load#(p, 0)", "Store#(p, 0, 9)", "Load#(p, -1)"] {
            let source = format!(
                "node start [beginprogram][true] {{ let p: Ptr = Malloc#(8); {call}; endprogram 0; }};"
            );
            let (_dir, result) = build(&source, mode);
            assert!(!result.status.success(), "{mode}/{call}: {result:?}");
            assert!(
                String::from_utf8_lossy(&result.stderr).contains("byte width from 1 to 8"),
                "{mode}/{call}: {result:?}"
            );
        }
    }
}

#[test]
fn array_parameter_supports_indexing_and_forwarding_by_value() {
    let source = r#"
let g: Float[8];
defn dot(x: Float[8]) -> Float {
    let s: Float = 0.0;
    foreach i in 0..8 { s = s + x[i] * x[i]; };
    term s;
};
defn forward(x: Float[8]) -> Float { term dot(x); };
defn local_change(x: Float[8]) -> Float {
    x[0] = 9.0;
    term forward(x);
};
defn main() [true][term >= 0] -> Int {
    foreach i in 0..8 { g[i] = (i + 1) as Float; };
    println!(forward(g));
    println!(local_change(g));
    println!(g[0]);
    term 0;
};

node start [beginprogram][true] {
    main();
    endprogram 0;
}
"#;
    for mode in ["0", "1"] {
        let (dir, compiled) = build(source, mode);
        assert!(compiled.status.success(), "{compiled:?}");
        let result = Command::new(dir.path().join("probe")).output().unwrap();
        assert!(result.status.success(), "{result:?}");
        assert_eq!(result.stdout, b"204\n284\n1\n", "{mode}");
    }
}

#[test]
fn named_array_lengths_match_literal_lengths() {
    let source = r#"
const ROWS: Int = 3;
const COLS: Int = ROWS + 2;
let named: Int[ROWS][COLS];
let literal: Int[3][5];
node start [beginprogram][true] {
    let local: Int[COLS];
    println!(literal::Length);
    println!(named::Length);
    println!(local::Length);
    endprogram 0;
}
"#;
    for mode in ["0", "1"] {
        let (dir, compiled) = build(source, mode);
        assert!(compiled.status.success(), "{mode}: {compiled:?}");
        let result = Command::new(dir.path().join("probe")).output().unwrap();
        assert!(result.status.success(), "{mode}: {result:?}");
        assert_eq!(result.stdout, b"15\n15\n5\n", "{mode}");
    }
}

#[test]
fn named_array_dimensions_resolve_in_their_imported_module() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("extents.bv"),
        r#"
const EDGE: Int = 7;
export defn imported_length() -> Int {
    let values: Int[EDGE];
    term values::Length;
}
"#,
    )
    .unwrap();
    let input = dir.path().join("probe.bv");
    fs::write(
        &input,
        r#"
import { imported_length } from "extents.bv";
const EDGE: Int = 3;
let values: Int[EDGE];
println!(values::Length);
println!(imported_length());
"#,
    )
    .unwrap();
    let compiled = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("build")
        .arg(&input)
        .arg("--out")
        .arg(dir.path())
        .output()
        .unwrap();
    assert!(compiled.status.success(), "{compiled:?}");
    let result = Command::new(dir.path().join("probe")).output().unwrap();
    assert!(result.status.success(), "{result:?}");
    assert_eq!(result.stdout, b"3\n7\n");
}
