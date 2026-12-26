// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! PE-6 verification-boundary controls.
//!
//! A postcondition can only be consumed as an optimization fact after the
//! verifier covers every normal return that can produce the result. Loop
//! obligations (`foreach` with an explicit or inferred invariant, and
//! convergent `txn`/`node` loops) decompose a body into entry, preservation
//! and exit obligations. They do not currently check a `term` inside the
//! decomposed loop body (or before the loop) against the callable
//! postcondition. The ignored tests below are the control for that open gap
//! (BUGS.md, 2026-12-26): they fail until the verifier covers those paths and
//! must be unignored with the fix.
//!
//! The non-ignored test is the positive floor: the same fixture without an
//! early return still yields the three loop-proof obligations.

use briev_compiler::analysis::verify_bodies::verify_bodies;
use briev_compiler::ast::TopLevel;

fn parse_one(src: &str) -> TopLevel {
    let (items, _universe) =
        briev_compiler::library::parse_and_check("<pe6-control>", src).expect("parse_and_check");
    items.into_iter().next().expect("one item")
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
#[ignore = "PE-6 gap: loop obligations do not check early returns against the postcondition"]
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
#[ignore = "PE-6 gap: loop obligations do not check early returns against the postcondition"]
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
