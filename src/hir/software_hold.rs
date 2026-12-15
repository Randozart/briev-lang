// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Software hold elaboration for the frontend before contracts and effects.
//! See docs/plans/2026-12-15-110926-software-hold-hir-activation.md.

use super::expr::{HirExpr, HirExprKind as E, HirLiteral};
use super::lower::{lower_body_statements, lower_program_with_callable_origins};
use super::program::{HirCallable, HirHoldLaw, HirProgram};
use super::stmt::{HirStmt, HirStmtKind as S};
use crate::ast::{BinaryOpKind as Op, Expr, Statement, TopLevel, Type, UnaryOpKind};
use std::collections::{BTreeMap, BTreeSet};

type Facts = BTreeMap<String, bool>;

struct Law<'a> {
    span: Option<super::ids::Span>,
    guard: &'a HirExpr,
    operand: Option<(&'a str, bool)>,
    target: &'a str,
    value: bool,
}

impl Law<'_> {
    fn active(&self, facts: &Facts) -> Option<bool> {
        truth(self.guard, facts)
    }

    fn assignment(&self) -> Statement {
        Statement::Assign(Expr::Identifier(self.target.into()), Expr::Bool(self.value))
    }
}

/// Elaborate once for all software entry points. Project only changed
/// statements so lossless HIR conversion of unrelated syntax is unnecessary.
pub fn elaborate(items: &mut Vec<TopLevel>) -> Result<(), String> {
    if !items.iter().any(is_assignment_law) {
        return Ok(());
    }
    let (program, origins) = lower_program_with_callable_origins(items);
    let mut laws = Vec::new();
    for law in &program.hold_laws {
        collect_laws(law, &mut laws)?;
    }
    let targets: BTreeSet<_> = laws.iter().map(|law| law.target).collect();
    let operands: BTreeSet<_> = laws
        .iter()
        .filter_map(|law| law.operand.map(|(name, _)| name))
        .collect();
    if let Some(name) = targets.intersection(&operands).next() {
        return Err(format!(
            "software hold cannot yet derive chained updates through '{name}'. Use an independent guard variable."
        ));
    }
    validate_laws(&laws)?;
    let names = targets.union(&operands).copied().collect();
    let mut initial = initial_values(&program, &names)?;
    validate_access(items, &program, &names)?;
    for law in &laws {
        if law.active(&initial) == Some(true) {
            initial.insert(law.target.into(), law.value);
        }
    }
    let body = Body {
        name: "",
        laws: &laws,
        names: &names,
        shadowed: false,
    };
    for (item, origin) in items.iter_mut().zip(origins) {
        rewrite_item(item, &program.callables[origin], &body, &initial)?;
    }
    items.retain(|item| !is_assignment_law(item));
    Ok(())
}

pub(crate) fn is_assignment_law(item: &TopLevel) -> bool {
    matches!(item, TopLevel::HoldLaw(law)
        if law.facts.iter().any(|stmt| matches!(stmt, Statement::Assign(..))))
}

fn collect_laws<'a>(law: &'a HirHoldLaw, out: &mut Vec<Law<'a>>) -> Result<(), String> {
    if !law
        .facts
        .iter()
        .any(|fact| matches!(fact.kind, S::Assign(..)))
    {
        return Ok(());
    }
    let operand = boolean_test(&law.guard);
    if operand.is_none() && literal(&law.guard).is_none() {
        return Err(
            "software hold needs a Boolean literal or a single Boolean variable as its guard"
                .into(),
        );
    }
    for fact in &law.facts {
        let S::Assign(left, right) = &fact.kind else {
            return Err("declare equality facts separately from software hold assignments".into());
        };
        let (Some(target), Some(value)) = (identifier(left), literal(right)) else {
            return Err(
                "software hold needs a named Boolean variable assigned a Boolean literal".into(),
            );
        };
        out.push(Law {
            span: law.span,
            guard: &law.guard,
            operand,
            target,
            value,
        });
    }
    Ok(())
}

fn validate_laws(laws: &[Law<'_>]) -> Result<(), String> {
    let mut targets: BTreeMap<&str, [BTreeSet<Option<(&str, bool)>>; 2]> = BTreeMap::new();
    for law in laws {
        if literal(law.guard) == Some(false) {
            continue;
        }
        let modes = targets.entry(law.target).or_default();
        let other = &modes[usize::from(!law.value)];
        let exclusive = law.operand.map(|(name, active)| Some((name, !active)));
        if !other.is_empty() && (other.len() != 1 || other.first().copied() != exclusive) {
            return Err(format!(
                "software hold laws require different values for '{}' under overlapping guards. Make the guards mutually exclusive.",
                law.target
            ));
        }
        modes[usize::from(law.value)].insert(law.operand);
    }
    Ok(())
}

fn initial_values(program: &HirProgram, names: &BTreeSet<&str>) -> Result<Facts, String> {
    let mut initial = Facts::new();
    for name in names {
        let mut globals = program.globals.iter().filter(|global| global.name == *name);
        let candidate = globals.next().filter(|global| {
            !global.is_state_decl
                && global.modifiers.is_empty()
                && global.ty.as_ref().is_none_or(|ty| *ty == Type::bool_())
        });
        let value = candidate
            .and_then(|global| global.expr.as_ref())
            .and_then(literal);
        let Some(value) = value.filter(|_| globals.next().is_none()) else {
            return Err(format!(
                "software hold needs '{name}' to be a private file-scope Boolean let with a literal initializer"
            ));
        };
        initial.insert((*name).into(), value);
    }
    Ok(initial)
}

fn validate_access(
    items: &[TopLevel],
    program: &HirProgram,
    names: &BTreeSet<&str>,
) -> Result<(), String> {
    if program.callables.iter().any(|callable| {
        callable.is_async
            || callable.is_isr
            || callable.thread_pin.is_some()
            || !callable.sync_domains.is_empty()
    }) {
        return Err("software hold requires serial observation. Move the law and its observers to a serial reactor.".into());
    }
    for item in items {
        // Initializer calls may observe state while it is still being seeded.
        // Address-taking and raw assembly can bypass typed assignment sites.
        let initializer = is_initializer(item);
        let mut unsupported = false;
        crate::ast::visit::walk_toplevel(item, &mut |expr| {
            unsupported |= bypasses_hold(expr, names, initializer);
        });
        if unsupported
            || matches!(
                item,
                TopLevel::AsmFn(_) | TopLevel::BadFn(_) | TopLevel::IsrHandler(_)
            )
        {
            return Err("software hold could be observed or changed through an initializer, raw storage access, a spawned task, or assembly. Keep held variables private and initialize them with literals.".into());
        }
    }
    Ok(())
}

fn bypasses_hold(expr: &Expr, names: &BTreeSet<&str>, initializer: bool) -> bool {
    match expr {
        Expr::AddrOf(inner) | Expr::Reflect(inner, ..) => {
            matches!(inner.as_ref(), Expr::Identifier(name) if names.contains(name.as_str()))
        }
        Expr::Spawn { .. } => true,
        Expr::Identifier(name) => initializer && names.contains(name.as_str()),
        Expr::Call(name, args, _) if name == "Asm#" => {
            initializer || matches!(args.first(), Some(Expr::Quoted(mode)) if mode == b"raw")
        }
        Expr::Call(..) => initializer,
        Expr::MethodCall(..) => initializer,
        _ => false,
    }
}

fn is_initializer(item: &TopLevel) -> bool {
    match item {
        TopLevel::Statement(_) | TopLevel::Init(_) | TopLevel::Constant(_) => true,
        TopLevel::Export(export) => is_initializer(&export.inner),
        TopLevel::Fuzzed { item, .. } => is_initializer(item),
        _ => false,
    }
}

fn rewrite_item(
    item: &mut TopLevel,
    callables: &[HirCallable],
    context: &Body<'_>,
    initial: &Facts,
) -> Result<(), String> {
    let callable = match callables {
        [callable] => Some(callable),
        _ => None,
    };
    match item {
        TopLevel::Statement(stmt) => {
            if let Statement::Let { name, expr, .. } = stmt.as_mut() {
                if let Some(value) = initial.get(name) {
                    *expr = Some(Expr::Bool(*value));
                }
            }
        }
        TopLevel::Transaction(txn) => context.rewrite_callable(
            &txn.name,
            &txn.parameters,
            &txn.contract.pre_condition,
            &mut txn.body,
            callable,
        )?,
        TopLevel::Definition(def) | TopLevel::TypeDefOperator(def) => context.rewrite_callable(
            &def.name,
            &def.parameters,
            &Expr::Bool(true),
            &mut def.body,
            callable,
        )?,
        TopLevel::Export(export) => rewrite_item(&mut export.inner, callables, context, initial)?,
        TopLevel::Fuzzed { item, .. } => rewrite_item(item, &[], context, initial)?,
        TopLevel::TypeDef(def) => {
            for member in &def.body.members {
                reject_mentions(member, context.names)?;
            }
        }
        TopLevel::TestBlock(test) => {
            context.rewrite_callable(&test.domain, &[], &Expr::Bool(true), &mut test.body, None)?
        }
        TopLevel::Cell(_) | TopLevel::Obj(_) | TopLevel::Trait(_) | TopLevel::Impl(_) => {
            reject_mentions(item, context.names)?;
        }
        _ => {}
    }
    Ok(())
}

fn reject_mentions(item: &TopLevel, names: &BTreeSet<&str>) -> Result<(), String> {
    let mut mentioned = false;
    crate::ast::visit::walk_toplevel(item, &mut |expr| {
        mentioned |= matches!(expr, Expr::Identifier(name) if names.contains(name.as_str()));
    });
    if mentioned {
        return Err("software hold cannot yet track held variables through this declaration. Use direct assignments in a defn or node.".into());
    }
    Ok(())
}

struct Body<'a> {
    name: &'a str,
    laws: &'a [Law<'a>],
    names: &'a BTreeSet<&'a str>,
    shadowed: bool,
}

impl Body<'_> {
    fn rewrite_callable(
        &self,
        name: &str,
        params: &[(String, Type)],
        pre: &Expr,
        body: &mut Vec<Statement>,
        callable: Option<&HirCallable>,
    ) -> Result<(), String> {
        let fallback_body;
        let hir = if let Some(callable) = callable {
            callable.body.statements.as_slice()
        } else {
            fallback_body = lower_body_statements(body);
            &fallback_body
        };
        let fallback_pre;
        let pre = if let Some(contract) = callable
            .filter(|callable| callable.kind == super::program::HirCallableKind::Transaction)
            .and_then(|callable| callable.contract.as_ref())
        {
            &contract.pre
        } else {
            fallback_pre = super::lower::lower_standalone_expr(pre);
            &fallback_pre
        };
        let mut facts = Facts::new();
        let shadowed = params
            .iter()
            .any(|(param, _)| self.names.contains(param.as_str()));
        let context = Body {
            name,
            shadowed,
            ..*self
        };
        if !context.check_expr(pre)? && !shadowed {
            assume(pre, true, &mut facts);
        }
        facts.retain(|name, _| self.names.contains(name.as_str()));
        context.rewrite(body, hir, &mut facts)
    }

    fn rewrite(
        &self,
        body: &mut Vec<Statement>,
        hir: &[HirStmt],
        facts: &mut Facts,
    ) -> Result<(), String> {
        if body.len() != hir.len() {
            return Err(format!(
                "compiler error: HIR body does not match the source body of '{}'",
                self.name
            ));
        }
        let mut result = Vec::with_capacity(body.len());
        for (mut stmt, node) in std::mem::take(body).into_iter().zip(hir) {
            let inserts = self.step(&mut stmt, node, facts)?;
            result.push(stmt);
            result.extend(inserts);
        }
        *body = result;
        Ok(())
    }

    fn step(
        &self,
        stmt: &mut Statement,
        node: &HirStmt,
        facts: &mut Facts,
    ) -> Result<Vec<Statement>, String> {
        match (&mut *stmt, &node.kind) {
            (Statement::Guarded(_, body), S::Guarded(cond, nested)) => {
                if self.check_expr(cond)? {
                    facts.clear();
                }
                self.guarded(body, cond, nested, facts)?;
            }
            (Statement::Block(body), S::Block(nested)) => self.rewrite(body, nested, facts)?,
            (_, S::Assign(left, right)) => {
                if let Some(name) = identifier(left).filter(|name| self.names.contains(name)) {
                    let next = if self.check_expr(right)? {
                        facts.clear();
                        None
                    } else {
                        truth(right, facts)
                    };
                    return self.write(name, next, facts);
                }
                self.check_opaque_stmt(stmt, node, facts)?;
            }
            (_, S::Let { name, names, .. })
                if self.names.contains(name.as_str())
                    || names.iter().any(|name| self.names.contains(name.as_str())) =>
            {
                return Err(format!(
                    "'{}' shadows a software hold variable. Rename the local binding.",
                    self.name
                ));
            }
            _ => self.check_opaque_stmt(stmt, node, facts)?,
        }
        Ok(Vec::new())
    }

    fn guarded(
        &self,
        body: &mut Vec<Statement>,
        cond: &HirExpr,
        nested: &[HirStmt],
        facts: &mut Facts,
    ) -> Result<(), String> {
        let track = !self.shadowed && !may_change_state(cond);
        let before = if track { truth(cond, facts) } else { None };
        if before == Some(false) {
            return Ok(());
        }
        let mut taken = facts.clone();
        if track {
            assume(cond, true, &mut taken);
            taken.retain(|name, _| self.names.contains(name.as_str()));
        }
        self.rewrite(body, nested, &mut taken)?;
        if before == Some(true) {
            *facts = taken;
        } else {
            if track {
                assume(cond, false, facts);
            }
            facts.retain(|name, value| taken.get(name) == Some(value));
        }
        Ok(())
    }

    fn write(
        &self,
        name: &str,
        next: Option<bool>,
        facts: &mut Facts,
    ) -> Result<Vec<Statement>, String> {
        if self.shadowed {
            return Err(format!(
                "'{}' shadows a software hold variable with a parameter. Rename the parameter.",
                self.name
            ));
        }
        for law in self.laws.iter().filter(|law| law.target == name) {
            if next != Some(law.value) && law.active(facts) != Some(false) {
                let location = law
                    .span
                    .map_or_else(String::new, |span| format!(" (hold declaration at {span})"));
                return Err(format!(
                    "software hold requires '{name} = {}'{location}, but the write in '{}' can disagree while its guard holds. Assign the required value or prove the guard false at this write.",
                    law.value, self.name
                ));
            }
        }
        let previous = facts.remove(name);
        if let Some(value) = next {
            facts.insert(name.into(), value);
        }
        let mut inserts = Vec::new();
        for law in self
            .laws
            .iter()
            .filter(|law| law.operand.is_some_and(|(operand, _)| operand == name))
        {
            let Some((_, active_value)) = law.operand else {
                continue;
            };
            if previous == Some(active_value) || facts.get(law.target) == Some(&law.value) {
                continue;
            }
            match law.active(facts) {
                Some(true) => {
                    inserts.push(law.assignment());
                    facts.insert(law.target.into(), law.value);
                }
                Some(false) => {}
                None => {
                    let guard = super::to_ast::expr(law.guard)
                        .ok_or("could not lower software hold guard")?;
                    inserts.push(Statement::Guarded(guard, vec![law.assignment()]));
                    facts.remove(law.target);
                }
            }
        }
        Ok(inserts)
    }

    fn check_opaque_stmt(
        &self,
        stmt: &Statement,
        hir: &HirStmt,
        facts: &mut Facts,
    ) -> Result<(), String> {
        if self.writes_held(stmt) || contains_asm(stmt) {
            return Err(self.opaque_error());
        }
        let mut unsupported = false;
        super::walk::walk_stmt(hir, &mut |expr| {
            unsupported |= self.opaque_expr(expr);
            if effectful(expr) {
                facts.clear();
            }
        });
        if unsupported {
            return Err(self.opaque_error());
        }
        Ok(())
    }

    fn writes_held(&self, stmt: &Statement) -> bool {
        crate::backend::collect_assigned_identifiers(std::slice::from_ref(stmt))
            .iter()
            .any(|name| self.names.contains(name.as_str()))
    }

    fn check_expr(&self, expr: &HirExpr) -> Result<bool, String> {
        let mut unsupported = false;
        let mut effect = false;
        super::walk::walk_expr(expr, &mut |expr| {
            unsupported |= self.opaque_expr(expr);
            effect |= effectful(expr);
        });
        if unsupported {
            Err(self.opaque_error())
        } else {
            Ok(effect)
        }
    }

    fn opaque_expr(&self, expr: &HirExpr) -> bool {
        match &expr.kind {
            E::AddrOf(inner)
            | E::Reflect {
                receiver: inner, ..
            } => identifier(inner).is_some_and(|name| self.names.contains(name)),
            E::Block(body) => body.iter().any(|stmt| {
                let Some(ast) = super::to_ast::stmt(stmt) else {
                    return true;
                };
                contains_asm(&ast) || self.writes_held(&ast)
            }),
            E::MethodCall { receiver, .. } => {
                identifier(receiver).is_some_and(|name| self.names.contains(name))
            }
            _ => false,
        }
    }

    fn opaque_error(&self) -> String {
        format!(
            "software hold cannot track this write or indirect access in '{}'. Use direct assignment in a sequential body.",
            self.name
        )
    }
}

fn identifier(expr: &HirExpr) -> Option<&str> {
    match &expr.kind {
        E::Identifier(name) => Some(name),
        _ => None,
    }
}

fn literal(expr: &HirExpr) -> Option<bool> {
    match expr.kind {
        E::Literal(HirLiteral::Bool(value)) => Some(value),
        _ => None,
    }
}

fn boolean_test(expr: &HirExpr) -> Option<(&str, bool)> {
    match &expr.kind {
        E::Identifier(name) => Some((name, true)),
        E::Unary {
            op: UnaryOpKind::Not,
            inner,
        } => boolean_test(inner).map(|(name, value)| (name, !value)),
        E::Binary {
            op: op @ (Op::Eq | Op::Neq),
            left,
            right,
        } => {
            let (name, value) = identifier(left)
                .zip(literal(right))
                .or_else(|| identifier(right).zip(literal(left)))?;
            Some((name, value == (*op == Op::Eq)))
        }
        _ => None,
    }
}

fn truth(expr: &HirExpr, facts: &Facts) -> Option<bool> {
    if let Some((name, value)) = boolean_test(expr) {
        return facts.get(name).map(|known| *known == value);
    }
    match &expr.kind {
        E::Unary {
            op: UnaryOpKind::Not,
            inner,
        } => truth(inner, facts).map(|value| !value),
        E::Binary {
            op: op @ (Op::And | Op::Or),
            left,
            right,
        } => {
            let short = *op == Op::Or;
            match (truth(left, facts), truth(right, facts)) {
                (Some(a), Some(b)) => Some(if short { a || b } else { a && b }),
                (Some(value), _) | (_, Some(value)) if value == short => Some(short),
                _ => None,
            }
        }
        _ => literal(expr),
    }
}

fn assume(expr: &HirExpr, value: bool, facts: &mut Facts) {
    if let Some((name, expected)) = boolean_test(expr) {
        facts.insert(name.into(), value == expected);
        return;
    }
    match &expr.kind {
        E::Unary {
            op: UnaryOpKind::Not,
            inner,
        } => assume(inner, !value, facts),
        E::Binary { op, left, right } if (*op == Op::And && value) || (*op == Op::Or && !value) => {
            assume(left, value, facts);
            assume(right, value, facts);
        }
        _ => {}
    }
}

fn effectful(expr: &HirExpr) -> bool {
    matches!(
        expr.kind,
        E::Call { .. }
            | E::MethodCall { .. }
            | E::Spawn { .. }
            | E::Await(_)
            | E::PluginIntercept { .. }
            | E::Block(_)
            | E::Other(_)
    )
}

fn may_change_state(expr: &HirExpr) -> bool {
    let mut effect = false;
    super::walk::walk_expr(expr, &mut |expr| effect |= effectful(expr));
    effect
}

fn contains_asm(stmt: &Statement) -> bool {
    match stmt {
        Statement::InlineAsm { .. } => true,
        Statement::Guarded(_, body)
        | Statement::Block(body)
        | Statement::SyncBlock(body)
        | Statement::Defer(body)
        | Statement::Mutex(body)
        | Statement::Foreach { body, .. } => body.iter().any(contains_asm),
        Statement::Match { arms, .. } => arms.iter().any(|arm| arm.body.iter().any(contains_asm)),
        _ => false,
    }
}
