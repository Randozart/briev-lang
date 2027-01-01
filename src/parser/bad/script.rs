// ── .bad standalone integer scripts ────────────────────────────
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Linux process scripts share the ordinary .bad instruction and allocation pipeline.
//! Only a standalone root may supply an implicit entry. Imports use parse_bad.

mod assets;
pub(crate) use assets::{Assets, Dependency};
mod data;
mod dispatch;
mod flow;
mod functions;
pub(crate) mod hints;
mod library;
mod loops;
pub(crate) mod packed;
pub(crate) mod pipeline;
mod placement;
mod scopes;
mod vectors;
use super::{Parser, is_ident, split_ws};
use crate::ast::bad::*;
use crate::backend::bad::registry::BadRegisters;
use crate::errors::Span;
use functions::Functions;
use placement::Placement;
pub(crate) type PinRanges = std::collections::BTreeMap<String, Vec<(u32, u32)>>;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Default)]
pub(crate) struct Calls {
    pub outlined: BTreeSet<usize>,
    pub sites: BTreeMap<usize, Site>,
    pub packed: BTreeMap<usize, packed::Decision>,
    pub pipelines: BTreeMap<usize, pipeline::Decision>,
    pub hints: BTreeMap<usize, hints::Decision>,
}

#[derive(Clone, serde::Serialize)]
pub(crate) struct Site {
    pub line: usize,
    pub callee: String,
    pub request: &'static str,
}

pub(crate) fn standalone(
    source: &str,
    target: &str,
    assets: &mut Assets,
    (isa, regs): (&crate::backend::bad::registry::BadIsa, &BadRegisters),
    calls: &mut Calls,
) -> Result<Option<(BadProgram, PinRanges)>, String> {
    let mut parser = Parser::new(source);
    // Trimmed slices retain their original location even with CRLF and indentation.
    for (offset, text, _) in &mut parser.lines {
        *offset = text.as_ptr() as usize - source.as_ptr() as usize;
    }
    let family = target.split('-').next().unwrap_or_default();
    let (prefix, code) = data::Data::split(&parser.lines);
    let joined;
    let logical: Vec<_>;
    let code = if code.iter().any(|l| l.1.starts_with("|>")) {
        joined = pipeline::join(code);
        logical = joined
            .iter()
            .map(|(off, text, line)| (*off, text.as_ref(), *line))
            .collect();
        &logical[..]
    } else {
        code
    };
    let abi = regs.abi_args(family);
    let Some((mut functions, lines)) = Functions::collect(code, &abi, family, regs, isa)? else {
        return Ok(None);
    };
    let data = data::Data::parse(prefix, family, assets)?;
    let linux = matches!(
        target.strip_prefix(family),
        Some(
            "" | "-linux-gnu"
                | "-linux-musl"
                | "-unknown-linux-gnu"
                | "-unknown-linux-musl"
                | "-pc-linux-gnu"
        )
    );
    if !matches!(family, "x86_64" | "aarch64" | "riscv64") || !linux {
        return Err(format!(
            "scripts require Linux on x86_64, aarch64 or riscv64, got {target}. Use an explicit machine entry for this profile"
        ));
    }
    let paired = lines[0].1 == "beginprogram";
    functions.objects = data.objects.clone();
    functions.imports = data.imports;
    functions.validate()?;
    functions.calls = std::mem::take(calls);
    let entry = &lines[usize::from(paired)..];
    let mut script = lower_region(
        entry,
        &mut functions,
        Script {
            objects: data.objects,
            ..Script::default()
        },
    )?;
    if paired && script.status.is_none() {
        return Err("unclosed beginprogram: add endprogram on its own line".into());
    }
    let span = Span::new(0, source.len(), parser.lines[0].2, 0);
    let ranges = script.placement.finish()?;
    let mut program = functions.finish(script, span)?;
    program.items.extend(data.items);
    *calls = functions.calls;
    Ok(Some((program, ranges)))
}

// Replay only when a back edge adds placement facts. The first entry
// always supplies the definition set, even if an iteration writes more.
fn lower_region(
    lines: &[(usize, &str, usize)],
    functions: &mut Functions<'_>,
    seed: Script,
) -> Result<Script, String> {
    let mut headers = loops::discover(lines);
    let labels = scopes::labels(lines)?;
    let budget = functions.budget;
    for _ in 0..16 {
        functions.budget = budget;
        let mut flow = flow::Flow::new(headers.clone(), labels.clone());
        let script = lower_pass(lines, functions, &mut flow, seed.clone())?;
        let returns = flow.falls_through();
        let next = flow.finish()?;
        if !seed.namespace.is_empty() && !returns {
            return Err("unreachable RET. Add a path to the end of the definition".into());
        }
        if next == headers {
            return Ok(script);
        }
        headers = next;
    }
    Err("loop placement analysis exceeded 16 passes. Simplify the nested joins or pin values at their headers".into())
}

fn lower_pass(
    lines: &[(usize, &str, usize)],
    functions: &mut Functions<'_>,
    flow: &mut flow::Flow,
    mut script: Script,
) -> Result<Script, String> {
    let allocation = packed::allocation::plan(lines, functions.family);
    let mut resume = 0;
    for (i, &(offset, text, line)) in lines.iter().enumerate() {
        if i < resume {
            continue;
        }
        let span = Span::new(offset, offset + text.len(), line, 0);
        let mut run = || -> Result<(), String> {
            if script.status.is_none() && flow.handle(&mut script, text, span, &lines[i + 1..])? {
                return Ok(());
            }
            if let Some(batch) = allocation.get(&i) {
                batch.lower(functions, &mut script, span)?;
                resume = batch.end;
                return Ok(());
            }
            functions.line(&mut script, text, span)
        };
        run().map_err(|e| format!("bad: line {line}: {e}"))?;
    }
    Ok(script)
}

fn starts_script(line: &str) -> bool {
    let (word, _) = split_ws(line);
    if word.ends_with(':') {
        return false;
    }
    if line.contains("|>") || hints::recognizes(word) || packed::parse(line).is_some() {
        return true;
    }
    let op = word.split(['.', '(']).next().unwrap_or_default();
    matches!(
        op.to_ascii_lowercase().as_str(),
        "mov" | "add" | "sub" | "mul" | "and" | "or" | "xor" | "load" | "store"
    ) || matches!(word, "beginprogram" | "endprogram" | "pin" | "unpin")
}

#[derive(Default, Clone)]
struct Script {
    objects: data::Objects,
    body: Vec<BadBodyItem>,
    defined: HashMap<String, String>,
    placement: Placement,
    conflicts: BTreeMap<String, BTreeSet<String>>,
    resolving: bool,
    loop_header: bool,
    late: BTreeSet<String>,
    helper_pins: BTreeSet<String>,
    numbered_used: BTreeSet<String>,
    next_id: usize,
    namespace: String,
    outgoing: usize,
    numbered: Option<bool>,
    status: Option<(BadOperand, Span)>,
}

fn literal(text: &str, width: u32) -> Result<i64, String> {
    let value = match text.strip_prefix("0x") {
        Some(hex) if hex.bytes().all(|b| b.is_ascii_hexdigit()) => i128::from_str_radix(hex, 16),
        Some(_) => return Err(format!("invalid hexadecimal literal {text}")),
        None if text.starts_with("0b") && text[2..].bytes().all(|b| matches!(b, b'0' | b'1')) => {
            i128::from_str_radix(&text[2..], 2)
        }
        None => text.parse::<i128>(),
    }
    .map_err(|_| format!("invalid integer `{text}`: use decimal or 0x hexadecimal"))?;
    if value < -(1_i128 << (width - 1)) || value >= (1_i128 << width) {
        return Err(format!(
            "`{text}` does not fit {width} bits. Choose a wider operation"
        ));
    }
    Ok(value as i64)
}

fn width(text: &str) -> Result<u32, String> {
    match text.trim() {
        "8" => Ok(8),
        "16" => Ok(16),
        "32" => Ok(32),
        "64" => Ok(64),
        _ => Err(format!("invalid width `{text}`: choose 8, 16, 32 or 64")),
    }
}

/// Validate every arm, even if it is inactive for this build.
fn selected_width(list: &str, family: &str) -> Result<u32, String> {
    let mut fields = list.split(',');
    let mut selected = width(fields.next().unwrap_or_default())?;
    let mut seen = std::collections::HashSet::new();
    for field in fields {
        let (key, bits) = field
            .split_once(':')
            .ok_or("expected family:width after the fallback width")?;
        let key = key.trim();
        if !matches!(key, "x86_64" | "aarch64" | "riscv64") {
            return Err(format!(
                "unknown script target `{key}`. Choose x86_64, aarch64 or riscv64"
            ));
        }
        if !seen.insert(key) {
            return Err(format!(
                "duplicate width for `{key}`. Keep one override per family"
            ));
        }
        let bits = width(bits)?;
        if key == family {
            selected = bits;
        }
    }
    Ok(selected)
}

fn operation<'a>(piece: &'a str, family: &str) -> Result<(String, u32, &'a str), String> {
    let (word, args) = split_ws(piece);
    let (op, bits, args) = if let Some((op, _)) = word.split_once('(') {
        let (list, tail) = piece[op.len() + 1..]
            .split_once(')')
            .ok_or("close the width list with )")?;
        if !tail.starts_with(char::is_whitespace) {
            return Err("put a space and operands after the width list".into());
        }
        (op, selected_width(list, family)?, tail.trim())
    } else {
        let (op, bits) = word.split_once('.').unwrap_or((word, "64"));
        (op, width(bits)?, args)
    };
    let op = op.to_ascii_lowercase();
    if !matches!(
        op.as_str(),
        "mov" | "add" | "sub" | "mul" | "and" | "or" | "xor" | "load" | "store"
    ) {
        return Err(format!(
            "unsupported script instruction `{word}`: use MOV, ADD, SUB, MUL, AND, OR, XOR, LOAD or STORE"
        ));
    }
    Ok((op, bits, args))
}

impl Script {
    fn name(&mut self, text: &str) -> Result<String, String> {
        if !is_ident(text) || text.contains('.') || !text.is_ascii() {
            return Err(format!(
                "invalid script name `{text}`: use an identifier or R0 through R25"
            ));
        }
        let lower = text.to_ascii_lowercase();
        if matches!(lower.as_str(), "sp" | "pc") {
            return Err(format!(
                "reserved register `{text}`: choose another script name"
            ));
        }
        let index = lower
            .strip_prefix('r')
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()));
        let numbered = index.is_some();
        if self.numbered.get_or_insert(numbered) != &numbered {
            return Err(
                "cannot mix numbered and symbolic script registers yet. Use one naming style"
                    .into(),
            );
        }
        if let Some(i) = index {
            let n = i.parse::<u8>().unwrap_or(u8::MAX);
            if n > 25 || i != n.to_string() {
                return Err(format!("unknown register `{text}`: use R0 through R25"));
            }
            self.numbered_used.insert(lower.clone());
            return Ok(lower);
        }
        Ok(text.into())
    }

    fn fresh(&mut self) -> String {
        self.next_id += 1;
        format!("v{}", self.next_id)
    }

    fn read(&mut self, text: &str, width: u32) -> Result<BadOperand, String> {
        if let Some((name, field)) = text.split_once('.') {
            return self.property(name, field, width);
        }
        if !is_ident(text) {
            return literal(text, width).map(BadOperand::Int);
        }
        let lower = text.to_ascii_lowercase();
        if let Some(owner) = self.placement.owner(&lower) {
            return self
                .defined
                .get(owner)
                .cloned()
                .map(BadOperand::Name)
                .ok_or_else(|| format!("uninitialized pin on {text}. Write {owner} first"));
        }
        if let Some((name, choices)) = self
            .conflicts
            .iter()
            .find(|(n, c)| n.as_str() == text || (lower.starts_with('r') && c.contains(&lower)))
        {
            return Err(format!(
                "conflicting placements for {name}: {choices:?}. Start the join with pin or unpin {name}"
            ));
        }
        let name = self.name(text)?;
        self.defined
            .get(&name)
            .cloned()
            .map(BadOperand::Name)
            .ok_or_else(|| format!("undefined value `{text}`: write it with MOV before reading it"))
    }

    fn instruction(&mut self, op: &str, width: u32, args: &str, span: Span) -> Result<(), String> {
        if matches!(op, "load" | "store") {
            return self.memory(op, width, args, span);
        }
        let parts: Vec<_> = args.split(',').map(str::trim).collect();
        let (dst, inputs) = match (op, parts.as_slice()) {
            ("mov", [dst, src]) => (*dst, vec![self.read(src, width)?]),
            ("mov", _) => return Err("MOV requires a destination and one source".into()),
            (_, [dst, rhs]) => (*dst, vec![self.read(dst, width)?, self.read(rhs, width)?]),
            (_, [dst, lhs, rhs]) => (*dst, vec![self.read(lhs, width)?, self.read(rhs, width)?]),
            _ => {
                return Err(format!(
                    "{op} requires a destination and one or two sources"
                ));
            }
        };
        self.write(dst, (op, width), inputs, span)
    }

    fn write(
        &mut self,
        dst: &str,
        (op, width): (&str, u32),
        inputs: Vec<BadOperand>,
        span: Span,
    ) -> Result<(), String> {
        let name = self.name(dst)?;
        self.conflicts.remove(&name);
        self.late.remove(&name);
        // A fresh result keeps old operands live, including SUB a, b, a.
        let numbered = self.numbered == Some(true);
        let result = match self.placement.live.get(&name) {
            Some(reg) => reg.clone(),
            None if numbered => name.clone(),
            None => self.fresh(),
        };
        self.defined.insert(name, result.clone());
        self.emit(BadOperand::Name(result), (op, width), inputs, span);
        Ok(())
    }

    fn emit(
        &mut self,
        dest: BadOperand,
        (op, width): (&str, u32),
        mut inputs: Vec<BadOperand>,
        span: Span,
    ) {
        if op != "mov" && !op.starts_with("__mem_") {
            self.prepare_inputs(op, &dest, &mut inputs, span);
        }
        let mut operands = vec![dest.clone()];
        operands.extend(inputs);
        self.body.push(instr(op, operands, span));
        // Low-product and wrapping arithmetic commute with truncation. Logical
        // shifts avoid a 32-bit mask that some targets cannot encode inline.
        if width < 64 {
            for shift in ["shl", "shr"] {
                self.body.push(instr(
                    shift,
                    vec![
                        dest.clone(),
                        dest.clone(),
                        BadOperand::Int(i64::from(64 - width)),
                    ],
                    span,
                ));
            }
        }
    }

    fn prepare_inputs(
        &mut self,
        op: &str,
        dest: &BadOperand,
        inputs: &mut [BadOperand],
        span: Span,
    ) {
        for (index, input) in inputs.iter_mut().enumerate() {
            // Register forms accept the entire literal range on every target.
            let overlap = op == "sub" && index == 1 && input == dest;
            if matches!(input, BadOperand::Int(_)) || overlap {
                let tmp = BadOperand::Name(self.fresh());
                self.body
                    .push(instr("mov", vec![tmp.clone(), input.clone()], span));
                *input = tmp;
            }
        }
    }

    fn finish(mut self, span: Span, mut reserved_regs: Vec<String>) -> BadProgram {
        let (status, end) = self.status.unwrap_or((BadOperand::Int(0), span));
        let r0 = BadOperand::Name("r0".into());
        self.body.push(instr("mov", vec![r0.clone(), status], end));
        reserved_regs.extend(self.helper_pins);
        // Never allocate a temporary over an explicitly addressed location.
        if self.numbered == Some(true) {
            reserved_regs.extend(self.numbered_used);
            reserved_regs.sort();
        }
        let exit = instr(
            "syscall",
            vec![BadOperand::Name("exit".into()), r0.clone(), r0.clone(), r0],
            end,
        );
        let directive = |name: &str, args: &str| {
            BadTopLevel::Directive(BadDirective {
                name: name.into(),
                args: args.into(),
                span,
            })
        };
        let label = |name: &str, body, reserved_regs| {
            BadTopLevel::Label(BadLabel {
                name: name.into(),
                local: false,
                contracts: Vec::new(),
                body,
                reserved_regs,
                symbolic: self.numbered == Some(false) && name == "_start",
                span,
            })
        };
        // Keep syscall operands outside the symbolic register allocator.
        BadProgram {
            items: vec![
                directive("section", ".text"),
                directive("global", "_start"),
                label("_start", self.body, reserved_regs),
                label("__bad_script_exit", vec![exit], Vec::new()),
            ],
            span,
        }
    }
}

fn instr(op: &str, operands: Vec<BadOperand>, span: Span) -> BadBodyItem {
    BadBodyItem::Instr(BadInstr {
        mnemonic: op.into(),
        operands,
        contract: None,
        ack: None,
        span,
    })
}
