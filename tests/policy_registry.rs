//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
use briev_compiler::ast::TopLevel;
use briev_compiler::lexer;
use briev_compiler::parser::Parser;
use briev_compiler::policy::PolicyRegistry;
use briev_compiler::type_universe::TypeUniverse;

const GOOD: &str = "defn pos(x: Int) -> Int [x > 0] { term x; };\n\
defn f() -> Int { let n: Int = 7; check n > 0; term pos(n); };";

const BAD: &str = "defn pos(x: Int) -> Int [x > 0] { term x; };\n\
defn f(y: Int) -> Int { term pos(y); };";

fn items(src: &str) -> Vec<TopLevel> {
    let tokens = lexer::tokenize(src).unwrap();
    Parser::new(tokens, src).parse_program().unwrap()
}

fn check_ok(reg: &PolicyRegistry, src: &str, names: &[&str]) -> bool {
    let mut items = items(src);
    let universe = TypeUniverse::new();
    reg.check_program(&mut items, &universe, names).is_ok()
}

const REGISTRY: &str = "as Setting { > strict; verification; contract_gate; deny; };
as Policy { strict: declaration; accumulate; };";

#[test]
fn scoped_gate_checks_calls_and_assertions_without_leaking() {
    use briev_compiler::config_tuning::{
        ContractGatePolicy, contract_gate_policy, install_thread_local_contract_gate_policy,
    };
    install_thread_local_contract_gate_policy(Some(ContractGatePolicy::Allow));
    let registry = PolicyRegistry::parse(REGISTRY).unwrap();
    assert!(check_ok(&registry, GOOD, &["strict"]));
    assert!(!check_ok(&registry, BAD, &["strict"]));
    assert!(!check_ok(
        &registry,
        "defn f(y: Int) -> Int { check y > 0; term y; };",
        &["strict"]
    ));
    assert_eq!(contract_gate_policy(), ContractGatePolicy::Allow);
    assert!(check_ok(&registry, BAD, &[]));
    install_thread_local_contract_gate_policy(Some(ContractGatePolicy::Deny));
    assert!(!check_ok(&registry, BAD, &[]));
    install_thread_local_contract_gate_policy(None);
}

#[test]
fn defaults_follow_project_names_and_reject_misspellings() {
    for name in ["requireChecks", "require_checks"] {
        let dbv = format!(
            "as Default {{ > {name}; }}; {}",
            REGISTRY.replace("strict", name)
        );
        let registry = PolicyRegistry::parse(&dbv).unwrap();
        assert!(check_ok(&registry, GOOD, &[name, name]));
        assert!(!check_ok(&registry, BAD, &[]));
        assert!(!check_ok(&registry, GOOD, &["strict"]));
        assert!(!check_ok(&registry, GOOD, &[&name.to_uppercase()]));
    }
}

#[test]
fn reject_unsupported_or_ambiguous_registrations() {
    for invalid in [
        REGISTRY.replace("deny", "allow"),
        REGISTRY.replace("contract_gate", "vectorise"),
        REGISTRY.replace("strict", "Strict"),
        REGISTRY.replace("accumulate", "local"),
        REGISTRY.replace("Setting", "Settings"),
        REGISTRY.replace("strict:", "other:"),
        format!("{REGISTRY}{REGISTRY}"),
        format!("{REGISTRY} as Default {{ > unknown; }};"),
        "as Policy { empty: declaration; accumulate; };".into(),
    ] {
        assert!(PolicyRegistry::parse(&invalid).is_err(), "{invalid}");
    }
}
