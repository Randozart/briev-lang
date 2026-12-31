//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! A single contiguous run containing all vector uses in a definition
//! cannot carry a vector across a control edge if every read follows a
//! local definition. Keep the ordinary lowering for every other case.
use super::{Decision, Functions, Op, Request, Script, Span, parse};
use crate::ast::bad::BadRawBlock;
use std::collections::BTreeMap;

type Line<'a> = (usize, &'a str, usize);
pub(in crate::parser::bad::script) struct Batch<'a> {
    pub(in crate::parser::bad::script) start: usize,
    pub(in crate::parser::bad::script) end: usize,
    names: Vec<&'a str>,
    code: Vec<String>,
    addresses: Vec<(&'a str, bool)>,
    decisions: Vec<(usize, Decision)>,
}

struct Bank<'a> {
    x86: bool,
    halves: usize,
    live: BTreeMap<&'a str, usize>,
    last: BTreeMap<&'a str, usize>,
    free: Vec<usize>,
}

// Reject split runs, including instructions hidden after a semicolon.
// A fixed lane count makes register pairs indivisible throughout the run.
pub(in crate::parser::bad::script) fn plan<'a>(
    lines: &[Line<'a>],
    family: &str,
) -> Option<Batch<'a>> {
    if family == "riscv64" || lines.iter().any(|l| l.1.contains(';')) {
        return None;
    }
    let start = lines.iter().position(|l| parse(l.1).is_some())?;
    let end = lines.iter().rposition(|l| parse(l.1).is_some())? + 1;
    if !(2..=256).contains(&(end - start)) {
        return None;
    }
    let mut batch = Batch {
        start,
        end,
        names: Vec::new(),
        code: Vec::new(),
        addresses: Vec::new(),
        decisions: Vec::new(),
    };
    let run = &lines[start..end];
    let mut bank = Bank::new(run, family)?;
    for &(offset, text, line) in run {
        let req = parse(text)?;
        let recipe = bank.emit(&mut batch, &req, offset)?;
        batch.decisions.push((
            offset,
            Decision {
                line,
                lanes: req.lanes,
                operation: req.op.name.to_ascii_uppercase(),
                request: req.mode,
                recipe,
            },
        ));
    }
    batch.code.push("ret".into());
    Some(batch)
}

impl Batch<'_> {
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
        for name in &self.names {
            s.name(name)?;
        }
        let mut args = Vec::new();
        for &(addr, write) in &self.addresses {
            args.push(s.packed_pointer(addr, write, self.decisions[0].1.lanes * 4)?);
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
        let mut last = BTreeMap::new();
        for &(offset, text, _) in run {
            let req = parse(text)?;
            if req.mode != "portable" || req.lanes != halves * 4 {
                return None;
            }
            last.extend(
                req.args
                    .split(',')
                    .skip(1)
                    .map(str::trim)
                    .filter(|n| !n.starts_with('['))
                    .map(|n| (n, offset)),
            );
        }
        Some(Self {
            x86,
            halves,
            live: BTreeMap::new(),
            last,
            free,
        })
    }

    fn emit(&mut self, b: &mut Batch<'a>, r: &Request<'a>, at: usize) -> Option<String> {
        let args: Vec<_> = r.args.split(',').map(str::trim).collect();
        let (dst, src, right) = match (r.op.name, args.as_slice()) {
            ("store", [addr, name]) => {
                let reg = *self.live.get(name)?;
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
            let d = self.free.pop()?;
            for i in 0..self.halves {
                self.compute(&mut b.code, r.op, [d + i, l + i, h + i]);
            }
            self.release(src, at);
            self.release(rhs, at);
            (d, self.report(r, [d, l, h]))
        } else {
            let d = self.free.pop()?;
            self.transfer(b, src, d, false)?;
            (d, format!("register run load {}", self.register(d)))
        };
        if let Some(old) = self.live.insert(dst, reg) {
            self.free.push(old);
        }
        self.release(dst, at);
        Some(recipe)
    }

    fn release(&mut self, name: &str, at: usize) {
        if self.last.get(name).is_none_or(|last| *last <= at)
            && let Some(reg) = self.live.remove(name)
        {
            self.free.push(reg);
        }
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

    fn input(&self, b: &mut Batch<'a>, arg: &'a str, temp: usize) -> Option<usize> {
        if arg.starts_with('[') {
            self.transfer(b, arg, temp, false)?;
            return Some(temp);
        }
        self.live.get(arg).copied()
    }

    fn transfer(&self, b: &mut Batch<'a>, addr: &'a str, reg: usize, write: bool) -> Option<()> {
        if !addr.starts_with('[') {
            return None;
        }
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
        out.push(format!("movdqa %xmm{l}, %xmm{d}"));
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
