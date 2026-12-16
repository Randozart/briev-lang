// ── .bad contract checking — boundary proofs ──────────────────────────
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
// 2026-09-21 (bad-dialect plan): validates .bad contracts at compile time.
// The MVP proof set (what the register registry's properties license):
//
// - `[rN preserved]` — PROVEN when rN is callee-saved on the target
//   (config property), or when the label body carries balanced push/pop
//   pairs for rN. Caller-saved without pairing = loud error with the fix.
// - `[rN valid]` — PROVEN when rN maps on the target. (Full pointer
//   validity proofs deferred — documented in bad-dialect.md.)
// - Compare chains (`[sp % 16 == 0]`) — the lhs register's existence is
//   checked now; constant folding of the chain lands with the comptime
//   pass. The predicate is validated, not yet proven.
//
// Every failure states what is wrong, why (the config property that
// blocks it), and the concrete fix — house style.

use super::registry::{BadRegisters, RegProp};
use crate::ast::bad::*;

/// Shared checking context — keeps every check function at ≤5 params.
struct Ctx<'a> {
    regs: &'a BadRegisters,
    family: &'a str,
    /// Label name ("" for inline positions).
    label: &'a str,
}

/// Label-level contracts. Returns proven-proof notes (emitted as comments
/// into the .s so the proof trail is observable in the artifact).
pub fn check_label_contracts(
    label: &BadLabel,
    regs: &BadRegisters,
    family: &str,
    errors: &mut Vec<String>,
) -> Vec<String> {
    let mut proven = Vec::new();
    let ctx = Ctx {
        regs,
        family,
        label: &label.name,
    };
    let preds = label.contracts.iter().flat_map(|c| &c.preds);
    let (instrs, opaque_site, portable_site) = selected_body(label, family);
    for pred in preds {
        let reason = match pred {
            BadContractPred::Preserved(_) | BadContractPred::Frame(_) if opaque_site.is_some() => {
                opaque_site.map(|line| format!("the selected `{family}` site at line {line} has unknown register and stack effects"))
            }
            BadContractPred::Preserved(_) => portable_site.map(|line| {
                format!("register preservation has not been established for the default site row at line {line}")
            }),
            _ => None,
        };
        if let Some(reason) = reason {
            errors.push(format!(
                "contract on `{}` is unproven: {reason} - express the checked body without a site or remove the contract",
                label.name
            ));
            continue;
        }
        check_pred(pred, &instrs, &ctx, errors, &mut proven);
    }
    proven
}

/// 2026-12-16 (#299): portable site instructions take part in the body
/// check at their emitted position. Raw target rows have unknown effects.
fn selected_body<'a>(
    label: &'a BadLabel,
    family: &str,
) -> (Vec<&'a BadInstr>, Option<usize>, Option<usize>) {
    let mut instrs = Vec::new();
    let mut portable_site = None;
    for item in &label.body {
        match item {
            BadBodyItem::Instr(instr) => instrs.push(instr),
            BadBodyItem::Site(site) => match site.selected_row(family) {
                Some(row) if row.is_default => {
                    if !row.body.is_empty() {
                        portable_site.get_or_insert(site.span.line);
                        instrs.extend(&row.body);
                    }
                }
                Some(_) => return (instrs, Some(site.span.line), portable_site),
                None => {} // The emitter reports the missing target row.
            },
            _ => {}
        }
    }
    (instrs, None, portable_site)
}

/// Inline `[expr]` before an instruction.
pub fn check_inline_contract(
    instr: &BadInstr,
    regs: &BadRegisters,
    family: &str,
    errors: &mut Vec<String>,
) {
    let Some(contract) = &instr.contract else {
        return;
    };
    let ctx = Ctx {
        regs,
        family,
        label: "",
    };
    let mut proven = Vec::new();
    for pred in &contract.preds {
        check_pred(pred, &[], &ctx, errors, &mut proven);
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
    let (regs, family, label) = (ctx.regs, ctx.family, ctx.label);
    match regs.property(reg, family) {
        Some(RegProp::Callee) => {
            proven.push(format!(
                "[{} preserved] proven: callee-saved on {}",
                reg, family
            ));
        }
        Some(RegProp::Caller) | Some(RegProp::None) => {
            let (pushes, pops) = count_push_pop(reg, body);
            if pushes > 0 && pushes == pops {
                proven.push(format!(
                    "[{} preserved] proven: {} balanced push/pop pair(s)",
                    reg, pushes
                ));
            } else {
                errors.push(format!(
                    "contract `[{} preserved]` on `{}` is unproven: `{}` is caller-saved \
                     on `{}` and the body has {} push / {} pop for it - wrap the clobbering \
                     code in `push {}` ... `pop {}`, or drop the contract",
                    reg,
                    where_str(label),
                    reg,
                    family,
                    pushes,
                    pops,
                    reg,
                    reg
                ));
            }
        }
        Some(RegProp::ReadOnly) => {
            errors.push(format!(
                "contract `[{} preserved]` on `{}` is meaningless: `{}` is read-only on \
                 `{}` - a value cannot be preserved through code that cannot write it",
                reg,
                where_str(label),
                reg,
                family
            ));
        }
        None => {
            let targets = regs.known_targets(reg).join(", ");
            errors.push(format!(
                "contract `[{} preserved]` on `{}` fails: register `{}` does not exist on \
                 `{}` (it maps only to [{}]) - use a register this target has",
                reg,
                where_str(label),
                reg,
                family,
                targets
            ));
        }
    }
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

/// Static sp discipline for `[frame: N]`: track push/pop/push2/pop2
/// displacement (per-target push width), require every `call` at
/// 16-alignment, require exact restoration, and cap the high-water mark
/// at N bytes.
fn check_frame(bound: i64, body: &[&BadInstr], ctx: &Ctx, errors: &mut Vec<String>) {
    let w = ctx.regs.push_width(ctx.family);
    let mut sp: i64 = 0;
    let mut high: i64 = 0;
    for instr in body {
        match instr.mnemonic.as_str() {
            "push" => {
                sp -= w;
                high = high.max(-sp);
            }
            "pop" => sp += w,
            "push2" => {
                sp -= 2 * w;
                high = high.max(-sp);
            }
            "pop2" => sp += 2 * w,
            // Direct sp arithmetic: `sub sp, sp, 32` / `add sp, sp, 32`
            // (the operand is the portable `sp` in position 1, the
            // displacement in the last position).
            "sub" if sp_adjust(instr) => {
                sp -= last_imm(instr);
                high = high.max(-sp);
            }
            "add" if sp_adjust(instr) => sp += last_imm(instr),
            "call" if (-sp) % 16 != 0 => {
                errors.push(format!(
                    "[frame: {bound}] on `{}` violated: `call` at line {} runs with a \
                     non-16-aligned sp - pad with an even push/pop or use push2/pop2",
                    where_str(ctx.label),
                    instr.span.line
                ));
            }
            _ => {}
        }
    }
    if high > bound {
        errors.push(format!(
            "[frame: {bound}] on `{}` violated: the body stacks up to {high} bytes - \
             raise the bound or shrink the locals",
            where_str(ctx.label)
        ));
    }
    if sp != 0 {
        errors.push(format!(
            "[frame: {bound}] on `{}` violated: net sp displacement {sp} at the end - \
             every push needs its pop before returning",
            where_str(ctx.label)
        ));
    }
}

/// The raw body instruction list (local labels are layout, not ops).
/// Count `push reg` / `pop reg` instruction pairs in a body (raw operands,
/// resolved through the portable name only — exceptions are per-target and
/// counted by their textual `reg` too, since a raw body's registers still
/// map through the same table).
fn count_push_pop(reg: &str, body: &[&BadInstr]) -> (usize, usize) {
    let mut pushes = 0;
    let mut pops = 0;
    for instr in body {
        if instr.operands.len() == 1 {
            if let BadOperand::Name(name) = &instr.operands[0] {
                if name == reg {
                    match instr.mnemonic.as_str() {
                        "push" => pushes += 1,
                        "pop" => pops += 1,
                        _ => {}
                    }
                }
            }
        }
    }
    (pushes, pops)
}

fn where_str(label: &str) -> String {
    if label.is_empty() {
        "inline position".to_string()
    } else {
        format!("label `{}`", label)
    }
}
