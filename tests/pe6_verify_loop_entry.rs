// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! PE-6 loop-entry and return-witness controls.
//!
//! These fixtures are the reviewer controls for the loop-obligation slice:
//! the entry obligation must execute the real prefix, preservation/exit must
//! not re-assume an entry precondition after the loop mutates a parameter,
//! loop endpoints are snapshotted after the prefix, and a hard violation of a
//! loop-body return requires a concrete trace from bounded replay. An
//! abstract invariant state alone may prove a theorem or remain unresolved,
//! never manufacture a counterexample.

use briev_compiler::analysis::verify_bodies::verify_bodies;
use briev_compiler::ast::TopLevel;

fn parse_one(src: &str) -> TopLevel {
    let (items, _universe) =
        briev_compiler::library::parse_and_check("<pe6-loop-entry>", src).expect("parse_and_check");
    items.into_iter().next().expect("one item")
}

fn proven_for(
    report: &briev_compiler::analysis::verify_bodies::BodyReport,
    name: &str,
) -> Vec<String> {
    report
        .proven
        .iter()
        .filter(|entry| *entry == name || entry.starts_with(&format!("{name}_")))
        .cloned()
        .collect()
}

fn violated_for(
    report: &briev_compiler::analysis::verify_bodies::BodyReport,
    name: &str,
) -> Vec<String> {
    report
        .violated
        .iter()
        .filter(|entry| {
            *entry == name
                || entry.starts_with(&format!("{name}_"))
                || entry.starts_with(&format!("{name}:"))
        })
        .cloned()
        .collect()
}

fn unproven_for(
    report: &briev_compiler::analysis::verify_bodies::BodyReport,
    name: &str,
) -> Vec<String> {
    report
        .unproven
        .iter()
        .filter(|entry| {
            *entry == name
                || entry.starts_with(&format!("{name}_"))
                || entry.starts_with(&format!("{name}:"))
        })
        .cloned()
        .collect()
}

const WEAK_INVARIANT: &str = r#"
defn weak(n: Int) [n >= 0 && n <= 10][term >= 0] -> Int {
    let acc: Int = 0;
    foreach i [i <= n] in 0..n {
        when acc == 1 { term -1; };
    };
    term 0;
};
"#;

const PREFIX_MUTATION: &str = r#"
defn prefix(n: Int) [n >= 0 && n <= 10][term >= 0] -> Int {
    let acc: Int = 0;
    acc = -1;
    foreach i [acc == 0 && i <= n] in 0..n { acc = acc; };
    term acc;
};
"#;

const WRITTEN_PARAMETER: &str = r#"
defn changing(n: Int) [n == 3][term >= 0] -> Int {
    foreach i [i <= 3] in 0..3 {
        n = -1;
        when n < 0 && i == 1 { term -1; };
    };
    term n;
};
"#;

const MOVING_BOUND: &str = r#"
defn moving(n: Int) [n >= 1 && n <= 10][term >= 0] -> Int {
    let bound: Int = n;
    foreach i [i <= n] in 0..bound {
        when i == 0 { bound = 0; };
        when i == 1 { term -1; };
    };
    term 0;
};
"#;

const UNCONDITIONAL_EARLY_RETURN: &str = r#"
defn first(n: Int) [n >= 0 && n <= 10][term >= 0] -> Int {
    foreach i [i <= n] in 0..n { term 1; };
    term 0;
};
"#;

#[test]
fn abstract_invariant_state_is_not_a_concrete_counterexample() {
    let report = verify_bodies(&[parse_one(WEAK_INVARIANT)]);
    assert!(
        violated_for(&report, "weak").is_empty(),
        "the unreachable abstract state acc == 1 must not become a hard violation: {:?}",
        report.violated
    );
    assert!(
        proven_for(&report, "weak").is_empty(),
        "a weak invariant cannot prove the return path: {:?}",
        report.proven
    );
    assert!(
        !unproven_for(&report, "weak").is_empty(),
        "the unresolved return obligation must be named: {:?}",
        report.unproven
    );
}

#[test]
fn init_executes_the_full_prefix_before_checking_the_invariant() {
    let report = verify_bodies(&[parse_one(PREFIX_MUTATION)]);
    assert!(
        violated_for(&report, "prefix")
            .iter()
            .any(|entry| entry.starts_with("prefix_init")),
        "the executed prefix contradicts the invariant: {:?}",
        report.violated
    );
    assert!(
        proven_for(&report, "prefix").is_empty(),
        "a false entry obligation must withhold sibling proof credit: {:?}",
        report.proven
    );
}

#[test]
fn exit_cannot_reuse_an_entry_precondition_on_a_written_parameter() {
    let report = verify_bodies(&[parse_one(WRITTEN_PARAMETER)]);
    assert!(
        !violated_for(&report, "changing").is_empty(),
        "the concrete `term -1` path must be reported: {:?}",
        report.violated
    );
    assert!(
        proven_for(&report, "changing").is_empty(),
        "the original `n == 3` precondition must not prove the exit after n is reassigned: {:?}",
        report.proven
    );
    assert!(
        report
            .unproven
            .iter()
            .any(|entry| entry.starts_with("changing_exit")),
        "the exit obligation must stay unresolved, not prove from the entry value: {:?}",
        report.unproven
    );
}

#[test]
fn loop_endpoints_are_snapshotted_after_the_prefix() {
    let report = verify_bodies(&[parse_one(MOVING_BOUND)]);
    assert!(
        violated_for(&report, "moving")
            .iter()
            .any(|entry| entry.starts_with("moving_return_loop")),
        "the concrete i == 1 return must be witnessed: {:?}",
        report.violated
    );
    assert!(
        proven_for(&report, "moving").is_empty(),
        "the violation must withhold sibling proof credit: {:?}",
        report.proven
    );
    assert!(
        report
            .unproven
            .iter()
            .all(|entry| !entry.starts_with("moving_preserve")),
        "preservation must use the snapshotted endpoint, not the mutated `bound`: {:?}",
        report.unproven
    );
}

#[test]
fn unconditional_early_return_is_not_a_false_violation() {
    let report = verify_bodies(&[parse_one(UNCONDITIONAL_EARLY_RETURN)]);
    assert!(
        violated_for(&report, "first").is_empty(),
        "an unconditional early return must not be refuted: {:?}",
        report.violated
    );
}
