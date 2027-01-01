//! CORE-01. Independent semantics for straight-line, result-only integer leaves.
//! Share source parsing with the compiler, never its templates or register maps.
//! SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

use briev_compiler::ast::bad::{BadBodyItem, BadInstr, BadOperand, BadTopLevel};
use briev_compiler::{backend::bad, parser::bad::parse_bad};
use std::process::Command;

#[derive(Clone, Copy, Debug)]
enum Input {
    Literal(u64),
    Register(usize),
}

type Registers = [Option<u64>; 3];

fn register(operand: &BadOperand) -> Result<usize, String> {
    match operand {
        BadOperand::Name(name) if name == "r0" => Ok(0),
        BadOperand::Name(name) if name == "r1" => Ok(1),
        BadOperand::Name(name) if name == "r2" => Ok(2),
        _ => Err(format!("unsupported reference register {operand:?}")),
    }
}

impl Input {
    fn decode(operand: &BadOperand) -> Result<Self, String> {
        match operand {
            BadOperand::Int(n) => Ok(Self::Literal(*n as u64)),
            _ => register(operand).map(Self::Register),
        }
    }

    fn read(self, registers: &Registers) -> Result<u64, String> {
        match self {
            Self::Literal(n) => Ok(n),
            Self::Register(i) => registers[i].ok_or_else(|| format!("undefined read of r{i}")),
        }
    }
}

/// Each expression reads the old register file before committing its one write.
enum Value {
    Copy(Input),
    Add(Input, Input),
    Sub(Input, Input),
    Mul(Input, Input),
}

impl Value {
    fn evaluate(&self, registers: &Registers) -> Result<u64, String> {
        match *self {
            Self::Copy(a) => a.read(registers),
            Self::Add(a, b) => Ok(a.read(registers)?.wrapping_add(b.read(registers)?)),
            Self::Sub(a, b) => Ok(a.read(registers)?.wrapping_sub(b.read(registers)?)),
            Self::Mul(a, b) => Ok(a.read(registers)?.wrapping_mul(b.read(registers)?)),
        }
    }
}

enum Effect {
    Write(usize, Value),
    Return,
}

fn decode(instruction: &BadInstr) -> Result<Effect, String> {
    if instruction.ack.is_some() || instruction.contract.is_some() {
        return Err("unsupported instruction annotation".into());
    }
    let op = instruction.mnemonic.as_str();
    let (dst, value) = match (op, instruction.operands.as_slice()) {
        ("ret", []) => return Ok(Effect::Return),
        ("mov", [dst, a]) => (dst, Value::Copy(Input::decode(a)?)),
        ("add", [dst, a, b]) => (dst, Value::Add(Input::decode(a)?, Input::decode(b)?)),
        ("sub", [dst, a, b]) => (dst, Value::Sub(Input::decode(a)?, Input::decode(b)?)),
        ("mul", [dst, a, b]) => (dst, Value::Mul(Input::decode(a)?, Input::decode(b)?)),
        _ => return Err(format!("unsupported reference instruction {op}")),
    };
    Ok(Effect::Write(register(dst)?, value))
}

fn execute(source: &str) -> Result<u64, String> {
    let program = parse_bad(source).map_err(|error| error.to_string())?;
    let [BadTopLevel::Label(label)] = program.items.as_slice() else {
        return Err("expected one reference leaf".into());
    };
    if !label.contracts.is_empty() {
        return Err("unsupported label contract".into());
    }
    let mut registers = [None; 3];
    for (index, item) in label.body.iter().enumerate() {
        let BadBodyItem::Instr(instruction) = item else {
            return Err("unsupported reference body item".into());
        };
        match decode(instruction)? {
            Effect::Write(dst, value) => registers[dst] = Some(value.evaluate(&registers)?),
            Effect::Return if index + 1 == label.body.len() => {
                return Input::Register(0).read(&registers);
            }
            Effect::Return => return Err("code after reference return".into()),
        }
    }
    Err("missing reference return".into())
}

#[test]
fn old_operands_and_full_width_results_are_observable() {
    for (body, expected) in CASES {
        assert_eq!(
            execute(&format!("leaf:\n{body}\nret\n")).unwrap(),
            *expected
        );
    }
}

#[test]
fn reference_refuses_undefined_reads_and_unmodeled_effects() {
    for (body, reason) in [
        ("add r0, r0, 1\nret", "undefined read of r0"),
        ("mov r0, 1\nsub r0, r0, r1\nret", "undefined read of r1"),
        (
            "mov r0, 1\nstore r0, r0\nret",
            "unsupported reference instruction",
        ),
        ("mov r0, 1\nret\nmov r0, 2", "code after"),
        ("mov r0, 1", "missing reference return"),
    ] {
        let error = execute(&format!("leaf:\n{body}\n")).unwrap_err();
        assert!(error.contains(reason), "{body}: {error}");
    }
}

// Include both input overlaps and a value that would pass a low-byte exit test.
const CASES: &[(&str, u64)] = &[
    ("mov r0, 6; mul r0, r0, 3", 18),
    ("mov r0, 42; mov r2, r0; add r0, r2, 10", 52),
    ("mov r0, 255; add r0, r0, 1", 256),
    ("mov r0, -1; add r0, r0, 1", 0),
    ("mov r0, 3; mov r1, 10; mov r2, r0; sub r0, r1, r2", 7),
    ("mov r0, 2; mov r1, 4; mul r0, r1, r0", 8),
    ("mov r0, 0; sub r0, r0, 1", u64::MAX),
    ("mov r0, 2147483648; mul r0, r0, r0", 1 << 62),
    ("mov r0, 4294967296; mul r0, r0, r0", 0),
];

const RIGHT_OVERLAP: &str = "mov r0, 3; mov r1, 10; sub r0, r1, r0";

#[test]
fn strict_x86_rejects_destructive_subtraction_before_emission() {
    let source = format!("leaf:\n{RIGHT_OVERLAP}\nret\n");
    assert_eq!(execute(&source).unwrap(), 7);
    let error = bad::generate(&source, "x86_64").unwrap_err();
    assert!(error.contains("right input"), "{error}");
}

/// Use the platform return convention so all 64 bits reach an independent caller.
fn compare_target(family: &str, cc: &str, emulator: Option<&str>) {
    let dir = tempfile::tempdir().unwrap();
    let mut source = String::from("section .text\n");
    let mut driver = String::from("#include <stdint.h>\nint main(void) {\n");
    let overlap = (family != "x86_64").then_some(RIGHT_OVERLAP);
    let bodies = CASES.iter().map(|(body, _)| *body).chain(overlap);
    for (i, body) in bodies.enumerate() {
        let name = format!("probe_{i}");
        let leaf = format!("{name}:\n{body}\nret\n");
        let expected = execute(&leaf).unwrap();
        source.push_str(&format!("global {name}\n{leaf}"));
        driver.push_str(&format!(
            "extern uint64_t {name}(void); if ({name}() != UINT64_C({expected})) return {};\n",
            i + 1
        ));
    }
    let mut assembly = bad::generate(&source, family).unwrap();
    // Replace only the process handoff with an ABI return. The CLI tests
    // below separately exercise the real syscall, which discards high bits.
    for (i, &(script, reference, _)) in SCRIPTS.iter().enumerate() {
        let name = format!("script_{i}");
        let asm = bad::generate(script, family).unwrap();
        let (body, _) = asm
            .split_once("__bad_script_exit:")
            .expect("script handoff");
        assembly.push_str(&body.replace("_start", &name));
        assembly.push_str("ret\n");
        let expected = script_result(reference).unwrap();
        driver.push_str(&format!(
            "extern uint64_t {name}(void); if ({name}() != UINT64_C({expected})) return {};\n",
            100 + i
        ));
    }
    // Export only in this test object. A foreign caller independently checks
    // both argument order and high result bits of the private machine leaf.
    let real = bad::generate(MIXED, family).unwrap();
    let (_, leaf) = real.split_once("__bad_fn_diff:").unwrap();
    assembly.push_str(".global probe_diff\nprobe_diff:\n");
    assembly.push_str(leaf);
    driver.push_str("extern uint64_t probe_diff(uint64_t,uint64_t);\n");
    driver
        .push_str("if (probe_diff(UINT64_C(4294967303), 5) != UINT64_C(4294967298)) return 200;\n");
    let overrides = "MOV(32, x86_64:64, riscv64:16) n, -1\nendprogram n";
    let asm = bad::generate(overrides, family).unwrap();
    let (body, _) = asm.split_once("__bad_script_exit:").unwrap();
    assembly.push_str(&body.replace("_start", "probe_width"));
    assembly.push_str("ret\n");
    let expected = match family {
        "x86_64" => u64::MAX,
        "riscv64" => u64::from(u16::MAX),
        _ => u64::from(u32::MAX),
    };
    driver.push_str(&format!("extern uint64_t probe_width(void); if (probe_width() != UINT64_C({expected})) return 201;\n"));
    driver.push_str("return 0; }\n");
    std::fs::write(dir.path().join("probe.s"), assembly).unwrap();
    std::fs::write(dir.path().join("driver.c"), driver).unwrap();
    let mut link = Command::new(cc);
    if emulator.is_some() {
        link.arg("-static");
    }
    let output = link
        .current_dir(dir.path())
        .args(["driver.c", "probe.s", "-o", "probe"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{family}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let binary = dir.path().join("probe");
    let status = match emulator {
        Some(qemu) => Command::new(qemu).arg(binary).status(),
        None => Command::new(binary).status(),
    }
    .unwrap();
    assert!(
        status.success(),
        "{family}: one-based case or signal: {status}"
    );
}

#[test]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn strict_x86_64_matches_reference() {
    compare_target("x86_64", "cc", None);
}

#[test]
#[ignore = "requires Linux cross GCC, static sysroots and QEMU user emulation"]
fn strict_cross_cpu_matches_reference() {
    compare_target("aarch64", "aarch64-linux-gnu-gcc", Some("qemu-aarch64"));
    compare_target("riscv64", "riscv64-linux-gnu-gcc", Some("qemu-riscv64"));
}

// A process exposes the low byte, while the reference keeps the full value.
// Use the strict leaf decoder for the operations and independent width masks.
fn script_result(body: &str) -> Result<u64, String> {
    let source = format!("leaf:\n{body}");
    let program = parse_bad(&source).map_err(|error| error.to_string())?;
    let [BadTopLevel::Label(label)] = program.items.as_slice() else {
        return Err("expected one script body".into());
    };
    let mut registers = [None; 3];
    for (index, item) in label.body.iter().enumerate() {
        let BadBodyItem::Instr(instruction) = item else {
            return Err("expected scalar instruction".into());
        };
        if instruction.mnemonic == "endprogram" {
            return match (
                index + 1 == label.body.len(),
                instruction.operands.as_slice(),
            ) {
                (true, []) => Ok(0),
                (true, [code]) => Input::decode(code)?.read(&registers),
                _ => Err("invalid completion".into()),
            };
        }
        let mut op = instruction.clone();
        let mask = match op.mnemonic.split_once('.') {
            None | Some((_, "64")) => u64::MAX,
            Some((_, "32")) => u32::MAX.into(),
            Some((_, "16")) => u16::MAX.into(),
            Some((_, "8")) => u8::MAX.into(),
            _ => return Err("unknown width".into()),
        };
        op.mnemonic = op.mnemonic.split('.').next().unwrap().into();
        let Effect::Write(dst, value) = decode(&op)? else {
            return Err("unexpected return".into());
        };
        registers[dst] = Some(value.evaluate(&registers)? & mask);
    }
    Ok(0)
}

// Source, equivalent three-operand reference, full result.
const SCRIPTS: &[(&str, &str, u64)] = &[
    (
        "MOV cargo,42\npin cargo = R0\npin cargo = R5\nADD cargo,10\nunpin cargo\nendprogram cargo",
        "mov r0,52\nendprogram r0",
        52,
    ),
    (
        "pin a = R1\nMOV.32 a,-1\npin a = R2\npin b = R1\nMOV b,9\nADD total,R2,b\nendprogram total",
        "mov r0,4294967304\nendprogram r0",
        4294967304,
    ),
    (
        "pin a(R1, x86_64:rdi, aarch64:x2, riscv64:a4)\nMOV a,3\nMOV b,10\nSUB a,b,a\nunpin a\npin b = R1\nMOV b,5\nADD a,b\nendprogram a",
        "mov r0,12\nendprogram r0",
        12,
    ),
    (
        "pin value(auto, x86_64:rdi)\nMOV value,42\nunpin value\nendprogram value",
        "mov r0,42\nendprogram r0",
        42,
    ),
    (TRIPLE, "mov r0,6; mul r0,r0,3\nendprogram r0", 18),
    (PAIRED, "mov r0,6; mul r0,r0,3\nendprogram r0", 18),
    (
        "MOV cargo, 6\nMUL cargo, 3\nendprogram cargo",
        "mov r0,6\nmul r0,r0,3\nendprogram r0",
        18,
    ),
    (
        "beginprogram\nMOV R0, 6\nMUL R0, 3\nendprogram R0",
        "mov r0,6\nmul r0,r0,3\nendprogram r0",
        18,
    ),
    ("MOV R0, 42", "mov r0,42", 0),
    ("beginprogram\nendprogram", "endprogram", 0),
    (
        "MOV.8 n, 255\nADD.8 n, 1\nendprogram n",
        "mov.8 r0,255\nadd.8 r0,r0,1\nendprogram r0",
        0,
    ),
    (
        "MOV.8 n, 255\nADD n, 1\nendprogram n",
        "mov.8 r0,255\nadd r0,r0,1\nendprogram r0",
        256,
    ),
    (
        "MOV.16 a, -1\nMOV b, 2\nMUL.16 c, a, b\nendprogram c",
        "mov.16 r0,-1\nmov r1,2\nmul.16 r2,r0,r1\nendprogram r2",
        65534,
    ),
    (
        "MOV.32 R0, 0\nSUB.32 R0, 1\nendprogram R0",
        "mov.32 r0,0\nsub.32 r0,r0,1\nendprogram r0",
        4294967295,
    ),
    (
        "// sample\r\nbeginprogram\r\nMoV\tprice, 0x2a // ticket\r\nendprogram price",
        "mov r0,42\nendprogram r0",
        42,
    ),
    (
        "MOV cargo,6; MOV price,2; SUB price,cargo,price\nendprogram price",
        "mov r0,6; mov r1,2; sub r1,r0,r1\nendprogram r1",
        4,
    ),
    (
        "MOV R0,3; MOV R1,10; SUB R0,R1,R0\nendprogram R0",
        "mov r0,3; mov r1,10; sub r0,r1,r0\nendprogram r0",
        7,
    ),
    (
        "MOV cargo,42\nADD cargo,4294967296\nendprogram cargo",
        "mov r0,42; add r0,r0,4294967296\nendprogram r0",
        4294967338,
    ),
    (
        "MOV cargo,6\nendprogram -9223372036854775808",
        "mov r0,4294967296; mul r0,r0,2147483648\nendprogram r0",
        1 << 63,
    ),
    (
        "MOV.64 a,0xffffffffffffffff; ADD a,2\nendprogram a",
        "mov r0,-1; add r0,r0,2\nendprogram r0",
        1,
    ),
    ("endprogram 255", "endprogram 255", 255),
];

#[test]
fn script_reference_preserves_the_value_until_process_completion() {
    for &(_, reference, expected) in SCRIPTS {
        assert_eq!(script_result(reference).unwrap(), expected, "{reference}");
    }
    assert!(script_result("endprogram r0").is_err());
    assert!(script_result("endprogram 1\nmov r0,2").is_err());
}

#[test]
fn script_errors_are_reported_before_emission() {
    for source in [
        "beginprogram\nMOV a, 1",
        "beginprogram\nbeginprogram\nendprogram",
        "MOV a, 1\nendprogram a\nMOV a, 2",
        "MOV a, 1\nendprogram a, a",
        "MOV a, 1\nendprogram a\nendprogram",
        "MOV r0, r1",
        "ADD cargo, 1",
        "MOV cargo, 1\nendprogram carog",
        "MOV.8 cargo, 256",
        "MOV.0 r0, 1",
        "MOV cargo,, 1",
        "MOV cargo 6",
        "MOV R0,0x-1",
        "MOV R0,1; MOV n,2",
        "MOV R15,1",
        "MOV SP,1",
        "MOV R1,1; endprogram R1",
        "MOV cargo, 1,",
        "MOV cargo, 1\nx86_64: nop",
        "MOV cargo, 1\nx86_64 => nop",
        "beginprogram\nbootstrap Start {\n}\nendprogram",
    ] {
        assert!(bad::generate(source, "x86_64").is_err(), "{source}");
    }
    for target in [
        "thumbv7m-none-eabi",
        "x86_64-pc-windows-msvc",
        "riscv64-unknown-none",
    ] {
        assert!(bad::generate("MOV cargo, 6", target).is_err(), "{target}");
    }
}

// Keep sixteen values live across the copies, forcing both forms of spilled MOV.
fn check_pressure(target: &str, dir: &std::path::Path) {
    let mut source = String::new();
    for i in 1..=16 {
        source.push_str(&format!("MOV val{i}, {i}\n"));
    }
    source.push_str("MOV extra, val1\nSUB delta, val1, val16\n");
    for i in 2..=16 {
        source.push_str(&format!("ADD val1, val{i}\n"));
    }
    source.push_str("ADD val1, extra\nSUB val1, delta\nendprogram val1");
    run_script(target, dir, "pressure", &source, 152);
    let pinned = format!("pin val1 = R0\n{source}").replace(
        "MOV extra",
        "pin val1 = R2\npin val16 = R0\nunpin val1\nMOV extra",
    );
    run_script(target, dir, "pressure_pinned", &pinned, 152);
}

fn run_script(target: &str, dir: &std::path::Path, name: &str, source: &str, expected: u8) {
    let file = dir.join(format!("{name}.bad"));
    std::fs::write(&file, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .current_dir(dir)
        .arg("bad")
        .arg(&file)
        .args(["--target", target, "--run"])
        .output()
        .unwrap();
    assert!(dir.join(name).is_file(), "{target}: {source} {output:?}");
    assert_eq!(
        output.status.code(),
        Some(i32::from(expected)),
        "{target}: {source}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn run_scripts(target: &str) {
    let dir = tempfile::tempdir().unwrap();
    check_pressure(target, dir.path());
    check_callable_pressure(target, dir.path());
    run_script(
        target,
        dir.path(),
        "call_choice",
        include_str!("../examples/bad/call-choice.bad"),
        42,
    );
    check_branches(target, dir.path());
    check_loops(target, dir.path());
    check_scope_boundaries(target, dir.path());
    check_private_control(target, dir.path());
    if !target.starts_with("x86_64") {
        run_script(
            target,
            dir.path(),
            "extra_bank",
            "MOV R25,42\nADD R16,R25,10\nendprogram R16",
            52,
        );
    }
    for (name, source, expected) in [
        ("direct", EXPLICIT, 18),
        ("mixed", MIXED, 42),
        (
            "scoped_cargo",
            include_str!("../examples/bad/scoped-cargo.bad"),
            42,
        ),
        (
            "nested_pin",
            "pin x = R1\nMOV x,250\npin x = R2 {\npin x = R0 {\nADD.8 x,10\n}\nADD x,R2\n}\nendprogram R1",
            8,
        ),
        (
            "automatic_scope",
            "MOV x,42\npin x = R1 {\nADD x,5\n}\npin y = R1\nMOV y,4\nSUB x,y\nendprogram x",
            43,
        ),
        (
            "scope_call",
            "defn bump(x) {\nADD x,1\nRET x\n}\npin n = R1\nMOV n,6\npin n = R0 {\nMOV v,CALL bump(n)\nADD n,v\n}\nendprogram R1",
            13,
        ),
        (
            "future_pin",
            "MOV a,42\npin b = R1\nMOV b,6\nADD a,b\nendprogram a",
            48,
        ),
        (
            "pinned_call",
            "defn diff(x,y) {\nSUB x,y\nRET x\n}\npin a = R0\npin b = R1\nMOV a,7\nMOV b,30\nMOV delta,CALL diff(b,a)\nADD delta,a\nADD delta,b\nendprogram delta",
            60,
        ),
        (
            "pin_inline",
            "defn twice(a) {\nADD a,a\nRET a\n}\npin a = R0\nMOV a,5\nMOV n,twice(a)\nADD n,a\nendprogram n",
            15,
        ),
        (
            "discard",
            "defn id(x) {\nRET x\n}\nCALL id(9)\nendprogram 7",
            7,
        ),
        (
            "repeat",
            "defn bump(x) {\nADD x,1\nRET x\n}\nMOV x,4\nMOV a,bump(x)\nMOV b,bump(x)\nADD a,b\nADD a,x\nendprogram a",
            14,
        ),
        (
            "nested",
            "defn six(x) {\nMOV y, triple(x)\nADD y,y\nRET y\n}\ndefn triple(x) {\nMUL x,3\nRET x\n}\nendprogram CALL six(3)",
            18,
        ),
    ] {
        run_script(target, dir.path(), name, source, expected);
    }
    for (i, &(source, reference, _)) in SCRIPTS.iter().enumerate() {
        run_script(
            target,
            dir.path(),
            &format!("case{i}"),
            source,
            script_result(reference).unwrap() as u8,
        );
    }
}

#[test]
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn native_script_completion() {
    run_scripts("x86_64-unknown-linux-gnu");
}

#[test]
#[ignore = "requires Linux cross binutils and QEMU user emulation"]
fn cross_script_completion() {
    run_scripts("aarch64-unknown-linux-gnu");
    run_scripts("riscv64-unknown-linux-gnu");
}

const TRIPLE: &str = include_str!("../examples/bad/triple_function.bad");
const PAIRED: &str = "beginprogram\nMOV cargo, INLINE triple(6)\nendprogram cargo\ndefn triple(value) {\nMUL value, 3\nRET value\n}";
const EXPLICIT: &str =
    "defn triple(value) {\nMUL value, 3\nRET value\n}\nendprogram CALL triple(6)";
const MIXED: &str = "defn diff(a,b) {\nSUB a,b\nRET a\n}\ndefn twice(x) {\nADD x,x\nRET x\n}\nMOV a, 21\nMOV b, twice(a)\nMOV result, CALL diff(b,a)\nADD result,a\nendprogram result";

fn check_stack_free(source: &str, family: &str, call: &str) {
    let asm = bad::generate(source, family).unwrap();
    assert!(
        !asm.contains(call) && !asm.contains("ret") && !asm.contains("push") && !asm.contains("sp"),
        "{asm}"
    );
}

#[test]
fn script_expansion_is_bounded() {
    let mut source = String::new();
    for i in 0..65 {
        source.push_str(&format!(
            "defn f{i}(x) {{\nMOV x,f{}(x)\nRET x\n}}\n",
            i + 1
        ));
    }
    source.push_str("defn f65(x) {\nRET x\n}\nendprogram f0(1)");
    assert!(
        bad::generate(&source, "x86_64")
            .unwrap_err()
            .contains("depth")
    );
}

fn check_callable_pressure(target: &str, dir: &std::path::Path) {
    let mut source = String::from(
        "defn bump(x) {\nADD x,1\nRET x\n}\ndefn many(x) {\npin x(R3, aarch64:x19, riscv64:s2)\n",
    );
    for i in 1..=36 {
        source.push_str(&format!("MOV n{i},{i}\n"));
    }
    source.push_str("MOV x,CALL bump(x)\n");
    for i in 1..=36 {
        source.push_str(&format!("ADD x,n{i}\n"));
    }
    source.push_str("RET x\n}\nMOV old,31\nMOV y,CALL many(3)\nADD y,old\nendprogram y");
    run_script(target, dir, "nested_spill", &source, 189);
    if target.starts_with("x86_64") {
        check_x86_alignment(&bad::generate(&source, target).unwrap());
    }
    let leaf = source.replace("MOV x,CALL bump(x)\n", "");
    run_script(target, dir, "leaf_spill", &leaf, 188);
    run_script(
        target,
        dir,
        "inline_spill",
        &leaf.replace("CALL", "INLINE"),
        188,
    );
}

#[test]
fn script_expansion_and_machine_boundaries() {
    for (family, call) in [
        ("x86_64", "call "),
        ("aarch64", "bl "),
        ("riscv64", "call "),
    ] {
        check_stack_free(TRIPLE, family, call);
        check_stack_free(PAIRED, family, call);
        let (asm, notices) =
            bad::generate_with_notices(EXPLICIT, family, false, None, true).unwrap();
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(asm.matches(call).count(), 1, "{asm}");
        assert!(
            asm.contains("ret") && !asm.contains(".global __bad_fn"),
            "{asm}"
        );
    }
}

#[test]
fn script_calls_reject_invalid_bindings_and_cycles() {
    for source in [
        "defn f(x) {\nRET x\n}\nendprogram f()",
        "defn f(x,x) {\nRET x\n}\nendprogram 0",
        "defn f(x) {\nRET outer\n}\nMOV outer, 6\nendprogram f(1)",
        "defn f(x) {\nMOV x,2\n}\nendprogram f(1)",
        "defn f(x) {\nMOV y, f(x)\nRET y\n}\nendprogram f(1)",
        "defn f(x) {\nMOV y,g(x)\nRET y\n}\ndefn g(x) {\nMOV y,f(x)\nRET y\n}\nendprogram 0",
        "defn f(x) {\nRET x\n}\ndefn f(x) {\nRET x\n}\nendprogram 0",
        "defn f(x) {\nRET x\n}\nMOV a, f(1) trailing",
        "defn f(x) {\nRET x\n}\nMOV r0, f(1)",
        "defn f(x) {\nRET x\n}\nMOV a, CALL f(missing)",
        "defn f(x) {\nCALL g(x)\nRET x\n}\ndefn g(a) {\nCALL f(a)\nRET a\n}\nendprogram f(1)",
        "defn f(x) {\nCALL g(x)\nRET x\n}\ndefn g(a) {\nINLINE f(a)\nRET a\n}\nendprogram 0",
        "defn f(x) {\nJNZ x,out\nRET x\n}\nMOV x,1\nout:\nendprogram f(x)",
        "defn f(x) {\ninside:\nRET x\n}\nMOV x,1\nJMP inside\nendprogram f(x)",
        "defn f(x) {\nJZ x,out\nMOV y,4\nout:\nRET y\n}\nendprogram f(1)",
        "defn f(x) {\nagain:\nJMP again\nRET x\n}\nendprogram f(1)",
        "defn f(a,b,c,d,e,f,g) {\nRET a\n}\nendprogram CALL f(1,2,3,4,5,6,7)",
        "endprogram missing(2)",
    ] {
        assert!(bad::generate(source, "x86_64").is_err(), "{source}");
    }
}

#[test]
fn legacy_zero_parameter_macro_stays_in_its_module() {
    let source = "defn stop() {\n    halt\n}\nbootstrap Entry {\n    stop()\n}\n";
    assert!(bad::generate(source, "x86_64").unwrap().contains("hlt"));
}

#[test]
fn branching_inline_graph_has_a_work_limit() {
    let mut source = String::new();
    for i in 0..18 {
        source.push_str(&format!(
            "defn f{i}(x) {{\nMOV x,f{0}(x)\nMOV x,f{0}(x)\nRET x\n}}\n",
            i + 1
        ));
    }
    source.push_str("defn f18(x) {\nRET x\n}\nendprogram f0(1)");
    assert!(
        bad::generate(&source, "x86_64")
            .unwrap_err()
            .contains("too large")
    );
}

#[test]
fn inline_widths_validate_even_inactive_arms() {
    for selector in [
        "(32, aarch64:9)",
        "(32, riscv64:16, riscv64:32)",
        "(x86_64:64)",
        "(8, typo:16)",
        "(32, x86_64 => 64)",
        "(32, x86_64:64,)",
        ".32(8, x86_64:64)",
        "(32, :16)",
        "(32, aarch64:16:8)",
        "(32, x86_64:64",
    ] {
        let source = format!("MOV{selector} cargo, 1");
        assert!(bad::generate(&source, "x86_64").is_err(), "{selector}");
    }
    let source = "MOV value,1\nADD(8, aarch64:16) value, 256\nendprogram value";
    assert!(bad::generate(source, "x86_64").is_err());
    assert!(bad::generate(source, "aarch64").is_ok());
}

#[test]
fn pin_rejections_cover_uninitialized_conflicting_and_unavailable_locations() {
    for source in [
        "pin a = R1\nADD a, 1",
        "pin a = R1\nendprogram R1",
        "pin a = R0\npin b(R2, x86_64:rax)",
        "pin a = R0\nMOV R0, 3",
        "pin a = R15",
        "pin a = R26",
        "pin a = R1 {\nMOV a, 1",
        "MOV a, 1\n}",
        "pin a = R1 {\nMOV a, 1\nendprogram a",
        "pin a = R1\npin a = R2 {\npin b = R1\n}",
        "pin a(R1, aarch64:x18)",
        "pin a(R1, riscv64:s0)",
        "pin a = R0\npin b(R6, x86_64:rax)",
        "pin a = R8",
        "pin a = sp",
        "pin a(R1, x86_64:eax)",
        "pin a(R1, aarch64:w3)",
        "pin a(R1, riscv64:a1, riscv64:a2)",
        "pin a(R1, typo:rax)",
        "pin R1 = R2",
        "MOV a,6\nunpin a",
        "defn f(a) {\npin a = R0\npin b = R0\nRET a\n}\nMOV b,f(4)",
    ] {
        assert!(bad::generate(source, "x86_64").is_err(), "{source}");
    }
}

#[test]
fn target_pins_select_real_registers() {
    let source =
        "pin cargo(R1, x86_64:rdi, aarch64:x7, riscv64:a6)\nMOV cargo, 42\nendprogram cargo";
    for (family, token) in [("x86_64", "%rdi"), ("aarch64", "x7"), ("riscv64", "a6")] {
        let asm = bad::generate(source, family).unwrap();
        let entry = asm.split_once("__bad_script_exit:").unwrap().0;
        assert!(entry.matches(token).count() >= 2, "{entry}");
    }
}

#[test]
fn released_locations_return_to_the_allocator() {
    let source = "pin n = R1\nMOV n,5\nunpin n\nMOV free,42\nADD free,n\nendprogram free";
    let asm = bad::generate(source, "x86_64").unwrap();
    assert!(asm.contains("movq $42, %rcx"), "{asm}");
    let alias = "pin n(R2, x86_64:r8)\nMOV n, 5\nendprogram R6";
    assert!(bad::generate(alias, "x86_64").unwrap().contains("%r8"));
}

#[test]
fn extended_bank_holds_call_crossing_values() {
    let source =
        "defn inc(x) {\nADD x,1\nRET x\n}\nMOV n,42\nMOV v,CALL inc(1)\nADD n,v\nendprogram n";
    for (family, callee) in [("aarch64", "x19"), ("riscv64", "s1")] {
        let asm = bad::generate(source, family).unwrap();
        assert!(asm.contains(callee), "{asm}");
    }
    let asm = bad::generate(source, "x86_64").unwrap();
    let (before, after) = asm.split_once("call __bad_fn_inc").unwrap();
    assert!(
        before.contains("pushq") && before.contains("subq $8, %rsp"),
        "{asm}"
    );
    assert!(after.contains("addq $8, %rsp"), "{asm}");
}

// Compare machine decisions to Rust integer relations, including a sign-bit split.
fn compare_pair(target: &str, dir: &std::path::Path, x: i64, y: i64) {
    let (a, b) = (x as u64, y as u64);
    let decisions = [
        ("JEQ", x == y),
        ("JNE", x != y),
        ("JLT", x < y),
        ("JLE", x <= y),
        ("JGT", x > y),
        ("JGE", x >= y),
        ("JLO", a < b),
        ("JLS", a <= b),
        ("JHI", a > b),
        ("JHS", a >= b),
    ];
    for (op, taken) in decisions {
        let code = format!(
            "MOV x,{x}\n{op} x,{y},yes\nMOV result,9\nJMP done\nyes:\nMOV result,17\ndone:\nendprogram result"
        );
        run_script(target, dir, "decision", &code, if taken { 17 } else { 9 });
    }
}

fn check_branches(target: &str, dir: &std::path::Path) {
    for (x, y) in [(-1, 1), (2, 2), (7, 3)] {
        compare_pair(target, dir, x, y);
    }
    let cargo = include_str!("../examples/bad/branch-cargo.bad");
    run_script(target, dir, "cargo", cargo, 126);
    run_script(
        target,
        dir,
        "small",
        &cargo.replace("MOV cargo, 40", "MOV cargo, 12"),
        36,
    );
    for pick in [0, 1] {
        let swap = format!(
            "MOV a,5\nMOV b,9\nJZ {pick},left\npin a = R2\npin b = R1\nADD b,1\nJMP done\nleft:\npin a = R1\npin b = R2\nADD a,2\ndone:\npin a = R1\npin b = R2\nMUL a,10\nADD a,R2\nendprogram R1"
        );
        run_script(target, dir, "swap", &swap, if pick == 0 { 79 } else { 60 });
        let call = format!(
            "defn inc(x) {{\nADD x,1\nRET x\n}}\npin x = R1\nMOV x,7\nJNZ {pick},done\nMOV x,CALL inc(x)\ndone:\nendprogram R1"
        );
        run_script(target, dir, "path_call", &call, 8 - pick);
    }
    run_script(
        target,
        dir,
        "dead",
        "MOV x,9\nMOV y,4\nJZ y,out\npin y = R1\nout:\npin x = R1\nendprogram x",
        9,
    );
    run_script(
        target,
        dir,
        "numbered",
        "beginprogram\nstart:\nMOV R1,3\nJNZ R1,out\nADD R1,4\nout:\nendprogram R1",
        3,
    );
}

#[test]
fn forward_edges_require_defined_values_and_resolved_live_placements() {
    for (source, reason) in [
        ("MOV x,1\nJZ x,L\nMOV y,2\nL:\nendprogram y", "undefined"),
        (
            "MOV x,1\nJZ x,L\npin x = R2\nL:\nJZ x2,M\nunpin x\nM:",
            "undefined",
        ),
        (
            "MOV x,1\nJZ x,L\npin x = R2\nL:\nJZ 0,M\nunpin x\nM:",
            "start of the join",
        ),
        ("MOV x,1\nJMP missing", "unknown label"),
        ("MOV x,1\nx:\nx:", "duplicate label"),
        ("MOV x,1\nx:\nJMP x\nendprogram x", "unreachable"),
        ("MOV x,1\nJMP skip\nADD x,1\nskip:", "unreachable"),
        ("MOV x,1\nJLE x,L\nL:", "expects"),
        (
            "MOV x,1\nJZ x,L\npin x = R2\nL:\nendprogram x",
            "conflicting placements",
        ),
        (
            "MOV x,1\nJZ x,L\npin x = R2\nL:\nMOV z,2\nunpin x",
            "start of the join",
        ),
        (
            "MOV x,1\nJZ x,L\npin x = R2\nL:\nJMP M\nM:\nunpin x",
            "start of the join",
        ),
        (
            "MOV x,1\npin x = R1 {\nJNZ x,out\n}\npin x = R2 {\nout:\n}",
            "scoped pin",
        ),
        ("MOV x,1\nJZ x,L\npin x = R1 {\nL:\n}", "scoped pin"),
    ] {
        let error = bad::generate(source, "x86_64").unwrap_err();
        assert!(error.contains(reason), "{source}: {error}");
    }
}

// Compare counted loops against a host sum, including an empty iteration range.
fn check_loops(target: &str, dir: &std::path::Path) {
    let sample = include_str!("../examples/bad/loop-cargo.bad");
    for n in [0_u32, 1, 4, 22] {
        let source = sample.replace("MOV remaining, 4", &format!("MOV remaining, {n}"));
        run_script(target, dir, "loop_sum", &source, (1..=n).sum::<u32>() as u8);
    }
    for (name, src, result) in [
        (
            "counter",
            "MOV n,3\nMOV total,0\ntop:\nADD total,n\nSUB n,1\nJNZ n,top\nendprogram total",
            6,
        ),
        (
            "pinned",
            "MOV n,3\nMOV x,8\ntop:\npin x = R1\nSUB x,1\npin x = R2\nSUB n,1\nJNZ n,top\nendprogram R2",
            5,
        ),
        (
            "numbers",
            "MOV R1,3\nMOV R2,0\ntop:\nADD R2,R1\nSUB R1,1\nJGT R1,0,top\nendprogram R2",
            6,
        ),
        (
            "nested",
            "MOV x,0\nMOV a,3\nouter:\nMOV b,4\ninner:\nADD x,a\nSUB b,1\nJNZ b,inner\nSUB a,1\nJNZ a,outer\nendprogram x",
            24,
        ),
        (
            "continue",
            "MOV x,0\nMOV n,5\ntop:\nSUB n,1\nJEQ n,2,top\nADD x,n\nJNZ n,top\nendprogram x",
            8,
        ),
        (
            "helper",
            "defn bump(x) {\nADD x,1\nRET x\n}\nMOV n,3\nMOV x,10\ntop:\nMOV x,CALL bump(x)\nSUB n,1\nJNZ n,top\nendprogram x",
            13,
        ),
        (
            "loop_swap",
            "pin a = R1\npin b = R2\nMOV a,5\nMOV b,9\nMOV n,3\ntop:\npin a = R2\npin b = R1\nADD a,1\nSUB n,1\nJNZ n,top\nMUL a,10\nADD a,R1\nendprogram R2",
            89,
        ),
        (
            "signed_loop",
            "MOV n,-3\ntop:\nADD n,1\nJLE n,0,top\nendprogram n",
            1,
        ),
        (
            "carry",
            "MOV n,3\nMOV a,1\nMOV b,2\ntop:\nMOV tmp,a\nMOV a,b\nMOV b,tmp\nSUB n,1\nJNZ n,top\nMUL a,10\nADD a,b\nendprogram a",
            21,
        ),
    ] {
        run_script(target, dir, name, src, result);
    }
    let mut source = String::from("MOV n,3\nMOV total,0\n");
    for i in 1..=26 {
        source.push_str(&format!("MOV weight{i},{i}\n"));
    }
    source.push_str("top:\n");
    for i in 1..=26 {
        source.push_str(&format!("ADD total,weight{i}\n"));
    }
    source.push_str("SUB n,1\nJNZ n,top\nendprogram total");
    run_script(target, dir, "loop_spills", &source, (3 * 351_u32) as u8);
}

#[test]
fn loop_entry_cannot_borrow_definitions_or_hide_placement_conflicts() {
    for (source, reason) in [
        ("MOV n,3\ntop:\nADD x,1\nMOV x,1\nJNZ n,top", "undefined"),
        (
            "MOV n,0\ntop:\nJZ n,done\nMOV x,4\nJMP top\ndone:\nendprogram x",
            "undefined",
        ),
        (
            "MOV n,2\nMOV x,5\ntop:\nSUB x,1\npin x = R1\nSUB n,1\nJNZ n,top\nendprogram x",
            "conflicting placements",
        ),
        (
            "MOV n,2\nMOV x,5\ntop:\nADD n,1\npin x = R1\nJNZ n,top\nendprogram x",
            "start of the join",
        ),
        (
            "MOV n,2\npin n = R1 {\ntop:\nSUB n,1\n}\nJNZ n,top",
            "scoped pin",
        ),
    ] {
        let err = bad::generate(source, "x86_64").unwrap_err();
        assert!(err.contains(reason), "{source}: {err}");
    }
}

fn check_scope_boundaries(target: &str, dir: &std::path::Path) {
    let source = include_str!("../examples/bad/helper-cargo.bad");
    run_script(target, dir, "helper_exit", source, 42);
    run_script(
        target,
        dir,
        "helper_fallthrough",
        &source.replace("cargo, 14", "cargo, 10"),
        31,
    );
    for mode in ["INLINE", "CALL"] {
        let code = format!(
            "defn bump(x) {{\npin x = R0\nADD x,1\nRET R0\n}}\ndefn pair(x) {{\npin x = R0\nMOV y,bump(x)\nADD x,y\nRET x\n}}\npin x = R0\nMOV x,4\nMOV y,{mode} pair(x)\nADD x,y\nMOV x,{mode} pair(x)\nendprogram R0"
        );
        run_script(target, dir, "nested_alias", &code, 27);
    }
    for (name, code, expected) in [
        (
            "outward",
            "pin x = R1\nMOV x,5\npin x = R2 {\npin x = R3 {\nADD x,8\nJMP out\n}\n}\nout:\nendprogram R1",
            13,
        ),
        (
            "inner",
            "pin x = R1\nMOV x,5\npin x = R2 {\npin x = R3 {\nADD x,8\nJNZ x,out\nADD x,20\n}\nout:\nADD x,R2\n}\nendprogram R1",
            26,
        ),
        (
            "same_scope",
            "MOV n,4\npin n = R1 {\ntop:\nSUB n,1\nJNZ n,top\nADD n,6\n}\nendprogram n",
            6,
        ),
        (
            "scope_repeat",
            "pin n = R1\nMOV n,4\ntop:\npin n = R2 {\nSUB n,1\nJNZ n,top\nADD n,9\n}\nendprogram R1",
            9,
        ),
        (
            "paired_helper",
            "beginprogram\nMOV y,twice(21)\nendprogram y\ndefn twice(x) {\npin x = R1 {\nADD x,R1\n}\nRET x\n}",
            42,
        ),
    ] {
        run_script(target, dir, name, code, expected);
    }
}

#[test]
fn leaf_preserves_explicit_callee_registers() {
    let src = include_str!("../examples/bad/helper-cargo.bad");
    for (family, save, restore) in [
        ("x86_64", "pushq %rbx", "popq %rbx"),
        ("aarch64", "str x19", "ldr x19"),
        ("riscv64", "sd s2", "ld s2"),
    ] {
        let asm = bad::generate(src, family).unwrap();
        let leaf = asm.split_once("__bad_fn_weigh:").unwrap().1;
        let (_, body) = leaf
            .split_once(save)
            .expect("save before overwriting a callee register");
        assert!(body.contains(restore), "{leaf}");
    }
}

const NESTED: &str = include_str!("../examples/bad/nested-cargo.bad");
const CHAIN: &str = "defn inc(x) {\nADD x,1\nRET x\n}\ndefn mid(x) {\nMOV x,CALL inc(x)\nRET x\n}\ndefn outer(x) {\npin x = R1\nMOV y,CALL mid(x)\nADD x,y\nRET x\n}\nendprogram CALL outer(10)";

fn check_private_control(target: &str, dir: &std::path::Path) {
    run_script(target, dir, "nested_machine", NESTED, 42);
    run_script(
        target,
        dir,
        "nested_empty",
        &NESTED.replace("invoice(6)", "invoice(0)"),
        0,
    );
    run_script(target, dir, "chain", CHAIN, 21);
    let multiple = NESTED.replace(
        "MOV bill, CALL invoice(6)",
        "MOV n,3\nnext:\nMOV bill, INLINE invoice(n)\nMOV more, invoice(2)\nADD bill, more",
    );
    run_script(target, dir, "two_sites", &multiple, 18);
    let loops = "defn sum(n) {\nMOV total,0\nnext:\nADD total,n\nSUB n,1\nJNZ n,next\nRET total\n}\nMOV a,sum(4)\nMOV b,INLINE sum(5)\nADD a,b\nendprogram a";
    run_script(target, dir, "two_back_edges", loops, 25);
    let scoped = "defn adjust(x) {\npin x = R1\npin x = R2 {\nADD x,1\nJGE x,4,done\nADD x,2\n}\ndone:\nRET R1\n}\nMOV a,CALL adjust(4)\nMOV b,CALL adjust(1)\nADD a,b\nendprogram a";
    run_script(target, dir, "helper_scopes", scoped, 9);
}

#[test]
fn nested_calls_preserve_links() {
    for (family, save, restore) in [
        ("aarch64", "str x30", "ldr x30"),
        ("riscv64", "sd ra", "ld ra"),
    ] {
        let asm = bad::generate(CHAIN, family).unwrap();
        assert_eq!(asm.matches(save).count(), 2, "{asm}");
        assert_eq!(asm.matches(restore).count(), 2, "{asm}");
    }
}

#[test]
fn nested_x86_calls_align_sp() {
    let asm = bad::generate(CHAIN, "x86_64").unwrap();
    assert_eq!(asm.matches("call __bad_fn_").count(), 3);
    check_x86_alignment(&asm);
}

fn check_x86_alignment(asm: &str) {
    let mut depth = 0;
    for line in asm.lines() {
        match line.split_whitespace().next().unwrap_or_default() {
            "pushq" => depth += 8,
            "popq" => depth -= 8,
            op @ ("subq" | "addq") if line.ends_with(", %rsp") => {
                let bytes: i32 = line
                    .split('$')
                    .nth(1)
                    .unwrap()
                    .split(',')
                    .next()
                    .unwrap()
                    .parse()
                    .unwrap();
                depth += if op == "subq" { bytes } else { -bytes };
            }
            "call" => assert_eq!(depth % 16, 0, "{asm}"),
            "ret" => assert_eq!(depth, 8, "{asm}"),
            name if name.starts_with("__bad_fn_") && name.ends_with(':') => depth = 8,
            _ => {}
        }
    }
}
