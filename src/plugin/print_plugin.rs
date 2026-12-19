// ── Print Plugin — Front Stage ────────────────────────────────────────
// 2026-07-19: Resolves !Print(x) and !PrintLn(x) — today via the
// lowercase `print!`/`println!` macros to the `Print#` intrinsic, whose
// typed dispatch lives in the backend (emit_intrinsic_print → the plain
// cast-lane helpers print_int/print_str/print_float/put_char; renamed
// 2026-10-15, core-usable purge).
//
// Runs before typechecking and again after typing. The early implementation
// collected annotations and defaulted unknown values to integers. Since typed
// dispatch moved to Print#, that table was unused; 2026-10-22 removes it and
// uses the exhaustive mutable visitor for type-independent macro expansion.
//
// 2026-08-01: Phase 1 of the plugin-macro rework — the entry points are now
// the lowercase macros `print!` / `println!`. Two forms are supported:
//   - print!("literal {0} {1}", a, b) — Rust-style format string with
//     `{{`/`}}` escapes, `{}` sequential placeholders, and `{n}` positional
//     placeholders. Out-of-range `{n}` is a compile error; surplus trailing
//     arguments are rejected (2026-12-12).
//   - print!(value) / println!(value) — the legacy single-value form,
//     dispatch derived from the value's protocol category.
// `println!()` with no arguments prints a newline alone.
// The old PascalCase `Print!`/`PrintLn!` names are rejected by the
// typechecker with a rename hint (see src/typechecker/mod.rs).
//
// 2026-10-25: exhaustive postorder traversal adopted from Otto Westerlund
// (@odecode); see docs/contributors/otto-westerlund.md.

use crate::ast::{Expr, StageKind, Statement, TopLevel};
use crate::plugin::Plugin;
use crate::type_universe::TypeUniverse;

#[derive(Debug)]
pub struct PrintPlugin;

impl Plugin for PrintPlugin {
    fn name(&self) -> &str {
        "print"
    }

    fn stages(&self) -> Vec<StageKind> {
        vec![StageKind::Parsed, StageKind::Typed]
    }

    fn on_ast(
        &self,
        program: &mut Vec<TopLevel>,
        _universe: &mut TypeUniverse,
    ) -> Result<(), String> {
        resolve_prints(program, "parsed").map(|_| ())
    }

    fn on_typed_ast(
        &self,
        program: &mut Vec<TopLevel>,
        _universe: &mut TypeUniverse,
    ) -> Result<bool, String> {
        resolve_prints(program, "typed")
    }
}

/// A literal byte segment or a zero-based argument reference.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FmtPart {
    Literal(Vec<u8>),
    Argument(usize),
}

/// Parse escaped braces and resolve positional and sequential placeholders.
/// Positional placeholders leave the sequential cursor unchanged.
pub(crate) fn checked_format(fmt: &[u8], supplied: usize) -> Result<Vec<FmtPart>, String> {
    let mut parts = Vec::new();
    let mut literal = Vec::new();
    let mut i = 0;
    let mut next = 0;
    let mut used = 0;
    while i < fmt.len() {
        let byte = fmt[i];
        match byte {
            b'{' | b'}' if fmt.get(i + 1) == Some(&byte) => {
                literal.push(byte);
                i += 2;
            }
            b'{' => {
                if !literal.is_empty() {
                    parts.push(FmtPart::Literal(std::mem::take(&mut literal)));
                }
                let body = &fmt[i + 1..];
                let end = body
                    .iter()
                    .position(|&b| b == b'}')
                    .ok_or_else(|| "unmatched '{' in format string".to_string())?;
                let index = parse_placeholder(&body[..end], &mut next, supplied)?;
                parts.push(FmtPart::Argument(index));
                used = used.max(index + 1);
                i += end + 2;
            }
            b'}' => return Err("unmatched '}' in format string".to_string()),
            _ => {
                literal.push(byte);
                i += 1;
            }
        }
    }
    if !literal.is_empty() {
        parts.push(FmtPart::Literal(literal));
    }
    // 2026-12-12 (D3): report surplus arguments rather than silently dropping
    // them. Preserve the accepted positional gaps below the highest reference.
    if supplied > used {
        return Err(format!(
            "print! has {} argument(s) the format string does not use: {:?}. \
             Add a placeholder for each value ({{}} or {{0}}), or drop the \
             extra argument — nothing is printed for an unused value.",
            supplied - used,
            String::from_utf8_lossy(fmt)
        ));
    }
    Ok(parts)
}

// 2026-10-22: one exhaustive mutable postorder walk replaces partial print
// walkers. Foreach diagnostics and nested operand/container macros previously
// escaped expansion. Print# remains the sole typed dispatch authority.
fn resolve_prints(program: &mut [TopLevel], stage: &str) -> Result<bool, String> {
    let mut failure = None;
    let mut changed = false;
    let mut expansion = 0;
    let mut resolve = |expression: &mut Expr| {
        if failure.is_some() {
            return;
        }
        match resolve_print_expr(expression, stage, &mut expansion) {
            Ok(replaced) => changed |= replaced,
            Err(error) => failure = Some(error),
        }
    };
    for item in program {
        crate::ast::visit_mut::walk_toplevel(item, &mut resolve);
    }
    failure.map_or(Ok(changed), Err)
}

fn resolve_print_expr(
    expression: &mut Expr,
    stage: &str,
    expansion: &mut usize,
) -> Result<bool, String> {
    let Expr::PluginIntercept {
        name,
        args,
        receiver,
        ..
    } = expression
    else {
        return Ok(false);
    };
    // 2026-09-16 (Bug A), preserved: receiver precedes explicit arguments.
    // Postorder traversal has already expanded nested receiver/argument macros.
    let mut full_args = args.clone();
    if let Some(receiver) = receiver {
        full_args.insert(0, (**receiver).clone());
    }
    if let Some(replacement) = resolve_print(name, &full_args, stage, *expansion)? {
        *expression = replacement;
        *expansion += 1;
        return Ok(true);
    }
    Ok(false)
}

fn print_call(value: &Expr) -> Expr {
    Expr::Call("Print#".to_string(), vec![value.clone()], None)
}

/// A newline-printing call — `Print#('\n')`, a Char literal routed through the
/// generic Print# convenience intrinsic (line termination is the macro's job;
/// the printing is the intrinsic's).
fn newline_call() -> Expr {
    Expr::Call("Print#".to_string(), vec![Expr::Char('\n')], None)
}

fn parse_placeholder(inner: &[u8], next: &mut usize, supplied: usize) -> Result<usize, String> {
    if inner.is_empty() {
        let index = *next;
        if index >= supplied {
            return Err(format!(
                "format string references argument {index} but only {supplied} were supplied"
            ));
        }
        *next += 1;
        return Ok(index);
    }
    let spec = std::str::from_utf8(inner)
        .map_err(|_| "invalid placeholder in format string".to_string())?;
    let index = spec
        .parse::<usize>()
        .map_err(|_| format!("invalid placeholder '{{{spec}}}' in format string"))?;
    if index >= supplied {
        return Err(format!(
            "format string argument {{{index}}} is out of range ({supplied} were supplied)"
        ));
    }
    Ok(index)
}

fn expand_format(
    fmt: &[u8],
    args: &[Expr],
    stage: &str,
    expansion: usize,
) -> Result<Vec<Statement>, String> {
    let parts = checked_format(fmt, args.len())?;
    // 2026-12-16 (#293): evaluate all arguments before the first outer
    // Print#. Per-expansion names contain a dot, which source identifiers
    // cannot contain. Distinct names also keep nested argument blocks apart.
    let names: Vec<_> = (0..args.len())
        .map(|index| format!("print.arg.{stage}.{expansion}.{index}"))
        .collect();
    let mut stmts: Vec<_> = names
        .iter()
        .zip(args)
        .map(|(name, arg)| Statement::Let {
            name: name.clone(),
            names: vec![],
            ty: None,
            expr: Some(arg.clone()),
            modifiers: vec![],
        })
        .collect();
    stmts.extend(parts.into_iter().map(|part| {
        let value = match part {
            FmtPart::Literal(bytes) => Expr::Quoted(bytes),
            FmtPart::Argument(index) => Expr::Identifier(names[index].clone()),
        };
        Statement::Expression(print_call(&value))
    }));
    Ok(stmts)
}

/// Resolve a `print!` or `println!` invocation to typed runtime calls.
/// Returns Ok(None) when `name` is not one of ours (e.g. a PascalCase
/// legacy name — the typechecker rejects those with a rename hint).
fn resolve_print(
    name: &str,
    args: &[Expr],
    stage: &str,
    expansion: usize,
) -> Result<Option<Expr>, String> {
    let is_println = name == "println";
    if !is_println && name != "print" {
        return Ok(None);
    }

    // println!() — newline only.
    if args.is_empty() {
        if is_println {
            return Ok(Some(newline_call()));
        }
        return Err("print! requires a value or a format-string argument".to_string());
    }

    let mut stmts = Vec::new();
    if let Expr::Quoted(fmt) = &args[0] {
        // Rust-style format string: value arguments follow the literal.
        stmts = expand_format(fmt, &args[1..], stage, expansion)?;
    } else {
        // Legacy value form: every non-literal argument printed directly.
        // 2026-09-16 (Bug A): all args, not just the first — a chained
        // `obj.print!(x)` passes the receiver as args[0] and must print it too.
        for a in args {
            stmts.push(Statement::Expression(print_call(a)));
        }
    }

    if is_println {
        stmts.push(Statement::Expression(newline_call()));
    }

    // A lone call stands alone (preserves value/expression semantics);
    // multiple calls form a block.
    if let [Statement::Expression(expr)] = stmts.as_slice() {
        return Ok(Some(expr.clone()));
    }
    Ok(Some(Expr::Block(stmts)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(source: &str) -> Vec<TopLevel> {
        let tokens = crate::lexer::tokenize(source).expect("print fixture tokens");
        crate::parser::Parser::new(tokens, source)
            .parse_program()
            .expect("print fixture syntax")
    }

    /// D3 (2026-12-12): an argument the format string does not use is an
    /// error, not a stderr warning plus silent truncation. Rust's
    /// `format_args!` refuses the same call, and the old failure mode was
    /// indistinguishable from "printed nothing".
    #[test]
    fn unused_format_argument_is_an_error() {
        let mut program = parsed(
            r#"
            defn f() { let s: String = "x"; println!("head ", s); };
        "#,
        );
        let err =
            resolve_prints(&mut program, "parsed").expect_err("unused argument must be refused");
        assert!(
            err.contains("does not use"),
            "the message must name the problem; got: {err}"
        );
        assert!(
            err.contains("placeholder"),
            "the message must name the fix; got: {err}"
        );
    }

    #[test]
    fn nested_statement_prints_expand_without_intercepts() {
        let mut program = parsed(
            r#"
            defn diagnostics() {
                foreach item in 0..3 { when item > 0 { println!("item={}",item); }; };
                match 1 { 1 => { println!("one"); }, _ => { println!("other"); }, };
                let nested: Int = { println!("initializer"); 1; };
            };
            obj Console { defn show() { println!("member"); }; };
        "#,
        );
        resolve_prints(&mut program, "parsed").expect("expand all statement positions");
        let mut unresolved = 0;
        let mut calls = 0;
        for item in &program {
            crate::ast::visit::walk_toplevel(item, &mut |expression| match expression {
                Expr::PluginIntercept { .. } => unresolved += 1,
                Expr::Call(name, _, _) if name == "Print#" => calls += 1,
                _ => {}
            });
        }
        assert_eq!(unresolved, 0);
        assert!(calls >= 10, "each diagnostic retains its print and newline");
    }

    #[test]
    fn nested_unknown_plugin_arguments_still_expand_prints() {
        let mut program = parsed("defn nested() { custom!(println!(\"nested\")); };");
        resolve_prints(&mut program, "parsed").expect("nested argument expansion");
        let mut names = Vec::new();
        for item in &program {
            crate::ast::visit::walk_toplevel(item, &mut |expression| {
                if let Expr::PluginIntercept { name, .. } = expression {
                    names.push(name.clone());
                }
            });
        }
        assert_eq!(names, ["custom"]);
    }

    #[test]
    fn exported_definition_prints_expand() {
        let mut program = parsed(r#"export defn say() { println!("exported"); };"#);
        resolve_prints(&mut program, "parsed").expect("export body expansion");
        let mut unresolved = 0;
        for item in &program {
            crate::ast::visit::walk_toplevel(item, &mut |expression| {
                if let Expr::PluginIntercept { .. } = expression {
                    unresolved += 1;
                }
            });
        }
        assert_eq!(unresolved, 0);
    }

    #[test]
    fn malformed_nested_format_is_an_error() {
        let mut program =
            parsed("defn nested() { foreach item in 0..2 { println!(\"{2}\",item); }; };");
        let error = resolve_prints(&mut program, "parsed").expect_err("nested format error");
        assert!(error.contains("out of range"), "{error}");
    }

    #[test]
    fn parse_plain_literal() {
        assert_eq!(
            checked_format(b"hello", 0).unwrap(),
            vec![FmtPart::Literal(b"hello".to_vec())]
        );
    }

    #[test]
    fn parse_sequential_placeholder() {
        assert_eq!(
            checked_format(b"x={}", 1).unwrap(),
            vec![FmtPart::Literal(b"x=".to_vec()), FmtPart::Argument(0)]
        );
    }

    #[test]
    fn parse_positional_placeholder() {
        assert_eq!(
            checked_format(b"{1}:{0}", 2).unwrap(),
            vec![
                FmtPart::Argument(1),
                FmtPart::Literal(b":".to_vec()),
                FmtPart::Argument(0)
            ]
        );
    }

    #[test]
    fn parse_escaped_braces() {
        assert_eq!(
            checked_format(b"a{{b}}c", 0).unwrap(),
            vec![FmtPart::Literal(b"a{b}c".to_vec())]
        );
    }

    #[test]
    fn parse_unmatched_brace_errors() {
        assert!(checked_format(b"oops {", 0).is_err());
        assert!(checked_format(b"oops }", 0).is_err());
    }

    #[test]
    fn parse_bad_placeholder_errors() {
        assert!(checked_format(b"{abc}", 0).is_err());
        assert!(checked_format(b"{-1}", 0).is_err());
    }

    #[test]
    fn expand_out_of_range_positional_errors() {
        let err = checked_format(b"{1}", 0).unwrap_err();
        assert!(err.contains("out of range"), "err was: {err}");
    }

    #[test]
    fn expand_too_few_sequential_errors() {
        let err = checked_format(b"{}", 0).unwrap_err();
        assert!(err.contains("only 0 were supplied"), "err was: {err}");
    }

    #[test]
    fn checked_format_resolves_mixed_positions() {
        let parts = checked_format(b"{1} {} {0}", 2).unwrap();
        let indices: Vec<_> = parts
            .into_iter()
            .filter_map(|part| match part {
                FmtPart::Argument(index) => Some(index),
                _ => None,
            })
            .collect();
        assert_eq!(indices, [1, 0, 0]);
        assert!(checked_format(b"{1}", 2).is_ok());
    }
}
