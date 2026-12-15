// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! `hold` law surface (2026-11-09): static obligations use `hold`; `when`
//! stays the runtime guard. The optional `through <Type>` strategy clause
//! belongs to a mechanism fact body and is spelled `through` (`thru` is
//! retired with a fix).

use briev_compiler::ast::{TopLevel, format_program};
use briev_compiler::lexer::{Token, tokenize};

fn parse(src: &str) -> Vec<TopLevel> {
    let tokens = tokenize(src).expect("tokenize");
    let mut parser = briev_compiler::parser::Parser::new(tokens, src);
    parser.parse_program().expect("parse")
}

fn parse_err(src: &str) -> String {
    let tokens = tokenize(src).expect("tokenize");
    let mut parser = briev_compiler::parser::Parser::new(tokens, src);
    parser
        .parse_program()
        .expect_err("expected a parse error")
        .to_string()
}

fn top_level_laws(items: &[TopLevel]) -> usize {
    items
        .iter()
        .filter(|i| matches!(i, TopLevel::HoldLaw(_)))
        .count()
}

#[test]
fn lexer_recognizes_hold() {
    let tokens =
        |src: &str| -> Vec<Token> { tokenize(src).unwrap().into_iter().map(|(t, _)| t).collect() };
    assert_eq!(tokens("hold"), vec![Token::Hold]);
    assert_eq!(tokens("when"), vec![Token::When]);
}

#[test]
fn top_level_hold_declares_a_law() {
    let items = parse("let usb: Bool = true;\nhold usb { usb = true; }\n");
    assert_eq!(top_level_laws(&items), 1);
    let program = briev_compiler::hir::lower_program(&items);
    assert_eq!(program.hold_laws[0].span.unwrap().to_string(), "2:1");
}

#[test]
fn obj_body_bare_hold_declares_a_law() {
    let items =
        parse("obj Sensor { temperature: Int; hold temperature > 100 { alarm = true; } };\n");
    // obj bodies are TypeDef bodies (parse_obj_like), so the law lands in
    // `body.hold_laws` like any component clause.
    let TopLevel::TypeDef(o) = &items[0] else {
        panic!("obj expected");
    };
    assert_eq!(o.body.hold_laws.len(), 1);
}

#[test]
fn type_body_bare_hold_declares_a_law() {
    let items = parse(
        "type Regulator { pin vin: Power; pin vout: Power; pin gnd: Ground; reference \"R\";\n\
         hold vin.voltage >= 5V { vout.voltage = 3.3V; } };\n",
    );
    let TopLevel::TypeDef(t) = &items[0] else {
        panic!("type expected");
    };
    assert_eq!(t.body.hold_laws.len(), 1);
}

#[test]
fn lifecycle_arm_uses_hold() {
    let items = parse("let n: Int = 0;\nhold n == 1 { endprogram; };\n");
    let TopLevel::HoldLaw(w) = &items[1] else {
        panic!("law expected");
    };
    assert!(w.lifecycle.is_some());
}

#[test]
fn mechanism_body_uses_hold_and_through() {
    let items = parse(
        "let u1: Mcu = Mcu { value: \"x\" };\n\
         let d1: Led = Led { value: \"d\" };\n\
         node n [true][true] {\n\
             hold u1.gpio0.voltage == 3.3V { d1.a = u1.gpio0; } through Fet;\n\
         };\n",
    );
    let TopLevel::Transaction(t) = &items[2] else {
        panic!("node expected");
    };
    assert!(matches!(
        &t.body[0],
        briev_compiler::ast::Statement::Guarded(_, _)
    ));
    let canonical = format_program(&items[2..3]);
    assert!(canonical.contains("hold"), "{canonical}");
    assert!(canonical.contains("through Fet;"), "{canonical}");
}

#[test]
fn top_level_when_is_a_script_guard() {
    let items = parse("let x: Bool = true;\nwhen x { x = false; };\n");
    assert!(matches!(&items[1], TopLevel::Statement(s)
        if matches!(s.as_ref(), briev_compiler::ast::Statement::Guarded(..))));
}


#[test]
fn obj_body_when_is_rejected_with_fix() {
    let err =
        parse_err("obj Sensor { temperature: Int; when temperature > 100 { alarm = true; } };\n");
    assert!(err.contains("hold"), "{err}");
}

#[test]
fn body_when_stays_a_runtime_guard() {
    parse("defn f(x: Int) -> Int { when x > 0 { term x; }; term 0; };\n");
}

#[test]
fn when_with_strategy_clause_is_rejected() {
    let err = parse_err("node n [true][true] { when true { x = 1; } through Fet; };\n");
    assert!(err.contains("hold"), "{err}");
}

#[test]
fn retired_thru_is_rejected_with_through_fix() {
    let err = parse_err("node n [true][true] { hold true { x = 1; } thru Fet; };\n");
    assert!(err.contains("through"), "{err}");
}

const BODY_HOLD: &str = "let x: Int = 0;\ndefn f() -> Int { hold x == 0 { term 1; }; term 0; };\n";

#[test]
fn body_hold_is_rejected_on_the_software_surface() {
    let mut items = parse(BODY_HOLD);
    let universe = briev_compiler::type_universe::TypeUniverse::new();
    let errors =
        briev_compiler::typechecker::check_program_with_target(&mut items, &universe, None, false)
            .expect_err("hold in a reactive body must be rejected");
    assert!(
        errors.iter().any(|e| e.to_string().contains("static law")),
        "{errors:?}"
    );
}

#[test]
fn body_hold_is_accepted_on_the_electronics_surface() {
    let mut items = parse(BODY_HOLD);
    let universe = briev_compiler::type_universe::TypeUniverse::new();
    briev_compiler::typechecker::check_program_with_target(&mut items, &universe, None, true)
        .expect("electronics body facts are legal");
}

#[test]
fn software_hold_updates_are_observable_in_both_emitters() {
    let source = r#"
        let doorOpen: Bool = true;
        let indicator: Bool = false;
        hold doorOpen == true { indicator = true; }

        node update [beginprogram][true] {
            println!(indicator);
            doorOpen = false;
            indicator = false;
            println!(indicator);
            doorOpen = get_env_int!("BRIEV_HOLD_OPEN") == 1;
            println!(indicator);
            endprogram 0;
        }
    "#;
    let work = tempfile::tempdir().unwrap();
    let fixture = work.path().join("hold_updates.bv");
    std::fs::write(&fixture, source).unwrap();
    let root = env!("CARGO_MANIFEST_DIR");
    for emitter in ["0", "1"] {
        let build = std::process::Command::new(env!("CARGO_BIN_EXE_brievc"))
            .current_dir(root)
            .env("BRIEV_HOME", root)
            .env("BRIEV_HIR_EMIT", emitter)
            .arg("build")
            .arg(&fixture)
            .args(["--stdlib-path", "lib", "--config-dir", "config", "--out"])
            .arg(work.path())
            .output()
            .unwrap();
        assert!(build.status.success(), "HIR={emitter}: {build:?}");
        for (value, output) in [("0", "true\nfalse\nfalse\n"), ("1", "true\nfalse\ntrue\n")] {
            let result = std::process::Command::new("timeout")
                .arg("10")
                .arg(work.path().join("hold_updates"))
                .env("BRIEV_HOLD_OPEN", value)
                .output()
                .unwrap();
            assert!(result.status.success(), "HIR={emitter}: {result:?}");
            assert_eq!(
                result.stdout,
                output.as_bytes(),
                "HIR={emitter}, OPEN={value}"
            );
        }
    }
}

fn check_software_update(body: &str) -> Result<(), String> {
    let source = format!(
        "let doorOpen: Bool = false;\n\
         let indicator: Bool = false;\n\
         hold doorOpen {{ indicator = true; }}\n\
         node update [beginprogram][true] {{ {body} endprogram 0; }}"
    );
    briev_compiler::pipeline::check_source("software_hold.bv", &source)
}

#[test]
fn software_hold_checks_the_current_reachable_path() {
    check_software_update("when !doorOpen { indicator = false; }").unwrap();
    check_software_update(
        "doorOpen = true; when doorOpen { doorOpen = false; indicator = false; }",
    )
    .unwrap();
    let error = check_software_update("doorOpen = true; indicator = false;").unwrap_err();
    assert!(error.contains("while its guard holds"), "{error}");
    assert!(error.contains("hold declaration at 3:1"), "{error}");
}

#[test]
fn software_hold_does_not_keep_stale_facts_across_calls() {
    let source = r#"
        let doorOpen: Bool = false;
        let indicator: Bool = false;
        hold doorOpen { indicator = true; }
        defn open_door() { doorOpen = true; };
        node update [beginprogram][true] {
            doorOpen = false;
            open_door();
            indicator = false;
            endprogram 0;
        }
    "#;
    let error = briev_compiler::pipeline::check_source("software_hold.bv", source).unwrap_err();
    assert!(error.contains("while its guard holds"), "{error}");
}

#[test]
fn software_hold_reports_overlapping_laws_and_address_exposure() {
    let source = r#"
        let doorOpen: Bool = false;
        let indicator: Bool = false;
        hold doorOpen { indicator = true; }
        node update [beginprogram][true] { endprogram 0; }
    "#;
    let exclusive = format!("{source}\nhold !doorOpen {{ indicator = false; }}");
    briev_compiler::pipeline::check_source("software_hold.bv", &exclusive).unwrap();
    let overlapping = format!("{source}\nhold true {{ indicator = false; }}");
    let error =
        briev_compiler::pipeline::check_source("software_hold.bv", &overlapping).unwrap_err();
    assert!(error.contains("overlapping guards"), "{error}");
    let exposed = source.replace("endprogram 0;", "let ptr = &indicator; endprogram 0;");
    let error = briev_compiler::pipeline::check_source("software_hold.bv", &exposed).unwrap_err();
    assert!(error.contains("raw storage access"), "{error}");
}
