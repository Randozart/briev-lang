//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Differential oracle: the original element-wise ordered-set transfer rules.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
struct TreeFacts {
    points: Vec<BTreeSet<Node>>,
    memory: Vec<BTreeSet<Node>>,
    named: BTreeMap<(Node, String), BTreeSet<Node>>,
}

impl TreeFacts {
    fn capture(graph: &Graph) -> Self {
        Self {
            points: graph
                .points
                .iter()
                .map(|set| set.iter().collect())
                .collect(),
            memory: graph
                .memory
                .iter()
                .map(|slot| slot.raw.iter().collect())
                .collect(),
            named: graph
                .memory
                .iter()
                .enumerate()
                .flat_map(|(root, slot)| {
                    slot.fields
                        .iter()
                        .map(move |(field, set)| ((root, field.clone()), set.iter().collect()))
                })
                .collect(),
        }
    }

    fn read(&self, base: Node, field: Option<&str>) -> BTreeSet<Node> {
        let mut result = BTreeSet::new();
        for root in &self.points[base] {
            result.extend(&self.memory[*root]);
            result.extend(self.named_values(*root, field));
        }
        result
    }

    fn named_values(&self, root: Node, field: Option<&str>) -> BTreeSet<Node> {
        self.named
            .iter()
            .filter(|((owner, name), _)| *owner == root && field.is_none_or(|field| field == name))
            .flat_map(|(_, values)| values.iter().copied())
            .collect()
    }

    fn store(&mut self, base: Node, field: Option<&str>, values: BTreeSet<Node>) {
        for root in &self.points[base] {
            let target = match field {
                Some(field) => self.named.entry((*root, field.into())).or_default(),
                None => &mut self.memory[*root],
            };
            target.extend(&values);
        }
    }

    fn apply(&mut self, constraint: &Constraint) {
        match constraint {
            Constraint::Copy(source, target) | Constraint::InteriorAddress(source, target) => {
                let values = self.points[*source].clone();
                self.points[*target].extend(values);
            }
            Constraint::Bitwise(_, left, right, target) => {
                let values = self.points[*left]
                    .union(&self.points[*right])
                    .copied()
                    .collect::<Vec<_>>();
                self.points[*target].extend(values);
            }
            Constraint::Load(base, target) => {
                let values = self.read(*base, None);
                self.points[*target].extend(values);
            }
            Constraint::FieldLoad(base, field, target) => {
                let values = self.read(*base, Some(field));
                self.points[*target].extend(values);
            }
            Constraint::Store(base, value) => self.store(*base, None, self.points[*value].clone()),
            Constraint::FieldStore(base, field, value) => {
                self.store(*base, Some(field), self.points[*value].clone())
            }
            Constraint::CopyMemory(source, target) => {
                self.store(*target, None, self.read(*source, None))
            }
            Constraint::EscapeContents(_)
            | Constraint::Syscall(..)
            | Constraint::BorrowingSyscall { .. } => {}
        }
    }

    fn solve(&mut self, constraints: &[Constraint]) {
        loop {
            let before = self.clone();
            self.propagate(constraints);
            if *self == before {
                return;
            }
        }
    }

    fn propagate(&mut self, constraints: &[Constraint]) {
        for constraint in constraints {
            self.apply(constraint);
        }
    }
}

#[test]
fn cyclic_memory_constraints_match_elementwise_fixed_point() {
    for seed in 0..24 {
        let mut graph = cyclic_graph(seed);
        let mut reference = TreeFacts::capture(&graph);
        reference.solve(&graph.constraints);
        graph.solve();
        assert_eq!(TreeFacts::capture(&graph), reference, "seed {seed}");
        for (root, slot) in graph.memory.iter().enumerate() {
            let mut expected = reference.memory[root].clone();
            expected.extend(reference.named_values(root, None));
            assert!(
                slot.contents().iter().eq(expected),
                "seed {seed}, root {root}"
            );
        }
        let fixed = TreeFacts::capture(&graph);
        let constraints = graph.constraints.clone();
        let mut fresh = vec![None; constraints.len()];
        assert!(!graph.propagate_once(&constraints, &mut fresh, &mut 0));
        assert_eq!(TreeFacts::capture(&graph), fixed);
    }
}

// A memory copy needs old contents for a newly discovered destination, and
// later writes through either alias must reach readers on a subsequent sweep.
#[test]
fn memory_copy_tracks_late_aliases_and_field_writes() {
    for late_write in [false, true] {
        let mut graph = Graph::default();
        let source = graph.root();
        let target = graph.root();
        let extra_target = graph.root();
        let old_value = graph.root();
        graph.memory.store_field(
            (&graph.points[source], "existing"),
            &graph.points[old_value],
            0,
            |_| {},
        );
        let value = graph.root();
        let result = graph.root();
        graph.constraints = vec![
            Constraint::Load(extra_target, result),
            Constraint::CopyMemory(source, target),
            Constraint::Copy(extra_target, target),
        ];
        if late_write {
            graph
                .constraints
                .push(Constraint::FieldStore(source, "payload".into(), value));
        }
        let mut reference = TreeFacts::capture(&graph);
        reference.solve(&graph.constraints);
        graph.solve();
        assert_eq!(TreeFacts::capture(&graph), reference);
        assert!(graph.points[result].contains(&old_value));
        assert_eq!(graph.points[result].contains(&value), late_write);
    }
}

fn cyclic_graph(mut seed: usize) -> Graph {
    let mut graph = Graph::default();
    for _ in 0..130 {
        graph.root();
    }
    for index in 0..260 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let first = seed % 130;
        let second = (seed / 131) % 130;
        let third = (seed / 17033) % 130;
        let field = format!("field{}", index % 3);
        graph.constraints.push(match index % 8 {
            0 => Constraint::Copy(first, second),
            1 => Constraint::Store(first, second),
            2 => Constraint::Load(first, second),
            3 => Constraint::FieldStore(first, field, second),
            4 => Constraint::FieldLoad(first, field, second),
            5 => Constraint::CopyMemory(first, second),
            6 => Constraint::Bitwise(crate::ast::BinaryOpKind::BitOr, first, second, third),
            _ => Constraint::Copy(second, first),
        });
    }
    graph
}

#[test]
fn copy_edges_merge_late_facts_in_both_directions_without_consuming_the_source() {
    let mut graph = Graph::default();
    let a = graph.root();
    let b = graph.root();
    graph.constants[a].insert(7);
    graph.constants[b].insert(11);
    graph.inexact_constants.insert(a);
    assert!(!graph.apply(&Constraint::Copy(a, a), None, 1));
    assert!(graph.apply(&Constraint::Copy(a, b), None, 1));
    assert_eq!(graph.points[a].iter().collect::<Vec<_>>(), [a]);
    assert_eq!(graph.constants[a], BTreeSet::from([7]));
    assert_eq!(graph.points[b].iter().collect::<Vec<_>>(), [a, b]);
    assert_eq!(graph.constants[b], BTreeSet::from([7, 11]));
    assert!(graph.inexact_constants.contains(&b));
    assert!(!graph.apply(&Constraint::Copy(a, b), None, 1));
    assert!(graph.apply(&Constraint::Copy(b, a), None, 1));
    assert_eq!(graph.points[a], graph.points[b]);
    graph.constants[b].insert(13);
    assert!(graph.apply(&Constraint::Copy(b, a), None, 1));
    assert_eq!(graph.constants[a], BTreeSet::from([7, 11, 13]));
    assert!(!graph.apply(&Constraint::Copy(b, a), None, 1));
}

#[test]
fn shared_wide_reads_match_elementwise_after_late_field_and_raw_stores() {
    let mut graph = Graph::default();
    let roots = graph.node();
    let payload = graph.node();
    let first = graph.root();
    let second = graph.root();
    let result = graph.node();
    let copy = graph.root();
    let late = graph.root();
    while graph.points.len() < 256 {
        graph.node();
    }
    let high = graph.root();
    graph.points[roots].insert(first);
    graph.points[roots].insert(second);
    graph.points[payload].insert(first);
    graph.points[payload].insert(high);
    use Constraint::*;
    graph.constraints = vec![
        Store(roots, payload),
        CopyMemory(roots, copy),
        Load(copy, result),
        FieldStore(second, "x".into(), late),
        Store(first, copy),
    ];
    let mut reference = TreeFacts::capture(&graph);
    reference.solve(&graph.constraints);
    graph.solve();
    assert_eq!(TreeFacts::capture(&graph), reference);
    assert!(graph.points[result].contains(&late));
    assert!(graph.points[result].contains(&high));
}
