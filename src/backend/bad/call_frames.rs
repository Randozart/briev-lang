//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Private machine functions have one trailing RET and register-only
//! arguments. Finish frames after allocation, when all saves are known.
use super::registry::BadRegisters;
use crate::ast::bad::{BadBodyItem, BadInstr, BadLabel, BadOperand, BadProgram, BadTopLevel};

pub(super) fn finish(program: &mut BadProgram, regs: &mut BadRegisters, family: &str) {
    if family == "x86_64" {
        return;
    }
    for item in &mut program.items {
        let BadTopLevel::Label(label) = item else {
            continue;
        };
        if !label.name.starts_with("__bad_fn_") {
            continue;
        }
        if label
            .body
            .iter()
            .any(|op| matches!(op,BadBodyItem::Instr(i) if i.mnemonic=="call"))
        {
            protect(label, regs, family);
        }
    }
}

fn protect(label: &mut BadLabel, regs: &mut BadRegisters, family: &str) {
    let frame = |op: &str, operands: Vec<BadOperand>| {
        BadBodyItem::Instr(BadInstr {
            mnemonic: op.into(),
            operands,
            contract: None,
            ack: None,
            span: label.span,
        })
    };
    regs.script_link(family, if family == "aarch64" { "x30" } else { "ra" });
    let link = vec![BadOperand::Name("r_link".into())];
    let (open, close) = (frame("push", link.clone()), frame("pop", link));
    label.body.insert(0, open);
    label.body.insert(label.body.len() - 1, close);
}
