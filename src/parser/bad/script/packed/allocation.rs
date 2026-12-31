//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! A straight-line run containing all vector uses in a definition
//! cannot carry a vector across a control edge if every read follows a
//! local definition. Control-flow regions use fixed homes instead.
mod control;
use super::{Decision, Functions, Op, Request, Script, Span, parse};
use crate::ast::bad::BadRawBlock;
use std::collections::BTreeMap;

type Line<'a> = (usize, &'a str, usize);
#[derive(Default)]
pub(in crate::parser::bad::script) struct Batch<'a> {
    reads: Vec<&'a str>,
    writes: std::collections::BTreeSet<&'a str>,
    pub(in crate::parser::bad::script) end: usize,
    names: Vec<&'a str>,
    scalars: Vec<Line<'a>>,
    code: Vec<String>,
    addresses: Vec<(&'a str, bool)>,
    decisions: Vec<(usize, Decision)>,
}

struct Bank<'a> {
    x86: bool,
    halves: usize,
    live: BTreeMap<&'a str, usize>,
    uses: BTreeMap<&'a str, Vec<usize>>,
    position: usize,
    free: Vec<usize>,
    stack: BTreeMap<&'a str, usize>,
    slots: Vec<usize>,
    frame: usize,
    events: String,
}

// Reject split runs, including instructions hidden after a semicolon.
// A fixed lane count makes register pairs indivisible throughout the run.
pub(in crate::parser::bad::script) fn plan<'a>(
    lines: &[Line<'a>],
    family: &str,
) -> BTreeMap<usize, Batch<'a>> {
    select(lines, family).unwrap_or_default()
}

fn select<'a>(lines: &[Line<'a>], family: &str) -> Option<BTreeMap<usize, Batch<'a>>> {
    if family == "riscv64" || lines.iter().any(|l| l.1.contains(';')) {
        return None;
    }
    let start = lines.iter().position(|l| parse(l.1).is_some())?;
    let end = lines.iter().rposition(|l| parse(l.1).is_some())? + 1;
    if !(2..=256).contains(&(end - start)) {
        return None;
    }
    let run = &lines[start..end];
    let mut bank = Bank::new(run, family)?;
    if control::crosses_edge(run) {
        return control::plan(lines, start, end, bank);
    }
    let mut batch = Batch {
        end,
        ..Default::default()
    };
    for &(offset, text, line) in run {
        let Some(req) = parse(text) else {
            batch.scalars.push((offset, text, line));
            continue;
        };
        let mut recipe = bank.emit(&mut batch, &req, offset)?;
        recipe.push_str(&bank.events);
        bank.events.clear();
        batch.decisions.push((
            offset,
            Decision {
                count: None,
                line,
                lanes: req.lanes,
                operation: req.op.name.to_ascii_uppercase(),
                request: req.mode,
                recipe,
            },
        ));
    }
    if !batch.independent(family) {
        return None;
    }
    bank.finish(&mut batch.code);
    batch.code.push("ret".into());
    Some(BTreeMap::from([(start, batch)]))
}

impl Batch<'_> {
    // Defer pure integer work until after the leaf. Physical aliases of
    // pinned pointers cannot be compared by spelling, so reject those.
    fn independent(&self, family: &str) -> bool {
        if self.scalars.is_empty() {
            return true;
        }
        let writes: Option<Vec<_>> = self
            .scalars
            .iter()
            .map(|&(_, text, _)| {
                let (op, _, args) = super::super::operation(text, family).ok()?;
                if !matches!(op.as_str(), "mov" | "add" | "sub" | "mul") || args.contains('(') {
                    return None;
                }
                Some(args.split_once(',')?.0.trim())
            })
            .collect();
        let Some(writes) = writes else {
            return false;
        };
        self.addresses.iter().all(|(addr, _)| {
            let ptr = addr.trim_start_matches('[').trim_end_matches(']').trim();
            let physical = ptr
                .to_ascii_lowercase()
                .strip_prefix('r')
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()));
            !physical && !writes.contains(&ptr)
        })
    }

    pub(in crate::parser::bad::script) fn lower(
        &self,
        f: &mut Functions<'_>,
        s: &mut Script,
        span: Span,
    ) -> Result<(), String> {
        if s.status.is_some() {
            return Err("script already ended. Move instructions before endprogram".into());
        }
        if !f.imports.simd() {
            return Err("packed operations require import std.simd before data".into());
        }
        if *s.numbered.get_or_insert(false) {
            return Err("packed operations use ABI calls. Use symbolic registers".into());
        }
        s.resolving = false;
        for name in &self.reads {
            if !s.defined.contains_key(&format!(".simd.{name}")) {
                return Err(format!(
                    "undefined vector {name}. Initialize it on every incoming path"
                ));
            }
        }
        for name in &self.writes {
            let key = format!(".simd.{name}");
            s.defined.insert(key.clone(), key);
        }
        for name in &self.names {
            s.name(name)?;
        }
        let mut args = Vec::new();
        for &(addr, write) in &self.addresses {
            let lanes = self.decisions[0].1.lanes;
            if addr.starts_with('[') {
                args.push(s.packed_pointer(addr, write, lanes * 4)?);
            } else {
                s.name(addr)?;
                let dst = super::super::vectors::slot_address(f, s, addr, lanes, span);
                args.push(super::BadOperand::Name(dst));
            }
        }
        let name = format!("packed.run.{}", span.start);
        f.leaves.entry(name.clone()).or_insert_with(|| BadRawBlock {
            target: f.family.into(),
            name: Some(format!("__bad_fn_{name}")),
            lines: self.code.clone(),
            span,
        });
        f.calls.packed.extend(self.decisions.iter().cloned());
        f.call(s, &name, args, span)?;
        for &(offset, text, line) in &self.scalars {
            f.line(s, text, Span::new(offset, offset + text.len(), line, 0))
                .map_err(|e| format!("scalar line {line}: {e}"))?;
        }
        Ok(())
    }
}

impl<'a> Bank<'a> {
    fn new(run: &[Line<'a>], family: &str) -> Option<Self> {
        let halves = parse(run[0].1)?.lanes / 4;
        let x86 = family == "x86_64";
        // XMM0..4 and V0..4 are temporary operands. AAPCS64 V8..15
        // have preservation requirements, so use V16..31 for values.
        let pool = if x86 { 5..16 } else { 16..32 };
        let free = pool
            .step_by(halves)
            .filter(|r| !x86 || r + halves <= 16)
            .rev()
            .collect();
        let mut uses: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for &(offset, text, _) in run {
            let Some(req) = parse(text) else {
                continue;
            };
            if req.mode != "portable" || req.lanes != halves * 4 {
                return None;
            }
            req.args
                .split(',')
                .skip(1)
                .map(str::trim)
                .filter(|n| !n.starts_with('['))
                .for_each(|n| uses.entry(n).or_default().push(offset));
        }
        Some(Self {
            x86,
            halves,
            live: BTreeMap::new(),
            uses,
            position: 0,
            free,
            stack: Default::default(),
            slots: Vec::new(),
            frame: 0,
            events: String::new(),
        })
    }

    fn emit(&mut self, b: &mut Batch<'a>, r: &Request<'a>, at: usize) -> Option<String> {
        self.position = at;
        let args: Vec<_> = r.args.split(',').map(str::trim).collect();
        let (dst, src, right) = match (r.op.name, args.as_slice()) {
            ("store", [addr, name]) => {
                if name.starts_with('[') {
                    return None;
                }
                let reg = self.input(b, name, 0)?;
                self.transfer(b, addr, reg, true)?;
                self.release(name, at);
                return Some(format!("register run store {}", self.register(reg)));
            }
            ("load", [dst, addr]) if addr.starts_with('[') => (*dst, *addr, None),
            ("load" | "store", _) => return None,
            (_, [dst, left, right]) => (*dst, *left, Some(*right)),
            _ => return None,
        };
        if dst.starts_with('[') {
            return None;
        }
        b.names.push(dst);
        let (reg, recipe) = if let Some(rhs) = right {
            let l = self.input(b, src, 0)?;
            let h = self.input(b, rhs, 2)?;
            let d = self.obtain(b, &[l, h])?;
            for i in 0..self.halves {
                self.compute(&mut b.code, r.op, [d + i, l + i, h + i]);
            }
            self.release(src, at);
            self.release(rhs, at);
            (d, self.report(r, [d, l, h]))
        } else {
            let d = self.obtain(b, &[])?;
            self.transfer(b, src, d, false)?;
            (d, format!("register run load {}", self.register(d)))
        };
        self.discard_slot(dst);
        if let Some(old) = self.live.insert(dst, reg) {
            self.free.push(old);
        }
        self.release(dst, at);
        Some(recipe)
    }

    fn release(&mut self, name: &str, at: usize) {
        if self
            .uses
            .get(name)
            .and_then(|u| u.last())
            .is_some_and(|last| *last > at)
        {
            return;
        }
        self.discard_slot(name);
        if let Some(reg) = self.live.remove(name) {
            self.free.push(reg);
        }
    }

    fn discard_slot(&mut self, name: &str) {
        if let Some(slot) = self.stack.remove(name) {
            self.slots.push(slot);
        }
    }

    fn next_use(&self, name: &str) -> usize {
        let uses = &self.uses[name];
        uses.get(uses.partition_point(|&at| at <= self.position))
            .copied()
            .unwrap_or(usize::MAX)
    }

    // Evict the non-input whose next read is furthest away. The current inputs
    // must survive both halves of a split operation.
    fn obtain(&mut self, b: &mut Batch<'a>, inputs: &[usize]) -> Option<usize> {
        if let Some(reg) = self.free.pop() {
            return Some(reg);
        }
        let (&name, &reg) = self
            .live
            .iter()
            .filter(|(_, reg)| !inputs.contains(reg))
            .max_by_key(|(name, _)| self.next_use(name))?;
        let slot = self.slots.pop().unwrap_or_else(|| {
            let offset = self.frame;
            self.frame += 16 * self.halves;
            offset
        });
        if self.frame > 1024 {
            return None;
        }
        self.live.remove(name);
        self.stack.insert(name, slot);
        self.spill_access(&mut b.code, reg, true, name);
        Some(reg)
    }

    fn spill_access(&mut self, code: &mut Vec<String>, reg: usize, write: bool, name: &str) {
        let slot = self.stack[name];
        let action = if write { "spill" } else { "reload" };
        self.events.push_str(&format!(
            ", {action} {name} via {} at SP+{slot}",
            self.register(reg)
        ));
        for i in 0..self.halves {
            let off = slot + 16 * i;
            let n = reg + i;
            code.push(match (self.x86, write) {
                (true, false) => format!("movdqu {off}(%rsp), %xmm{n}"),
                (true, true) => format!("movdqu %xmm{n}, {off}(%rsp)"),
                (false, false) => format!("ldr q{n}, [sp, #{off}]"),
                (false, true) => format!("str q{n}, [sp, #{off}]"),
            });
        }
    }

    fn finish(&self, code: &mut Vec<String>) {
        let size = self.frame;
        if size == 0 {
            return;
        }
        let (enter, leave) = if self.x86 {
            // SysV enters the leaf with the eight-byte return address on stack.
            let size = size + 8;
            (format!("subq ${size}, %rsp"), format!("addq ${size}, %rsp"))
        } else {
            (
                format!("sub sp, sp, #{size}"),
                format!("add sp, sp, #{size}"),
            )
        };
        code.insert(0, enter);
        code.push(leave);
    }

    fn report(&self, r: &Request<'_>, regs: [usize; 3]) -> String {
        let family = if self.x86 { "x86_64" } else { "aarch64" };
        let op = r.op.baseline(family, r.lanes);
        let [dst, left, right] = regs.map(|reg| self.register(reg));
        format!("register run {op} {dst} ← {left}, {right}")
    }

    fn register(&self, reg: usize) -> String {
        let prefix = if self.x86 { "XMM" } else { "V" };
        let pair = if self.halves == 2 {
            format!(" + {prefix}{}", reg + 1)
        } else {
            String::new()
        };
        format!("{prefix}{reg}{pair}")
    }

    fn input(&mut self, b: &mut Batch<'a>, arg: &'a str, temp: usize) -> Option<usize> {
        if arg.starts_with('[') {
            self.transfer(b, arg, temp, false)?;
            return Some(temp);
        }
        if self.stack.contains_key(arg) {
            self.spill_access(&mut b.code, temp, false, arg);
            return Some(temp);
        }
        self.live.get(arg).copied()
    }

    fn transfer(&self, b: &mut Batch<'a>, addr: &'a str, reg: usize, write: bool) -> Option<()> {
        if !addr.starts_with('[') {
            return None;
        }
        self.access(b, addr, reg, write)
    }

    fn access(&self, b: &mut Batch<'a>, addr: &'a str, reg: usize, write: bool) -> Option<()> {
        let idx = b
            .addresses
            .iter()
            .position(|a| a.0 == addr)
            .unwrap_or(b.addresses.len());
        if idx >= 3 {
            return None;
        }
        if idx == b.addresses.len() {
            b.addresses.push((addr, write));
        }
        b.addresses[idx].1 |= write;
        for i in 0..self.halves {
            let n = reg + i;
            let base = ["%rdi", "%rsi", "%rdx"][idx];
            let off = i * 16;
            b.code.push(match (self.x86, write) {
                (true, false) => format!("movdqu {off}({base}), %xmm{n}"),
                (true, true) => format!("movdqu %xmm{n}, {off}({base})"),
                (false, false) => format!("ldr q{n}, [x{idx}, #{off}]"),
                (false, true) => format!("str q{n}, [x{idx}, #{off}]"),
            });
        }
        Some(())
    }

    fn compute(&self, out: &mut Vec<String>, op: &Op, [d, l, r]: [usize; 3]) {
        if !self.x86 {
            let view = op.view();
            out.push(format!("{} v{d}{view}, v{l}{view}, v{r}{view}", op.neon));
            return;
        }
        if l != d {
            out.push(format!("movdqa %xmm{l}, %xmm{d}"));
        }
        if op.name != "mul" {
            out.push(format!("{} %xmm{r}, %xmm{d}", op.sse));
            return;
        }
        // Compute odd products separately without destroying either source.
        out.extend([
            format!("movdqa %xmm{l}, %xmm4"),
            "psrldq $4, %xmm4".into(),
            format!("pmuludq %xmm{r}, %xmm{d}"),
            // The low half of the left memory operand has been consumed.
            format!("movdqa %xmm{r}, %xmm0"),
            "psrldq $4, %xmm0".into(),
            "pmuludq %xmm0, %xmm4".into(),
            format!("pshufd $0x88, %xmm{d}, %xmm{d}"),
            "pshufd $0x88, %xmm4, %xmm4".into(),
            format!("punpckldq %xmm4, %xmm{d}"),
        ]);
    }
}
