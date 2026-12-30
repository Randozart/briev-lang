// ── .bad private script definitions and call boundaries ──────────────
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

use super::scopes::definition_end;
use super::{
    BadBodyItem, BadLabel, BadOperand, BadProgram, BadTopLevel, Script, Span, instr, is_ident,
    operation, split_ws, starts_script,
};
use crate::backend::bad::registry::RegProp;
use std::collections::{BTreeMap, BTreeSet};

type Line<'a> = (usize, &'a str, usize);
struct Definition<'a> {
    params: Vec<&'a str>,
    body: &'a [Line<'a>],
    result: &'a str,
    span: Span,
}

pub(super) struct Functions<'a> {
    defs: BTreeMap<&'a str, Definition<'a>>,
    abi: &'a [String],
    family: &'a str,
    regs: &'a super::BadRegisters,
    called: BTreeSet<String>,
    active: Vec<String>,
    pub(super) budget: usize,
    reserved: usize,
}

fn signature(text: &str) -> Result<(&str, Vec<&str>), String> {
    let (name, args) = text
        .strip_suffix(')')
        .and_then(|s| s.split_once('('))
        .ok_or_else(|| format!("expected name(arguments), got `{text}`"))?;
    let name = name.trim();
    if !is_ident(name) || name.contains('.') || !name.is_ascii() || args.contains(['(', ')']) {
        return Err(format!(
            "invalid invocation `{text}`. Use a simple name and put nested calls in temporaries"
        ));
    }
    let args = if args.trim().is_empty() {
        Vec::new()
    } else {
        args.split(',').map(str::trim).collect()
    };
    Ok((name, args))
}

fn header(line: &str) -> Option<&str> {
    let head = line.strip_prefix("defn ")?.strip_suffix('{')?.trim();
    (head.contains('(') && !head.contains(':') && !head.contains("->")).then_some(head)
}

fn invocation(line: &str) -> bool {
    let (word, args) = split_ws(line);
    if word.eq_ignore_ascii_case("call") || word.eq_ignore_ascii_case("inline") {
        return args.contains('(') && !args.starts_with("defn ");
    }
    word.contains('(')
}

fn entry_after_definitions<'a>(mut lines: &'a [Line<'a>]) -> Option<&'a [Line<'a>]> {
    while lines.first().is_some_and(|l| header(l.1).is_some()) {
        let end = definition_end(lines)?;
        lines = &lines[end + 1..];
    }
    Some(lines)
}

impl<'a> Functions<'a> {
    pub(super) fn collect(
        lines: &'a [Line<'a>],
        abi: &'a [String],
        family: &'a str,
        regs: &'a super::BadRegisters,
    ) -> Result<Option<(Self, &'a [Line<'a>])>, String> {
        let mut this = Self {
            defs: BTreeMap::new(),
            abi,
            family,
            regs,
            called: BTreeSet::new(),
            active: Vec::new(),
            budget: 65536,
            reserved: 0,
        };
        // A zero-argument head is also legal in strict assembly. Determine
        // ownership from the first top-level statement before checking RET.
        let Some(mut entry) = entry_after_definitions(lines) else {
            return Ok(None);
        };
        let Some(&(_, first, _)) = entry.first() else {
            return Ok(None);
        };
        if !starts_script(first) && !invocation(first) {
            return Ok(None);
        }
        let mut prefix = &lines[..lines.len() - entry.len()];
        while !prefix.is_empty() {
            prefix = this.declaration(prefix)?;
        }
        if first == "beginprogram"
            && let Some(end) = entry
                .iter()
                .position(|(_, line, _)| split_ws(line).0 == "endprogram")
        {
            let mut tail = &entry[end + 1..];
            while !tail.is_empty() {
                tail = this.declaration(tail)?;
            }
            entry = &entry[..=end];
        }
        Ok(Some((this, entry)))
    }

    fn declaration(&mut self, lines: &'a [Line<'a>]) -> Result<&'a [Line<'a>], String> {
        let (offset, text, line) = lines[0];
        let head = header(text).ok_or_else(|| {
            format!("line {line}: expected defn name(params) {{ after endprogram")
        })?;
        let (name, params) = signature(head)?;
        let end = definition_end(lines)
            .ok_or_else(|| format!("close defn {name} with }} on its own line"))?;
        let (op, result) = split_ws(lines[end - 1].1);
        if !op.eq_ignore_ascii_case("ret") || result.is_empty() {
            return Err(format!("end defn {name} with RET value"));
        }
        let span = Span::new(offset, offset + text.len(), line, 0);
        let def = Definition {
            params,
            body: &lines[1..end - 1],
            result,
            span,
        };
        if self.defs.insert(name, def).is_some() {
            return Err(format!("duplicate defn {name}. Rename one definition"));
        }
        Ok(&lines[end + 1..])
    }

    // Validate unused bodies too. Charge every expansion against one program budget.
    pub(super) fn validate(&mut self) -> Result<(), String> {
        for name in self.defs.keys().copied().collect::<Vec<_>>() {
            let args = vec![BadOperand::Int(0); self.defs[name].params.len()];
            self.expand(&mut Script::default(), name, args)?;
        }
        Ok(())
    }

    pub(super) fn line(
        &mut self,
        script: &mut Script,
        text: &str,
        span: Span,
    ) -> Result<(), String> {
        if script.status.is_some() {
            return Err("script already ended. Move instructions before endprogram".into());
        }
        let (word, args) = split_ws(text);
        if !matches!(word, "pin" | "unpin") {
            script.resolving = false;
        }
        if text == "}" {
            return script.close_scope(span);
        }
        if word == "endprogram" {
            if !self.active.is_empty() {
                return Err("use RET value inside a definition".into());
            }
            let status = match args {
                "" => BadOperand::Int(0),
                s if s.contains('(') => self.invoke(script, s, span)?,
                s => script.read(s, 64)?,
            };
            script.status = Some((status, span));
            return Ok(());
        }
        for piece in text.split(';') {
            self.statement(script, piece.trim(), span)?;
        }
        Ok(())
    }

    fn statement(&mut self, script: &mut Script, piece: &str, span: Span) -> Result<(), String> {
        let (word, _) = split_ws(piece);
        if word.is_empty() {
            return Err("empty instruction. Remove the extra separator".into());
        }
        if matches!(word, "pin" | "unpin") {
            return script.place(piece, self.family, self.regs, span);
        }
        script.resolving = false;
        if !starts_script(piece) && invocation(piece) {
            self.invoke(script, piece, span)?;
            return Ok(());
        }
        let (op, width, args) = operation(piece, self.family)?;
        if !args.contains('(') {
            return script.instruction(&op, width, args, span);
        }
        let Some((dst, source)) = args.split_once(',').filter(|_| op == "mov") else {
            return Err("bind a call result with MOV destination, name(arguments)".into());
        };
        let result = self.invoke(script, source.trim(), span)?;
        script.write(dst.trim(), ("mov", width), vec![result], span)
    }

    fn invoke(
        &mut self,
        script: &mut Script,
        text: &str,
        span: Span,
    ) -> Result<BadOperand, String> {
        let (prefix, rest) = split_ws(text);
        let real = prefix.eq_ignore_ascii_case("call");
        let expr = if real || prefix.eq_ignore_ascii_case("inline") {
            rest
        } else {
            text
        };
        let (name, params) = signature(expr)?;
        let def = self
            .defs
            .get(name)
            .ok_or_else(|| format!("unknown function {name}. Add a private defn"))?;
        if params.len() != def.params.len() {
            return Err(format!(
                "{name} expects {} arguments, got {}",
                def.params.len(),
                params.len()
            ));
        }
        if *script.numbered.get_or_insert(false) {
            return Err("script calls require symbolic names. Replace numbered registers".into());
        }
        let args = params
            .iter()
            .map(|s| script.read(s, 64))
            .collect::<Result<Vec<_>, _>>()?;
        if real {
            return self.call(script, name, args, span);
        }
        let (args, saved) = script.suspend(args, span);
        let value = self.expand(script, name, args)?;
        restore(script, saved, span);
        Ok(value)
    }

    fn expand(
        &mut self,
        script: &mut Script,
        name: &str,
        args: Vec<BadOperand>,
    ) -> Result<BadOperand, String> {
        if self.active.iter().any(|n| n == name) {
            return Err(format!("recursive call to {name}. Remove the cycle"));
        }
        if self.active.len() >= 64 {
            return Err("inline depth exceeds 64. Flatten the call chain".into());
        }
        let def = &self.defs[name];
        let (body, result, span) = (def.body, def.result, def.span);
        self.budget = self
            .budget
            .checked_sub(1 + args.len() + body.iter().map(|l| l.1.len()).sum::<usize>())
            .ok_or("inline expansion too large. Reduce repeated calls")?;
        self.active.push(name.into());
        let outer = std::mem::take(&mut script.defined);
        let conflicts = std::mem::take(&mut script.conflicts);
        let placement = std::mem::take(&mut script.placement);
        let late = std::mem::take(&mut script.late);
        let resolving = std::mem::replace(&mut script.resolving, false);
        let header = std::mem::replace(&mut script.loop_header, false);
        script.numbered = Some(false);
        for (&param, arg) in def.params.iter().zip(args) {
            if script.defined.contains_key(param) {
                return Err(format!("duplicate parameter {param} in {name}. Rename it"));
            }
            script.write(param, ("mov", 64), vec![arg], span)?;
        }
        for &(offset, text, line) in body {
            self.line(
                script,
                text,
                Span::new(offset, offset + text.len(), line, 0),
            )
            .map_err(|e| format!("in {name} line {line}: {e}"))?;
        }
        let value = script
            .read(result, 64)
            .map_err(|e| format!("RET in {name}: {e}"))?;
        // A pinned RET may alias an outer pin. Copy it before the caller
        // recovers its physical bindings, including in nested expansions.
        let value = capture_result(script, value, span)?;
        script.late = late;
        script.resolving = resolving;
        script.loop_header = header;
        script.defined = outer;
        script.conflicts = conflicts;
        script.placement = placement;
        self.active.pop();
        Ok(value)
    }

    fn call(
        &mut self,
        script: &mut Script,
        name: &str,
        args: Vec<BadOperand>,
        span: Span,
    ) -> Result<BadOperand, String> {
        if !self.active.is_empty() {
            return Err(
                "CALL requires script entry. Inline the helper inside this definition".into(),
            );
        }
        if args.len() > self.abi.len() {
            return Err(format!(
                "CALL supports {} register arguments here. Reduce arity or use INLINE",
                self.abi.len()
            ));
        }
        // Snapshot before ABI staging, including permutations of argument registers.
        let (args, saved) = script.suspend(args, span);
        self.reserved = self.reserved.max(args.len());
        self.called.insert(name.into());
        for (reg, arg) in self.abi.iter().zip(args) {
            script
                .body
                .push(instr("mov", vec![BadOperand::Name(reg.clone()), arg], span));
        }
        script.body.push(instr(
            "call",
            vec![BadOperand::Name(format!("__bad_fn_{name}"))],
            span,
        ));
        let result = BadOperand::Name(script.fresh());
        script.body.push(instr(
            "mov",
            vec![result.clone(), BadOperand::Name("r0".into())],
            span,
        ));
        restore(script, saved, span);
        Ok(result)
    }

    fn preserve_leaf_pins(&self, leaf: &mut Script, span: Span) {
        let saved: Vec<_> = leaf
            .helper_pins
            .iter()
            .filter(|r| matches!(self.regs.property(r, self.family), Some(RegProp::Callee)))
            .cloned()
            .map(BadOperand::Name)
            .collect();
        let pushes = saved.iter().map(|r| instr("push", vec![r.clone()], span));
        leaf.body.splice(..0, pushes);
        leaf.body
            .extend(saved.into_iter().rev().map(|r| instr("pop", vec![r], span)));
    }

    pub(super) fn finish(mut self, script: Script, span: Span) -> Result<BadProgram, String> {
        let mut program = script.finish(span, self.abi[..self.reserved].to_vec());
        for name in std::mem::take(&mut self.called) {
            let mut regs = self.abi[..self.defs[name.as_str()].params.len()].to_vec();
            let args = regs.iter().cloned().map(BadOperand::Name).collect();
            let mut leaf = Script::default();
            let result = self.expand(&mut leaf, &name, args)?;
            leaf.body.push(instr(
                "mov",
                vec![BadOperand::Name("r0".into()), result],
                span,
            ));
            regs.extend(leaf.helper_pins.iter().cloned());
            self.preserve_leaf_pins(&mut leaf, span);
            leaf.body.push(instr("ret", vec![], span));
            program.items.push(BadTopLevel::Label(BadLabel {
                name: format!("__bad_fn_{name}"),
                local: false,
                contracts: Vec::new(),
                body: leaf.body,
                reserved_regs: regs,
                symbolic: true,
                span,
            }));
        }
        Ok(program)
    }
}

fn restore(script: &mut Script, saved: BTreeMap<String, BadOperand>, span: Span) {
    for (reg, value) in saved {
        script
            .body
            .push(instr("mov", vec![BadOperand::Name(reg), value], span));
    }
}

fn capture_result(
    script: &mut Script,
    value: BadOperand,
    span: Span,
) -> Result<BadOperand, String> {
    let pins = script.placement.finish()?;
    let physical = matches!(&value,BadOperand::Name(r) if pins.contains_key(r));
    script.helper_pins.extend(pins.into_keys());
    if !physical {
        return Ok(value);
    }
    let result = BadOperand::Name(script.fresh());
    script
        .body
        .push(instr("mov", vec![result.clone(), value], span));
    Ok(result)
}
