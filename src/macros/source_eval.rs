//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
// Source text transforms. The 2026-11-10 text evaluator now operates
// exclusively on authored input. Never hand a stage emitted backend text.
// Supported shapes (one statement per line in the block):
//   Find$("needle").ReplaceWith$("text");
//   Find$("needle").InsertBefore$("text"); / .InsertAfter$("text"); / .Delete$();
//   Find$("needle").First$().Count$();        (query values)
//   Source$.Find$("needle").Count$();
//   let s = Find$("needle"); s.InsertBefore$("text");
// Unsupported statements are an ERROR (never a silent no-op).

use crate::ast::{Expr, Statement};
use crate::macros::text_ops::TextSelection;
use std::collections::HashMap;

#[derive(Debug, Clone)]
enum Value {
    Selection(TextSelection),
    Text(String),
    Count(usize),
}

type Env = HashMap<String, Value>;

pub fn evaluate_source_block(body: &[Statement], source: &mut String) -> Result<(), String> {
    let mut env = Env::new();
    for stmt in body {
        eval_stmt(source, stmt, &mut env)?;
    }
    Ok(())
}

fn eval_stmt(source: &mut String, stmt: &Statement, env: &mut Env) -> Result<(), String> {
    match stmt {
        Statement::Expression(expr) => {
            eval(source, expr, env)?;
            Ok(())
        }
        Statement::Let {
            name,
            expr: Some(expr),
            ..
        } => {
            let value = eval(source, expr, env)?;
            env.insert(name.clone(), value);
            Ok(())
        }
        other => Err(format!(
            "Source plugin: unsupported statement ({:?}); use Find$/ReplaceWith$/InsertBefore$/InsertAfter$/Delete$/First$/Last$/Nth$/Count$/Text$ chains",
            std::mem::discriminant(other)
        )),
    }
}

fn eval(source: &mut String, expr: &Expr, env: &mut Env) -> Result<Value, String> {
    match expr {
        Expr::Quoted(bytes) => Ok(Value::Text(String::from_utf8_lossy(bytes).into_owned())),
        Expr::Decimal(n) => Ok(Value::Count(*n as usize)),
        Expr::Identifier(name) if name == "Source$" => Ok(Value::Text(source.clone())),
        Expr::Identifier(name) => env.get(name).cloned().ok_or_else(|| {
            format!("Source plugin: unknown binding '{name}'. Repeat Find$ after a text edit")
        }),
        Expr::Call(name, args, _) => eval_call(source, name, args, env),
        Expr::MethodCall(receiver, name, args, _) => eval_method(source, receiver, name, args, env),
        other => Err(format!(
            "Source plugin: unsupported expression '{other}'; use string literals and Find$/ReplaceWith$ chains"
        )),
    }
}

fn eval_call(
    source: &mut String,
    name: &str,
    args: &[Expr],
    env: &mut Env,
) -> Result<Value, String> {
    match name {
        "Find$" => Ok(Value::Selection(text_selection(
            source, args, env, "Find$",
        )?)),
        "EmitInfo$" => {
            eprintln!("{}", string_arg(args, env, "EmitInfo$")?);
            Ok(Value::Count(0))
        }
        other => Err(format!("Source plugin: unsupported call '{other}'")),
    }
}

fn eval_method(
    source: &mut String,
    receiver: &Expr,
    name: &str,
    args: &[Expr],
    env: &mut Env,
) -> Result<Value, String> {
    // `Source$.Find$("x")` — the receiver is the text buffer itself.
    if matches!(receiver, Expr::Identifier(id) if id == "Source$") {
        return eval_call(source, name, args, env);
    }
    let value = eval(source, receiver, env)?;
    let selection = match value {
        Value::Selection(sel) => sel,
        other => {
            return Err(format!(
                "Source plugin: '{name}' needs a Find$ selection, got {other:?}"
            ));
        }
    };
    // A write can change every subsequent byte offset, including UTF-8 boundaries.
    // Selections belong to the revision they were computed against.
    if matches!(
        name,
        "ReplaceWith$" | "InsertBefore$" | "InsertAfter$" | "Delete$"
    ) {
        env.retain(|_, value| !matches!(value, Value::Selection(_)));
    }
    match name {
        "First$" => Ok(Value::Selection(selection.first(1))),
        "Last$" => Ok(Value::Selection(selection.last(1))),
        "Nth$" => {
            let Some(Expr::Decimal(n)) = args.first() else {
                return Err("Source plugin: Nth$ requires a numeric literal".into());
            };
            Ok(Value::Selection(selection.nth(*n as usize)))
        }
        "Count$" => Ok(Value::Count(selection.count())),
        "Text$" => Ok(Value::Text(selection_text(source, &selection))),
        "ReplaceWith$" => {
            let replacement = string_arg(args, env, "ReplaceWith$")?;
            selection.replace_with(source, &replacement);
            Ok(Value::Count(selection.count()))
        }
        "InsertBefore$" => {
            let content = string_arg(args, env, "InsertBefore$")?;
            selection.insert_before(source, &content);
            Ok(Value::Count(selection.count()))
        }
        "InsertAfter$" => {
            let content = string_arg(args, env, "InsertAfter$")?;
            selection.insert_after(source, &content);
            Ok(Value::Count(selection.count()))
        }
        "Delete$" => {
            selection.delete(source);
            Ok(Value::Count(selection.count()))
        }
        other => Err(format!("Source plugin: unsupported method '{other}'")),
    }
}

fn text_selection(
    source: &str,
    args: &[Expr],
    env: &mut Env,
    op: &str,
) -> Result<TextSelection, String> {
    let needle = string_arg(args, env, op)?;
    if needle.is_empty() {
        return Err("Source plugin: Find$ requires a nonempty string".into());
    }
    Ok(TextSelection::find(source, &needle))
}

fn string_arg(args: &[Expr], env: &mut Env, op: &str) -> Result<String, String> {
    let [arg] = args else {
        return Err(format!(
            "Source plugin: {op} requires exactly one string argument"
        ));
    };
    match arg {
        Expr::Quoted(bytes) => Ok(String::from_utf8_lossy(bytes).into_owned()),
        Expr::Identifier(name) => match env.get(name) {
            Some(Value::Text(text)) => Ok(text.clone()),
            _ => Err(format!(
                "Source plugin: '{op}' argument '{name}' is not text"
            )),
        },
        other => Err(format!(
            "Source plugin: '{op}' requires a string argument, got '{other}'"
        )),
    }
}

fn selection_text(source: &str, selection: &TextSelection) -> String {
    let mut out = String::new();
    for (start, end) in &selection.ranges {
        out.push_str(&source[*start..*end]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(src: &str) -> Vec<Statement> {
        let wrapped = format!("$(Source) {{ {src} }};");
        let tokens = crate::lexer::tokenize(&wrapped).expect("tokenize");
        let items = crate::parser::Parser::new(tokens, &wrapped)
            .parse_program()
            .expect("parse");
        let crate::ast::TopLevel::StageBlock(block) = &items[0] else {
            panic!("expected Source")
        };
        block.body.clone()
    }

    #[test]
    fn text_queries_reject_empty_needles_and_stale_offsets() {
        assert!(TextSelection::find("abc", "").is_empty());
        for (src, reason) in [
            (r#"Find$("").Delete$();"#, "nonempty"),
            (
                r#"let s = Find$("b"); Find$("a").Delete$(); s.Delete$();"#,
                "Repeat Find$",
            ),
        ] {
            let mut input = "ab".to_owned();
            let body = block(src);
            let error = evaluate_source_block(&body, &mut input).unwrap_err();
            assert!(error.contains(reason), "{error}");
        }
    }

    #[test]
    fn find_replace_and_query() {
        let mut source = "target triple = \"x86_64\"\n".to_string();
        let body = block(r#"Find$("x86_64").ReplaceWith$("riscv64");"#);
        evaluate_source_block(&body, &mut source).unwrap();
        assert!(source.contains("riscv64"));
        assert!(!source.contains("x86_64"));
    }

    #[test]
    fn insert_before_and_after() {
        let mut source = "middle".to_string();
        evaluate_source_block(
            &block(r#"Find$("middle").InsertBefore$("a");"#),
            &mut source,
        )
        .unwrap();
        evaluate_source_block(&block(r#"Find$("middle").InsertAfter$("b");"#), &mut source)
            .unwrap();
        assert_eq!(source, "amiddleb");
    }

    #[test]
    fn let_bound_selection_and_count() {
        let mut source = "a a a".to_string();
        let body = block(r#"let s = Find$("a"); s.ReplaceWith$("b");"#);
        evaluate_source_block(&body, &mut source).unwrap();
        assert_eq!(source, "b b b");
    }

    #[test]
    fn unsupported_statement_is_an_error() {
        let mut source = "x".to_string();
        let body = block(r#"when true { Find$("x").Delete$(); };"#);
        assert!(evaluate_source_block(&body, &mut source).is_err());
    }
}
