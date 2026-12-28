// ── .bad contract checking — boundary proofs ──────────────────────────
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
// 2026-09-21 (bad-dialect plan): validates .bad contracts at compile time.
// The MVP proof set (what the register registry's properties license):
//
// - `[rN preserved]` — prove that the entry value reaches the return.
//   The ABI classification alone supplies no evidence about this body.
// - `[rN valid]` — PROVEN when rN maps on the target. (Full pointer
//   validity proofs deferred — documented in bad-dialect.md.)
// - Compare chains (`[sp % 16 == 0]`) — the lhs register's existence is
//   checked now; constant folding of the chain lands with the comptime
//   pass. The predicate is validated, not yet proven.
//
// Every failure states what is wrong, why (the config property that
// blocks it), and the concrete fix — house style.

use super::registry::{BadIsa, BadRegisters, RegProp};
use crate::ast::bad::*;
use std::collections::HashMap;

/// Shared checking context — keeps every check function at ≤5 params.
pub(super) struct Ctx<'a> {
    pub(super) regs: &'a BadRegisters,
    pub(super) isa: &'a BadIsa,
    pub(super) aliases: &'a HashMap<String, String>,
    pub(super) family: &'a str,
    /// Label name ("" for inline positions).
    pub(super) label: &'a str,
}

/// Label-level contracts. Returns proven-proof notes (emitted as comments
/// into the .s so the proof trail is observable in the artifact).
pub(super) fn check_label_contracts(
    label: &BadLabel,
    ctx: &Ctx,
    errors: &mut Vec<String>,
) -> Vec<String> {
    let mut proven = Vec::new();
    let family = ctx.family;
    let preds = label.contracts.iter().flat_map(|c| &c.preds);
    let (instrs, unknown) = selected_body(label, family);
    for pred in preds {
        let needs_body = matches!(
            pred,
            BadContractPred::Preserved(_) | BadContractPred::Frame(_)
        );
        if let Some(reason) = unknown.as_ref().filter(|_| needs_body) {
            errors.push(format!(
                "contract on `{}` is unproven: {reason} - use a body with known portable effects",
                label.name
            ));
            continue;
        }
        check_pred(pred, &instrs, ctx, errors, &mut proven);
    }
    proven
}

/// 2026-12-16 (#299): portable site instructions take part in the body
/// check at their emitted position. Raw target rows have unknown effects.
fn selected_body<'a>(label: &'a BadLabel, family: &str) -> (Vec<&'a BadInstr>, Option<String>) {
    let mut instrs = Vec::new();
    for item in &label.body {
        match item {
            BadBodyItem::Instr(instr) => instrs.push(instr),
            BadBodyItem::Site(site) => match site.selected_row(family) {
                Some(row) if row.is_default => instrs.extend(&row.body),
                Some(_) => {
                    return (
                        instrs,
                        Some(format!(
                            "the selected `{family}` target row at line {} has unknown register and stack effects",
                            site.span.line
                        )),
                    );
                }
                None => {
                    return (
                        instrs,
                        Some(format!("no target row is selected for `{family}`")),
                    );
                }
            },
            BadBodyItem::Local(_) => {}
            _ => {
                return (
                    instrs,
                    Some("the body contains structured or raw effects".into()),
                );
            }
        }
    }
    (instrs, None)
}

/// Inline `[expr]` before an instruction.
pub(super) fn check_inline_contract(instr: &BadInstr, ctx: &Ctx, errors: &mut Vec<String>) {
    let Some(contract) = &instr.contract else {
        return;
    };
    let mut proven = Vec::new();
    for pred in &contract.preds {
        check_pred(pred, &[], ctx, errors, &mut proven);
    }
}

pub fn check_data_label(_d: &BadDataLabel, _errors: &mut Vec<String>) {
    // Data labels carry no contracts in the MVP grammar; the parser
    // validated the identifier and directive shape.
}

fn check_pred(
    pred: &BadContractPred,
    body: &[&BadInstr],
    ctx: &Ctx,
    errors: &mut Vec<String>,
    proven: &mut Vec<String>,
) {
    let (regs, family, label) = (ctx.regs, ctx.family, ctx.label);
    match pred {
        BadContractPred::Preserved(reg) => {
            check_preserved(reg, body, ctx, errors, proven);
        }
        BadContractPred::Valid(reg) => {
            if !regs.exists(reg, family) {
                let targets = regs.known_targets(reg).join(", ");
                errors.push(format!(
                    "contract `[{} valid]` on `{}` fails: register `{}` does not exist on \
                     `{}` (it maps only to [{}]) - use a register this target has",
                    reg,
                    where_str(label),
                    reg,
                    family,
                    targets
                ));
            } else {
                proven.push(format!(
                    "[{} valid] proven: register is mapped on {}",
                    reg, family
                ));
            }
        }
        BadContractPred::Frame(bound) => {
            check_frame(*bound, body, ctx, errors);
        }
        BadContractPred::Compare { lhs, ops } => {
            if !regs.exists(lhs, family) {
                errors.push(format!(
                    "contract on `{}` fails: `{}` is not a register on `{}` - compare \
                     chains range over registers",
                    where_str(label),
                    lhs,
                    family
                ));
            }
            if ops.is_empty() {
                errors.push(format!(
                    "contract on `{}` has an empty comparison chain",
                    where_str(label)
                ));
            }
            // Constant folding of the chain lands with the comptime pass;
            // shape is validated here.
        }
    }
}

fn check_preserved(
    reg: &str,
    body: &[&BadInstr],
    ctx: &Ctx,
    errors: &mut Vec<String>,
    proven: &mut Vec<String>,
) {
    let label = where_str(ctx.label);
    let family = ctx.family;
    if ctx.aliases.contains_key(reg) {
        errors.push(format!("contract `[{reg} preserved]` on {label} names an alias - use an unshadowed portable register"));
        return;
    }
    let Some(property) = ctx.regs.property(reg, family) else {
        errors.push(format!("contract `[{reg} preserved]` on {label} fails: register `{reg}` does not exist on `{family}` - use a mapped register"));
        return;
    };
    if property == RegProp::ReadOnly {
        errors.push(format!("contract `[{reg} preserved]` on {label} is unnecessary: `{reg}` is read-only on `{family}`"));
        return;
    }
    match prove_preserved(reg, body, ctx) {
        Ok(()) => proven.push(format!("[{reg} preserved] proven: entry value reaches the return")),
        Err(reason) => errors.push(format!(
            "contract `[{reg} preserved]` on {label} is unproven: {reason} - retain the entry value or restore it with a matching `push {reg}` and `pop {reg}` on the checked path"
        )),
    }
}

// #299 (2026-12-16): only a selected portable instruction with modeled
// effects can carry a proof. Extend this classifier with effect evidence
// when qualifying new instruction forms. Unknown effects fence contracts.
fn ordinary_effect(op: &str) -> bool {
    matches!(
        op,
        "nop"
            | "mov"
            | "addr"
            | "add"
            | "sub"
            | "mul"
            | "cmp"
            | "load"
            | "fadd"
            | "fsub"
            | "fmul"
            | "fdiv"
            | "fload"
    )
}

fn writes_control(instr: &BadInstr, ctx: &Ctx) -> bool {
    writes(instr, "sp", ctx) || writes(instr, "pc", ctx)
}

fn register_fmov(instr: &BadInstr) -> bool {
    instr.mnemonic == "fmov" && matches!(instr.operands.get(1), Some(BadOperand::Name(_)))
}

fn writes(instr: &BadInstr, reg: &str, ctx: &Ctx) -> bool {
    let op = &instr.mnemonic;
    let aliases = |name: &str| {
        let name = ctx.aliases.get(name).map(String::as_str).unwrap_or(name);
        name == reg
            || ctx
                .regs
                .resolve_alias(name, ctx.family)
                .is_some_and(|(canonical, _)| canonical == reg)
    };
    ctx.isa.clobbers(op).iter().any(|name| name == reg)
        || ctx.isa.roles(op).into_iter().flat_map(|roles| &roles.defs).any(|&index| {
            matches!(instr.operands.get(index), Some(BadOperand::Name(name)) if aliases(name))
        })
}

// A local comparison can materialize an integer through a plain register
// move without a stack adjustment. This proves no register preservation.
// Check both candidates because alias overlap can force the second one.
fn stack_free_branch_load(instr: &BadInstr, ctx: &Ctx) -> bool {
    if !portable_branch(instr)
        || !matches!(
            instr.operands.as_slice(),
            [BadOperand::Name(_), BadOperand::Int(_), BadOperand::Name(_)]
        )
        || ctx.aliases.contains_key("mov")
    {
        return false;
    }
    let Some(mov) = ctx.isa.lookup("mov", ctx.family) else {
        return false;
    };
    if mov.select(true).form == super::registry::LoweringForm::Materialize {
        return false;
    }
    [
        ctx.regs.scratch_int(ctx.family),
        ctx.regs.scratch_int2(ctx.family),
    ]
    .into_iter()
    .all(|candidate| {
        candidate.is_some_and(|name| {
            !ctx.aliases.contains_key(name)
                && ctx.regs.property(name, ctx.family) == Some(RegProp::Caller)
        })
    })
}

fn check_instruction(instr: &BadInstr, ctx: &Ctx) -> Result<(), String> {
    let op = instr.mnemonic.as_str();
    if ctx.aliases.contains_key(op) || ctx.isa.arity(op) != Some(instr.operands.len()) {
        return Err(format!(
            "unknown instruction form at line {}",
            instr.span.line
        ));
    }
    let Some(lowering) = ctx.isa.lookup(op, ctx.family) else {
        return Err(format!(
            "effects of `{op}` at line {} are unknown",
            instr.span.line
        ));
    };
    if matches!(lowering.imm, super::registry::ImmHandling::Illegal)
        && instr
            .operands
            .iter()
            .any(|operand| matches!(operand, BadOperand::Int(_) | BadOperand::Float(_)))
        && !stack_free_branch_load(instr, ctx)
    {
        return Err(format!(
            "implicit operand materialization at line {} is unproven",
            instr.span.line
        ));
    }
    if instr
        .operands
        .iter()
        .any(|op| matches!(op, BadOperand::Expr(_)))
    {
        return Err(format!(
            "operand effects at line {} are unknown",
            instr.span.line
        ));
    }
    Ok(())
}

fn prove_preserved(reg: &str, body: &[&BadInstr], ctx: &Ctx) -> Result<(), String> {
    let mut entry = true;
    let mut saves = Vec::new();
    for instr in body {
        check_instruction(instr, ctx)?;
        match instr.mnemonic.as_str() {
            "ret" if entry && saves.is_empty() => return Ok(()),
            "ret" => {
                return Err(format!(
                    "entry `{reg}` or stack is not restored at return on line {}",
                    instr.span.line
                ));
            }
            "push" | "pop" | "push2" | "pop2" if reg != "sp" => {
                apply_save(instr, reg, ctx, &mut saves, &mut entry)?;
            }
            op if ordinary_effect(op) || register_fmov(instr) => {
                if writes_control(instr, ctx) {
                    return Err(format!(
                        "line {} may change the stack or saved values",
                        instr.span.line
                    ));
                }
                entry &= !writes(instr, reg, ctx);
            }
            op => {
                return Err(format!(
                    "effects of `{op}` at line {} are outside the straight-line proof",
                    instr.span.line
                ));
            }
        }
    }
    Err("the checked body has no explicit return".into())
}

fn apply_save(
    instr: &BadInstr,
    reg: &str,
    ctx: &Ctx,
    saves: &mut Vec<bool>,
    entry: &mut bool,
) -> Result<(), String> {
    let op = instr.mnemonic.as_str();
    if writes_control(instr, ctx) || ctx.family.starts_with("thumb") && instr.operands.len() > 1 {
        return Err(format!(
            "stack operand ordering at line {} is unproven",
            instr.span.line
        ));
    }
    let operands = instr
        .operands
        .iter()
        .map(|operand| stack_register(operand, ctx))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| {
            format!(
                "use full-width portable registers in stack operations at line {}",
                instr.span.line
            )
        })?;
    if matches!(op, "push" | "push2") {
        saves.extend(operands.into_iter().map(|name| name == reg && *entry));
        return Ok(());
    }
    for name in operands {
        let saved = saves
            .pop()
            .ok_or_else(|| format!("no corresponding save at line {}", instr.span.line))?;
        if name == reg {
            *entry = saved;
        }
    }
    Ok(())
}

fn stack_register<'a>(operand: &'a BadOperand, ctx: &Ctx) -> Option<&'a str> {
    let BadOperand::Name(name) = operand else {
        return None;
    };
    if ctx.aliases.contains_key(name)
        || matches!(name.as_str(), "sp" | "pc")
        || name.starts_with('f')
    {
        return None;
    }
    ctx.regs.resolve(name, ctx.family).map(|_| name.as_str())
}

/// `op sp, sp, imm` shape test for frame tracking.
fn sp_adjust(instr: &BadInstr) -> bool {
    instr.operands.len() == 3
        && matches!(&instr.operands[0], BadOperand::Name(n) if n == "sp")
        && matches!(&instr.operands[1], BadOperand::Name(n) if n == "sp")
        && matches!(instr.operands[2], BadOperand::Int(_))
}

fn last_imm(instr: &BadInstr) -> i64 {
    match instr.operands.last() {
        Some(BadOperand::Int(n)) => *n,
        _ => 0,
    }
}

/// #299 (2026-12-16): use the selected portable stack templates and
/// stop at the reachable return. Unknown control flow or SP writes leave
/// the frame unproven. Extend the effect model before accepting new forms.
fn check_frame(bound: i64, body: &[&BadInstr], ctx: &Ctx, errors: &mut Vec<String>) {
    let mut sp = 0i128;
    let mut high = 0;
    let fixed_stack = body
        .iter()
        .all(|instr| frame_delta(instr, ctx) == Some(0) || portable_branch(instr));
    for instr in body {
        if let Err(reason) = check_instruction(instr, ctx) {
            errors.push(frame_error(bound, ctx, &reason));
            return;
        }
        let delta = frame_delta(instr, ctx)
            .or_else(|| (fixed_stack && portable_branch(instr)).then_some(0));
        let Some(delta) = delta else {
            errors.push(frame_error(bound, ctx, &format!(
                "stack effects of `{}` at line {} are unknown - use checked portable stack operations",
                instr.mnemonic, instr.span.line
            )));
            return;
        };
        match instr.mnemonic.as_str() {
            "ret" if !fixed_stack => break,
            "call" if sp % 16 != 0 => errors.push(frame_error(bound, ctx, &format!(
                "`call` at line {} runs with a non-16-aligned sp - align the stack before calling",
                instr.span.line
            ))),
            _ => {}
        }
        sp += delta;
        high = high.max(-sp);
        if sp > 0 {
            errors.push(frame_error(
                bound,
                ctx,
                "stack adjustment crosses the entry stack pointer",
            ));
            return;
        }
    }
    if high > i128::from(bound) {
        errors.push(frame_error(
            bound,
            ctx,
            &format!("the body stacks up to {high} bytes - raise the bound or shrink the locals"),
        ));
    }
    if sp != 0 {
        errors.push(frame_error(
            bound,
            ctx,
            &format!("net sp displacement {sp} at the exit - restore the stack before exiting"),
        ));
    }
}

fn frame_error(bound: i64, ctx: &Ctx, reason: &str) -> String {
    format!(
        "[frame: {bound}] on `{}` is unproven: {reason}",
        where_str(ctx.label)
    )
}

// A branch cannot skip a stack change when every instruction has zero
// displacement. Keep the existing stack-free stdlib loops verifiable.
fn portable_branch(instr: &BadInstr) -> bool {
    matches!(
        instr.mnemonic.as_str(),
        "jmp"
            | "jset"
            | "jclear"
            | "jeq"
            | "jne"
            | "jz"
            | "jnz"
            | "jlt"
            | "jle"
            | "jgt"
            | "jge"
            | "jlo"
            | "jls"
            | "jhi"
            | "jhs"
    ) && matches!(instr.operands.last(), Some(BadOperand::Name(label)) if label.starts_with('.'))
}

fn frame_delta(instr: &BadInstr, ctx: &Ctx) -> Option<i128> {
    let width = i128::from(ctx.regs.push_width(ctx.family));
    let pair = if ctx.family.starts_with("aarch64") || ctx.family.starts_with("riscv64") {
        width
    } else {
        2 * width
    };
    match instr.mnemonic.as_str() {
        "push"
            if instr
                .operands
                .iter()
                .all(|arg| stack_register(arg, ctx).is_some()) =>
        {
            Some(-width)
        }
        "pop"
            if instr
                .operands
                .iter()
                .all(|arg| stack_register(arg, ctx).is_some()) =>
        {
            Some(width)
        }
        "push2"
            if instr
                .operands
                .iter()
                .all(|arg| stack_register(arg, ctx).is_some()) =>
        {
            Some(-pair)
        }
        "pop2"
            if instr
                .operands
                .iter()
                .all(|arg| stack_register(arg, ctx).is_some()) =>
        {
            Some(pair)
        }
        "ret" | "call" | "store" | "fstore" | "stb" | "sth" | "storeoff" => Some(0),
        "ldb" | "ldub" | "ldh" | "lduh" | "loadoff" if !writes_control(instr, ctx) => Some(0),
        "sub" if sp_adjust(instr) => Some(-i128::from(last_imm(instr))),
        "add" if sp_adjust(instr) => Some(i128::from(last_imm(instr))),
        op if (ordinary_effect(op) || register_fmov(instr)) && !writes_control(instr, ctx) => {
            Some(0)
        }
        _ => None,
    }
}

fn where_str(label: &str) -> String {
    if label.is_empty() {
        "inline position".to_string()
    } else {
        format!("label `{}`", label)
    }
}
