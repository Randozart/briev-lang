// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Expand a counted product before kernel eligibility and write analysis.
//! The authored counter owns one linear destination element per invocation.
//! Never change scalar multiplication or dispatch on the spelling of a type.

use super::{Expr, HashMap, Statement, TopLevel, Type, TypeUniverse};
use crate::analysis::gemm_shape::folded_const_map;
use crate::ast::{BinaryOpKind as Op, Transaction};
use std::collections::HashSet;

struct Operand<'a> {
    name: &'a str,
    element: &'a Type,
    rows: u64,
    cols: u64,
}

fn operand<'a>(
    expr: &'a Expr,
    types: &'a HashMap<String, Type>,
    universe: &TypeUniverse,
) -> Option<Operand<'a>> {
    let name = expr.as_var_name()?;
    let ty @ Type::Applied(_, args) = types.get(name)? else {
        return None;
    };
    let (rows, cols, 1) = universe.matrix_shape(ty)? else {
        return None;
    };
    Some(Operand {
        name,
        element: args.first()?,
        rows,
        cols,
    })
}

fn binary(op: Op, lhs: Expr, rhs: Expr) -> Expr {
    Expr::BinaryOp(op, Box::new(lhs), Box::new(rhs))
}

fn at(name: &str, index: Expr) -> Expr {
    Expr::Index(Box::new(Expr::Identifier(name.into())), Box::new(index))
}

struct Product<'a> {
    left: Operand<'a>,
    right: Operand<'a>,
    output: Operand<'a>,
}

impl Product<'_> {
    fn validate(&self, universe: &TypeUniverse) -> Result<i64, String> {
        let Self {
            left,
            right,
            output,
        } = self;
        if output.name == left.name || output.name == right.name {
            return Err("in-place writes would overwrite input, use a separate output".into());
        }
        if left.cols != right.rows || (output.rows, output.cols) != (left.rows, right.cols) {
            return Err(format!(
                "{}×{} times {}×{} cannot produce {}×{}",
                left.rows, left.cols, right.rows, right.cols, output.rows, output.cols
            ));
        }
        if left.element != right.element || left.element != output.element {
            return Err(format!(
                "element types must agree, got {}, {} and {}",
                left.element, right.element, output.element
            ));
        }
        if ["*", "+"].iter().any(|op| {
            crate::type_universe::get_operator_intrinsic(universe, op, left.element).is_none()
        }) {
            return Err(format!("non-numeric element type {}", left.element));
        }
        for field in [left, right, output] {
            if !matches!(field.rows.checked_mul(field.cols), Some(1..=4_294_967_295)) {
                return Err(format!("invalid dimensions for {}", field.name));
            }
        }
        Ok((output.rows * output.cols) as i64)
    }

    fn lower(&self, index: &Expr, sum: String, k: String) -> Vec<Statement> {
        let width = Expr::Decimal(self.right.cols as i64);
        let lane = Expr::Identifier(k.clone());
        let acc = Expr::Identifier(sum.clone());
        let (row, rhs) = if self.right.cols == 1 {
            (index.clone(), lane.clone())
        } else {
            let row = binary(Op::Div, index.clone(), width.clone());
            let col = binary(
                Op::Sub,
                index.clone(),
                binary(Op::Mul, row.clone(), width.clone()),
            );
            (
                row,
                binary(Op::Add, binary(Op::Mul, lane.clone(), width), col),
            )
        };
        let inner = Expr::Decimal(self.left.cols as i64);
        let lhs = binary(Op::Add, binary(Op::Mul, row, inner.clone()), lane);
        let term = binary(Op::Mul, at(self.left.name, lhs), at(self.right.name, rhs));
        let ty = self.output.element.clone();
        vec![
            Statement::Let {
                name: sum,
                names: vec![],
                ty: Some(ty.clone()),
                expr: Some(Expr::Cast(Box::new(Expr::Decimal(0)), ty)),
                modifiers: vec![],
            },
            Statement::Foreach {
                item: k,
                list: Box::new(Expr::Range {
                    start: Box::new(Expr::Decimal(0)),
                    end: Box::new(inner),
                    inclusive: false,
                }),
                body: vec![Statement::Assign(
                    acc.clone(),
                    binary(Op::Add, acc.clone(), term),
                )],
                modifiers: vec![],
            },
            Statement::Assign(at(self.output.name, index.clone()), acc),
        ]
    }
}

/// Require the counted node to visit the complete destination exactly once.
fn dispatch_index<'a>(
    node: &'a Transaction,
    count: i64,
    zeroed: &HashSet<String>,
    constants: &HashMap<String, i64>,
) -> Result<&'a Expr, String> {
    let Expr::BinaryOp(Op::Lt, index, end) = &node.contract.pre_condition else {
        return Err(format!("expected a counter < {count} guard"));
    };
    let Some(counter) = index.as_var_name() else {
        return Err("expected a named counter".into());
    };
    let bound = |expr: &Expr| match expr {
        Expr::Decimal(n) => Some(*n),
        Expr::Identifier(name) if name != counter => constants.get(name).copied(),
        _ => None,
    };
    if bound(end) != Some(count) {
        return Err(format!("expected {count} work items"));
    }
    if !zeroed.contains(counter) {
        return Err(format!(
            "counter {counter} must start at zero, have type Int and a single writer"
        ));
    }
    if !matches!(&node.contract.post_condition, Expr::BinaryOp(Op::Eq, lhs, rhs)
        if lhs == index && bound(rhs) == Some(count))
    {
        return Err(format!("expected completion guard {counter} == {count}"));
    }
    let increment = Statement::Assign(
        index.as_ref().clone(),
        binary(Op::Add, index.as_ref().clone(), Expr::Decimal(1)),
    );
    if !node.parameters.is_empty()
        || !matches!(&node.body[1..], [step, Statement::Term(None)] | [step] if *step == increment)
    {
        return Err(format!(
            "follow the assignment with {counter} = {counter} + 1 and term"
        ));
    }
    Ok(index)
}

/// A whole-buffer product requires a single, complete dispatch. Reject a
/// partial bound, non-unit stride or intervening writes instead of guessing.
fn expand_node(
    node: &mut Transaction,
    fields: &HashMap<String, Type>,
    universe: &TypeUniverse,
    scope: &Scope,
) -> Result<(), String> {
    let Some(Statement::Assign(dest, Expr::BinaryOp(Op::Mul, a, b))) = node.body.first() else {
        return Ok(());
    };
    let (Some(left), Some(right), Some(output)) = (
        operand(a, fields, universe),
        operand(b, fields, universe),
        operand(dest, fields, universe),
    ) else {
        return Ok(());
    };
    let product = Product {
        left,
        right,
        output,
    };
    let count = product.validate(universe)?;
    let index = dispatch_index(node, count, &scope.zeroed, &scope.constants)?;
    let fresh = |base: &str| {
        let mut name = base.to_owned();
        while scope.names.contains(&name) {
            name.push('_');
        }
        name
    };
    let body = product.lower(index, fresh("tensor_sum"), fresh("tensor_lane"));
    // The device scheduler consumes literal dispatch counts. Fold only the
    // proven equal bounds and leave the authored counter predicates intact.
    for guard in [
        &mut node.contract.pre_condition,
        &mut node.contract.post_condition,
    ] {
        if let Expr::BinaryOp(_, _, end) = guard {
            **end = Expr::Decimal(count);
        }
    }
    node.body.splice(..1, body);
    Ok(())
}

struct Scope {
    names: HashSet<String>,
    constants: HashMap<String, i64>,
    zeroed: HashSet<String>,
}

fn scope(items: &[TopLevel], fields: &HashMap<String, Type>) -> Scope {
    let mut names = super::top_level_callable_names(items);
    names.extend(fields.keys().cloned());
    let mut zeroed = HashSet::new();
    let mut writes = HashMap::new();
    for item in items {
        let body = match item {
            TopLevel::Constant(c) => {
                names.insert(c.name.clone());
                continue;
            }
            TopLevel::Statement(stmt) => {
                if let Statement::Let { name, ty, expr, .. } = stmt.as_ref() {
                    names.insert(name.clone());
                    if ty.as_ref() == Some(&Type::int()) && matches!(expr, Some(Expr::Decimal(0))) {
                        zeroed.insert(name.clone());
                    }
                }
                std::slice::from_ref(stmt.as_ref())
            }
            TopLevel::Transaction(node) => node.body.as_slice(),
            _ => continue,
        };
        // Each body contributes its own targets once, including nested writes.
        crate::ast_helpers::collect_assigned_identifiers(body)
            .into_iter()
            .for_each(|name| *writes.entry(name).or_insert(0usize) += 1);
    }
    zeroed.retain(|name| writes.get(name) == Some(&1));
    let mut constants = folded_const_map(items);
    constants.retain(|name, _| !fields.contains_key(name));
    Scope {
        names,
        constants,
        zeroed,
    }
}

pub(super) fn expand(
    items: &mut [TopLevel],
    universe: &TypeUniverse,
    fields: &HashMap<String, Type>,
) -> Result<(), String> {
    if !fields
        .values()
        .any(|ty| universe.matrix_shape(ty).is_some())
    {
        return Ok(());
    }
    let scope = scope(items, fields);
    for item in items.iter_mut() {
        let TopLevel::Transaction(node) = item else {
            continue;
        };
        if !node.is_async {
            continue;
        }
        expand_node(node, fields, universe, &scope)
            .map_err(|why| format!("tensor product in '{}': {why}", node.name))?;
    }
    Ok(())
}
