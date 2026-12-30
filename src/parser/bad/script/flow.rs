//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Forward edges arrive in source order. Each target has one set of merge
//! temporaries. Capture sources before changing any destination placement.
use super::{BadBodyItem, BadLocal, BadOperand, Script, Span, instr, is_ident, split_ws};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Flow {
    targets: BTreeMap<String, Join>,
    seen: BTreeSet<String>,
    jumped: bool,
    work: usize,
}

#[derive(Default)]
struct Join {
    values: BTreeMap<String, String>,
    rules: BTreeMap<String, BTreeSet<String>>,
    edges: usize,
    unresolved: BTreeSet<String>,
}

fn label(name: &str) -> Result<String, String> {
    if !is_ident(name) || !name.is_ascii() || name.contains('.') {
        return Err(format!(
            "invalid label {name}. Use a simple name on its own line"
        ));
    }
    Ok(format!("script_{name}"))
}

fn arity(op: &str) -> Option<usize> {
    match op {
        "jmp" => Some(0),
        "jz" | "jnz" => Some(1),
        "jeq" | "jne" | "jlt" | "jle" | "jgt" | "jge" | "jlo" | "jls" | "jhi" | "jhs" => Some(2),
        _ => None,
    }
}

impl Flow {
    pub(super) fn finish(self) -> Result<(), String> {
        if let Some(name) = self.targets.keys().next() {
            return Err(format!("unknown label {name}. Add {name}: in this script"));
        }
        Ok(())
    }

    pub(super) fn handle(
        &mut self,
        s: &mut Script,
        text: &str,
        span: Span,
    ) -> Result<bool, String> {
        if let Some(name) = text.strip_suffix(':') {
            self.enter(s, name, span)?;
            return Ok(true);
        }
        if self.jumped {
            return Err("unreachable instruction after JMP. Put its destination label next".into());
        }
        let (word, args) = split_ws(text);
        let op = word.to_ascii_lowercase();
        let Some(n) = arity(&op) else {
            return Ok(false);
        };
        s.resolving = false;
        let fields: Vec<_> = args.split(',').map(str::trim).collect();
        if fields.len() != n + 1 {
            return Err(format!("{word} expects {n} values followed by a label"));
        }
        let name = fields[n];
        let target = label(name)?;
        if self.seen.contains(name) {
            return Err(format!(
                "back edge to {name}. Use strict assembly for loops"
            ));
        }
        let mut operands = fields[..n]
            .iter()
            .map(|arg| s.read(arg, 64))
            .collect::<Result<Vec<_>, _>>()?;
        let dest = BadOperand::Name(format!(".{target}"));
        s.prepare_inputs(&op, &dest, &mut operands, span);
        self.capture(s, name, span)?;
        operands.push(dest);
        s.body.push(instr(&op, operands, span));
        self.jumped = n == 0;
        Ok(true)
    }

    fn capture(&mut self, s: &mut Script, name: &str, span: Span) -> Result<(), String> {
        s.placement.check_edge()?;
        let prior = self.targets.get(name).map_or(0, |join| join.rules.len());
        self.work += 1 + prior + s.defined.len() + s.placement.rule_count() + s.conflicts.len();
        if self.work > 65536 {
            return Err(
                "too many branch transfers. Reduce the number of values crossing labels".into(),
            );
        }
        self.targets
            .entry(name.into())
            .or_default()
            .capture(s, span);
        Ok(())
    }

    fn enter(&mut self, s: &mut Script, name: &str, span: Span) -> Result<(), String> {
        let local = label(name)?;
        if !self.seen.insert(name.into()) {
            return Err(format!("duplicate label {name}. Rename one label"));
        }
        if !self.jumped && self.targets.contains_key(name) {
            self.capture(s, name, span)?;
        }
        s.placement.check_edge()?;
        if self.jumped && !self.targets.contains_key(name) {
            return Err(format!("unreachable label {name}. Add an incoming jump"));
        }
        self.jumped = false;
        s.body
            .push(BadBodyItem::Local(BadLocal { name: local, span }));
        if let Some(join) = self.targets.remove(name) {
            join.restore(s, span)?;
        }
        Ok(())
    }
}

impl Join {
    fn capture(&mut self, s: &mut Script, span: Span) {
        if self.edges == 0 {
            for name in s.defined.keys().cloned().collect::<BTreeSet<_>>() {
                let home = if s.numbered == Some(true) {
                    name.clone()
                } else {
                    s.fresh()
                };
                self.values.insert(name, home);
            }
        } else {
            self.values.retain(|name, _| s.defined.contains_key(name));
        }
        for (name, home) in &self.values {
            let from = &s.defined[name];
            if from != home {
                s.body.push(instr(
                    "mov",
                    vec![
                        BadOperand::Name(home.clone()),
                        BadOperand::Name(from.clone()),
                    ],
                    span,
                ));
            }
        }
        self.record_rules(s);
        self.edges += 1;
    }

    fn record_rules(&mut self, s: &Script) {
        let rules = s.placement.rules();
        for (name, choices) in &mut self.rules {
            if !rules.contains_key(name) && !s.conflicts.contains_key(name) {
                choices.insert("free".into());
            }
        }
        for (name, reg) in rules {
            let choices = self.rules.entry(name).or_default();
            if choices.is_empty() && self.edges > 0 {
                choices.insert("free".into());
            }
            choices.insert(reg);
        }
        for (name, choices) in &s.conflicts {
            self.unresolved.insert(name.clone());
            self.rules
                .entry(name.clone())
                .or_default()
                .extend(choices.iter().cloned());
        }
    }

    fn restore(self, s: &mut Script, span: Span) -> Result<(), String> {
        s.placement.reset(s.body.len() as u32);
        s.defined = self.values.into_iter().collect();
        s.conflicts.clear();
        s.resolving = true;
        s.late = self.unresolved;
        for (name, choices) in self.rules {
            if choices.len() > 1 {
                s.conflicts.insert(name, choices);
                continue;
            }
            let reg = choices.into_iter().next().unwrap();
            s.bind(name, (reg != "auto").then_some(reg), span)?;
        }
        Ok(())
    }
}
