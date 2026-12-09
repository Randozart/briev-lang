// Body-termination symmetry (SPEC §5.3, 2026-12-09).
//
// WHY THIS TEST EXISTS. `}` and `};` must be interchangeable after every body.
// The parser had drifted: `foreach`, `sync`, `defer`, `mutex` and every item
// body accepted both, while `when`, `hold` and a block-bodied `init` REQUIRED
// the `;` (parse_guard_statement_when / parse_hold_statement /
// parse_init_declaration). A program could be rewritten from a `foreach` to a
// `when` and stop parsing for a reason the language never stated.
//
// The oracle is the canonical formatter. It re-emits every construct with its
// own single choice of terminator (`};` for items, `,` for match arms), so two
// spellings of the same program produce byte-identical text exactly when the
// ASTs are identical. Comparing formatted output therefore tests both halves of
// the rule — both spellings parse, and no later stage can tell them apart —
// without pinning any internal representation.
//
// The parser is the only stage under test: these fixtures need to parse, not
// to type-check, so contracts and bodies are intentionally trivial.

use briev_compiler::ast::format_program;
use briev_compiler::lexer::tokenize;
use briev_compiler::parser::Parser;

/// Parse a fixture, panicking with the parser's own diagnostic on failure.
///
/// The case name travels with the failure so a sweep over many fixtures names
/// the offender instead of only the line it happened to reach.
fn parse(case: &str, src: &str) -> String {
    let tokens = tokenize(src).unwrap_or_else(|e| panic!("{case}: lex failed: {e}"));
    let mut parser = Parser::new(tokens, src);
    let items = parser
        .parse_program()
        .unwrap_or_else(|e| panic!("{case}: parse failed: {e}"));
    format_program(&items)
}

/// One construct spelled both ways: `with_semi` carries the terminator,
/// `without_semi` is the identical program with it removed.
struct Case {
    name: &'static str,
    with_semi: &'static str,
    without_semi: &'static str,
}

/// Every body kind in the language, each as a `;`/no-`;` pair.
///
/// Item bodies are listed first (a `};` item is already the documented form),
/// then statement bodies, then the two `match` rules: arm separators are
/// interchangeable and the final arm may omit one entirely.
fn cases() -> Vec<Case> {
    vec![
        Case {
            name: "defn body",
            with_semi: "defn f(n: Int) -> Int { term n; };\n",
            without_semi: "defn f(n: Int) -> Int { term n; }\n",
        },
        Case {
            name: "txn body",
            with_semi: "let x: Int = 0;\ntxn t() { x = 1; };\n",
            without_semi: "let x: Int = 0;\ntxn t() { x = 1; }\n",
        },
        Case {
            name: "node body",
            with_semi: "node n [beginprogram][true] { Print#(1); };\n",
            without_semi: "node n [beginprogram][true] { Print#(1); }\n",
        },
        Case {
            name: "type body",
            with_semi: "type P { a: Int; };\n",
            without_semi: "type P { a: Int; }\n",
        },
        Case {
            name: "init body",
            with_semi: "init seed: Int { seed = 1; };\n",
            without_semi: "init seed: Int { seed = 1; }\n",
        },
        Case {
            name: "when statement",
            with_semi: "defn f(n: Int) -> Int { when n > 0 { Print#(n); }; term n; };\n",
            without_semi: "defn f(n: Int) -> Int { when n > 0 { Print#(n); } term n; };\n",
        },
        Case {
            name: "hold statement",
            with_semi: "defn f(n: Int) -> Int { hold n > 0 { Print#(n); }; term n; };\n",
            without_semi: "defn f(n: Int) -> Int { hold n > 0 { Print#(n); } term n; };\n",
        },
        Case {
            name: "foreach statement",
            with_semi: "defn f(xs: List<Int>) -> Int { foreach x in xs { Print#(x); }; term 0; };\n",
            without_semi: "defn f(xs: List<Int>) -> Int { foreach x in xs { Print#(x); } term 0; };\n",
        },
        Case {
            name: "sync block",
            with_semi: "defn f() -> Int { sync { Print#(1); }; term 0; };\n",
            without_semi: "defn f() -> Int { sync { Print#(1); } term 0; };\n",
        },
        Case {
            name: "defer block",
            with_semi: "defn f() -> Int { defer { Print#(1); }; term 0; };\n",
            without_semi: "defn f() -> Int { defer { Print#(1); } term 0; };\n",
        },
        Case {
            name: "mutex block",
            with_semi: "defn f() -> Int { mutex { Print#(1); }; term 0; };\n",
            without_semi: "defn f() -> Int { mutex { Print#(1); } term 0; };\n",
        },
        Case {
            name: "bare block",
            with_semi: "defn f() -> Int { { Print#(1); }; term 0; };\n",
            without_semi: "defn f() -> Int { { Print#(1); } term 0; };\n",
        },
        Case {
            name: "match arm separator",
            with_semi: "defn f(n: Int) -> Int { let v: Int = match n { 0 => 1, _ => 2 }; term v; };\n",
            without_semi: "defn f(n: Int) -> Int { let v: Int = match n { 0 => 1; _ => 2 }; term v; };\n",
        },
        Case {
            name: "match final arm omits the separator",
            with_semi: "defn f(n: Int) -> Int { let v: Int = match n { 0 => 1, _ => 2, }; term v; };\n",
            without_semi: "defn f(n: Int) -> Int { let v: Int = match n { 0 => 1, _ => 2 }; term v; };\n",
        },
        Case {
            name: "match statement body",
            with_semi: "defn f(n: Int) -> Int { match n { 0 => Print#(1); _ => Print#(2) }; term 0; };\n",
            without_semi: "defn f(n: Int) -> Int { match n { 0 => Print#(1); _ => Print#(2) } term 0; };\n",
        },
    ]
}

/// Both spellings parse and format identically — collected, not first-failure.
#[test]
fn brace_terminator_is_optional_after_every_body() {
    let mut failures: Vec<String> = Vec::new();
    for case in cases() {
        let with_semi = parse(case.name, case.with_semi);
        let without_semi = parse(case.name, case.without_semi);
        if with_semi != without_semi {
            failures.push(format!(
                "{}: the two spellings are not the same program\n--- ';' form ---\n{}\n--- bare form ---\n{}",
                case.name, with_semi, without_semi
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} body kinds disagree:\n\n{}",
        failures.len(),
        cases().len(),
        failures.join("\n")
    );
}

/// The `;` is still REQUIRED where no brace ends the construct.
///
/// This is the other half of §5.3: making the bracing terminator optional must
/// not turn a genuinely unterminated statement into a parse. Each fixture here
/// must keep failing, or the rule has been widened into silence.
#[test]
fn unterminated_non_body_statements_still_fail() {
    let fixtures = [
        (
            "expression statement",
            "defn f() -> Int { Print#(1) term 0; };\n",
        ),
        (
            "let value form",
            "defn f() -> Int { let v: Int = 1 term v; };\n",
        ),
        (
            "expect statement",
            "defn f() -> Int { expect true term 0; };\n",
        ),
    ];
    let mut accepted: Vec<&str> = Vec::new();
    for (name, src) in fixtures {
        let tokens = tokenize(src).expect("fixture lexes");
        let mut parser = Parser::new(tokens, src);
        if parser.parse_program().is_ok() {
            accepted.push(name);
        }
    }
    assert!(
        accepted.is_empty(),
        "these constructs have no body, so `;` is their only terminator, but they parsed without it: {accepted:?}"
    );
}
