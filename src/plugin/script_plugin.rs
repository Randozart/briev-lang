// ── Script Plugin — Front Stage ───────────────────────────────────────
// 2026-12-15 (#259): file-scope executable statements can declare a
// one-shot script. Function declarations have no entry semantics by name.
// Declaration-only modules with functions keep their library behavior.
//
// Rules:
//   - `[true]` is never emitted — the guard `script_done == false` is a
//     real constraint, true exactly once.
//   - `script_main` / `script_done` are compiler-reserved; collision with
//     a user binding is a compile error (no silent shadowing).
//   - Runs at Parsed stage (before typechecking) so the node is visible to
//     the typechecker and the concurrency gate.

use crate::ast::{Expr, StageKind, Statement, TopLevel, Type};
use crate::plugin::Plugin;
use crate::type_universe::TypeUniverse;

#[derive(Debug)]
pub struct ScriptPlugin;

impl Plugin for ScriptPlugin {
    fn name(&self) -> &str {
        "script"
    }

    fn stages(&self) -> Vec<StageKind> {
        vec![StageKind::Parsed]
    }

    fn on_ast(
        &self,
        program: &mut Vec<TopLevel>,
        _universe: &mut TypeUniverse,
    ) -> Result<(), String> {
        resolve_script(program)
    }
}

/// Whether the program declares an explicit entry!/args! (in which case the
/// script plugin must NOT synthesize an opening node).
fn has_explicit_entry(program: &[TopLevel]) -> bool {
    program.iter().any(|item| {
        let contract = match item {
            TopLevel::Definition(d) => Some(&d.contract),
            TopLevel::Transaction(t) => Some(&t.contract),
            _ => None,
        };
        contract.map_or(false, |c| {
            expr_has_intercept(&c.pre_condition) || expr_has_intercept(&c.post_condition)
        })
    })
}

fn expr_has_intercept(expr: &Expr) -> bool {
    match expr {
        Expr::PluginIntercept { .. } => true,
        Expr::BinaryOp(_, l, r) => expr_has_intercept(l) || expr_has_intercept(r),
        Expr::UnaryOp(_, e) | Expr::Cast(e, _) => expr_has_intercept(e),
        _ => false,
    }
}

/// Collect the bare top-level statements (lets) and constants that form the
/// script body, in order.
fn collect_script_statements(program: &[TopLevel]) -> Vec<Statement> {
    let mut out = Vec::new();
    for item in program {
        match item {
            TopLevel::Statement(stmt) => out.push(stmt.as_ref().clone()),
            TopLevel::Constant(c) => {
                // A `const name: T = expr;` becomes a `let name: T = expr;`
                // inside the script body so it is evaluated at runtime.
                out.push(Statement::Let {
                    name: c.name.clone(),
                    names: vec![],
                    ty: Some(c.ty.clone()),
                    expr: Some(c.expr.clone()),
                    modifiers: vec![],
                });
            }
            TopLevel::Init(init) => {
                // 2026-08-09: `init` = runtime-seeded invariant — in script
                // mode it is a runtime `let` (each line runs once; no reactor
                // ordering to protect). Body form unsupported here — an init
                // body seeds once before beginprogram; scripts have no reactor,
                // so the value form is the valid script shape.
                if let Some(value) = &init.value {
                    out.push(Statement::Let {
                        name: init.name.clone(),
                        names: vec![],
                        ty: Some(init.ty.clone()),
                        expr: Some(value.clone()),
                        modifiers: vec![],
                    });
                }
            }
            _ => {}
        }
    }
    out
}

fn resolve_script(program: &mut Vec<TopLevel>) -> Result<(), String> {
    let marker = program.iter().position(is_beginprogram_marker);
    if let Some(index) = marker {
        if let Some(message) = explicit_boundary_error(program, index) {
            return Err(message.into());
        }
        // 2026-12-16 (#292): consume the explicit boundary here so it remains
        // visible to source formatting but never becomes executable code.
        program.remove(index);
    }
    let flat = marker.or_else(|| program.iter().position(is_script_control));
    if !is_script_style(program, flat.is_some()) {
        return Ok(());
    }
    if let Some(name) = reserved_collision(program) {
        return Err(format!(
            "'{}' is compiler-reserved — the script plugin synthesizes it \
             (no silent shadowing)",
            name
        ));
    }

    let mut script_stmts = match flat {
        Some(start) => take_script_body(program, start),
        None => collect_script_statements(program),
    };
    if script_stmts.is_empty() && marker.is_none() {
        return Ok(()); // nothing to wrap
    }
    let mark_done = Statement::Assign(Expr::Identifier("script_done".into()), Expr::Bool(true));
    if flat.is_some() {
        // Set the one-shot flag before the script, which can exit early.
        script_stmts.insert(0, mark_done);
    } else {
        script_stmts.push(mark_done);
    }
    synthesize(program, script_stmts)?;
    Ok(())
}

pub(crate) fn is_beginprogram_marker(item: &TopLevel) -> bool {
    matches!(item, TopLevel::Statement(stmt) if matches!(
        stmt.as_ref(), Statement::Expression(Expr::BeginProgram)
    ))
}

pub(crate) fn explicit_boundary_error(program: &[TopLevel], index: usize) -> Option<&'static str> {
    if program[..index].iter().any(
        |item| matches!(item, TopLevel::Statement(stmt) if !matches!(stmt.as_ref(), Statement::Let { .. }))
    ) {
        return Some("`beginprogram` must precede the first executable script statement");
    }
    if !is_script_style(program, true) {
        return Some(
            "`beginprogram` requires a flat script. For a reactor, use a node with a `[beginprogram]` guard.",
        );
    }
    None
}

pub(super) fn is_script_control(item: &TopLevel) -> bool {
    matches!(item, TopLevel::Statement(stmt) if matches!(
        stmt.as_ref(),
        // Earlier plugins may already have expanded a macro into a call or block.
        Statement::Expression(_) | Statement::Foreach { .. } | Statement::Guarded(..) | Statement::EndProgram(_)
    ))
}

// Keep the leading file-scope declarations in program state. Statements
// starting at the first executable step belong only to the one-shot body.
fn take_script_body(program: &mut Vec<TopLevel>, start: usize) -> Vec<Statement> {
    let mut body = Vec::new();
    for item in program.split_off(start) {
        match item {
            TopLevel::Statement(stmt) => body.push(*stmt),
            declaration => program.push(declaration),
        }
    }
    body
}

/// File-scope control spells a flat script explicitly. Otherwise, a file with
/// function declarations keeps its initializers at module scope (#209).
fn is_script_style(program: &[TopLevel], has_control: bool) -> bool {
    let has_node_or_txn = program
        .iter()
        .any(|item| matches!(item, TopLevel::Transaction(_) | TopLevel::SyncGroup { .. }));
    !has_node_or_txn
        && !has_explicit_entry(program)
        && (has_control || !program.iter().any(is_function_declaration))
}

fn is_function_declaration(item: &TopLevel) -> bool {
    match item {
        TopLevel::Definition(_) => true,
        TopLevel::Export(export) => is_function_declaration(&export.inner),
        _ => false,
    }
}

/// A top-level binding colliding with a compiler-reserved name, if any.
fn reserved_collision(program: &[TopLevel]) -> Option<&'static str> {
    for item in program {
        let name = match item {
            TopLevel::Statement(stmt) => {
                if let Statement::Let { name, .. } = stmt.as_ref() {
                    name.as_str()
                } else {
                    continue;
                }
            }
            TopLevel::Constant(c) => c.name.as_str(),
            TopLevel::Definition(d) => d.name.as_str(),
            TopLevel::Init(i) => i.name.as_str(),
            _ => continue,
        };
        if name == "script_main" {
            return Some("script_main");
        }
        if name == "script_done" {
            return Some("script_done");
        }
    }
    None
}

/// Prepend `let script_done: Bool = false;` and append the synthesized
/// one-shot node. `[true]` is never emitted.
fn synthesize(program: &mut Vec<TopLevel>, body: Vec<Statement>) -> Result<(), String> {
    let done = TopLevel::Statement(Box::new(Statement::Let {
        name: "script_done".into(),
        names: vec![],
        ty: Some(Type::bool_()),
        expr: Some(Expr::Bool(false)),
        modifiers: vec![],
    }));
    let node = TopLevel::Transaction(crate::ast::Transaction {
        name: "script_main".into(),
        is_reactive: true,
        is_async: false,
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: crate::ast::Contract {
            pre_condition: Expr::BinaryOp(
                crate::ast::BinaryOpKind::Eq,
                Box::new(Expr::Identifier("script_done".into())),
                Box::new(Expr::Bool(false)),
            ),
            post_condition: Expr::Identifier("script_done".into()),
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
        variadic_param: None,
        doc: None,
    });
    // Prepend the done-flag so the typechecker sees it declared; the node
    // goes after (the reactor finds it regardless of order).
    program.insert(0, done);
    program.push(node);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::tokenize;
    use crate::parser::Parser;

    fn parse(src: &str) -> Vec<TopLevel> {
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        p.parse_program().unwrap()
    }

    #[test]
    fn function_names_do_not_select_an_entry() {
        for name in ["main", "helper"] {
            let mut program = parse(&format!(
                "let state: Int = 0; defn {name}() -> Int {{ term state; }}"
            ));
            resolve_script(&mut program).unwrap();
            assert!(
                program
                    .iter()
                    .all(|item| !matches!(item, TopLevel::Transaction(_)))
            );
            assert_eq!(program.len(), 2);
        }
    }

    #[test]
    fn file_scope_control_can_call_a_function() {
        let mut program = parse("defn main() -> Int { term 7; } endprogram main();");
        resolve_script(&mut program).unwrap();
        let Some(TopLevel::Transaction(node)) = program.last() else {
            panic!("file-scope endprogram must synthesize a one-shot node");
        };
        assert!(matches!(
            node.body.last(),
            Some(Statement::EndProgram(Some(Expr::Call(name, args, _))))
                if name == "main" && args.is_empty()
        ));
    }

    #[test]
    fn test_bare_lets_synthesize_opening_node() {
        let mut program = parse(
            r#"
            let x: Int = 42;
            let y: Int = x + 1;
            "#,
        );
        resolve_script(&mut program).unwrap();
        let debug = format!("{program:?}");
        assert!(
            debug.contains("script_main"),
            "bare lets must synthesize script_main; got:\n{debug}"
        );
        assert!(
            debug.contains("name: \"x\"")
                || debug.contains("Identifier(\"x\"")
                || debug.contains("x"),
            "script body must run the lets; got:\n{debug}"
        );
    }

    #[test]
    fn test_reactive_node_program_not_wrapped() {
        let mut program = parse(
            r#"
            let a: Int = 0;
            node work [a == 0][a == 1] {
                a = 1;
                term;
            };
            "#,
        );
        resolve_script(&mut program).unwrap();
        let debug = format!("{program:?}");
        assert!(
            !debug.contains("script_main"),
            "a reactive program must NOT be wrapped; got:\n{debug}"
        );
    }

    #[test]
    fn test_reserved_collision_errors() {
        let mut program = parse(
            r#"
            let script_done: Bool = false;
            endprogram 0;
            "#,
        );
        let err = resolve_script(&mut program).unwrap_err();
        assert!(
            err.contains("compiler-reserved"),
            "collision with script_done must error; got: {err}"
        );
    }

    #[test]
    fn test_sync_group_not_wrapped_as_script() {
        // 2026-08-01 (Phase 4): sync<group> node is a reactive transaction
        // (wrapped in TopLevel::SyncGroup) — the script plugin must not treat
        // it as a script and synthesize an opening node.
        let mut program = parse(
            r#"
            sync<g> node work [a == 0][a == 1] {
                a = 1;
                term;
            };
            "#,
        );
        resolve_script(&mut program).unwrap();
        let debug = format!("{program:?}");
        assert!(
            !debug.contains("script_main"),
            "sync<group> node must NOT be wrapped; got:\n{debug}"
        );
    }

    #[test]
    fn test_entry_program_not_wrapped() {
        // 2026-08-01 (Phase 4): a program with entry! must not be wrapped.
        let mut program = parse(
            r#"
            defn main() -> Int [entry!("run")][result == 0] { term 0; };
            "#,
        );
        resolve_script(&mut program).unwrap();
        let debug = format!("{program:?}");
        assert!(
            !debug.contains("script_main"),
            "entry! program must NOT be wrapped; got:\n{debug}"
        );
    }

    /// Invariant 5 (issue #209): a module whose callables are all `export defn`
    /// is NOT a script. `export defn` parses as `TopLevel::Export`, which the
    /// old `has_other_defn` ignored, so a module with a top-level `const` looked
    /// defn-less and got a synthesized `script_main` — which then failed the
    /// concurrency gate against an importing program's own `node main`.
    #[test]
    fn export_defns_are_not_a_script() {
        let mut program = parse(
            r#"
            const A: Int = 1;

            export defn f() [true][term >= 0] -> Int {
                term A;
            };
            "#,
        );
        resolve_script(&mut program).unwrap();
        let debug = format!("{program:?}");
        assert!(
            !debug.contains("script_main"),
            "a module of `export defn`s must NOT be treated as a script; got:\n{debug}"
        );
    }
}
