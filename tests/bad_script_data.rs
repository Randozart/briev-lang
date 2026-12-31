//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! DATA-01. Run linked programs directly so compiler progress cannot mask output.
use briev_compiler::backend::bad;
use std::process::{Command, Stdio};

const LAYOUT: &str = r#"import std.io
data {
    const greeting.utf8z = "こんにちは、世界！\n"
    const wide.utf16le = "😀e\u0301"
    const raw.8[3] = [0b1000010, 0, 0xff]
    const quoted.ascii = "\"//" // keep slashes
    ticks.64 = 42
    vals.32[2] = [0, 0xffffffff]
    align 64 buf.64[2]
}
defn show(x) {
    MOV n, CALL write(greeting.addr, greeting.bytes)
    ADD x, n
    RET x
}
beginprogram
    pin total = R0
    MOV total, 1
    MOV value, CALL show(total)
    CALL write(wide.addr, wide.size)
    CALL write(raw.addr, raw.size)
    CALL write(quoted.addr, quoted.bytes)
    MOV p, vals.addr
    ADD p, 4
    LOAD.32 word, [p]
    STORE.64 [buf.addr], word
    MOV p, buf.addr
    ADD p, 8
    STORE.16 [p], 0xabcd
    LOAD.16 half, [p]
    STORE.32 [p], half
    ADD p, 4
    STORE.8 [p], 255
    CALL write(buf.addr, buf.size)
    LOAD n, [ticks.addr]
    ADD total, value
    ADD total, wide.units
    ADD total, wide.scalars
    ADD total, greeting.size
    ADD total, n
endprogram total"#;

fn run(cpu: &str, src: &str, input: &[u8], output: &[u8], status: i32) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    std::fs::write(path.join("main.bad"), src).unwrap();
    std::fs::create_dir(path.join("assets")).unwrap();
    std::fs::write(
        path.join("assets/arrow.sprite"),
        include_bytes!("../examples/bad/assets/arrow.sprite"),
    )
    .unwrap();
    std::fs::write(path.join("bytes.dat"), (0..=255u8).collect::<Vec<_>>()).unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .current_dir(path)
        .args(["bad", "main.bad", "--target", cpu])
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{cpu}: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    if src == LAYOUT {
        check_symbols(path);
    }
    let mut cmd = Command::new("timeout");
    cmd.arg("6");
    if cpu != std::env::consts::ARCH {
        cmd.arg(format!("qemu-{cpu}"));
    }
    std::fs::write(path.join("input"), input).unwrap();
    let result = cmd
        .current_dir(path)
        .arg("./main")
        .stdin(std::fs::File::open(path.join("input")).unwrap())
        .stdout(Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(status), "{cpu}");
    assert_eq!(result.stdout, output, "{cpu}");
}

fn exercise(cpu: &str) {
    records(cpu);
    packed_outputs(cpu);
    vector_outputs(cpu);
    spill_results(cpu);
    vector_flow_results(cpu);
    counted_arrays(cpu);
    reduction_results(cpu);
    masked_results(cpu);
    comparison_results(cpu);
    threshold_results(cpu);
    broadcast_results(cpu);
    pipeline_results(cpu);
    counted_pipeline_results(cpu);
    many_inputs(cpu);
    run(cpu, &vector_pressure(9), b"", b"", 72);
    run(cpu, &vector_pressure(4), b"", b"", 32);
    let alias = r#"import std.simd
data {
    a.32[9] = [1,2,3,4,5,6,7,8,9]
}
pin out = R0
MOV out, a.addr
ADD out, 4
MUL.8x32 v, [a.addr], [a.addr]
SUB.8x32 v, v, [a.addr]
STORE.8x32 [out], v
LOAD.32 n, a[8]
endprogram n"#;
    run(cpu, alias, b"", b"", 56);
    run(
        cpu,
        include_str!("../examples/bad/runtime-prefetch.bad"),
        b"",
        b"",
        42,
    );
    run(
        cpu,
        include_str!("../examples/bad/cache-hints.bad"),
        b"",
        b"",
        42,
    );
    let capabilities = match cpu {
        "x86_64" => 1,
        "aarch64" => 2,
        _ => 0,
    };
    run(cpu, HINTS, b"", b"", capabilities);
    run(cpu, SYSTEM, b"", b"ok", 42);
    run(cpu, include_str!("../examples/bad/clock.bad"), b"", b"", 0);
    pressure(cpu);
    run(
        cpu,
        "data {\nb.8[32776]\n}\nSTORE.8 [b.addr + 2047], 10\nSTORE.16 [b.addr + 2048], 11\nSTORE.32 [b.addr + 16384], 12\nSTORE [b.addr + 32768], 9\nLOAD.8 x, [b.addr + 2047]\nLOAD.16 y, [b.addr + 2048]\nADD x,y\nLOAD.32 y, [b.addr + 16384]\nADD x,y\nLOAD y, [b.addr + 32768]\nADD x,y\nendprogram x",
        b"",
        b"",
        42,
    );
    run(
        cpu,
        include_str!("../examples/bad/sprite.bad"),
        b"",
        b"",
        60,
    );
    run(
        cpu,
        r#"import std.io
data {
    const raw = embed "bytes.dat"
    const copy = embed "bytes.dat"
}
CALL write(raw.addr, raw.bytes)
MOV i, 255
LOAD.8 last, copy[i]
ADD last, raw.units
ADD last, copy.size
endprogram last"#,
        b"",
        &(0..=255u8).collect::<Vec<_>>(),
        255,
    );
    run(cpu, INDEXED, b"", b"", 42);
    let mut expected = "こんにちは、世界！\n".as_bytes().to_vec();
    expected.extend([61, 216, 0, 222, 101, 0, 1, 3, 66, 0, 255, 34, 47, 47]);
    expected.extend([255, 255, 255, 255, 0, 0, 0, 0, 205, 171, 0, 0, 255, 0, 0, 0]);
    run(cpu, LAYOUT, b"", &expected, 108);
    let upper = include_str!("../examples/bad/upper.bad");
    run(
        cpu,
        upper,
        "aZ\0π!z\n".as_bytes(),
        "AZ\0π!Z\n".as_bytes(),
        0,
    );
    run(cpu, upper, b"", b"", 0);
    let all_bytes: Vec<_> = (0..=255u8).cycle().take(16640).collect();
    run(cpu, upper, &all_bytes, &all_bytes.to_ascii_uppercase(), 0);
}

#[test]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn native_data() {
    exercise("x86_64");
}

#[test]
#[ignore = "requires cross assemblers, linkers and QEMU"]
fn cross_data() {
    exercise("aarch64");
    exercise("riscv64");
    run(
        "aarch64",
        "data {\nx.16 = 42\n}\nLOAD.8 R14, [x.addr]\nLOAD.16 R15, [x.addr]\nADD R14,R15\nendprogram R14",
        b"",
        b"",
        84,
    );
}

#[test]
fn rejects_bad_storage_and_known_out_of_bounds_accesses() {
    for row in [
        "const a.8",
        "a.8 = 256",
        "a.8[2] = [1]",
        "a.8[0]",
        "align 3 a.8",
        "align 8192 a.8",
        "a.8[999999999999]",
        "a.utf8z = \"a\\u0000b\"",
        "a.ascii = \"π\"",
        "a.8\na.16",
        "a.8 = 1,2",
        "a.8 = 0xff; nop",
    ] {
        let src = format!("data {{\n{row}\n}}\nendprogram 0");
        assert!(bad::generate(&src, "x86_64").is_err(), "{row}");
    }
    for op in [
        "STORE.8 [a.addr], 1",
        "LOAD.16 x, [a.addr]",
        "MOV x, a.scalars",
        "MOV x, missing.addr",
        "MOV x, a.len",
        "MOV.32 p, a.addr",
        "CALL read(a.addr,1)",
        "CALL write(a.addr,2)",
        "CALL write(a.addr,b.size)",
        "CALL write(3,1)",
        "INLINE write(a.addr,1)",
    ] {
        let src = format!(
            "import std.io\ndata {{\nconst a.8 = 42\nb.8[2]\n}}\nbeginprogram\n{op}\nendprogram 0"
        );
        assert!(bad::generate(&src, "x86_64").is_err(), "{op}");
    }
}

fn check_symbols(path: &std::path::Path) {
    let out = Command::new("nm").arg(path.join("main")).output().unwrap();
    assert!(out.status.success());
    let symbols = String::from_utf8(out.stdout).unwrap();
    for (name, kind, alignment) in [
        ("buf", "b", 64),
        ("ticks", "d", 8),
        ("greeting", "r", 1),
        ("wide", "r", 2),
        ("vals", "d", 4),
    ] {
        let suffix = format!(" {kind} __bad_data_{name}");
        let line = symbols
            .lines()
            .find(|line| line.ends_with(&suffix))
            .unwrap_or_else(|| panic!("{symbols}"));
        let addr = u64::from_str_radix(line.split_whitespace().next().unwrap(), 16).unwrap();
        assert_eq!(addr % alignment, 0, "{name}");
    }
}

const RECORDS: &str = r#"import std.io
struct Stock {
    aisle.8
    price.32
    quantity.16
}
struct Marker {
    flag.8
}
data {
    align 64 lines: Stock[2]
    single: Marker
    values.32[4]
}
defn lookup(i) {
    LOAD.32 n, lines[i].price
    RET n
}
beginprogram
    STORE.8 single.flag, 7
    LOAD.8 i, single.flag
    SUB i, 6
    STORE.8 lines[0].aisle, 3
    STORE.32 lines[i].price, 0x12345678
    STORE.16 lines[i].quantity, 0xabcd
    MOV p, values.addr
    STORE.32 [p + i * 4 + 8], 9
    LOAD.32 j, values[3]
    MOV n, CALL lookup(i)
    STORE.32 values[i], n
    LOAD.32 m, [values.addr + i * 4]
    STORE.32 values[0], m
    CALL write(lines.addr, lines.size)
    CALL write(values.addr, values.size)
    ADD n, Stock.price.offset, Stock.quantity.offset
    ADD n, Stock.size
    ADD n, Stock.align
    ADD n, lines.stride
    ADD n, lines.align
    ADD n, lines.units
    ADD n, j
endprogram n"#;

fn records(cpu: &str) {
    run(
        cpu,
        include_str!("../examples/bad/inventory.bad"),
        b"",
        b"",
        34,
    );
    let mut image = [0u8; 40];
    image[0] = 3;
    image[16..22].copy_from_slice(&[0x78, 0x56, 0x34, 0x12, 0xcd, 0xab]);
    image[24..32].copy_from_slice(&[0x78, 0x56, 0x34, 0x12, 0x78, 0x56, 0x34, 0x12]);
    image[36] = 9;
    run(cpu, RECORDS, b"", &image, 115);
    run(
        cpu,
        &RECORDS.replace("CALL lookup", "INLINE lookup"),
        b"",
        &image,
        115,
    );
}

#[test]
fn rejects_invalid_layouts_and_accesses() {
    for src in [
        "struct T {\n}",
        "struct T {\nx.8\nx.16\n}",
        "struct T {\nx.24\n}",
        "struct T {\nx.8\n}\nstruct T {\ny.8\n}",
        "data {\nx: Missing\n}",
        "struct T {\nx.64\n}\ndata {\nx: T[99999999]\n}",
        "struct T {\nx.64\n}\ndata {\nT: T\n}",
    ] {
        assert!(
            bad::generate(&format!("{src}\nendprogram 0"), "x86_64").is_err(),
            "{src}"
        );
    }
    for op in [
        "LOAD.32 x, rows[2].id",
        "LOAD.32 x, rows[-1].id",
        "LOAD.16 x, rows[0].id",
        "LOAD.32 x, rows.id",
        "LOAD.32 x, rows[0].missing",
        "STORE.8 frozen[0], 1",
        "STORE.8 [frozen.addr + i], 1",
        "MOV x, Row.missing.offset",
        "LOAD.8 x, [rows.addr + 8]",
        "LOAD.8 x, [rows.addr + i * 3]",
        "LOAD.8 x, frozen[missing]",
        "LOAD.32 x, rows[1].id.extra",
    ] {
        let src = format!(
            "struct Row {{\nid.32\n}}\ndata {{\nrows: Row[2]\nconst frozen.8[1] = [3]\n}}\nMOV i, 0\n{op}\nendprogram 0"
        );
        assert!(bad::generate(&src, "x86_64").is_err(), "{op}");
    }
}

const INDEXED: &str = "data {\nitems.32[4]\n}\nMOV i, 1\nSTORE.32 items[1], 21\nLOAD.32 x, items[i]\nSTORE.32 [items.addr + i * 4 + 8], x\nLOAD.32 i, [items.addr + i * 4 + 8]\nADD i, x\nendprogram i";

#[test]
fn native_address_forms() {
    for (cpu, patterns) in [
        ("x86_64", ["4(%", ",4)", "8(%"]),
        ("aarch64", [", #4]", ", lsl #2]", ", #8]"]),
        ("riscv64", ["4(", "slli", "8("]),
    ] {
        let asm = bad::generate(INDEXED, cpu).unwrap();
        assert!(
            patterns.iter().all(|pattern| asm.contains(pattern)),
            "{cpu} expected {patterns:?} in {asm}"
        );
    }
}

#[test]
fn embedded_file_dependencies() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let src = "data {\nconst a = embed \"file name\"\nconst b = embed \"file name\"\n}\nLOAD.8 x, a[0]\nendprogram x";
    assert!(bad::generate(src, "x86_64").is_err());
    std::fs::write(root.join("main.bad"), src).unwrap();
    for bytes in [[0, 255], [1, 254]] {
        std::fs::write(root.join("file name"), bytes).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .args(["bad", "--portability", "--calls"])
            .arg(root.join("main.bad"))
            .args(["--format", "json"])
            .output()
            .unwrap();
        assert!(result.status.success(), "{:?}", result.stderr);
        let report: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(report["assets"].as_object().unwrap().len(), 1);
        assert_eq!(report["assets"]["file name"]["bytes"], 2);
        assert_eq!(
            report["assets"]["file name"]["blake3"],
            blake3::hash(&bytes).to_hex().as_str()
        );
        let asm = bad::generate_with(src, "x86_64", false, Some(root), true).unwrap();
        assert_eq!(
            asm.matches(&format!("{},{}", bytes[0], bytes[1])).count(),
            2
        );
    }
}

#[test]
fn invalid_embeds() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("src");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(dir.path().join("outside"), b"x").unwrap();
    std::fs::write(root.join("ok"), b"x").unwrap();
    std::fs::File::create(root.join("large"))
        .unwrap()
        .set_len(16 * 1024 * 1024 + 1)
        .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("../outside", root.join("escape")).unwrap();
    let generate = |row: &str, op: &str| {
        bad::generate_with(
            &format!("data {{\n{row}\n}}\n{op}\nendprogram 0"),
            "x86_64",
            false,
            Some(&root),
            true,
        )
    };
    for path in [
        "../outside",
        "escape",
        "missing",
        ".",
        "large",
        root.join("ok").to_str().unwrap(),
    ] {
        assert!(
            generate(&format!("const a = embed {path:?}"), "").is_err(),
            "{path}"
        );
    }
    for row in [
        "a = embed \"ok\"",
        "const a.8 = embed \"ok\"",
        "const a = embed ok",
    ] {
        assert!(generate(row, "").is_err(), "{row}");
    }
    for op in ["STORE.8 a[0], 1", "LOAD.8 x, a[1]", "MOV n, a.scalars"] {
        assert!(generate("const a = embed \"ok\"", op).is_err(), "{op}");
    }
}

fn pressure(cpu: &str) {
    use std::fmt::Write;
    let mut src = String::from("data {\nitems.32[2]\n}\n");
    for i in 0..32 {
        writeln!(src, "MOV val{i}, 1").unwrap();
    }
    src.push_str("MOV base, items.addr\nMOV idx, 1\nMOV v, 10\nSTORE.32 [base + idx * 4], v\nLOAD.32 result, [base + idx * 4]\n");
    for i in 0..32 {
        writeln!(src, "ADD result, val{i}").unwrap();
    }
    src.push_str("endprogram result");
    run(cpu, &src, b"", b"", 42);
}

const SYSTEM: &str = r#"import std.hardware
import std.io
import std.system
data {
    stamp.64[2]
    const ok.ascii = "ok"
}
defn identity() {
    MOV id, CALL getpid()
    RET id
}
beginprogram
    pin keep = R0
    MOV keep, 42
    MOV pid, CALL identity()
    JLE pid, 0, failed
    STORE stamp[0], pid
    fence()
    LOAD seen, stamp[0]
    MOV again, CALL getpid()
    JNE seen, again, failed
    MOV status, CALL monotonic(stamp.addr)
    JNZ status, failed
    LOAD sec, stamp[0]
    LOAD ns, stamp[1]
    JLT sec, 0, failed
    JLT ns, 0, failed
    JGE ns, 1000000000, failed
    CALL write(ok.addr, ok.bytes)
    JMP done
failed:
    MOV keep, 1
done:
endprogram keep"#;

#[test]
fn hardware_barriers_are_inline_and_opt_in() {
    for (cpu, barrier) in [
        ("x86_64", "mfence"),
        ("aarch64", "dsb sy"),
        ("riscv64", "fence iorw, iorw"),
    ] {
        let asm = bad::generate(SYSTEM, cpu).unwrap();
        assert_eq!(asm.matches(barrier).count(), 1, "{asm}");
        let unused =
            bad::generate("import std.system\nimport std.hardware\nendprogram 0", cpu).unwrap();
        assert!(!unused.contains(barrier) && !unused.contains("__bad_fn_"));
        let src = "import std.hardware\nfence()\nendprogram 0";
        let inline = bad::generate(src, cpu).unwrap();
        assert!(inline.contains(barrier) && !inline.contains("__bad_fn_"));
    }
    assert!(bad::generate(SYSTEM, "aarch64-apple-darwin").is_err());
    assert!(
        bad::generate(
            "defn getpid() {\nRET 7\n}\nMOV id, getpid()\nendprogram id",
            "x86_64"
        )
        .is_ok()
    );
}

#[test]
fn library_contract_errors() {
    for op in [
        "CALL monotonic(short.addr)",
        "CALL monotonic(frozen.addr)",
        "CALL monotonic(unaligned.addr)",
        "CALL monotonic(0)",
        "CALL monotonic(short.size)",
        "CALL monotonic()",
        "CALL getpid(1)",
        "INLINE sched_yield()",
        "MOV pid, getpid()",
        "MOV x, fence()",
        "CALL fence()",
        "fence(1)",
    ] {
        let src = format!(
            "import std.system\nimport std.hardware\ndata {{\nshort.64\nconst frozen.64[2] = [1,2]\nunaligned.8[16]\n}}\n{op}\nendprogram 0"
        );
        assert!(bad::generate(&src, "x86_64").is_err(), "{op}");
    }
    for prefix in [
        "import std.system\nimport std.system",
        "import std.hardware\ndefn fence() {\nRET 2\n}",
        "import std.system\ndefn getpid() {\nRET 2\n}",
        "CALL getpid()",
        "fence()",
    ] {
        assert!(
            bad::generate(&format!("{prefix}\nendprogram 0"), "x86_64").is_err(),
            "{prefix}"
        );
    }
}

const HINTS: &str = r#"import std.hardware
data {
    align 64 slots.64[16]
}
HAS reads, PREFETCH.L1
HAS writes, PREFETCH.write
PREFETCH [slots.addr]
PREFETCH.L2 [slots.addr + 64]
PREFETCH.write [slots.addr]
ADD reads,writes
endprogram reads"#;

#[test]
fn hints_follow_target_recipes() {
    for (cpu, expected) in [
        ("x86_64", ["prefetcht0", "prefetcht1", ""]),
        (
            "aarch64",
            ["prfm pldl1keep", "prfm pldl2keep", "prfm pstl1keep"],
        ),
        ("riscv64", ["", "", ""]),
    ] {
        let asm = bad::generate(HINTS, cpu).unwrap();
        let json = bad::call_selection::ledger(HINTS, cpu, "json").unwrap();
        let report: serde_json::Value = serde_json::from_str(&json).unwrap();
        let hints = report["hints"].as_object().unwrap();
        assert_eq!(hints.len(), 5);
        let mut decisions: Vec<_> = hints.values().collect();
        decisions.sort_by_key(|d| d["line"].as_u64().unwrap());
        check_decisions(&asm, &decisions, expected);
        if cpu == "riscv64" {
            let plain = HINTS
                .lines()
                .filter(|l| !l.starts_with("PREFETCH"))
                .collect::<Vec<_>>()
                .join("\n");
            assert_eq!(asm, bad::generate(&plain, cpu).unwrap());
        }
    }
}

fn check_decisions(asm: &str, decisions: &[&serde_json::Value], expected: [&str; 3]) {
    for (row, needle) in decisions[2..].iter().zip(expected) {
        if needle.is_empty() {
            assert_eq!(row["outcome"], "omitted");
            assert!(row["recipe"].is_null());
            continue;
        }
        assert_eq!(row["outcome"], "emitted");
        assert!(row["recipe"].as_str().unwrap().contains(needle));
        assert_eq!(asm.matches(needle).count(), 1, "{asm}");
    }
    assert_eq!(
        asm.lines()
            .filter(|l| l.starts_with("prfm ") || l.starts_with("prefetch"))
            .count(),
        expected.iter().filter(|s| !s.is_empty()).count()
    );
}

#[test]
fn required_hints_and_invalid_omissions() {
    let required = HINTS.replace("PREFETCH.write [", "REQUIRE PREFETCH.write [");
    assert!(bad::generate(&required, "aarch64").is_ok());
    for cpu in ["x86_64", "riscv64"] {
        assert!(
            bad::generate(&required, cpu)
                .unwrap_err()
                .contains("REQUIRE")
        );
    }
    for op in [
        "PREFETCH [missing]",
        "PREFETCH [slots.addr + 128]",
        "PREFETCH [slots.addr + reads * 3]",
        "PREFETCH.write [frozen.addr]",
        "PREFETCH.L3 [slots.addr]",
        "HAS result, PREFETCH.L3",
        "PREFETCH slots.addr",
        "REQUIRE PREFETCH [slots.addr]",
    ] {
        let src = format!(
            "import std.hardware\ndata {{\nslots.64[16]\nconst frozen.64 = 0\n}}\nMOV reads, 1\n{op}\nendprogram 0"
        );
        assert!(bad::generate(&src, "riscv64").is_err(), "{op}");
    }
    assert!(bad::generate(&HINTS.replace("import std.hardware", ""), "x86_64").is_err());
    let strict = "main:\n    prefetchl1 r0\n    ret";
    assert!(
        bad::generate(strict, "x86_64")
            .unwrap()
            .contains("prefetcht0")
    );
    assert!(bad::generate(strict, "riscv64").is_err());
}

const RUNTIME: &str = r#"import std.hardware
data {
    align 64 slots.64[16]
}
defn probe(x) {
    HAS.runtime supported, PREFETCH.write
    DISPATCH PREFETCH.write [slots.addr + x * 8]
    ADD x, supported
    RET x
}
pin saved = R0
MOV saved, 31
MOV result, CALL probe(10)
ADD result, saved
endprogram result
"#;

#[test]
fn explicit_runtime_decisions() {
    for cpu in ["x86_64", "aarch64", "riscv64"] {
        let asm = bad::generate(RUNTIME, cpu).unwrap();
        let json = bad::call_selection::ledger(RUNTIME, cpu, "json").unwrap();
        let report: serde_json::Value = serde_json::from_str(&json).unwrap();
        let hints = report["hints"].as_object().unwrap();
        assert_eq!(hints.len(), 2);
        let baseline = cpu == "aarch64";
        let expected = if baseline { "emitted" } else { "guarded" };
        assert!(hints.values().any(|d| d["outcome"] == expected));
        assert_eq!(
            asm.matches("__bad_fn_runtime.write:").count(),
            usize::from(!baseline)
        );
        let plain = bad::generate(HINTS, cpu).unwrap();
        assert!(!plain.contains("__bad_fn_runtime.write"));
    }
    for op in [
        "HAS.runtime R0, PREFETCH.write",
        "DISPATCH PREFETCH.write [a.addr + 8]",
        "DISPATCH PREFETCH.write [b.addr]",
        "DISPATCH CACHE.flush [a.addr]",
        "HAS.runtime x, PREFETCH.L4",
    ] {
        let src =
            format!("import std.hardware\ndata {{\na.64\nconst b.64 = 0\n}}\n{op}\nendprogram 0");
        assert!(bad::generate(&src, "x86_64").is_err(), "{op}");
    }
}

#[test]
#[ignore = "requires QEMU user-mode and Linux cross-binutils"]
fn runtime_cpu_profiles() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    std::fs::write(path.join("main.bad"), RUNTIME).unwrap();
    let build = |cpu: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .current_dir(path)
            .args(["bad", "main.bad", "--target", cpu])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    build("x86_64");
    model(path, "x86_64", "max,-3dnowprefetch", 41);
    model(path, "x86_64", "max,+3dnowprefetch", 42);
    build("aarch64");
    model(path, "aarch64", "max", 42);
    build("riscv64");
    model(path, "riscv64", "max,zicbop=false", 41);
    // QEMU may implement the instruction before reporting its Linux bit.
    // Substitute only the helper syscall, leaving the guard and exit intact.
    let asm = std::fs::read_to_string(path.join("main.s")).unwrap();
    let (main, helper) = asm.split_once("__bad_fn_runtime.write:").unwrap();
    for (response, want) in [
        ("li t0, 1\nslli t0, t0, 60\nsd t0, 8(sp)\nli a0, 0", 42),
        ("li t0, -1\nsd t0, 0(sp)\nsd t0, 8(sp)\nli a0, 0", 41),
        ("li a0, -38", 41),
    ] {
        let edited = helper.replacen("ecall", response, 1);
        assert_ne!(edited, helper);
        std::fs::write(
            path.join("probe.s"),
            format!("{main}__bad_fn_runtime.write:{edited}"),
        )
        .unwrap();
        assemble_probe(path);
        model(path, "riscv64", "max,zicbop=true", want);
    }
}

fn assemble_probe(path: &std::path::Path) {
    assert!(
        Command::new("riscv64-linux-gnu-as")
            .current_dir(path)
            .args(["probe.s", "-o", "probe.o"])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("riscv64-linux-gnu-ld")
            .current_dir(path)
            .args(["--no-relax", "probe.o", "-o", "main"])
            .status()
            .unwrap()
            .success()
    );
}

fn model(path: &std::path::Path, cpu: &str, model: &str, want: i32) {
    let out = Command::new("timeout")
        .current_dir(path)
        .args(["6", &format!("qemu-{cpu}"), "-cpu", model, "./main"])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(want),
        "{cpu} {model} {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

const PACKED: &str = include_str!("../examples/bad/packed-add.bad");

fn packed_outputs(cpu: &str) {
    run(cpu, PACKED, b"", b"", 42);
    // Write one lane ahead of the left input. A streaming scalar loop
    // or a store before reading the second half would corrupt the result.
    let src = r#"import std.simd
import std.io
data {
    a.32[10] = [1, 0xffffffff, 7, 0x80000000, 13, 17, 19, 23, 29, 31]
    const b.32[8] = [2, 1, 11, 0x80000000, 5, 6, 7, 8]
}
pin keep = R0
MOV keep, 42
MOV out, a.addr
ADD out, 4
DISPATCH ADD.8x32 [out], [a.addr], [b.addr]
CALL write(a.addr, a.size)
endprogram keep"#;
    let bytes = |xs: &[u32]| xs.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>();
    let full = bytes(&[1, 3, 0, 18, 0, 18, 23, 26, 31, 31]);
    run(cpu, src, b"", &full, 42);
    run(cpu, &src.replace("DISPATCH ", ""), b"", &full, 42);
    let half = bytes(&[1, 3, 0, 18, 0, 17, 19, 23, 29, 31]);
    run(cpu, &src.replace("DISPATCH ADD.8", "ADD.4"), b"", &half, 42);
    let query = "import std.simd\nHAS narrow, ADD.4x32\nHAS wide, ADD.8x32\nADD narrow,wide\nendprogram narrow";
    run(cpu, query, b"", b"", i32::from(cpu != "riscv64"));
}

#[test]
fn packed_contracts() {
    for cpu in ["x86_64", "aarch64", "riscv64"] {
        let plain = PACKED.replace("DISPATCH ", "");
        let asm = bad::generate(&plain, cpu).unwrap();
        assert!(!asm.contains("cpuid") && !asm.contains("ymm"));
        let required = PACKED.replace("DISPATCH", "REQUIRE");
        assert!(bad::generate(&required, cpu).is_err());
        assert_eq!(
            bad::generate(&required.replace("8x32", "4x32"), cpu).is_ok(),
            cpu != "riscv64"
        );
        let json = bad::call_selection::ledger(PACKED, cpu, "json").unwrap();
        let report: serde_json::Value = serde_json::from_str(&json).unwrap();
        let rows = report["packed"].as_object().unwrap();
        assert_eq!(rows.len(), 1);
        let row = rows.values().next().unwrap();
        assert_eq!(row["lanes"], 8);
        let expected = match cpu {
            "x86_64" => "AVX2",
            "aarch64" => "NEON",
            _ => "addw",
        };
        assert!(row["recipe"].as_str().unwrap().contains(expected));
    }
    for op in [
        "ADD.4x32 [a.addr], [b.addr], [c.addr]",
        "ADD.4x32 [b.addr], [b.addr], [b.addr]",
        "ADD.8x32 [a.addr], [b.addr], [b.addr]",
        "ADD.4x32 [a.addr], [a.addr], [0]",
        "ADD.4x32 [a.addr], [a.addr], [a.size]",
        "ADD.4x32 [a.addr], [a.addr]",
        "ADD.3x32 [a.addr], [a.addr], [a.addr]",
        "HAS R0, ADD.4x32",
    ] {
        let src = format!(
            "import std.simd\ndata {{\na.32[4]\nconst b.32[4] = [1,2,3,4]\nc.8[16]\n}}\n{op}\nendprogram 0"
        );
        assert!(bad::generate(&src, "x86_64").is_err(), "{op}");
    }
    assert!(bad::generate(&PACKED.replace("import std.simd", ""), "x86_64").is_err());
}

#[test]
#[ignore = "requires QEMU x86 user mode"]
fn packed_runtime_profiles() {
    for op in ["ADD", "SUB", "MUL", "AND", "OR", "XOR"] {
        packed_model(op);
    }
}

fn packed_model(op: &str) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let src = PACKED
        .replace("DISPATCH", "HAS.runtime wide, ADD.8x32\nDISPATCH")
        .replace("ADD.8x32", &format!("{op}.8x32"))
        .replace("endprogram last", "ADD last, wide\nendprogram last");
    std::fs::write(path.join("main.bad"), src).unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .current_dir(path)
        .args(["bad", "main.bad", "--target", "x86_64"])
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let expected = lane(op, 19, 23).wrapping_add(lane(op, u32::MAX, 1)) as u8;
    model(path, "x86_64", "max,-avx2", expected.into());
    model(path, "x86_64", "max,-xsave", expected.into());
    model(path, "x86_64", "max,+avx2", expected.wrapping_add(1).into());
}

fn vector_outputs(cpu: &str) {
    run(
        cpu,
        include_str!("../examples/bad/vector-values.bad"),
        b"",
        b"",
        42,
    );
    let src = r#"import std.simd
import std.io
data {
    a.32[8] = [1, 0xffffffff, 7, 0x80000000, 13, 17, 19, 23]
    const b.32[8] = [2, 3, 11, 0x80000000, 5, 6, 7, 8]
}
defn disturb() {
    LOAD.4x32 saved, [b.addr]
    RET 2
}
beginprogram
    LOAD.W saved, [a.addr]
    STORE.32 [a.addr], 99
    MOV n, CALL disturb()
again:
    SUB n, 1
    JGE n, 1, again
    DISPATCH OP.W saved, saved, [b.addr]
    STORE.W [a.addr], saved
    CALL write(a.addr, a.size)
endprogram n"#;
    for op in ["ADD", "SUB", "MUL", "AND", "OR", "XOR"] {
        vector_case(cpu, src, op, 4);
        vector_case(cpu, src, op, 8);
    }
}

fn vector_case(cpu: &str, src: &str, op: &str, lanes: usize) {
    let a = [1u32, u32::MAX, 7, 0x80000000, 13, 17, 19, 23];
    let b = [2, 3, 11, 0x80000000, 5, 6, 7, 8];
    let program = src.replace(".W", &format!(".{lanes}x32")).replace("OP", op);
    let mut expected = a;
    expected[..lanes]
        .iter_mut()
        .zip(b)
        .for_each(|(x, y)| *x = lane(op, *x, y));
    let bytes = expected
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    run(cpu, &program, b"", &bytes, 0);
    // Compare every lane of a closed computation with the version
    // interrupted by a call, scalar mutation and loop above.
    let (head, tail) = program.split_once("    STORE.32 [a.addr], 99").unwrap();
    let (_, compute) = tail.split_once("DISPATCH ").unwrap();
    let fused = format!("{head}{}", compute.replace("endprogram n", "endprogram 0"));
    run(cpu, &fused, b"", &bytes, 0);
    if cpu == "x86_64" && lanes == 8 {
        run(cpu, &program.replace("DISPATCH ", ""), b"", &bytes, 0);
    }
}

fn lane(op: &str, a: u32, b: u32) -> u32 {
    match op {
        "ADD" => a.wrapping_add(b),
        "SUB" => a.wrapping_sub(b),
        "MUL" => a.wrapping_mul(b),
        "AND" => a & b,
        "OR" => a | b,
        "XOR" => a ^ b,
        _ => unreachable!(),
    }
}

#[test]
fn vector_contracts() {
    for op in [
        "XOR.4x32 x, x, [a.addr]",
        "LOAD.4x32 x, [a.addr]\nSTORE.8x32 [a.addr], x",
        "LOAD.8x32 x, [b.addr]",
        "LOAD.8x32 x, [a.addr]\nSTORE.8x32 [c.addr], x",
        "LOAD.4x32 x, [a.addr]\nSTORE.4x32 [b.addr], x",
        "LOAD.4x32 R0, [a.addr]",
        "HAS x, STORE.4x32",
        "DISPATCH LOAD.4x32 x, [a.addr]",
        "MOV n, 1\nJGE n, 1, done\nLOAD.4x32 x, [a.addr]\ndone:\nSTORE.4x32 [a.addr], x",
    ] {
        let src = format!(
            "import std.simd\ndata {{\na.32[8]\nconst b.32[4] = [1,2,3,4]\nc.32[4]\n}}\n{op}\nendprogram 0"
        );
        assert!(bad::generate(&src, "x86_64").is_err(), "{op}");
    }
    let example = include_str!("../examples/bad/vector-values.bad");
    let required = example.replace("MUL.", "REQUIRE MUL.");
    for cpu in ["x86_64", "aarch64", "riscv64"] {
        assert_eq!(bad::generate(&required, cpu).is_ok(), cpu == "aarch64");
        let json = bad::call_selection::ledger(example, cpu, "json").unwrap();
        let report: serde_json::Value = serde_json::from_str(&json).unwrap();
        let rows = report["packed"].as_object().unwrap();
        assert_eq!(rows.len(), 4);
        assert!(rows.values().any(|r| r["operation"] == "MUL"));
    }
}

#[test]
fn vector_register_allocation() {
    let src = include_str!("../examples/bad/vector-values.bad");
    for cpu in ["x86_64", "aarch64", "riscv64"] {
        let asm = bad::generate(src, cpu).unwrap();
        let ledger = bad::call_selection::ledger(src, cpu, "json").unwrap();
        if cpu == "riscv64" {
            assert!(asm.contains("__bad_vector.") && !ledger.contains("register run"));
            continue;
        }
        let call = if cpu == "x86_64" { "call " } else { "bl " };
        assert_eq!(
            asm.lines().filter(|l| l.trim().starts_with(call)).count(),
            1
        );
        assert!(!asm.contains("__bad_vector."));
        assert!(ledger.contains(if cpu == "x86_64" { "← XMM" } else { "← V" }));
        let gap = src.replace("SUB.4x32", "MOV n, 0\nSUB.4x32");
        assert!(!bad::generate(&gap, cpu).unwrap().contains("__bad_vector."));
        let barrier = gap.replace("MOV n, 0", "LOAD.32 n, samples[0]");
        assert!(
            bad::generate(&barrier, cpu)
                .unwrap()
                .contains("__bad_vector.")
        );
        let pressure = vector_pressure(9);
        let asm = bad::generate(&pressure, cpu).unwrap();
        assert!(!asm.contains("__bad_vector."));
        let report = bad::call_selection::ledger(&pressure, cpu, "json").unwrap();
        assert!(report.contains("spill ") && report.contains("reload "));
        assert!(!report.contains("spill v0 via"));
        let repeated = src.replace(
            "SUB.4x32",
            &("ADD.4x32 scaled, scaled, original\n".repeat(36) + "SUB.4x32"),
        );
        assert!(
            !bad::generate(&repeated, cpu)
                .unwrap()
                .contains("__bad_vector.")
        );
    }
}

fn vector_pressure(count: usize) -> String {
    let mut s = String::from("import std.simd\ndata {\na.32[8] = [1,2,3,4,5,6,7,8]\n}\n");
    for i in 0..count {
        s += &format!("LOAD.8x32 v{i}, [a.addr]\n");
    }
    for i in 1..count {
        s += &format!("ADD.8x32 v0, v0, v{i}\n");
    }
    s + "STORE.8x32 [a.addr], v0\nLOAD.32 n, a[7]\nendprogram n"
}

// Distinct snapshots make a swapped slot or stale half observable.
fn spill_results(cpu: &str) {
    spill_width(cpu, 4);
    spill_width(cpu, 8);
    run(cpu, POINTER_GAP, b"", b"", 7);
}

fn spill_width(cpu: &str, lanes: usize) {
    let mut src = String::from(
        "import std.simd\nimport std.io\ndata {\na.32[8] = [1,2,3,4,5,6,7,8]\n}\nMOV count, 3\nLOAD.W base, [a.addr]\n",
    );
    src += "ADD.W v0, base, base\n";
    for i in 1..18 {
        src += &format!("ADD.W v{i}, v{}, base\n", i - 1);
    }
    src += "MUL count, 5\nSUB count, 2\nMUL.W v17, v17, v16\n";
    for i in 0..17 {
        src += &format!("SUB.W v17, v17, v{i}\n");
    }
    src += "STORE.W [a.addr], v17\nCALL write(a.addr, a.size)\nendprogram count";
    let src = src.replace(".W", &format!(".{lanes}x32"));
    let expected = (1..=8u32)
        .map(|x| {
            if x <= lanes as u32 {
                19 * 18 * x * x - 170 * x
            } else {
                x
            }
        })
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    run(cpu, &src, b"", &expected, 13);
}

const POINTER_GAP: &str = r#"import std.simd
data {
a.32[5] = [7,2,3,4,5]
}
MOV p, a.addr
LOAD.4x32 x, [p]
ADD p, 4
STORE.4x32 [p], x
LOAD.32 n, a[1]
endprogram n"#;

#[test]
fn vector_gap_dependencies() {
    check_gap("x86_64");
    check_gap("aarch64");
}

fn check_gap(cpu: &str) {
    assert!(
        bad::generate(POINTER_GAP, cpu)
            .unwrap()
            .contains("__bad_vector.")
    );
    let invalid = POINTER_GAP.replace("ADD p, 4", "ADD count, 1");
    assert!(bad::generate(&invalid, cpu).is_err());
    let src = include_str!("../examples/bad/vector-values.bad");
    for gap in [
        "MOV n, unknown",
        "ADD n, 1",
        "MOV.7 n, 0",
        "MUL n, missing, 1",
    ] {
        assert!(bad::generate(&src.replace("SUB.4x32", &format!("{gap}\nSUB.4x32")), cpu).is_err());
    }
}

const VECTOR_LOOP: &str = include_str!("../examples/bad/vector-loop.bad");
const VECTOR_JOIN: &str = r#"import std.simd
import std.io
data {
a.32[8] = [1,2,3,4,5,6,7,8]
b.32[8] = [12,22,32,42,52,62,72,82]
}
MOV flag, 0
LOAD.8x32 base, [b.addr]
JZ flag, zero
LOAD.8x32 x, [a.addr]
JMP join
zero:
SUB.8x32 x, base, [a.addr]
join:
SUB.8x32 x, base, x
MUL.8x32 x, x, x
STORE.8x32 [a.addr], x
CALL write(a.addr, a.size)
endprogram flag"#;

fn vector_flow_results(cpu: &str) {
    run(cpu, VECTOR_LOOP, b"", b"", 42);
    run(cpu, ADDRESS_SPLIT, b"", b"", 42);
    for lanes in [4, 8] {
        let src = flow_pressure(lanes);
        // The second iteration must see the first update to every spilled value.
        let expected = (1..=8u32)
            .map(|x| if x <= lanes { x * 248 } else { x })
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        run(cpu, &src, b"", &expected, 0);
    }
    run(
        cpu,
        &VECTOR_LOOP.replace("ticks, 3", "ticks, 0"),
        b"",
        b"",
        12,
    );
    run(
        cpu,
        &VECTOR_LOOP.replace("ticks, 3", "ticks, 1"),
        b"",
        b"",
        22,
    );
    for flag in [0, 1] {
        let src = VECTOR_JOIN.replace("flag, 0", &format!("flag, {flag}"));
        let bytes = (1..=8u32)
            .map(|x| if flag == 0 { x } else { 9 * x + 2 })
            .flat_map(|x| (x * x).to_le_bytes())
            .collect::<Vec<_>>();
        run(cpu, &src, b"", &bytes, flag);
    }
}

#[test]
fn vector_control_contracts() {
    for cpu in ["x86_64", "aarch64", "riscv64"] {
        let asm = bad::generate(VECTOR_LOOP, cpu).unwrap();
        assert_eq!(asm.contains("__bad_vector."), cpu == "riscv64");
        let ledger = bad::call_selection::ledger(VECTOR_LOOP, cpu, "json").unwrap();
        assert_eq!(ledger.contains("fixed store"), cpu != "riscv64");
        let join = bad::generate(VECTOR_JOIN, cpu).unwrap();
        assert_eq!(join.contains("__bad_vector."), cpu == "riscv64");
        let missing = VECTOR_JOIN.replace("LOAD.8x32 x, [a.addr]", "MOV dummy, 0");
        assert!(
            bad::generate(&missing, cpu)
                .unwrap_err()
                .contains("undefined vector")
        );
        let skip = VECTOR_LOOP.replace(
            "LOAD.4x32 position, [positions.addr]",
            "JZ ticks, done\nLOAD.4x32 position, [positions.addr]",
        );
        assert!(bad::generate(&skip, cpu).is_err());
        let called = VECTOR_LOOP
            .replace("MOV ticks, 3", "defn tick() {\nRET 1\n}\nMOV ticks, 3")
            .replace("SUB ticks, 1", "MOV step, CALL tick()\nSUB ticks, step");
        assert!(
            bad::generate(&called, cpu)
                .unwrap()
                .contains("__bad_vector.")
        );
    }
}

#[test]
fn vector_edges_keep_fallbacks() {
    let pressure =
        vector_pressure(9).replace("ADD.8x32 v0, v0, v1\n", "join:\nADD.8x32 v0, v0, v1\n");
    let tail = VECTOR_JOIN.replace("endprogram flag", "JNZ flag, join\nendprogram flag");
    for cpu in ["x86_64", "aarch64"] {
        let asm = bad::generate(&pressure, cpu).unwrap();
        let spilled = asm
            .lines()
            .filter(|l| l.starts_with("__bad_vector."))
            .count();
        assert!((1..9).contains(&spilled), "{cpu}: {spilled}");
        assert!(bad::generate(&tail, cpu).unwrap().contains("__bad_vector."));
    }
}

// Values v0..v18 contain 2x..20x. Revisit the loop with all names live.
fn flow_pressure(lanes: u32) -> String {
    let mut s = String::from(
        "import std.simd\nimport std.io\ndata {\na.32[8] = [1,2,3,4,5,6,7,8]\n}\nMOV n, 2\nLOAD.W base, [a.addr]\nADD.W v0, base, base\n",
    );
    for i in 1..19 {
        s += &format!("ADD.W v{i}, base, v{}\n", i - 1);
    }
    s += "again:\n";
    for i in 0..19 {
        s += &format!("ADD.W v{i}, base, v{i}\n");
    }
    s += "ADD.W total, base, v0\n";
    for i in 1..19 {
        s += &format!("ADD.W total, total, v{i}\n");
    }
    s +=
        "SUB n, 1\nJNZ n, again\nSTORE.W [a.addr], total\nCALL write(a.addr, a.size)\nendprogram n";
    s.replace(".W", &format!(".{lanes}x32"))
}

const ADDRESS_SPLIT: &str = r#"import std.simd
data {
a.32[4] = [1,2,3,4]
b.32[4] = [5,3,4,5]
c.32[4] = [5,6,7,8]
d.32[4] = [6,7,8,9]
}
MOV n, 1
again:
LOAD.4x32 x, [a.addr]
ADD.4x32 x, x, [b.addr]
STORE.4x32 [c.addr], x
MUL.4x32 x, [c.addr], [d.addr]
ADD.4x32 x, x, [d.addr]
SUB n, 1
JNZ n, again
STORE.4x32 [a.addr], x
LOAD.32 result, a[0]
endprogram result"#;

#[test]
fn vector_block_boundaries() {
    for cpu in ["x86_64", "aarch64"] {
        let call = if cpu == "x86_64" { "call " } else { "bl " };
        let count = |src: &str| {
            bad::generate(src, cpu)
                .unwrap()
                .lines()
                .filter(|l| l.trim().starts_with(call))
                .count()
        };
        assert_eq!(count(VECTOR_LOOP), 3);
        assert_eq!(count(ADDRESS_SPLIT), 3);
        let before_write =
            ADDRESS_SPLIT.replace("LOAD.4x32 x, [a.addr]", "ADD.4x32 x, x, [a.addr]");
        assert!(
            bad::generate(&before_write, cpu)
                .unwrap_err()
                .contains("undefined vector")
        );
        let report = bad::call_selection::ledger(&flow_pressure(8), cpu, "json").unwrap();
        assert!(report.contains("spill ") && report.contains("reload "));
    }
}

const TAIL: &str = include_str!("../examples/bad/vector-tail.bad");
fn counted_arrays(cpu: &str) {
    run(cpu, TAIL, b"", b"", 42);
    let mut src = String::from(
        "import std.simd\nimport std.io\ndata {\na.32[10] = [1,2,3,4,5,6,7,8,9,10]\nconst b.32[10] = [2,3,5,7,11,13,17,19,23,29]\n}\npin keep = R0\nMOV keep, 42\n",
    );
    let mut a = [1u32, 2, 3, 4, 5, 6, 7, 8, 9, 10];
    let b = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29];
    let mut expected = Vec::new();
    for (op, n) in [
        ("ADD", 0),
        ("SUB", 1),
        ("OR", 3),
        ("AND", 4),
        ("MUL", 5),
        ("XOR", 7),
        ("SUB", 8),
        ("ADD", 9),
        ("MUL", 10),
    ] {
        src += &format!(
            "MOV n, {n}\n{op}.nx32 [a.addr], [a.addr], [b.addr], n\nCALL write(a.addr, a.size)\n"
        );
        a[..n]
            .iter_mut()
            .zip(b)
            .for_each(|(x, y)| *x = lane(op, *x, y));
        expected.extend(a.into_iter().flat_map(u32::to_le_bytes));
    }
    src += "endprogram keep";
    run(cpu, &src, b"", &expected, 42);
    // Each new sum becomes the next input. Snapshotting four lanes would
    // change the answer. Count and pointers are all symbolic registers.
    let overlap = r#"import std.simd
data {
a.32[8] = [1,2,3,4,5,6,7,8]
}
MOV p, a.addr
ADD q, p, 4
MOV n, 7
ADD.nx32 [q], [p], [q], n
LOAD.32 result, a[7]
endprogram result"#;
    run(cpu, overlap, b"", b"", 36);
}

#[test]
fn counted_array_contracts() {
    for cpu in ["x86_64", "aarch64", "riscv64"] {
        let json = bad::call_selection::ledger(TAIL, cpu, "json").unwrap();
        let data: serde_json::Value = serde_json::from_str(&json).unwrap();
        let row = data["packed"].as_object().unwrap().values().next().unwrap();
        assert_eq!(row["count"], "count");
        assert_eq!(row["lanes"], if cpu == "riscv64" { 1 } else { 4 });
        assert!(
            bad::call_selection::ledger(TAIL, cpu, "markdown")
                .unwrap()
                .contains("ADD.nx32")
        );
    }
    for bad_operand in [
        "-1",
        "8",
        "positions.size",
        "positions.addr",
        "missing",
        "0xffffffffffffffff",
        "",
    ] {
        let src = TAIL.replace("], count", &format!("], {bad_operand}"));
        assert!(bad::generate(&src, "x86_64").is_err(), "{bad_operand}");
    }
    for op in ["REQUIRE ADD", "DISPATCH ADD", "LOAD", "STORE"] {
        assert!(
            bad::generate(&TAIL.replace("ADD.nx32", &format!("{op}.nx32")), "x86_64").is_err(),
            "{op}"
        );
    }
    assert!(
        bad::generate(
            &TAIL.replace("[positions.addr],", "[speeds.addr],"),
            "x86_64"
        )
        .is_err()
    );
}

#[test]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn counted_array_runtime_limit() {
    use std::os::unix::process::ExitStatusExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    // Only the second source is too short. A check on the destination
    // alone would let this run and return normally.
    let src = TAIL
        .replace("positions.units", "7")
        .replace("speeds.32[7]", "speeds.32[6]")
        .replace("12, 30]", "12]");
    std::fs::write(path.join("main.bad"), src).unwrap();
    let built = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .current_dir(path)
        .args(["bad", "main.bad", "--target", "x86_64"])
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "{}",
        String::from_utf8_lossy(&built.stderr)
    );
    let out = Command::new("timeout")
        .current_dir(path)
        .args(["6", "./main"])
        .output()
        .unwrap();
    assert_eq!(out.status.signal(), Some(4), "expected SIGILL from UD2");
}

const REDUCE: &str = include_str!("../examples/bad/vector-reduce.bad");

fn reduction_results(cpu: &str) {
    run(cpu, REDUCE, b"", b"", 42);
    for (op, identity) in [
        ("ADD", 0),
        ("MUL", 1),
        ("AND", u32::MAX),
        ("OR", 0),
        ("XOR", 0),
    ] {
        reduction_prefixes(cpu, op, identity);
    }
}

fn reduction_prefixes(cpu: &str, op: &str, identity: u32) {
    // Compare all eight bytes, including zero extension after a wrapping
    // multiply. Reuse the count as the result and keep a pin live across calls.
    let values = [0xffff_fffd, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41u32];
    let mut src = format!(
        "import std.simd\nimport std.io\ndata {{\nconst a.32[13] = {values:?}\nout.64\n}}\npin keep = R0\nMOV keep, 42\nMOV p, a.addr\n"
    );
    let mut expected = u64::from(identity).to_le_bytes().to_vec();
    let mut value = identity;
    for &element in &values {
        value = lane(op, value, element);
        expected.extend(u64::from(value).to_le_bytes());
    }
    for n in 0..=values.len() {
        src += &format!(
            "MOV n, {n}\nREDUCE.{op}.nx32 n, [p], n\nSTORE.64 [out.addr], n\nCALL write(out.addr, out.size)\n"
        );
    }
    src += "endprogram keep";
    run(cpu, &src, b"", &expected, 42);
}

#[test]
fn reduction_contracts() {
    for cpu in ["x86_64", "aarch64", "riscv64"] {
        let json = bad::call_selection::ledger(REDUCE, cpu, "json").unwrap();
        let data: serde_json::Value = serde_json::from_str(&json).unwrap();
        let row = data["packed"].as_object().unwrap().values().next().unwrap();
        assert_eq!(row["count"], "crates.units");
        assert_eq!(row["request"], "reduction");
        assert_eq!(row["lanes"], if cpu == "riscv64" { 1 } else { 4 });
        assert!(
            bad::call_selection::ledger(REDUCE, cpu, "markdown")
                .unwrap()
                .contains("REDUCE.ADD.nx32")
        );
    }
    for (from, to) in [
        ("crates.units", "8"),
        ("crates.units", "-1"),
        ("crates.units", "crates.addr"),
        ("[crates.addr]", "crates.addr"),
        ("total", "r0"),
        ("total", "[crates.addr]"),
        ("ADD", "SUB"),
        ("ADD", "LOAD"),
        ("nx32", "4x32"),
        ("REDUCE", "REQUIRE REDUCE"),
        (", crates.units", ""),
        ("import std.simd", ""),
    ] {
        assert!(
            bad::generate(&REDUCE.replace(from, to), "x86_64").is_err(),
            "{from} -> {to}"
        );
    }
}

const MASK: &str = include_str!("../examples/bad/vector-mask.bad");

fn masked_results(cpu: &str) {
    run(cpu, MASK, b"", b"", 42);
    let mut src = String::from(
        "import std.simd\nimport std.io\ndata {\na.32[15] = [1,2,3,4,5,6,7,8,9,10,11,12,13,14,15]\nconst b.32[15] = [2,3,5,7,11,13,17,19,23,29,31,37,41,43,47]\nconst flags.32[15] = [0,0,0,0,2,0,2147483648,0,1,2,3,4,0,1,0]\n}\npin keep = R0\nMOV keep, 42\nMOV maskPtr, flags.addr\n",
    );
    let mut a = [1u32, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15];
    let b = [2, 3, 5, 7, 11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47];
    let mut expected = Vec::new();
    for op in ["ADD", "SUB", "MUL", "AND", "OR", "XOR"] {
        src += &format!(
            "MOV n, 15\nMASK.{op}.nx32 [a.addr], [a.addr], [b.addr], [maskPtr], n\nCALL write(a.addr, a.size)\n"
        );
        a.iter_mut().zip(b).enumerate().for_each(|(i, (x, y))| {
            if matches!(i, 4 | 6 | 8..=11 | 13) {
                *x = lane(op, *x, y);
            }
        });
        expected.extend(a.into_iter().flat_map(u32::to_le_bytes));
    }
    src += "endprogram keep";
    run(cpu, &src, b"", &expected, 42);

    // A load-and-blend implementation faults on these inactive lanes.
    let inactive = r#"import std.simd
data {
const off.32[7] = [0,0,0,0,0,0,0]
}
MOV p, 0
MASK.ADD.nx32 [p], [p], [p], [off.addr], 7
MASK.ADD.nx32 [p], [p], [p], [p], 0
endprogram 42"#;
    run(cpu, inactive, b"", b"", 42);

    // Writing 1 enables the next lane. Snapshotting the mask would skip it.
    let overlap = r#"import std.simd
data {
flags.32[9] = [1,0,0,0,0,0,0,0,0]
const ones.32[8] = [1,1,1,1,1,1,1,1]
}
MOV p, flags.addr
ADD q, p, 4
MASK.OR.nx32 [q], [ones.addr], [ones.addr], [p], 8
LOAD.32 last, flags[8]
endprogram last"#;
    run(cpu, overlap, b"", b"", 1);
}

#[test]
fn masked_array_contracts() {
    for cpu in ["x86_64", "aarch64", "riscv64"] {
        let report = bad::call_selection::ledger(MASK, cpu, "json").unwrap();
        let data: serde_json::Value = serde_json::from_str(&report).unwrap();
        let row = data["packed"].as_object().unwrap().values().next().unwrap();
        assert_eq!(row["count"], "positions.units");
        assert_eq!(row["request"], "masked");
        assert_eq!(row["operation"], "MASK.ADD");
        assert!(row["recipe"].as_str().unwrap().contains("[green.addr]"));
        assert!(
            bad::call_selection::ledger(MASK, cpu, "markdown")
                .unwrap()
                .contains("MASK.ADD.nx32")
        );
    }
    let short = MASK
        .replace("green.32[7]", "green.32[6]")
        .replace("0, 1, 1]", "0, 1]");
    assert!(bad::generate(&short.replace("positions.units", "6"), "x86_64").is_ok());
    assert!(
        bad::generate(&short, "x86_64")
            .unwrap_err()
            .to_string()
            .contains("0 through 6")
    );
    for (from, to) in [
        ("[green.addr], ", ""),
        ("[green.addr]", "green.addr"),
        ("green.32", "green.8"),
        ("MASK.ADD", "MASK.LOAD"),
        ("MASK.ADD", "MASK.STORE"),
        ("MASK.ADD", "DISPATCH MASK.ADD"),
        ("nx32", "4x32"),
        ("positions.units", "-1"),
        ("positions.units", "green.addr"),
        ("[positions.addr]", "[green.addr]"),
        ("import std.simd", ""),
    ] {
        assert!(
            bad::generate(&MASK.replace(from, to), "x86_64").is_err(),
            "{from} -> {to}"
        );
    }
}

const COMPARE: &str = include_str!("../examples/bad/vector-compare.bad");

fn comparison_results(cpu: &str) {
    run(cpu, COMPARE, b"", b"", 42);
    // Signed and unsigned order disagree across bit 31. Repeat equal
    // and unequal pairs in the scalar tail, checking every output bit.
    let a = [
        0u32,
        1,
        u32::MAX,
        1 << 31,
        0x7fff_ffff,
        4,
        5,
        0,
        u32::MAX,
        0,
        1 << 31,
    ];
    let b = [
        0u32,
        0,
        1,
        0x7fff_ffff,
        1 << 31,
        5,
        4,
        1,
        u32::MAX,
        1 << 31,
        1,
    ];
    let mut src = format!(
        "import std.simd\nimport std.io\ndata {{\nconst a.32[11] = {a:?}\nconst b.32[11] = {b:?}\nout.32[11]\n}}\nMOV n, a.units\nMOV p, a.addr\n"
    );
    let mut expected = Vec::new();
    for cc in ["EQ", "NE", "LT", "LE", "GT", "GE", "LO", "LS", "HI", "HS"] {
        src += &format!(
            "CMP.{cc}.nx32 [out.addr], [p], [b.addr], n\nCALL write(out.addr, out.size)\n"
        );
        expected.extend(a.into_iter().zip(b).flat_map(|(x, y)| {
            let (sx, sy) = (x as i32, y as i32);
            let yes = match cc {
                "EQ" => x == y,
                "NE" => x != y,
                "LT" => sx < sy,
                "LE" => sx <= sy,
                "GT" => sx > sy,
                "GE" => sx >= sy,
                "LO" => x < y,
                "LS" => x <= y,
                "HI" => x > y,
                "HS" => x >= y,
                _ => panic!("missing condition {cc}"),
            };
            if yes { [255; 4] } else { [0; 4] }
        }));
    }
    src += "endprogram 0";
    run(cpu, &src, b"", &expected, 0);
}

#[test]
fn comparison_contracts() {
    for cpu in ["x86_64", "aarch64", "riscv64"] {
        let report = bad::call_selection::ledger(COMPARE, cpu, "json").unwrap();
        let data: serde_json::Value = serde_json::from_str(&report).unwrap();
        let rows = data["packed"].as_object().unwrap();
        assert_eq!(rows.len(), 2);
        let row = rows
            .values()
            .find(|r| r["request"] == "comparison")
            .unwrap();
        assert_eq!(row["count"], "speed.units");
        assert_eq!(row["operation"], "CMP.GT");
        assert_eq!(row["lanes"], if cpu == "riscv64" { 1 } else { 4 });
        assert!(row["recipe"].as_str().unwrap().contains("0xffffffff"));
        assert!(
            bad::call_selection::ledger(COMPARE, cpu, "markdown")
                .unwrap()
                .contains("CMP.GT.nx32")
        );
    }
    for (from, to) in [
        ("CMP.GT", "CMP.ADD"),
        ("CMP.GT", "GT"),
        ("CMP.GT", "MASK.GT"),
        ("CMP.GT", "REQUIRE CMP.GT"),
        ("CMP.GT.nx32", "CMP.GT.4x32"),
        ("[fast.addr]", "[limit.addr]"),
        ("[limit.addr], ", ""),
        ("speed.units", "8"),
        ("[limit.addr]", "limit.addr"),
        ("[limit.addr]", "4294967296"),
        ("[limit.addr]", "-2147483649"),
        ("[limit.addr]", "missing"),
        ("[speed.addr]", "5"),
        ("import std.simd", ""),
    ] {
        assert!(
            bad::generate(&COMPARE.replacen(from, to, 1), "x86_64").is_err(),
            "{from} -> {to}"
        );
    }
}

const THRESHOLD: &str = include_str!("../examples/bad/vector-threshold.bad");

fn threshold_results(cpu: &str) {
    run(cpu, THRESHOLD, b"", b"", 42);
    // Mix array and scalar calls to the same predicate. The register
    // deliberately has high bits that do not belong to the lane.
    let mut src = String::from(
        "import std.simd\nimport std.io\ndata {\nconst a.32[10] = [0,1,2147483647,2147483648,4294967295,3,2147483648,9,2147483648,0]\nconst b.32[10] = [2147483648,2147483648,2147483648,2147483648,2147483648,2147483648,2147483648,2147483648,2147483648,2147483648]\nout.32[10]\n}\npin threshold = R0\nMOV threshold, 0x1234567880000000\nMOV n, a.units\n",
    );
    let mut expected = Vec::new();
    for cc in ["EQ", "NE", "LT", "LE", "GT", "GE", "LO", "LS", "HI", "HS"] {
        let masks = threshold_masks(cc);
        let batch = ["[b.addr]", "threshold", "-2147483648", "0x80000000"].map(|rhs| {
            format!(
                "CMP.{cc}.nx32 [out.addr], [a.addr], {rhs}, n\nCALL write(out.addr, out.size)\n"
            )
        });
        src += &batch.concat();
        expected.extend(masks.repeat(batch.len()));
    }
    src += "endprogram 0";
    run(cpu, &src, b"", &expected, 0);
}

fn threshold_masks(cc: &str) -> Vec<u8> {
    let values = [
        0u32,
        1,
        0x7fff_ffff,
        1 << 31,
        u32::MAX,
        3,
        1 << 31,
        9,
        1 << 31,
        0,
    ];
    values
        .into_iter()
        .flat_map(|x| {
            let yes = match cc {
                "EQ" => x == 1 << 31,
                "NE" => x != 1 << 31,
                "LT" => false,
                "LE" => x == 1 << 31,
                "GT" => x != 1 << 31,
                "GE" => true,
                "LO" => x < 1 << 31,
                "LS" => x <= 1 << 31,
                "HI" => x > 1 << 31,
                "HS" => x >= 1 << 31,
                _ => panic!("missing condition {cc}"),
            };
            if yes { [255; 4] } else { [0; 4] }
        })
        .collect()
}

#[test]
fn threshold_contracts() {
    for cpu in ["x86_64", "aarch64", "riscv64"] {
        let report = bad::call_selection::ledger(THRESHOLD, cpu, "json").unwrap();
        assert!(report.contains("broadcast 42 (low 32 bits)"));
        let src = THRESHOLD.replace("42,", "speed.units,");
        assert!(
            bad::call_selection::ledger(&src, cpu, "markdown")
                .unwrap()
                .contains("broadcast speed.units")
        );
        let asm = bad::generate(THRESHOLD, cpu).unwrap();
        let body = asm
            .split("__bad_fn_packed.broadcast.gt:")
            .nth(1)
            .unwrap()
            .split("ret")
            .next()
            .unwrap();
        let (prepare, load) = match cpu {
            "x86_64" => ("pshufd", "(%rdx)"),
            "aarch64" => ("dup v1.4s", "[x2]"),
            _ => ("sext.w t1", "0(a2)"),
        };
        assert_eq!(body.matches(prepare).count(), 1);
        assert!(!body.contains(load));
    }
}

const BROADCAST: &str = include_str!("../examples/bad/vector-broadcast.bad");

fn broadcast_results(cpu: &str) {
    run(cpu, BROADCAST, b"", b"", 42);
    // Compare array and scalar forms in one program, with an all-active
    // group, a mixed group, an empty group and a partial tail.
    let mut src = String::from(
        "import std.simd\nimport std.io\ndata {\nconst a.32[15] = [0,1,4294967295,2147483648,4,5,6,7,8,9,10,11,12,13,14]\nconst b.32[15] = [3,3,3,3,3,3,3,3,3,3,3,3,3,3,3]\nconst flags.32[15] = [1,2,3,4,0,1,0,1,0,0,0,0,1,0,1]\nout.32[15]\n}\npin k = R0\nMOV k, 0x1234567800000003\nMOV n, a.units\n",
    );
    let mut expected = Vec::new();
    for op in ["ADD", "SUB", "MUL", "AND", "OR", "XOR"] {
        src += &format!(
            "{op}.nx32 [out.addr], [a.addr], [b.addr], n\nCALL write(out.addr, out.size)\n{op}.nx32 [out.addr], [a.addr], k, n\nCALL write(out.addr, out.size)\nMASK.{op}.nx32 [out.addr], [a.addr], -5, [flags.addr], n\nCALL write(out.addr, out.size)\n"
        );
        let a = [
            0u32,
            1,
            u32::MAX,
            1 << 31,
            4,
            5,
            6,
            7,
            8,
            9,
            10,
            11,
            12,
            13,
            14,
        ];
        let full = a.map(|x| lane(op, x, 3));
        expected.extend(
            full.into_iter()
                .flat_map(u32::to_le_bytes)
                .collect::<Vec<_>>()
                .repeat(2),
        );
        expected.extend(a.into_iter().enumerate().flat_map(|(i, x)| {
            if matches!(i, 0..=3 | 5 | 7 | 12 | 14) {
                lane(op, x, (-5i32) as u32)
            } else {
                full[i]
            }
            .to_le_bytes()
        }));
    }
    src += "endprogram k";
    run(cpu, &src, b"", &expected, 3);
}

#[test]
fn arithmetic_broadcast_contracts() {
    for cpu in ["x86_64", "aarch64", "riscv64"] {
        let report = bad::call_selection::ledger(BROADCAST, cpu, "json").unwrap();
        assert!(report.contains("broadcast 2 (low 32 bits)"));
        assert!(report.contains("broadcast 3 (low 32 bits)"));
        let asm = bad::generate(BROADCAST, cpu).unwrap();
        assert!(asm.contains("__bad_fn_packed.masked_scalar.sub:"));
        assert!(asm.contains("__bad_fn_packed.array_scalar.add:"));
    }
    let short = BROADCAST
        .replace("fast.32[7]", "fast.32[6]")
        .replace("42, speed.units", "42, 6");
    assert!(
        bad::generate(&short, "x86_64")
            .unwrap_err()
            .contains("0 through 6")
    );
    assert!(
        bad::generate(
            &short.replace("[fast.addr], speed.units", "[fast.addr], 6"),
            "x86_64"
        )
        .is_ok()
    );
    for (from, to) in [
        (", 2,", ", 4294967296,"),
        (", 3,", ", -2147483649,"),
        (", 2,", ", speed.addr,"),
        (", 3,", ", missing,"),
        ("3, [fast.addr]", "3, 1"),
    ] {
        assert!(
            bad::generate(&BROADCAST.replace(from, to), "x86_64").is_err(),
            "{to}"
        );
    }
}

const PIPELINE: &str = include_str!("../examples/bad/scalar-pipeline.bad");

fn pipeline_results(cpu: &str) {
    for (src, expected) in [
        (PIPELINE, 42),
        ("x=3|>ADD 2|>MUL 8|>XOR 2\nendprogram x", 42),
        (
            "pin x = R0\nMOV x, 8\nx = 20 |> SUB 3 |> SUB x\nendprogram x",
            9,
        ),
        ("MOV R0, 8\nR0 = R0 |> MUL 3 |> SUB R0\nendprogram R0", 16),
        (
            "defn adjust(x) {\n y = x\n |> MUL 2\n |> ADD 2\n RET y\n}\nendprogram CALL adjust(20)",
            42,
        ),
        (
            "MOV x, 3\nagain:\nx = x |> SUB 1\nJNZ x, again\nendprogram x",
            0,
        ),
        (
            "x = 255 |> ADD.8 2 |> MUL.8 3\nJNE x, 3, fail\nMOV result, 42\nJMP done\nfail:\nMOV result, 1\ndone:\nendprogram result",
            42,
        ),
        ("x = 1 |> OR 8 |> AND 9; y = x |> XOR 3\nendprogram y", 10),
    ] {
        run(cpu, src, b"", b"", expected);
    }
    let mut source = String::from("import std.io\ndata {\nout.64\n}\n");
    let mut expected = Vec::new();
    for bits in [8, 16, 32, 64] {
        let mask = u64::MAX >> (64 - bits);
        let value = mask.wrapping_add(3).wrapping_mul(7).wrapping_sub(29) ^ 85;
        let store = "STORE.64 [out.addr], x\nCALL write(out.addr, out.size)\n";
        source += &format!(
            "x = {mask} |> ADD.{bits} 3 |> MUL.{bits} 7 |> SUB.{bits} 29 |> XOR.{bits} 85\n{store}"
        );
        source += &format!(
            "ADD.{bits} a, {mask}, 3\nMUL.{bits} b, a, 7\nSUB.{bits} c, b, 29\nXOR.{bits} x, c, 85\n{store}"
        );
        expected.extend((value & mask).to_le_bytes().repeat(2));
    }
    source += "endprogram 0";
    run(cpu, &source, b"", &expected, 0);
}

#[test]
fn pipeline_contracts() {
    let bad_stage = "x = 3\n  |> ADD 1\n // comment\n  |> SUB missing";
    assert!(
        bad::generate(bad_stage, "x86_64")
            .unwrap_err()
            .contains("stage on line 4")
    );
    let source = "  answer = 3 // seed\r\n\r\n // next\r\n |> ADD(8, x86_64:32) 2\r\n |> MUL(8, x86_64:32) 8; code = answer |> XOR 2\r\nendprogram code";
    for cpu in ["x86_64", "aarch64", "riscv64"] {
        let report = bad::call_selection::ledger(source, cpu, "json").unwrap();
        let data: serde_json::Value = serde_json::from_str(&report).unwrap();
        let rows = &data["pipelines"];
        assert_eq!(rows[source.find("code =").unwrap().to_string()]["line"], 5);
        assert_eq!(rows["2"]["width"], if cpu == "x86_64" { 32 } else { 8 });
        assert_eq!(rows["2"]["stages"], serde_json::json!(["ADD", "MUL"]));
        assert_eq!(
            rows[source.find("code =").unwrap().to_string()]["destination"],
            "code"
        );
        assert!(
            bad::call_selection::ledger(source, cpu, "markdown")
                .unwrap()
                .contains("ADD → MUL")
        );
    }
    for source in [
        "|> ADD 2",
        "x = 3 |>",
        "x = 3 |> MUL",
        "x = 3 |> ADD 1, 2",
        "x = 3 |> MOV 4",
        "x = 1 |> ADD 2 |> SUB x",
        "x = 3 |> ADD.8 1 |> SUB.16 2",
        "x = 3 |> ADD(32, bogus:64) 4",
        "x = 3 |> MUL.8 256",
        "x = 3 |> ADD a()",
        "x = 3 |> CALL adjust(1)",
        "x = 3 |> STORE.64 [buf.addr]",
        "x = 3 |> JMP here",
        "x = 3 |> ADD.MUL 2",
        "x = 3 | > ADD 2",
        "x = 3 || ADD 2",
        "x = 3 |= ADD 2",
        "x = 3 |> ADD 2;\n|> MUL 3",
        "x = 3 |> ADD 2\nlabel:\n|> MUL 3",
        "x = 3 |> ADD 2\nMOV y, 4\n|> MUL 3",
        "x = 1 |> ADD 2\nendprogram x\n|> MUL 3",
        "x = [a] |> ADD [b]",
        "x = 1 |> ADD.nx32 2",
        "MOV n, 3\nx = n |> ADD R0",
    ] {
        assert!(bad::generate(source, "x86_64").is_err(), "{source}");
    }
}

const VECTOR_PIPELINE: &str = include_str!("../examples/bad/vector-pipeline.bad");

#[test]
fn counted_pipeline_contracts() {
    let source =
        "import std.simd\ndata {\na.32[5]\nb.32[4]\nconst c.32[5]\nd.64[2]\n}\nMOV p, a.addr\n";
    for invalid in [
        "[a] = [a] |> ADD [b]",
        "[p] = [a] |> ADD 1",
        "[d] = [d] |> ADD 1",
        "[c] = [a] |> ADD 1",
        "[a], 5 = [a] |> ADD 1 |> SUB [b]",
        "[a], -1 = [a] |> ADD 1",
        "[a] = [a] |> ADD 4294967296",
        "[a] = [a] |> ADD.64 1",
        "[a], 5, [b] = [a] |> ADD 1",
        "[a], 4, 1 = [a] |> ADD 1",
        "[a], 4, [b], [c] = [a] |> ADD 1",
        "[a], 5 = [a] |> ADD 1 |> MUL 2 |> XOR [b]",
        "[a] = [a] |> MASK.ADD 1",
        "[a] = 4 |> ADD 1",
        "MOV a, b.addr\n[a], 1 = [p] |> ADD 1",
    ] {
        assert!(
            bad::generate(&format!("{source}{invalid}"), "x86_64").is_err(),
            "{invalid}"
        );
    }
    assert!(bad::generate(&VECTOR_PIPELINE.replace("import std.simd", ""), "x86_64").is_err());
    for cpu in ["x86_64", "aarch64", "riscv64"] {
        let report = bad::call_selection::ledger(VECTOR_PIPELINE, cpu, "json").unwrap();
        let data: serde_json::Value = serde_json::from_str(&report).unwrap();
        let row = &data["packed"][VECTOR_PIPELINE.find("[position]").unwrap().to_string()];
        assert_eq!(row["count"], "5");
        assert_eq!(row["request"], "pipeline");
        assert_eq!(row["operation"], "ADD [velocity.addr] → MUL 2");
        assert_eq!(row["lanes"], if cpu == "riscv64" { 1 } else { 4 });
    }
}

fn counted_pipeline_results(cpu: &str) {
    run(cpu, VECTOR_PIPELINE, b"", b"", 42);
    let source = r#"import std.simd
import std.io
data {
    a.32[7] = [1,2,3,4,5,6,7]
    b.32[7] = [7,6,5,4,3,2,1]
}
MOV p, a.addr
ADD p, 4
MOV n, 6
[p], n = [b] |> SUB.nx32 1 |> ADD [a]
CALL write(a.addr, a.size)
[a] = [a] |> MUL [b] |> XOR [a] |> SUB [b]
CALL write(a.addr, a.size)
MOV value, 4294967298
[b], 5 = [a] |> AND value |> OR 8 |> XOR value
CALL write(b.addr, b.size)
MOV empty, 0
[empty], 0 = [empty] |> MUL [empty]
endprogram 0"#;
    let mut a = [1u32, 2, 3, 4, 5, 6, 7];
    let mut b = [7u32, 6, 5, 4, 3, 2, 1];
    for i in 0..6 {
        a[i + 1] = b[i] - 1 + a[i];
    }
    let mut bytes = Vec::new();
    bytes.extend(a.into_iter().flat_map(u32::to_le_bytes));
    for i in 0..7 {
        a[i] = ((a[i] * b[i]) ^ a[i]).wrapping_sub(b[i]);
    }
    bytes.extend(a.into_iter().flat_map(u32::to_le_bytes));
    for i in 0..5 {
        b[i] = ((a[i] & 2) | 8) ^ 2;
    }
    bytes.extend(b.into_iter().flat_map(u32::to_le_bytes));
    run(cpu, source, b"", &bytes, 0);
}

fn many_inputs(cpu: &str) {
    let src = r#"import std.simd
import std.io

data {
    out.32[7]
    a.32[7] = [1,2,3,4,5,6,7]
    b.32[7] = [3,5,7,2,4,6,7]
    c.32[7] = [2,3,4,5,1,2,3]
    d.32[7] = [1,0,2,1,3,0,2]
    mask.32[6] = [1,0,2,2147483648,0,1]
}

[out] = [a] |> ADD [b] |> MUL [c] |> XOR [d] |> SUB 4 |> AND [b]
CALL write(out.addr, out.size)
[out], 6, [mask] = [a] |> ADD [b] |> MUL 3
CALL write(out.addr, out.size)
endprogram 0
"#;

    let mut values = [0u32; 7];
    let b = [3u32, 5, 7, 2, 4, 6, 7];
    let c = [2, 3, 4, 5, 1, 2, 3];
    let d = [1, 0, 2, 1, 3, 0, 2];
    for i in 0..7 {
        values[i] = (((i as u32 + 1 + b[i]) * c[i]) ^ d[i]).wrapping_sub(4) & b[i];
    }
    let mut expected = values
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect::<Vec<_>>();
    for i in [0, 2, 3, 5] {
        values[i] = (i as u32 + 1 + b[i]) * 3;
    }
    expected.extend(values.into_iter().flat_map(u32::to_le_bytes));
    run(cpu, src, b"", &expected, 0);
    run(
        cpu,
        include_str!("../examples/bad/masked-pipeline.bad"),
        b"",
        b"",
        42,
    );
    let disabled = "import std.simd\ndata {\nzero.32[7]\n}\nMOV p, 0\n[p], 7, [zero] = [p] |> ADD 1 |> MUL 2 |> SUB [p]\n[p], 0, [p] = [p] |> ADD [p]\nendprogram 0";
    run(cpu, disabled, b"", b"", 0);
}

#[test]
fn pipeline_operand_reuse() {
    let source = r#"import std.simd
data {
a.32[8]
b.32[8]
c.32[8]
}
[a] = [a] |> ADD [b] |> MUL 3 |> XOR [c] |> SUB [b] |> ADD 3 |> MUL [c]
endprogram 0"#;
    for (cpu, slot, scalar) in [
        ("x86_64", "(%rdx)", 4),
        ("aarch64", "[x2, #", 3),
        ("riscv64", "(a2)", 3),
    ] {
        let asm = bad::generate(source, cpu).unwrap();
        let leaf = asm.split_once("__bad_fn_packed.pipeline.").unwrap().1;
        let body = leaf
            .split_once("\n3:\n")
            .unwrap()
            .1
            .split_once("\n4:\n")
            .unwrap()
            .0;
        assert_eq!(body.matches(slot).count(), scalar, "{cpu}: {body}");
        let report = bad::call_selection::ledger(source, cpu, "markdown").unwrap();
        assert!(report.contains(&format!("{} scalar RHS register hits", 6 - scalar)));
        if cpu == "riscv64" {
            continue;
        }
        let group = leaf
            .split_once("\n1:\n")
            .unwrap()
            .1
            .split_once("\n2:\n")
            .unwrap()
            .0;
        assert_eq!(group.matches(slot).count(), 2, "{cpu}: {group}");
        assert!(report.contains("4 SIMD RHS register hits"));
        assert!(report.contains("1 preloaded broadcasts"));
    }
}
