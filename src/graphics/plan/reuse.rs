//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! G5.2 (2026-12-29): only reuse earlier pure results in the current
//! lexical scope or its ancestors. No motion across arms or raster links.
//! The reference path bypasses this pass along with predicate folding.
use super::*;
use std::collections::BTreeMap;

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Operation {
    Binary(usize),
    Call(Function),
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Operand {
    Value(usize),
    Float(u32),
    Bool(bool),
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Expression {
    operation: Operation,
    shape: Shape,
    stages: Uses,
    inputs: Vec<Operand>,
}

impl Plan {
    // Joins follow their two contiguous regions. Skip entire intervals
    // even for dead joins, then visit siblings in definition order.
    pub(super) fn siblings(
        &self,
        live: &BTreeSet<usize>,
        mut range: std::ops::Range<usize>,
    ) -> Vec<usize> {
        let mut siblings = Vec::new();
        while let Some(id) = range.next_back() {
            if let Kind::Choice { start, .. } = self.steps[id].kind {
                range.end = start;
            }
            if live.contains(&id) {
                siblings.push(id);
            }
        }
        siblings.reverse();
        siblings
    }

    pub(super) fn reuse(&self, live: &BTreeSet<usize>, stages: &[Uses]) -> BTreeMap<usize, usize> {
        let mut pass = Reuse {
            plan: self,
            live,
            stages,
            aliases: BTreeMap::new(),
        };
        pass.region(0..self.steps.len(), &mut Vec::new());
        pass.aliases
    }
}

struct Reuse<'a> {
    plan: &'a Plan,
    live: &'a BTreeSet<usize>,
    stages: &'a [Uses],
    aliases: BTreeMap<usize, usize>,
}

impl Reuse<'_> {
    fn operand(&self, id: usize) -> Operand {
        match self.plan.steps[id].kind {
            Kind::Float(x) => Operand::Float(x.to_bits()),
            Kind::Bool(x) => Operand::Bool(x),
            _ => Operand::Value(self.aliases.get(&id).copied().unwrap_or(id)),
        }
    }

    fn key(&self, id: usize) -> Option<Expression> {
        let step = &self.plan.steps[id];
        let operation = match step.kind {
            Kind::Binary(op) => Operation::Binary(op as usize),
            Kind::Call(f) => Operation::Call(f),
            _ => return None,
        };
        Some(Expression {
            operation,
            shape: step.value.shape,
            stages: self.stages[id],
            inputs: step.inputs.iter().map(|&v| self.operand(v)).collect(),
        })
    }

    fn region(
        &mut self,
        range: std::ops::Range<usize>,
        scopes: &mut Vec<BTreeMap<Expression, usize>>,
    ) {
        scopes.push(BTreeMap::new());
        for id in self.plan.siblings(self.live, range) {
            if let Kind::Choice { start, split, .. } = self.plan.steps[id].kind {
                self.region(start..split, scopes);
                self.region(split..id, scopes);
                continue;
            }
            let Some(key) = self.key(id) else { continue };
            if let Some(&prior) = scopes.iter().rev().find_map(|scope| scope.get(&key)) {
                self.aliases.insert(id, prior);
            } else {
                scopes.last_mut().expect("active region").insert(key, id);
            }
        }
        scopes.pop();
    }
}
