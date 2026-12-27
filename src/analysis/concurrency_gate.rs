// ── Concurrency Gate ──────────────────────────────────────────────────
// 2026-08-01 (Phase 3c): Frontend-computed (rule: frontend-driven dispatch)
// check that no pair of reactive txns can fire together implicitly.
//
// For every unordered pair of reactive txns (A, B):
//   1. sat = check_satisfiable(pre_A, pre_B)
//   2. xor_overlap = (A.writes ∩ (B.reads ∪ B.writes)) ≠ ∅ OR
//                    (B.writes ∩ A.reads) ≠ ∅
//   3. If !sat OR xor_overlap → safe without classification (mutually
//      exclusive, or sequential-by-dependency).
//   4. Else (eligible to fire together): the pair must be classified — both
//      `async` (explicit simultaneous firing) or both `sync<group>` (same
//      group barrier). Otherwise → hard compile error (rule #21: no implicit
//      concurrency).
//
// Generated entry/script nodes are NEVER async and NEVER sync<group>, so a
// generated node overlapping a user node with no XOR dependency is DENIED
// (the intended behavior). Two entry! nodes with mutually exclusive commands
// are UNSAT (check_satisfiable detects `cmd == "a"` vs `cmd == "b"`) → legal
// subcommand dispatch.

use crate::analysis::resource_effects::{ResourceEffects, ResourceMap, analyze_resource_effects};
use crate::ast::{BinaryOpKind, Expr, TopLevel};
use crate::backend::{collect_assigned_identifiers, collect_read_identifiers};
use crate::proof_engine::check_satisfiable;
use std::borrow::Borrow;
use std::cell::LazyCell;
use std::collections::{BTreeSet, HashSet};

/// A reactive transaction and its classification context.
struct ReactiveTxn<'a> {
    name: &'a str,
    pre: &'a Expr,
    body: &'a [crate::ast::Statement],
    is_async: bool,
    /// sync<group> domains the node belongs to (empty = not group-classified).
    sync_groups: Vec<String>,
}

/// Run the gate over all reactive txns. Returns a list of error messages
/// (one per unclassified eligible pair), empty when the program is legal.
pub fn run_concurrency_gate(items: &[TopLevel]) -> Vec<String> {
    check_pairs(items, || analyze_resource_effects(items, &HashSet::new()))
}

/// Same pairwise gate using an already-computed interprocedural effect map.
/// The caller can supply a map already computed from the same items.
pub fn run_concurrency_gate_with_resources(
    items: &[TopLevel],
    resources: &ResourceMap,
) -> Vec<String> {
    check_pairs(items, || resources)
}

fn check_pairs<R: Borrow<ResourceMap>>(
    items: &[TopLevel],
    build_resources: impl FnOnce() -> R,
) -> Vec<String> {
    let txns = collect_reactive(items);
    if txns.len() < 2 {
        return Vec::new();
    }
    // 2026-12-27: AssemBLOCK paid for a full region walk without a pair
    // that could use it. Construct the map once, at the first viable pair.
    let resources = LazyCell::new(build_resources);
    let guard_inputs = super::thread_plan::guard_inputs(items, true);
    let mut errors = Vec::new();
    for i in 0..txns.len() {
        for j in (i + 1)..txns.len() {
            let a = &txns[i];
            let b = &txns[j];
            if let Some(msg) =
                check_pair(a, b, &guard_inputs, || LazyCell::force(&resources).borrow())
            {
                errors.push(msg);
            }
        }
    }
    errors
}

/// Collect all reactive transactions (direct + sync<group>-wrapped).
fn collect_reactive(items: &[TopLevel]) -> Vec<ReactiveTxn<'_>> {
    let mut out = Vec::new();
    for item in items {
        match item {
            TopLevel::Transaction(t) => {
                // 2026-09-14 (machine-entry plan): bootstrap nodes run once at
                // the machine's beginning — they are not reactor-dispatched,
                // so the pairwise eligibility gate does not apply.
                if t.is_reactive && !has_bootstrap_modifier(t) {
                    out.push(ReactiveTxn {
                        name: &t.name,
                        pre: &t.contract.pre_condition,
                        body: &t.body,
                        is_async: t.is_async,
                        sync_groups: vec![],
                    });
                }
            }
            TopLevel::SyncGroup {
                domains,
                item: inner,
            } => {
                if let TopLevel::Transaction(t) = inner.as_ref() {
                    if t.is_reactive && !has_bootstrap_modifier(t) {
                        out.push(ReactiveTxn {
                            name: &t.name,
                            pre: &t.contract.pre_condition,
                            body: &t.body,
                            is_async: t.is_async,
                            sync_groups: domains.clone(),
                        });
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// 2026-09-14 (machine-entry plan): the `bootstrap` modifier marks the
/// authored program entry (pre-reactor machine beginning).
fn has_bootstrap_modifier(t: &crate::ast::Transaction) -> bool {
    t.modifiers.iter().any(|m| m.name == "bootstrap")
}

/// Check one unordered pair. Returns Some(error) if the pair is eligible to
/// fire together but unclassified.
fn check_pair<'a>(
    a: &ReactiveTxn<'_>,
    b: &ReactiveTxn<'_>,
    guard_inputs: &BTreeSet<String>,
    effects: impl FnOnce() -> &'a ResourceMap,
) -> Option<String> {
    if sampled_relations_exclude(a.pre, b.pre, guard_inputs) || !check_satisfiable(a.pre, b.pre) {
        // Mutually exclusive preconditions → can never both fire.
        return None;
    }
    let resources = effects();
    let a_effects = resources.of(a.name);
    let b_effects = resources.of(b.name);
    if xor_overlap(a, b, &a_effects, &b_effects) {
        // Read-write overlap → sequential-by-dependency (one depends on the
        // other's writes), no simultaneous firing.
        return None;
    }
    if a_effects.opaque_pointer_writes || b_effects.opaque_pointer_writes {
        let who = if a_effects.opaque_pointer_writes {
            a.name
        } else {
            b.name
        };
        return Some(format!(
            "nodes '{}' and '{}' can fire together, and '{}' writes through a pointer whose underlying state root is not statically known. Use a typed pointer/slice rooted in a named state field, or keep the nodes on one worker",
            a.name, b.name, who
        ));
    }
    // Eligible to fire together — must be classified.
    let both_async = a.is_async && b.is_async;
    let same_group = a.sync_groups.iter().any(|g| b.sync_groups.contains(g));
    classify_eligible_pair(both_async, same_group, a, b)
}

/// 2026-12-16 (#291): pairwise reactor eligibility compares the same
/// sampled operands. Live cross-worker guard reads have separate checks.
fn sampled_relations_exclude(a: &Expr, b: &Expr, inputs: &BTreeSet<String>) -> bool {
    let (Expr::BinaryOp(_, lhs_a, rhs_a), Expr::BinaryOp(_, lhs_b, rhs_b)) = (a, b) else {
        return false;
    };
    let admitted = |expr: &Expr| match expr {
        Expr::Identifier(name) => inputs.contains(name),
        Expr::Decimal(_) => true,
        _ => false,
    };
    admitted(lhs_a) && admitted(rhs_a) && comparisons_are_disjoint(a, b)
}

/// Disjoint orderings over the same pair of sampled operands. Callers must
/// establish that the guards refer to the same observations.
pub(super) fn comparisons_are_disjoint(a: &Expr, b: &Expr) -> bool {
    let (Expr::BinaryOp(op_a, lhs_a, rhs_a), Expr::BinaryOp(op_b, lhs_b, rhs_b)) = (a, b) else {
        return false;
    };
    let Some(mask_a) = relation_mask(*op_a) else {
        return false;
    };
    let Some(mask_b) = relation_mask(*op_b) else {
        return false;
    };
    if lhs_a == lhs_b && rhs_a == rhs_b {
        return mask_a & mask_b == 0;
    }
    if lhs_a == rhs_b && rhs_a == lhs_b {
        let reversed = (mask_b & 0b010) | ((mask_b & 0b001) << 2) | ((mask_b & 0b100) >> 2);
        return mask_a & reversed == 0;
    }
    false
}

/// Each bit denotes an admissible ordering: less, equal, greater.
fn relation_mask(op: BinaryOpKind) -> Option<u8> {
    use BinaryOpKind::*;
    Some(match op {
        Lt => 0b001,
        Eq => 0b010,
        Gt => 0b100,
        Le => 0b011,
        Ge => 0b110,
        Neq => 0b101,
        _ => return None,
    })
}

/// 2026-08-09 (Phase 10, Slice D): the pure classification decision for an
/// ELIGIBLE pair (preconditions satisfiable + XOR overlap resolved). Extracted
/// so Kani can prove the gate is total and sound: an eligible pair is ACCEPTED
/// exactly when it is classified (both async or a shared sync group), and
/// REJECTED (an error) exactly when it is not — no unclassified eligible pair
/// ever reaches execution.
fn classify_eligible_pair(
    both_async: bool,
    same_group: bool,
    a: &ReactiveTxn<'_>,
    b: &ReactiveTxn<'_>,
) -> Option<String> {
    if both_async || same_group {
        return None;
    }
    Some(format!(
        "nodes '{}' and '{}' can fire together; declare 'async' on both or \
         'sync<group>' on both (no implicit concurrency)",
        a.name, b.name
    ))
}

/// XOR read-write overlap: A writes what B reads/writes, or B writes what A
/// reads. Uses the full body write/read sets (rule: frontend-computed).
fn xor_overlap(
    a: &ReactiveTxn<'_>,
    b: &ReactiveTxn<'_>,
    a_effects: &ResourceEffects,
    b_effects: &ResourceEffects,
) -> bool {
    // #275: when both summaries carry complete affine regions, disjoint
    // ranges of one state array are independent (eligible to fire together)
    // rather than sequential-by-dependency. Incomplete/pathological cases keep
    // the old name-granular conservative fallback below.
    if a_effects.regions_complete && b_effects.regions_complete {
        return a_effects.races_with(b_effects).is_some();
    }
    // Union the interprocedural resource roots (which include pointer/slice
    // writes mapped from callee parameters) with the direct identifier sets.
    // The latter keep hand-built transactions and local-variable probes exact.
    let a_writes: HashSet<String> = a_effects
        .writes
        .iter()
        .cloned()
        .chain(collect_assigned_identifiers(a.body))
        .collect();
    let a_reads: HashSet<String> = a_effects
        .reads
        .iter()
        .cloned()
        .chain(collect_read_identifiers(a.body))
        .collect();
    let b_writes: HashSet<String> = b_effects
        .writes
        .iter()
        .cloned()
        .chain(collect_assigned_identifiers(b.body))
        .collect();
    let b_reads: HashSet<String> = b_effects
        .reads
        .iter()
        .cloned()
        .chain(collect_read_identifiers(b.body))
        .collect();
    !a_writes.is_disjoint(&b_reads)
        || !a_writes.is_disjoint(&b_writes)
        || !b_writes.is_disjoint(&a_reads)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::{Contract, Statement, Transaction};
    use crate::lexer::tokenize;
    use crate::parser::Parser;

    fn txn(name: &str, pre: &str, body: &[&str]) -> TopLevel {
        let body: Vec<Statement> = body
            .iter()
            .map(|s| {
                let tokens = tokenize(s).unwrap();
                let mut p = Parser::new(tokens, s);
                p.parse_statement().unwrap()
            })
            .collect();
        let pre_tokens = tokenize(pre).unwrap();
        let mut p = Parser::new(pre_tokens, pre);
        let pre_expr = p.parse_expression().unwrap();
        TopLevel::Transaction(Transaction {
            variadic_param: None,
            name: name.into(),
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: vec![],
            contract: Contract {
                pre_condition: pre_expr,
                post_condition: Expr::Bool(true),
                watchdog: None,
                span: None,
                explicit: true,
                post_authority: false,
            },
            body,
            metadata: std::collections::HashMap::new(),
            derivation: None,
            modifiers: vec![],
            span: None,
            doc: None,
        })
    }

    #[test]
    fn test_mutually_exclusive_commands_are_legal() {
        // Two entry!-shaped nodes with different commands: pre_A ∧ pre_B is
        // UNSAT (`cmd == "build"` vs `cmd == "run"`) → no classification
        // needed (legal subcommand dispatch).
        let items = vec![
            txn("build", r#"entry_cmd() == "build""#, &["term;"]),
            txn("run", r#"entry_cmd() == "run""#, &["term;"]),
        ];
        let errors = run_concurrency_gate(&items);
        assert!(
            errors.is_empty(),
            "mutually exclusive commands must be legal; got: {errors:?}"
        );
    }

    #[test]
    fn resources_are_requested_once_and_only_for_eligible_pairs() {
        let excluded = [
            txn("build", r#"entry_cmd() == "build""#, &["term;"]),
            txn("run", r#"entry_cmd() == "run""#, &["term;"]),
        ];
        for items in [&excluded[..0], &excluded[..1], &excluded[..]] {
            let errors = check_pairs::<ResourceMap>(items, || panic!("unused resource map"));
            assert!(errors.is_empty(), "{errors:?}");
        }
        let items = [
            txn("first", "true", &["term;"]),
            txn("second", "true", &["term;"]),
            txn("third", "true", &["term;"]),
        ];
        let resources = analyze_resource_effects(&items, &HashSet::new());
        let mut builds = 0;
        let errors = check_pairs(&items, || {
            builds += 1;
            &resources
        });
        assert_eq!(builds, 1);
        assert_eq!(errors.len(), 3);
        assert_eq!(
            errors,
            run_concurrency_gate_with_resources(&items, &resources)
        );
    }

    #[test]
    fn sampled_integer_guards_exclude_only_disjoint_relations() {
        let run = |source: &str, first: &str, second: &str| {
            let tokens = tokenize(source).unwrap();
            let mut items = Parser::new(tokens, source).parse_program().unwrap();
            items.push(txn("left", first, &["term;"]));
            items.push(txn("right", second, &["term;"]));
            run_concurrency_gate(&items)
        };
        let ordinary = "let x: Int = 0; let capacity: Int = 3;";
        for (first, second) in [
            ("x < capacity", "x == capacity"),
            ("x < capacity", "capacity < x"),
            ("x == capacity", "x > capacity"),
            ("x < 3", "3 == x"),
        ] {
            assert!(run(ordinary, first, second).is_empty(), "{first}, {second}");
        }
        for (first, second) in [
            ("x <= capacity", "capacity == x"),
            ("x < capacity", "x == 3"),
            ("read() < capacity", "read() == capacity"),
        ] {
            assert_eq!(run(ordinary, first, second).len(), 1, "{first}, {second}");
        }
        for exposed in ["vol let x: Int = 0;", "let x: Int = 0; let addr: Ptr = &x;"] {
            assert_eq!(run(exposed, "x < 3", "x == 3").len(), 1, "{exposed}");
        }
    }

    #[test]
    fn test_xor_overlap_is_legal_without_classification() {
        // A writes x, B reads x → sequential-by-dependency (no simultaneous
        // firing) → no classification needed.
        let items = vec![
            txn("produce", "true", &["x = 1;", "term;"]),
            txn("consume", "true", &["term x;"]),
        ];
        let errors = run_concurrency_gate(&items);
        assert!(
            errors.is_empty(),
            "read-write overlap must be legal without classification; got: {errors:?}"
        );
    }

    #[test]
    fn test_unclassified_eligible_pair_errors() {
        // Two disjoint-write nodes with `[true]` preconditions can fire
        // together and neither is async nor sync<group> → denied.
        let items = vec![
            txn("a", "true", &["x = 1;", "term;"]),
            txn("b", "true", &["y = 1;", "term;"]),
        ];
        let errors = run_concurrency_gate(&items);
        assert_eq!(errors.len(), 1, "unclassified eligible pair must error");
        assert!(
            errors[0].contains("can fire together"),
            "error must mention the pair; got: {}",
            errors[0]
        );
    }

    #[test]
    fn test_both_async_is_classified() {
        let mut a = txn("a", "true", &["x = 1;", "term;"]);
        let mut b = txn("b", "true", &["y = 1;", "term;"]);
        if let TopLevel::Transaction(t) = &mut a {
            t.is_async = true;
        }
        if let TopLevel::Transaction(t) = &mut b {
            t.is_async = true;
        }
        let errors = run_concurrency_gate(&[a, b]);
        assert!(
            errors.is_empty(),
            "both async must be classified; got: {errors:?}"
        );
    }

    // 2026-09-22 (plan 2026-09-22-electronics-participation-and-when-law,
    // Slice A): the gate's SAT probe understands unit literals and pin
    // accesses, so mutually-exclusive voltage guards on the SAME pin are
    // seen as unsatisfiable together — no false async/sync demand on
    // clock-sensitive electronics nodes.

    #[test]
    fn test_mutually_exclusive_voltage_guards_need_no_classification() {
        // Two electronics nodes gated on the same pin at different voltages
        // can never both fire — the gate must NOT demand classification.
        let a = txn(
            "clk_hi",
            "u1.sclk.voltage == 3.3V",
            &["d1.a = u1.vout;", "term;"],
        );
        let b = txn(
            "clk_lo",
            "u1.sclk.voltage == 1.8V",
            &["d2.a = u1.vout;", "term;"],
        );
        let errors = run_concurrency_gate(&[a, b]);
        assert!(
            errors.is_empty(),
            "mutually-exclusive voltage guards must be free of classification; got: {errors:?}"
        );
    }

    #[test]
    fn test_co_satisfiable_pin_writes_demand_classification() {
        // Same pin, SAME voltage, overlapping writes → eligible to fire
        // together → must classify.
        let a = txn(
            "a",
            "u1.sclk.voltage == 3.3V",
            &["d1.a = u1.vout;", "term;"],
        );
        let b = txn(
            "b",
            "u1.sclk.voltage == 3.3V",
            &["d2.a = u1.vout;", "term;"],
        );
        let errors = run_concurrency_gate(&[a, b]);
        assert!(
            errors.len() == 1,
            "co-satisfiable overlapping pin writes must demand classification; got: {errors:?}"
        );
        assert!(errors[0].contains("can fire together"), "{errors:?}");
    }

    #[test]
    fn test_software_const_eq_unsat_preserved() {
        // The original command-dispatch pattern still detects UNSAT.
        let a = txn("cmd_a", "entry_cmd() == \"a\"", &["x = 1;", "term;"]);
        let b = txn("cmd_b", "entry_cmd() == \"b\"", &["y = 1;", "term;"]);
        let errors = run_concurrency_gate(&[a, b]);
        assert!(
            errors.is_empty(),
            "entry_cmd() == \"a\" vs \"b\" must remain UNSAT; got: {errors:?}"
        );
    }

    fn run_source(source: &str) -> Vec<String> {
        let tokens = tokenize(source).unwrap();
        let mut parser = Parser::new(tokens, source);
        let items = parser.parse_program().unwrap();
        run_concurrency_gate(&items)
    }

    #[test]
    fn disjoint_array_ranges_are_eligible_and_require_classification() {
        let source = |async_kw: &str| {
            format!(
                "let acc: Int[16];\n\
                 {async_kw}node a [true][true] {{ foreach i in 0..8 {{ acc[i] = 1; }}; term; }};\n\
                 {async_kw}node b [true][true] {{ foreach i in 8..16 {{ acc[i] = 2; }}; term; }};"
            )
        };
        let errors = run_source(&source(""));
        assert_eq!(errors.len(), 1, "{errors:?}");
        assert!(errors[0].contains("can fire together"), "{errors:?}");
        let classified = run_source(&source("async "));
        assert!(classified.is_empty(), "{classified:?}");
    }

    #[test]
    fn overlapping_array_ranges_remain_a_dependency_not_an_eligible_pair() {
        let errors = run_source(
            "let acc: Int[16];\n\
             node a [true][true] { foreach i in 0..8 { acc[i] = 1; }; term; };\n\
             node b [true][true] { foreach i in 4..12 { acc[i] = 2; }; term; };",
        );
        assert!(errors.is_empty(), "{errors:?}");
    }
}

/// 2026-08-09 (Phase 10, Slice D): Kani proof of the concurrency gate's
/// classification decision. The gate is TOTAL and SOUND: for every eligible
/// pair, it accepts (None) exactly when the pair is classified (both async or
/// a shared sync group) and rejects (Some) exactly when it is not. Therefore
/// no unclassified eligible pair can reach execution — every program the
/// compiler accepts has every co-firable pair explicitly classified.
#[cfg(all(feature = "kani", feature = "kani_full"))]
mod kani_full_tests {
    use super::*;

    #[kani::proof]
    fn verify_classified_pair_is_accepted() {
        // For any booleans (any eligible pair's classification state): if the
        // pair is classified (both async OR same group), the gate returns None
        // (accepted) — a classified pair never errors.
        let both_async: bool = kani::any();
        let same_group: bool = kani::any();
        kani::assume(both_async || same_group);
        let a = ReactiveTxn {
            name: "a",
            pre: &Expr::Bool(true),
            body: &[],
            is_async: both_async,
            sync_groups: vec![],
        };
        let b = ReactiveTxn {
            name: "b",
            pre: &Expr::Bool(true),
            body: &[],
            is_async: both_async,
            sync_groups: vec![],
        };
        let result = classify_eligible_pair(both_async, same_group, &a, &b);
        assert!(result.is_none(), "a classified pair must be accepted");
    }

    #[kani::proof]
    fn verify_unclassified_pair_is_rejected() {
        // An eligible pair that is NEITHER both-async NOR same-group is
        // rejected — the error is produced, so the program does not compile.
        let a = ReactiveTxn {
            name: "a",
            pre: &Expr::Bool(true),
            body: &[],
            is_async: false,
            sync_groups: vec![],
        };
        let b = ReactiveTxn {
            name: "b",
            pre: &Expr::Bool(true),
            body: &[],
            is_async: false,
            sync_groups: vec![],
        };
        let result = classify_eligible_pair(false, false, &a, &b);
        assert!(
            result.is_some(),
            "an unclassified eligible pair must be rejected"
        );
    }
}
