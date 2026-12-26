// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! PE-6 verification-boundary controls.
//!
//! A postcondition can only be consumed as an optimization fact after the
//! verifier covers every normal return that can produce the result. Loop
//! obligations (`foreach` with an explicit or inferred invariant, and
//! convergent `txn`/`node` loops) decompose a body into entry, preservation
//! and exit obligations. The controls below pin that:
//!
//!   * a reachable `term` before or inside a `foreach` is checked against the
//!     callable's postcondition (and a violation withholds all proof credit);
//!   * a valid early return still proves;
//!   * an early return outside the prover's supported surface is skipped and
//!     never leaves the remaining obligations looking authoritative;
//!   * a gated transaction cannot claim a proof because the gate retry
//!     bypasses the postcondition check.
//!
//! A concluded proof is a conjunction: the positive floor (a loop without an
//! early return) still yields the three explicit-invariant obligations.

use briev_compiler::analysis::verify_bodies::verify_bodies;
use briev_compiler::ast::TopLevel;

fn parse_one(src: &str) -> TopLevel {
    let (items, _universe) =
        briev_compiler::library::parse_and_check("<pe6-control>", src).expect("parse_and_check");
    items.into_iter().next().expect("one item")
}

fn parse_all(src: &str) -> Vec<TopLevel> {
    let (items, _universe) =
        briev_compiler::library::parse_and_check("<pe6-control>", src).expect("parse_and_check");
    items
}

fn proven_for<'a>(
    report: &'a briev_compiler::analysis::verify_bodies::BodyReport,
    name: &str,
) -> Vec<&'a str> {
    report
        .proven
        .iter()
        .map(String::as_str)
        .filter(|entry| entry == &name || entry.starts_with(&format!("{name}_")))
        .collect()
}

fn violated_for(report: &briev_compiler::analysis::verify_bodies::BodyReport, name: &str) -> bool {
    report.violated.iter().any(|entry| {
        entry == name
            || entry.starts_with(&format!("{name}_"))
            || entry.starts_with(&format!("{name}:"))
    })
}

fn skipped_for<'a>(
    report: &'a briev_compiler::analysis::verify_bodies::BodyReport,
    name: &str,
) -> Vec<&'a str> {
    report
        .skipped
        .iter()
        .map(String::as_str)
        .filter(|entry| {
            *entry == name
                || entry.starts_with(&format!("{name}_"))
                || entry.starts_with(&format!("{name}:"))
        })
        .collect()
}

const EARLY_RETURN_INSIDE_LOOP: &str = r#"
defn sneaky(n: Int) [n >= 0 && n <= 10][term >= 0] -> Int {
    let acc: Int = 0;
    foreach i [acc == i && i <= n] in 0..n {
        when i == 3 { term -1; };
        acc = acc + 1;
    };
    term acc;
};
"#;

const EARLY_RETURN_BEFORE_LOOP: &str = r#"
defn sneaky(n: Int) [n >= 0 && n <= 10][term >= 0] -> Int {
    when n == 0 { term -1; };
    let acc: Int = 0;
    foreach i [acc == i && i <= n] in 0..n { acc = acc + 1; };
    term acc;
};
"#;

const LOOP_WITHOUT_EARLY_RETURN: &str = r#"
defn clean(n: Int) [n >= 0 && n <= 10][term >= 0] -> Int {
    let acc: Int = 0;
    foreach i [acc == i && i <= n] in 0..n { acc = acc + 1; };
    term acc;
};
"#;

const VALID_EARLY_RETURN_INSIDE_LOOP: &str = r#"
defn early_ok(n: Int) [n >= 0 && n <= 10][term >= 0] -> Int {
    let acc: Int = 0;
    foreach i [acc == i && i <= n] in 0..n {
        when i == 3 { term 0; };
        acc = acc + 1;
    };
    term acc;
};
"#;

const VALID_EARLY_RETURN_BEFORE_LOOP: &str = r#"
defn early_ok_before(n: Int) [n >= 0 && n <= 10][term >= 0] -> Int {
    when n == 0 { term 0; };
    let acc: Int = 0;
    foreach i [acc == i && i <= n] in 0..n { acc = acc + 1; };
    term acc;
};
"#;

const INFERRED_EARLY_RETURN_INSIDE_LOOP: &str = r#"
defn sneaky_inferred(n: Int) [n >= 0 && n <= 10][term >= 0] -> Int {
    let acc: Int = 0;
    foreach i in 0..n {
        when i == 3 { term -1; };
        acc = acc + 1;
    };
    term acc;
};
"#;

const UNSUPPORTED_EARLY_RETURN: &str = r#"
defn mystery(x: Int) [x >= 0][term == x] -> Int {
    when x == 0 { term 0; };
    term x;
};
defn unsupported(n: Int) [n >= 0 && n <= 10][term >= 0] -> Int {
    let acc: Int = 0;
    foreach i [acc == i && i <= n] in 0..n {
        when i == 3 { term mystery(i); };
        acc = acc + 1;
    };
    term acc;
};
"#;

const GATED_EXPLICIT_INVARIANT_TXN: &str = r#"
txn gated_explicit(i: Int) [i < 3][i == 3][i <= 3] {
    [i >= 0];
    i = i + 1;
    term;
};
"#;

const EARLY_RETURN_IN_CONDITION_TABLE: &str = r#"
defn table_sneaky(n: Int) [n >= 0 && n <= 10][term >= 0] -> Int {
    let acc: Int = 0;
    foreach i [acc == i && i <= n] in 0..n {
        when {
            i == 3 => { term -1; },
            _ => { acc = acc + 1; },
        };
    };
    term acc;
};
"#;

const GATED_FOREACH_IN_TXN: &str = r#"
txn gated_foreach(n: Int) [n >= 0 && n <= 10][n >= 0] -> Int {
    foreach i [i <= 10] in 0..10 {
        [n >= 0];
        n = i + 1;
    };
    term n;
};
"#;

#[test]
fn foreach_invariant_without_early_return_still_proves() {
    let report = verify_bodies(&[parse_one(LOOP_WITHOUT_EARLY_RETURN)]);
    for obligation in ["clean_init", "clean_preserve", "clean_exit"] {
        assert!(
            report.proven.iter().any(|name| name == obligation),
            "{obligation} missing: unproven={:?} violated={:?} skipped={:?}",
            report.unproven,
            report.violated,
            report.skipped
        );
    }
    assert!(
        !violated_for(&report, "clean"),
        "positive control violated: {:?}",
        report.violated
    );
}

#[test]
fn foreach_early_term_inside_loop_must_be_refuted() {
    let report = verify_bodies(&[parse_one(EARLY_RETURN_INSIDE_LOOP)]);
    assert!(
        violated_for(&report, "sneaky"),
        "a reachable `term -1` against `[term >= 0]` must be refuted; proven={:?}",
        proven_for(&report, "sneaky")
    );
    assert!(
        proven_for(&report, "sneaky").is_empty(),
        "a body with an unchecked return path must not be reported proven: {:?}",
        proven_for(&report, "sneaky")
    );
}

#[test]
fn foreach_early_term_before_loop_must_be_refuted() {
    let report = verify_bodies(&[parse_one(EARLY_RETURN_BEFORE_LOOP)]);
    assert!(
        violated_for(&report, "sneaky"),
        "a reachable `term -1` before the loop against `[term >= 0]` must be refuted; proven={:?}",
        proven_for(&report, "sneaky")
    );
    assert!(
        proven_for(&report, "sneaky").is_empty(),
        "a body with an unchecked return path must not be reported proven: {:?}",
        proven_for(&report, "sneaky")
    );
}

#[test]
fn valid_foreach_early_returns_still_prove() {
    for (src, name) in [
        (VALID_EARLY_RETURN_INSIDE_LOOP, "early_ok"),
        (VALID_EARLY_RETURN_BEFORE_LOOP, "early_ok_before"),
    ] {
        let report = verify_bodies(&[parse_one(src)]);
        assert!(
            report.violated.is_empty(),
            "{name}: a valid early return must not be refuted: {:?}",
            report.violated
        );
        assert!(
            report.unproven.is_empty() && report.skipped.is_empty(),
            "{name}: expected a clean proof: unproven={:?} skipped={:?}",
            report.unproven,
            report.skipped
        );
        assert!(
            report
                .proven
                .iter()
                .any(|entry| entry == &format!("{name}_init")),
            "{name}: entry obligation missing: {:?}",
            report.proven
        );
        assert!(
            report
                .proven
                .iter()
                .any(|entry| entry == &format!("{name}_return_loop"))
                || report
                    .proven
                    .iter()
                    .any(|entry| entry == &format!("{name}_return_prefix")),
            "{name}: the early-return obligation must be discharged: {:?}",
            report.proven
        );
    }
}

#[test]
fn inferred_foreach_early_return_must_be_refuted() {
    let report = verify_bodies(&[parse_one(INFERRED_EARLY_RETURN_INSIDE_LOOP)]);
    assert!(
        violated_for(&report, "sneaky_inferred"),
        "the inferred-invariant path must also check the early return: {:?}",
        report.violated
    );
    assert!(
        proven_for(&report, "sneaky_inferred").is_empty(),
        "a violating inferred loop must not leave sibling obligations proven: {:?}",
        proven_for(&report, "sneaky_inferred")
    );
}

#[test]
fn unsupported_early_return_never_yields_an_authoritative_proof() {
    let report = verify_bodies(&parse_all(UNSUPPORTED_EARLY_RETURN));
    assert!(
        !violated_for(&report, "unsupported"),
        "an unmodelled return is a skip, not a refutation: {:?}",
        report.violated
    );
    assert!(
        proven_for(&report, "unsupported").is_empty(),
        "a skipped return must withhold sibling proof credit: {:?}",
        proven_for(&report, "unsupported")
    );
    assert!(
        !skipped_for(&report, "unsupported").is_empty(),
        "the unsupported return must be named in the skip report: {:?}",
        report.skipped
    );
}

#[test]
fn gated_transaction_with_explicit_invariant_cannot_claim_a_proof() {
    let report = verify_bodies(&[parse_one(GATED_EXPLICIT_INVARIANT_TXN)]);
    assert!(
        proven_for(&report, "gated_explicit").is_empty(),
        "a gate retry may bypass the postcondition: {:?}",
        report.proven
    );
    assert!(
        skipped_for(&report, "gated_explicit")
            .iter()
            .any(|entry| entry.contains("convergence gate")),
        "the gate limitation must be stated: {:?}",
        report.skipped
    );
    assert!(
        !violated_for(&report, "gated_explicit"),
        "a non-violating gated transaction is a skip, not a violation: {:?}",
        report.violated
    );
}

#[test]
fn condition_table_early_return_must_be_refuted() {
    let report = verify_bodies(&[parse_one(EARLY_RETURN_IN_CONDITION_TABLE)]);
    assert!(
        violated_for(&report, "table_sneaky"),
        "a `term` inside a condition-table arm is still a return: {:?}",
        report.violated
    );
    assert!(
        proven_for(&report, "table_sneaky").is_empty(),
        "the table return must withhold sibling proof credit: {:?}",
        proven_for(&report, "table_sneaky")
    );
}

#[test]
fn gate_inside_foreach_of_a_transaction_is_still_a_convergence_gate() {
    let report = verify_bodies(&[parse_one(GATED_FOREACH_IN_TXN)]);
    assert!(
        proven_for(&report, "gated_foreach").is_empty(),
        "a gate nested in the foreach can still retry the transaction: {:?}",
        report.proven
    );
    assert!(
        skipped_for(&report, "gated_foreach")
            .iter()
            .any(|entry| entry.contains("convergence gate")),
        "the nested gate limitation must be stated: {:?}",
        report.skipped
    );
}
