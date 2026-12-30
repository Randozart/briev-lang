//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Physical ownership at scalar script boundaries. A reservation is not a write.
use super::{BadOperand, BadRegisters, Script, Span, instr, split_ws};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Placement {
    pub(super) live: BTreeMap<String, String>,
    automatic: BTreeSet<String>,
    pub(super) reserved: BTreeSet<String>,
}

impl Placement {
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
        let Some((canonical, None)) = regs.resolve_alias(text, family) else {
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
        .is_some_and(|n| n <= 15 && reg == format!("r{n}"));
    if !valid || !regs.exists(&reg, family) {
        return Err(format!(
            "unavailable pin {text} on {family}. Choose a mapped R0 through R15"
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
            if self.placement.automatic.remove(args) {
                return Ok(());
            }
            if !self.placement.live.contains_key(args) {
                return Err(format!(
                    "no active pin for {args}. Pin a symbolic name first"
                ));
            }
            self.release(args, span);
            return Ok(());
        }
        let (name, target) = select(args, family, regs)?;
        let name = self.name(name)?;
        if self.numbered == Some(true) {
            return Err("pin a symbolic name, such as pin cargo = R0".into());
        }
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
        self.placement.reserved.insert(reg.clone());
        self.placement.live.insert(name.clone(), reg.clone());
        self.transfer(name, reg, span);
        Ok(())
    }

    fn release(&mut self, name: &str, span: Span) {
        if self.placement.live.remove(name).is_some() && self.defined.contains_key(name) {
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
