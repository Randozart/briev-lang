//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! G5.1 (2026-12-29): specialise only after profile validation. Reference
//! mode skips this pass. Keep every live raster producer and the original
//! binding layout, even when the sole reader is in a discarded arm.
use super::*;
use std::collections::BTreeMap;

fn compare<T: PartialOrd>(op: BinaryOpKind, a: T, b: T) -> Option<bool> {
    use BinaryOpKind::*;
    match op {
        Eq => Some(a == b),
        Neq => Some(a != b),
        Lt => Some(a < b),
        Le => Some(a <= b),
        Gt => Some(a > b),
        Ge => Some(a >= b),
        _ => None,
    }
}

impl Plan {
    fn predicate(&self, step: &Step, facts: &[Option<bool>]) -> Option<bool> {
        match (&step.kind, step.inputs.as_slice()) {
            (Kind::Bool(value), []) => Some(*value),
            (Kind::Choice { .. }, [test, yes, no]) => facts[if facts[*test]? { *yes } else { *no }],
            (Kind::Binary(op), [a, b]) => {
                match (&self.steps[*a].kind, &self.steps[*b].kind) {
                    // A device may flush subnormals. Never infer a comparison
                    // from host arithmetic or a value outside the normal range.
                    (Kind::Float(x), Kind::Float(y))
                        if [x, y].iter().all(|v| v.is_normal() || **v == 0.0) =>
                    {
                        compare(*op, *x, *y)
                    }
                    _ => compare(*op, facts[*a]?, facts[*b]?),
                }
            }
            _ => None,
        }
    }

    pub(super) fn specialise(
        &self,
        live: &mut BTreeSet<usize>,
        root: usize,
    ) -> BTreeMap<usize, bool> {
        let mut selected = BTreeMap::new();
        let mut facts = vec![None; self.steps.len()];
        for &id in live.iter() {
            let step = &self.steps[id];
            if step.value.shape == Shape::Bool {
                facts[id] = self.predicate(step, &facts);
            }
            if let (Kind::Choice { .. }, [test, _, _]) = (&step.kind, step.inputs.as_slice())
                && let Some(taken) = facts[*test]
            {
                selected.insert(id, taken);
            }
        }
        if selected.is_empty() {
            return selected;
        }
        self.prune(live, root, &selected);
        selected
    }

    fn prune(&self, live: &mut BTreeSet<usize>, root: usize, decisions: &BTreeMap<usize, bool>) {
        live.retain(|&id| matches!(self.steps[id].kind, Kind::Raster(_) | Kind::Input(_)));
        live.insert(root);
        for id in (0..self.steps.len()).rev() {
            if !live.contains(&id) {
                continue;
            }
            if let Some(&taken) = decisions.get(&id) {
                live.insert(self.steps[id].arm(taken));
            } else {
                live.extend(&self.steps[id].inputs);
            }
        }
    }
}
