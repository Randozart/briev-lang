//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Adjacent packed instructions share a private leaf. Across these leaves the
//! integer script ABI reserves a fixed vector home per name. Never extend
//! this convention across arbitrary calls, including a call outside the
//! lexical run that a back edge could execute with live vectors.
use super::{Bank, Batch, Decision, Line, Request, parse};
use crate::parser::bad::{
    script::{flow, operation},
    split_ws,
};
use std::collections::{BTreeMap, BTreeSet};

fn edge(text: &str) -> bool {
    text.ends_with(':') || flow::arity(&split_ws(text).0.to_ascii_lowercase()).is_some()
}

pub(super) fn crosses_edge(run: &[Line<'_>]) -> bool {
    run.iter().any(|l| edge(l.1))
}

fn safe(text: &str, family: &str) -> bool {
    if edge(text) || parse(text).is_some() {
        return true;
    }
    if text.contains('(') {
        return false;
    }
    matches!(split_ws(text).0, "pin" | "unpin" | "endprogram" | "}")
        || operation(text, family).is_ok()
}

pub(super) fn plan<'a>(
    lines: &[Line<'a>],
    start: usize,
    end: usize,
    mut bank: Bank<'a>,
) -> Option<BTreeMap<usize, Batch<'a>>> {
    let family = if bank.x86 { "x86_64" } else { "aarch64" };
    // A straight-line tail cannot re-enter the region. Once all vector
    // uses are past, an ordinary call in that tail needs no preservation.
    let checked = if crosses_edge(&lines[end..]) {
        lines
    } else {
        &lines[..end]
    };
    if !checked.iter().all(|l| safe(l.1, family)) {
        return None;
    }
    let run = &lines[start..end];
    let scratch = bank.assign(run)?;
    let mut batches = BTreeMap::new();
    let mut i = start;
    while i < end {
        if parse(lines[i].1).is_none() {
            i += 1;
            continue;
        }
        let batch = bank.block(&lines[..end], i, scratch)?;
        let next = batch.end;
        batches.insert(i, batch);
        i = next;
    }
    Some(batches)
}

impl<'a> Bank<'a> {
    // Prefer frequently referenced names. Stable sorting preserves first
    // occurrence for ties. Reserve a result pair only when spilling.
    fn assign(&mut self, run: &[Line<'a>]) -> Option<Option<usize>> {
        let mut names = Vec::new();
        let mut seen = BTreeSet::new();
        for r in run.iter().filter_map(|l| parse(l.1)) {
            names.extend(
                r.args
                    .split(',')
                    .map(str::trim)
                    .filter(|n| !n.starts_with('[') && seen.insert(*n)),
            );
        }
        let mut scratch = None;
        if names.len() > self.free.len() {
            names.sort_by_key(|name| std::cmp::Reverse(self.uses.get(name).map_or(0, Vec::len)));
            scratch = Some(self.free.remove(0));
            if (names.len() - self.free.len()) * 16 * self.halves > 1024 {
                return None;
            }
        }
        self.live
            .extend(names.into_iter().zip(self.free.drain(..).rev()));
        Some(scratch)
    }

    fn block(&self, lines: &[Line<'a>], start: usize, scratch: Option<usize>) -> Option<Batch<'a>> {
        let mut b = Batch {
            end: start,
            ..Default::default()
        };
        let mut addresses = BTreeSet::new();
        for &(offset, text, line) in &lines[start..] {
            let Some(r) = parse(text) else {
                break;
            };
            addresses.extend(
                r.args
                    .split(',')
                    .map(str::trim)
                    .filter(|n| !self.live.contains_key(n)),
            );
            if addresses.len() > 3 {
                break;
            }
            let recipe = self.fixed(&mut b, &r, scratch)?;
            b.decisions.push((
                offset,
                Decision {
                    count: None,
                    line,
                    lanes: r.lanes,
                    operation: r.op.name.to_ascii_uppercase(),
                    request: r.mode,
                    recipe,
                },
            ));
            b.end += 1;
        }
        if b.end == start {
            return None;
        }
        let first = lines[start].2;
        for (_, decision) in &mut b.decisions {
            decision
                .recipe
                .push_str(&format!(", helper at line {first}"));
        }
        b.code.push("ret".into());
        Some(b)
    }

    fn source(&self, b: &mut Batch<'a>, name: &'a str, temp: usize) -> Option<usize> {
        if name.starts_with('[') {
            self.transfer(b, name, temp, false)?;
            return Some(temp);
        }
        if !b.writes.contains(name) {
            b.reads.push(name);
        }
        if let Some(&reg) = self.live.get(name) {
            return Some(reg);
        }
        self.access(b, name, temp, false)?;
        Some(temp)
    }

    fn fixed(&self, b: &mut Batch<'a>, r: &Request<'a>, scratch: Option<usize>) -> Option<String> {
        let args: Vec<_> = r.args.split(',').map(str::trim).collect();
        let dst = args[0];
        let mut recipe = if r.op.name == "store" {
            self.store(b, &args)?
        } else {
            if dst.starts_with('[') {
                return None;
            }
            let d = self.live.get(dst).copied().or(scratch)?;
            let mut recipe = self.produce(b, r, &args, d)?;
            b.names.push(dst);
            b.writes.insert(dst);
            if !self.live.contains_key(dst) {
                self.access(b, dst, d, true)?;
                recipe.push_str(&format!(", spill {dst}"));
            }
            recipe
        };
        for name in &args[1..] {
            if !name.starts_with('[') && !self.live.contains_key(name) {
                recipe.push_str(&format!(", reload {name}"));
            }
        }
        Some(recipe)
    }

    fn store(&self, b: &mut Batch<'a>, args: &[&'a str]) -> Option<String> {
        let [addr, name] = args else {
            return None;
        };
        if name.starts_with('[') {
            return None;
        }
        let reg = self.source(b, name, 0)?;
        self.transfer(b, addr, reg, true)?;
        Some(format!("fixed store {}", self.register(reg)))
    }

    fn produce(
        &self,
        b: &mut Batch<'a>,
        r: &Request<'a>,
        args: &[&'a str],
        d: usize,
    ) -> Option<String> {
        match (r.op.name, args) {
            ("load", [_, addr]) => {
                self.transfer(b, addr, d, false)?;
                Some(format!("fixed load {}", self.register(d)))
            }
            ("load", _) => None,
            (_, [_, left, right]) => {
                let l = self.source(b, left, 0)?;
                let h = self.source(b, right, 2)?;
                for i in 0..self.halves {
                    self.fixed_half(b, r, [d + i, l + i, h + i]);
                }
                Some(format!("fixed {}", self.report(r, [d, l, h])))
            }
            _ => None,
        }
    }

    // SSE2 copies the left argument over the destination first. Preserve
    // an aliased right argument in its own scratch half before that copy.
    fn fixed_half(&self, b: &mut Batch<'_>, r: &Request<'_>, [d, l, mut h]: [usize; 3]) {
        if self.x86 && h == d {
            // Only one half is processed at a time. A named right
            // operand leaves the memory-input scratch register free.
            let tmp = 2;
            b.code.push(format!("movdqa %xmm{h}, %xmm{tmp}"));
            h = tmp;
        }
        super::compute(self.x86, &mut b.code, r.op, [d, l, h]);
    }
}
