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

// 2026-12-22: registration numbers every declaration, but one solve
// touches few memory bases. Allocate the exact sets only for subscribed
// nodes. Keep indices dense and stable while backing vectors grow.
struct Slots<T> {
    index: Vec<usize>,
    values: Vec<T>,
}

impl<T: Default> Slots<T> {
    fn new(nodes: usize) -> Self {
        Self {
            index: vec![usize::MAX; nodes],
            values: Vec::new(),
        }
    }

    fn entry(&mut self, node: Node) -> &mut T {
        let slot = &mut self.index[node];
        if *slot == usize::MAX {
            *slot = self.values.len();
            self.values.push(T::default());
        }
        &mut self.values[*slot]
    }

    fn get(&self, node: Node) -> Option<&T> {
        self.values.get(self.index[node])
    }
}

#[derive(Default)]
struct Subscription {
    loads: NodeSet,
    roots: NodeSet,
}

pub(super) struct Worklist {
    ready: Ready,
    consumers: Vec<Vec<usize>>,
    subscriptions: Slots<Subscription>,
    readers: Slots<NodeSet>,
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
            subscriptions: Slots::new(nodes),
            readers: Slots::new(nodes),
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
                queue.subscriptions.entry(base).loads.insert(id);
            }
            queue.ready.insert(id);
        }
        queue
    }

    fn subscribe(&mut self, base: Node, points: &NodeSet) {
        let Subscription { loads, roots: seen } = self.subscriptions.entry(base);
        if seen.len() == points.len() {
            return;
        }
        seen.extend_pending(points, &mut self.new_roots);
        for root in self.new_roots.drain(..) {
            self.readers.entry(root).union_with(loads);
        }
    }

    fn wake_readers(&mut self, root: Node) {
        if let Some(readers) = self.readers.get(root) {
            self.ready.extend(readers);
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
            if !graph.apply(rule, after, epoch + 1, |root| queue.wake_readers(root)) {
                continue;
            }
            match *rule {
                // 2026-12-27: an interior address may gain roots after its readers ran.
                // Keep wakeups exhaustive until transfer outputs drive scheduling.
                Copy(_, out)
                | InteriorAddress(_, out)
                | Load(_, out)
                | FieldLoad(_, _, out)
                | Bitwise(_, _, _, out) => {
                    for &consumer in &queue.consumers[out] {
                        queue.ready.insert(consumer);
                    }
                }
                Store(..) | FieldStore(..) | CopyMemory(..) => epoch += 1,
                Syscall(..) | BorrowingSyscall { .. } | EscapeContents(_) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::BinaryOpKind;

    #[test]
    fn wide_field_reader_wakes_after_one_shared_slot_changes() {
        let mut graph = Graph::default();
        let base = graph.node();
        let payload = graph.node();
        let first = graph.root();
        let second = graph.root();
        let result = graph.node();
        let late = graph.root();
        while graph.points.len() < 256 {
            graph.node();
        }
        let high = graph.root();
        graph.points[base].insert(first);
        graph.points[base].insert(second);
        graph.points[payload].insert(first);
        graph.points[payload].insert(high);
        use Constraint::*;
        graph.constraints = vec![
            FieldStore(base, "x".into(), payload),
            FieldLoad(base, "x".into(), result),
            FieldStore(second, "x".into(), late),
        ];
        graph.solve();
        assert!(graph.points[result].iter().eq([first, late, high]));
    }

    #[test]
    fn late_interior_alias_reaches_prior_readers_and_stores() {
        let mut graph = Graph::default();
        let root = graph.root();
        let payload = graph.root();
        let base = graph.node();
        let address = graph.node();
        let alias = graph.node();
        let read = graph.node();
        use Constraint::*;
        let rules = [
            Load(root, read),
            Store(alias, payload),
            Copy(address, alias),
            InteriorAddress(base, address),
            Copy(root, base),
        ];
        let mut reference = graph.clone();
        sweep(&mut reference, &rules);
        assert!(reference.points[read].contains(&payload));
        Worklist::solve(&mut graph, &rules);
        assert!(graph.points[alias].contains(&root));
        assert!(graph.points[read].contains(&payload));
        assert_eq!(graph.points, reference.points);
        assert_eq!(graph.inexact_constants, reference.inexact_constants);
        assert_eq!(&*graph.memory, &*reference.memory);
    }

    #[test]
    fn late_roots_wake_all_loads_without_materializing_unrelated_nodes() {
        let rules = [Constraint::Load(9999, 2), Constraint::Load(9999, 3)];
        let mut queue = Worklist::new(10000, &rules);
        assert_eq!(queue.subscriptions.values.len(), 1);
        assert_eq!(queue.ready.pop(), Some(0));
        assert_eq!(queue.ready.pop(), Some(1));
        let mut roots = NodeSet::new();
        for root in [1, 9000] {
            roots.insert(root);
            queue.subscribe(9999, &roots);
            queue.wake_readers(root);
            assert_eq!(queue.ready.pop(), Some(0));
            assert_eq!(queue.ready.pop(), Some(1));
            assert_eq!(queue.ready.pop(), None);
        }
        assert_eq!(queue.readers.values.len(), 2);
        assert!(queue.readers.get(2).is_none());
    }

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
    fn escape_contents_observes_late_aliases_after_convergence() {
        use Constraint::*;
        let mut graph = Graph::default();
        let container = graph.root();
        let alias = graph.node();
        let raw = graph.root();
        let field = graph.root();
        let unrelated = graph.root();
        graph.constraints.extend([
            EscapeContents(alias),
            Store(alias, raw),
            FieldStore(alias, "f".into(), field),
            Store(unrelated, unrelated),
            Copy(container, alias),
        ]);
        graph.solve();
        assert_eq!(graph.escaped, [raw, field].into());
    }

    #[test]
    fn dirty_constraints_match_sweeps_on_cyclic_aliases_and_constants() {
        let mut seed = 41_u64;
        let mut draw = |limit: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((seed >> 32) as usize) % limit
        };
        // Preserve the original 96 cases before exercising interior pointers.
        for case in 0..192 {
            let kinds = if case < 96 { 7 } else { 8 };
            let mut graph = Graph::default();
            for i in 0..14 {
                graph.root();
                graph.constants[i].extend(0..draw(18) as i64);
            }
            let mut rules = Vec::new();
            for _ in 0..75 {
                let (a, b, c) = (draw(14), draw(14), draw(14));
                use Constraint::*;
                rules.push(match draw(kinds) {
                    0 => Copy(a, b),
                    1 => Load(a, b),
                    2 => Store(a, b),
                    3 => CopyMemory(a, b),
                    4 => FieldLoad(a, "f".into(), b),
                    5 => FieldStore(a, "f".into(), b),
                    7 => InteriorAddress(a, b),
                    _ => Bitwise(BinaryOpKind::BitOr, a, b, c),
                });
            }
            let mut reference = graph.clone();
            sweep(&mut reference, &rules);
            Worklist::solve(&mut graph, &rules);
            assert_eq!(graph.points, reference.points);
            assert_eq!(graph.constants, reference.constants);
            assert_eq!(graph.inexact_constants, reference.inexact_constants);
            for (a, b) in graph.memory.iter().zip(reference.memory.iter()) {
                assert_eq!(a, b);
            }
        }
    }
}
