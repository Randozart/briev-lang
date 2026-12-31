// ── .bad private script definitions and call boundaries ──────────────
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

use super::scopes::definition_end;
use super::{
    BadBodyItem, BadLabel, BadOperand, BadProgram, BadTopLevel, Script, Span, instr, is_ident,
    operation, split_ws, starts_script,
};
use std::collections::{BTreeMap, BTreeSet};

type Line<'a> = (usize, &'a str, usize);
struct Definition<'a> {
    params: Vec<&'a str>,
    body: &'a [Line<'a>],
    result: &'a str,
    span: Span,
}

pub(super) struct Functions<'a> {
    pub(super) objects: super::data::Objects,
    pub(super) imports: super::library::Imports,
    defs: BTreeMap<&'a str, Definition<'a>>,
    abi: &'a [String],
    pub(super) family: &'a str,
    pub(super) isa: &'a crate::backend::bad::registry::BadIsa,
    regs: &'a super::BadRegisters,
    pub(super) calls: super::Calls,
    called: BTreeSet<String>,
    pub(super) leaves: BTreeMap<String, super::BadRawBlock>,
    pub(super) active: Vec<String>,
    pub(super) vectors: super::vectors::Slots,
    pub(super) budget: usize,
    work: usize,
    graph: BTreeMap<String, BTreeSet<String>>,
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
        isa: &'a crate::backend::bad::registry::BadIsa,
    ) -> Result<Option<(Self, &'a [Line<'a>])>, String> {
        let mut this = Self {
            objects: Default::default(),
            imports: Default::default(),
            defs: BTreeMap::new(),
            abi,
            family,
            isa,
            regs,
            calls: super::Calls::default(),
            called: BTreeSet::new(),
            leaves: Default::default(),
            active: Vec::new(),
            vectors: Default::default(),
            budget: 65536,
            work: 1048576,
            graph: BTreeMap::new(),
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
            if let Some(owner) = self.imports.owner(name) {
                return Err(format!(
                    "{owner} owns {name}. Rename your definition or remove the import"
                ));
            }
            let args = vec![BadOperand::Int(0); self.defs[name].params.len()];
            self.expand(&mut Script::default(), name, args)?;
        }
        self.called.clear();
        self.leaves.clear();
        self.vectors.clear();
        self.check_cycles()
    }

    // Remove roots until only cycles and their dependents remain. Machine
    // calls participate even though their bodies are emitted separately.
    fn check_cycles(&self) -> Result<(), String> {
        let mut counts: BTreeMap<_, usize> = self.defs.keys().map(|&name| (name, 0)).collect();
        for child in self.graph.values().flatten() {
            *counts.get_mut(child.as_str()).unwrap() += 1;
        }
        let mut roots: Vec<_> = counts
            .iter()
            .filter_map(|(&k, &n)| (n == 0).then_some(k))
            .collect();
        while let Some(parent) = roots.pop() {
            let children = self.graph.get(parent).into_iter().flatten();
            roots.extend(children.filter_map(|name| {
                let n = counts.get_mut(name.as_str()).unwrap();
                *n -= 1;
                (*n == 0).then_some(name.as_str())
            }));
        }
        if counts.values().any(|&n| n > 0) {
            return Err(
                "recursive private call graph. Remove the cycle, including CALL and INLINE edges"
                    .into(),
            );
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
        let mut start = span.start;
        let mut line = span.line;
        for piece in text.split(';') {
            let at = Span {
                line,
                start: start + piece.len() - piece.trim_start().len(),
                end: start + piece.len(),
                ..span
            };
            self.statement(script, piece.trim(), at)?;
            line += piece.bytes().filter(|&b| b == b'\n').count();
            start += piece.len() + 1;
        }
        Ok(())
    }

    fn statement(&mut self, script: &mut Script, piece: &str, span: Span) -> Result<(), String> {
        let (word, _) = split_ws(piece);
        if word.is_empty() {
            return Err("empty instruction. Remove the extra separator".into());
        }
        if piece.contains("|>") {
            script.resolving = false;
            let decision = super::pipeline::lower(script, piece, self.family, span)?;
            self.calls.pipelines.insert(span.start, decision);
            return Ok(());
        }
        if matches!(word, "pin" | "unpin") {
            return script.place(piece, self.family, self.regs, span);
        }
        script.resolving = false;
        if let Some(request) = super::packed::parse(piece) {
            return super::packed::lower(self, script, request, span);
        }
        if super::hints::recognizes(word) {
            if !self.imports.hardware() {
                return Err("cache hints require import std.hardware before data".into());
            }
            return super::hints::lower(self, script, piece, span);
        }
        if piece == "fence()" && self.imports.hardware() {
            script.body.push(instr("fence", vec![], span));
            return Ok(());
        }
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

    fn check_invocation(
        &mut self,
        name: &str,
        params: &[&str],
        real: bool,
        script: &mut Script,
    ) -> Result<(), String> {
        if self.imports.owner(name).is_some() {
            return super::library::check(name, params, real, script);
        }
        let def = self
            .defs
            .get(name)
            .ok_or_else(|| format!("unknown function {name}. Add a private defn"))?;
        if let Some(parent) = self.active.last() {
            self.graph
                .entry(parent.clone())
                .or_default()
                .insert(name.into());
        }
        if params.len() != def.params.len() {
            return Err(format!(
                "{name} expects {} arguments, got {}",
                def.params.len(),
                params.len()
            ));
        }
        Ok(())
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
        self.check_invocation(name, &params, real, script)?;
        if *script.numbered.get_or_insert(false) {
            return Err("script calls require symbolic names. Replace numbered registers".into());
        }
        let args = params
            .iter()
            .map(|s| script.read(s, 64))
            .collect::<Result<Vec<_>, _>>()?;
        let request = match (real, prefix.eq_ignore_ascii_case("inline")) {
            (true, _) => "CALL",
            (_, true) => "INLINE",
            _ => "auto",
        };
        self.calls
            .sites
            .entry(span.start)
            .or_insert_with(|| super::Site {
                line: span.line,
                callee: name.into(),
                request,
            });
        if real || (request == "auto" && self.calls.outlined.contains(&span.start)) {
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
        // Do not refund actual work when a surrounding loop needs another
        // placement pass. Nested replays otherwise multiply without bound.
        let cost = 1 + args.len() + body.iter().map(|l| l.1.len()).sum::<usize>();
        self.work = self
            .work
            .checked_sub(cost)
            .ok_or("inline analysis too large. Simplify the nested loops")?;
        self.budget = self
            .budget
            .checked_sub(cost)
            .ok_or("inline expansion too large. Reduce repeated calls")?;
        self.active.push(name.into());
        let mut seed = Script {
            objects: self.objects.clone(),
            namespace: format!("{}_", script.fresh()),
            next_id: script.next_id,
            numbered: Some(false),
            ..Script::default()
        };
        for (&param, arg) in def.params.iter().zip(args) {
            if seed.defined.contains_key(param) {
                return Err(format!("duplicate parameter {param} in {name}. Rename it"));
            }
            seed.write(param, ("mov", 64), vec![arg], span)?;
        }
        let mut inner =
            super::lower_region(body, self, seed).map_err(|e| format!("in {name}: {e}"))?;
        let value = inner
            .read(result, 64)
            .map_err(|e| format!("RET in {name}: {e}"))?;
        let value = capture_result(&mut inner, value, span)?;
        script.next_id = inner.next_id;
        script.helper_pins.extend(inner.helper_pins);
        script.outgoing = script.outgoing.max(inner.outgoing);
        script.body.extend(inner.body);
        self.active.pop();
        Ok(value)
    }

    pub(super) fn call(
        &mut self,
        script: &mut Script,
        name: &str,
        args: Vec<BadOperand>,
        span: Span,
    ) -> Result<BadOperand, String> {
        if args.len() > self.abi.len() {
            return Err(format!(
                "CALL supports {} register arguments here. Reduce arity or use INLINE",
                self.abi.len()
            ));
        }
        // Snapshot before ABI staging, including permutations of argument registers.
        let (args, saved) = script.suspend(args, span);
        script.outgoing = script.outgoing.max(args.len());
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

    pub(super) fn finish(&mut self, script: Script, span: Span) -> Result<BadProgram, String> {
        let reserved = self.abi[..script.outgoing].to_vec();
        let mut program = script.finish(span, reserved);
        let mut emitted = BTreeSet::new();
        while let Some(name) = self.called.pop_first() {
            if !emitted.insert(name.clone()) {
                continue;
            }
            if let Some(leaf) = self.leaves.remove(&name) {
                program.items.push(BadTopLevel::RawBlock(leaf));
                continue;
            }
            if name.contains('.') {
                if let Some(op) = name.strip_prefix("packed.runtime.") {
                    self.called.insert(format!("packed.{op}8"));
                }
                program
                    .items
                    .push(super::dispatch::helper(self.family, &name)?);
                continue;
            }
            if self.imports.owner(&name).is_some() {
                program
                    .items
                    .push(super::library::wrapper(&name, self.abi, span));
                continue;
            }
            let mut regs = self.abi[..self.defs[name.as_str()].params.len()].to_vec();
            let args = regs.iter().cloned().map(BadOperand::Name).collect();
            let mut function = Script::default();
            let result = self.expand(&mut function, &name, args)?;
            function.body.push(instr(
                "mov",
                vec![BadOperand::Name("r0".into()), result],
                span,
            ));
            regs.extend(self.abi[..function.outgoing].iter().cloned());
            regs.extend(function.helper_pins.iter().cloned());
            function.body.push(instr("ret", vec![], span));
            program.items.push(BadTopLevel::Label(BadLabel {
                name: format!("__bad_fn_{name}"),
                local: false,
                contracts: Vec::new(),
                body: function.body,
                reserved_regs: regs,
                symbolic: true,
                span,
            }));
        }
        super::vectors::emit(&self.vectors, &mut program, span);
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
