//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2026-12-31: wide reads repeatedly encounter identical, independently
//! mutated slots. Share only exact set identities within a solve. Removing
//! this cache leaves contents_since as the complete reference operation.
use super::{
    Node, NodeSet, RootMemory, Slot, contents_since, seed_external, selected_roots, selected_slots,
    store_and_notify,
};
use std::collections::{BTreeMap, HashMap};

#[derive(Default)]
pub(crate) struct Memory {
    roots: Vec<RootMemory<NodeSet>>,
    // 2027-01-01: field facts only grow. Index nonempty slots once, never
    // absent pairs. Keep with the roots across clones and identity resets.
    // Remove this index if fields cease to be monotone.
    presence: BTreeMap<String, NodeSet>,
    cache: Option<Box<ReadCache>>,
}

impl Clone for Memory {
    fn clone(&self) -> Self {
        Self {
            roots: self.roots.clone(),
            presence: self.presence.clone(),
            cache: None,
        }
    }
}

// Read-only access for escape walks. All writes below invalidate the
// precise slot and its aggregate before notifying any subscribers.
impl std::ops::Deref for Memory {
    type Target = [RootMemory<NodeSet>];
    fn deref(&self) -> &Self::Target {
        &self.roots
    }
}

impl Memory {
    pub(crate) fn add_root(&mut self) {
        self.roots.push(Default::default());
    }
    pub(crate) fn clear_identities(&mut self) {
        self.cache = None;
    }
    pub(crate) fn seed(&mut self, root: Node) {
        seed_external(&mut self.roots, root);
        if let Some(cache) = &mut self.cache {
            cache.invalidate(root, None);
        }
    }

    pub(crate) fn store(
        &mut self,
        points: &NodeSet,
        values: &NodeSet,
        epoch: u64,
        mut notify: impl FnMut(Node),
    ) -> bool {
        store_and_notify(points, &mut self.roots, values, epoch, |root| {
            if let Some(cache) = &mut self.cache {
                cache.invalidate(root, None);
            }
            notify(root);
        })
    }

    pub(crate) fn store_field(
        &mut self,
        (points, name): (&NodeSet, &str),
        values: &NodeSet,
        epoch: u64,
        mut notify: impl FnMut(Node),
    ) -> bool {
        let mut changed = false;
        let mut present = self.presence.get_mut(name);
        let mut fresh = NodeSet::new();
        for root in points.iter() {
            let slot = &mut self.roots[root];
            if !slot.store_field(name, values) {
                continue;
            }
            slot.modified = epoch;
            present.as_deref_mut().unwrap_or(&mut fresh).insert(root);
            if let Some(cache) = &mut self.cache {
                cache.invalidate(root, Some(name));
            }
            notify(root);
            changed = true;
        }
        if fresh.len() != 0 {
            self.presence.insert(name.to_owned(), fresh);
        }
        changed
    }

    pub(crate) fn read(
        &mut self,
        points: &NodeSet,
        field: Option<&str>,
        after: Option<u64>,
    ) -> NodeSet {
        let roots = &self.roots;
        if !points.wide_enough(roots.len()) {
            return contents_since(points, roots, field, after);
        }
        let cache = self.cache.get_or_insert_with(Default::default);
        let ReadCache { pool, fields } = cache.as_mut();
        pool.begin(roots.len());
        let mut column = field.and_then(|name| fields.get_mut(name));
        let mut fresh = Column::default();
        let present = field.and_then(|name| self.presence.get(name));
        let mut selected_inputs = selected_slots(selected_roots(points, roots, after), field);
        let inputs = std::iter::from_fn(|| {
            for (root, slot) in selected_inputs.by_ref() {
                if matches!(slot, Slot::Field(_)) && !present.is_some_and(|set| set.contains(&root))
                {
                    debug_assert!(roots[root].slot(slot).is_none_or(|s| s.len() == 0));
                    continue;
                }
                let ids = column.as_deref_mut().unwrap_or(&mut fresh);
                if let Some(value) = pool.contribution(root, slot, &roots[root], ids) {
                    return Some(value);
                }
                if pool.bypass {
                    break;
                }
            }
            None
        });
        let result = points.read_union(roots.len(), inputs);
        if let Some(name) = field.filter(|_| !fresh.is_empty()) {
            fields.insert(name.to_owned(), fresh);
        }
        if pool.bypass {
            return contents_since(points, roots, field, after);
        }
        result.unwrap_or_else(|| contents_since(points, roots, field, after))
    }
}

#[derive(Default)]
struct ReadCache {
    pool: Identities,
    // 2027-01-01: each wide read requests at most one name. Resolve
    // it once and store only actual admissions. Never allocate a dense
    // root vector per field. No iteration order affects a union.
    fields: BTreeMap<String, Column>,
}

// An empty map entry may precede the first growing write. Only shared
// identities belong here. The presence index handles missing values.
type Column = HashMap<Node, usize>;

impl ReadCache {
    fn invalidate(&mut self, root: Node, field: Option<&str>) {
        self.pool.invalidate(root, field);
        let Some(name) = field else { return };
        let Some(column) = self.fields.get_mut(name) else {
            return;
        };
        let Some(id) = column.remove(&root) else {
            return;
        };
        self.pool.release(id);
        if column.is_empty() {
            self.fields.remove(name);
        }
    }
}

#[derive(Default)]
struct Slots {
    raw: Option<usize>,
    all: Option<usize>,
}

#[derive(Default)]
struct Representative {
    value: NodeSet,
    refs: usize,
    seen: usize,
}

#[derive(Default)]
struct Identities {
    slots: Vec<Slots>,
    buckets: HashMap<(usize, usize, Option<Node>), Vec<usize>>,
    reps: Vec<Representative>,
    free: Vec<usize>,
    pages: usize,
    serial: usize,
    bypass: bool,
}

impl Identities {
    fn begin(&mut self, nodes: usize) {
        self.bypass = false;
        self.slots.resize_with(nodes, Slots::default);
        self.serial = self.serial.wrapping_add(1);
        if self.serial == 0 {
            for rep in &mut self.reps {
                rep.seen = 0;
            }
            self.serial = 1;
        }
    }

    fn invalidate(&mut self, root: Node, field: Option<&str>) {
        let Some(slots) = self.slots.get_mut(root) else {
            return;
        };
        let changed = match field {
            Some(_) => None,
            None => slots.raw.take(),
        };
        let all = slots.all.take();
        for id in changed.into_iter().chain(all) {
            self.release(id);
        }
    }

    // 2027-01-01: avoid saturating a population bucket with distinct
    // sparse sets. Both ends of the lifetime use the same routing key.
    // Only the full comparison in intern licenses reuse.
    fn route(value: &NodeSet) -> (usize, usize, Option<Node>) {
        (value.len(), value.page_count(), value.iter().next())
    }

    fn release(&mut self, id: usize) {
        let rep = &mut self.reps[id];
        rep.refs -= 1;
        if rep.refs != 0 {
            return;
        }
        let key = Self::route(&rep.value);
        self.pages -= rep.value.page_count();
        let bucket = self
            .buckets
            .get_mut(&key)
            .expect("live representative has a bucket");
        bucket.retain(|&other| other != id);
        if bucket.is_empty() {
            self.buckets.remove(&key);
        }
        *rep = Representative::default();
        self.free.push(id);
    }

    // 2026-12-31: bound comparisons on equal-cardinality unequal sets and
    // retain at most one page per graph node in total. Refusal always
    // contributes the original input. No probabilistic equality or eviction.
    fn intern(&mut self, value: &NodeSet) -> Option<usize> {
        const MAX_PROBES: usize = 8;
        let key = Self::route(value);
        let bucket = self.buckets.get(&key).map_or(&[][..], Vec::as_slice);
        if let Some(&id) = bucket.iter().find(|&&id| self.reps[id].value == *value) {
            self.reps[id].refs += 1;
            return Some(id);
        }
        if bucket.len() >= MAX_PROBES || value.page_count() > self.slots.len() - self.pages {
            return None;
        }
        let id = self.free.pop().unwrap_or_else(|| {
            self.reps.push(Representative::default());
            self.reps.len() - 1
        });
        self.pages += value.page_count();
        self.reps[id] = Representative {
            value: value.clone(),
            refs: 1,
            seen: 0,
        };
        self.buckets.entry(key).or_default().push(id);
        Some(id)
    }

    // 2027-01-01: skip the original map lookup only after exact
    // equality, invalidation on every write and a visit in this read.
    // A sparse retry starts over without consulting the cache.
    fn contribution<'a>(
        &mut self,
        root: Node,
        slot: Slot<'_>,
        source: &'a RootMemory<NodeSet>,
        fields: &mut Column,
    ) -> Option<&'a NodeSet> {
        let slots = &self.slots[root];
        let cached = match slot {
            Slot::Raw => slots.raw,
            Slot::All => slots.all,
            Slot::Field(_) => fields.get(&root).copied(),
        };
        if let Some(id) = cached {
            debug_assert_eq!(
                Some(&self.reps[id].value),
                source.slot(slot),
                "stale ownership read identity"
            );
            return self.visit(id).then(|| source.slot(slot)).flatten();
        }
        let value = source.slot(slot)?;
        self.admit(root, slot, value, fields).then_some(value)
    }

    fn visit(&mut self, id: usize) -> bool {
        let rep = &mut self.reps[id];
        let first = rep.seen != self.serial;
        rep.seen = self.serial;
        first
    }

    fn admit(&mut self, root: Node, slot: Slot<'_>, value: &NodeSet, fields: &mut Column) -> bool {
        if self.bypass || value.page_count() < 2 {
            return true;
        }
        let Some(id) = self.intern(value) else {
            // 2026-12-31: repeated probes of a saturated bucket cost more
            // than dense OR on unique inputs. Retry admission next read.
            self.bypass = true;
            return false;
        };
        match slot {
            Slot::Raw => self.slots[root].raw = Some(id),
            Slot::All => self.slots[root].all = Some(id),
            Slot::Field(_) => {
                fields.insert(root, id);
            }
        }
        self.visit(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiler_work::Scope;

    fn nodes(ids: impl IntoIterator<Item = usize>) -> NodeSet {
        let mut set = NodeSet::new();
        for id in ids {
            set.insert(id);
        }
        set
    }

    fn memory(n: usize) -> Memory {
        let mut m = Memory::default();
        for _ in 0..n {
            m.add_root();
        }
        m
    }

    #[test]
    fn exact_reuse_survives_writes_and_notifies_only_changed_roots() {
        let mut m = memory(512);
        let roots = nodes([0, 1]);
        let payload = nodes([63, 256]);
        let mut notified = Vec::new();
        assert!(m.store(&roots, &payload, 1, |i| notified.push(i)));
        assert_eq!(m.read(&nodes([0]), None, None), payload);
        assert!(m.cache.is_none());
        let scope = Scope::start();
        assert_eq!(m.read(&roots, None, None), payload);
        assert_eq!(scope.counts().read_pages, 2);
        assert_eq!(m.read(&roots, Some("x"), None), payload);
        assert!(!m.store(&roots, &payload, 2, |i| notified.push(i)));
        assert_eq!(m.read(&roots, None, Some(1)), NodeSet::new());
        assert!(m.store_field((&roots, "x"), &nodes([7, 257]), 3, |i| notified.push(i)));
        assert_eq!(m.read(&roots, Some("x"), Some(1)), nodes([7, 63, 256, 257]));
        assert_eq!(m.read(&roots, None, None), nodes([7, 63, 256, 257]));
        assert!(!m.store_field((&roots, "x"), &nodes([7]), 4, |i| notified.push(i)));
        assert!(m.store_field((&nodes([1]), "x"), &nodes([9]), 5, |i| notified.push(i)));
        assert_eq!(m.read(&roots, Some("x"), None), nodes([7, 9, 63, 256, 257]));
        assert_eq!(m.read(&roots, Some("y"), None), payload);
        assert_eq!(notified, [0, 1, 0, 1, 1]);
        assert!(m.store(&nodes([1]), &nodes([10]), 6, |_| {}));
        assert_eq!(m.read(&roots, Some("y"), None), nodes([10, 63, 256]));
        assert_eq!(m.read(&roots, None, None), nodes([7, 9, 10, 63, 256, 257]));
    }

    #[test]
    fn changed_shared_slots_release_representatives_and_clones_start_cold() {
        let mut m = memory(512);
        let roots = nodes([0, 1]);
        m.store(&roots, &nodes([63, 256]), 1, |_| {});
        assert_eq!(m.read(&roots, None, None), nodes([63, 256]));
        let mut copy = m.clone();
        assert!(copy.cache.is_none());
        m.seed(1);
        assert_eq!(m.read(&roots, None, None), nodes([1, 63, 256]));
        assert_eq!(copy.read(&roots, None, None), nodes([63, 256]));
        for i in 2..100 {
            m.store(&roots, &nodes([i]), i as u64, |_| {});
            assert_eq!(
                m.read(&roots, None, None),
                contents_since(&roots, &m, None, None)
            );
        }
        let cache = &mut m.cache.as_mut().unwrap().pool;
        assert_eq!(cache.pages, 4);
        assert_eq!(cache.reps.len(), 2);
        cache.serial = usize::MAX;
        assert_eq!(
            m.read(&roots, None, None),
            contents_since(&roots, &m, None, None)
        );
        m.clear_identities();
        assert!(m.cache.is_none());
        assert_eq!(
            m.read(&roots, None, None),
            contents_since(&roots, &m, None, None)
        );
    }

    #[test]
    fn equal_size_collisions_and_sparse_retry_preserve_all_contributors() {
        let mut m = memory(512);
        let roots = nodes(0..256);
        // Same population, page count and first member force a real
        // collision even after strengthening the routing key.
        for i in 0..256 {
            m.store(&nodes([i]), &nodes([0, i + 256]), 1, |_| {});
        }
        let mut expected = nodes(256..512);
        expected.insert(0);
        for _ in 0..3 {
            assert_eq!(m.read(&roots, None, None), expected);
        }
        let cache = &m.cache.as_ref().unwrap().pool;
        assert!(cache.pages > 0 && cache.pages < 512);
        assert!(cache.bypass);
        m.store(&nodes([255]), &nodes([usize::MAX]), 2, |_| {});
        expected.insert(usize::MAX);
        assert_eq!(m.read(&roots, None, None), expected);
        assert_eq!(m.read(&roots, None, Some(1)), nodes([0, 511, usize::MAX]));
    }

    #[test]
    fn full_page_budget_declines_new_values_but_keeps_equal_slots() {
        let mut ids = Identities::default();
        let mut fields = Column::default();
        let value = nodes([0, 256]);
        let source = RootMemory {
            raw: nodes([1, 257]),
            all: value.clone(),
            ..Default::default()
        };
        ids.begin(2);
        assert!(
            ids.contribution(0, Slot::All, &source, &mut fields)
                .is_some()
        );
        assert!(
            ids.contribution(1, Slot::Raw, &source, &mut fields)
                .is_none()
        );
        assert!(ids.bypass);
        assert!(
            ids.contribution(1, Slot::All, &source, &mut fields)
                .is_some()
        );
        ids.begin(2);
        assert!(
            ids.contribution(0, Slot::All, &source, &mut fields)
                .is_some()
        );
        assert!(
            ids.contribution(1, Slot::All, &source, &mut fields)
                .is_none()
        );
        assert_eq!(ids.pages, 2);
        assert!(
            ids.contribution(1, Slot::Raw, &source, &mut fields)
                .is_none()
        );
        assert!(
            ids.bypass,
            "a prior duplicate cannot excuse repeated failed probes"
        );
        ids.invalidate(0, None);
        assert_eq!(ids.pages, 2);
        ids.invalidate(1, None);
        assert_eq!(ids.pages, 0);
        assert!(ids.buckets.is_empty());
    }

    #[test]
    fn field_identity_follows_insertion_across_reordering_and_reuse() {
        let mut m = memory(512);
        let roots = nodes([0, 1]);
        for (root, name) in [(0, "β"), (0, ""), (0, "a"), (1, "a"), (1, "β"), (1, "")] {
            let offset = name.len();
            let facts = nodes([offset, 256 + offset]);
            assert!(m.store_field((&nodes([root]), name), &facts, 1, |_| {}));
            assert_eq!(m.read(&roots, Some(name), None), facts);
        }
        let mut copy = m.clone();
        assert!(m.store_field((&nodes([1]), "β"), &nodes([511]), 2, |_| {}));
        assert_eq!(m.read(&roots, Some("β"), Some(1)), nodes([2, 258, 511]));
        assert_eq!(copy.read(&roots, Some("β"), None), nodes([2, 258]));
        for field in [Some("β"), Some("a"), Some(""), Some("absent"), None] {
            let expected = contents_since(&roots, &m, field, None);
            assert_eq!(m.read(&roots, field, None), expected);
        }
        m.clear_identities();
        assert_eq!(m.read(&roots, Some("β"), None), nodes([2, 258, 511]));
    }

    #[test]
    fn sparse_high_field_and_outlying_page_survive_retry() {
        let mut m = memory(512);
        let roots = nodes([0, 1]);
        for i in 0..1024 {
            m.store_field((&nodes([0]), &i.to_string()), &nodes([1]), 1, |_| {});
        }
        m.store_field((&nodes([0]), "last"), &nodes([63, 256]), 2, |_| {});
        m.store_field((&nodes([1]), "last"), &nodes([1, usize::MAX]), 3, |_| {});
        for _ in 0..2 {
            assert_eq!(
                m.read(&roots, Some("last"), None),
                nodes([1, 63, 256, usize::MAX])
            );
        }
        assert!(m.store_field((&roots, "last"), &nodes([510]), 4, |_| {}));
        assert_eq!(
            m.read(&roots, Some("last"), None),
            nodes([1, 63, 256, 510, usize::MAX])
        );
    }

    #[test]
    fn only_live_multi_page_fields_retain_columns() {
        let mut m = memory(512);
        let roots = nodes([0, 1]);
        m.store_field((&roots, "tiny"), &nodes([10]), 1, |_| {});
        assert_eq!(m.read(&roots, Some("absent"), None), NodeSet::new());
        assert_eq!(m.read(&roots, Some("tiny"), None), nodes([10]));
        assert!(m.cache.as_ref().unwrap().fields.is_empty());
        m.store_field((&roots, "shared"), &nodes([1, 256]), 2, |_| {});
        assert_eq!(m.read(&roots, Some("shared"), None), nodes([1, 256]));
        let cache = m.cache.as_ref().unwrap();
        assert_eq!(cache.fields.len(), 1);
        assert_eq!(cache.fields["shared"].len(), 2);
        m.store_field((&roots, "shared"), &nodes([511]), 3, |_| {});
        let cache = m.cache.as_ref().unwrap();
        assert!(cache.fields.is_empty());
        assert_eq!(cache.pool.pages, 0);
    }
    #[test]
    fn distinct_first_members_do_not_exhaust_one_bucket() {
        let mut m = memory(512);
        let roots = nodes(0..256);
        for i in 0..256 {
            m.store(&nodes([i]), &nodes([i, i + 256]), 1, |_| {});
        }
        for _ in 0..3 {
            assert_eq!(m.read(&roots, None, None), nodes(0..512));
        }
        let cache = &m.cache.as_ref().unwrap().pool;
        assert!(!cache.bypass);
        assert_eq!(cache.pages, 512);
        m.store(&nodes([255]), &nodes([usize::MAX]), 2, |_| {});
        let mut expected = nodes(0..512);
        expected.insert(usize::MAX);
        assert_eq!(m.read(&roots, None, None), expected);
        assert_eq!(m.read(&roots, None, Some(1)), nodes([255, 511, usize::MAX]));
    }

    #[test]
    fn field_presence_follows_facts_across_clone_and_reset() {
        let mut m = memory(1024);
        let roots = nodes(0..1024);
        let high = nodes([1023]);
        assert!(!m.store_field((&high, "x"), &NodeSet::new(), 1, |_| {}));
        assert!(m.presence.is_empty());
        assert!(m.store_field((&high, "x"), &nodes([7]), 2, |_| {}));
        assert_eq!(m.read(&roots, Some("x"), None), nodes([7]));
        let mut copy = m.clone();
        assert_eq!(copy.read(&roots, Some("x"), None), nodes([7]));
        assert!(copy.store_field((&nodes([1]), "x"), &nodes([8]), 3, |_| {}));
        copy.clear_identities();
        assert_eq!(copy.read(&roots, Some("x"), None), nodes([7, 8]));
        assert_eq!(copy.read(&roots, Some("x"), Some(2)), nodes([8]));
        assert_eq!(m.read(&roots, Some("x"), None), nodes([7]));
        for n in 0..64 {
            assert_eq!(
                m.read(&roots, Some(&format!("absent{n}")), None),
                NodeSet::new()
            );
        }
        assert_eq!(m.presence.len(), 1);
        assert_eq!(m.presence["x"].page_count(), 1);
    }

    #[test]
    fn missing_fields_are_bounded_and_invalidated_on_growth() {
        let mut m = memory(512);
        let roots = nodes(0..512);
        let shared = nodes([2, 258]);
        for name in ["x", "y"] {
            m.store_field((&nodes([0]), name), &shared, 1, |_| {});
            assert_eq!(m.read(&roots, Some(name), None), shared);
        }
        assert_eq!(m.presence.len(), 2);
        for name in ["x", "y"] {
            assert_eq!(m.presence[name], nodes([0]));
            assert_eq!(m.cache.as_ref().unwrap().fields[name].len(), 1);
        }
        let one = nodes([1]);
        assert!(!m.store_field((&one, "x"), &NodeSet::new(), 1, |_| {}));
        assert_eq!(m.read(&roots, Some("x"), None), shared);
        m.store(&one, &nodes([3]), 2, |_| {});
        assert_eq!(m.read(&roots, Some("x"), None), nodes([2, 3, 258]));
        assert!(m.store_field((&one, "x"), &nodes([4]), 3, |_| {}));
        assert_eq!(m.read(&roots, Some("x"), Some(2)), nodes([3, 4]));
        assert_eq!(m.read(&roots, Some("x"), None), nodes([2, 3, 4, 258]));
        for name in ["x", "y"] {
            m.store_field((&nodes([0]), name), &nodes([5]), 4, |_| {});
        }
        let cache = m.cache.as_ref().unwrap();
        assert_eq!(m.presence["x"], nodes([0, 1]));
        assert_eq!(m.presence["y"], nodes([0]));
        assert!(cache.fields.is_empty());
        assert_eq!(cache.pool.pages, 0);
    }
}
