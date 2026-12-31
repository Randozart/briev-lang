//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2026-12-27: count work for one emission or one ownership root. A saved
//! function context can rewind its parser, so the observer lives outside
//! that context. Never use these counts as inputs to a lowering decision.

use std::cell::Cell;

#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Work {
    pub calls: u64,
    pub parsed: u64,
    pub shrinks: u64,
    pub from_start: u64,
    pub definitions: u64,
    pub unions: MergeWork,
    pub read_pages: u64,
    pub pending: MergeWork,
    pub enqueued: u64,
}

/// 2026-12-27: an unchanged merge may still visit many pages. Count the
/// volume on each path before deciding whether propagation needs changing.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct MergeWork {
    calls: u64,
    empty: u64,
    changed: u64,
    pages: u64,
    unchanged_pages: u64,
}

impl MergeWork {
    pub fn observe(&mut self, pages: usize, changed: bool) {
        self.calls += 1;
        self.empty += u64::from(pages == 0);
        self.changed += u64::from(changed);
        self.pages += pages as u64;
        if !changed {
            self.unchanged_pages += pages as u64;
        }
    }

    fn add(&mut self, other: Self) {
        self.calls += other.calls;
        self.empty += other.empty;
        self.changed += other.changed;
        self.pages += other.pages;
        self.unchanged_pages += other.unchanged_pages;
    }
}

thread_local! {
    static CURRENT: Cell<Option<Work>> = const { Cell::new(None) };
}

pub(crate) fn record(update: impl FnOnce(&mut Work)) {
    CURRENT.with(|slot| {
        if let Some(mut work) = slot.get() {
            update(&mut work);
            slot.set(Some(work));
        }
    });
}

pub(crate) struct Scope(Option<Work>);

impl Scope {
    pub fn start() -> Self {
        Self(CURRENT.replace(Some(Work::default())))
    }

    pub fn counts(&self) -> Work {
        CURRENT.get().expect("active work measurement")
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        CURRENT.set(self.0);
    }
}

impl Work {
    pub fn add_owner(&mut self, other: Self) {
        self.unions.add(other.unions);
        self.read_pages += other.read_pages;
        self.pending.add(other.pending);
        self.enqueued += other.enqueued;
    }

    pub fn report_owners(&self) {
        let u = self.unions;
        let p = self.pending;
        eprintln!(
            "owner_work unions={} changed={} source_pages={} pending={} enqueued={} empty_unions={} unchanged_pages={} empty_pending={} pending_changed={} pending_pages={} pending_unchanged_pages={} bulk_read_pages={}",
            u.calls,
            u.changed,
            u.pages,
            p.calls,
            self.enqueued,
            u.empty,
            u.unchanged_pages,
            p.empty,
            p.changed,
            p.pages,
            p.unchanged_pages,
            self.read_pages
        );
    }

    pub fn report_widths(&self, output: usize) {
        eprintln!(
            "width_work calls={} parsed={} shrinks={} from_start={} definitions={} output={output}",
            self.calls, self.parsed, self.shrinks, self.from_start, self.definitions
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::reclamation::node_set::NodeSet;
    use crate::ir_verify::HarvestState;

    #[test]
    fn work_scope_counts_only_complete_lines_and_restores_parent() {
        let outer = Scope::start();
        let mut state = HarvestState::new();
        let line = "define i32 @f() {\n";
        state.harvest_new(line, |_, _| {});
        state.harvest_new(&format!("{line}%x = add"), |_, _| {});
        {
            let inner = Scope::start();
            let text = format!("{line}%x = add i32 1, 2\n");
            state.harvest_new(&text, |_, _| {});
            state.harvest_new(line, |_, _| {});
            let work = inner.counts();
            assert_eq!(work.parsed, text.len() as u64);
            assert_eq!((work.shrinks, work.definitions), (1, 1));
        }
        let work = outer.counts();
        assert_eq!(
            (work.calls, work.parsed, work.from_start),
            (2, line.len() as u64, 1)
        );
    }

    #[test]
    fn work_counts_distinguish_repeated_unions_and_fresh_nodes() {
        let scope = Scope::start();
        let mut target = NodeSet::new();
        let mut source = NodeSet::new();
        source.insert(1);
        source.insert(1024);
        target.union_with(&source);
        target.union_with(&source);
        source.insert(2);
        let mut pending = Vec::new();
        target.extend_pending(&source, &mut pending);
        target.extend_pending(&source, &mut pending);
        target.extend_pending(&NodeSet::new(), &mut pending);
        assert_eq!(pending, [2]);
        let mut total = Work::default();
        total.add_owner(scope.counts());
        assert_eq!(
            total.unions,
            MergeWork {
                calls: 2,
                empty: 0,
                changed: 1,
                pages: 4,
                unchanged_pages: 2,
            }
        );
        assert_eq!(
            total.pending,
            MergeWork {
                calls: 3,
                empty: 1,
                changed: 1,
                pages: 4,
                unchanged_pages: 2,
            }
        );
        assert_eq!(total.enqueued, 1);
    }
}
