// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! H1 typing pass (A1, plan 2026-11-09-cast-via-typing-scoping.md).
//!
//! Best-effort HIR expression typing from facts the HIR already carries:
//! declared binding types, callable output lists, and intrinsic signatures.
//! Annotations are advisory — an unknown shape stays `None`, and codegen
//! continues to derive register types during emission. The first consumer is
//! explicit cast-path resolution (`Cast.via`), which needs the source type.

use super::expr::{HirExpr, HirExprKind};
use super::program::HirProgram;
use super::program::HirTypeDefKind;
use super::stmt::{HirStmt, HirStmtKind};
use crate::ast::{BinaryOpKind, Type, UnaryOpKind};
use crate::casting::graph::CastingGraph;
use crate::type_universe::TypeUniverse;
use std::collections::HashMap;

type Env = HashMap<String, Type>;
type Returns = HashMap<String, Vec<Type>>;

/// Struct/object field tables for `Field`/`Index` typing (A2). Generic
/// parameter lists are kept so a `Box<T>` receiver substitutes at the use site.
#[derive(Default)]
struct TypeFacts {
    fields: HashMap<String, (Vec<String>, Vec<(String, Type)>)>,
    /// (owner, method) → declared result types by arity. `owner` is the type
    /// or trait that owns the member callable; a dyn receiver resolves through
    /// its trait owner.
    methods: HashMap<(String, String), Vec<(usize, Option<Type>)>>,
}

fn build_type_facts(program: &HirProgram) -> TypeFacts {
    let mut facts = TypeFacts::default();
    for def in &program.type_defs {
        let fields = match &def.kind {
            HirTypeDefKind::Object { fields } | HirTypeDefKind::Struct { fields } => fields,
            HirTypeDefKind::Enum { .. } => continue,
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
            .push((callable.params.len(), result));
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
    let returns = collect_returns(program);
    let facts = build_type_facts(program);
    let base = collect_binding_types(program);
    // 2026-12-21: cast resolution also visits contracts and program roots.
    // Type contracts before local bindings enter scope, and keep init locals
    // isolated until lexical binding IDs replace these environments.
    for callable in &mut program.callables {
        let mut env = seeded_env(&base, &callable.params);
        if let Some(contract) = &mut callable.contract {
            annotate_contract(contract, &env, &returns, &facts);
        }
        annotate_stmts(&mut callable.body.statements, &mut env, &returns, &facts);
    }
    for g in &mut program.globals {
        if let Some(e) = &mut g.expr {
            annotate_expr(e, &base, &returns, &facts);
        }
    }
    for (_, e) in &mut program.const_exprs {
        annotate_expr(e, &base, &returns, &facts);
    }
    for init in &mut program.inits {
        if let Some(e) = &mut init.value {
            annotate_expr(e, &base, &returns, &facts);
        }
        annotate_scoped(&mut init.body, &base, &returns, &facts);
    }
    super::cast_paths::resolve_cast_paths(program, graph, universe)
}

fn annotate_contract(
    contract: &mut super::program::HirContract,
    env: &Env,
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

fn seeded_env(base: &Env, params: &[super::program::HirParam]) -> Env {
    let mut env = base.clone();
    for param in params {
        env.insert(param.name.clone(), param.ty.clone());
    }
    env
}

/// Program-scope bindings: globals, constants, and inits.
fn collect_binding_types(program: &HirProgram) -> Env {
    let mut env = Env::new();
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

fn annotate_stmts(stmts: &mut [HirStmt], env: &mut Env, returns: &Returns, facts: &TypeFacts) {
    for stmt in stmts {
        annotate_stmt(stmt, env, returns, facts);
    }
}

/// Annotate a nested scope with a copy of the enclosing bindings (shadowing
/// stays local to the block).
fn annotate_scoped(stmts: &mut [HirStmt], env: &Env, returns: &Returns, facts: &TypeFacts) {
    let mut scoped = env.clone();
    annotate_stmts(stmts, &mut scoped, returns, facts);
}

fn annotate_stmt(stmt: &mut HirStmt, env: &mut Env, returns: &Returns, facts: &TypeFacts) {
    match &mut stmt.kind {
        HirStmtKind::Let { name, ty, expr, .. } => {
            if let Some(expr) = expr {
                annotate_expr(expr, env, returns, facts);
            }
            if let Some(ty) = ty {
                env.insert(name.clone(), ty.clone());
            }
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
        | HirStmtKind::Mutex(body) => annotate_stmts(body, &mut env.clone(), returns, facts),
        HirStmtKind::Foreach { list, body, .. } => {
            annotate_expr(list, env, returns, facts);
            annotate_scoped(body, env, returns, facts);
        }
        HirStmtKind::Match { expr, arms } => {
            annotate_expr(expr, env, returns, facts);
            for arm in arms {
                annotate_scoped(&mut arm.body, env, returns, facts);
            }
        }
        HirStmtKind::TrgBinding { instance, .. } => annotate_expr(instance, env, returns, facts),
        _ => {}
    }
}

fn annotate_expr(expr: &mut HirExpr, env: &Env, returns: &Returns, facts: &TypeFacts) {
    let ty = match &mut expr.kind {
        HirExprKind::Identifier(name) => env.get(name).cloned(),
        HirExprKind::Binary { op, left, right } => {
            annotate_expr(left, env, returns, facts);
            annotate_expr(right, env, returns, facts);
            binary_type(*op, left.ty.as_ref(), right.ty.as_ref())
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
        HirExprKind::Cast { inner, to, .. } => {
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
        HirExprKind::Index(a, b) => {
            annotate_expr(a, env, returns, facts);
            annotate_expr(b, env, returns, facts);
            index_type(a.ty.as_ref())
        }
        other => annotate_container(other, env, returns, facts),
        HirExprKind::UnitLiteral { .. } => None,
        HirExprKind::Literal(_) | HirExprKind::Other(_) => expr.ty.clone(),
    };
    if let Some(ty) = ty {
        expr.ty = Some(ty);
    }
}

/// Container/structural expression kinds: annotate children, derive a type
/// only where it is unambiguous.
fn annotate_container(
    kind: &mut HirExprKind,
    env: &Env,
    returns: &Returns,
    facts: &TypeFacts,
) -> Option<Type> {
    match kind {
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
            None
        }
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
            then_branch.ty.clone()
        }
        HirExprKind::Lambda { body, .. } => {
            annotate_expr(body, env, returns, facts);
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
        HirExprKind::Tuple(items) | HirExprKind::List(items) => {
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
        HirExprKind::Match { scrutinee, arms } => {
            annotate_expr(scrutinee, env, returns, facts);
            for arm in arms {
                if let Some(guard) = &mut arm.guard {
                    annotate_expr(guard, env, returns, facts);
                }
                annotate_expr(&mut arm.body, env, returns, facts);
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
fn index_type(container: Option<&Type>) -> Option<Type> {
    match container? {
        Type::Applied(n, args) if n == "List" || n == "Array" => args.first().cloned(),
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
fn method_type(
    facts: &TypeFacts,
    receiver: Option<&Type>,
    name: &str,
    argc: usize,
) -> Option<Type> {
    let base = receiver_base(receiver)?;
    let candidates = facts.methods.get(&(base.to_string(), name.to_string()))?;
    let mut results = candidates
        .iter()
        .filter(|(params, _)| *params == argc || *params == argc + 1)
        .map(|(_, result)| result.clone());
    let first = results.next()??;
    if results.all(|r| r.as_ref() == Some(&first)) {
        Some(first)
    } else {
        None
    }
}

fn binary_type(op: BinaryOpKind, left: Option<&Type>, right: Option<&Type>) -> Option<Type> {
    match op {
        BinaryOpKind::Eq
        | BinaryOpKind::Neq
        | BinaryOpKind::Lt
        | BinaryOpKind::Gt
        | BinaryOpKind::Le
        | BinaryOpKind::Ge
        | BinaryOpKind::And
        | BinaryOpKind::Or => Some(Type::bool_()),
        BinaryOpKind::Add
        | BinaryOpKind::Sub
        | BinaryOpKind::Mul
        | BinaryOpKind::Div
        | BinaryOpKind::Mod => arithmetic_type(left, right),
        _ => None,
    }
}

/// Numeric result: Float if either side is Float, Int only when both are Int.
fn arithmetic_type(left: Option<&Type>, right: Option<&Type>) -> Option<Type> {
    if left == Some(&Type::float()) || right == Some(&Type::float()) {
        return Some(Type::float());
    }
    if left == Some(&Type::int()) && right == Some(&Type::int()) {
        return Some(Type::int());
    }
    None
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

fn unary_type(op: UnaryOpKind, inner: Option<&Type>) -> Option<Type> {
    match op {
        UnaryOpKind::Not => Some(Type::bool_()),
        UnaryOpKind::Neg | UnaryOpKind::BitNot => match inner {
            Some(t) if *t == Type::int() || *t == Type::float() => Some(t.clone()),
            _ => None,
        },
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
    fn method_results_and_reflection_get_types() {
        let (mut program, resolved) = annotated(
            "obj Box { defn get(self) -> Int { term 1; }; };\n\
             defn f(b: Box, xs: List<Int>) -> Float { term b.get() as Float; };\n\
             defn g(xs: List<Int>) -> Float { term xs::Length as Float; };",
        );
        let typed = collect_typed(&mut program);
        assert!(typed.iter().any(|(n, _)| n == "method"), "{typed:?}");
        // Two explicit casts with known sources must resolve.
        assert_eq!(resolved, 2, "method/reflect source casts must resolve");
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
}
