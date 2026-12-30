//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Private machine functions have one trailing RET and register-only
//! arguments. Finish frames after allocation, when all saves are known.
use super::registry::BadRegisters;
use crate::ast::bad::{BadBodyItem, BadInstr, BadLabel, BadOperand, BadProgram, BadTopLevel};

pub(super) fn finish(
    program: &mut BadProgram,
    regs: &mut BadRegisters,
    family: &str,
) -> Result<(), String> {
    for item in &mut program.items {
        let BadTopLevel::Label(label) = item else {
            continue;
        };
        let Some(name) = label.name.strip_prefix("__bad_fn_") else {
            continue;
        };
        // Reload scratch registers can be callee-saved. Refuse spill
        // frames until those registers are covered by the save set.
        if label.body.iter().any(|op| matches!(op,BadBodyItem::Instr(i) if matches!(i.mnemonic.as_str(),"storeoff"|"loadoff"))) {
            return Err(format!("CALL to {name} needs a spill frame. Reduce live values or use INLINE"));
        }
        if label
            .body
            .iter()
            .any(|op| matches!(op,BadBodyItem::Instr(i) if i.mnemonic=="call"))
        {
            protect(label, regs, family);
        }
    }
    Ok(())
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
    let (open, close) = if family == "x86_64" {
        // CALL has already pushed eight bytes. All remaining stack traffic
        // in a spill-free private function consists of fixed GPR saves.
        let saves = label
            .body
            .iter()
            .filter(|op| matches!(op,BadBodyItem::Instr(i) if i.mnemonic=="push"))
            .count();
        if saves % 2 == 1 {
            return;
        }
        let sp = BadOperand::Name("sp".into());
        let args = vec![sp.clone(), sp, BadOperand::Int(8)];
        (frame("sub", args.clone()), frame("add", args))
    } else {
        regs.script_link(family, if family == "aarch64" { "x30" } else { "ra" });
        let link = vec![BadOperand::Name("r_link".into())];
        (frame("push", link.clone()), frame("pop", link))
    };
    label.body.insert(0, open);
    label.body.insert(label.body.len() - 1, close);
}
