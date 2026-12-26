// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! PE-5 C3 focused tests.

#[cfg(test)]
mod tests {
    use crate::backend::llvm::width_narrow::*;
    use crate::hir::ids::NodeId;
    use crate::hir::stmt::{HirStmt, HirStmtKind};

    #[test]
    fn width_selection_uses_smallest_signed_containing_width() {
        assert_eq!(narrow_width_for_hull(-128, 127, 64), Some(SlotWidth::I8));
        assert_eq!(narrow_width_for_hull(-129, 127, 64), Some(SlotWidth::I16));
        assert_eq!(
            narrow_width_for_hull(-32768, 32767, 64),
            Some(SlotWidth::I16)
        );
        assert_eq!(narrow_width_for_hull(-32769, 0, 64), Some(SlotWidth::I32));
        assert_eq!(
            narrow_width_for_hull(i32::MIN as i64, i32::MAX as i64, 64),
            Some(SlotWidth::I32)
        );
        assert_eq!(narrow_width_for_hull(i32::MIN as i64 - 1, 0, 64), None);
        // An i32 target word (wasm32) only narrows below i32.
        assert_eq!(narrow_width_for_hull(-128, 127, 32), Some(SlotWidth::I8));
        assert_eq!(
            narrow_width_for_hull(-32768, 32767, 32),
            Some(SlotWidth::I16)
        );
        assert_eq!(narrow_width_for_hull(0, 100_000, 32), None);
        assert_eq!(narrow_width_for_hull(1, 0, 64), None);
    }

    fn find_x_let(stmts: &[HirStmt]) -> Option<NodeId> {
        for stmt in stmts {
            match &stmt.kind {
                HirStmtKind::Let { name, .. } if name == "x" => return Some(stmt.id),
                HirStmtKind::Guarded(_, body)
                | HirStmtKind::Block(body)
                | HirStmtKind::SyncBlock(body)
                | HirStmtKind::Defer(body)
                | HirStmtKind::Mutex(body) => {
                    if let Some(id) = find_x_let(body) {
                        return Some(id);
                    }
                }
                HirStmtKind::Foreach { body, .. } => {
                    if let Some(id) = find_x_let(body) {
                        return Some(id);
                    }
                }
                HirStmtKind::Match { arms, .. } => {
                    for arm in arms {
                        if let Some(id) = find_x_let(&arm.body) {
                            return Some(id);
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn fact_layer_for(source: &str) -> (crate::hir::HirFactLayer, NodeId) {
        let tokens = crate::lexer::tokenize(source).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, source);
        let items = parser.parse_program().expect("parse");
        let program = crate::hir::lower_program(&items);
        let layer = crate::hir::build_fact_layer(&program, crate::hir::FactContext::default());
        let callable = program
            .callables
            .iter()
            .find(|callable| callable.name == "f")
            .expect("callable f");
        let id = find_x_let(&callable.body.statements).expect("let x");
        (layer, id)
    }

    #[test]
    fn producer_union_accepts_straight_line_and_acyclic_branch_joins() {
        let (layer, id) = fact_layer_for("defn f() -> Int { let x: Int = 1; x = 2; term x; };\n");
        let plan = plan_generation_union(&layer, id, 64).expect("proven union");
        assert_eq!(plan.width, SlotWidth::I8);
        assert!(!plan.facts.is_empty(), "proven union must link facts");

        let (layer, id) = fact_layer_for(
            "defn f(c: Bool) -> Int { let x: Int = 1; when c { x = 200; }; term x; };\n",
        );
        let plan = plan_generation_union(&layer, id, 64).expect("branch-join union");
        assert_eq!(
            plan.width,
            SlotWidth::I16,
            "the union [1, 200] needs i16 even though the join is defeated"
        );
    }

    #[test]
    fn producer_union_rejects_unknown_loop_and_unbounded_producers() {
        let (layer, id) =
            fact_layer_for("defn f(n: Int) -> Int { let x: Int = 0; x = n; term x; };\n");
        let result = plan_generation_union(&layer, id, 64);
        assert!(
            matches!(
                result,
                Err(WidthReject::MissingProducer(_) | WidthReject::UnboundedProducer(_))
            ),
            "unknown producer must fail closed: {result:?}"
        );

        let (layer, id) = fact_layer_for(
            "defn f(n: Int) -> Int { let x: Int = 0; foreach i in 0..n { x = x + 1; }; term x; };\n",
        );
        let reject = plan_generation_union(&layer, id, 64).expect_err("loop join defeated");
        assert!(matches!(reject, WidthReject::Defeated { .. }), "{reject:?}");
        assert!(
            reject.reason().contains("loop-join"),
            "forced-failure control must name the defeated premise: {}",
            reject.reason()
        );
    }
}

#[cfg(test)]
mod backend_tests {
    use crate::backend::llvm::LlvmBackend;
    use crate::backend::register_types::register_typedefs;
    use crate::type_universe::TypeUniverse;

    fn compile(source: &str) -> String {
        let tokens = crate::lexer::tokenize(source).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, source);
        let mut items = parser.parse_program().expect("parse");
        let mut universe = TypeUniverse::new();
        register_typedefs(&mut items, &mut universe, 64).expect("register types");
        LlvmBackend::new()
            .with_type_universe(universe)
            .with_force_emit_all(true)
            .generate(&items, None)
    }

    fn body<'a>(ir: &'a str, name: &str) -> &'a str {
        let marker = format!("@{name}(");
        let start = ir
            .find(&marker)
            .unwrap_or_else(|| panic!("missing @{name}:\n{ir}"));
        let start = ir[..start].rfind("define ").unwrap_or(start);
        let end = ir[start..]
            .find("\n}\n")
            .map(|offset| start + offset)
            .unwrap_or(ir.len());
        &ir[start..end]
    }

    #[test]
    fn private_slots_narrow_to_i8_i16_i32_with_signed_seams() {
        let ir = compile("defn f() -> Int { let x: Int = 1; x = x + 2; term x; };\n");
        let b = body(&ir, "f");
        assert!(b.contains("alloca i8"), "{b}");
        assert!(b.contains("trunc i64"), "{b}");
        assert!(b.contains("sext i8"), "{b}");
        assert!(!b.contains("alloca i64"), "{b}");

        let ir = compile("defn f() -> Int { let x: Int = 100; x = 200; term x; };\n");
        assert!(body(&ir, "f").contains("alloca i16"), "{}", body(&ir, "f"));

        let ir = compile("defn f() -> Int { let x: Int = 40000; x = 40001; term x; };\n");
        assert!(body(&ir, "f").contains("alloca i32"), "{}", body(&ir, "f"));

        let ir = compile("defn f() -> Int { let x: Int = -200; x = x - 1; term x; };\n");
        let b = body(&ir, "f");
        assert!(b.contains("alloca i16"), "{b}");
        assert!(b.contains("sext i16"), "{b}");
    }

    #[test]
    fn unproven_loop_and_observed_slots_stay_at_target_width() {
        let cases = [
            "defn f(n: Int) -> Int { let x: Int = 0; x = n; term x; };\n",
            "defn f(n: Int) -> Int { let x: Int = 0; foreach i in 0..n { x = x + 1; }; term x; };\n",
            "defn f() -> Int { let x: Int = 1; x = 2; let s: Int = x::StorageClass; term x + s; };\n",
            "defn take(p: Ptr<const Int>) -> Int { term 0; };\ndefn f() -> Int { let x: Int = 1; x = 2; let t: Int = take(&x); term x + t; };\n",
        ];
        for source in cases {
            let ir = compile(source);
            let b = body(&ir, "f");
            assert!(
                b.contains("alloca i64"),
                "unexpected narrow slot for {source}:\n{b}"
            );
            assert!(
                !b.contains("alloca i8") && !b.contains("alloca i16") && !b.contains("alloca i32"),
                "slot narrowed despite an unproven/observed premise for {source}:\n{b}"
            );
        }
    }
}

#[cfg(test)]
mod census_tests {
    use crate::backend::llvm::LlvmBackend;
    use crate::backend::register_types::register_typedefs;
    use crate::proof_census::{SiteKind, SiteRecord, Status};
    use crate::type_universe::TypeUniverse;
    use std::sync::Mutex;

    static CENSUS_ENV_LOCK: Mutex<()> = Mutex::new(());

    fn compile(source: &str) -> String {
        let tokens = crate::lexer::tokenize(source).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, source);
        let mut items = parser.parse_program().expect("parse");
        let mut universe = TypeUniverse::new();
        register_typedefs(&mut items, &mut universe, 64).expect("register types");
        LlvmBackend::new()
            .with_type_universe(universe)
            .with_force_emit_all(true)
            .generate(&items, None)
    }

    fn run_census(source: &str, tag: &str) -> (String, Vec<SiteRecord>) {
        let _guard = CENSUS_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let path = std::env::temp_dir().join(format!(
            "briev-pe5-c3-{tag}-{}-{}.jsonl",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        // SAFETY: only this test module mutates these diagnostic env vars, and
        // CENSUS_ENV_LOCK serializes its tests. The census scope reads them on
        // this thread; no other thread consumes BRIEV_PROOF_CENSUS during unit
        // tests that use LlvmBackend::generate directly.
        unsafe {
            std::env::set_var("BRIEV_PROOF_CENSUS", "jsonl");
            std::env::set_var("BRIEV_PROOF_CENSUS_OUT", &path);
        }
        let ir = {
            let _scope = crate::proof_census::scope();
            compile(source)
        };
        unsafe {
            std::env::remove_var("BRIEV_PROOF_CENSUS");
            std::env::remove_var("BRIEV_PROOF_CENSUS_OUT");
        }
        let text = std::fs::read_to_string(&path).expect("census output written");
        let _ = std::fs::remove_file(&path);
        let records = text
            .lines()
            .filter_map(|line| serde_json::from_str::<SiteRecord>(line).ok())
            .collect();
        (ir, records)
    }

    #[test]
    fn proven_slot_records_consumed_facts_and_loop_control_records_missing() {
        let (ir, records) = run_census(
            "defn f() -> Int { let x: Int = 1; x = x + 2; term x; };\n",
            "proven",
        );
        assert!(ir.contains("alloca i8"), "proven slot must narrow");
        let consumed: Vec<&SiteRecord> = records
            .iter()
            .filter(|r| r.kind == SiteKind::ScalarWidth && r.status == Status::Consumed)
            .collect();
        assert!(
            !consumed.is_empty(),
            "positive floor: proven slot must record at least one consumed range fact"
        );
        assert_eq!(
            consumed[0].consumer.as_deref(),
            Some(super::super::width_narrow::CONSUMER_ID)
        );

        let (ir, records) = run_census(
            "defn f(n: Int) -> Int { let x: Int = 0; foreach i in 0..n { x = x + 1; }; term x; };\n",
            "loop",
        );
        assert!(
            ir.contains("alloca i64"),
            "loop-join control must keep the wide slot"
        );
        let missing: Vec<&SiteRecord> = records
            .iter()
            .filter(|r| {
                r.kind == SiteKind::ScalarWidth
                    && r.status == Status::MissingFact
                    && r.defeated_term
                        .as_deref()
                        .is_some_and(|term| term.contains("loop-join"))
            })
            .collect();
        assert!(
            !missing.is_empty(),
            "forced-failure control must record the defeated loop-join premise"
        );
    }
}
