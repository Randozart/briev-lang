//===-- hir/cast_census.rs - Checked cast census -----------------*- Rust -*-===//
//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
//===----------------------------------------------------------------------===//
//! Census of cast nodes and their resolved conversion paths.

use super::HirProgram;
use super::expr::{HirExpr, HirExprKind};
use crate::casting::graph::CastingGraph;
use crate::type_universe::TypeUniverse;
use std::collections::BTreeMap;

#[derive(Default)]
struct CastCensus {
    total: usize,
    unresolved: usize,
    missing: usize,
    empty: usize,
    routed: usize,
    unresolved_kinds: BTreeMap<&'static str, usize>,
}

fn operand_bucket(kind: &HirExprKind) -> &'static str {
    match kind {
        HirExprKind::Literal(_) => "literal",
        HirExprKind::Identifier(_) => "identifier",
        HirExprKind::Call { .. } => "call",
        HirExprKind::Binary { .. } => "binary",
        HirExprKind::Unary { .. } => "unary",
        HirExprKind::Field { .. } => "field",
        HirExprKind::Cast { .. } => "cast",
        HirExprKind::MethodCall { .. } => "method_call",
        HirExprKind::Index(..) => "index",
        HirExprKind::If { .. } => "if",
        HirExprKind::Block(_) => "block",
        HirExprKind::Deref(_) => "deref",
        HirExprKind::AddrOf(_) => "address",
        HirExprKind::Reflect { .. } => "reflect",
        HirExprKind::Match { .. } => "match",
        HirExprKind::Slice { .. } => "slice",
        HirExprKind::Consume(_) => "consume",
        _ => "other",
    }
}

fn visit_cast(census: &mut CastCensus, expr: &HirExpr) {
    let HirExprKind::Cast { inner, via, .. } = &expr.kind else {
        return;
    };
    census.total += 1;
    if inner.ty.is_none() {
        census.unresolved += 1;
        *census
            .unresolved_kinds
            .entry(operand_bucket(&inner.kind))
            .or_default() += 1;
        return;
    }
    match via {
        None => census.missing += 1,
        Some(steps) if steps.is_empty() => census.empty += 1,
        Some(_) => census.routed += 1,
    }
}

fn cast_census(program: &HirProgram) -> CastCensus {
    let mut census = CastCensus::default();
    super::walk::walk_program_expressions(program, &mut |expr| visit_cast(&mut census, expr));
    census
}

/// Emit the cast census line when `BRIEV_CAST_CENSUS=1`.
pub fn report_if_requested(program: &HirProgram) {
    report_if_requested_with_universe(program, &TypeUniverse::new());
}

/// Emit cast diagnostics using the checked type universe.
pub fn report_if_requested_with_universe(program: &HirProgram, universe: &TypeUniverse) {
    if std::env::var("BRIEV_CAST_CENSUS").as_deref() == Ok("1") {
        let census = cast_census(program);
        let mut line = format!(
            "checked_casts total={} unresolved={} missing={} empty={} routed={}",
            census.total, census.unresolved, census.missing, census.empty, census.routed
        );
        for (kind, count) in census.unresolved_kinds {
            line.push_str(&format!(" unresolved_{kind}={count}"));
        }
        eprintln!("{line}");
    }
    if std::env::var("BRIEV_CAST_ORIGINS").as_deref() == Ok("1") {
        let graph = CastingGraph::new();
        for event in cast_origin_events_with_universe(program, universe, &graph) {
            eprintln!("{event}");
        }
    }
}

fn is_deferred_generic(
    program: &HirProgram,
    origin: &super::walk::ExpressionOrigin<'_>,
    source: &crate::ast::Type,
    target: &crate::ast::Type,
) -> bool {
    let super::walk::ExpressionOrigin::Callable(callable) = origin else {
        return false;
    };
    let params = super::cast_paths::cast_parameters(callable, &program.type_defs);
    super::cast_paths::is_parameter(source, &params)
        || super::cast_paths::is_parameter(target, &params)
}

#[cfg(test)]
fn cast_origin_events(program: &HirProgram) -> Vec<serde_json::Value> {
    let universe = TypeUniverse::new();
    let graph = CastingGraph::new();
    cast_origin_events_with_universe(program, &universe, &graph)
}

fn cast_origin_kind(has_operand_type: bool, has_route: bool) -> Option<&'static str> {
    if !has_operand_type {
        return Some("unresolved_operand");
    }
    if !has_route {
        return Some("no_route");
    }
    None
}

fn cast_origin_events_with_universe(
    program: &HirProgram,
    universe: &TypeUniverse,
    graph: &CastingGraph,
) -> Vec<serde_json::Value> {
    let mut events = Vec::new();
    super::walk::walk_program_expressions_with_origins(program, &mut |origin, ordinal, expr| {
        let HirExprKind::Cast { inner, to, via } = &expr.kind else {
            return;
        };
        let Some(kind) = cast_origin_kind(inner.ty.is_some(), via.is_some()) else {
            return;
        };
        let deferred = via.is_none()
            && inner
                .ty
                .as_ref()
                .is_some_and(|source| is_deferred_generic(program, &origin, source, to));
        let (identifier, callee) = match &inner.kind {
            HirExprKind::Identifier(name) => (Some(name.as_str()), None),
            HirExprKind::Call { callee, .. } => (None, Some(callee.as_str())),
            HirExprKind::MethodCall { name, .. } => (None, Some(name.as_str())),
            _ => (None, None),
        };
        let mut event = serde_json::json!({
            "label": "checked_cast_origin",
            "root": origin_root_json(origin),
            "kind": kind,
            "operand": operand_bucket(&inner.kind),
            "ordinal": ordinal,
            "source_type": inner.ty.as_ref().map(|ty| format!("{ty:?}")),
            "target_type": format!("{to:?}"),
            "identifier": identifier,
            "callee": callee,
            "deferred": deferred,
        });
        if kind == "no_route" && !deferred {
            if let Some(source) = &inner.ty {
                let (source_category, source_variant) = graph.type_to_protocol(universe, source);
                let (target_category, target_variant) = graph.type_to_protocol(universe, to);
                event["source_category"] = serde_json::Value::String(source_category);
                event["source_variant"] = serde_json::Value::String(source_variant);
                event["target_category"] = serde_json::Value::String(target_category);
                event["target_variant"] = serde_json::Value::String(target_variant);
            }
        }
        events.push(event);
    });
    events
}

fn origin_root_json(origin: super::walk::ExpressionOrigin<'_>) -> serde_json::Value {
    match origin {
        super::walk::ExpressionOrigin::Callable(callable) => {
            serde_json::json!({
                "kind": "callable",
                "owner": callable.owner, "name": callable.name, "item": callable.item.0,
                "id": callable.id.0,
                "span": callable.span.as_ref().map(|span| serde_json::json!({
                    "start": span.start,
                    "end": span.end,
                    "line": span.line,
                    "column": span.column,
                })),
            })
        }
        super::walk::ExpressionOrigin::Named(kind, index, name) => serde_json::json!({
            "kind": kind, "index": index, "name": name,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_and_annotate_with_universe(
        src: &str,
    ) -> (HirProgram, crate::type_universe::TypeUniverse) {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        let items = parser.parse_program().expect("parse");
        let mut program = crate::hir::lower_program(&items);
        let universe = crate::type_universe::TypeUniverse::new();
        let graph = crate::casting::graph::CastingGraph::new();
        crate::hir::typing::annotate_types(&mut program, &universe, &graph);
        (program, universe)
    }

    fn parse_and_annotate(src: &str) -> HirProgram {
        parse_and_annotate_with_universe(src).0
    }

    fn global_cast_mut<'a>(program: &'a mut HirProgram, name: &str) -> &'a mut HirExpr {
        program
            .globals
            .iter_mut()
            .find(|global| global.name == name)
            .expect("global")
            .expr
            .as_mut()
            .expect("global expression")
    }

    #[test]
    fn counts_every_cast_root() {
        let program = parse_and_annotate(
            r#"const N: Int = 7;
const C: Float = N as Float;
let x: Float = 2.0;
let y: Int = x as Int;
init z: Float = N as Float;
defn f(x: Int) [(x as Float) > 0.0][true] -> Float { term (x as Float); }"#,
        );
        let census = cast_census(&program);
        assert_eq!(census.total, 5);
        assert_eq!(census.unresolved, 0);
        assert_eq!(census.missing, 0);
        assert_eq!(census.empty, 0);
        assert_eq!(census.routed, 5);
        assert!(census.unresolved_kinds.is_empty());
    }

    #[test]
    fn empty_path_is_distinct_from_none() {
        let program = parse_and_annotate("let x: Int = 1; let y: Int = x as Int;");
        let expr = program
            .globals
            .iter()
            .find(|global| global.name == "y")
            .expect("global")
            .expr
            .as_ref()
            .expect("global expression");
        let HirExprKind::Cast { via, .. } = &expr.kind else {
            panic!("cast expected");
        };
        assert!(matches!(via, Some(steps) if steps.is_empty()));
        let census = cast_census(&program);
        assert_eq!(census.total, 1);
        assert_eq!(census.unresolved, 0);
        assert_eq!(census.missing, 0);
        assert_eq!(census.empty, 1);
        assert_eq!(census.routed, 0);
    }

    #[test]
    fn missing_route_and_untyped_source_are_distinct() {
        let mut program = parse_and_annotate("let x: Int = 1; let y: Float = x as Float;");
        let HirExprKind::Cast { via, .. } = &mut global_cast_mut(&mut program, "y").kind else {
            panic!("cast expected");
        };
        *via = None;
        let known = cast_census(&program);
        assert_eq!((known.total, known.missing, known.unresolved), (1, 1, 0));
        let HirExprKind::Cast { inner, .. } = &mut global_cast_mut(&mut program, "y").kind else {
            panic!("cast expected");
        };
        inner.ty = None;
        let unknown = cast_census(&program);
        assert_eq!(
            (unknown.total, unknown.missing, unknown.unresolved),
            (1, 0, 1)
        );
        assert_eq!(unknown.unresolved_kinds["identifier"], 1);
    }

    #[test]
    fn deferred_routes_require_generic_endpoints() {
        let mut p = parse_and_annotate(
            "obj Box<K> { value: K; defn to_int() -> Int { term value as Int; }; };
             defn convert<V>(x: Int) -> V { term x as V; };
             let wide: Int64 = 10 as Int64;",
        );
        let wide = global_cast_mut(&mut p, "wide");
        let HirExprKind::Cast { via, .. } = &mut wide.kind else {
            panic!("cast expected");
        };
        assert!(via.as_ref().is_some_and(Vec::is_empty));
        *via = None;
        let events = cast_origin_events(&p);
        assert_eq!(events.len(), 3);
        for event in events {
            assert_eq!(event["kind"], "no_route");
            assert_eq!(event["deferred"], event["root"]["kind"] == "callable");
        }
    }

    #[test]
    fn origins_trace_typed_roots_and_include_callable_origin() {
        let mut program = parse_and_annotate(
            r#"const N: Int = 7;
const C: Float = N as Float;
let x: Float = 2.0;
let y: Int = x as Int;
init z: Float = N as Float;
defn f(x: Int) [(x as Float) > 0.0][true] -> Float { term (x as Float); }"#,
        );

        let HirExprKind::Cast { inner, .. } = &mut global_cast_mut(&mut program, "y").kind else {
            panic!("cast expected");
        };
        inner.ty = None;

        let constant = program
            .const_exprs
            .iter_mut()
            .find(|(name, _)| name == "C")
            .map(|(_, expr)| expr)
            .expect("constant C");
        let HirExprKind::Cast { via, .. } = &mut constant.kind else {
            panic!("cast expected");
        };
        *via = None;

        let init = program
            .inits
            .iter_mut()
            .find(|init| init.name.as_str() == "z")
            .expect("init z");
        let HirExprKind::Cast { via, .. } = &mut init.value.as_mut().expect("init value").kind
        else {
            panic!("cast expected");
        };
        *via = None;

        let events = cast_origin_events(&program);
        assert_eq!(events.len(), 3);
        assert_eq!(events[0]["label"].as_str(), Some("checked_cast_origin"));
        assert_eq!(events[0]["kind"].as_str(), Some("unresolved_operand"));
        assert_eq!(events[0]["root"]["kind"].as_str(), Some("global"));
        assert_eq!(events[0]["root"]["name"].as_str(), Some("y"));
        assert_eq!(events[0]["root"]["index"].as_u64(), Some(1));
        assert!(events[0]["source_type"].is_null());
        assert_eq!(events[0]["identifier"].as_str(), Some("x"));
        assert!(events[0]["ordinal"].is_u64());

        assert_eq!(events[1]["kind"].as_str(), Some("no_route"));
        assert_eq!(events[1]["root"]["kind"].as_str(), Some("constant"));
        assert_eq!(events[1]["root"]["name"].as_str(), Some("C"));
        assert!(events[1]["source_type"].is_string());
        assert!(events[1]["target_type"].is_string());

        assert_eq!(events[2]["kind"].as_str(), Some("no_route"));
        assert_eq!(events[2]["root"]["kind"].as_str(), Some("init"));
        assert_eq!(events[2]["root"]["name"].as_str(), Some("z"));
    }
    #[test]
    fn concrete_no_route_origins_include_graph_protocols() {
        let (mut program, universe) = parse_and_annotate_with_universe(
            "obj Box<K> { value: K; defn to_int() -> Int { term value as Int; }; };
             defn convert<V>(x: Int) -> V { term x as V; };
             let wide: Int64 = 10 as Int64;
             let unknown: Int = missing as Int;",
        );
        let graph = CastingGraph::new();
        let wide = global_cast_mut(&mut program, "wide");
        let HirExprKind::Cast { inner, to, via } = &mut wide.kind else {
            panic!("cast expected");
        };
        assert!(via.as_ref().is_some_and(Vec::is_empty));
        *via = None;
        let source = inner.ty.as_ref().expect("checked source");
        let (source_category, source_variant) = graph.type_to_protocol(&universe, source);
        let (target_category, target_variant) = graph.type_to_protocol(&universe, to);

        let events = cast_origin_events_with_universe(&program, &universe, &graph);
        assert_eq!(events.len(), 4);
        let concrete = events
            .iter()
            .find(|event| event["root"]["name"].as_str() == Some("wide"))
            .expect("wide event");
        assert_eq!(concrete["kind"].as_str(), Some("no_route"));
        assert_eq!(concrete["deferred"].as_bool(), Some(false));
        assert_eq!(
            concrete["source_category"].as_str(),
            Some(source_category.as_str())
        );
        assert_eq!(
            concrete["source_variant"].as_str(),
            Some(source_variant.as_str())
        );
        assert_eq!(
            concrete["target_category"].as_str(),
            Some(target_category.as_str())
        );
        assert_eq!(
            concrete["target_variant"].as_str(),
            Some(target_variant.as_str())
        );
        for event in events
            .iter()
            .filter(|event| event["root"]["name"].as_str() != Some("wide"))
        {
            assert!(event.get("source_category").is_none());
            assert!(event.get("source_variant").is_none());
            assert!(event.get("target_category").is_none());
            assert!(event.get("target_variant").is_none());
        }
    }

    #[test]
    fn traces_same_named_declarations_separately() {
        let program = parse_and_annotate(
            "defn f() -> Int { term unknown as Int; } defn f() -> Int { term other as Int; }",
        );
        let events = cast_origin_events(&program);
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["root"]["name"], "f");
        assert_ne!(events[0]["root"]["id"], events[1]["root"]["id"]);
        assert_eq!(events[0]["ordinal"], events[1]["ordinal"]);
    }

    #[test]
    fn reruns_replace_and_invalidate_mutated_cast_paths() {
        let src = "let x: Int = 1; let y: Float = x as Float;";
        let (mut program, universe) = parse_and_annotate_with_universe(src);
        let graph = CastingGraph::new();

        {
            let expr = global_cast_mut(&mut program, "y");
            let HirExprKind::Cast { inner, to, via } = &mut expr.kind else {
                panic!("cast expected");
            };
            assert!(via.as_ref().is_some_and(|path| !path.is_empty()));
            *to = inner.ty.clone().expect("typed cast source");
        }
        crate::hir::resolve_cast_paths(&mut program, &graph, &universe);
        let expr = global_cast_mut(&mut program, "y");
        let HirExprKind::Cast { via, .. } = &expr.kind else {
            panic!("cast expected");
        };
        assert!(matches!(via, Some(path) if path.is_empty()));

        let expr = global_cast_mut(&mut program, "y");
        let HirExprKind::Cast { inner, .. } = &mut expr.kind else {
            panic!("cast expected");
        };
        inner.ty = None;
        crate::hir::resolve_cast_paths(&mut program, &graph, &universe);
        let expr = global_cast_mut(&mut program, "y");
        let HirExprKind::Cast { via, .. } = &expr.kind else {
            panic!("cast expected");
        };
        assert!(via.is_none());
    }

    #[test]
    fn concrete_data_and_parameter_named_data_stay_distinct() {
        let (mut program, universe) = parse_and_annotate_with_universe(
            "defn convert<Data>(x: Int) -> Data { term x as Data; };
             let raw: Data = 1 as Data;",
        );
        let raw = global_cast_mut(&mut program, "raw");
        let HirExprKind::Cast { via, .. } = &mut raw.kind else {
            panic!("cast expected");
        };
        *via = None;

        let graph = CastingGraph::new();
        let events = cast_origin_events_with_universe(&program, &universe, &graph);
        assert_eq!(events.len(), 2);

        let concrete = events
            .iter()
            .find(|event| event["root"]["name"].as_str() == Some("raw"))
            .expect("raw event");
        assert_eq!(concrete["kind"].as_str(), Some("no_route"));
        assert_eq!(concrete["deferred"].as_bool(), Some(false));
        assert!(concrete["source_category"].is_string());
        assert!(concrete["source_variant"].is_string());
        assert!(concrete["target_category"].is_string());
        assert!(concrete["target_variant"].is_string());

        let parameter = events
            .iter()
            .find(|event| event["root"]["name"].as_str() == Some("convert"))
            .expect("convert event");
        assert_eq!(parameter["kind"].as_str(), Some("no_route"));
        assert_eq!(parameter["deferred"].as_bool(), Some(true));
        assert!(parameter.get("source_category").is_none());
        assert!(parameter.get("source_variant").is_none());
        assert!(parameter.get("target_category").is_none());
        assert!(parameter.get("target_variant").is_none());
    }
}
