//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Session-local reuse of advisory HIR types for freshly lowered revisions.

use super::{TypeFacts, TypingInputs};
use crate::ast::{TopLevel, Type};
use crate::hir::lower::StructuralProgram;
use crate::hir::program::{HirCallable, HirProgram};
use crate::hir::{cast_paths, walk};
use crate::type_universe::TypeUniverse;

/// A single previous revision tied to an immutable universe. Callers must
/// resolve imports and run the frontend for every revision. Start a new
/// session for a different target, configuration or universe.
pub struct TypingSession<'a> {
    universe: &'a TypeUniverse,
    previous: Option<TypingInputs<'a>>,
    entries: Vec<Entry>,
    reused: usize,
}

impl<'a> TypingSession<'a> {
    pub fn new(universe: &'a TypeUniverse) -> Self {
        Self {
            universe,
            previous: None,
            entries: Vec::new(),
            reused: 0,
        }
    }

    /// Number of callable annotations replayed by the last successful check.
    /// A failed check clears both the count and the previous revision.
    pub fn reused_callables(&self) -> usize {
        self.reused
    }

    /// Like [crate::hir::lower_checked_typed], always lower and verify the
    /// entire revision. Never reuse proof results or returned program objects.
    pub fn lower_checked_typed(&mut self, items: &[TopLevel]) -> Result<HirProgram, String> {
        let universe = self.universe;
        let previous = self.previous.take();
        let mut entries = std::mem::take(&mut self.entries);
        self.reused = 0;
        let mut next = None;
        let mut reused = 0;
        let checked =
            StructuralProgram::new(items).checked_with(universe, "session", |program, graph| {
                let inputs = TypingInputs::new(program, universe);
                let same_context = previous
                    .as_ref()
                    .is_some_and(|old| same_inputs(old, &inputs));
                entries.truncate(program.callables.len());
                for (index, callable) in program.callables.iter_mut().enumerate() {
                    reused +=
                        usize::from(update(&mut entries, index, callable, &inputs, same_context));
                }
                inputs.finish(program, graph);
                next = Some(inputs);
            })?;
        self.previous = next;
        self.entries = entries;
        self.reused = reused;
        Ok(checked)
    }
}

// 2026-12-30: compare shared outputs once per revision. Destructure
// exhaustively so adding a typing premise requires revisiting this key.
fn same_inputs(old: &TypingInputs<'_>, new: &TypingInputs<'_>) -> bool {
    let TypingInputs {
        returns,
        facts,
        base,
    } = old;
    let TypeFacts {
        universe,
        fields,
        methods,
        enums,
        cast_parameters,
    } = facts;
    std::ptr::eq(*universe, new.facts.universe)
        && *returns == new.returns
        && *base == new.base
        && *fields == new.facts.fields
        && *methods == new.facts.methods
        && *enums == new.facts.enums
        && *cast_parameters == new.facts.cast_parameters
}

struct Entry {
    raw: HirCallable,
    types: Vec<Option<Type>>,
}

fn update(
    entries: &mut Vec<Entry>,
    index: usize,
    callable: &mut HirCallable,
    inputs: &TypingInputs<'_>,
    same_context: bool,
) -> bool {
    if let Some(entry) = entries
        .get_mut(index)
        .filter(|entry| entry.raw == *callable)
    {
        // 2026-12-30: a shared input change invalidates every annotation,
        // but the equal raw key and its buffer still fit this callable.
        // Rebuild the entry instead if the raw key ever includes typing facts.
        if !same_context {
            capture(callable, inputs, &mut entry.types);
            return false;
        }
        // Equality may identify +0.0 and -0.0. Only transfer annotations
        // onto the live syntax. Cast paths are recomputed by finish.
        let mut types = entry.types.iter();
        visit_types(callable, |ty| {
            ty.clone_from(types.next().expect("same raw HIR traversal"))
        });
        assert!(types.next().is_none());
        return true;
    }
    let raw = callable.clone();
    let mut types = Vec::new();
    capture(callable, inputs, &mut types);
    let entry = Entry { raw, types };
    if let Some(slot) = entries.get_mut(index) {
        *slot = entry;
    } else {
        entries.push(entry);
    }
    false
}

fn capture(callable: &mut HirCallable, inputs: &TypingInputs<'_>, types: &mut Vec<Option<Type>>) {
    inputs.annotate(callable);
    types.clear();
    visit_types(callable, |ty| types.push(ty.clone()));
}

fn visit_types(callable: &mut HirCallable, mut visit: impl FnMut(&mut Option<Type>)) {
    let mut expression = |expr: &mut crate::hir::expr::HirExpr| visit(&mut expr.ty);
    if let Some(contract) = &mut callable.contract {
        cast_paths::walk_contract(contract, &mut expression);
    }
    walk::walk_body_mut(&mut callable.body.statements, &mut expression);
}
