//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Physical ownership at scalar script boundaries. A reservation is not a write.
use super::{BadOperand, BadRegisters, Script, Span, instr, split_ws};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default, Clone)]
pub(super) struct Placement {
    pub(super) live: BTreeMap<String, String>,
    automatic: BTreeSet<String>,
    ranges: super::PinRanges,
    scopes: Vec<Scope>,
}

#[derive(Clone)]
struct Scope {
    name: String,
    previous: Option<String>,
    automatic: bool,
    line: usize,
}

impl Placement {
    pub(super) fn finish(&mut self) -> Result<super::PinRanges, String> {
        if let Some(scope) = self.scopes.last() {
            return Err(format!(
                "unclosed pin for {} on line {}. Close it before endprogram",
                scope.name, scope.line
            ));
        }
        Ok(std::mem::take(&mut self.ranges))
    }

    // A transfer reads the old register and writes the new one at the same
    // position. Neither is free for an overlapping virtual at that point.
    fn end(&mut self, name: &str, position: u32) -> bool {
        let Some(reg) = self.live.remove(name) else {
            return false;
        };
        self.ranges
            .get_mut(&reg)
            .and_then(|v| v.last_mut())
            .expect("open pin")
            .1 = position;
        true
    }

    pub(super) fn owner(&self, reg: &str) -> Option<&str> {
        self.live
            .iter()
            .find_map(|(name, location)| (location == reg).then_some(name.as_str()))
    }
}

// R8 is portable. Lowercase r8 inside an x86_64 override is the native spelling.
fn location(text: &str, family: &str, regs: &BadRegisters, native: bool) -> Result<String, String> {
    let text = text.trim();
    let reg = if native && !text.starts_with('R') {
        // The global alias table protects portable r8..r15 spellings.
        // Inside a native exception the target owns those spellings.
        let canonical = (0..=25).map(|i| format!("r{i}")).find(|reg| {
            regs.resolve(reg, family)
                .is_some_and(|tok| tok.trim_start_matches('%') == text)
        });
        let Some(canonical) = canonical else {
            return Err(format!(
                "invalid {family} register {text}. Select a mapped full-width integer register"
            ));
        };
        canonical
    } else {
        text.to_ascii_lowercase()
    };
    let valid = reg
        .strip_prefix('r')
        .and_then(|n| n.parse::<u8>().ok())
        .is_some_and(|n| n <= 25 && reg == format!("r{n}"));
    if !valid || !regs.exists(&reg, family) {
        return Err(format!(
            "unavailable pin {text} on {family}. Choose a mapped R0 through R25"
        ));
    }
    if [regs.scratch_int(family), regs.scratch_int2(family)].contains(&Some(reg.as_str())) {
        return Err(format!(
            "{text} is reserved for immediate expansion on {family}. Choose another register"
        ));
    }
    Ok(reg)
}

fn select<'a>(
    args: &'a str,
    family: &str,
    regs: &BadRegisters,
) -> Result<(&'a str, Option<String>), String> {
    if let Some((name, reg)) = args.split_once('=') {
        return Ok((name.trim(), Some(location(reg, family, regs, false)?)));
    }
    let (name, list) = args
        .strip_suffix(')')
        .and_then(|s| s.split_once('('))
        .ok_or("use pin name = R0 or pin name(R0, x86_64:rax)")?;
    let mut fields = list.split(',');
    let fallback = fields.next().unwrap_or_default().trim();
    let mut seen = BTreeSet::new();
    let mut selected = None;
    for field in fields {
        let (key, value) = field
            .split_once(':')
            .ok_or("expected family:register after fallback")?;
        let key = key.trim();
        if !matches!(key, "x86_64" | "aarch64" | "riscv64") || !seen.insert(key) {
            return Err(format!(
                "unknown or duplicate pin selector {key}. Use each CPU family once"
            ));
        }
        let reg = location(value, key, regs, true)?;
        if key == family {
            selected = Some(reg);
        }
    }
    if fallback != "auto" {
        let default = location(fallback, family, regs, false)?;
        selected.get_or_insert(default);
    }
    Ok((name.trim(), selected))
}

impl Script {
    pub(super) fn place(
        &mut self,
        piece: &str,
        family: &str,
        regs: &BadRegisters,
        span: Span,
    ) -> Result<(), String> {
        let (word, args) = split_ws(piece);
        if word == "unpin" {
            return self.unpin(args, span);
        }
        let scoped = args.strip_suffix('{');
        let (name, target) = select(scoped.unwrap_or(args).trim_end(), family, regs)?;
        let name = self.name(name)?;
        if self.numbered == Some(true) {
            return Err("pin a symbolic name, such as pin cargo = R0".into());
        }
        if self.resolve_join(&name)? && scoped.is_some() {
            return Err("resolve the join with an unscoped pin first".into());
        }
        if scoped.is_some() {
            self.placement.scopes.push(Scope {
                previous: self.placement.live.get(&name).cloned(),
                automatic: self.placement.automatic.contains(&name),
                name: name.clone(),
                line: span.line,
            });
        }
        self.bind(name, target, span)
    }

    fn unpin(&mut self, name: &str, span: Span) -> Result<(), String> {
        if self.resolve_join(name)? || self.placement.automatic.remove(name) {
            return Ok(());
        }
        if self.placement.live.contains_key(name) {
            self.release(name, span);
            return Ok(());
        }
        // A loop may arrive free on entry and pinned only on later turns.
        if self.loop_header
            && self.resolving
            && self.numbered == Some(false)
            && self.defined.contains_key(name)
        {
            return Ok(());
        }
        Err(format!(
            "no active pin for {name}. Pin a symbolic name first"
        ))
    }

    pub(super) fn close_scope(&mut self, span: Span) -> Result<(), String> {
        let scope = self
            .placement
            .scopes
            .pop()
            .ok_or("unmatched } in script. Open a scoped pin first")?;
        if scope.previous.is_none() && !scope.automatic {
            self.placement.automatic.remove(&scope.name);
            self.release(&scope.name, span);
            return Ok(());
        }
        self.bind(scope.name, scope.previous, span)
    }

    fn resolve_join(&mut self, name: &str) -> Result<bool, String> {
        if !self.conflicts.contains_key(name) {
            return Ok(false);
        }
        if !self.resolving || self.late.contains(name) {
            return Err(format!(
                "move the resolving pin or unpin for {name} to the start of the join"
            ));
        }
        self.conflicts.remove(name);
        Ok(true)
    }

    pub(super) fn bind(
        &mut self,
        name: String,
        target: Option<String>,
        span: Span,
    ) -> Result<(), String> {
        let Some(reg) = target else {
            self.release(&name, span);
            self.placement.automatic.insert(name);
            return Ok(());
        };
        if let Some(owner) = self.placement.owner(&reg)
            && owner != name
        {
            return Err(format!(
                "{reg} already holds {owner}. Unpin {owner} or choose another register"
            ));
        }
        self.placement.automatic.remove(&name);
        let position = self.body.len() as u32;
        self.placement.end(&name, position);
        self.placement
            .ranges
            .entry(reg.clone())
            .or_default()
            .push((position, u32::MAX));
        self.placement.live.insert(name.clone(), reg.clone());
        self.transfer(name, reg, span);
        Ok(())
    }

    fn release(&mut self, name: &str, span: Span) {
        if self.placement.end(name, self.body.len() as u32) && self.defined.contains_key(name) {
            let tmp = self.fresh();
            self.transfer(name.into(), tmp, span);
        }
    }

    fn transfer(&mut self, name: String, reg: String, span: Span) {
        let Some(current) = self.defined.get_mut(&name) else {
            return;
        };
        if *current == reg {
            return;
        }
        let old = std::mem::replace(current, reg.clone());
        self.body.push(instr(
            "mov",
            vec![BadOperand::Name(reg), BadOperand::Name(old)],
            span,
        ));
    }

    // New virtuals cross the allocator's call wall. Capture the result before restoration.
    pub(super) fn suspend(
        &mut self,
        mut args: Vec<BadOperand>,
        span: Span,
    ) -> (Vec<BadOperand>, BTreeMap<String, BadOperand>) {
        let mut saved = BTreeMap::new();
        for reg in self
            .placement
            .live
            .keys()
            .filter_map(|name| self.defined.get(name))
            .cloned()
            .collect::<Vec<_>>()
        {
            let tmp = BadOperand::Name(self.fresh());
            self.body.push(instr(
                "mov",
                vec![tmp.clone(), BadOperand::Name(reg.clone())],
                span,
            ));
            saved.insert(reg, tmp);
        }
        for arg in &mut args {
            if let BadOperand::Name(reg) = arg
                && let Some(tmp) = saved.get(reg)
            {
                *arg = tmp.clone();
            }
        }
        (args, saved)
    }
}

impl Placement {
    pub(super) fn skip_close(&mut self) -> Result<(), String> {
        self.scopes
            .pop()
            .ok_or("unmatched } after JMP. Open a scoped pin first")?;
        Ok(())
    }

    // Only the rule changes at an exit. The join snapshots the current
    // value from the active binding before applying the destination rules.
    pub(super) fn edge_rules(
        &self,
        destination: usize,
    ) -> Result<BTreeMap<String, String>, String> {
        let mut rules = self.rules();
        for scope in self.scopes.iter().rev() {
            if scope.line == destination {
                return Ok(rules);
            }
            rules.remove(&scope.name);
            if let Some(reg) = &scope.previous {
                rules.insert(scope.name.clone(), reg.clone());
            } else if scope.automatic {
                rules.insert(scope.name.clone(), "auto".into());
            }
        }
        if destination != 0 {
            return Err(format!(
                "jump enters scoped pin on line {destination}. Jump before its opening pin instead"
            ));
        }
        Ok(rules)
    }

    pub(super) fn rule_count(&self) -> usize {
        self.live.len() + self.automatic.len() + self.scopes.len()
    }

    pub(super) fn rules(&self) -> BTreeMap<String, String> {
        let mut rules = self.live.clone();
        rules.extend(self.automatic.iter().map(|n| (n.clone(), "auto".into())));
        rules
    }

    pub(super) fn reset(&mut self, pos: u32) {
        for name in self.live.keys().cloned().collect::<Vec<_>>() {
            self.end(&name, pos);
        }
        self.automatic.clear();
    }
}
