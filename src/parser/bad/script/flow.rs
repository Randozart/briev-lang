//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Forward edges arrive in source order. Back edges revisit saved homes. Each target has one set of merge
//! temporaries. Capture sources before changing any destination placement.
use super::loops::{self, Headers};
use super::{BadBodyItem, BadLocal, BadOperand, Script, Span, instr, is_ident, split_ws};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Flow {
    labels: BTreeMap<String, usize>,
    headers: Headers,
    loops: BTreeMap<String, Join>,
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

fn label(name: &str, namespace: &str) -> Result<String, String> {
    if !is_ident(name) || !name.is_ascii() || name.contains('.') {
        return Err(format!(
            "invalid label {name}. Use a simple name on its own line"
        ));
    }
    Ok(format!("{namespace}script_{name}"))
}

pub(super) fn arity(op: &str) -> Option<usize> {
    match op {
        "jmp" => Some(0),
        "jz" | "jnz" => Some(1),
        "jeq" | "jne" | "jlt" | "jle" | "jgt" | "jge" | "jlo" | "jls" | "jhi" | "jhs" => Some(2),
        _ => None,
    }
}

impl Flow {
    pub(super) fn new(headers: Headers, labels: BTreeMap<String, usize>) -> Self {
        Self {
            headers,
            labels,
            ..Self::default()
        }
    }

    pub(super) fn falls_through(&self) -> bool {
        !self.jumped
    }

    pub(super) fn finish(mut self) -> Result<Headers, String> {
        if let Some(name) = self.targets.keys().next() {
            return Err(format!("unknown label {name}. Add {name}: in this script"));
        }
        for (name, join) in self.loops {
            self.headers.insert(name, join.rules);
        }
        Ok(self.headers)
    }

    pub(super) fn handle(
        &mut self,
        s: &mut Script,
        text: &str,
        span: Span,
        following: &[(usize, &str, usize)],
    ) -> Result<bool, String> {
        if let Some(name) = text.strip_suffix(':') {
            self.enter(s, name, span, following)?;
            return Ok(true);
        }
        if self.jumped && text == "}" {
            s.placement.skip_close()?;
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
        let target = label(name, &s.namespace)?;
        let mut operands = fields[..n]
            .iter()
            .map(|arg| s.read(arg, 64))
            .collect::<Result<Vec<_>, _>>()?;
        let dest = BadOperand::Name(format!(".{target}"));
        s.prepare_inputs(&op, &dest, &mut operands, span);
        if self.seen.contains(name) {
            let exit = loops::guard(s, &op, operands, span);
            self.back(s, name, span)?;
            s.body.push(instr("jmp", vec![dest], span));
            s.body.extend(exit);
        } else {
            self.capture(s, name, span)?;
            operands.push(dest);
            s.body.push(instr(&op, operands, span));
        }
        self.jumped = n == 0;
        Ok(true)
    }

    fn back(&mut self, s: &mut Script, name: &str, span: Span) -> Result<(), String> {
        let rules = self.edge_rules(s, name)?;
        let join = self
            .loops
            .get_mut(name)
            .ok_or_else(|| format!("missing loop header {name}"))?;
        if let Some(missing) = join.values.keys().find(|n| !s.defined.contains_key(*n)) {
            return Err(format!(
                "back edge to {name} lacks {missing}. Define it on every incoming path"
            ));
        }
        join.capture(s, span, rules);
        Ok(())
    }

    fn edge_rules(&mut self, s: &Script, name: &str) -> Result<BTreeMap<String, String>, String> {
        let prior = self
            .targets
            .get(name)
            .or_else(|| self.loops.get(name))
            .map_or(0, |join| join.rules.len() + join.values.len());
        self.work += 1 + prior + s.defined.len() + s.placement.rule_count() + s.conflicts.len();
        if self.work > 65536 {
            return Err(
                "too many branch transfers. Reduce the number of values crossing labels".into(),
            );
        }
        s.placement
            .edge_rules(self.labels.get(name).copied().unwrap_or(0))
    }

    fn capture(&mut self, s: &mut Script, name: &str, span: Span) -> Result<(), String> {
        let rules = self.edge_rules(s, name)?;
        self.targets
            .entry(name.into())
            .or_default()
            .capture(s, span, rules);
        Ok(())
    }

    fn enter(
        &mut self,
        s: &mut Script,
        name: &str,
        span: Span,
        following: &[(usize, &str, usize)],
    ) -> Result<(), String> {
        let local = label(name, &s.namespace)?;
        if !self.seen.insert(name.into()) {
            return Err(format!("duplicate label {name}. Rename one label"));
        }
        s.loop_header = self.headers.contains_key(name);
        s.resolving = false;
        if !self.jumped && (self.targets.contains_key(name) || s.loop_header) {
            self.capture(s, name, span)?;
        }
        if self.jumped && !self.targets.contains_key(name) {
            return Err(format!("unreachable label {name}. Add an incoming jump"));
        }
        self.jumped = false;
        s.body
            .push(BadBodyItem::Local(BadLocal { name: local, span }));
        if let Some(mut join) = self.targets.remove(name) {
            if let Some(previous) = self.headers.get(name) {
                if !previous.is_empty() {
                    loops::merge(&mut join.rules, previous);
                }
                self.loops.insert(
                    name.into(),
                    Join {
                        values: join.values.clone(),
                        rules: join.rules.clone(),
                        edges: join.edges,
                        ..Join::default()
                    },
                );
            }
            join.restore(s, span, loops::replacements(following))?;
        }
        Ok(())
    }
}

impl Join {
    fn merge_homes(&mut self, s: &mut Script) {
        if self.edges != 0 {
            self.values.retain(|name, _| s.defined.contains_key(name));
            return;
        }
        for name in s.defined.keys().cloned().collect::<BTreeSet<_>>() {
            // Fixed SIMD homes carry only definite-assignment information.
            // Keeping the marker unchanged prevents scalar edge copies.
            let home = if s.numbered == Some(true) || name.starts_with(".simd.") {
                name.clone()
            } else {
                s.fresh()
            };
            self.values.insert(name, home);
        }
    }

    fn capture(&mut self, s: &mut Script, span: Span, rules: BTreeMap<String, String>) {
        self.merge_homes(s);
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
        self.record_rules(s, rules);
        self.edges += 1;
    }

    fn record_rules(&mut self, s: &Script, rules: BTreeMap<String, String>) {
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

    fn restore(self, s: &mut Script, span: Span, replaced: BTreeSet<String>) -> Result<(), String> {
        s.placement.reset(s.body.len() as u32);
        s.defined = self.values.into_iter().collect();
        s.conflicts.clear();
        s.resolving = true;
        s.late = self.unresolved;
        for (name, choices) in self.rules {
            if choices.len() > 1 || replaced.contains(&name) {
                s.conflicts.insert(name, choices);
                continue;
            }
            let reg = choices.into_iter().next().unwrap();
            s.bind(name, (reg != "auto").then_some(reg), span)?;
        }
        Ok(())
    }
}
