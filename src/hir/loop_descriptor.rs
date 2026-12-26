// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! PE-3 — canonical loop descriptor for backend loop lowering.
//!
//! The descriptor is built once from the final HIR's revision-bound
//! [`super::fact_layer::HirFactLayer`]. It carries the settled `LoopFact`
//! status and a parity copy of the frontend `LoopShape`; backend consumers
//! read this view, so the fact layer and the legacy shape cannot silently
//! disagree about whether a counted loop is eligible.

use super::expr::{HirExpr, HirExprKind, HirLiteral};
use super::fact_layer::{
    DefeatTerm, FactId, FactKey, FactRecord, FactStatus, HirFactLayer, LoopBound, LoopDirection,
    LoopFact,
};
use super::ids::{DefId, NodeId};
use super::ownership::HirValueKey;
use super::program::{HirCallable, HirCallableKind, HirProgram};
use super::stmt::{HirStmt, HirStmtKind};
use crate::analysis::loop_shape::{Bound, LoopShape};
use crate::analysis::transition_graph::ConvergeDirection;
use crate::ast::{BinaryOpKind, Type};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Settled status of one loop fact, plus whether the parity `LoopShape`
/// agreed with the fact it was built beside.
#[derive(Debug, Clone, PartialEq)]
pub enum LoopDescriptorStatus {
    Proven { fact: LoopFact, parity: bool },
    Defeated(BTreeSet<DefeatTerm>),
    Unknown,
}

/// Canonical consumer view of one loop. The `fact_id` is the revision-bound
/// identity from the HIR fact layer (never a source name); `shape` is retained
/// as the parity-gated lowering description until every consumer migrates.
#[derive(Debug, Clone, PartialEq)]
pub struct LoopDescriptor {
    pub callable: DefId,
    pub fact_id: Option<FactId>,
    pub status: LoopDescriptorStatus,
    pub shape: Option<LoopShape>,
    pub(crate) exact_unit_progress: Option<ExactUnitProgress>,
}

/// 2026-12-26: a straight-line firing executes one explicit unit update of
/// an ordinary signed counter. The IDs belong to the enclosing descriptor's
/// HIR revision. Guard stability, overflow, and storage exposure require
/// separate evidence before this may license a lowering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExactUnitProgress {
    pub callable: DefId,
    pub counter: NodeId,
    pub assignment: NodeId,
}

impl LoopDescriptor {
    /// An exact unit assignment witness accompanying the parity-gated loop.
    pub fn exact_unit_progress(&self) -> Option<ExactUnitProgress> {
        self.exact_unit_progress
    }

    /// Return the parity shape only when the revision-bound fact proved the
    /// loop AND the legacy shape agreed with every settled field.
    pub fn canonical_shape(&self) -> Option<&LoopShape> {
        match &self.status {
            LoopDescriptorStatus::Proven { parity: true, .. } => self.shape.as_ref(),
            _ => None,
        }
    }

    /// True when both producers exist but disagree; lowering must not choose
    /// either side silently.
    pub fn parity_mismatch(&self) -> bool {
        self.shape.is_some()
            && matches!(
                self.status,
                LoopDescriptorStatus::Proven { parity: false, .. }
            )
    }

    /// Stable census token for a proven fact; `None` when no fact record
    /// existed on this revision.
    pub fn fact_token(&self) -> Option<String> {
        self.fact_id.as_ref().map(ToString::to_string)
    }

    /// Machine-readable reason the conservative single-item path was kept.
    pub fn fallback_reason(&self) -> Option<String> {
        match &self.status {
            LoopDescriptorStatus::Proven { parity: true, .. } => None,
            LoopDescriptorStatus::Proven { parity: false, .. } if self.shape.is_none() => {
                Some("no-loop-shape".to_string())
            }
            LoopDescriptorStatus::Proven { parity: false, .. } => {
                Some("loop-shape-parity-mismatch".to_string())
            }
            LoopDescriptorStatus::Defeated(terms) => Some(
                terms
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
            ),
            LoopDescriptorStatus::Unknown => Some("unknown-fact".to_string()),
        }
    }
}

/// Build the canonical descriptor map from the final HIR and the existing
/// frontend loop shapes. One fact layer is built for the whole program.
pub fn build_loop_descriptors(
    program: &HirProgram,
    shapes: &HashMap<String, LoopShape>,
) -> HashMap<String, LoopDescriptor> {
    let layer = super::fact_layer::build_fact_layer(program, Default::default());
    build_loop_descriptors_from_layer(program, shapes, &layer)
}

/// Same view over an already-built fact layer. Keeps the revision and avoids
/// a second fact-layer build when the frontend already owns one.
pub fn build_loop_descriptors_from_layer(
    program: &HirProgram,
    shapes: &HashMap<String, LoopShape>,
    layer: &HirFactLayer,
) -> HashMap<String, LoopDescriptor> {
    let unique = unique_reactive_transactions(program);
    let mut out = HashMap::new();
    for (name, callable) in unique {
        let shape = shapes.get(name).cloned();
        let key = FactKey::Loop {
            callable: callable.id,
        };
        let descriptor = describe_loop(program, callable, shape, layer.loops.get(&key));
        out.insert(name.to_string(), descriptor);
    }
    out
}

fn unique_reactive_transactions(program: &HirProgram) -> BTreeMap<&str, &HirCallable> {
    let mut grouped: BTreeMap<&str, Vec<&HirCallable>> = BTreeMap::new();
    for callable in program.callables.iter().filter(|callable| {
        callable.owner.is_none()
            && !callable.is_isr
            && matches!(callable.kind, HirCallableKind::Transaction)
            && callable.is_reactive
    }) {
        grouped
            .entry(callable.name.as_str())
            .or_default()
            .push(callable);
    }
    grouped
        .into_iter()
        .filter_map(|(name, callables)| match callables.as_slice() {
            [callable] => Some((name, *callable)),
            _ => None,
        })
        .collect()
}

fn describe_loop(
    program: &HirProgram,
    callable: &HirCallable,
    shape: Option<LoopShape>,
    record: Option<&FactRecord<LoopFact>>,
) -> LoopDescriptor {
    let Some(record) = record else {
        return LoopDescriptor {
            callable: callable.id,
            fact_id: None,
            status: LoopDescriptorStatus::Unknown,
            shape,
            exact_unit_progress: None,
        };
    };
    let status = match &record.status {
        FactStatus::Proven(fact) => LoopDescriptorStatus::Proven {
            parity: shape
                .as_ref()
                .is_some_and(|shape| fact_matches_shape(program, fact, shape)),
            fact: fact.clone(),
        },
        FactStatus::Defeated(terms) => LoopDescriptorStatus::Defeated(terms.clone()),
        FactStatus::Unknown => LoopDescriptorStatus::Unknown,
    };
    let exact_unit_progress = match &status {
        LoopDescriptorStatus::Proven {
            fact, parity: true, ..
        } if fact.direction == LoopDirection::Increasing => {
            prove_exact_unit_progress(program, callable, fact)
        }
        _ => None,
    };
    LoopDescriptor {
        callable: callable.id,
        fact_id: Some(record.id.clone()),
        status,
        shape,
        exact_unit_progress,
    }
}

fn prove_exact_unit_progress(
    program: &HirProgram,
    callable: &HirCallable,
    fact: &LoopFact,
) -> Option<ExactUnitProgress> {
    let contract = callable.contract.as_ref()?;
    if !callable.params.is_empty() || contract.watchdog.is_some() {
        return None;
    }
    let HirValueKey::Global { declaration } = fact.counter.as_ref()? else {
        return None;
    };
    let counter = program
        .globals
        .iter()
        .find(|global| global.node == *declaration)?;
    let int = Type::int();
    if counter.ty.as_ref() != Some(&int)
        || counter.is_state_decl
        || !counter.modifiers.is_empty()
        || counter.names.as_slice() != [counter.name.as_str()]
        || program
            .globals
            .iter()
            .any(|global| global.node != *declaration && global.names.contains(&counter.name))
    {
        return None;
    }
    let body = &callable.body.statements[..];
    let (last, prefix) = body.split_last()?;
    let (assignment, prefix) = match &last.kind {
        HirStmtKind::Term(None)
            if matches!(
                contract.post.kind,
                HirExprKind::Literal(HirLiteral::Bool(true))
            ) =>
        {
            prefix.split_last()?
        }
        _ => (last, prefix),
    };
    if !prefix
        .iter()
        .all(|stmt| is_counter_independent_let(stmt, &counter.name, &int))
    {
        return None;
    }
    is_unit_assignment(assignment, &counter.name, &int).then_some(ExactUnitProgress {
        callable: callable.id,
        counter: *declaration,
        assignment: assignment.id,
    })
}

fn is_counter_independent_let(stmt: &HirStmt, counter: &str, int: &Type) -> bool {
    matches!(&stmt.kind,
        HirStmtKind::Let { name, names, ty, expr: Some(expr), modifiers }
        if name != counter
            && names.as_slice() == [name.as_str()]
            && modifiers.is_empty()
            && ty.as_ref().is_none_or(|ty| ty == int)
            && expr.ty.as_ref() == Some(int)
            && matches!(expr.kind, HirExprKind::Literal(HirLiteral::Int(_)))
    )
}

fn is_unit_assignment(stmt: &HirStmt, counter: &str, int: &Type) -> bool {
    let HirStmtKind::Assign(lhs, rhs) = &stmt.kind else {
        return false;
    };
    let is_counter = |expr: &HirExpr| {
        expr.ty.as_ref() == Some(int)
            && matches!(&expr.kind, HirExprKind::Identifier(name) if name == counter)
    };
    let is_one = |expr: &HirExpr| {
        expr.ty.as_ref() == Some(int)
            && matches!(expr.kind, HirExprKind::Literal(HirLiteral::Int(1)))
    };
    if !is_counter(lhs) || rhs.ty.as_ref() != Some(int) {
        return false;
    }
    matches!(&rhs.kind,
        HirExprKind::Binary { op: BinaryOpKind::Add, left, right }
        if (is_counter(left) && is_one(right)) || (is_one(left) && is_counter(right))
    )
}

/// Parity gate between the typed loop fact and the legacy shape.
pub(crate) fn fact_matches_shape(program: &HirProgram, fact: &LoopFact, shape: &LoopShape) -> bool {
    direction_matches(fact.direction.clone(), shape.direction)
        && fact.counter_only_writes == shape.counter_only_writes
        && fact.is_pure == shape.is_pure
        && fact.has_swan_song == shape.has_swan_song
        && counter_matches(program, fact.counter.as_ref(), &shape.counter)
        && bound_matches(program, &fact.bound, &shape.bound)
        && carried_matches(program, &fact.carried, &shape.carried_fields)
}

fn direction_matches(fact: LoopDirection, shape: ConvergeDirection) -> bool {
    matches!(
        (fact, shape),
        (LoopDirection::Increasing, ConvergeDirection::Increasing)
            | (LoopDirection::Decreasing, ConvergeDirection::Decreasing)
    )
}

fn counter_matches(
    program: &HirProgram,
    counter: Option<&HirValueKey>,
    shape_counter: &str,
) -> bool {
    let Some(counter) = counter else {
        return false;
    };
    match value_name(program, counter) {
        Some(name) => name == shape_counter,
        None => false,
    }
}

fn bound_matches(program: &HirProgram, fact: &LoopBound, shape: &Bound) -> bool {
    match (fact, shape) {
        (LoopBound::Literal(a), Bound::Literal(b)) => a == b,
        (LoopBound::Global { declaration }, Bound::Field(name)) => {
            global_name(program, *declaration).is_some_and(|candidate| candidate == name)
        }
        (LoopBound::Constant { value }, Bound::Const(name)) => {
            constant_name(program, *value).is_some_and(|candidate| candidate == name)
        }
        (LoopBound::Init { value: Some(value) }, Bound::Init(name)) => {
            init_name(program, *value).is_some_and(|candidate| candidate == name)
        }
        (LoopBound::Init { value: None }, Bound::Init(name)) => {
            program.inits.iter().any(|init| init.name == *name)
        }
        _ => false,
    }
}

fn carried_matches(program: &HirProgram, fact: &BTreeSet<HirValueKey>, shape: &[String]) -> bool {
    if fact.len() != shape.len() {
        return false;
    }
    if fact.is_empty() {
        return true;
    }
    fact.iter()
        .all(|value| value_name(program, value).is_some_and(|name| shape.iter().any(|s| s == name)))
}

fn value_name<'a>(program: &'a HirProgram, value: &HirValueKey) -> Option<&'a str> {
    match value {
        HirValueKey::Global { declaration } => global_name(program, *declaration),
        _ => None,
    }
}

fn global_name<'a>(program: &'a HirProgram, declaration: super::ids::NodeId) -> Option<&'a str> {
    program
        .globals
        .iter()
        .find(|global| global.node == declaration)
        .map(|global| global.name.as_str())
}

fn constant_name<'a>(program: &'a HirProgram, value: super::ids::NodeId) -> Option<&'a str> {
    program
        .const_exprs
        .iter()
        .find(|(_, expr)| expr.id == value)
        .map(|(name, _)| name.as_str())
}

fn init_name(program: &HirProgram, value: super::ids::NodeId) -> Option<&str> {
    program
        .inits
        .iter()
        .find(|init| init.value.as_ref().is_some_and(|expr| expr.id == value))
        .map(|init| init.name.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::lower_program;

    const BOUNDED: &str = "let count: Int = 0;\n\
        let bound: Int = 8;\n\
        node tick [count < bound][true] { count = count + 1; term; };\n";

    const UNKNOWN_EFFECT: &str = "let count: Int = 0;\n\
        let bound: Int = 8;\n\
        node tick [count < bound][true] { count = count + 1; mystery(); term; };\n";

    fn program_and_shapes(src: &str) -> (HirProgram, HashMap<String, LoopShape>) {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        let items = parser.parse_program().expect("parse");
        let mut program = lower_program(&items);
        let universe = crate::type_universe::TypeUniverse::new();
        let casting = crate::casting::graph::CastingGraph::new();
        crate::hir::typing::annotate_types(&mut program, &universe, &casting);
        let graph =
            crate::hir::transition_graph::HirReactorTransitionGraph::build(&program, None, &[]);
        let shapes = crate::hir::loop_shape::build_loop_shapes(&program, &graph, 1);
        (program, shapes)
    }

    #[test]
    fn proven_loop_descriptor_is_parity_gated_and_stable() {
        let (program, shapes) = program_and_shapes(BOUNDED);
        let first = build_loop_descriptors(&program, &shapes);
        let descriptor = first.get("tick").expect("descriptor");
        assert!(matches!(
            descriptor.status,
            LoopDescriptorStatus::Proven { parity: true, .. }
        ));
        assert!(descriptor.canonical_shape().is_some());
        assert!(
            descriptor
                .fact_token()
                .is_some_and(|token| token.starts_with("loop/callable/"))
        );
        assert_eq!(build_loop_descriptors(&program, &shapes), first);
    }

    #[test]
    fn exact_unit_progress_identifies_the_tail_update() {
        for update in ["count = count + 1;", "count = 1 + count;"] {
            let source = BOUNDED.replace(
                "count = count + 1;",
                &format!("let local: Int = 0; {update}"),
            );
            let (program, shapes) = program_and_shapes(&source);
            let descriptors = build_loop_descriptors(&program, &shapes);
            let descriptor = &descriptors["tick"];
            let callable = program
                .callables
                .iter()
                .find(|callable| callable.id == descriptor.callable)
                .unwrap();
            let proof = descriptor
                .exact_unit_progress()
                .expect("exact unit progress");
            assert_eq!(proof.callable, callable.id);
            assert_eq!(proof.counter, program.globals[0].node);
            assert_eq!(proof.assignment, callable.body.statements[1].id);
        }
    }

    #[test]
    fn exact_unit_progress_refuses_additional_or_unproven_effects() {
        for (case, source) in [
            (
                "reset",
                BOUNDED.replace("count = count + 1;", "count = count + 1; count = 0;"),
            ),
            (
                "surplus",
                BOUNDED.replace(
                    "count = count + 1;",
                    "count = count + 1; count = count + 1;",
                ),
            ),
            ("non-unit", BOUNDED.replace("count + 1", "count + 2")),
            ("volatile", BOUNDED.replace("let count:", "vol let count:")),
            (
                "shadow",
                BOUNDED.replace(
                    "count = count + 1;",
                    "let count: Int = 0; count = count + 1;",
                ),
            ),
            (
                "conditional",
                BOUNDED.replace(
                    "count = count + 1;",
                    "when count == 0 { count = count + 1; };",
                ),
            ),
        ] {
            let (program, shapes) = program_and_shapes(&source);
            let descriptors = build_loop_descriptors(&program, &shapes);
            let descriptor = &descriptors["tick"];
            if matches!(case, "reset" | "surplus" | "volatile") {
                assert!(
                    descriptor.canonical_shape().is_some(),
                    "{case}: fixture must exercise the extra proof"
                );
            }
            assert!(descriptor.exact_unit_progress().is_none(), "{case}");
        }
    }

    #[test]
    fn decreasing_loop_descriptor_preserves_direction_parity() {
        let src = "let count: Int = 8;\n\
            node tick [count > 0][count == 0] { count = count - 1; term; };\n";
        let (program, shapes) = program_and_shapes(src);
        let descriptors = build_loop_descriptors(&program, &shapes);
        let descriptor = descriptors.get("tick").expect("descriptor");
        assert!(matches!(
            descriptor.status,
            LoopDescriptorStatus::Proven { parity: true, .. }
        ));
        assert_eq!(
            descriptor
                .canonical_shape()
                .expect("canonical shape")
                .direction,
            ConvergeDirection::Decreasing
        );
    }

    #[test]
    fn defeated_loop_descriptor_keeps_the_typed_defeat_term() {
        let (program, shapes) = program_and_shapes(UNKNOWN_EFFECT);
        let descriptors = build_loop_descriptors(&program, &shapes);
        let descriptor = descriptors.get("tick").expect("descriptor");
        assert!(descriptor.canonical_shape().is_none());
        assert!(descriptor.fact_id.is_some());
        let reason = descriptor.fallback_reason().expect("defeat reason");
        assert!(
            reason.contains("unknown"),
            "defeated reason must identify the unknown effect: {reason}"
        );
        assert!(matches!(
            descriptor.status,
            LoopDescriptorStatus::Defeated(_)
        ));
    }

    #[test]
    fn global_array_writes_keep_the_loop_bound_proven() {
        let src = "let nb: Int = 8;\n\
            let i: Int = 0;\n\
            let a: Int[8];\n\
            async accel node fill [beginprogram && i < nb][i == nb] {\n\
                a[i] = i;\n\
                i = i + 1;\n\
                term;\n\
            };\n";
        let (program, shapes) = program_and_shapes(src);
        let descriptors = build_loop_descriptors(&program, &shapes);
        let descriptor = descriptors.get("fill").expect("fill descriptor");
        assert!(matches!(
            descriptor.status,
            LoopDescriptorStatus::Proven { parity: true, .. }
        ));
        assert!(descriptor.canonical_shape().is_some());

        let mutating = src.replace("a[i] = i;\n", "a[i] = i;\nnb = nb + 1;\n");
        let (mutating_program, mutating_shapes) = program_and_shapes(&mutating);
        let mutating_descriptors = build_loop_descriptors(&mutating_program, &mutating_shapes);
        let mutating_descriptor = mutating_descriptors.get("fill").expect("fill descriptor");
        assert!(mutating_descriptor.canonical_shape().is_none());
        assert!(
            mutating_descriptor
                .fallback_reason()
                .is_some_and(|reason| reason.contains("loop-bound-written"))
        );
    }

    #[test]
    fn shape_mismatch_disables_the_descriptor() {
        let (program, mut shapes) = program_and_shapes(BOUNDED);
        shapes.get_mut("tick").expect("tick shape").bound = Bound::Literal(99);
        let descriptors = build_loop_descriptors(&program, &shapes);
        let descriptor = descriptors.get("tick").expect("descriptor");
        assert!(descriptor.canonical_shape().is_none());
        assert_eq!(
            descriptor.fallback_reason().as_deref(),
            Some("loop-shape-parity-mismatch")
        );
        assert!(matches!(
            descriptor.status,
            LoopDescriptorStatus::Proven { parity: false, .. }
        ));
    }

    #[test]
    fn missing_fact_record_is_explicitly_unknown() {
        let descriptor = LoopDescriptor {
            callable: DefId(7),
            fact_id: None,
            status: LoopDescriptorStatus::Unknown,
            shape: None,
            exact_unit_progress: None,
        };
        assert!(descriptor.canonical_shape().is_none());
        assert_eq!(
            descriptor.fallback_reason().as_deref(),
            Some("unknown-fact")
        );
    }
}
