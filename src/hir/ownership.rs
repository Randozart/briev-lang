// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Conservative ownership facts keyed by declaration in one HIR revision.
//!
//! This table establishes the identity surface before any optimization: every
//! parameter, local, foreach item, and pattern binding gets one stable key.
//! Unknown ownership stays boxed. A declaration alone cannot authorize release.

use super::expr::HirExprKind;
use super::ids::{DefId, NodeId};
use super::pattern::{HirPattern, HirPatternKind};
use super::program::HirProgram;
use super::stmt::{HirStmt, HirStmtKind};
use super::walk::walk_body;
use crate::ast::Type;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum HirValueKey {
    Param { callable: DefId, index: u32 },
    Global { declaration: NodeId },
    Let { statement: NodeId, binding: u32 },
    ForeachItem { statement: NodeId },
    PatternBinding { pattern: NodeId, binding: u32 },
}

impl std::fmt::Display for HirValueKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HirValueKey::Param { callable, index } => {
                write!(f, "param/{}/{}", callable.0, index)
            }
            HirValueKey::Global { declaration } => write!(f, "global/{}", declaration.0),
            HirValueKey::Let { statement, binding } => {
                write!(f, "let/{}/{}", statement.0, binding)
            }
            HirValueKey::ForeachItem { statement } => write!(f, "foreach/{}", statement.0),
            HirValueKey::PatternBinding { pattern, binding } => {
                write!(f, "pattern/{}/{}", pattern.0, binding)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum HirOwnershipClass {
    Owned,
    Borrowed,
    Consumed,
    Shared,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum HirDestinationClass {
    Scalar,
    CallerDestination,
    StableCarrier,
    PackedMemory,
    Boxed,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum HirProofStatus {
    Unknown,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HirValueFact {
    pub key: HirValueKey,
    pub ty: Option<Type>,
    pub ownership: HirOwnershipClass,
    pub destination: HirDestinationClass,
    pub proof: HirProofStatus,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HirValueFacts {
    pub values: BTreeMap<HirValueKey, HirValueFact>,
}

/// Build conservative facts. Missing type information never changes the
/// decision: unknown ownership stays boxed.
pub fn build_value_facts(program: &HirProgram) -> HirValueFacts {
    let mut facts = HirValueFacts::default();
    for callable in &program.callables {
        collect_params(&mut facts, callable);
        let body = &callable.body.statements;
        collect_body(&mut facts, body);
        walk_body(body, &mut |expr| collect_expr_bindings(&mut facts, expr));
    }
    facts
}

fn collect_params(facts: &mut HirValueFacts, callable: &super::program::HirCallable) {
    for (index, param) in callable.params.iter().enumerate() {
        insert(
            facts,
            HirValueKey::Param {
                callable: callable.id,
                index: index as u32,
            },
            Some(param.ty.clone()),
        );
    }
}

fn collect_body(facts: &mut HirValueFacts, body: &[HirStmt]) {
    for stmt in body {
        collect_stmt(facts, stmt);
    }
}

fn collect_stmt(facts: &mut HirValueFacts, stmt: &HirStmt) {
    match &stmt.kind {
        HirStmtKind::Let {
            name,
            names,
            ty,
            expr,
            ..
        } => {
            let bound_ty = ty
                .clone()
                .or_else(|| expr.as_ref().and_then(|expr| expr.ty.clone()));
            if names.is_empty() {
                insert(
                    facts,
                    HirValueKey::Let {
                        statement: stmt.id,
                        binding: 0,
                    },
                    bound_ty,
                );
            } else {
                for binding in 0..names.len() as u32 {
                    insert(
                        facts,
                        HirValueKey::Let {
                            statement: stmt.id,
                            binding,
                        },
                        bound_ty.clone(),
                    );
                }
            }
            let _ = name;
        }
        HirStmtKind::Foreach { body, .. } => {
            insert(facts, HirValueKey::ForeachItem { statement: stmt.id }, None);
            collect_body(facts, body);
        }
        HirStmtKind::Guarded(_, body)
        | HirStmtKind::Block(body)
        | HirStmtKind::SyncBlock(body)
        | HirStmtKind::Defer(body)
        | HirStmtKind::Mutex(body) => collect_body(facts, body),
        HirStmtKind::Match { arms, .. } => collect_arms(facts, arms),
        _ => {}
    }
}

fn collect_arms(facts: &mut HirValueFacts, arms: &[super::stmt::HirStmtMatchArm]) {
    for arm in arms {
        collect_patterns(facts, &arm.patterns);
        collect_body(facts, &arm.body);
    }
}

// 2026-12-29: walk_body visits every expression, including nested blocks,
// but exposes no statement callback. Collect each block's statement tree
// here without restarting the expression walk. Fold these passes together
// when the shared visitor exposes both declarations and expressions.
fn collect_expr_bindings(facts: &mut HirValueFacts, expr: &super::expr::HirExpr) {
    match &expr.kind {
        HirExprKind::Block(body) => collect_body(facts, body),
        HirExprKind::Match { arms, .. } => {
            for arm in arms {
                collect_pattern(facts, &arm.pattern);
            }
        }
        _ => {}
    }
}

fn collect_pattern(facts: &mut HirValueFacts, pattern: &HirPattern) {
    match &pattern.kind {
        HirPatternKind::Binding(_) => {
            insert(
                facts,
                HirValueKey::PatternBinding {
                    pattern: pattern.id,
                    binding: 0,
                },
                None,
            );
        }
        HirPatternKind::TypedBinding(_, ty) => {
            insert(
                facts,
                HirValueKey::PatternBinding {
                    pattern: pattern.id,
                    binding: 0,
                },
                Some(ty.clone()),
            );
        }
        HirPatternKind::EnumVariant(_, patterns)
        | HirPatternKind::Tuple(patterns)
        | HirPatternKind::Multi(patterns) => collect_patterns(facts, patterns),
        HirPatternKind::Wildcard
        | HirPatternKind::Literal(_)
        | HirPatternKind::Range(_, _)
        | HirPatternKind::RangeInclusive(_, _) => {}
    }
}

fn collect_patterns(facts: &mut HirValueFacts, patterns: &[HirPattern]) {
    for pattern in patterns {
        collect_pattern(facts, pattern);
    }
}

fn insert(facts: &mut HirValueFacts, key: HirValueKey, ty: Option<Type>) {
    facts.values.insert(
        key.clone(),
        HirValueFact {
            key,
            ty,
            ownership: HirOwnershipClass::Unknown,
            destination: HirDestinationClass::Boxed,
            proof: HirProofStatus::Unknown,
        },
    );
}
