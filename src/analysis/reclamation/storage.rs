//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Shared memory facts, independent of type/casting registries and OS entropy.
//! 2026-11-11: extracted for compositional ownership proofs after whole-Graph
//! construction exhausted CBMC in unrelated HashMap seed initialization.
//! Keep production and proof consumers on these same operations.
use super::{Node, NodeSet};
use std::collections::BTreeMap;

pub(crate) trait Facts: Clone {
    fn empty() -> Self;
    fn insert(&mut self, root: Node);
    fn union_with(&mut self, other: &Self) -> bool;
    fn iter(&self) -> impl Iterator<Item = Node>;
}

impl Facts for NodeSet {
    fn empty() -> Self {
        NodeSet::new()
    }
    fn insert(&mut self, root: Node) {
        NodeSet::insert(self, root);
    }
    fn union_with(&mut self, other: &Self) -> bool {
        NodeSet::union_with(self, other)
    }
    fn iter(&self) -> impl Iterator<Item = Node> {
        NodeSet::iter(self)
    }
}

/// Facts for one allocation. Raw loads see every field. Field loads see raw
/// stores and their particular field. All writes are monotone, so updating
/// the union at the same time as the precise slot keeps raw loads exact.
#[derive(Clone, Default)]
#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(crate) struct RootMemory<S> {
    pub(super) raw: S,
    pub(super) fields: BTreeMap<String, S>,
    all: S,
    pub(crate) modified: u64,
}

impl<S: Facts> RootMemory<S> {
    pub(crate) fn contents(&self) -> &S {
        &self.all
    }

    pub(crate) fn store_field(&mut self, field: &str, values: &S) -> bool {
        let slot = if let Some(slot) = self.fields.get_mut(field) {
            slot
        } else {
            self.fields.entry(field.to_owned()).or_insert_with(S::empty)
        };
        let changed = slot.union_with(values);
        if changed {
            self.all.union_with(values);
        }
        changed
    }
}

pub(crate) fn seed_external<S: Facts>(memory: &mut [RootMemory<S>], root: Node) {
    memory[root].raw.insert(root);
    memory[root].all.insert(root);
}

pub(crate) fn contents<S: Facts>(points: &S, memory: &[RootMemory<S>], field: Option<&str>) -> S {
    contents_since(points, memory, field, None)
}

// Earlier facts already reached the destination. A read may skip an older
// slot only while both its source and destination alias sets are unchanged.
pub(crate) fn contents_since<S: Facts>(
    points: &S,
    memory: &[RootMemory<S>],
    field: Option<&str>,
    after: Option<u64>,
) -> S {
    let mut refs = S::empty();
    for root in points.iter() {
        let slot = &memory[root];
        if after.is_some_and(|epoch| slot.modified <= epoch) {
            continue;
        }
        if let Some(field) = field {
            refs.union_with(&slot.raw);
            if let Some(values) = slot.fields.get(field) {
                refs.union_with(values);
            }
        } else {
            refs.union_with(slot.contents());
        }
    }
    refs
}

pub(crate) fn store_at<S: Facts>(
    points: &S,
    memory: &mut [RootMemory<S>],
    refs: &S,
    epoch: u64,
) -> bool {
    store_and_notify(points, memory, refs, epoch, |_| {})
}

pub(crate) fn store_and_notify<S: Facts>(
    points: &S,
    memory: &mut [RootMemory<S>],
    refs: &S,
    epoch: u64,
    mut notify: impl FnMut(Node),
) -> bool {
    let mut changed = false;
    for root in points.iter() {
        let slot = &mut memory[root];
        if slot.raw.union_with(refs) {
            slot.all.union_with(refs);
            slot.modified = epoch;
            notify(root);
            changed = true;
        }
    }
    changed
}

pub(crate) fn reachable(
    memory: &[RootMemory<NodeSet>],
    roots: impl IntoIterator<Item = Node>,
) -> std::collections::BTreeSet<Node> {
    let mut found = NodeSet::new();
    let mut pending = Vec::new();
    for root in roots {
        if found.insert(root) {
            pending.push(root);
        }
    }
    while let Some(root) = pending.pop() {
        found.extend_pending(memory[root].contents(), &mut pending);
    }
    found.iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn root_lookup_includes_all_its_fields_and_only_its_fields() {
        let mut memory = vec![RootMemory::<NodeSet>::default(); 5];
        for root in 0..memory.len() {
            seed_external(&mut memory, root);
        }
        for (root, field, target) in [(0, "x", 5), (2, "", 6), (2, "β", 7), (4, "", 8)] {
            let mut values = NodeSet::new();
            values.insert(target);
            memory[root].store_field(field, &values);
        }
        let expected = [vec![0, 5], vec![1], vec![2, 6, 7], vec![3], vec![4, 8]];
        for (root, expected) in expected.iter().enumerate() {
            let found: Vec<_> = memory[root].contents().iter().collect();
            assert_eq!(&found, expected);
        }
    }
}

#[cfg(all(feature = "kani", feature = "kani_full"))]
mod proofs {
    use super::super::node_set::{WordNodes, merge_word};
    use super::*;

    // Explicit bounded set model, not a substitute implementation of the
    // storage rules. Union and iteration use the production word primitives;
    // The paged NodeSet is tested against ordered sets.
    #[derive(Clone, Default)]
    struct WordFacts(u64);

    impl Facts for WordFacts {
        fn empty() -> Self {
            Self(0)
        }
        fn insert(&mut self, root: Node) {
            assert!(root < 64);
            merge_word(&mut self.0, 1u64 << root);
        }
        fn union_with(&mut self, other: &Self) -> bool {
            merge_word(&mut self.0, other.0) != 0
        }
        fn iter(&self) -> impl Iterator<Item = Node> {
            WordNodes {
                base: 0,
                bits: self.0,
            }
        }
    }

    #[kani::proof]
    #[kani::unwind(4)]
    fn subscribers_wake_exactly_for_changed_storage_roots() {
        let mut memory = [RootMemory::<WordFacts>::default(), RootMemory::default()];
        let old = [kani::any::<u64>(), kani::any::<u64>()];
        for (root, bits) in old.iter().enumerate() {
            store_at(&WordFacts(1 << root), &mut memory, &WordFacts(*bits), 1);
        }
        let targets = WordFacts(kani::any::<u64>() & 3);
        let value = WordFacts(kani::any());
        let mut woken = WordFacts(0);
        let changed = store_and_notify(&targets, &mut memory, &value, 2, |root| woken.insert(root));
        assert_eq!(changed, woken.0 != 0);
        for (root, before) in old.iter().enumerate() {
            let expected = targets.0 & (1 << root) != 0 && value.0 & !before != 0;
            assert_eq!(woken.0 & (1 << root) != 0, expected);
        }
    }

    #[kani::proof]
    #[kani::unwind(4)]
    fn unchanged_aliases_can_read_only_storage_modified_since_their_last_visit() {
        let address = WordFacts(1);
        let mut memory = [RootMemory::<WordFacts>::default()];
        let first = WordFacts(kani::any());
        let next = WordFacts(kani::any());
        store_at(&address, &mut memory, &first, 1);
        let mut accumulated = contents(&address, &memory, None);
        store_at(&address, &mut memory, &next, 2);
        let updates = contents_since(&address, &memory, None, Some(1));
        accumulated.union_with(&updates);
        assert_eq!(accumulated.0, first.0 | next.0);
    }

    #[kani::proof]
    #[kani::unwind(4)]
    fn unchanged_aliases_can_read_only_storage_modified_since_their_last_visit() {
        let address = WordFacts(1);
        let mut memory = [RootMemory::<WordFacts>::default()];
        let first = WordFacts(kani::any());
        let next = WordFacts(kani::any());
        store_at(&address, &mut memory, &first, 1);
        let mut accumulated = contents(&address, &memory, None);
        store_at(&address, &mut memory, &next, 2);
        let updates = contents_since(&address, &memory, None, Some(1));
        accumulated.union_with(&updates);
        assert_eq!(accumulated.0, first.0 | next.0);
    }

    #[kani::proof]
    // Two roots, one bitset word, and no named fields need only short loops.
    // Unwinding assertions remain enabled: an insufficient bound is a failure.
    #[kani::unwind(4)]
    fn external_storage_publication_remains_boundary_reachable() {
        let mut memory = [RootMemory::<WordFacts>::default(), RootMemory::default()];
        let mut incoming = WordFacts::empty();
        incoming.insert(0);
        seed_external(&mut memory, 0);
        let member = if kani::any::<bool>() {
            contents(&incoming, &memory, Some("x"))
        } else {
            contents(&incoming, &memory, None)
        };
        let address = contents(&member, &memory, None);
        let mut payload = WordFacts::empty();
        payload.insert(1);
        store_at(&address, &mut memory, &payload, 1);
        assert!(memory[0].contents().iter().any(|root| root == 1));
    }
}
