// ── .bad standalone integer scripts ────────────────────────────
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Linux process scripts share the ordinary .bad instruction and allocation pipeline.
//! Only a standalone root may supply an implicit entry. Imports use parse_bad.

use super::{Parser, is_ident, split_ws};
use crate::ast::bad::*;
use crate::errors::Span;
use std::collections::HashMap;

pub(crate) fn standalone(source: &str, target: &str) -> Result<Option<BadProgram>, String> {
    let parser = Parser::new(source);
    if !parser
        .lines
        .first()
        .is_some_and(|(_, line, _)| starts_script(line))
    {
        return Ok(None);
    }
    let family = target.split('-').next().unwrap_or_default();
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
    let paired = parser.lines[0].1 == "beginprogram";
    let mut script = Script::default();
    for &(offset, text, line) in parser.lines.iter().skip(usize::from(paired)) {
        let span = Span::new(offset, offset + text.len(), line, 0);
        script
            .line(text, span)
            .map_err(|e| format!("bad: line {line}: {e}"))?;
    }
    if paired && script.status.is_none() {
        return Err("unclosed beginprogram: add endprogram on its own line".into());
    }
    let span = Span::new(0, source.len(), parser.lines[0].2, 0);
    Ok(Some(script.finish(span)))
}

fn starts_script(line: &str) -> bool {
    let (word, _) = split_ws(line);
    if word.ends_with(':') {
        return false;
    }
    let op = word.split('.').next().unwrap_or_default();
    matches!(
        op.to_ascii_lowercase().as_str(),
        "mov" | "add" | "sub" | "mul"
    ) || matches!(word, "beginprogram" | "endprogram")
}

#[derive(Default)]
struct Script {
    body: Vec<BadBodyItem>,
    defined: HashMap<String, String>,
    next_id: usize,
    numbered: Option<bool>,
    status: Option<(BadOperand, Span)>,
}

fn literal(text: &str, width: u32) -> Result<i64, String> {
    let value = match text.strip_prefix("0x") {
        Some(hex) if hex.bytes().all(|b| b.is_ascii_hexdigit()) => i128::from_str_radix(hex, 16),
        _ => text.parse::<i128>(),
    }
    .map_err(|_| format!("invalid integer `{text}`: use decimal or 0x hexadecimal"))?;
    if value < -(1_i128 << (width - 1)) || value >= (1_i128 << width) {
        return Err(format!(
            "`{text}` does not fit {width} bits. Choose a wider operation"
        ));
    }
    Ok(value as i64)
}

fn operation(word: &str) -> Result<(String, u32), String> {
    let (op, width) = word.split_once('.').unwrap_or((word, "64"));
    let op = op.to_ascii_lowercase();
    if !matches!(op.as_str(), "mov" | "add" | "sub" | "mul") {
        return Err(format!(
            "unsupported script instruction `{word}`: use MOV, ADD, SUB or MUL"
        ));
    }
    let bits = match width {
        "8" => 8,
        "16" => 16,
        "32" => 32,
        "64" => 64,
        _ => return Err(format!("invalid width `{width}`: choose 8, 16, 32 or 64")),
    };
    Ok((op, bits))
}

impl Script {
    fn line(&mut self, text: &str, span: Span) -> Result<(), String> {
        if self.status.is_some() {
            return Err("script already ended. Move instructions before endprogram".into());
        }
        let (word, args) = split_ws(text);
        if word == "endprogram" {
            self.status = Some((
                if args.is_empty() {
                    BadOperand::Int(0)
                } else {
                    self.read(args, 64)?
                },
                span,
            ));
            return Ok(());
        }
        for piece in text.split(';') {
            let (word, args) = split_ws(piece.trim());
            if word.is_empty() {
                return Err("empty instruction. Remove the extra separator".into());
            }
            self.instruction(word, args, span)?;
        }
        Ok(())
    }

    fn name(&mut self, text: &str) -> Result<String, String> {
        if !is_ident(text) || text.contains('.') || !text.is_ascii() {
            return Err(format!(
                "invalid script name `{text}`: use an identifier or R0 through R15"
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
            if n > 15 || i != n.to_string() {
                return Err(format!("unknown register `{text}`: use R0 through R15"));
            }
            return Ok(lower);
        }
        Ok(text.into())
    }

    fn fresh(&mut self) -> String {
        self.next_id += 1;
        format!("v{}", self.next_id)
    }

    fn read(&mut self, text: &str, width: u32) -> Result<BadOperand, String> {
        if !is_ident(text) {
            return literal(text, width).map(BadOperand::Int);
        }
        let name = self.name(text)?;
        self.defined
            .get(&name)
            .cloned()
            .map(BadOperand::Name)
            .ok_or_else(|| format!("undefined value `{text}`: write it with MOV before reading it"))
    }

    fn instruction(&mut self, word: &str, args: &str, span: Span) -> Result<(), String> {
        let (op, width) = operation(word)?;
        let parts: Vec<_> = args.split(',').map(str::trim).collect();
        let (dst, mut inputs) = match (op.as_str(), parts.as_slice()) {
            ("mov", [dst, src]) => (*dst, vec![self.read(src, width)?]),
            ("mov", _) => return Err("MOV requires a destination and one source".into()),
            (_, [dst, rhs]) => (*dst, vec![self.read(dst, width)?, self.read(rhs, width)?]),
            (_, [dst, lhs, rhs]) => (*dst, vec![self.read(lhs, width)?, self.read(rhs, width)?]),
            _ => {
                return Err(format!(
                    "{word} requires a destination and one or two sources"
                ));
            }
        };
        let name = self.name(dst)?;
        // A fresh result keeps old operands live, including SUB a, b, a.
        let numbered = self.numbered == Some(true);
        let result = if numbered { name.clone() } else { self.fresh() };
        self.defined.insert(name, result.clone());
        let dest = BadOperand::Name(result);
        if op != "mov" {
            self.prepare_inputs(&op, &dest, &mut inputs, span);
        }
        let mut operands = vec![dest.clone()];
        operands.extend(inputs);
        self.body.push(instr(&op, operands, span));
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
        Ok(())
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

    fn finish(mut self, span: Span) -> BadProgram {
        let (status, end) = self.status.unwrap_or((BadOperand::Int(0), span));
        let r0 = BadOperand::Name("r0".into());
        self.body.push(instr("mov", vec![r0.clone(), status], end));
        // Never allocate a temporary over an explicitly addressed location.
        let mut reserved_regs = Vec::new();
        if self.numbered == Some(true) {
            reserved_regs.extend(self.defined.into_keys());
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
                symbolic: false,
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
