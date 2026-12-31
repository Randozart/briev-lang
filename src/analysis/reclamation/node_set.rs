//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2026-11-09: exact, sparse word sets for dense analysis node identifiers.
//! Repeated points-to unions must not insert each individual fact into a tree.
//! Ordered page keys retain deterministic traversal without allocating space for
//! absent high identifiers. Replace only with an equally exact set abstraction.

// Four consecutive words share an index. A sparse high identifier costs one
// page, while unions of dense alias sets scan adjacent words in memory.
const PAGE_WORDS: usize = 4;
const PAGE_BITS: usize = 64 * PAGE_WORDS;
type Page = [u64; PAGE_WORDS];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NodeSet {
    pages: Vec<(usize, Page)>,
    len: usize,
}

impl NodeSet {
    pub(super) fn page_count(&self) -> usize {
        self.pages.len()
    }

    pub(super) fn wide_enough(&self, nodes: usize) -> bool {
        self.len >= 2 && self.len >= nodes.div_ceil(PAGE_BITS)
    }

    /// 2026-12-31: wide alias reads repeatedly union overlapping pages.
    /// Accumulate once per read and count the final bits once. Keep scratch
    /// bounded by both graph size and fan-in. Return to sparse union if a
    /// payload lies outside the graph estimate or the read is narrow.
    pub(super) fn read_union<'a>(
        &self,
        nodes: usize,
        inputs: impl Iterator<Item = &'a Self>,
    ) -> Option<Self> {
        let count = nodes.div_ceil(PAGE_BITS);
        if !self.wide_enough(nodes) {
            return None;
        }
        let mut pages = vec![[0; PAGE_WORDS]; count];
        let mut visited = 0;
        for input in inputs {
            input.accumulate(&mut pages)?;
            visited += input.pages.len();
        }
        crate::compiler_work::record(|work| work.read_pages += visited as u64);
        let mut result = Self::new();
        for (index, page) in pages.into_iter().enumerate() {
            if page != [0; PAGE_WORDS] {
                result.len += page
                    .iter()
                    .map(|word| word.count_ones() as usize)
                    .sum::<usize>();
                result.pages.push((index, page));
            }
        }
        Some(result)
    }

    fn accumulate(&self, pages: &mut [Page]) -> Option<()> {
        for (index, source) in &self.pages {
            let page = pages.get_mut(*index)?;
            *page = std::array::from_fn(|i| page[i] | source[i]);
        }
        Some(())
    }

    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn clear(&mut self) {
        self.pages.clear();
        self.len = 0;
    }

    // Both inputs to a union are ordered. After a match the next source page
    // often occupies the next slot, avoiding another search in dense regions.
    fn page_slot(&mut self, index: usize, start: usize) -> usize {
        if self.pages.get(start).is_some_and(|entry| entry.0 == index) {
            return start;
        }
        match self.pages[start..].binary_search_by_key(&index, |entry| entry.0) {
            Ok(offset) => start + offset,
            Err(offset) => {
                self.pages.insert(start + offset, (index, [0; PAGE_WORDS]));
                start + offset
            }
        }
    }

    pub(crate) fn insert(&mut self, node: usize) -> bool {
        let slot = self.page_slot(node / PAGE_BITS, 0);
        let page = &mut self.pages[slot].1;
        let added = merge_word(&mut page[node % PAGE_BITS / 64], 1 << (node % 64));
        self.len += added;
        added != 0
    }

    pub(crate) fn union_with(&mut self, other: &Self) -> bool {
        let changed = self.merge_pages(other);
        crate::compiler_work::record(|work| {
            work.unions.observe(other.pages.len(), changed);
        });
        changed
    }

    fn merge_pages(&mut self, other: &Self) -> bool {
        if self.len == 0 {
            self.clone_from(other);
            return self.len != 0;
        }
        let mut added = 0;
        let mut cursor = 0;
        for (index, source) in &other.pages {
            let slot = self.page_slot(*index, cursor);
            cursor = slot + 1;
            let page = &mut self.pages[slot].1;
            // Alias sets frequently share whole pages. Matching pages add no
            // facts and need no per-word population counts.
            if page == source {
                continue;
            }
            for (target, bits) in page.iter_mut().zip(source) {
                added += merge_word(target, *bits);
            }
        }
        self.len += added;
        added != 0
    }

    pub(crate) fn subtract(&mut self, excluded: &Self) {
        if excluded.pages.is_empty() {
            return;
        }
        let mut removed = 0;
        self.pages.retain_mut(|(index, page)| {
            let Ok(slot) = excluded.pages.binary_search_by_key(index, |entry| entry.0) else {
                return true;
            };
            for (word, mask) in page.iter_mut().zip(excluded.pages[slot].1) {
                removed += (*word & mask).count_ones() as usize;
                *word &= !mask;
            }
            page.iter().any(|bits| *bits != 0)
        });
        self.len -= removed;
    }

    pub(crate) fn extend_pending(&mut self, other: &Self, pending: &mut Vec<usize>) {
        let mut added = 0;
        let mut cursor = 0;
        for (index, source) in &other.pages {
            let slot = self.page_slot(*index, cursor);
            cursor = slot + 1;
            let page = &mut self.pages[slot].1;
            for (offset, (word, bits)) in page.iter_mut().zip(source).enumerate() {
                let fresh = bits & !*word;
                added += merge_word(word, *bits);
                pending.extend(WordNodes {
                    base: index * PAGE_BITS + offset * 64,
                    bits: fresh,
                });
            }
        }
        self.len += added;
        crate::compiler_work::record(|work| {
            work.pending.observe(other.pages.len(), added != 0);
            work.enqueued += added as u64;
        });
    }

    /// Nonempty words in node-ID order, for waking groups of constraints.
    pub(crate) fn words(&self) -> impl Iterator<Item = (usize, u64)> + '_ {
        self.pages.iter().flat_map(|(page, words)| {
            words
                .iter()
                .enumerate()
                .filter(|(_, bits)| **bits != 0)
                .map(move |(offset, bits)| (page * PAGE_WORDS + offset, *bits))
        })
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.pages.iter().flat_map(|(index, page)| {
            page.iter()
                .enumerate()
                .flat_map(move |(offset, bits)| WordNodes {
                    base: index * PAGE_BITS + offset * 64,
                    bits: *bits,
                })
        })
    }

    pub(crate) fn contains(&self, node: &usize) -> bool {
        self.pages
            .binary_search_by_key(&(node / PAGE_BITS), |entry| entry.0)
            .is_ok_and(|slot| self.pages[slot].1[node % PAGE_BITS / 64] & (1 << (node % 64)) != 0)
    }
}

pub(crate) fn merge_word(target: &mut u64, source: u64) -> usize {
    let added = (source & !*target).count_ones() as usize;
    *target |= source;
    added
}

pub(crate) struct WordNodes {
    pub(crate) base: usize,
    pub(crate) bits: u64,
}

impl Iterator for WordNodes {
    type Item = usize;

    fn next(&mut self) -> Option<Self::Item> {
        if self.bits == 0 {
            return None;
        }
        let node = self.base + self.bits.trailing_zeros() as usize;
        self.bits &= self.bits - 1;
        Some(node)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn sparse_unions_match_ordered_sets_including_word_boundaries() {
        let universe = [0, 1, 63, 64, 65, 127, 128, usize::MAX];
        for mask in 0u16..256 {
            check_union(&universe, mask);
        }
    }

    fn check_union(universe: &[usize], mask: u16) {
        let mut first = NodeSet::new();
        let mut second = NodeSet::new();
        let mut expected = BTreeSet::new();
        for (index, &node) in universe.iter().enumerate() {
            let target = if mask & (1 << index) != 0 {
                &mut first
            } else {
                &mut second
            };
            assert!(target.insert(node));
            assert!(!target.insert(node));
            expected.insert(node);
        }
        assert_eq!(first.union_with(&second), second.len() != 0);
        assert!(!first.union_with(&second));
        assert_eq!(first.len(), expected.len());
        assert_eq!(
            first.iter().collect::<Vec<_>>(),
            expected.into_iter().collect::<Vec<_>>()
        );
        first.clear();
        assert_eq!(first.len(), 0);
        assert_eq!(first.iter().next(), None);
    }

    #[test]
    fn pending_contains_only_new_nodes_across_page_boundaries() {
        let mut seen = NodeSet::new();
        let mut incoming = NodeSet::new();
        for node in [0, 63, 255, 512, usize::MAX] {
            seen.insert(node);
        }
        for node in [0, 64, 255, 256, 511, 512, usize::MAX - 1] {
            incoming.insert(node);
        }
        let mut pending = vec![42];
        seen.extend_pending(&incoming, &mut pending);
        assert_eq!(pending, [42, 64, 256, 511, usize::MAX - 1]);
        seen.extend_pending(&incoming, &mut pending);
        assert_eq!(pending.len(), 5);
        assert_eq!(seen.len(), 9);
        assert_eq!(seen.iter().count(), seen.len());
    }

    #[test]
    fn subtraction_removes_partial_and_complete_pages() {
        let mut nodes = NodeSet::new();
        let mut excluded = NodeSet::new();
        for n in [0, 5, 65, 256, 511, 512, usize::MAX] {
            nodes.insert(n);
        }
        for n in [5, 64, 256, 511, usize::MAX] {
            excluded.insert(n);
        }
        nodes.subtract(&excluded);
        assert!(nodes.iter().eq([0, 65, 512]));
        assert_eq!(nodes.len(), 3);
        assert!(nodes.insert(256));
    }

    #[test]
    fn overlapping_words_preserve_membership_and_exact_change_flag() {
        let mut first = NodeSet::new();
        let mut second = NodeSet::new();
        for node in 0..130 {
            first.insert(node);
        }
        for node in 60..190 {
            second.insert(node);
        }
        assert!(first.union_with(&second));
        assert_eq!(first.len(), 190);
        assert!(first.iter().eq(0..190));
        assert!(!first.contains(&190));
        let snapshot = first.clone();
        assert!(!first.union_with(&snapshot));
    }
}

#[cfg(all(feature = "kani", feature = "kani_full"))]
mod proofs {
    use super::*;

    #[kani::proof]
    fn word_union_preserves_all_facts_and_reports_exact_growth() {
        let before: u64 = kani::any();
        let source: u64 = kani::any();
        let mut after = before;
        let added = merge_word(&mut after, source);
        assert_eq!(after & before, before);
        assert_eq!(after & source, source);
        assert_eq!(after, before | source);
        assert_eq!(added, (after.count_ones() - before.count_ones()) as usize);
        assert_eq!(added == 0, after == before);
    }

    #[kani::proof]
    #[kani::unwind(3)]
    fn sparse_iteration_preserves_node_ids_and_order() {
        let node: usize = kani::any();
        let offset: u8 = kani::any();
        kani::assume(offset < 64);
        let base = (node / 64) * 64;
        let source = (1u64 << (node % 64)) | (1u64 << offset);
        let mut actual = 0u64;
        let mut previous = None;
        for found in (WordNodes { base, bits: source }) {
            assert_eq!(found / 64, node / 64);
            if let Some(last) = previous {
                assert!(found > last);
            }
            previous = Some(found);
            actual |= 1u64 << (found % 64);
        }
        assert_eq!(source, actual);
    }
}
