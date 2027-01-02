// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! H1 typing pass (A1, plan 2026-11-09-cast-via-typing-scoping.md).
//!
//! Best-effort HIR expression typing from facts the HIR already carries:
//! declared binding types, callable output lists, and intrinsic signatures.
//! Annotations are advisory — an unknown shape stays `None`, and codegen
//! continues to derive register types during emission. The first consumer is
//! explicit cast-path resolution (`Cast.via`), which needs the source type.

use super::expr::{HirExpr, HirExprKind};
use super::pattern::{HirPattern, HirPatternKind};
use super::program::HirProgram;
use super::program::HirTypeDefKind;
use super::stmt::{HirStmt, HirStmtKind};
use crate::ast::{BinaryOpKind, Type, UnaryOpKind};
use crate::casting::graph::CastingGraph;
use crate::type_universe::TypeUniverse;
use std::collections::HashMap;

mod session;
pub use session::TypingSession;

type Bindings = HashMap<String, Type>;

/// 2026-12-30: annotation and verification borrow their immutable program
/// bindings. Nested scopes borrow enclosing declarations until scope exit.
/// Revisit parent lookup if deep outer reads dominate local copying.
/// Retire this lookup when identifiers carry resolved lexical binding IDs.
pub(super) struct Env<'g> {
    parent: Option<&'g Env<'g>>,
    globals: &'g Bindings,
    locals: HashMap<String, Option<Type>>,
}

impl<'g> Env<'g> {
    pub(super) fn new(globals: &'g Bindings) -> Self {
        Self {
            globals,
            parent: None,
            locals: HashMap::new(),
        }
    }

    pub(super) fn child(&self) -> Env<'_> {
        Env {
            globals: self.globals,
            parent: if self.locals.is_empty() {
                self.parent
            } else {
                Some(self)
            },
            locals: HashMap::new(),
        }
    }

    /// 2026-12-30: compare a lone key directly to avoid rehashing an outer
    /// read at each single-binding scope. Retire with lexical binding IDs.
    fn local(&self, name: &str) -> Option<&Option<Type>> {
        if self.locals.len() == 1 {
            let (key, ty) = self.locals.iter().next()?;
            return (key == name).then_some(ty);
        }
        self.locals.get(name)
    }

    pub(super) fn get(&self, name: &str) -> Option<&Type> {
        let mut scope = self;
        loop {
            if let Some(local) = scope.local(name) {
                return local.as_ref();
            }
            let Some(parent) = scope.parent else {
                return self.globals.get(name);
            };
            scope = parent;
        }
    }

    /// An unknown local still shadows every enclosing binding of the same name.
    pub(super) fn bind(&mut self, name: &str, ty: Option<&Type>) {
        self.locals.insert(name.to_owned(), ty.cloned());
    }
}

type Returns = HashMap<String, Vec<Type>>;

#[derive(PartialEq)]
struct MethodResult {
    arity: usize,
    receiver: bool,
    result: Option<Type>,
}

/// Struct/object field tables for `Field`/`Index` typing (A2). Generic
/// parameter lists are kept so a `Box<T>` receiver substitutes at the use site.
pub(super) struct TypeFacts<'a> {
    universe: &'a TypeUniverse,
    pub(super) cast_parameters: Vec<String>,
    fields: HashMap<String, (Vec<String>, Vec<(String, Type)>)>,
    /// (owner, method) → declared result types by arity. `owner` is the type
    /// or trait that owns the member callable; a dyn receiver resolves through
    /// its trait owner.
    methods: HashMap<(String, String), Vec<MethodResult>>,
    /// Enum generic parameters and tuple-variant payload types by name.
    enums: HashMap<String, (Vec<String>, HashMap<String, Vec<Type>>)>,
}

pub(super) fn build_type_facts<'a>(
    program: &HirProgram,
    universe: &'a TypeUniverse,
) -> TypeFacts<'a> {
    let mut facts = TypeFacts {
        universe,
        cast_parameters: Vec::new(),
        fields: HashMap::new(),
        methods: HashMap::new(),
        enums: HashMap::new(),
    };
    for def in &program.type_defs {
        let fields = match &def.kind {
            HirTypeDefKind::Object { fields } | HirTypeDefKind::Struct { fields } => fields,
            HirTypeDefKind::Enum { variants } => {
                let table = variants
                    .iter()
                    .filter_map(|variant| match variant {
                        super::program::HirEnumVariant::Tuple(name, tys) => {
                            Some((name.clone(), tys.clone()))
                        }
                        _ => None,
                    })
                    .collect();
                facts
                    .enums
                    .insert(def.name.clone(), (def.type_params.clone(), table));
                continue;
            }
        };
        let table = fields
            .iter()
            .map(|f| (f.name.clone(), f.ty.clone()))
            .collect();
        facts
            .fields
            .insert(def.name.clone(), (def.type_params.clone(), table));
    }
    for callable in &program.callables {
        let Some(owner) = &callable.owner else {
            continue;
        };
        let outputs = declared_outputs(callable);
        let result = match outputs.as_slice() {
            [single] => Some(single.clone()),
            _ => None,
        };
        facts
            .methods
            .entry((owner.clone(), callable.name.clone()))
            .or_default()
            .push(MethodResult {
                arity: callable.params.len(),
                receiver: callable
                    .params
                    .first()
                    .is_some_and(|p| crate::typechecker::first_param_is_receiver(&p.ty, owner)),
                // A method's own parameters require separate inference.
                result: if callable.type_params.is_empty() && !callable.variadic {
                    result
                } else {
                    None
                },
            });
    }
    facts
}

/// Annotate expression types, then resolve explicit cast paths. Returns the
/// number of cast paths resolved.
pub fn annotate_types(
    program: &mut HirProgram,
    universe: &TypeUniverse,
    graph: &CastingGraph,
) -> usize {
    let inputs = TypingInputs::new(program, universe);
    for callable in &mut program.callables {
        inputs.annotate(callable);
    }
    inputs.finish(program, graph)
}

struct TypingInputs<'a> {
    returns: Returns,
    facts: TypeFacts<'a>,
    base: Bindings,
}

impl<'a> TypingInputs<'a> {
    fn new(program: &HirProgram, universe: &'a TypeUniverse) -> Self {
        Self {
            returns: collect_returns(program),
            facts: build_type_facts(program, universe),
            base: collect_binding_types(program),
        }
    }

    fn annotate(&self, callable: &mut super::program::HirCallable) {
        let Self {
            returns,
            facts,
            base,
        } = self;
        // 2026-12-21: cast resolution also visits contracts and program roots.
        // Type contracts before local bindings enter scope, and keep init locals
        // isolated until lexical binding IDs replace these environments.
        let mut env = seeded_env(base, callable, facts);
        if let Some(contract) = &mut callable.contract {
            annotate_contract(contract, &env, returns, facts);
        }
        annotate_stmts(&mut callable.body.statements, &mut env, returns, facts);
    }
    fn finish(&self, program: &mut HirProgram, graph: &CastingGraph) -> usize {
        let Self {
            returns,
            facts,
            base,
        } = self;
        let roots = Env::new(base);
        for g in &mut program.globals {
            if let Some(e) = &mut g.expr {
                annotate_expr(e, &roots, returns, facts);
                apply_list_context(e, &g.names, g.ty.as_ref());
            }
        }
        for (_, e) in &mut program.const_exprs {
            annotate_expr(e, &roots, returns, facts);
        }
        for init in &mut program.inits {
            if let Some(e) = &mut init.value {
                annotate_expr(e, &roots, returns, facts);
            }
            annotate_scoped(&mut init.body, &roots, returns, facts);
        }
        super::cast_paths::resolve_cast_paths(program, graph, facts.universe)
    }
}

fn annotate_contract(
    contract: &mut super::program::HirContract,
    env: &Env<'_>,
    returns: &Returns,
    facts: &TypeFacts,
) {
    let visit = |expr: &mut HirExpr| annotate_expr(expr, env, returns, facts);
    visit(&mut contract.pre);
    visit(&mut contract.post);
    if let Some(wd) = &mut contract.watchdog {
        visit(&mut wd.condition);
        wd.fallback.iter_mut().for_each(visit);
    }
}

/// Callable name → declared output types (single-output empty list handled
/// by the caller as unknown).
fn collect_returns(program: &HirProgram) -> Returns {
    program
        .callables
        .iter()
        .map(|c| (c.name.clone(), declared_outputs(c)))
        .collect()
}

/// The callable's result types: named outputs when present, else a single
/// arrow return. Unions/tuples stay untyped (no single result type).
fn declared_outputs(c: &super::program::HirCallable) -> Vec<Type> {
    if !c.output_list.is_empty() {
        return c.output_list.clone();
    }
    c.result.iter().cloned().collect()
}

/// Resolve slots after global bindings and before parameters, as in the
/// typechecker's member scope. Trait defaults and impls lack implicit slots.
pub(super) fn seeded_env<'g>(
    base: &'g Bindings,
    callable: &super::program::HirCallable,
    facts: &TypeFacts,
) -> Env<'g> {
    let mut env = Env::new(base);
    if !callable.is_impl_fn && !callable.trait_default {
        if let Some((_, fields)) = callable
            .owner
            .as_ref()
            .and_then(|owner| facts.fields.get(owner))
        {
            env.locals.extend(
                fields
                    .iter()
                    .map(|(name, ty)| (name.clone(), Some(ty.clone()))),
            );
        }
    }
    for param in &callable.params {
        env.bind(&param.name, Some(&param.ty));
    }
    env
}

/// Program-scope bindings: globals, constants, and inits.
pub(super) fn collect_binding_types(program: &HirProgram) -> Bindings {
    let mut env = Bindings::new();
    for g in &program.globals {
        if let Some(ty) = &g.ty {
            env.insert(g.name.clone(), ty.clone());
        }
    }
    for (name, ty) in &program.const_types {
        env.insert(name.clone(), ty.clone());
    }
    env
}

fn annotate_stmts(stmts: &mut [HirStmt], env: &mut Env<'_>, returns: &Returns, facts: &TypeFacts) {
    for stmt in stmts {
        annotate_stmt(stmt, env, returns, facts);
    }
}

/// Annotate a nested scope while borrowing enclosing locals (shadowing
/// stays local to the block).
fn annotate_scoped(stmts: &mut [HirStmt], env: &Env<'_>, returns: &Returns, facts: &TypeFacts) {
    let mut scoped = env.child();
    annotate_stmts(stmts, &mut scoped, returns, facts);
}

// 2026-12-31: a checked single binding supplies the construction type,
// including for an empty list. Never carry the previous revision's type
// through reannotation. Retire when lowering carries typed initializers.
fn apply_list_context(expr: &mut HirExpr, names: &[String], ty: Option<&Type>) {
    if names.len() <= 1 && matches!(expr.kind, HirExprKind::List(_)) {
        expr.ty = ty.cloned();
    }
}

fn annotate_stmt(stmt: &mut HirStmt, env: &mut Env<'_>, returns: &Returns, facts: &TypeFacts) {
    match &mut stmt.kind {
        HirStmtKind::Let {
            name,
            names,
            ty,
            expr,
            ..
        } => {
            if let Some(expr) = expr {
                annotate_expr(expr, env, returns, facts);
                apply_list_context(expr, names, ty.as_ref());
            }
            bind_let(env, name, names, ty.as_ref(), expr.as_ref());
        }
        HirStmtKind::Assign(lhs, rhs) | HirStmtKind::Open(lhs, rhs) => {
            annotate_expr(lhs, env, returns, facts);
            annotate_expr(rhs, env, returns, facts);
        }
        HirStmtKind::ArrowAssign { target, value, .. } => {
            if let Some(target) = target {
                annotate_expr(target, env, returns, facts);
            }
            annotate_expr(value, env, returns, facts);
        }
        HirStmtKind::Term(e) | HirStmtKind::EndProgram(e) | HirStmtKind::Rollback(e) => {
            if let Some(e) = e {
                annotate_expr(e, env, returns, facts);
            }
        }
        HirStmtKind::Tail(e)
        | HirStmtKind::Expression(e)
        | HirStmtKind::Gate(e)
        | HirStmtKind::Wait(e)
        | HirStmtKind::Check(e) => annotate_expr(e, env, returns, facts),
        HirStmtKind::Guarded(cond, body) => {
            annotate_expr(cond, env, returns, facts);
            annotate_scoped(body, env, returns, facts);
        }
        HirStmtKind::Block(body)
        | HirStmtKind::SyncBlock(body)
        | HirStmtKind::Defer(body)
        | HirStmtKind::Mutex(body) => annotate_scoped(body, env, returns, facts),
        HirStmtKind::Foreach {
            item, list, body, ..
        } => {
            annotate_expr(list, env, returns, facts);
            let mut scoped = foreach_env(env, item, list);
            annotate_stmts(body, &mut scoped, returns, facts);
        }
        HirStmtKind::Match { expr, arms } => {
            annotate_expr(expr, env, returns, facts);
            for arm in arms {
                arm.patterns
                    .iter_mut()
                    .for_each(|pattern| annotate_pattern(pattern, env, returns, facts));
                let mut arm_env = arm_env(env, &arm.patterns, expr.ty.as_ref(), facts);
                annotate_stmts(&mut arm.body, &mut arm_env, returns, facts);
            }
        }
        HirStmtKind::TrgBinding { instance, .. } => annotate_expr(instance, env, returns, facts),
        _ => {}
    }
}

/// 2026-12-21: range lowering always binds the Int element. Other
/// iterables need their At/Current result before we can type the binding.
pub(super) fn foreach_env<'g>(env: &'g Env<'_>, item: &str, list: &HirExpr) -> Env<'g> {
    let mut scoped = env.child();
    let ty = matches!(list.kind, HirExprKind::Range { .. }).then(Type::int);
    scoped.bind(item, ty.as_ref());
    scoped
}

fn annotate_pattern(pattern: &mut HirPattern, env: &Env<'_>, returns: &Returns, facts: &TypeFacts) {
    use HirPatternKind::*;
    // Range endpoints are evaluated before any arm bindings exist.
    match &mut pattern.kind {
        Literal(v) => {
            annotate_expr(v, env, returns, facts);
        }
        Range(a, b) | RangeInclusive(a, b) => {
            annotate_expr(a, env, returns, facts);
            annotate_expr(b, env, returns, facts);
        }
        Tuple(children) | Multi(children) | EnumVariant(_, children) => {
            for child in children {
                annotate_pattern(child, env, returns, facts);
            }
        }
        Binding(_) | TypedBinding(_, _) | Wildcard => {}
    }
}

fn annotate_expr(expr: &mut HirExpr, env: &Env<'_>, returns: &Returns, facts: &TypeFacts) {
    let ty = match &mut expr.kind {
        HirExprKind::Identifier(name) => env.get(name).cloned(),
        HirExprKind::Binary { op, left, right } => {
            annotate_expr(left, env, returns, facts);
            annotate_expr(right, env, returns, facts);
            binary_type(*op, left.ty.as_ref(), right.ty.as_ref(), facts)
        }
        HirExprKind::Unary { op, inner } => {
            annotate_expr(inner, env, returns, facts);
            unary_type(*op, inner.ty.as_ref())
        }
        HirExprKind::Call { callee, args, .. } => {
            for arg in args.iter_mut() {
                annotate_expr(arg, env, returns, facts);
            }
            call_type(callee, returns, args)
        }
        HirExprKind::Cast { inner, to, via } => {
            // Re-annotation follows the current scope, including specialization.
            *via = None;
            annotate_expr(inner, env, returns, facts);
            Some(to.clone())
        }
        HirExprKind::Field { receiver, name } => {
            annotate_expr(receiver, env, returns, facts);
            field_type(facts, receiver.ty.as_ref(), name)
        }
        HirExprKind::MethodCall {
            receiver,
            name,
            args,
            ..
        } => {
            annotate_expr(receiver, env, returns, facts);
            for arg in args.iter_mut() {
                annotate_expr(arg, env, returns, facts);
            }
            method_type(facts, receiver.ty.as_ref(), name, args.len())
        }
        HirExprKind::Reflect { receiver, .. } => {
            annotate_expr(receiver, env, returns, facts);
            // Every reflection form materializes an i64 category/size/count
            // value at emission (Length/Ptr/Size/Alignment/Bytes/Element/Type).
            Some(Type::int())
        }
        HirExprKind::Slice {
            array,
            start,
            end,
            stride,
        } => {
            annotate_expr(array, env, returns, facts);
            for opt in [start, end, stride].into_iter().flatten() {
                annotate_expr(opt, env, returns, facts);
            }
            // 2026-12-21: match source slice inference. A vector gather
            // produces a new collection, never the original fixed extent.
            match array.ty.as_ref() {
                Some(Type::Vector(_, _)) => None,
                ty => ty.cloned(),
            }
        }
        HirExprKind::Tuple(items) => {
            for item in items.iter_mut() {
                annotate_expr(item, env, returns, facts);
            }
            items
                .iter()
                .map(|item| item.ty.clone())
                .collect::<Option<Vec<_>>>()
                .map(Type::Tuple)
        }
        HirExprKind::Index(a, b) => {
            annotate_expr(a, env, returns, facts);
            annotate_expr(b, env, returns, facts);
            index_type(a.ty.as_ref(), b.ty.as_ref(), facts.universe)
        }
        HirExprKind::Match { scrutinee, arms } => {
            annotate_match(scrutinee, arms, env, returns, facts);
            branch_result(&expr.kind).cloned()
        }
        HirExprKind::UnitLiteral { .. } => None,
        // 2026-12-23: an unsuffixed float literal is binary32 by default.
        // Keeping the type here lets downstream HIR consumers (and the
        // binary promotion below) see the same default the typechecker and
        // emitters use.
        HirExprKind::Literal(super::expr::HirLiteral::Float(_)) => {
            expr.ty.clone().or(Some(Type::float()))
        }
        HirExprKind::Literal(_) | HirExprKind::Other(_) => expr.ty.clone(),
        other => annotate_container(other, env, returns, facts),
    };
    expr.ty = ty;
}

/// 2026-12-22: a cast consuming a conditional needs a source type on
/// every arm. Until coercions are explicit, only propagate exact agreement.
pub(super) fn branch_result(kind: &HirExprKind) -> Option<&Type> {
    match kind {
        HirExprKind::If {
            then_branch,
            else_branch: Some(other),
            ..
        } => {
            let ty = then_branch.ty.as_ref()?;
            (other.ty.as_ref() == Some(ty)).then_some(ty)
        }
        HirExprKind::Match { arms, .. } => {
            let ty = arms.first()?.body.ty.as_ref()?;
            arms.iter()
                .all(|arm| arm.body.ty.as_ref() == Some(ty))
                .then_some(ty)
        }
        _ => None,
    }
}

fn annotate_match(
    scrutinee: &mut HirExpr,
    arms: &mut [super::expr::HirMatchArm],
    env: &Env<'_>,
    returns: &Returns,
    facts: &TypeFacts,
) {
    annotate_expr(scrutinee, env, returns, facts);
    for arm in arms {
        annotate_pattern(&mut arm.pattern, env, returns, facts);
        let arm_env = arm_env(
            env,
            std::slice::from_ref(&arm.pattern),
            scrutinee.ty.as_ref(),
            facts,
        );
        if let Some(guard) = &mut arm.guard {
            annotate_expr(guard, &arm_env, returns, facts);
        }
        annotate_expr(&mut arm.body, &arm_env, returns, facts);
    }
}

/// Container/structural expression kinds: annotate children, derive a type
/// only where it is unambiguous.
fn annotate_container(
    kind: &mut HirExprKind,
    env: &Env<'_>,
    returns: &Returns,
    facts: &TypeFacts,
) -> Option<Type> {
    match kind {
        HirExprKind::Range { start, end, .. } => {
            annotate_expr(start, env, returns, facts);
            annotate_expr(end, env, returns, facts);
            None
        }
        HirExprKind::Spawn { args, .. } => {
            for arg in args {
                annotate_expr(arg, env, returns, facts);
            }
            None
        }
        HirExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            annotate_expr(condition, env, returns, facts);
            annotate_expr(then_branch, env, returns, facts);
            if let Some(e) = else_branch {
                annotate_expr(e, env, returns, facts);
            }
            branch_result(kind).cloned()
        }
        HirExprKind::Lambda { params, body } => {
            let mut scoped = env.child();
            for param in params {
                scoped.bind(param, None);
            }
            annotate_expr(body, &scoped, returns, facts);
            None
        }
        HirExprKind::IsType { inner, .. } => {
            annotate_expr(inner, env, returns, facts);
            Some(Type::bool_())
        }
        HirExprKind::Deref(inner)
        | HirExprKind::AddrOf(inner)
        | HirExprKind::Consume(inner)
        | HirExprKind::Await(inner) => {
            annotate_expr(inner, env, returns, facts);
            None
        }
        HirExprKind::List(items) => {
            for item in items {
                annotate_expr(item, env, returns, facts);
            }
            None
        }
        HirExprKind::PluginIntercept { args, receiver, .. } => {
            if let Some(receiver) = receiver {
                annotate_expr(receiver, env, returns, facts);
            }
            for arg in args {
                annotate_expr(arg, env, returns, facts);
            }
            None
        }
        HirExprKind::StructLiteral { fields, specs, .. } => {
            for (_, e) in fields.iter_mut().chain(specs.iter_mut()) {
                annotate_expr(e, env, returns, facts);
            }
            None
        }
        HirExprKind::Block(stmts) => {
            annotate_scoped(stmts, env, returns, facts);
            None
        }
        _ => None,
    }
}

/// An unknown binding still hides any older declaration of the same name.
pub(super) fn bind_let(
    env: &mut Env<'_>,
    name: &str,
    names: &[String],
    declared: Option<&Type>,
    expr: Option<&HirExpr>,
) {
    if names.len() <= 1 {
        env.bind(name, declared);
        return;
    }
    let elements = declared
        .or_else(|| expr?.ty.as_ref())
        .and_then(exact_tuple)
        .filter(|types| types.len() == names.len());
    for (index, name) in names.iter().enumerate() {
        env.bind(name, elements.map(|types| &types[index]));
    }
}

pub(super) fn arm_env<'g>(
    env: &'g Env<'_>,
    patterns: &[HirPattern],
    ty: Option<&Type>,
    facts: &TypeFacts,
) -> Env<'g> {
    let mut scoped = env.child();
    for (name, ty) in alternatives(patterns, ty, facts) {
        scoped.bind(&name, ty.as_ref());
    }
    scoped
}

fn exact_tuple(ty: &Type) -> Option<&[Type]> {
    match ty {
        Type::Tuple(elems) => Some(elems),
        _ => None,
    }
}

fn enum_tuple_payload(
    facts: &TypeFacts,
    scrutinee: Option<&Type>,
    variant: &str,
) -> Option<Vec<Type>> {
    let (base, args) = match scrutinee? {
        Type::Custom(name) => (name.as_str(), &[][..]),
        Type::Applied(name, args) => (name.as_str(), args.as_slice()),
        _ => return None,
    };
    let (params, variants) = facts.enums.get(base)?;
    let payload = variants.get(variant)?;
    if params.is_empty() {
        return Some(payload.clone());
    }
    if params.len() != args.len() {
        return None;
    }
    let subst: HashMap<String, Type> = params.iter().cloned().zip(args.iter().cloned()).collect();
    Some(
        payload
            .iter()
            .map(|ty| crate::typechecker::substitute_type(ty, &subst))
            .collect(),
    )
}

fn pattern_bindings(
    pattern: &HirPattern,
    scrutinee: Option<&Type>,
    facts: &TypeFacts,
) -> Vec<(String, Option<Type>)> {
    match &pattern.kind {
        HirPatternKind::Binding(name) => vec![(name.clone(), scrutinee.cloned())],
        HirPatternKind::TypedBinding(name, ty) => vec![(name.clone(), Some(ty.clone()))],
        HirPatternKind::Tuple(parts) => project(parts, scrutinee.and_then(exact_tuple), facts),
        HirPatternKind::EnumVariant(name, parts) => {
            let payload = enum_tuple_payload(facts, scrutinee, name);
            project(parts, payload.as_deref(), facts)
        }
        HirPatternKind::Multi(parts) => alternatives(parts, scrutinee, facts),
        _ => Vec::new(),
    }
}

fn project(
    parts: &[HirPattern],
    types: Option<&[Type]>,
    facts: &TypeFacts,
) -> Vec<(String, Option<Type>)> {
    let exact = types.filter(|types| types.len() == parts.len());
    parts
        .iter()
        .enumerate()
        .flat_map(|(i, p)| pattern_bindings(p, exact.map(|ts| &ts[i]), facts))
        .collect()
}

/// Only facts shared by every alternative may reach the arm guard and body.
fn alternatives(
    patterns: &[HirPattern],
    ty: Option<&Type>,
    facts: &TypeFacts,
) -> Vec<(String, Option<Type>)> {
    if let [single] = patterns {
        return pattern_bindings(single, ty, facts);
    }
    let groups: Vec<_> = patterns
        .iter()
        .map(|p| pattern_bindings(p, ty, facts))
        .collect();
    let mut names: Vec<_> = groups
        .iter()
        .flatten()
        .map(|(name, _)| name.clone())
        .collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .map(|name| {
            let mut types = groups.iter().map(|group| {
                group
                    .iter()
                    .find(|(n, _)| n == &name)
                    .and_then(|(_, ty)| ty.as_ref())
            });
            let first = types.next().flatten();
            let agreed = first.filter(|ty| types.all(|next| next == Some(*ty)));
            (name, agreed.cloned())
        })
        .collect()
}

/// `receiver.field` for a struct/object receiver, substituting generic args.
fn field_type(facts: &TypeFacts, receiver: Option<&Type>, name: &str) -> Option<Type> {
    let (base, args) = match receiver? {
        Type::Custom(n) => (n.as_str(), &[][..]),
        Type::Applied(n, a) => (n.as_str(), a.as_slice()),
        _ => return None,
    };
    let (params, fields) = facts.fields.get(base)?;
    let declared = fields.iter().find(|(f, _)| f == name)?.1.clone();
    if params.is_empty() {
        return Some(declared);
    }
    let subst: HashMap<String, Type> = params.iter().cloned().zip(args.iter().cloned()).collect();
    Some(crate::typechecker::substitute_type(&declared, &subst))
}

/// Element type of an indexable container when it is statically known.
fn index_type(
    container: Option<&Type>,
    index: Option<&Type>,
    universe: &TypeUniverse,
) -> Option<Type> {
    // A mask can select a collection. Only project a scalar index here.
    if !matches!(index?, Type::Custom(_) | Type::IndexIn(..) | Type::Bits(_)) {
        return None;
    }
    match container? {
        ty @ Type::Custom(_)
            if crate::type_universe::protocol_category(universe, ty).as_deref()
                == Some("String") =>
        {
            Some(Type::int())
        }
        Type::Applied(_, args) => args.first().cloned(),
        Type::Ptr(inner) | Type::PtrConst(inner) => Some((**inner).clone()),
        Type::Vector(inner, dims) if dims.len() > 1 => {
            Some(Type::Vector(inner.clone(), dims[1..].to_vec()))
        }
        Type::Slice { element, .. } => Some((**element).clone()),
        Type::Vector(inner, _) => Some((**inner).clone()),
        _ => None,
    }
}

/// Base type/trait name of a receiver: `Custom`, `Applied`, or the trait
/// inside `Dyn` (generic args do not affect member-owner lookup).
fn receiver_base(receiver: Option<&Type>) -> Option<&str> {
    match receiver? {
        Type::Custom(n) | Type::Applied(n, _) => Some(n),
        Type::Dyn(inner) => receiver_base(Some(inner)),
        _ => None,
    }
}

/// `receiver.method(args)` result type from the owning member callable with
/// matching arity. Ambiguous arities with differing results stay untyped.
pub(super) fn method_type(
    facts: &TypeFacts,
    receiver: Option<&Type>,
    name: &str,
    argc: usize,
) -> Option<Type> {
    // 2026-12-21: a declared member wins. Only a fixed intrinsic signature
    // can supply a missing result, never a guess based on the receiver.
    let Some(base) = receiver_base(receiver) else {
        return receiver.and_then(|_| fixed_method_result(name));
    };
    // 2026-12-31: declared_member and checked dispatch strip the suffix
    // for owner lookup. Keep the written name for intrinsic fallback until
    // the final revision carries checked dispatch directly.
    let lookup = name.trim_end_matches('#');
    let Some(candidates) = facts.methods.get(&(base.to_string(), lookup.to_string())) else {
        return fixed_method_result(name);
    };

    // 2026-12-31: the omitted parameter must be a possible receiver.
    // Preserve the implicit reading when the written arity already fits.
    // Replace candidate agreement when HIR carries resolved call identity.
    let mut results = candidates
        .iter()
        .filter(|m| m.arity == argc || (m.receiver && m.arity.checked_sub(1) == Some(argc)))
        .map(|m| m.result.as_ref());
    let first = results.next()??;
    if !results.all(|other| other == Some(first)) {
        return None;
    }
    let Some((params, _)) = facts.fields.get(base) else {
        return Some(first.clone());
    };
    if params.is_empty() {
        return Some(first.clone());
    }
    let Type::Applied(_, args) = receiver? else {
        return None;
    };
    if args.len() != params.len() {
        return None;
    }
    let subst = params.iter().cloned().zip(args.iter().cloned()).collect();
    Some(crate::typechecker::substitute_type(first, &subst))
}

fn fixed_method_result(name: &str) -> Option<Type> {
    use crate::intrinsic_signatures::{ReturnKind, get_intrinsic_signature};
    match get_intrinsic_signature(name)?.return_kind {
        ReturnKind::Native(name) if name != "Void" => Some(Type::Custom(name.into())),

        _ => None,
    }
}

fn binary_type(
    op: BinaryOpKind,
    left: Option<&Type>,
    right: Option<&Type>,
    facts: &TypeFacts,
) -> Option<Type> {
    match op {
        BinaryOpKind::Eq
        | BinaryOpKind::Neq
        | BinaryOpKind::Lt
        | BinaryOpKind::Gt
        | BinaryOpKind::Le
        | BinaryOpKind::Ge
        | BinaryOpKind::And
        | BinaryOpKind::Or => Some(Type::bool_()),
        // 2027-01-02 (#348): the string Add rewrite must retain its result
        // through checked lowering. Leave heterogeneous and variant operators
        // unresolved until HIR carries the selected binding directly.
        BinaryOpKind::Concat => {
            let lhs = left?;
            let binding =
                crate::type_universe::operators::get_operator_intrinsic(facts.universe, "++", lhs)?;
            (lhs == right? && matches!(lhs, Type::Custom(_))
                && matches!(binding, crate::ast::OpBinding::Intrinsic(name) if name == "StringConcat#"))
                .then(|| lhs.clone())
        }
        BinaryOpKind::Add
        | BinaryOpKind::Sub
        | BinaryOpKind::Mul
        | BinaryOpKind::Div
        | BinaryOpKind::Mod => {
            // Checked arithmetic returns the canonical left operand, including
            // floating-point refinements. A missing input still blocks
            // inference. 2026-12-23: when both operands are Float-category,
            // the wider variant wins (matching the typechecker and backend).
            let left = facts.universe.canonical_alias(left?);
            let right = facts.universe.canonical_alias(right?);
            match (hir_float_bits(facts, &left), hir_float_bits(facts, &right)) {
                (Some(lb), Some(rb)) if lb != rb => Some(if lb > rb { left } else { right }),
                _ => Some(left),
            }
        }
        _ => None,
    }
}

/// The pointee type of a one-argument typed-pointer call, if that is the
/// shape. Shared by the smart `Load#` and `VolatileLoad#` HIR annotations so
/// they match the typechecker's results.
fn typed_pointer_pointee(args: &[HirExpr]) -> Option<Type> {
    if args.len() != 1 {
        return None;
    }
    match args.first()?.ty.as_ref()? {
        Type::Ptr(inner) | Type::PtrConst(inner) => Some((**inner).clone()),
        _ => None,
    }
}

/// 2026-12-23: storage width of a Float-category type from the universe
/// metadata. Used only to pick the wider operand of a HIR binary expression.
fn hir_float_bits(facts: &TypeFacts<'_>, ty: &Type) -> Option<u64> {
    let rt = facts.universe.get(ty.universe_key()?)?;
    if !rt.properties.contains_key("Cast.Float") {
        return None;
    }
    rt.properties
        .iter()
        .find_map(|(k, v)| match (k.as_str(), v) {
            ("bits", crate::ast::PropertyValue::Int(n))
            | ("maxbits", crate::ast::PropertyValue::Int(n)) => Some(*n as u64),
            _ => None,
        })
        .or(Some(rt.max_bits))
}

fn unary_type(op: UnaryOpKind, inner: Option<&Type>) -> Option<Type> {
    match op {
        UnaryOpKind::Not => Some(Type::bool_()),
        UnaryOpKind::Neg | UnaryOpKind::BitNot => inner.cloned(),
    }
}

fn call_type(callee: &str, returns: &Returns, args: &[HirExpr]) -> Option<Type> {
    if let Some(outputs) = returns.get(callee) {
        if let [single] = outputs.as_slice() {
            return Some(single.clone());
        }
    }
    // 2026-12-18 (#310): mirror the smart Load# return type so HIR consumers
    // (cast-path resolution and loop planning) see the same pointee type the
    // typechecker admitted. Explicit-width calls remain raw Int loads.
    if callee == "Load#" || callee == "VolatileLoad#" {
        return Some(typed_pointer_pointee(args).unwrap_or_else(Type::int));
    }
    // Typechecker pointer arithmetic returns its first operand's type; HIR
    // mirror it so `Load#(PtrAdd#(p, n))` sees the typed pointer.
    if matches!(callee, "PtrAdd#" | "PtrSub#") {
        return args.first().and_then(|arg| arg.ty.clone());
    }
    match crate::intrinsic_signatures::get_intrinsic_signature(callee) {
        Some(sig) => match sig.return_kind {
            crate::intrinsic_signatures::ReturnKind::Native(name) if name != "Void" => {
                Some(Type::Custom(name.to_string()))
            }
            crate::intrinsic_signatures::ReturnKind::FirstArgument => {
                args.first().and_then(|arg| arg.ty.clone())
            }
            crate::intrinsic_signatures::ReturnKind::Exact(ty) => Some(ty),
            _ => None,
        },
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::expr::HirExprKind;
    use crate::hir::lower_program;
    use crate::hir::program::HirCallable;

    fn parse(src: &str) -> Vec<crate::ast::TopLevel> {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        parser.parse_program().expect("parse")
    }

    fn annotated(src: &str) -> (HirProgram, usize) {
        let mut program = lower_program(&parse(src));
        let universe = TypeUniverse::new();
        let graph = CastingGraph::new();
        let resolved = annotate_types(&mut program, &universe, &graph);
        (program, resolved)
    }

    fn body_of<'a>(program: &'a HirProgram, name: &str) -> &'a HirCallable {
        program
            .callables
            .iter()
            .find(|c| c.name == name)
            .expect("callable")
    }

    #[test]
    fn list_initializer_recomputes_its_declared_context() {
        let (mut program, _) = annotated(
            "let entries: List<Int> = [2]; defn f() -> Int { let rows: List<Int> = []; term 0; };",
        );
        let global = &program.globals[0];
        assert!(global.ty.is_some());
        assert_eq!(global.expr.as_ref().unwrap().ty, global.ty);
        crate::hir::verify::verify_typed(&program, &TypeUniverse::new(), &CastingGraph::new())
            .unwrap();
        let read = |program: &HirProgram| {
            let HirStmtKind::Let {
                expr: Some(expr),
                ty,
                ..
            } = &body_of(program, "f").body.statements[0].kind
            else {
                panic!("expected a list initializer")
            };
            assert!(matches!(expr.kind, HirExprKind::List(_)));
            assert_eq!(expr.ty, *ty);
        };
        read(&program);
        let callable = program
            .callables
            .iter_mut()
            .find(|c| c.name == "f")
            .unwrap();
        let HirStmtKind::Let { ty, .. } = &mut callable.body.statements[0].kind else {
            panic!("expected a binding")
        };
        assert!(ty.take().is_some());
        let stale =
            crate::hir::verify::verify_typed(&program, &TypeUniverse::new(), &CastingGraph::new())
                .unwrap_err();
        assert!(stale.contains("list initializer"), "{stale}");
        annotate_types(&mut program, &TypeUniverse::new(), &CastingGraph::new());
        read(&program);
    }

    #[test]
    fn identifiers_get_declared_types_and_cast_paths_resolve() {
        let (program, resolved) =
            annotated("defn f(x: Int) -> Float { let y: Int = x; term y as Float; };");
        assert_eq!(resolved, 1, "identifier-source cast must resolve");
        let body = body_of(&program, "f");
        let HirStmtKind::Term(Some(cast)) = &body.body.statements[1].kind else {
            panic!("term cast expected");
        };
        let HirExprKind::Cast { inner, via, .. } = &cast.kind else {
            panic!("cast expected");
        };
        assert_eq!(inner.ty, Some(Type::int()));
        assert!(via.as_ref().is_some_and(|p| !p.is_empty()));
    }

    #[test]
    fn rewritten_concat_requires_matching_text_operands() {
        let universe = TypeUniverse::new();
        let program = lower_program(&parse("defn keep(s: String) -> String { term s; };"));
        let facts = build_type_facts(&program, &universe);
        let text = Type::string();
        let integer = Type::int();
        let result = |l, r| binary_type(BinaryOpKind::Concat, l, r, &facts);
        assert_eq!(result(Some(&text), Some(&text)), Some(text.clone()));
        assert_eq!(result(Some(&text), None), None);
        assert_eq!(result(Some(&text), Some(&integer)), None);
        assert_eq!(result(Some(&integer), Some(&integer)), None);
    }

    #[test]
    fn binary_and_call_types_are_derived() {
        let (program, _) = annotated(
            "defn g(a: Int, b: Int) -> Int { term a + b; };\n\
             defn h(a: Int, b: Int) -> Int { term g(a, b) + 1; };",
        );
        let g = body_of(&program, "g");
        let HirStmtKind::Term(Some(add)) = &g.body.statements[0].kind else {
            panic!("term expected");
        };
        assert_eq!(add.ty, Some(Type::int()));
        let h = body_of(&program, "h");
        let HirStmtKind::Term(Some(add)) = &h.body.statements[0].kind else {
            panic!("term expected");
        };
        let HirExprKind::Binary { left, .. } = &add.kind else {
            panic!("binary expected");
        };
        assert_eq!(
            left.ty,
            Some(Type::int()),
            "call result type from output_list"
        );
    }

    #[test]
    fn inferred_intrinsic_calls_use_argument_types() {
        let (program, resolved) = annotated(
            "defn f(x: Int, n: Int) -> Float { term RotateLeft#(x, n) as Float; }; defn g(x: Float, y: Float) -> Float { term Add#(x, y); };",
        );
        assert_eq!(resolved, 1, "inferred intrinsic result must resolve casts");
        let f = body_of(&program, "f");
        let HirStmtKind::Term(Some(cast)) = &f.body.statements[0].kind else {
            panic!("term cast expected");
        };
        let HirExprKind::Cast { inner, .. } = &cast.kind else {
            panic!("cast expected");
        };
        assert_eq!(inner.ty, Some(Type::int()));
        let g = body_of(&program, "g");
        let HirStmtKind::Term(Some(call)) = &g.body.statements[0].kind else {
            panic!("term call expected");
        };
        assert_eq!(call.ty, Some(Type::float()));
    }

    #[test]
    fn inferred_operations_do_not_all_preserve_the_receiver() {
        let returns = Returns::default();
        for name in ["CallPtr#", "Eq#", "At#"] {
            let (program, _) = annotated("defn f(x: Int) -> Int { term x; };");
            let HirStmtKind::Term(Some(arg)) = &program.callables[0].body.statements[0].kind else {
                panic!("expected typed argument")
            };
            assert!(arg.ty.is_some());
            assert_eq!(call_type(name, &returns, std::slice::from_ref(arg)), None);
        }
        assert_eq!(fixed_method_result("Count#"), Some(Type::int()));
        assert_eq!(fixed_method_result("At#"), None);
    }

    #[test]
    fn comparisons_are_bool() {
        let (program, _) = annotated("defn f(a: Int, b: Int) -> Bool { term a < b; };");
        let f = body_of(&program, "f");
        let HirStmtKind::Term(Some(cmp)) = &f.body.statements[0].kind else {
            panic!("term expected");
        };
        assert_eq!(cmp.ty, Some(Type::bool_()));
    }

    fn collect_typed(program: &mut HirProgram) -> Vec<(String, Option<Type>)> {
        let mut out = Vec::new();
        for callable in &mut program.callables {
            let mut collect = |e: &mut HirExpr| match &e.kind {
                HirExprKind::Field { name, .. } => {
                    out.push((format!("field:{name}"), e.ty.clone()))
                }
                HirExprKind::Index(..) => out.push(("index".to_string(), e.ty.clone())),
                HirExprKind::MethodCall { .. } => out.push(("method".to_string(), e.ty.clone())),
                HirExprKind::Reflect { .. } => out.push(("reflect".to_string(), e.ty.clone())),
                _ => {}
            };
            crate::hir::walk::walk_body_mut(&mut callable.body.statements, &mut collect);
        }
        out
    }

    #[test]
    fn struct_fields_and_index_get_types() {
        let (mut program, _) = annotated(
            "struct Point { x: Float; y: Int; };\n             defn f(p: Point, xs: List<Int>) -> Float { let i: Int = p.y; term p.x + (xs[0] as Float); };",
        );
        let typed = collect_typed(&mut program);
        assert!(
            typed
                .iter()
                .any(|(n, t)| n == "field:x" && *t == Some(Type::float())),
            "{typed:?}"
        );
        assert!(
            typed
                .iter()
                .any(|(n, t)| n == "field:y" && *t == Some(Type::int())),
            "{typed:?}"
        );
        assert!(
            typed
                .iter()
                .any(|(n, t)| n == "index" && *t == Some(Type::int())),
            "{typed:?}"
        );
    }

    #[test]
    fn generic_field_types_substitute() {
        let (mut program, _) = annotated(
            "struct Holder<T> { value: T; };\n             defn f(h: Holder<Int>) -> Int { term h.value; };",
        );
        let typed = collect_typed(&mut program);
        assert!(
            typed
                .iter()
                .any(|(n, t)| n == "field:value" && *t == Some(Type::int())),
            "{typed:?}"
        );
    }

    #[test]
    fn cast_path_resolves_through_a_field_source() {
        let (program, resolved) = annotated(
            "struct Point { x: Int; };\n             defn f(p: Point) -> Float { term p.x as Float; };",
        );
        assert_eq!(resolved, 1, "field-source cast must resolve its lanes");
        let _ = program;
    }

    #[test]
    fn declared_member_precedes_fixed_intrinsic_on_each_revision() {
        let source = "obj Box { defn Count() -> Bool {term true;}; };
                      defn read(b: Box) -> Bool {term b.Count#();};";
        let (mut program, _) = annotated(source);
        let typed = collect_typed(&mut program);
        assert!(typed.contains(&("method".to_string(), Some(Type::bool_()))));
        let universe = TypeUniverse::new();
        let graph = CastingGraph::new();
        crate::hir::verify::verify_typed(&program, &universe, &graph).unwrap();
        let declared = program
            .callables
            .iter_mut()
            .find(|f| f.name == "Count")
            .unwrap();
        declared.name = "other".into();
        let err = crate::hir::verify::verify_typed(&program, &universe, &graph).unwrap_err();
        assert!(err.contains("method result"), "{err}");
        annotate_types(&mut program, &universe, &graph);
        let typed = collect_typed(&mut program);
        assert!(typed.contains(&("method".to_string(), Some(Type::int()))));
    }

    #[test]
    fn member_results_follow_receiver_substitution() {
        let (mut program, resolved) = annotated(
            "obj Box<T> { value: T; defn get() -> T {term value;}; }; defn read(b: Box<Int>) -> Float { term b.get() as Float; };",
        );
        let HirStmtKind::Term(Some(cast)) = &body_of(&program, "read").body.statements[0].kind
        else {
            panic!("expected return")
        };
        let HirExprKind::Cast { inner, .. } = &cast.kind else {
            panic!("expected cast")
        };
        assert_eq!(inner.ty, Some(Type::int()));
        assert_eq!(resolved, 1);
        let universe = TypeUniverse::new();
        let graph = CastingGraph::new();
        crate::hir::verify::verify_typed(&program, &universe, &graph).unwrap();
        let read = program
            .callables
            .iter_mut()
            .find(|c| c.name == "read")
            .unwrap();
        let HirStmtKind::Term(Some(cast)) = &mut read.body.statements[0].kind else {
            panic!("expected return")
        };
        let HirExprKind::Cast { inner, .. } = &mut cast.kind else {
            panic!("expected cast")
        };
        inner.ty = Some(Type::bool_());
        let error = crate::hir::verify::verify_typed(&program, &universe, &graph).unwrap_err();
        assert!(error.contains("method result"), "{error}");
    }

    #[test]
    fn unknown_owner_arguments_and_conflicting_results_stay_untyped() {
        let (program, _) = annotated(
            "obj Box<T> { value: T; defn get() -> T {term value;}; };
             obj Pair { defn pick(x: Int) -> Int {term x;}; defn pick(x: Float) -> Float {term x;}; };",
        );
        let universe = TypeUniverse::new();
        let facts = build_type_facts(&program, &universe);
        assert_eq!(
            method_type(&facts, Some(&Type::Custom("Box".into())), "get", 0),
            None
        );
        let pair = Type::Custom("Pair".into());
        assert_eq!(facts.methods[&("Pair".into(), "pick".into())].len(), 2);
        assert_eq!(method_type(&facts, Some(&pair), "pick", 1), None);
    }

    #[test]
    fn method_arity_requires_an_actual_receiver() {
        let (program, _) = annotated(
            "obj Pair { defn take(x: Int) -> Int { term x; }; defn merge(other: Pair) -> Int {term 0;}; };",
        );
        let universe = TypeUniverse::new();
        let facts = build_type_facts(&program, &universe);
        let pair = Type::Custom("Pair".into());
        assert_eq!(method_type(&facts, Some(&pair), "take", 0), None);
        assert_eq!(
            method_type(&facts, Some(&pair), "take", 1),
            Some(Type::int())
        );
        for n in [0, 1] {
            assert_eq!(
                method_type(&facts, Some(&pair), "merge", n),
                Some(Type::int())
            );
        }
    }

    #[test]
    fn bare_parameter_named_self_is_still_an_ordinary_argument() {
        let src = "obj Box { defn get(self) -> Int { term 1; }; };
                   defn read(b: Box) -> Float { term b.get() as Float; };";
        let err = crate::library::parse_and_check("<test>", src)
            .err()
            .unwrap();
        assert!(err.contains("member takes 1"), "{err}");
        let (program, resolved) = annotated(src);
        assert_eq!(resolved, 0);
        let universe = TypeUniverse::new();
        let facts = build_type_facts(&program, &universe);
        let owner = Type::Custom("Box".into());
        assert_eq!(method_type(&facts, Some(&owner), "get", 0), None);
        assert_eq!(
            method_type(&facts, Some(&owner), "get", 1),
            Some(Type::int())
        );
    }

    #[test]
    fn method_results_and_reflection_get_types() {
        let (mut program, resolved) = annotated(
            "obj Box { defn get(self: Box) -> Int { term 1; }; };\n\
             defn f(b: Box, xs: List<Int>) -> Float { term b.get() as Float; };\n\
             defn g(xs: List<Int>) -> Float { term xs::Length as Float; };",
        );
        let typed = collect_typed(&mut program);
        assert!(typed.iter().any(|(n, _)| n == "method"), "{typed:?}");
        // Two explicit casts with known sources must resolve.
        assert_eq!(resolved, 2, "method/reflect source casts must resolve");
    }

    #[test]
    fn owner_fields_seed_member_body_and_contract() {
        let (program, resolved) = annotated(
            "obj Counter { value: Int; defn check() [value >= 0][true] -> Float { term value as Float; }; };",
        );
        let check = body_of(&program, "check");
        let pre = &check.contract.as_ref().expect("contract").pre;
        let HirExprKind::Binary { left, .. } = &pre.kind else {
            panic!("contract pre comparison expected");
        };
        let HirExprKind::Identifier(name) = &left.kind else {
            panic!("contract field identifier expected");
        };
        assert_eq!(name, "value");
        assert_eq!(left.ty, Some(Type::int()));
        let HirStmtKind::Term(Some(cast)) = &check.body.statements[0].kind else {
            panic!("term cast expected");
        };
        let HirExprKind::Cast { inner, .. } = &cast.kind else {
            panic!("cast expected");
        };
        assert_eq!(inner.ty, Some(Type::int()));
        assert_eq!(resolved, 1);
    }

    #[test]
    fn guarded_bindings_mask_then_restore_the_global_type() {
        let (mut program, _) = annotated(
            "let value: Int;
             defn read(flag: Bool) -> Int {
                 when flag {
                     let value: Bool = value == 0;
                     when value { let value = 2; when flag { Print#(value); }; };
                     when flag { when value { Print#(value); }; };
                 };
                 term value;
             };",
        );
        let mut reads = Vec::new();
        crate::hir::walk::walk_program_expressions(&program, &mut |expr| {
            if matches!(&expr.kind, HirExprKind::Identifier(name) if name == "value") {
                reads.push(expr.ty.clone());
            }
        });
        assert_eq!(
            reads,
            [
                Some(Type::int()),
                Some(Type::bool_()),
                None,
                Some(Type::bool_()),
                Some(Type::bool_()),
                Some(Type::int())
            ]
        );
        let universe = TypeUniverse::new();
        let graph = CastingGraph::new();
        let verify = |p: &HirProgram| super::super::verify::verify_typed(p, &universe, &graph);
        verify(&program).unwrap();
        let mut corrupted = program.clone();
        let HirStmtKind::Guarded(_, outer) = &mut corrupted.callables[0].body.statements[0].kind
        else {
            panic!("expected outer binding scope");
        };
        let HirStmtKind::Guarded(_, sibling) = &mut outer[2].kind else {
            panic!("expected sibling scope");
        };
        let HirStmtKind::Guarded(condition, _) = &mut sibling[0].kind else {
            panic!("expected inherited condition");
        };
        condition.ty = Some(Type::int());
        assert!(
            verify(&corrupted)
                .unwrap_err()
                .contains("identifier 'value'")
        );
        let HirStmtKind::Term(Some(last)) = &mut program.callables[0]
            .body
            .statements
            .last_mut()
            .unwrap()
            .kind
        else {
            panic!("expected a final global read");
        };
        last.ty = Some(Type::bool_());
        assert!(verify(&program).unwrap_err().contains("identifier 'value'"));
    }

    #[test]
    fn owner_field_seeding_preserves_generic_fields_and_respects_params() {
        let (program, _) = annotated(
            "let count: Bool; obj Holder<K> { value: K; count: Int; defn get() -> Int { term count; }; defn raw() -> K { term value; }; defn shadow(count: Float) -> Float { term count; }; };",
        );
        let get = body_of(&program, "get");
        let HirStmtKind::Term(Some(count)) = &get.body.statements[0].kind else {
            panic!("term expected");
        };
        assert_eq!(count.ty, Some(Type::int()));
        let raw = body_of(&program, "raw");
        let HirStmtKind::Term(Some(value)) = &raw.body.statements[0].kind else {
            panic!("term expected");
        };
        assert_eq!(value.ty, Some(Type::Custom("K".into())));
        let shadow = body_of(&program, "shadow");
        let HirStmtKind::Term(Some(param)) = &shadow.body.statements[0].kind else {
            panic!("term expected");
        };
        assert_eq!(param.ty, Some(Type::float()));
    }

    #[test]
    fn slice_cast_preserves_the_receiver_without_assuming_vector_extent() {
        let (program, _) = annotated(
            "defn f(s: String) -> Int { term s[0:1] as Int; };
        defn g(v: Int[4]) { term v[0:2]; };",
        );
        let HirStmtKind::Term(Some(cast)) = &body_of(&program, "f").body.statements[0].kind else {
            panic!("term")
        };
        let HirExprKind::Cast { inner, via, .. } = &cast.kind else {
            panic!("cast")
        };
        assert_eq!(
            inner.ty.as_ref(),
            Some(&body_of(&program, "f").params[0].ty)
        );
        assert!(via.is_some());
        let HirStmtKind::Term(Some(slice)) = &body_of(&program, "g").body.statements[0].kind else {
            panic!("term")
        };
        assert_ne!(
            slice.ty.as_ref(),
            Some(&body_of(&program, "g").params[0].ty)
        );
    }

    #[test]
    fn arithmetic_indices_and_ranges_preserve_checked_types() {
        let (p, _) = annotated(
            "defn scaled(x: Float64) -> Int { term (-x + x) as Int; };
             defn lookup(s: String, i: Bool) -> Int {
                foreach i in 0..3 { let ch: Char = s[i] as Char; };
                term i as Int;
             };",
        );
        let mut sources = Vec::new();
        super::super::walk::walk_program_expressions(&p, &mut |expr| {
            if let HirExprKind::Cast { inner, .. } = &expr.kind {
                sources.push(inner.ty.clone());
            }
        });
        let wide = body_of(&p, "scaled").params[0].ty.clone();
        assert_eq!(
            sources,
            [Some(wide), Some(Type::int()), Some(Type::bool_())]
        );
        super::super::verify::verify_typed(&p, &TypeUniverse::new(), &CastingGraph::new()).unwrap();
    }

    #[test]
    fn unknown_shapes_stay_untyped() {
        // A field access on a scalar has no declared field type.
        let (program, _) = annotated("defn f(a: Int) -> Int { term a.b; };");
        let f = body_of(&program, "f");
        let HirStmtKind::Term(Some(field)) = &f.body.statements[0].kind else {
            panic!("term expected");
        };
        assert_eq!(field.ty, None, "unknown receiver shapes stay untyped");
    }

    #[test]
    fn let_destructuring_projects_exact_tuple_and_masks_unknown() {
        let (program, _) =
            annotated("defn f(outer: Float) -> Int { let (a, b) = (1, 2); term a; };");
        let f = body_of(&program, "f");
        let HirStmtKind::Term(Some(term)) = &f.body.statements[1].kind else {
            panic!("term expected");
        };
        assert_eq!(term.ty, Some(Type::int()));
        let (program, _) =
            annotated("defn g(outer: Float) -> Float { let (outer, c) = missing; term outer; };");
        let g = body_of(&program, "g");
        let HirStmtKind::Term(Some(term)) = &g.body.statements[1].kind else {
            panic!("term expected");
        };
        assert_eq!(
            term.ty, None,
            "unknown destructuring must mask outer binding"
        );
    }

    #[test]
    fn enum_payload_is_local_to_each_arm() {
        let (program, _) = annotated(
            "enum Choice { Whole(Int), Real(Float) };
        defn select(c: Choice, number: Bool) -> Int {
            term match c { Whole(number) => number as Int, Real(number) => number as Int };
        };",
        );
        let mut sources = Vec::new();
        crate::hir::walk::walk_program_expressions(&program, &mut |expr| {
            if let HirExprKind::Cast { inner, .. } = &expr.kind {
                sources.push(inner.ty.clone());
            }
        });
        assert_eq!(sources, [Some(Type::int()), Some(Type::float())]);
        super::super::verify::verify_typed(&program, &TypeUniverse::new(), &CastingGraph::new())
            .unwrap();
    }

    #[test]
    fn reannotation_after_specialization_replaces_stale_route() {
        let (mut program, resolved) =
            annotated("defn conv<T>(x: T) -> Float { term x as Float; };");
        assert_eq!(resolved, 0, "generic conversion stays unresolved");
        super::super::walk::walk_body_mut(&mut program.callables[0].body.statements, &mut |e| {
            if let HirExprKind::Cast { via, .. } = &mut e.kind {
                *via = Some(Vec::new());
            }
        });
        let mut ids = crate::hir::ids::IdSupply::default();
        let conv = body_of(&program, "conv");
        let specialized =
            crate::hir::specialize::specialize_callable(conv, &[Type::int()], "conv", &mut ids)
                .expect("specialize");
        program.callables[0] = specialized;
        let resolved = annotate_types(&mut program, &TypeUniverse::new(), &CastingGraph::new());
        assert_eq!(
            resolved, 1,
            "concrete conversion must resolve on reannotation"
        );
        let mut routes = Vec::new();
        crate::hir::walk::walk_program_expressions(&program, &mut |e| {
            if let HirExprKind::Cast { via, .. } = &e.kind {
                routes.push(via.clone());
            }
        });
        assert_eq!(routes.len(), 1);
        assert!(
            routes[0].as_ref().is_some_and(|p| !p.is_empty()),
            "stale route must be replaced by a freshly resolved concrete route"
        );
    }

    #[test]
    fn partial_explicit_specialization_defers_unbound_generic_until_reannotation() {
        let (mut program, resolved) =
            annotated("defn conv<T, U>(x: U) -> Float { term x as Float; };");
        assert_eq!(resolved, 0, "generic conversion stays unresolved");

        let mut ids = crate::hir::ids::IdSupply::default();
        let mut partial_subst = std::collections::HashMap::new();
        partial_subst.insert("T".to_string(), Type::int());
        let conv = body_of(&program, "conv");
        let partial = crate::hir::specialize::specialize_with_substitution(
            conv,
            &partial_subst,
            "conv",
            &std::collections::HashMap::new(),
            &mut ids,
        )
        .expect("partial specialize");
        assert_eq!(
            partial.type_params,
            vec!["U".to_string()],
            "unbound generic parameter must survive partial substitution"
        );
        program.callables[0] = partial;
        let resolved = annotate_types(&mut program, &TypeUniverse::new(), &CastingGraph::new());
        assert_eq!(
            resolved, 0,
            "deferred route on an unbound generic must not resolve as concrete"
        );

        let mut remaining_subst = std::collections::HashMap::new();
        remaining_subst.insert("U".to_string(), Type::int());
        let conv = body_of(&program, "conv");
        let full = crate::hir::specialize::specialize_with_substitution(
            conv,
            &remaining_subst,
            "conv",
            &std::collections::HashMap::new(),
            &mut ids,
        )
        .expect("full specialize");
        assert!(full.type_params.is_empty());
        program.callables[0] = full;
        let resolved = annotate_types(&mut program, &TypeUniverse::new(), &CastingGraph::new());
        assert_eq!(
            resolved, 1,
            "full substitution must resolve on reannotation"
        );
        let mut routes = Vec::new();
        crate::hir::walk::walk_program_expressions(&program, &mut |e| {
            if let HirExprKind::Cast { via, .. } = &e.kind {
                routes.push(via.clone());
            }
        });
        assert_eq!(routes.len(), 1);
        assert!(
            routes[0].as_ref().is_some_and(|p| !p.is_empty()),
            "full substitution must produce a concrete route"
        );
    }

    #[test]
    fn bare_generic_cast_does_not_use_data_fallback() {
        let (mut program, resolved) =
            annotated("obj Box<K> { value: K; defn to_int() -> Int { term value as Int; }; };");
        let to_int = body_of(&program, "to_int");
        let HirStmtKind::Term(Some(cast)) = &to_int.body.statements[0].kind else {
            panic!("term cast expected")
        };
        let HirExprKind::Cast { via, .. } = &cast.kind else {
            panic!("cast expected")
        };
        assert!(via.is_none(), "bare generic K has no Data fallback path");
        assert_eq!(resolved, 0);
        let verify = |p: &HirProgram| {
            super::super::verify::verify_typed(p, &TypeUniverse::new(), &CastingGraph::new())
        };
        verify(&program).unwrap();
        super::super::walk::walk_body_mut(&mut program.callables[0].body.statements, &mut |e| {
            if let HirExprKind::Cast { via, .. } = &mut e.kind {
                *via = Some(Vec::new());
            }
        });
        assert!(verify(&program).unwrap_err().contains("generic"));
    }

    #[test]
    fn alternatives_mask_inconsistent_payloads() {
        let bound = |ty| HirPattern {
            id: crate::hir::ids::NodeId(1),
            kind: HirPatternKind::TypedBinding("v".into(), ty),
        };
        let globals = Bindings::from([("v".into(), Type::bool_())]);
        let outer = Env::new(&globals);
        let universe = TypeUniverse::new();
        let facts = build_type_facts(&lower_program(&[]), &universe);
        for (second, expected) in [(Type::int(), Some(Type::int())), (Type::float(), None)] {
            let scope = arm_env(&outer, &[bound(Type::int()), bound(second)], None, &facts);
            assert_eq!(scope.get("v"), expected.as_ref());
        }
        assert_eq!(outer.get("v"), Some(&Type::bool_()));
    }

    #[test]
    fn scalar_index_preserves_rows_and_pointer_elements() {
        let ptr = Type::Ptr(Box::new(Type::float()));
        let universe = TypeUniverse::new();
        let index = Type::int();
        assert_eq!(
            index_type(Some(&ptr), Some(&index), &universe),
            Some(Type::float())
        );
        let dims = vec![
            crate::ast::Dimension::Anonymous(2),
            crate::ast::Dimension::Anonymous(3),
        ];
        let grid = Type::Vector(Box::new(Type::float()), dims.clone());
        assert_eq!(
            index_type(Some(&grid), Some(&index), &universe),
            Some(Type::Vector(Box::new(Type::float()), dims[1..].to_vec()))
        );
        assert_eq!(index_type(Some(&grid), Some(&grid), &universe), None);
    }
}
