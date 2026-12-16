// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
use super::graph::{Graph, Node};
use crate::analysis::reclamation::{Constraint, node_set::NodeSet};

/// A set-bit queue in original sweep order. Earlier subscribers run on the next
/// lap. This preserves the order of updates to the bounded bitwise lattice.
struct Ready {
    words: Vec<u64>,
    cursor: usize,
}

impl Ready {
    fn insert(&mut self, index: usize) {
        self.words[index / 64] |= 1 << (index % 64);
    }

    fn extend(&mut self, readers: &NodeSet) {
        for (index, bits) in readers.words() {
            self.words[index] |= bits;
        }
    }

    fn next_from(&self, cursor: usize) -> Option<usize> {
        let start = cursor / 64;
        let mut words = self.words.get(start..)?.iter().copied();
        let first = words.next()? & (u64::MAX << (cursor % 64));
        if first != 0 {
            return Some(start * 64 + first.trailing_zeros() as usize);
        }
        let (offset, word) = words.enumerate().find(|(_, word)| *word != 0)?;
        Some((start + 1 + offset) * 64 + word.trailing_zeros() as usize)
    }

    fn pop(&mut self) -> Option<usize> {
        let index = self.next_from(self.cursor).or_else(|| self.next_from(0))?;
        self.words[index / 64] &= !(1 << (index % 64));
        self.cursor = index + 1;
        Some(index)
    }
}

pub(super) struct Worklist {
    ready: Ready,
    consumers: Vec<Vec<usize>>,
    loads: Vec<NodeSet>,
    subscribed_roots: Vec<NodeSet>,
    readers: Vec<NodeSet>,
    new_roots: Vec<Node>,
}

impl Worklist {
    fn new(nodes: usize, constraints: &[Constraint]) -> Self {
        let mut queue = Self {
            ready: Ready {
                words: vec![0; constraints.len().div_ceil(64)],
                cursor: 0,
            },
            consumers: vec![Vec::new(); nodes],
            loads: vec![NodeSet::new(); nodes],
            subscribed_roots: vec![NodeSet::new(); nodes],
            readers: vec![NodeSet::new(); nodes],
            new_roots: Vec::new(),
        };
        for (id, constraint) in constraints.iter().enumerate() {
            use Constraint::*;
            match *constraint {
                Bitwise(_, a, b, out) => {
                    // Saturation also observes the result's existing cardinality.
                    for node in [a, b, out] {
                        queue.consumers[node].push(id);
                    }
                }
                Copy(a, _) | InteriorAddress(a, _) => queue.consumers[a].push(id),
                Store(a, b) | FieldStore(a, _, b) | CopyMemory(a, b) => {
                    queue.consumers[a].push(id);
                    queue.consumers[b].push(id);
                }
                Load(a, _) | FieldLoad(a, _, _) => queue.consumers[a].push(id),
                Syscall(..) | BorrowingSyscall { .. } | EscapeContents(_) => continue,
            }
            if let Load(base, _) | FieldLoad(base, _, _) | CopyMemory(base, _) = *constraint {
                queue.loads[base].insert(id);
            }
            queue.ready.insert(id);
        }
        queue
    }

    fn subscribe(&mut self, base: Node, points: &NodeSet) {
        let seen = &mut self.subscribed_roots[base];
        if seen.len() == points.len() {
            return;
        }
        seen.extend_pending(points, &mut self.new_roots);
        for root in self.new_roots.drain(..) {
            self.readers[root].union_with(&self.loads[base]);
        }
    }

    pub(super) fn solve(graph: &mut Graph, constraints: &[Constraint]) {
        let mut queue = Self::new(graph.points.len(), constraints);
        let mut previous = vec![None; constraints.len()];
        let mut epoch = 0;
        while let Some(id) = queue.ready.pop() {
            let rule = &constraints[id];
            let inputs = rule.inputs(
                &graph.points,
                &graph.constants,
                &graph.inexact_constants,
                epoch,
            );
            if inputs.is_some() && inputs == previous[id] {
                continue;
            }
            let after = match (previous[id], inputs) {
                (Some((a, b, stamp)), Some((x, y, _))) if a == x && b == y => Some(stamp),
                _ => None,
            };
            previous[id] = inputs;
            use Constraint::*;
            if let Load(base, _) | FieldLoad(base, _, _) | CopyMemory(base, _) = *rule {
                queue.subscribe(base, &graph.points[base]);
            }
            if !graph.apply(rule, after, epoch + 1, |root| {
                queue.ready.extend(&queue.readers[root])
            }) {
                continue;
            }
            match *rule {
                Copy(_, out) | Load(_, out) | FieldLoad(_, _, out) | Bitwise(_, _, _, out) => {
                    for &consumer in &queue.consumers[out] {
                        queue.ready.insert(consumer);
                    }
                }
                Store(..) | FieldStore(..) | CopyMemory(..) => epoch += 1,
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::BinaryOpKind;

    // Upstream main visits every rule in order and reads the full storage
    // contents on every pass. Timestamp writes here reveal ordering changes.
    fn sweep(graph: &mut Graph, rules: &[Constraint]) {
        let mut epoch = 0;
        loop {
            let mut changed = false;
            for rule in rules {
                if graph.apply(rule, None, epoch + 1, |_| {}) {
                    changed = true;
                    if matches!(
                        rule,
                        Constraint::Store(..)
                            | Constraint::FieldStore(..)
                            | Constraint::CopyMemory(..)
                    ) {
                        epoch += 1;
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }

    #[test]
    fn dirty_constraints_match_sweeps_on_cyclic_aliases_and_constants() {
        let mut seed = 41_u64;
        let mut draw = |limit: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((seed >> 32) as usize) % limit
        };
        for _ in 0..96 {
            let mut graph = Graph::default();
            for i in 0..14 {
                graph.root();
                graph.constants[i].extend(0..draw(18) as i64);
            }
            let mut rules = Vec::new();
            for _ in 0..75 {
                let (a, b, c) = (draw(14), draw(14), draw(14));
                use Constraint::*;
                rules.push(match draw(7) {
                    0 => Copy(a, b),
                    1 => Load(a, b),
                    2 => Store(a, b),
                    3 => CopyMemory(a, b),
                    4 => FieldLoad(a, "f".into(), b),
                    5 => FieldStore(a, "f".into(), b),
                    _ => Bitwise(BinaryOpKind::BitOr, a, b, c),
                });
            }
            let mut reference = graph.clone();
            sweep(&mut reference, &rules);
            Worklist::solve(&mut graph, &rules);
            assert_eq!(graph.points, reference.points);
            assert_eq!(graph.constants, reference.constants);
            assert_eq!(graph.inexact_constants, reference.inexact_constants);
            for (a, b) in graph.memory.iter().zip(&reference.memory) {
                assert_eq!(a, b);
            }
        }
    }
}
