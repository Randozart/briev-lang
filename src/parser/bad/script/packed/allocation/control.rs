//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Each packed instruction becomes a private leaf. Across these leaves the
//! integer script ABI reserves a fixed vector home per name. Never extend
//! this convention across arbitrary calls, including a call outside the
//! lexical run that a back edge could execute with live vectors.
use super::{Bank, Batch, Decision, Line, Request, parse};
use crate::parser::bad::{
    script::{flow, operation},
    split_ws,
};
use std::collections::BTreeMap;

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
    let mut batches = BTreeMap::new();
    for (i, &(offset, text, line)) in lines.iter().enumerate().take(end).skip(start) {
        let Some(req) = parse(text) else {
            continue;
        };
        let mut batch = Batch {
            end: i + 1,
            ..Default::default()
        };
        let recipe = bank.fixed(&mut batch, &req)?;
        batch.code.push("ret".into());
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
        batches.insert(i, batch);
    }
    Some(batches)
}

impl<'a> Bank<'a> {
    fn home(&mut self, name: &'a str) -> Option<usize> {
        if name.starts_with('[') {
            return None;
        }
        if let Some(&reg) = self.live.get(name) {
            return Some(reg);
        }
        let reg = self.free.pop()?;
        self.live.insert(name, reg);
        Some(reg)
    }

    fn source(&mut self, b: &mut Batch<'a>, name: &'a str, temp: usize) -> Option<usize> {
        if name.starts_with('[') {
            return self.input(b, name, temp);
        }
        b.reads.push(name);
        self.home(name)
    }

    fn fixed(&mut self, b: &mut Batch<'a>, r: &Request<'a>) -> Option<String> {
        let args: Vec<_> = r.args.split(',').map(str::trim).collect();
        let dst = args[0];
        if let ("store", [addr, name]) = (r.op.name, args.as_slice()) {
            let reg = self.home(name)?;
            b.reads.push(name);
            self.transfer(b, addr, reg, true)?;
            return Some(format!("fixed store {}", self.register(reg)));
        }
        let d = self.home(dst)?;
        b.names.push(dst);
        b.write = Some(dst);
        match (r.op.name, args.as_slice()) {
            ("load", [_, addr]) => {
                self.transfer(b, addr, d, false)?;
                Some(format!("fixed load {}", self.register(d)))
            }
            ("load" | "store", _) => None,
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
        self.compute(&mut b.code, r.op, [d, l, h]);
    }
}
