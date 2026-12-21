// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! H0d corpus audit: every parsed `.bv` in Tier-1 + stdlib lowers to verified
//! HIR; unsupported syntax is counted. The totals are a downward baseline for
//! H1 normalization.

use briev_compiler::casting::graph::CastingGraph;
use briev_compiler::hir::walk::{walk_body, walk_expr};
use briev_compiler::hir::{annotate_types, lower_program, unsupported_counts, verify};
use briev_compiler::type_universe::TypeUniverse;
use std::path::{Path, PathBuf};

const PROJECT_ROOT: &str = env!("CARGO_MANIFEST_DIR");
// 2026-11-03: 56 -> 60. The new arena/intrinsic regression fixtures
// (arena_scope_reset, arena_scope_reset_rejected, arena_free_cast) use
// VolatileStore#/VolatileLoad#/Free#/Ptr casts, which surface as
// `plugin-intercept` unsupported nodes when lower_program runs on raw source
// (no plugin expansion). H3/H4 lower these; the baseline stays downward.
// 2026-11-05 (H4): the last unsupported surface — PluginIntercept — is a
// proper HIR node (args/receiver/type_args/chain_refs), so the whole corpus
// lowers with zero `Other` nodes. The ratchet is now absolute: any new
// unsupported expression fails this test.
const BASELINE_EXPRESSIONS: usize = 0;
const BASELINE_STATEMENTS: usize = 0;
// 2026-12-21: pin identities so an unrelated addition cannot hide a lost
// file. Update the manifest for deliberate removals and audit additions too.
const CORPUS: &str = include_str!("fixtures/hir_corpus.txt");

// Positive floor for raw HIR casts whose source endpoint is already known.
// This is raw lowering coverage, not checked cast-path resolution.
const RAW_HIR_KNOWN_SOURCE_FLOOR: usize = 1;

#[derive(Default)]
struct CastCensus {
    sources: usize,
    missing_sources: usize,
    via_paths: usize,
    via_without_source: usize,
}

impl CastCensus {
    fn total(&self) -> usize {
        self.sources + self.missing_sources
    }
    fn add(&mut self, other: &Self) {
        self.sources += other.sources;
        self.missing_sources += other.missing_sources;
        self.via_paths += other.via_paths;
        self.via_without_source += other.via_without_source;
    }
}

fn cast_census(program: &briev_compiler::hir::HirProgram) -> CastCensus {
    let mut census = CastCensus::default();
    let mut count = |expr: &briev_compiler::hir::expr::HirExpr| {
        let briev_compiler::hir::expr::HirExprKind::Cast { inner, via, .. } = &expr.kind else {
            return;
        };
        let has_source = inner.ty.is_some();
        if has_source {
            census.sources += 1;
        } else {
            census.missing_sources += 1;
        }
        if via.is_some() {
            census.via_paths += 1;
            if !has_source {
                census.via_without_source += 1;
            }
        }
    };
    for callable in &program.callables {
        if let Some(contract) = &callable.contract {
            for expr in contract.expressions() {
                walk_expr(expr, &mut count);
            }
        }
        walk_body(&callable.body.statements, &mut count);
    }
    for global in &program.globals {
        if let Some(expr) = &global.expr {
            walk_expr(expr, &mut count);
        }
    }
    for (_, expr) in &program.const_exprs {
        walk_expr(expr, &mut count);
    }
    for init in &program.inits {
        if let Some(expr) = &init.value {
            walk_expr(expr, &mut count);
        }
        walk_body(&init.body, &mut count);
    }
    census
}

fn bv_files(root: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = std::fs::read_dir(root)
        .map_err(|err| format!("failed to read directory {}: {err}", root.display()))?;
    for entry in entries {
        let entry =
            entry.map_err(|err| format!("failed to read entry in {}: {err}", root.display()))?;
        let path = entry.path();
        let metadata = entry
            .file_type()
            .map_err(|err| format!("failed to inspect {}: {err}", path.display()))?;
        if metadata.is_symlink() {
            return Err(format!(
                "unexpected symbolic link in corpus: {}",
                path.display()
            ));
        }
        if metadata.is_dir() {
            bv_files(&path, out)?;
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("bv") {
            out.push(path);
        }
    }
    Ok(())
}

fn check_manifest(expected: &str, files: &[PathBuf]) -> Result<(), String> {
    let known: Vec<_> = expected.lines().collect();
    if known.is_empty() || known.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err("expected a nonempty, sorted, unique HIR corpus manifest".into());
    }
    let missing: Vec<_> = known
        .into_iter()
        .filter(|name| {
            files
                .binary_search_by(|path| path.as_path().cmp(Path::new(name)))
                .is_err()
        })
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "known .bv files missing from census:\n{}",
            missing.join("\n")
        ));
    }
    Ok(())
}

#[test]
fn corpus_lowers_with_verified_ids_and_bounded_unsupported_syntax() {
    let root = Path::new(PROJECT_ROOT);
    let mut files = Vec::new();
    for (directory, floor) in [("tests/tier1", 168), ("lib/std", 107)] {
        let start = files.len();
        bv_files(&root.join(directory), &mut files).unwrap_or_else(|err| panic!("{err}"));
        let count = files.len() - start;
        assert!(
            count >= floor,
            "{directory}: discovered {count}, expected at least {floor}"
        );
        println!("HIR_DISCOVERED root={directory} files={count}");
    }
    let mut relative: Vec<_> = files
        .iter()
        .map(|path| path.strip_prefix(root).unwrap().to_path_buf())
        .collect();
    relative.sort();
    check_manifest(CORPUS, &relative).unwrap_or_else(|err| panic!("{err}"));
    files.sort();

    let mut expressions = 0usize;
    let mut statements = 0usize;
    let mut parsed = 0usize;
    let mut before_casts = CastCensus::default();
    let mut after_casts = CastCensus::default();
    let universe = TypeUniverse::new();
    let graph = CastingGraph::new();
    let mut worst: Vec<(usize, String)> = Vec::new();
    let mut tags: std::collections::BTreeMap<&'static str, usize> =
        std::collections::BTreeMap::new();
    for path in &files {
        let source = std::fs::read_to_string(path)
            .unwrap_or_else(|err| panic!("{}: read failed: {err}", path.display()));
        let tokens = briev_compiler::lexer::tokenize(&source)
            .unwrap_or_else(|err| panic!("{}: lex failed: {err:?}", path.display()));
        let mut parser = briev_compiler::parser::Parser::new(tokens, &source);
        let items = parser
            .parse_program()
            .unwrap_or_else(|err| panic!("{}: parse failed: {err:?}", path.display()));
        parsed += 1;
        let mut program = lower_program(&items);
        verify(&program).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
        let counts = unsupported_counts(&program);
        before_casts.add(&cast_census(&program));
        annotate_types(&mut program, &universe, &graph);
        after_casts.add(&cast_census(&program));
        expressions += counts.expressions;
        statements += counts.statements;
        for (tag, count) in &counts.expression_tags {
            *tags.entry(*tag).or_insert(0) += *count;
        }
        worst.push((
            counts.total(),
            path.strip_prefix(root)
                .unwrap_or(path)
                .display()
                .to_string(),
        ));
    }
    assert_eq!(
        parsed,
        files.len(),
        "not all discovered .bv files were parsed"
    );
    worst.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    println!(
        "HIR_UNSUPPORTED files={parsed} expressions={expressions} statements={statements} total={}",
        expressions + statements
    );
    let mut tag_rows: Vec<_> = tags.into_iter().collect();
    tag_rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    for (tag, count) in tag_rows {
        println!("HIR_UNSUPPORTED_TAG {count:4} {tag}");
    }
    for (count, path) in worst.iter().take(12) {
        println!("HIR_UNSUPPORTED_FILE {count:4} {path}");
    }
    println!(
        "RAW_HIR_CAST_SOURCE files={parsed} total={} known_source={} unresolved_source={} via_paths={}",
        before_casts.total(),
        before_casts.sources,
        before_casts.missing_sources,
        before_casts.via_paths
    );
    assert_eq!(
        before_casts.via_paths, 0,
        "raw HIR must not carry checked cast-path resolutions"
    );
    assert!(
        before_casts.sources >= RAW_HIR_KNOWN_SOURCE_FLOOR,
        "raw HIR known-source cast floor: {} < {RAW_HIR_KNOWN_SOURCE_FLOOR}",
        before_casts.sources
    );
    // Isolated raw inputs lack import and plugin expansion. A route here
    // measures annotation coverage only. Checked lowering has its own gate.
    println!(
        "ANNOTATED_HIR_CAST_SOURCE files={parsed} total={} known_source={} unresolved_source={} via_paths={}",
        after_casts.total(),
        after_casts.sources,
        after_casts.missing_sources,
        after_casts.via_paths
    );
    assert_eq!(before_casts.total(), after_casts.total());
    assert_eq!(after_casts.via_without_source, 0);
    assert!(after_casts.via_paths > 0, "no cast routes observed");
    assert!(
        expressions <= BASELINE_EXPRESSIONS,
        "unsupported expression count grew: {expressions} > {BASELINE_EXPRESSIONS}"
    );
    assert!(
        statements <= BASELINE_STATEMENTS,
        "unsupported statement count grew: {statements} > {BASELINE_STATEMENTS}"
    );
}

#[test]
fn known_path_omission_is_detected_even_with_an_extra_file() {
    let files = [
        PathBuf::from("lib/std/a.bv"),
        PathBuf::from("tests/tier1/extra.bv"),
    ];
    let err = check_manifest("lib/std/a.bv\ntests/tier1/b.bv", &files).unwrap_err();
    assert!(err.contains("tests/tier1/b.bv"), "{err}");
    check_manifest("lib/std/a.bv", &files).expect("additional programs must be audited");
}

#[test]
fn empty_inputs_are_rejected() {
    assert!(check_manifest("", &[]).is_err());
    assert!(check_manifest("lib/std/a.bv", &[]).is_err());
    assert!(
        check_manifest("a.bv\na.bv", &[])
            .unwrap_err()
            .contains("unique")
    );
}

fn parse_items(source: &str) -> Vec<briev_compiler::ast::TopLevel> {
    let tokens =
        briev_compiler::lexer::tokenize(source).expect("synthetic control: tokenize failed");
    let mut parser = briev_compiler::parser::Parser::new(tokens, source);
    parser
        .parse_program()
        .expect("synthetic control: parse failed")
}

#[test]
fn raw_cast_census_separates_known_and_unresolved_sources() {
    let known = lower_program(&parse_items(
        "defn known() -> Float { term 1 as Float; };\n",
    ));
    let counts = cast_census(&known);
    assert_eq!(counts.total(), 1);
    assert_eq!(counts.sources, 1);
    assert_eq!(counts.missing_sources, 0);
    assert_eq!(counts.via_paths, 0);

    let unresolved = lower_program(&parse_items(
        "defn probe(x: Int) -> Float { term unknown(x) as Float; };\n",
    ));
    let counts = cast_census(&unresolved);
    assert_eq!(counts.total(), 1);
    assert_eq!(counts.sources, 0);
    assert_eq!(counts.missing_sources, 1);
    assert_eq!(counts.via_paths, 0);
}
