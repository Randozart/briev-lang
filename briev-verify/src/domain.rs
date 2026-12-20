// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Admission boundary for the signed 64-bit body model. Source consumers must
//! resolve declarations using their actual target and operator environment.

use crate::ast::{BinaryOpKind, Expr, OutputType, Statement, TopLevel, Type, visit};
use std::collections::HashSet;

/// Resolved scalar semantics, supplied by the compiler rather than type names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScalarModel {
    SignedWord {
        bits: u64,
    },
    /// 2026-11-15 (plan 2026-11-15-value-summaries.md phase 1): Bool is a
    /// distinct admitted model, not a 64-bit word. The symbolic evaluator
    /// (`SymbolicValue::bool_literal`) and the SMT encoder (native SMT-LIB
    /// Boolean, `==`/`!=` on same-sort operands, `Not`) already handle it
    /// end-to-end; admitting it here is a gate fix, not a capability fix.
    Bool,
    /// 2026-11-16 (plan 2026-11-16-verification-next-steps.md phase 2a): a
    /// word-sized **handle** (a `String` or `Data` value) with no value
    /// semantics. It may be passed through and reinterpreted by a
    /// representation cast, never ordered, and never compared for content — so
    /// admitting it cannot create a proof about text. Representation casts are
    /// what make it useful: `(s as Data) as Int` is the handle's address, and
    /// the `Load#` width model then bounds what is read through it.
    OpaqueHandle,
    Unsupported,
}

impl ScalarModel {
    /// The current arithmetic engine models signed wrapping 64-bit words, Bool
    /// as a distinct sort, and opaque handles as words with no value semantics.
    pub fn admitted(self) -> bool {
        matches!(
            self,
            Self::SignedWord { bits: 64 } | Self::Bool | Self::OpaqueHandle
        )
    }
}

pub type TypeResolver<'a> = dyn Fn(&Type) -> ScalarModel + 'a;

/// Keep globals outside the model until their initialization and state semantics
/// are represented. Rejecting a shadowed name is conservative, never a proof.
pub(crate) fn global_names(items: &[TopLevel]) -> HashSet<String> {
    let mut names = HashSet::new();
    for item in items {
        match item {
            TopLevel::Constant(c) => {
                names.insert(c.name.clone());
            }
            TopLevel::StateDecl(s) => {
                names.insert(s.name.clone());
            }
            TopLevel::CompileTimeLet(name, _) | TopLevel::CompileTimeConst(name, _) => {
                names.insert(name.clone());
            }
            TopLevel::Statement(statement) => {
                if let Statement::Let {
                    name,
                    names: bindings,
                    ..
                } = &**statement
                {
                    names.insert(name.clone());
                    names.extend(bindings.iter().cloned());
                }
            }
            TopLevel::Export(e) => names.extend(global_names(std::slice::from_ref(&*e.inner))),
            TopLevel::SyncGroup { item, .. } => {
                names.extend(global_names(std::slice::from_ref(&**item)))
            }
            _ => {}
        }
    }
    names
}

/// Inspect the original declaration before loop extraction or helper inlining
/// can erase types. Both contract targets and helper candidates use this gate.
pub(crate) fn unsupported_declaration(
    item: &TopLevel,
    resolve: &TypeResolver<'_>,
    globals: &HashSet<String>,
) -> Option<String> {
    let (parameters, output, outputs, body, contract, generic) = match item {
        TopLevel::Definition(d) => (
            &d.parameters,
            &d.output_type,
            &d.outputs,
            &d.body,
            &d.contract,
            !d.type_params.is_empty() || d.variadic_param.is_some(),
        ),
        TopLevel::Transaction(t) => (
            &t.parameters,
            &t.output_type,
            &t.outputs,
            &t.body,
            &t.contract,
            !t.type_params.is_empty() || t.variadic_param.is_some(),
        ),
        TopLevel::Export(e) => return unsupported_declaration(&e.inner, resolve, globals),
        TopLevel::SyncGroup { item, .. } => return unsupported_declaration(item, resolve, globals),
        _ => return None,
    };
    if generic {
        return Some("generic or variadic declaration has no scalar arithmetic model".into());
    }
    if outputs.len() > 1 {
        return Some("multiple results are outside the scalar model".into());
    }
    for (_, ty) in parameters {
        if let Some(reason) = check_type(ty, resolve) {
            return Some(reason);
        }
    }
    for ty in outputs {
        if let Some(reason) = check_type(ty, resolve) {
            return Some(reason);
        }
    }
    if let Some(output) = output {
        match output {
            OutputType::Single(ty) => {
                if let Some(reason) = check_type(ty, resolve) {
                    return Some(reason);
                }
            }
            // 2026-11-17 (phase C): a tuple result is admitted field-by-field.
            // Each component must be a modelled scalar; the whole value is never
            // treated as one word, so a contract may only speak of `term.N`.
            OutputType::Tuple(elements) => {
                for element in elements {
                    if let Some(reason) = check_output(element, resolve) {
                        return Some(reason);
                    }
                }
            }
            _ => return Some("structured result is outside the scalar model".into()),
        }
    }
    if let Some(reason) = local_types(body, resolve) {
        return Some(reason);
    }
    declaration_expressions(contract, body, globals, parameters)
}

/// Scan both contract halves and the complete body, so an unused floating
/// expression or a genuine global reference cannot disappear during
/// simplification. Parameter and local bindings shadow same-named globals for
/// exactly the scope in which they are visible.
fn declaration_expressions(
    contract: &crate::ast::Contract,
    body: &[Statement],
    globals: &HashSet<String>,
    parameters: &[(String, Type)],
) -> Option<String> {
    let mut reason = None;
    let mut scope: HashSet<String> = parameters.iter().map(|(name, _)| name.clone()).collect();
    inspect_expr(&contract.pre_condition, globals, &scope, &mut reason);
    inspect_expr(&contract.post_condition, globals, &scope, &mut reason);
    inspect_statements(body, globals, &mut scope, &mut reason);
    reason
}

/// Walk one expression under `scope`, rejecting exceptional arithmetic and
/// identifiers that resolve to a top-level global.
fn inspect_expr(
    expr: &Expr,
    globals: &HashSet<String>,
    scope: &HashSet<String>,
    reason: &mut Option<String>,
) {
    visit::walk_expr(expr, &mut |node| {
        inspect_expr_node(node, globals, scope, reason);
    });
}

fn inspect_expr_node(
    node: &Expr,
    globals: &HashSet<String>,
    scope: &HashSet<String>,
    reason: &mut Option<String>,
) {
    if reason.is_some() {
        return;
    }
    if let Some(why) = expression_node_reason(node) {
        *reason = Some(why);
        return;
    }
    let Expr::Identifier(name) = node else {
        return;
    };
    if globals.contains(name) && !scope.contains(name) {
        *reason = Some(format!("global {name} is outside the state-free model"));
    }
}

/// Walk a statement list with lexical visibility. A `let` binding becomes
/// visible after its initializer; nested bodies use their own scope and do not
/// leak bindings back to the enclosing block.
fn inspect_statements(
    statements: &[Statement],
    globals: &HashSet<String>,
    scope: &mut HashSet<String>,
    reason: &mut Option<String>,
) {
    for statement in statements {
        if reason.is_some() {
            return;
        }
        inspect_statement(statement, globals, scope, reason);
    }
}

fn inspect_statement(
    statement: &Statement,
    globals: &HashSet<String>,
    scope: &mut HashSet<String>,
    reason: &mut Option<String>,
) {
    match statement {
        Statement::Let {
            name, names, expr, ..
        } => {
            // The initializer is evaluated before the new binding is visible.
            if let Some(value) = expr {
                inspect_expr(value, globals, scope, reason);
            }
            scope.insert(name.clone());
            scope.extend(names.iter().cloned());
        }
        Statement::Assign(lhs, rhs) => {
            inspect_expr(lhs, globals, scope, reason);
            inspect_expr(rhs, globals, scope, reason);
        }
        Statement::ArrowAssign { target, value, .. } => {
            if let Some(target) = target {
                inspect_expr(target, globals, scope, reason);
            }
            inspect_expr(value, globals, scope, reason);
        }
        Statement::Term(expr) | Statement::EndProgram(expr) | Statement::Rollback(expr) => {
            if let Some(value) = expr {
                inspect_expr(value, globals, scope, reason);
            }
        }
        Statement::Tail(expr)
        | Statement::Check(expr)
        | Statement::Gate(expr)
        | Statement::Wait(expr)
        | Statement::Expression(expr)
        | Statement::Expect(expr) => inspect_expr(expr, globals, scope, reason),
        Statement::Guarded(condition, body) => {
            inspect_expr(condition, globals, scope, reason);
            let mut nested = scope.clone();
            inspect_statements(body, globals, &mut nested, reason);
        }
        Statement::Block(body)
        | Statement::SyncBlock(body)
        | Statement::Defer(body)
        | Statement::Mutex(body) => {
            let mut nested = scope.clone();
            inspect_statements(body, globals, &mut nested, reason);
        }
        Statement::Foreach {
            item, list, body, ..
        } => {
            inspect_expr(list, globals, scope, reason);
            let mut nested = scope.clone();
            nested.insert(item.clone());
            inspect_statements(body, globals, &mut nested, reason);
        }
        Statement::Match { expr, arms } => {
            inspect_match(expr, arms, globals, scope, reason);
        }
        Statement::TrgBinding { instance, .. } => {
            inspect_expr(instance, globals, scope, reason);
        }
        Statement::Open(lhs, rhs) => {
            inspect_expr(lhs, globals, scope, reason);
            inspect_expr(rhs, globals, scope, reason);
        }
        Statement::InlineDefn(definition) => {
            inspect_nested_definition(definition, globals, scope, reason);
        }
        Statement::Break
        | Statement::Trap
        | Statement::Halt
        | Statement::Yield
        | Statement::MetadataAssignment(_, _)
        | Statement::FreeHint(_)
        | Statement::KeepHint(_)
        | Statement::InlineAsm { .. } => {}
    }
}

fn inspect_match(
    expr: &Expr,
    arms: &[crate::ast::StmtMatchArm],
    globals: &HashSet<String>,
    scope: &HashSet<String>,
    reason: &mut Option<String>,
) {
    inspect_expr(expr, globals, scope, reason);
    for arm in arms {
        inspect_match_arm(arm, globals, scope, reason);
    }
}

fn inspect_match_arm(
    arm: &crate::ast::StmtMatchArm,
    globals: &HashSet<String>,
    scope: &HashSet<String>,
    reason: &mut Option<String>,
) {
    let mut arm_scope = scope.clone();
    for pattern in &arm.patterns {
        inspect_pattern(pattern, globals, scope, reason);
        collect_pattern_bindings(pattern, &mut arm_scope);
    }
    inspect_statements(&arm.body, globals, &mut arm_scope, reason);
}

fn inspect_pattern(
    pattern: &crate::ast::Pattern,
    globals: &HashSet<String>,
    scope: &HashSet<String>,
    reason: &mut Option<String>,
) {
    visit::walk_pattern(pattern, &mut |expr| {
        inspect_expr_node(expr, globals, scope, reason);
    });
}

fn collect_pattern_bindings(pattern: &crate::ast::Pattern, scope: &mut HashSet<String>) {
    match pattern {
        crate::ast::Pattern::Binding(name) | crate::ast::Pattern::TypedBinding(name, _) => {
            scope.insert(name.clone());
        }
        crate::ast::Pattern::EnumVariant(_, patterns)
        | crate::ast::Pattern::Tuple(patterns)
        | crate::ast::Pattern::Multi(patterns) => {
            for pattern in patterns {
                collect_pattern_bindings(pattern, scope);
            }
        }
        crate::ast::Pattern::Wildcard
        | crate::ast::Pattern::Literal(_)
        | crate::ast::Pattern::Range(_, _)
        | crate::ast::Pattern::RangeInclusive(_, _) => {}
    }
}

fn inspect_nested_definition(
    definition: &crate::ast::Definition,
    globals: &HashSet<String>,
    outer: &HashSet<String>,
    reason: &mut Option<String>,
) {
    let mut scope = outer.clone();
    scope.extend(definition.parameters.iter().map(|(name, _)| name.clone()));
    inspect_expr(&definition.contract.pre_condition, globals, &scope, reason);
    inspect_expr(&definition.contract.post_condition, globals, &scope, reason);
    inspect_statements(&definition.body, globals, &mut scope, reason);
}

/// Recheck generated obligations too: invariant extraction must not introduce
/// exceptional arithmetic or floating literals after declaration admission.
pub(crate) fn unsupported_expression(expr: &Expr) -> Option<String> {
    let mut reason = None;
    visit::walk_expr(expr, &mut |node| {
        if let Some(why) = expression_node_reason(node) {
            reason = Some(why);
        }
    });
    reason
}

pub(crate) fn expression_node_reason(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Float(_) => Some("floating literal is outside the integer model".into()),
        Expr::BinaryOp(BinaryOpKind::Div | BinaryOpKind::Mod, _, divisor)
            if !matches!(&**divisor, Expr::Decimal(value) if *value != 0 && *value != -1) =>
            Some("division/remainder needs a nonzero, non-minus-one constant divisor; exceptional domains are not modeled".into()),
        _ => None,
    }
}

// Return Some on rejection (rather than Result) to match the prover's admission gates.
fn check_type(ty: &Type, resolve: &TypeResolver<'_>) -> Option<String> {
    if resolve(ty).admitted() {
        return None;
    }
    // 2026-11-17 (phase C): a tuple of modelled scalars is admitted field-by-field.
    // The whole value is never treated as one word, so a contract may only speak
    // of `term.N`, and a body may only build tuples from admissible components.
    if let Type::Tuple(elements) = ty {
        return elements
            .iter()
            .find_map(|element| check_type(element, resolve));
    }
    Some(format!(
        "type {ty:?} is outside the signed 64-bit word model"
    ))
}

/// Admit one component of a structured result.
///
/// Only scalars are modelled, so a tuple of scalars is admitted (each field gets
/// its own obligation) while a nested union or array is not.
fn check_output(output: &OutputType, resolve: &TypeResolver<'_>) -> Option<String> {
    match output {
        OutputType::Single(ty) => check_type(ty, resolve),
        OutputType::Tuple(elements) => elements
            .iter()
            .find_map(|element| check_output(element, resolve)),
        _ => Some("structured result is outside the scalar model".into()),
    }
}

fn local_types(body: &[Statement], resolve: &TypeResolver<'_>) -> Option<String> {
    for statement in body {
        let reason = match statement {
            Statement::Let { ty: Some(ty), .. } => check_type(ty, resolve),
            Statement::Guarded(_, body)
            | Statement::Foreach { body, .. }
            | Statement::Block(body)
            | Statement::SyncBlock(body)
            | Statement::Defer(body) => local_types(body, resolve),
            Statement::Expression(expr) => local_types_in_expr(expr, resolve),
            Statement::Match { arms, .. } => {
                arms.iter().find_map(|arm| local_types(&arm.body, resolve))
            }
            _ => None,
        };
        if reason.is_some() {
            return reason;
        }
    }
    None
}

/// A condition table is an expression whose arm bodies may be statement
/// blocks. Walk those bodies so a typed declaration nested in an arm cannot
/// bypass the scalar-admission boundary.
fn local_types_in_expr(expr: &Expr, resolve: &TypeResolver<'_>) -> Option<String> {
    match expr {
        Expr::Match(_, arms) => arms.iter().find_map(|arm| match arm.body.as_ref() {
            Expr::Block(body) => local_types(body, resolve),
            body => local_types_in_expr(body, resolve),
        }),
        Expr::Block(body) => local_types(body, resolve),
        _ => None,
    }
}

#[cfg(kani)]
mod proofs {
    use super::ScalarModel;

    /// Every machine width is admitted iff it is the implemented word width.
    #[kani::proof]
    fn scalar_admission_is_exact() {
        let bits: u64 = kani::any();
        assert_eq!(ScalarModel::SignedWord { bits }.admitted(), bits == 64);
        assert!(!ScalarModel::Unsupported.admitted());
        kani::cover!(bits == 64);
        kani::cover!(bits != 64);
    }
}
