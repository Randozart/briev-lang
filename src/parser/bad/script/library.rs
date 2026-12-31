//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Opt-in Linux script primitives. System calls cross the ordinary call
//! boundary so that live values see the same clobber rules as private calls.
use super::{BadLabel, BadOperand, BadTopLevel, Script, Span, instr};
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Imports(BTreeSet<&'static str>);

impl Imports {
    pub fn module(line: &str) -> Option<&'static str> {
        match line {
            "import std.io" => Some("std.io"),
            "import std.system" => Some("std.system"),
            "import std.simd" => Some("std.simd"),
            "import std.hardware" => Some("std.hardware"),
            _ => None,
        }
    }

    pub fn add(&mut self, module: &'static str) -> Result<(), String> {
        if !self.0.insert(module) {
            return Err(format!(
                "duplicate import {module}. Keep one import per library"
            ));
        }
        Ok(())
    }

    pub fn simd(&self) -> bool {
        self.0.contains("std.simd")
    }

    pub fn hardware(&self) -> bool {
        self.0.contains("std.hardware")
    }

    pub fn owner(&self, name: &str) -> Option<&'static str> {
        let module = match name {
            "read" | "write" => "std.io",
            "getpid" | "sched_yield" | "monotonic" => "std.system",
            "fence" => "std.hardware",
            _ => return None,
        };
        self.0.contains(module).then_some(module)
    }
}

pub(super) fn check(
    name: &str,
    params: &[&str],
    real: bool,
    script: &mut Script,
) -> Result<(), String> {
    match (name, params, real) {
        ("read" | "write", [address, count], true) => script.check_io(name, address, count),
        ("read" | "write", _, _) => {
            Err(format!("use CALL {name}(address, byte_count) with std.io"))
        }
        ("monotonic", [address], true) => script.check_clock(address),
        ("monotonic", _, _) => Err("use CALL monotonic(buffer.addr) with std.system".into()),
        ("fence", _, _) => Err("fence has no result. Write fence() as a separate statement".into()),
        (_, [], true) => Ok(()),
        _ => Err(format!("use CALL {name}() with std.system")),
    }
}

// ABI slot three is available for the descriptor, CLOCK_MONOTONIC or
// zero filler. The parallel syscall recipe reads arguments before writes.
pub(super) fn wrapper(name: &str, abi: &[String], span: Span) -> BadTopLevel {
    let reg = |i: usize| BadOperand::Name(abi[i].clone());
    let (syscall, constant, second, third) = match name {
        "read" | "write" => (name, i64::from(name == "write"), 0, 1),
        "monotonic" => ("clock_gettime", 1, 0, 2),
        _ => (name, 0, 2, 2),
    };
    BadTopLevel::Label(BadLabel {
        name: format!("__bad_fn_{name}"),
        local: false,
        contracts: Vec::new(),
        body: vec![
            instr("mov", vec![reg(2), BadOperand::Int(constant)], span),
            instr(
                "syscall",
                vec![
                    BadOperand::Name(syscall.into()),
                    reg(2),
                    reg(second),
                    reg(third),
                ],
                span,
            ),
            instr("ret", vec![], span),
        ],
        reserved_regs: abi[..3].to_vec(),
        symbolic: true,
        span,
    })
}
