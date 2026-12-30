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
    driver.push_str("return 0; }\n");
    let assembly = bad::generate(&source, family).unwrap();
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
