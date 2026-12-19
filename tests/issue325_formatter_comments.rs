// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
// 2026-12-19 (#325): formatter comment preservation and parseable output.

use briev_compiler::ast::TopLevel;
use briev_compiler::formatter::format_program_with_comments;
use briev_compiler::lexer::tokenize;
use briev_compiler::parser::Parser;

fn parse(source: &str) -> Vec<TopLevel> {
    let tokens = tokenize(source).unwrap_or_else(|e| panic!("lex failed: {e}\n{source}"));
    Parser::new(tokens, source)
        .parse_program()
        .unwrap_or_else(|e| panic!("parse failed: {e}\n{source}"))
}

fn format(source: &str) -> String {
    let items = parse(source);
    format_program_with_comments(&items, source).expect("format")
}

fn assert_comment_round_trip(source: &str, comments: &[&str]) -> String {
    let formatted = format(source);
    for comment in comments {
        assert_eq!(
            formatted.matches(comment).count(),
            1,
            "expected exactly one {comment:?} in:\n{formatted}"
        );
    }
    let reparsed = parse(&formatted);
    let second = format_program_with_comments(&reparsed, &formatted).expect("re-format");
    assert_eq!(
        second, formatted,
        "comment-preserving formatting must be idempotent"
    );
    formatted
}

#[test]
fn preserves_spdx_header_and_doc_comments() {
    let source = "\
// SPDX-License-Identifier: GPL-2.0-only
// Doc comment for x.
let x: Int = 0;

// Doc comment for bump.
export defn bump() -> Int {
    x = x + 1;
    term x;
};
";
    let formatted = assert_comment_round_trip(
        source,
        &[
            "// SPDX-License-Identifier: GPL-2.0-only",
            "// Doc comment for x.",
            "// Doc comment for bump.",
        ],
    );
    let header = formatted.find("// SPDX-License-Identifier").unwrap();
    let x = formatted.find("let x").unwrap();
    let bump_doc = formatted.find("// Doc comment for bump.").unwrap();
    let bump = formatted.find("export defn").unwrap();
    assert!(header < x && x < bump_doc && bump_doc < bump, "{formatted}");
}

#[test]
fn preserves_inline_block_trailing_and_doc_comments() {
    let source = "\
/// Doc for f.
defn f(a: Int) -> Int [true][true] {
    // trailing on a declaration
    let y: Int = a + /* inline reason */ 1; // trailing on the statement
    /* multiline
       block reason */
    term y;
};
";
    assert_comment_round_trip(
        source,
        &[
            "/// Doc for f.",
            "// trailing on a declaration",
            "/* inline reason */",
            "// trailing on the statement",
            "/* multiline\n       block reason */",
        ],
    );
}

#[test]
fn formats_long_flat_binary_chain_without_adding_parser_depth() {
    let terms = (0..80)
        .map(|i| format!("value_{i}"))
        .collect::<Vec<_>>()
        .join(" && ");
    let source = format!("defn chain() -> Bool [true][true] {{\n    term {terms};\n}};\n");
    let formatted = format(&source);
    let reparsed = parse(&formatted);
    let second = format_program_with_comments(&reparsed, &formatted).expect("re-format");
    assert_eq!(second, formatted);
}

#[test]
fn preserves_precedence_and_associativity_with_minimal_parentheses() {
    let cases = [
        ("(a + b) * c", "(a + b) * c"),
        ("a + b * c", "a + b * c"),
        ("(a + b) + c", "a + b + c"),
        ("a + (b + c)", "a + (b + c)"),
        ("a - (b - c)", "a - (b - c)"),
        ("!(a == b)", "!(a == b)"),
        ("(a as Int).field", "(a as Int).field"),
    ];
    for (expression, expected) in cases {
        let source = format!(
            "defn precedence(a: Int, b: Int, c: Int) -> Int [true][true] {{\n    term {expression};\n}};\n"
        );
        let formatted = assert_comment_round_trip(&source, &[]);
        assert!(
            formatted.contains(&format!("term {expected};")),
            "expected `{expected}` in:\n{formatted}"
        );
    }
}

#[test]
fn preserves_consumptive_operators() {
    let source = "defn consume(a: Int, b: Int) -> Int [true][true] {\n    term a ~+ b;\n};\n";
    let formatted = format(source);
    assert!(formatted.contains("term a ~+ b;"), "{formatted}");
    assert_eq!(format(&formatted), formatted);
}

#[test]
fn match_statement_terminator_round_trips_without_a_spurious_statement() {
    let source = "\
defn choose(x: Int) -> Int [true][true] {
    when {
        x > 0 => 1,
        _ => 0,
    };
    term 0;
};
";
    let formatted = assert_comment_round_trip(&source, &[]);
    assert_eq!(
        formatted.matches("match 0").count(),
        1,
        "the condition table should canonicalize to one match:\n{formatted}"
    );
    assert_eq!(
        formatted.matches("\n    0;\n").count(),
        0,
        "the match terminator must not synthesize a second zero statement:\n{formatted}"
    );
}

#[test]
fn expression_forms_reparse_to_the_same_ast() {
    let lambda = "\
defn apply() -> Int [true][true] {
    let f: Int = x -> x + 1;
    term 0;
};
";
    let formatted_lambda = assert_comment_round_trip(lambda, &[]);
    assert!(
        formatted_lambda.contains("let f: Int = x -> x + 1;"),
        "{formatted_lambda}"
    );

    let literal = "\
struct Pair {
    x: Int;
    y: Int;
};
defn make() -> Pair [true][true] {
    term Pair { x: 1; y: 2; };
};
";
    let formatted_literal = assert_comment_round_trip(literal, &[]);
    assert!(
        formatted_literal.contains("Pair { x: 1; y: 2; }"),
        "{formatted_literal}"
    );
}

#[test]
fn dimensions_and_arrow_statements_round_trip() {
    let source = "\
// Generic stack extent.
obj Stack<T, N> {
    data: T[N];
};
defn read() -> Int [true][true] {
    let x: Int = 0;
    x <- 1;
    term x;
};
";
    let formatted = assert_comment_round_trip(source, &["// Generic stack extent."]);
    assert!(formatted.contains("T[N]"), "{formatted}");
    assert!(formatted.contains("x <- 1;"), "{formatted}");
}
