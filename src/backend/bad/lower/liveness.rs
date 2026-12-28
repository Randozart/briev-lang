// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Liveness of the two integer materialization registers. Record expanded
//! core operations before synthetic moves exist, so those moves cannot
//! accidentally prove their own destinations dead.

use super::{BadInstr, BadOperand, Bound, HashMap, Lowerer, Ref};
use crate::backend::bad::registry::Flow;

const BOTH: u8 = 3;

#[derive(Default)]
struct Step {
    reads: u8,
    writes: u8,
    flow: Flow,
    target: Option<String>,
    needs_scratch: bool,
}

#[derive(Default)]
pub(super) struct Graph {
    labels: HashMap<String, usize>,
    steps: Vec<Step>,
}

impl Graph {
    pub(super) fn label(&mut self, symbol: &str) {
        self.labels.insert(symbol.to_owned(), self.steps.len());
    }

    pub(super) fn opaque(&mut self) {
        self.steps.push(Step {
            reads: BOTH,
            ..Step::default()
        });
    }

    // Propagate each bit only on its first arrival at an instruction.
    // Backedges converge even for loops without an exit.
    pub(super) fn solve(self) -> Vec<u8> {
        let n = self.steps.len();
        let mut incoming = vec![Vec::new(); n + 1];
        let mut live = vec![0; n + 1];
        let mut work = Vec::new();
        for (i, step) in self.steps.iter().enumerate() {
            if !matches!(step.flow, Flow::Jump | Flow::Return) {
                incoming[i + 1].push(i);
            }
            if let Some(target) = &step.target {
                match self.labels.get(target) {
                    Some(&dest) => incoming[dest].push(i),
                    None => live[i] = BOTH,
                }
            }
            if step.reads != 0 || live[i] != 0 {
                work.push((i, step.reads | live[i]));
            }
        }
        while let Some((i, bits)) = work.pop() {
            work.extend(incoming[i].iter().filter_map(|&pred| {
                let added = bits & !live[pred];
                live[pred] |= bits;
                let propagate = added & !self.steps[pred].writes;
                (propagate != 0).then_some((pred, propagate))
            }));
        }
        // pop() in expansion order. A value overwritten by this operation
        // is already protected by the separate operand-overlap check.
        self.steps
            .iter()
            .zip(live)
            .rev()
            .filter_map(|(step, mask)| step.needs_scratch.then_some(mask))
            .collect()
    }
}

impl Lowerer<'_> {
    pub(super) fn scratches(&self) -> [Option<&str>; 2] {
        [
            self.regs.scratch_int(&self.family),
            self.regs.scratch_int2(&self.family),
        ]
    }

    // Match the same binding order as operand_text. A partial write does
    // not kill the previous full value, but any overlapping read needs it.
    pub(super) fn scratch_mask(
        &self,
        op: &BadOperand,
        env: &HashMap<String, Bound>,
        write: bool,
    ) -> u8 {
        let BadOperand::Name(name) = op else { return 0 };
        let bound = match env.get(name).or_else(|| self.param_env.get(name)) {
            Some(Bound::Imm(_)) => return 0,
            Some(Bound::Token(token)) => token,
            None => name,
        };
        let name = self.aliases.get(bound).unwrap_or(bound);
        let alias = (!self.regs.exists(name, &self.family))
            .then(|| self.regs.resolve_alias(name, &self.family))
            .flatten();
        if write && alias.as_ref().is_some_and(|(_, width)| width.is_some()) {
            return 0;
        }
        let canonical = alias.as_ref().map_or(name, |(reg, _)| reg);
        match self.scratches() {
            [Some(a), _] if a == canonical => 1,
            [_, Some(b)] if b == canonical => 2,
            _ => 0,
        }
    }

    pub(super) fn record_step(
        &mut self,
        instr: &BadInstr,
        env: &HashMap<String, Bound>,
        needs_scratch: bool,
    ) -> Result<(), String> {
        let Some(roles) = self.isa.roles(&instr.mnemonic) else {
            return Err(format!(
                "missing register effects for {} at line {}",
                instr.mnemonic, instr.span.line
            ));
        };
        let mask = |indices: &[usize], write| {
            indices
                .iter()
                .filter_map(|&i| instr.operands.get(i))
                .fold(0, |bits, op| bits | self.scratch_mask(op, env, write))
        };
        let target = if matches!(roles.flow, Flow::Branch | Flow::Jump | Flow::Call) {
            let last = Ref {
                n: instr.operands.len(),
                width: None,
                bare: false,
                named: false,
            };
            Some(self.operand_text(instr, last, env, true)?)
        } else {
            None
        };
        let step = Step {
            reads: if roles.flow == Flow::Opaque {
                BOTH
            } else {
                mask(&roles.uses, false)
            },
            writes: mask(&roles.defs, true),
            flow: roles.flow,
            target,
            needs_scratch,
        };
        if let Some(graph) = &mut self.graph {
            graph.steps.push(step);
        }
        Ok(())
    }
}
