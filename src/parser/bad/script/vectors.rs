//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Nonrecursive scripts have one live activation per definition. Each vector
//! has private storage and a pointer tracked by the normal definite-assignment
//! joins. A scalar cannot forge the internal key or take a slot's address.
use super::{
    BadDataLabel, BadDirective, BadOperand, BadProgram, BadTopLevel, Script, Span,
    functions::Functions, instr,
};
use std::collections::BTreeMap;

pub(super) type Slots = BTreeMap<(String, String), usize>;

pub(super) fn pointer(
    functions: &mut Functions<'_>,
    script: &mut Script,
    operand: &str,
    access: (bool, usize),
    span: Span,
) -> Result<BadOperand, String> {
    let name = operand.trim();
    let (write, lanes) = access;
    if name.starts_with('[') {
        return script.packed_pointer(name, write, lanes * 4);
    }
    script.name(name)?;
    let scope = functions.active.last().cloned().unwrap_or_default();
    let key = format!(".vector.{name}");
    let slot = (scope, name.to_owned());
    if let Some(width) = functions.vectors.get(&slot)
        && *width != lanes
    {
        return Err(format!(
            "vector {name} has {width} lanes. Use a different name for {lanes} lanes"
        ));
    }
    if !write {
        return script
            .defined
            .get(&key)
            .cloned()
            .map(BadOperand::Name)
            .ok_or_else(|| {
                format!("undefined vector {name}. Initialize it on every path with LOAD.{lanes}x32")
            });
    }
    let dst = slot_address(functions, script, name, lanes, span);
    script.defined.insert(key, dst.clone());
    Ok(BadOperand::Name(dst))
}

// A spill shared by multiple leaves needs a definition-local address.
// Definite assignment is tracked separately by the control-flow selector.
pub(super) fn slot_address(
    functions: &mut Functions<'_>,
    script: &mut Script,
    name: &str,
    lanes: usize,
    span: Span,
) -> String {
    let slot = (
        functions.active.last().cloned().unwrap_or_default(),
        name.to_owned(),
    );
    functions.vectors.insert(slot.clone(), lanes);
    let dst = script.fresh();
    script.body.push(instr(
        "addr",
        vec![
            BadOperand::Name(dst.clone()),
            BadOperand::Name(label(&slot)),
        ],
        span,
    ));
    dst
}

fn label((scope, name): &(String, String)) -> String {
    format!("__bad_vector.{scope}.{name}")
}

pub(super) fn emit(slots: &Slots, program: &mut BadProgram, span: Span) {
    if slots.is_empty() {
        return;
    }
    let directive = |name: &str, args: String| BadDirective {
        name: name.into(),
        args,
        span,
    };
    program
        .items
        .push(BadTopLevel::Directive(directive("section", ".bss".into())));
    program
        .items
        .push(BadTopLevel::Directive(directive(".balign", "16".into())));
    for (slot, lanes) in slots {
        program.items.push(BadTopLevel::Data(BadDataLabel {
            name: label(slot),
            directive: directive(".zero", (lanes * 4).to_string()),
            span,
        }));
    }
}
