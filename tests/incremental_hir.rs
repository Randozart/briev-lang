//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Differential checks for session-scoped HIR annotation.
use briev_compiler::ast::{Expr, Import, Statement, TopLevel};
use briev_compiler::hir::{self, HirProgram, typing::TypingSession};
use briev_compiler::import_resolver::ImportResolver;
use briev_compiler::{lexer, parser::Parser, type_universe::TypeUniverse};
use std::fs;

fn parse(source: &str) -> Vec<TopLevel> {
    Parser::new(lexer::tokenize(source).unwrap(), source)
        .parse_program()
        .unwrap()
}

fn compare(session: &mut TypingSession<'_>, items: &[TopLevel], hits: usize) -> HirProgram {
    let cold = hir::lower_checked_typed(items, &TypeUniverse::new()).unwrap();
    let warm = session.lower_checked_typed(items).unwrap();
    assert_eq!(warm, cold);
    assert_eq!(session.reused_callables(), hits);
    warm
}

#[test]
fn changed_result_refreshes_the_unchanged_caller_before_replay() {
    let universe = TypeUniverse::new();
    let mut session = TypingSession::new(&universe);
    for (result, literal) in [("Int", "1"), ("Float", "2.0"), ("Int", "3")] {
        let items = parse(&format!(
            "defn read() -> Float {{ term value() as Float; }};
             defn value() -> {result} {{ term {literal}; }};"
        ));
        compare(&mut session, &items, 0);
        compare(&mut session, &items, 2);
    }
}

#[test]
fn receiver_eligibility_changes_invalidate_unchanged_callers() {
    let universe = TypeUniverse::new();
    let mut session = TypingSession::new(&universe);
    for ty in ["Pair", "Int", "Pair"] {
        let items = parse(&format!(
            "obj Pair {{ defn take(x: {ty}) -> Int {{ term 1; }}; }};
             defn read(p: Pair) -> Int {{ term p.take(); }};"
        ));
        compare(&mut session, &items, 0);
        compare(&mut session, &items, 2);
    }
}

#[test]
fn shared_type_edits_retype_an_unchanged_reader() {
    let universe = TypeUniverse::new();
    let mut session = TypingSession::new(&universe);
    for (ty, hits) in [("Int", 0), ("Int", 1), ("Float", 0), ("Float", 1)] {
        let items = parse(&format!(
            "let observed: {ty}; defn read() -> Float {{ term observed as Float; }};"
        ));
        compare(&mut session, &items, hits);
    }
}

#[test]
fn member_contracts_and_casts_survive_hits_and_edits() {
    let universe = TypeUniverse::new();
    let mut session = TypingSession::new(&universe);
    let src = "obj Counter { value: Int; defn check() [value >= 0][true] -> Float { term value as Float; }; };";
    for (source, hits) in [
        (src.to_owned(), 0),
        (src.to_owned(), 1),
        (src.replace(">= 0", ">= 1"), 0),
        (src.replace(">= 0", ">= 1").replace(": Int", ": Float"), 0),
    ] {
        compare(&mut session, &parse(&source), hits);
    }
}

fn replace_term(items: &mut [TopLevel], expr: Expr) {
    let TopLevel::Definition(def) = &mut items[0] else {
        panic!("expected definition")
    };
    def.body = vec![Statement::Term(Some(expr))];
}

#[test]
fn equal_literals_keep_the_fresh_sign_and_failure_discards_the_revision() {
    let universe = TypeUniverse::new();
    let mut session = TypingSession::new(&universe);
    let mut items = parse("defn zero() -> Float { term 0.0; };");
    replace_term(&mut items, Expr::Float(0.0));
    compare(&mut session, &items, 0);
    replace_term(&mut items, Expr::Float(-0.0));
    let warm = compare(&mut session, &items, 1);
    let mut bits = vec![];
    hir::walk::walk_program_expressions(&warm, &mut |expr| {
        if let hir::expr::HirExprKind::Literal(hir::expr::HirLiteral::Float(v)) = expr.kind {
            bits.push(v.to_bits());
        }
    });
    assert_eq!(bits, [(-0.0f64).to_bits()]);
    replace_term(
        &mut items,
        Expr::PluginIntercept {
            name: "unexpanded".into(),
            args: vec![],
            type_args: vec![],
            receiver: None,
        },
    );
    let cold = hir::lower_checked_typed(&items, &universe).unwrap_err();
    assert_eq!(session.lower_checked_typed(&items).unwrap_err(), cold);
    assert_eq!(session.reused_callables(), 0);
    replace_term(&mut items, Expr::Float(0.0));
    compare(&mut session, &items, 0);
}

#[test]
fn imported_revisions_match_independent_resolution_and_lowering() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let main = root.join("main.bv");
    let fallback = root.join("dep.bv");
    let preferred = root.join("imports/dep.bv");
    fs::create_dir(root.join("imports")).unwrap();
    fs::write(&main, "").unwrap();
    let resolve = |resolver: &mut ImportResolver| {
        let mut items = vec![TopLevel::Import(Import::literal("dep", vec![]))];
        items.extend(parse("defn read() -> Float { term value() as Float; };"));
        resolver.resolve_imports(items, &main)
    };
    let universe = TypeUniverse::new();
    let mut session = TypingSession::new(&universe);
    let mut resolver = ImportResolver::new().with_parse_cache();
    let mut check = |hits| {
        let warm = resolve(&mut resolver);
        let mut fresh = ImportResolver::new();
        let cold = resolve(&mut fresh);
        assert_eq!(resolver.resolved_paths, fresh.resolved_paths);
        assert_eq!(resolver.missing_candidates, fresh.missing_candidates);
        let Some(hits) = hits else {
            let error = warm.unwrap_err();
            assert_eq!(error, cold.unwrap_err());
            assert!(error.contains("dep"), "{error}");
            if preferred.exists() {
                assert!(error.contains("expected identifier"), "{error}");
            }
            return;
        };
        let expected = hir::lower_checked_typed(&cold.unwrap(), &TypeUniverse::new()).unwrap();
        let actual = session.lower_checked_typed(&warm.unwrap()).unwrap();
        assert_eq!(actual.callables.len(), 2);
        assert_eq!(actual, expected);
        assert_eq!(session.reused_callables(), hits);
    };
    let first = "defn value() -> Int { term 1; };";
    fs::write(&fallback, first).unwrap();
    check(Some(0));
    check(Some(2));
    fs::write(&fallback, first.replace('1', "2")).unwrap();
    check(Some(1));
    fs::write(&preferred, "defn value() -> Float { term 2.0; };").unwrap();
    check(Some(0));
    fs::write(&preferred, "defn value( -> Int {").unwrap();
    check(None);
    fs::write(&preferred, "defn value() -> Float { term 4.0; };").unwrap();
    check(Some(1));
    fs::remove_file(&preferred).unwrap();
    check(Some(0));
    fs::remove_file(&fallback).unwrap();
    check(None);
    fs::write(&fallback, first).unwrap();
    check(Some(1));
}

#[test]
fn rejected_annotated_revision_does_not_seed_the_next_check() {
    let universe = TypeUniverse::new();
    let mut session = TypingSession::new(&universe);
    let valid = parse("defn one() -> Int { term 1; }; defn two() -> Int { term 2; };");
    compare(&mut session, &valid, 0);
    compare(&mut session, &valid, 2);
    let mut invalid = valid.clone();
    let TopLevel::Definition(def) = &mut invalid[1] else {
        panic!("expected definition")
    };
    def.name.clear();
    let error = hir::lower_checked_typed(&invalid, &universe).unwrap_err();
    assert!(error.contains("empty name"), "{error}");
    assert_eq!(session.lower_checked_typed(&invalid).unwrap_err(), error);
    assert_eq!(session.reused_callables(), 0);
    compare(&mut session, &valid, 0);
    let mut reversed = valid.clone();
    reversed.reverse();
    compare(&mut session, &reversed, 0);
    compare(&mut session, &reversed[..1], 0);
    compare(&mut session, &reversed[..1], 1);
    compare(&mut session, &[], 0);
    compare(&mut session, &valid, 0);
}

#[test]
fn enum_payload_changes_retype_pattern_bindings() {
    let universe = TypeUniverse::new();
    let mut session = TypingSession::new(&universe);
    let src = "enum Choice { Whole(Int), Real(Float) };
        defn select(c: Choice, number: Bool) -> Int {
            term match c { Whole(number) => number as Int, Real(number) => number as Int };
        };";
    let items = parse(src);
    compare(&mut session, &items, 0);
    compare(&mut session, &items, 1);
    compare(
        &mut session,
        &parse(&src.replace("Whole(Int)", "Whole(Float)")),
        0,
    );
}

#[test]
fn method_arity_changes_retype_unchanged_calls() {
    let universe = TypeUniverse::new();
    let mut session = TypingSession::new(&universe);
    let src = "obj Box { defn get(self: Box) -> Int { term 1; }; };
               defn f(b: Box) -> Float { term b.get() as Float; };";
    let items = parse(src);
    compare(&mut session, &items, 0);
    compare(&mut session, &items, 2);
    compare(
        &mut session,
        &parse(&src.replace("get(self: Box)", "get(self: Box, x: Int)")),
        0,
    );
}

#[test]
fn concurrent_sessions_do_not_share_revision_state() {
    let universe = TypeUniverse::new();
    std::thread::scope(|scope| {
        let run = || {
            let mut session = TypingSession::new(&universe);
            let items = parse("defn same() -> Int { term 3; };");
            compare(&mut session, &items, 0);
            compare(&mut session, &items, 1);
        };
        let other = scope.spawn(run);
        run();
        other.join().unwrap();
    });
}

#[test]
fn parse_cache_reuses_nested_imports_and_tracks_revisions() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let main = root.join("main.bv");
    fs::write(&main, "").unwrap();

    let mid = root.join("mid.bv");
    let leaf = root.join("leaf.bv");
    let mid_src = "import \"leaf\"; defn mid_val() -> Int { term leaf_val(); };";
    let leaf_one = "defn leaf_val() -> Int { term 1; };";
    let leaf_two = "defn leaf_val() -> Int { term 2; };";
    assert_eq!(leaf_one.len(), leaf_two.len());
    fs::write(&leaf, leaf_one).unwrap();
    fs::write(&mid, mid_src).unwrap();

    let resolve = |resolver: &mut ImportResolver| {
        let items = vec![TopLevel::Import(Import::literal("mid", vec![]))];
        resolver.resolve_imports(items, &main)
    };

    let mut resolver = ImportResolver::new().with_parse_cache();

    let check = |resolver: &mut ImportResolver, hits, success| {
        let mut fresh = ImportResolver::new();
        let warm = resolve(resolver);
        let cold = resolve(&mut fresh);
        assert_eq!(resolver.resolved_paths, fresh.resolved_paths);
        assert_eq!(resolver.missing_candidates, fresh.missing_candidates);
        assert_eq!(resolver.item_origins, fresh.item_origins);
        assert_eq!(resolver.reused_modules(), hits);
        assert_eq!(fresh.reused_modules(), 0);
        if success {
            let warm = hir::lower_checked_typed(&warm.unwrap(), &TypeUniverse::new()).unwrap();
            let cold = hir::lower_checked_typed(&cold.unwrap(), &TypeUniverse::new()).unwrap();
            assert_eq!(warm.callables.len(), 2);
            assert_eq!(warm, cold);
        } else {
            assert_eq!(warm.unwrap_err(), cold.unwrap_err());
        }
    };
    check(&mut resolver, 0, true);
    check(&mut resolver, 2, true);
    fs::write(&leaf, leaf_two).unwrap();
    check(&mut resolver, 1, true);
    resolver.resolve_imports(vec![], &main).unwrap();
    check(&mut resolver, 0, true);
    fs::write(&leaf, "defn leaf_val( -> Int {").unwrap();
    check(&mut resolver, 1, false);
    check(&mut resolver, 0, false);
    fs::write(&leaf, leaf_one).unwrap();
    check(&mut resolver, 0, true);
    check(&mut resolver, 2, true);
}
