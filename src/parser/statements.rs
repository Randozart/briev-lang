// ── Statement Parser ───────────────────────────────────────────────────
// 2026-07-12: Phase 1.3 — Parse statement-level constructs.
// Flat code: each function is max 2 levels.
// Handles: let, assign, term, if, guard, foreach, trg, asm, sync, return, escape, metadata.

use super::helpers::Parser;
use crate::ast::{Expr, MatchArm, Pattern, PropertyValue, Statement, TopLevel, Type};
use crate::errors::{Span, SyntaxError};
use crate::lexer::Token;

/// One instance-array dimension: optional index binder name (`i` in
/// `[i:5]`) and the extent. Module scope (Praetor: no structs in impls).
pub(crate) struct InstanceDim {
    pub name: Option<String>,
    pub size: i64,
}

impl<'a> Parser<'a> {
    /// Parse a single statement.
    pub fn parse_statement(&mut self) -> Result<Statement, SyntaxError> {
        self.enter_parse_depth()?;
        let result = self.parse_statement_inner();
        self.depth -= 1;
        result
    }

    fn parse_statement_inner(&mut self) -> Result<Statement, SyntaxError> {
        self.charge_parse_step()?;
        // 2026-12-09 (W6, plan 2026-12-09-hardware-closure-and-allocation.md):
        // `wait <e>;` — a timing gate. Contextual keyword; checked before the
        // match on the next token.
        if self.check_identifier("wait") {
            return self.parse_wait_statement();
        }
        match self.peek() {
            Some(Token::Let) => self.parse_let_statement(),
            // 2026-09-22 (order-free-modifiers plan): `vol`/`out`/`mem`/
            // `reg` compose in any order before `let` (`vol let`,
            // `out vol let`, `mem reg let`). The shared scanner consumes the
            // run; the let is required and the annotations are recorded.
            Some(Token::Mem) | Some(Token::Reg) | Some(Token::Vol) | Some(Token::Out)
                if self.peek_targets_let() =>
            {
                let prefix = self.consume_modifier_prefix()?;
                let mut stmt = self.parse_let_statement()?;
                if let Statement::Let { modifiers, .. } = &mut stmt {
                    modifiers.extend(prefix.annotations);
                }
                Ok(stmt)
            }
            Some(Token::BeginProgram) if self.peek_next() == Some(&Token::Semicolon) => {
                let span = self.make_span(self.tokens[self.pos].1.clone());
                self.advance();
                Err(SyntaxError::InvalidStatement {
                    reason: "a standalone `beginprogram` belongs at file scope. Use `[beginprogram]` as a node's startup guard.".into(),
                    span,
                })
            }
            Some(Token::Term) => self.parse_term_statement(),
            Some(Token::Trap) => {
                self.pos += 1;
                self.eat(&Token::Semicolon);
                Ok(Statement::Trap)
            }
            // 2026-09-06 (halt slice): halt; — the bare-metal stop.
            Some(Token::Halt) => {
                self.pos += 1;
                self.eat(&Token::Semicolon);
                Ok(Statement::Halt)
            }
            Some(Token::EndProgram) => self.parse_endprogram_statement(),
            Some(Token::Rollback) => self.parse_rollback_statement(),
            Some(Token::Foreach) => self.parse_foreach_statement(),
            // 2026-12-17 (parallel-foreach): `parallel item in items { ... }`
            // is a standalone sibling of `foreach`, not a modifier on it.
            Some(Token::Parallel) => self.parse_foreach_statement(),
            // 2026-11-08 (seq-loop decision): `seq foreach` — the declared
            // iteration order is part of the observable semantics (no
            // reordering/overlap/parallelization). Scoped statement
            // modifier; only `seq` is admitted on a loop today.
            // 2026-11-08 (seq contract + numeric pair): statement-level
            // modifiers on a loop. `seq` declares the iteration order
            // observable; `approx`/`exact` are the per-fold numeric license /
            // pin (overriding the node-level pair). Order-free run;
            // duplicates and the approx/exact contradiction are errors.
            Some(Token::Seq) | Some(Token::Approx) | Some(Token::Exact)
                if self.statement_modifiers_target_foreach() =>
            {
                let mut mods: Vec<crate::ast::Annotation> = Vec::new();
                loop {
                    let name = match self.peek() {
                        Some(Token::Seq) => "seq",
                        Some(Token::Approx) => "approx",
                        Some(Token::Exact) => "exact",
                        _ => break,
                    };
                    let other = match name {
                        "approx" => "exact",
                        "exact" => "approx",
                        _ => "",
                    };
                    if mods.iter().any(|m| m.name == name) {
                        return Err(self.dup_modifier(name));
                    }
                    if !other.is_empty() && mods.iter().any(|m| m.name == other) {
                        return Err(self.dup_modifier(&format!("{name}/{other} (contradiction)")));
                    }
                    self.pos += 1;
                    mods.push(crate::ast::Annotation {
                        name: name.to_string(),
                        value: None,
                    });
                }
                let mut stmt = self.parse_foreach_statement()?;
                if let Statement::Foreach { modifiers, .. } = &mut stmt {
                    modifiers.extend(mods);
                }
                Ok(stmt)
            }
            Some(Token::Break) => {
                self.pos += 1;
                self.eat(&Token::Semicolon);
                Ok(Statement::Break)
            }
            Some(Token::Trg) => self.parse_trg_binding(),
            Some(Token::Sync) => self.parse_sync_block(),
            Some(Token::Defer) => self.parse_defer_statement(),
            Some(Token::Mutex) => self.parse_mutex_statement(),
            // 2026-08-23 (F1 unified match dispatch): route ALL match to the
            // EXPRESSION form (parse_match_expr) and wrap in Statement::
            // Expression. The old parse_match_statement used block-body arms
            // with `;` separators — a different grammar that caused cascading
            // parse errors when used in defn bodies expecting expression-form
            // arms. SPEC §11.3 defines match as an expression.
            Some(Token::Match) => {
                self.advance(); // consume 'match'
                let expr = self.parse_match_expr()?;
                // 2026-12-19 (#325): a statement-position match may end with
                // the optional body terminator just like `when`/`foreach`.
                // Leaving it for the next statement used to manufacture a
                // spurious `0;` on a formatter round-trip.
                self.eat(&Token::Semicolon);
                Ok(crate::ast::Statement::Expression(expr))
            }
            Some(Token::LBrace) => self.parse_block_statement(),
            Some(Token::LBracket) => self.parse_guard_statement_bracket(),
            Some(Token::When) => self.parse_guard_statement_when(),
            // 2026-12-09 (W6, plan 2026-12-09-hardware-closure-and-allocation.md):
            // `wait <e>;` — a timing gate. Blocks execution until the
            // condition is true. Desugars to a reactive node precondition.
            // Contextual keyword; checked before the match on the next token.
            Some(Token::Hold) => self.parse_hold_statement(),
            // 2026-11-10 (SPEC §8.11): `expect <bool>;`
            Some(Token::Expect) => self.parse_expect_statement(),
            Some(Token::Semicolon) => {
                self.pos += 1;
                Ok(Statement::Expression(crate::ast::Expr::Decimal(0)))
            }
            // 2026-08-01 (Phase 3): Discard — `<- queue;` (read discard) /
            // `~<- queue;` (destructive discard). The `&` marker is removed.
            Some(Token::ArrowLeft) | Some(Token::TildeArrowLeft) => {
                self.parse_arrow_discard_statement()
            }
            _ => {
                // 2026-07-24: Skip doc comments inside blocks too
                if let Some(&Token::DocComment(_) | &Token::DocCommentBang(_)) = self.peek() {
                    self.pos += 1;
                    return self.parse_statement();
                }
                // Keywords that lex as identifiers: if, $defn, $txn
                // 2026-08-22 (Phase 8, SPEC §12.2): `yield;` — cooperative
                // cancellation point. Contextual keyword; identifiers named
                // yield elsewhere are untouched.
                if self.check_identifier("yield") {
                    self.pos += 1;
                    self.expect(Token::Semicolon)?;
                    Ok(Statement::Yield)
                } else if self.check_identifier("check") {
                    // 2026-08-23 (SPEC §10.x): liveness check — assert expr
                    // holds at this point. Compile-time proven/rejected, or
                    // runtime assertion for unprovable loops.
                    self.pos += 1;
                    let cond = self.parse_expression()?;
                    self.expect(Token::Semicolon)?;
                    Ok(Statement::Check(cond))
                } else if self.check_identifier("return") {
                    let span = self.current_span();
                    self.pos += 1; // consume `return`
                    return Err(SyntaxError::InvalidStatement {
                        reason: "Briev has no `return` statement. A defn's value is its trailing \
                                 expression, or `term <value>` for an early exit; a bare \
                                 `term;` is the completeness check at that point. \
                                 `endprogram` closes the program."
                            .to_string(),
                        span,
                    });
                } else if self.check_identifier("if") || self.check_identifier("else") {
                    // 2026-08-22 (spec-conformance plan Phase 1b): SPEC §11.1 —
                    // Briev has no `if`/`else`; branching is exhaustive `match`,
                    // one-sided execution is `when` or inline guards. The parser
                    // previously accepted full if/else trees (deviation D1);
                    // the if-statement AST variant and every consumer were
                    // excised alongside.
                    // Undo: restore parse_if_statement + this dispatch to it.
                    let span = self.current_span();
                    Err(SyntaxError::InvalidStatement {
                        reason: "`if`/`else` do not exist in Briev. Use an exhaustive \
                                 `match cond { true => …, false => … };` for two-way \
                                 branching, or `when cond { … };` / `[cond] stmt;` for \
                                 one-sided guarded execution."
                            .to_string(),
                        span,
                    })
                } else if self.check_identifier("$defn") {
                    self.parse_inline_defn()
                } else if self.check(&Token::ExclaimArrow) {
                    Err(self.retired_exclaim_arrow())
                } else if self.check(&Token::Attr) {
                    self.parse_attr_statement()
                } else if self.check_identifier("free") {
                    self.parse_lifetime_hint(true)
                } else if self.check_identifier("keep") {
                    self.parse_lifetime_hint(false)
                } else if self.check_identifier("open") {
                    // 2026-09-22 (D16 p3b): `open a.pin, b.pin;` — disconnection.
                    // Comma separates the two pins; parse_expression stops at `,`.
                    self.pos += 1; // consume 'open'
                    let lhs = self.parse_expression()?;
                    self.expect(Token::Comma)?;
                    let rhs = self.parse_expression()?;
                    self.expect(Token::Semicolon)?;
                    Ok(Statement::Open(Box::new(lhs), Box::new(rhs)))
                } else {
                    // 2026-08-22 (spec-conformance plan Phase 2): a
                    // declaration-shaped misspelled keyword (`nod ready { … }`)
                    // dies here as a generic expression error — intercept the
                    // Ident Ident shape and suggest. `Ident { … }` is left to
                    // fall through: it is a struct literal.
                    if let Some(Token::Identifier(name)) = self.peek() {
                        if matches!(
                            self.tokens.get(self.pos + 1).map(|(t, _)| t),
                            Some(Token::Identifier(_))
                        ) {
                            return self.error_unknown_item(name, "statement");
                        }
                    }
                    self.parse_expression_statement()
                }
            }
        }
    }

    /// let name: Type = expr;
    pub fn parse_let_statement(&mut self) -> Result<Statement, SyntaxError> {
        self.pos += 1;
        // 2026-07-25: Tuple destructuring: let (a, b) = expr;
        // Also: let _ = expr; (discard binding)
        let names = if self.eat(&Token::LParen) {
            let mut names = Vec::new();
            while !self.check(&Token::RParen) {
                if !names.is_empty() {
                    self.expect(Token::Comma)?;
                }
                names.push(self.expect_identifier()?);
            }
            self.expect(Token::RParen)?;
            names
        } else {
            vec![self.expect_identifier()?]
        };
        let ty = self.parse_optional_type()?;
        let expr = if self.eat(&Token::Eq) {
            Some(self.parse_expression()?)
        } else {
            None
        };
        self.expect(Token::Semicolon)?;
        let first = names.first().cloned().unwrap_or_default();
        Ok(Statement::Let {
            name: first,
            names,
            ty,
            expr,
            modifiers: Vec::new(),
        })
    }

    /// E1 — bounded instance arrays: `let r_pu[2]: Resistor = Resistor { … };`,
    /// `let c[i:5]: Capacitor = Capacitor { … };`, multi-dim
    /// `let mesh[i:16][j:8]: Resistor = Resistor { … };`.
    ///
    /// Expands eagerly into ONE plain top-level `Statement::Let` per element,
    /// named with literal indices (`r_pu[0]`, `mesh[0][3]`) — the E11
    /// discipline: every downstream consumer (netlist derivation, emitter,
    /// contracts via `resolve_pin`) stays array-blind. The optional
    /// `name:` prefix inside a dimension (`[i:5]`) labels the index; E2
    /// (2026-09-27) consumes it: a bare binder used as a bracket index in a
    /// literal field substitutes to that element's index (`value: w[i][j]`
    /// → `value: w[0][1]`) — the table feed. Population decisions still
    /// live in generator programs, never the compiler (plan T1).
    ///
    /// Only component literals are accepted: an instance array exists to
    /// mass-instantiate parts. Scalar/aggregate bindings keep the type-side
    /// form `name: T[N]`. A total of 1 element yields the bare name
    /// (`let x[1]: T` → `x`), mirroring E11's single-pin rule.
    pub fn parse_let_array(&mut self) -> Result<Vec<TopLevel>, SyntaxError> {
        self.pos += 1; // `let`
        let base = self.expect_identifier()?;
        let dims = self.parse_instance_array_dims()?;
        let total: i64 = dims.iter().map(|d| d.size).product();
        if total > 4096 {
            return self.error_at_current(&format!(
                "an instance array expands to {} elements (max 4096) — split the declaration",
                total
            ));
        }
        let (ty, expr) = self.parse_instance_array_init(&base)?;
        let elements = Self::expand_instance_elements(&base, &dims);
        let out = elements
            .into_iter()
            .map(|(name, idxs)| {
                let binders: Vec<(String, i64)> = dims
                    .iter()
                    .zip(idxs.iter())
                    .filter_map(|(d, &i)| d.name.clone().map(|n| (n, i)))
                    .collect();
                TopLevel::Statement(Box::new(Statement::Let {
                    name: name.clone(),
                    names: vec![name],
                    ty: ty.clone(),
                    expr: Some(substitute_index_binders(&expr, &binders)),
                    modifiers: Vec::new(),
                }))
            })
            .collect();
        Ok(out)
    }

    /// Parse one or more `[<binder>:]<extent>]` dimensions after an
    /// instance-array name; a zero/negative extent is an error.
    fn parse_instance_array_dims(&mut self) -> Result<Vec<InstanceDim>, SyntaxError> {
        let mut dims: Vec<InstanceDim> = Vec::new();
        while self.eat(&Token::LBracket) {
            // Optional index binder: `[i:5]` — `i:` labels the dimension
            // and feeds E2's per-element table-index substitution.
            let mut name = None;
            if matches!(self.peek(), Some(Token::Identifier(_)))
                && matches!(self.peek_next(), Some(Token::Colon))
            {
                if let Some(Token::Identifier(n)) = self.peek() {
                    name = Some(n.clone());
                }
                self.pos += 1;
                self.expect(Token::Colon)?;
            }
            let n = self.expect_integer()?;
            if n < 1 {
                return self.error_at_current(&format!(
                    "instance-array dimension must have at least 1 element, got {}",
                    n
                ));
            }
            self.expect(Token::RBracket)?;
            dims.push(InstanceDim { name, size: n });
        }
        Ok(dims)
    }

    /// Parse `: T = <expr>;` after an instance-array header; the
    /// initializer must be a component literal (mass-instantiation only).
    fn parse_instance_array_init(
        &mut self,
        base: &str,
    ) -> Result<(Option<Type>, Expr), SyntaxError> {
        let ty = self.parse_optional_type()?;
        let Some(expr) = (if self.eat(&Token::Eq) {
            Some(self.parse_expression()?)
        } else {
            None
        }) else {
            return self.error_at_current(&format!(
                "instance array '{}' needs a component literal: `let {}[N]: T = T {{ value: … }};`",
                base, base
            ));
        };
        if !matches!(expr, Expr::StructLiteral { .. }) {
            return self.error_at_current(&format!(
                "an instance array binds a component literal — the initializer of '{}' is not one; scalar arrays use `{}: T[N]`",
                base, base
            ));
        }
        self.expect(Token::Semicolon)?;
        Ok((ty, expr))
    }

    /// Expand instance-array dimensions into (element name, per-dimension
    /// indices), row-major with the last dimension varying fastest. A total
    /// of 1 yields the bare name (E11's single-element rule mirrored). The
    /// per-element indices feed E2's named-binder substitution.
    fn expand_instance_elements(base: &str, dims: &[InstanceDim]) -> Vec<(String, Vec<i64>)> {
        let total: i64 = dims.iter().map(|d| d.size).product();
        if total == 1 {
            return vec![(base.to_string(), dims.iter().map(|_| 0).collect())];
        }
        let mut out: Vec<(String, Vec<i64>)> = vec![(String::new(), Vec::new())];
        for d in dims {
            let mut next = Vec::with_capacity(out.len() * d.size as usize);
            for (prefix, idxs) in &out {
                for k in 0..d.size {
                    let mut idxs_k = idxs.clone();
                    idxs_k.push(k);
                    next.push((format!("{}[{}]", prefix, k), idxs_k));
                }
            }
            out = next;
        }
        out.into_iter()
            .map(|(s, idxs)| (format!("{}{}", base, s), idxs))
            .collect()
    }

    /// term expr;
    fn parse_term_statement(&mut self) -> Result<Statement, SyntaxError> {
        self.pos += 1;
        let val = if !self.check(&Token::Semicolon) && !self.check(&Token::RBrace) {
            Some(self.parse_expression()?)
        } else {
            None
        };
        // 2026-07-25: term expr? — conditional term (desugars to when-guard).
        // Check for ? AFTER the expression (before semicolon).
        if let Some(ref expr) = val {
            if let Expr::Exists(name) = expr {
                // term fn? → when fn? { term fn; };
                self.expect(Token::Semicolon)?;
                let call = Expr::Call(name.clone(), vec![], None);
                return Ok(Statement::Guarded(
                    expr.clone(),
                    vec![Statement::Term(Some(call))],
                ));
            }
        }
        self.expect(Token::Semicolon)?;
        Ok(Statement::Term(val))
    }

    /// endprogram; or endprogram code; — process boundary (SPEC §11.5).
    /// 2026-08-06: renamed from `exit program` (and, before that, `term!`).
    fn parse_endprogram_statement(&mut self) -> Result<Statement, SyntaxError> {
        self.pos += 1; // consume 'endprogram'
        let val = if !self.check(&Token::Semicolon) {
            Some(self.parse_expression()?)
        } else {
            None
        };
        self.expect(Token::Semicolon)?;
        Ok(Statement::EndProgram(val))
    }

    /// rollback expr;
    fn parse_rollback_statement(&mut self) -> Result<Statement, SyntaxError> {
        self.pos += 1;
        let val = if !self.check(&Token::Semicolon) {
            Some(self.parse_expression()?)
        } else {
            None
        };
        self.expect(Token::Semicolon)?;
        Ok(Statement::Rollback(val))
    }

    /// True when the current token is a statement modifier and the run of
    /// modifiers ahead terminates at `foreach`.
    pub(super) fn statement_modifiers_target_foreach(&self) -> bool {
        let mut i = self.pos;
        loop {
            match self.tokens.get(i).map(|(t, _)| t) {
                Some(Token::Seq) | Some(Token::Approx) | Some(Token::Exact) => i += 1,
                Some(Token::Foreach) => return true,
                _ => return false,
            }
        }
    }

    /// foreach(item in list) { ... } and its standalone sibling
    /// `parallel item in list { ... }`.
    fn parse_foreach_statement(&mut self) -> Result<Statement, SyntaxError> {
        let parallel = matches!(self.peek(), Some(Token::Parallel));
        self.pos += 1;
        // 2026-08-12 (Iterable protocol): the PARENLESS form `foreach x in
        // expr { ... }` is primary — the `in` keyword IS the binding; the
        // parens were redundant call-lookalike syntax (SPEC §11.4, and the
        // `()`-means-application delimiter rule). The `( item in list )` paren
        // form remains a tolerated legacy form during migration.
        let had_paren = self.eat(&Token::LParen);
        let item = self.expect_identifier()?;
        // Optional loop invariant, written between the binder and `in`:
        //
        //   foreach i [acc == i && i <= n] in 0..n { ... }
        //
        // It cannot sit after the iterable: the list is parsed as an expression
        // and a postfix `[` is the index operator, so `0..n [I]` would read as
        // indexing the range.
        let invariant = if self.check(&Token::LBracket) {
            self.pos += 1;
            let property = self.parse_expression()?;
            self.expect(Token::RBracket)?;
            Some(property)
        } else {
            None
        };
        self.eat_identifier("in");
        let list = self.parse_expression()?;
        if had_paren {
            self.expect(Token::RParen)?;
        }
        let body = self.parse_block()?;
        // 2026-08-05 (Phase 2 canonical formatter): consume optional `;`
        // (matches when/match termination).
        self.eat_body_terminator();
        let mut modifiers = Vec::new();
        if parallel {
            modifiers.push(crate::ast::Annotation {
                name: "parallel".to_string(),
                value: None,
            });
        }
        if let Some(property) = invariant {
            modifiers.push(crate::ast::Annotation {
                name: "invariant".to_string(),
                value: Some(property),
            });
        }
        Ok(Statement::Foreach {
            item,
            list: Box::new(list),
            body,
            modifiers,
        })
    }

    /// trg name @ instance.port;
    fn parse_trg_binding(&mut self) -> Result<Statement, SyntaxError> {
        self.pos += 1;
        let name = self.expect_identifier()?;
        self.expect(Token::At)?;
        let instance = self.parse_expression()?;
        // 2026-08-01 (Phase 4): the `.port` is removed — whole-target form.
        self.expect(Token::Semicolon)?;
        Ok(Statement::TrgBinding { name, instance })
    }

    /// `free x;` (free_hint = true) / `keep x;` (free_hint = false) — a
    /// lifetime-hint statement (2026-08-01, Phase 5).
    fn parse_lifetime_hint(&mut self, free_hint: bool) -> Result<Statement, SyntaxError> {
        self.pos += 1; // consume 'free' / 'keep'
        let name = self.expect_identifier()?;
        self.expect(Token::Semicolon)?;
        if free_hint {
            Ok(Statement::FreeHint(name))
        } else {
            Ok(Statement::KeepHint(name))
        }
    }

    /// sync { ... }
    fn parse_sync_block(&mut self) -> Result<Statement, SyntaxError> {
        self.pos += 1;
        let body = self.parse_block()?;
        // 2026-08-05 (Phase 2 canonical formatter): consume optional `;`.
        self.eat_body_terminator();
        Ok(Statement::SyncBlock(body))
    }

    /// `defer { ... }` — cleanup registered for the current transaction;
    /// runs LIFO on `term`, `rollback`, and `endprogram` (2026-08-09, Phase 10).
    fn parse_defer_statement(&mut self) -> Result<Statement, SyntaxError> {
        self.pos += 1;
        let body = self.parse_block()?;
        self.eat_body_terminator();
        Ok(Statement::Defer(body))
    }

    /// `mutex { ... }` — a serial section (2026-08-09, Phase 10).
    fn parse_mutex_statement(&mut self) -> Result<Statement, SyntaxError> {
        self.pos += 1;
        let body = self.parse_block()?;
        self.eat_body_terminator();
        Ok(Statement::Mutex(body))
    }

    /// { stmt; stmt; ... }
    fn parse_block_statement(&mut self) -> Result<Statement, SyntaxError> {
        let stmts = self.parse_block()?;
        // 2026-08-05 (Phase 2 canonical formatter): consume optional `;`.
        self.eat_body_terminator();
        Ok(Statement::Block(stmts))
    }

    /// [condition]; — convergence gate (Statement::Gate)
    /// [condition] stmt; — prefix guarded single statement (Statement::Guarded)
    /// [condition] { body } — REJECTED (use `when condition { body }`)
    fn parse_guard_statement_bracket(&mut self) -> Result<Statement, SyntaxError> {
        self.pos += 1; // consume '['
        let cond = self.parse_expression()?;
        self.expect(Token::RBracket)?;
        match self.peek() {
            Some(Token::LBrace) => {
                // 2026-07-26: Hard reject — block bodies require `when` keyword.
                // The bracket prefix [cond] is for gates ([cond];) and prefix
                // guarded single statements ([cond] stmt;) only.
                self.error_at_current(
                    "block bodies require `when` keyword: use `when expr { ... }` instead of `[expr] { ... }`"
                )
            }
            Some(Token::Semicolon) => {
                // [cond]; — standalone convergence gate
                self.pos += 1; // consume ';'
                Ok(Statement::Gate(cond))
            }
            _ => {
                // [cond] stmt; — prefix guarded single statement
                let stmt = self.parse_statement()?;
                Ok(Statement::Guarded(cond, vec![stmt]))
            }
        }
    }

    /// True when the token after `when` begins a multi-branch condition table
    /// (`when { cond => ... }`) rather than an existing block expression
    /// condition followed by a body (`when { block } { ... }`).
    fn when_block_starts_arm_table(&self) -> bool {
        if !self.check(&Token::LBrace) {
            return false;
        }
        let mut depth: i32 = 0;
        for i in self.pos..self.tokens.len() {
            let token = &self.tokens[i].0;
            match token {
                Token::LBrace | Token::LParen | Token::LBracket => depth += 1,
                Token::RBrace | Token::RParen | Token::RBracket => {
                    depth -= 1;
                    if depth == 0 {
                        // A following `{` means the old `when { block } { body }`
                        // form. Without it, give the table parser the chance to
                        // diagnose a missing fallback or malformed arm.
                        return !matches!(
                            self.tokens.get(i + 1).map(|(token, _)| token),
                            Some(Token::LBrace)
                        );
                    }
                }
                Token::FatArrow if depth == 1 => return true,
                _ => {}
            }
        }
        true
    }

    /// Parse `when { cond => expr, ... , _ => expr }` as an ordered first-match
    /// condition table. It lowers to the existing guarded match expression:
    /// `match 0 { _ when cond => expr, ..., _ => expr }`, so every analysis
    /// and backend shares one implementation.
    fn parse_conditional_when_statement(&mut self) -> Result<Statement, SyntaxError> {
        self.expect(Token::LBrace)?;
        let mut arms: Vec<MatchArm> = Vec::new();
        let mut saw_fallback = false;
        while !self.check(&Token::RBrace) && !self.is_at_end() {
            self.charge_parse_step()?;
            if saw_fallback {
                return self.error_at_current(
                    "the `_` fallback arm must be last in a multi-branch `when`",
                );
            }
            let fallback = self.eat(&Token::Underscore);
            let guard = if fallback {
                None
            } else {
                Some(self.parse_expression()?)
            };
            self.expect(Token::FatArrow)?;
            let body = self.parse_expression()?;
            self.eat(&Token::Comma);
            self.eat(&Token::Semicolon);
            arms.push(MatchArm {
                pattern: Pattern::Wildcard,
                guard,
                body: Box::new(body),
            });
            saw_fallback = fallback;
        }
        if arms.is_empty() {
            return self.error_at_current(
                "a multi-branch `when` needs at least one arm and a final `_` fallback",
            );
        }
        if !saw_fallback {
            return self.error_at_current(
                "a multi-branch `when` requires a final `_ => ...` fallback; \
                 use `_ => {}` for an explicit no-op",
            );
        }
        self.expect(Token::RBrace)?;
        self.eat_body_terminator();
        Ok(Statement::Expression(Expr::Match(
            Box::new(Expr::Decimal(0)),
            arms,
        )))
    }

    /// when condition { body } or when { condition => body, ... }
    fn parse_guard_statement_when(&mut self) -> Result<Statement, SyntaxError> {
        self.pos += 1; // consume 'when'
        if self.when_block_starts_arm_table() {
            return self.parse_conditional_when_statement();
        }
        let cond = self.parse_expression()?;
        let body = self.parse_block()?;
        // 2026-11-09: the mechanism strategy clause belongs to `hold` —
        // a conditional mechanism is a static obligation, not a runtime
        // guard. (`thru` was the 2026-09-23 spelling; `through` replaced
        // it when the law head became `hold`.)
        if self.check_identifier("thru") {
            return self.error_at_current(
                "the strategy clause is spelled `through`: `hold <cond> { … } through <Type>;`",
            );
        }
        if self.check_identifier("through") {
            return self.error_at_current(
                "a conditional mechanism is a static obligation — use `hold <cond> { … } through <Type>;` \
                 (`when` is the runtime guard and takes no strategy clause)",
            );
        }
        // 2026-07-17: Same trailing semicolon fix as bracket guard.
        // 2026-12-09 (SPEC §5.3): the `;` is OPTIONAL — `when c { … }` is a
        // complete statement, so requiring the separator made the two body
        // spellings asymmetric (`foreach` accepted both, `when` did not).
        self.eat_body_terminator();
        Ok(Statement::Guarded(cond, body))
    }

    /// expect <bool-expression>;
    fn parse_expect_statement(&mut self) -> Result<Statement, SyntaxError> {
        self.pos += 1; // consume 'expect'
        let expr = self.parse_expression()?;
        self.expect(Token::Semicolon)?;
        Ok(Statement::Expect(expr))
    }

    /// 2026-12-09 (W6, plan 2026-12-09-hardware-closure-and-allocation.md):
    /// `wait <e>;` — a timing gate. Blocks execution until the condition is
    /// true. Desugars to a reactive node precondition `[e]`.
    fn parse_wait_statement(&mut self) -> Result<Statement, SyntaxError> {
        self.pos += 1; // consume 'wait'
        let expr = self.parse_expression()?;
        self.expect(Token::Semicolon)?;
        Ok(Statement::Wait(expr))
    }

    /// hold condition { body } through Type;
    ///
    /// 2026-11-09: the one statement-position law shape. The mechanism
    /// selection desugars into a marker statement the analysis reads; zero
    /// new Statement variants. `through` is a contextual identifier.
    fn parse_hold_statement(&mut self) -> Result<Statement, SyntaxError> {
        self.pos += 1; // consume 'hold'
        let cond = self.parse_expression()?;
        let mut body = self.parse_block()?;
        // The `hold` marker distinguishes a fact body from a `when` runtime
        // guard; it never reaches an analysis (each consumer strips it).
        body.push(Statement::MetadataAssignment(
            "hold".to_string(),
            crate::ast::PropertyValue::Bool(true),
        ));
        if self.check_identifier("thru") {
            return self.error_at_current(
                "the strategy clause is spelled `through`: `hold <cond> { … } through <Type>;`",
            );
        }
        if self.check_identifier("through") {
            self.pos += 1; // consume contextual 'through'
            let name = self.expect_identifier()?;
            body.push(Statement::MetadataAssignment(
                "through".to_string(),
                crate::ast::PropertyValue::Identifier(name),
            ));
        }
        // 2026-12-09 (SPEC §5.3): optional `;` after the `hold` body; the
        // `through <Type>` clause above belongs to the statement, so the
        // terminator is tested last.
        self.eat_body_terminator();
        Ok(Statement::Guarded(cond, body))
    }

    /// attr [<owner>] key: value;
    fn parse_attr_statement(&mut self) -> Result<Statement, SyntaxError> {
        self.expect(Token::Attr)?;
        let owner = self.parse_attr_owner()?;
        let (key, val) = self.parse_attr_binding(owner.as_deref())?;
        Ok(Statement::MetadataAssignment(key, val))
    }

    /// Parse a single metadata value (not wrapped in a HashMap loop).
    pub fn parse_metadata_value_standalone(&mut self) -> Result<PropertyValue, SyntaxError> {
        match self.peek() {
            Some(Token::Identifier(s)) => {
                let s = s.clone();
                self.pos += 1;
                // 2026-07-18: Property function call: ring_push(#Lh, #Rh).
                // Parse as List([Identifier("ring_push"), HashL, HashR]).
                if self.eat(&Token::LParen) {
                    let mut items = vec![PropertyValue::Identifier(s)];
                    if !self.check(&Token::RParen) {
                        loop {
                            items.push(self.parse_metadata_value_standalone()?);
                            if !self.eat(&Token::Comma) {
                                break;
                            }
                        }
                    }
                    self.expect(Token::RParen)?;
                    return Ok(PropertyValue::List(items));
                }
                Ok(PropertyValue::Identifier(s))
            }
            Some(Token::Integer(n)) => {
                let n = *n;
                self.pos += 1;
                Ok(PropertyValue::Int(n))
            }
            // 2026-09-11 (electrical proving): float metadata values —
            // `!> Tolerance: 3.3` (Electronics Briev pin ratings).
            Some(Token::Float(f)) => {
                let f = *f;
                self.pos += 1;
                Ok(PropertyValue::Float(f))
            }
            Some(Token::BoolTrue) => {
                self.pos += 1;
                Ok(PropertyValue::Bool(true))
            }
            Some(Token::BoolFalse) => {
                self.pos += 1;
                Ok(PropertyValue::Bool(false))
            }
            Some(Token::String(s)) => {
                let s = s.clone();
                self.pos += 1;
                Ok(PropertyValue::String(s))
            }
            Some(Token::LBracket) => {
                self.pos += 1;
                let mut items = Vec::new();
                if !self.check(&Token::RBracket) {
                    loop {
                        items.push(self.parse_metadata_value_standalone()?);
                        if !self.eat(&Token::Comma) {
                            break;
                        }
                    }
                }
                self.expect(Token::RBracket)?;
                Ok(PropertyValue::List(items))
            }
            // 2026-07-18: Hash-prefixed compiler words for strategy op bindings
            Some(Token::HashL) => {
                self.pos += 1;
                Ok(PropertyValue::HashL)
            }
            Some(Token::HashR) => {
                self.pos += 1;
                Ok(PropertyValue::HashR)
            }
            Some(Token::HashT) => {
                self.pos += 1;
                Ok(PropertyValue::HashT)
            }
            _ => self.error_at_current(
                "expected metadata value (identifier, int, bool, string, list, or #L/#R/#T)",
            ),
        }
    }

    /// Discard: `<- &queue;` — pop from collection, discard result.
    /// 2026-08-01 (Phase 3): leading arrow discard — `<- value;` (read
    /// discard) or `~<- value;` (destructive discard). The old `&` fake-pointer
    /// marker is removed: `<- &queue;` is now `<- queue;`.
    fn parse_arrow_discard_statement(&mut self) -> Result<Statement, SyntaxError> {
        let consume = if self.eat(&Token::TildeArrowLeft) {
            true
        } else {
            self.pos += 1; // consume '<-'
            false
        };
        let target = self.parse_expression()?;
        self.expect(Token::Semicolon)?;
        Ok(Statement::ArrowAssign {
            target: None,
            value: Box::new(target),
            consume,
        })
    }

    /// Fallback: parse as expression statement: expr;
    /// Also handles infix `<-` for push/pop: `&queue <- value` or `x <- &queue`.
    fn parse_expression_statement(&mut self) -> Result<Statement, SyntaxError> {
        let lhs = self.parse_expression()?;
        // 2026-08-01 (Phase 3): Arrow — `dest <- value` (copy into lhs),
        // `dest ~<- value` (destructive extract). The dispatch to
        // insert/read/extract is by the op binding on each side (done in
        // the typechecker/codegen); the parser records the ArrowAssign.
        if self.eat(&Token::ArrowLeft) {
            let rhs = self.parse_expression()?;
            self.expect(Token::Semicolon)?;
            return Ok(Statement::ArrowAssign {
                target: Some(Box::new(lhs)),
                value: Box::new(rhs),
                consume: false,
            });
        }
        if self.eat(&Token::TildeArrowLeft) {
            let rhs = self.parse_expression()?;
            self.expect(Token::Semicolon)?;
            return Ok(Statement::ArrowAssign {
                target: Some(Box::new(lhs)),
                value: Box::new(rhs),
                consume: true,
            });
        }
        // 2026-07-24: Compound assignment += and -=.
        // x += 1 → Statement::Assign(id("x"), BinaryOp(Add, id("x"), 1))
        let compound_kind = if self.eat(&Token::PlusEq) {
            Some(crate::ast::BinaryOpKind::Add)
        } else if self.eat(&Token::MinusEq) {
            Some(crate::ast::BinaryOpKind::Sub)
        } else if self.eat(&Token::StarEq) {
            Some(crate::ast::BinaryOpKind::Mul)
        } else if self.eat(&Token::SlashEq) {
            Some(crate::ast::BinaryOpKind::Div)
        } else {
            None
        };
        if let Some(op) = compound_kind {
            let rhs = self.parse_expression()?;
            self.expect(Token::Semicolon)?;
            let value = Expr::BinaryOp(op, Box::new(lhs.clone()), Box::new(rhs));
            return Ok(Statement::Assign(lhs, value));
        }
        // 2026-11-08 (chaining plan): `expr into name;` binds the chain value
        // as a REAL local (sugar for `let name = expr;`). The receiver is a
        // plain variable afterwards — no positional back-references.
        if self.check_identifier("into") {
            self.pos += 1; // consume contextual 'into'
            let name = self.expect_identifier()?;
            self.expect(Token::Semicolon)?;
            return Ok(Statement::Let {
                name,
                names: vec![],
                ty: None,
                expr: Some(lhs),
                modifiers: vec![],
            });
        }
        self.expect(Token::Semicolon)?;
        // 2026-07-17: Detect assignment at statement level. The expression
        // parser treats both `=` and `==` as BinaryOpKind::Eq (lowest
        // precedence through parse_assignment). At the statement level,
        // `identifier = expr;` must produce Statement::Assign so the backend
        // knows to emit a store for the computed value. A standalone
        // equality check as an expression statement never appears in real
        // programs — the result would be discarded.
        if let Expr::BinaryOp(crate::ast::BinaryOpKind::Eq, lhs, rhs) = &lhs {
            let target: crate::ast::Expr = (**lhs).clone();
            let value: crate::ast::Expr = (**rhs).clone();
            return Ok(Statement::Assign(target, value));
        }
        Ok(Statement::Expression(lhs))
    }

    /// $defn name(params) -> Type { body } — compile-time-only definition.
    /// 2026-07-23: Only valid inside $(Stage) blocks.
    fn parse_inline_defn(&mut self) -> Result<Statement, SyntaxError> {
        self.pos += 1;
        let defn = self.parse_definition()?;
        Ok(Statement::InlineDefn(defn))
    }

    /// match expr { pattern => body; pattern => body; };
    /// 2026-07-24: Compile-time pattern matching for $defn bodies.
    /// 2026-08-22 (spec-conformance plan Phase 4a): unified onto the rich
    /// expression-match pattern grammar — literals, strings, wildcards,
    /// typed bindings, tuples, ranges, enum variants, `|` alternatives.
    fn parse_match_statement(&mut self) -> Result<Statement, SyntaxError> {
        self.pos += 1; // consume 'match'
        let expr = Box::new(self.parse_expression()?);
        self.expect(Token::LBrace)?;

        let mut arms = Vec::new();
        while !self.check(&Token::RBrace) {
            // | -separated alternatives: 0x30 | 0x31 => body; — first wins.
            let mut patterns: Vec<crate::ast::Pattern> = Vec::new();
            loop {
                patterns.push(self.parse_pattern()?);
                if !self.eat(&Token::Pipe) {
                    break;
                }
            }

            self.expect(crate::lexer::Token::FatArrow)?;
            let body = self.parse_block()?;
            self.expect(Token::Semicolon)?;
            arms.push(crate::ast::StmtMatchArm { patterns, body });
        }
        self.pos += 1; // consume '}'
        self.expect(Token::Semicolon)?;
        Ok(Statement::Match { expr, arms })
    }
}

/// 2026-09-27 (E2 table feed): rewrite a named array binder (`i` in
/// `[i:5]`) used as a bracket index — `w[i][j]` → `w[0][1]` for element
/// `(0, 1)`. Walks the component literal's fields (the only position an
/// index can feed a table); only bare binder identifiers in index position
/// are rewritten, every other expr keeps its authored form (table lookup
/// and its errors are analysis's job — the parser never learns table names).
fn substitute_index_binders(expr: &Expr, binders: &[(String, i64)]) -> Expr {
    match expr {
        Expr::StructLiteral {
            type_name,
            fields,
            specs,
        } => Expr::StructLiteral {
            type_name: type_name.clone(),
            fields: fields
                .iter()
                .map(|(n, e)| (n.clone(), substitute_index_binders(e, binders)))
                .collect(),
            // spec payloads are quantities, never index chains; left as authored.
            specs: specs.clone(),
        },
        Expr::Index(base, idx) => Expr::Index(
            Box::new(substitute_index_binders(base, binders)),
            Box::new(substitute_binder_ref(idx, binders)),
        ),
        _ => expr.clone(),
    }
}

/// One bracket index: a bare named binder becomes its element's literal
/// index; any other expr is kept as authored.
fn substitute_binder_ref(idx: &Expr, binders: &[(String, i64)]) -> Expr {
    if let Expr::Identifier(b) = idx {
        if let Some((_, v)) = binders.iter().find(|(n, _)| n == b) {
            return Expr::Decimal(*v);
        }
    }
    idx.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::tokenize;

    #[test]
    fn when_condition_table_lowers_to_guarded_match() {
        let src = "defn choose(x: Int) -> Int { \
            when { x < 0 => 0 - 1, x == 0 => 0, _ => 1 }; term 0; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let program = p.parse_program().unwrap();
        let crate::ast::TopLevel::Definition(defn) = &program[0] else {
            panic!("expected definition");
        };
        let crate::ast::Statement::Expression(crate::ast::Expr::Match(scrutinee, arms)) =
            &defn.body[0]
        else {
            panic!("when table must lower to an expression match");
        };
        assert!(matches!(**scrutinee, crate::ast::Expr::Decimal(0)));
        assert_eq!(arms.len(), 3);
        assert_eq!(arms[0].pattern, crate::ast::Pattern::Wildcard);
        assert!(arms[0].guard.is_some());
        assert_eq!(arms[1].pattern, crate::ast::Pattern::Wildcard);
        assert!(arms[1].guard.is_some());
        assert_eq!(arms[2].pattern, crate::ast::Pattern::Wildcard);
        assert!(
            arms[2].guard.is_none(),
            "final `_` is the unguarded fallback"
        );
    }

    #[test]
    fn when_condition_table_separators_match_commas_and_semicolons() {
        let comma = "defn f(a: Bool, b: Bool) -> Int { when { a => 1, b => 2, _ => 3 }; term 0; };";
        let semi = "defn f(a: Bool, b: Bool) -> Int { when { a => 1; b => 2; _ => 3; }; term 0; };";
        let parse = |src: &str| {
            let tokens = tokenize(src).unwrap();
            Parser::new(tokens, src).parse_program().unwrap()
        };
        assert_eq!(format!("{:?}", parse(comma)), format!("{:?}", parse(semi)));
    }

    #[test]
    fn when_block_condition_form_is_not_reinterpreted_as_a_table() {
        let src = "defn f() -> Int { when { true } { term 1; }; term 0; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let program = p.parse_program().unwrap();
        let crate::ast::TopLevel::Definition(defn) = &program[0] else {
            panic!("expected definition");
        };
        assert!(
            matches!(defn.body[0], crate::ast::Statement::Guarded(_, _)),
            "existing block-expression condition must stay a Guarded statement"
        );
    }

    #[test]
    fn when_condition_table_requires_explicit_final_fallback() {
        for src in [
            "defn f(x: Int) -> Int { when { x > 0 => 1 }; term 0; };",
            "defn f(x: Int) -> Int { when { x > 0 => 1, _ => 0, x < 0 => 2 }; term 0; };",
            "defn f() -> Int { when {}; term 0; };",
        ] {
            let tokens = tokenize(src).unwrap();
            let mut p = Parser::new(tokens, src);
            let err = p.parse_program().unwrap_err();
            let msg = format!("{err}");
            assert!(
                msg.contains("multi-branch `when`"),
                "expected when-table diagnostic for `{src}`, got: {msg}"
            );
        }
    }

    // 2026-11-08 (chaining plan): `expr into name;` is a real local binding,
    // not a positional chain capture.
    #[test]
    fn into_binds_chain_result_to_local() {
        let src = "node n [true][done] { m.f(1) into r; done = r > 0; term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_program().unwrap().into_iter().next().unwrap();
        let crate::ast::TopLevel::Transaction(t) = item else {
            panic!("expected Transaction")
        };
        match &t.body[0] {
            crate::ast::Statement::Let { name, ty, expr, .. } => {
                assert_eq!(name, "r");
                assert!(ty.is_none(), "into infers the type");
                assert!(
                    matches!(expr, Some(crate::ast::Expr::MethodCall(..))),
                    "the chain value is the initializer: {:?}",
                    expr
                );
            }
            other => panic!("into must lower to a Let binding, got {other:?}"),
        }
        // `>>` remains a shift: `a >> b;` is a discarded shift expression.
        let src = "defn f(a: Int, b: Int) -> Int { a >> b; term a; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        assert!(p.parse_program().is_ok());
    }

    // 2026-08-04 (remove-vestigial-return): Briev has no `return` statement —
    // using it must fail with a helpful error pointing at `term`, not parse to
    // a Statement::Return whose semantics disagreed across engines.
    #[test]
    fn return_statement_errors_with_helpful_message() {
        for src in [
            "defn f(x: Int) -> Int { return x; };",
            "return;",
            "node n [a==0][a==1] { a = 1; return; };",
        ] {
            let tokens = tokenize(src).unwrap();
            let mut p = Parser::new(tokens, src);
            let err = p.parse_program().unwrap_err();
            assert!(
                err.to_string().contains("has no `return`"),
                "expected the helpful 'has no `return`' message, got: {err}"
            );
            assert!(
                err.to_string().contains("`term <value>`"),
                "message must suggest `term <value>`, got: {err}"
            );
        }
    }

    #[test]
    fn term_statements_still_parse() {
        let src = "defn f(x: Int) -> Int { term x; };\nnode n [a==0][a==1] { a = 1; term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let program = p.parse_program().unwrap();
        assert_eq!(program.len(), 2, "both defn and node must parse");
    }

    // 2026-10-16 (stability S2): a reserved word used as a name gets the
    // what/why/fix message naming the word's meaning — and exactly ONE
    // error, not a brace-cascade.
    #[test]
    fn reserved_word_as_node_name_single_precise_error() {
        let src = "let phase: Int = 0;\n\nasync node halt [phase == 1][true] {\n    endprogram;\n};\n\nasync node mid [phase == 0][phase == 1] {\n    phase = 1;\n    term;\n};\n";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_program().unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("'halt' is a reserved keyword"),
            "names the word: {msg}"
        );
        assert!(
            msg.contains("bare-metal stop"),
            "carries the meaning: {msg}"
        );
        assert!(msg.contains("rename"), "carries the fix: {msg}");
        // The recovery-consumes-boundary fix: no bogus cascade errors after
        // the real one (they used to read "expected identifier, found '}'"
        // at the following nodes' closing braces).
        assert!(
            !msg.contains("found '}'"),
            "no brace-cascade after recovery: {msg}"
        );
        assert_eq!(msg.matches("parse error").count(), 1, "single error: {msg}");
    }

    // A genuinely wrong token keeps the generic message (the reserved-word
    // table must never swallow unrelated syntax errors).
    #[test]
    fn genuine_syntax_error_keeps_generic_message() {
        let src = "node [beginprogram][true] { };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_program().unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("expected identifier"),
            "generic message kept: {msg}"
        );
        assert!(
            !msg.contains("reserved keyword"),
            "no reserved-word claim: {msg}"
        );
    }

    // 2026-08-22 (spec-conformance plan Phase 1b): SPEC §11.1 — no `if`/`else`.
    // The parser previously accepted full if/else trees; every form must now
    // fail with the message naming `match` / `when` as the replacements.
    #[test]
    fn if_else_statements_are_rejected_with_guidance() {
        for src in [
            "defn f(x: Int) -> Int { if x > 0 { term 1; }; term 0; };",
            "defn g(x: Int) -> Int { if x > 0 { term 1; } else { term 0; }; };",
            "defn h(x: Int) -> Int { if x > 0 { term 1; } else if x < 0 { term 2; } else { term 3; }; };",
        ] {
            let tokens = tokenize(src).unwrap();
            let mut p = Parser::new(tokens, src);
            let err = p.parse_program().unwrap_err();
            assert!(
                err.to_string().contains("`if`/`else` do not exist"),
                "expected the no-if/else message, got: {err}"
            );
            assert!(
                err.to_string().contains("match") && err.to_string().contains("when"),
                "message must name both replacements, got: {err}"
            );
        }
    }

    // 2026-08-22 (spec-conformance plan Phase 2): SPEC §4.1 — misspelled
    // keywords get a suggested correction; reserved words are not usable
    // as names.
    #[test]
    fn misspelled_keyword_gets_suggestion() {
        let src = "nod ready [x < 3][x == 3] { x = x + 1; term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_program().unwrap_err();
        assert!(
            err.to_string().contains("did you mean `node`?"),
            "expected a node suggestion, got: {err}"
        );
    }

    #[test]
    fn reserved_words_are_rejected_as_names_with_one_consistent_diagnostic() {
        for (src, word) in [
            ("let sed: Int = 1;", "sed"),
            ("defn f(pvt: Int) -> Int { term pvt; };", "pvt"),
            ("let out: Int = 2;", "out"),
        ] {
            let tokens = tokenize(src).unwrap();
            let mut p = Parser::new(tokens, src);
            let err = p.parse_program().unwrap_err();
            let msg = err.to_string();
            assert!(
                msg.contains(&format!("'{word}' is a reserved keyword")),
                "expected consistent reserved-keyword diagnostic for {word}, got: {msg}"
            );
            assert!(
                msg.contains("cannot be used as an identifier"),
                "diagnostic must state the name rule: {msg}"
            );
            assert!(
                msg.contains("fix: rename the identifier"),
                "diagnostic must carry the same fix: {msg}"
            );
        }
    }

    #[test]
    fn spec_and_reg_are_usable_as_names_where_unambiguous() {
        let src = r#"
struct DecodedArg { spec: Int; reg: Int; };
defn specMatches(spec: Int) -> Bool { term spec == 1; };
defn read(d: DecodedArg) -> Int {
    let reg: Int = d.reg;
    term d.spec + reg;
};
type W: Int { spec Bits: 32; };
type Holder { spec: Int; reg: Int; };
obj Boxed { spec: Int; reg: Int; };
"#;
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let program = p
            .parse_program()
            .unwrap_or_else(|e| panic!("parse failed: {e}"));

        let struct_def = program
            .iter()
            .find_map(|item| match item {
                crate::ast::TopLevel::StaticStruct(s) if s.name == "DecodedArg" => Some(s),
                _ => None,
            })
            .expect("DecodedArg struct");
        assert_eq!(
            struct_def
                .fields
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            ["spec", "reg"]
        );

        let defn = program
            .iter()
            .find_map(|item| match item {
                crate::ast::TopLevel::Definition(d) if d.name == "specMatches" => Some(d),
                _ => None,
            })
            .expect("specMatches defn");
        assert_eq!(defn.parameters[0].0, "spec");

        let read = program
            .iter()
            .find_map(|item| match item {
                crate::ast::TopLevel::Definition(d) if d.name == "read" => Some(d),
                _ => None,
            })
            .expect("read defn");
        let crate::ast::Statement::Let { name, .. } = &read.body[0] else {
            panic!("expected local let");
        };
        assert_eq!(name, "reg", "reg must be usable as a local name");

        let width = program
            .iter()
            .find_map(|item| match item {
                crate::ast::TopLevel::TypeDef(t) if t.name == "W" => Some(t),
                _ => None,
            })
            .expect("W type");
        assert!(
            width.body.metadata.contains_key("bits"),
            "a following `spec Bits: 32;` clause must still parse as metadata"
        );
        let holder = program
            .iter()
            .find_map(|item| match item {
                crate::ast::TopLevel::TypeDef(t) if t.name == "Holder" => Some(t),
                _ => None,
            })
            .expect("Holder type");
        assert_eq!(
            holder
                .body
                .slots
                .iter()
                .map(|slot| slot.name.as_str())
                .collect::<Vec<_>>(),
            ["spec", "reg"]
        );
        let boxed = program
            .iter()
            .find_map(|item| match item {
                crate::ast::TopLevel::TypeDef(t) if t.name == "Boxed" => Some(t),
                _ => None,
            })
            .expect("Boxed obj");
        assert_eq!(
            boxed
                .body
                .slots
                .iter()
                .map(|slot| slot.name.as_str())
                .collect::<Vec<_>>(),
            ["spec", "reg"]
        );
    }

    #[test]
    fn reg_is_the_first_field_in_a_struct_literal() {
        // 2026-12-19 (#316): contextual `reg` must not prevent the struct
        // literal lookahead from recognizing the following `{`.
        let src = r#"
struct DecodedArg { reg: Int; };
defn one() -> DecodedArg { term DecodedArg { reg: 1 }; };
defn two() -> DecodedArg { term DecodedArg { reg: 2, spec: 3 }; };
"#;
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let program = p.parse_program().expect("reg-first struct literals parse");
        assert_eq!(program.len(), 3);
    }

    #[test]
    fn spec_name_in_component_literal_and_reg_modifier_still_disambiguate() {
        let src = r#"
struct Buf { spec: Int; reg: Int; };
defn make() -> Buf { term Buf { spec: 1, reg: 2 }; };
defn shorthand(b: Buf) -> Int { let x: Buf = Buf { spec, reg }; term x.spec; };
defn reg_pin(n: Int) -> Int { reg let values: Int[4] = [n, n, n, n]; term values[0]; };
"#;
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        assert!(
            p.parse_program().is_ok(),
            "spec fields and reg modifier must coexist"
        );
    }

    // One-sided `when` (the sanctioned conditional) still parses.
    // 2026-08-22 (spec-conformance plan Phase 4a): statement match carries
    // the unified rich pattern grammar — | alternatives, tuples, bools.
    #[test]
    fn statement_match_parses_rich_patterns() {
        // 2026-08-23 (F1 unified dispatch): match is always parsed via
        // parse_match_expr (expression form). Arms are comma-separated
        // expressions; block bodies use { ... } with tail expressions.
        let src = "$defn pick(v: Int) -> Int { match v { 1 | 2 => 10, _ => 0 } };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        assert!(p.parse_program().is_ok(), "int-or patterns must parse");

        let src2 =
            "defn pick(flag: Bool, other: Bool) -> Int { match flag { true => 1, _ => 0 } };";
        let tokens2 = tokenize(src2).unwrap();
        let mut p2 = Parser::new(tokens2, src2);
        let prog = p2.parse_program().unwrap();
        assert!(
            matches!(prog.first(), Some(crate::ast::TopLevel::Definition(_))),
            "bool-pattern match parses inside a defn"
        );
    }

    #[test]
    fn when_statement_still_parses() {
        let src = "defn f(ready: Bool) -> Int { when ready { term 1; }; term 0; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        assert!(p.parse_program().is_ok(), "`when` remains valid");
    }

    #[test]
    fn endprogram_statements_parse() {
        // 2026-08-06 (endprogram plan): `endprogram;` and `endprogram <expr>;`
        // are process-boundary statements (SPEC §11.5) — a single keyword.
        let src = "node n [a==0][a==1] { endprogram 5; };\nnode m [a==0][a==1] { endprogram; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let program = p.parse_program().unwrap();
        assert_eq!(program.len(), 2);
        let mut saw_value = false;
        let mut saw_bare = false;
        for item in &program {
            if let crate::ast::TopLevel::Transaction(t) = item {
                for s in &t.body {
                    if let Statement::EndProgram(v) = s {
                        if v.is_some() {
                            saw_value = true;
                        } else {
                            saw_bare = true;
                        }
                    }
                }
            }
        }
        assert!(saw_value, "endprogram 5; must parse as EndProgram(Some)");
        assert!(saw_bare, "endprogram; must parse as EndProgram(None)");
    }

    // ── 2026-08-09 (Phase 10): defer/mutex statements ─────────────────

    #[test]
    fn seq_foreach_parses_with_the_annotation() {
        // 2026-11-08 (seq-loop decision): `seq foreach` is a statement-level
        // modifier; the annotation is carried on the Foreach node.
        let src = "defn f(a: Int[4]) -> Int {
            let acc: Int = 0;
            seq foreach k in 0..4 { acc = acc + a[k]; };
            term acc;
        };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let program = p.parse_program().unwrap();
        let crate::ast::TopLevel::Definition(d) = &program[0] else {
            panic!("expected defn");
        };
        let mut saw = false;
        for stmt in &d.body {
            if let crate::ast::Statement::Foreach { modifiers, .. } = stmt {
                saw = true;
                assert!(modifiers.iter().any(|m| m.name == "seq"));
                // Formatter fidelity: the modifier must survive printing.
                assert!(
                    format!("{}", stmt).contains("seq foreach"),
                    "display must print the statement modifier: {}",
                    stmt
                );
            }
        }
        assert!(saw, "seq foreach must parse into a Foreach with modifiers");
    }

    #[test]
    fn numeric_foreach_modifiers_parse_and_contradict() {
        // 2026-11-08: `approx`/`exact` are per-fold numeric declarations.
        let ok = "defn f(a: Float[4]) -> Float {
            let acc: Float = 0.0;
            approx foreach k in 0..4 { acc = acc + a[k]; };
            term acc;
        };";
        let tokens = tokenize(ok).unwrap();
        let mut p = Parser::new(tokens, ok);
        let program = p.parse_program().unwrap();
        let crate::ast::TopLevel::Definition(d) = &program[0] else {
            panic!()
        };
        assert!(d.body.iter().any(|s| matches!(
            s,
            crate::ast::Statement::Foreach { modifiers, .. }
                if modifiers.iter().any(|m| m.name == "approx")
        )));

        // `seq approx foreach` composes (order pinned, numeric license noted).
        let composed = "defn f(a: Float[4]) -> Float {
            let acc: Float = 0.0;
            seq approx foreach k in 0..4 { acc = acc + a[k]; };
            term acc;
        };";
        let tokens = tokenize(composed).unwrap();
        let mut p = Parser::new(tokens, composed);
        assert!(p.parse_program().is_ok());

        // `approx exact foreach` is the same contradiction as the node pair.
        let bad = "defn f(a: Float[4]) -> Float {
            let acc: Float = 0.0;
            approx exact foreach k in 0..4 { acc = acc + a[k]; };
            term acc;
        };";
        let tokens = tokenize(bad).unwrap();
        let mut p = Parser::new(tokens, bad);
        assert!(p.parse_program().is_err(), "approx+exact must be rejected");
    }

    #[test]
    fn parallel_foreach_parses_as_standalone_iteration() {
        let src = "defn f() -> Int {
            let acc: Int = 0;
            parallel k in 0..4 { acc = acc + k; };
            term acc;
        };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let program = p.parse_program().unwrap();
        let crate::ast::TopLevel::Definition(d) = &program[0] else {
            panic!("expected defn");
        };
        let stmt = d
            .body
            .iter()
            .find(|s| matches!(s, Statement::Foreach { .. }))
            .unwrap();
        let crate::ast::Statement::Foreach { modifiers, .. } = stmt else {
            unreachable!();
        };
        assert!(modifiers.iter().any(|m| m.name == "parallel"));
        // `parallel` is a standalone keyword, not `parallel foreach`.
        let rendered = format!("{stmt}");
        assert!(
            rendered.contains("parallel(k in 0..4)"),
            "display: {rendered}"
        );
        assert!(
            !rendered.contains("parallel foreach"),
            "display: {rendered}"
        );
    }

    #[test]
    fn parallel_cannot_be_combined_with_foreach_modifiers() {
        for prefix in ["seq", "exact", "approx"] {
            let src = format!(
                "defn f() -> Int {{ let acc: Int = 0; {prefix} parallel k in 0..4 {{ acc = acc + k; }}; term acc; }};"
            );
            let tokens = tokenize(&src).unwrap();
            let mut p = Parser::new(tokens, &src);
            assert!(
                p.parse_program().is_err(),
                "`{prefix} parallel` must be rejected: parallel is standalone"
            );
        }
    }

    #[test]
    fn defer_mutex_parse() {
        let src = "defn f(x: Int) -> Int {
            defer { term 1; };
            mutex { let y: Int = x; };
            term x;
        };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let program = p.parse_program().unwrap();
        let body = match &program[0] {
            crate::ast::TopLevel::Definition(d) => &d.body,
            _ => panic!("expected defn"),
        };
        let mut saw_defer = false;
        let mut saw_mutex = false;
        for s in body {
            match s {
                Statement::Defer(b) => {
                    saw_defer = true;
                    assert_eq!(b.len(), 1);
                }
                Statement::Mutex(b) => {
                    saw_mutex = true;
                    assert_eq!(b.len(), 1);
                }
                _ => {}
            }
        }
        assert!(saw_defer, "defer block must parse");
        assert!(saw_mutex, "mutex block must parse");
    }

    #[test]
    fn test_halt_statement_parses_and_round_trips() {
        // 2026-09-06 (halt slice): `halt;` parses to Statement::Halt and
        // round-trips through the canonical printer (trap's sibling).
        let tokens = crate::lexer::tokenize("defn f() -> Int { halt; term 1; };").unwrap();
        let mut p = crate::parser::Parser::new(tokens, "");
        let items = p.parse_program().unwrap();
        let crate::ast::TopLevel::Definition(d) = &items[0] else {
            panic!("expected Definition")
        };
        assert!(
            matches!(d.body[0], crate::ast::Statement::Halt),
            "halt; must parse to Statement::Halt"
        );
        let printed = crate::ast::format_item(&items[0]);
        assert!(
            printed.contains("halt;"),
            "canonical form must round-trip, got: {printed}"
        );
    }

    // ── 2026-09-23 (E1): bounded instance arrays ────────────────────────

    /// Parse `src` and collect the top-level `Statement::Let` names in order.
    fn let_names(src: &str) -> Vec<String> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let items = p.parse_program().unwrap();
        items
            .iter()
            .filter_map(|i| match i {
                crate::ast::TopLevel::Statement(s) => match s.as_ref() {
                    Statement::Let { name, .. } => Some(name.clone()),
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    #[test]
    fn instance_array_expands_row_major() {
        let src = r#"let r[3]: Resistor = Resistor { value: "10k" };"#;
        assert_eq!(let_names(src), ["r[0]", "r[1]", "r[2]"]);
    }

    #[test]
    fn instance_array_multi_dim_with_index_binder() {
        let src = r#"let m[i:2][j:3]: Mesh = Mesh { value: "x" };"#;
        assert_eq!(
            let_names(src),
            [
                "m[0][0]", "m[0][1]", "m[0][2]", "m[1][0]", "m[1][1]", "m[1][2]"
            ]
        );
    }

    #[test]
    fn instance_array_single_element_keeps_bare_name() {
        let src = r#"let x[1]: T = T { value: "y" };"#;
        assert_eq!(let_names(src), ["x"]);
    }

    // ── 2026-09-27 (E2): binder substitution into table indexes ─────────

    /// Parse and return (let name, `value` field expr) pairs in declaration
    /// order — asserts per-element binder substitution.
    fn let_value_exprs(src: &str) -> Vec<(String, String)> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let items = p.parse_program().unwrap();
        items
            .iter()
            .filter_map(|i| match i {
                crate::ast::TopLevel::Statement(s) => match s.as_ref() {
                    Statement::Let {
                        name,
                        expr: Some(Expr::StructLiteral { fields, .. }),
                        ..
                    } => {
                        let v = fields
                            .iter()
                            .find(|(f, _)| f == "value")
                            .map(|(_, e)| format!("{}", e));
                        Some((name.clone(), v.unwrap_or_default()))
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect()
    }

    #[test]
    fn instance_array_binder_substitutes_into_table_index() {
        // `value: w[i]` becomes the element's cell index — E2's table feed.
        let src = r#"let r[i:4]: Resistor = Resistor { value: w[i] };"#;
        assert_eq!(
            let_value_exprs(src),
            [
                ("r[0]".to_string(), "w[0]".to_string()),
                ("r[1]".to_string(), "w[1]".to_string()),
                ("r[2]".to_string(), "w[2]".to_string()),
                ("r[3]".to_string(), "w[3]".to_string()),
            ]
        );
    }

    #[test]
    fn instance_array_two_dim_binders_substitute_row_major() {
        let src = r#"let m[i:2][j:2]: Resistor = Resistor { value: w[i][j] };"#;
        assert_eq!(
            let_value_exprs(src),
            [
                ("m[0][0]".to_string(), "w[0][0]".to_string()),
                ("m[0][1]".to_string(), "w[0][1]".to_string()),
                ("m[1][0]".to_string(), "w[1][0]".to_string()),
                ("m[1][1]".to_string(), "w[1][1]".to_string()),
            ]
        );
    }

    #[test]
    fn instance_array_literal_fields_are_untouched_by_substitution() {
        // A quoted field is not an index expr — every element keeps it as
        // authored (the E1 shape).
        let src = r#"let r[i:2]: Resistor = Resistor { value: "10k" };"#;
        assert_eq!(
            let_value_exprs(src),
            [
                ("r[0]".to_string(), "\"10k\"".to_string()),
                ("r[1]".to_string(), "\"10k\"".to_string()),
            ]
        );
    }

    #[test]
    fn instance_array_zero_dim_is_an_error() {
        let src = r#"let r[0]: T = T { value: "y" };"#;
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_program().unwrap_err();
        let msg = format!("{:?}", err);
        assert!(msg.contains("at least 1 element"), "{}", msg);
    }

    #[test]
    fn instance_array_requires_a_component_literal() {
        for src in [
            r#"let r[2]: Int = 5;"#,
            r#"let r[2]: Int;"#,
            r#"let r[2] = [1, 2];"#,
        ] {
            let tokens = crate::lexer::tokenize(src).unwrap();
            let mut p = Parser::new(tokens, src);
            let err = p.parse_program().unwrap_err();
            let msg = format!("{:?}", err);
            assert!(msg.contains("component literal"), "for `{}`: {}", src, msg);
        }
    }

    #[test]
    fn plain_and_tuple_lets_bypass_the_array_lookahead() {
        assert_eq!(let_names("let x: Int = 1;"), ["x"]);
        let tokens = crate::lexer::tokenize("let (a, b) = pair;").unwrap();
        let mut p = Parser::new(tokens, "let (a, b) = pair;");
        assert!(
            p.parse_program().is_ok(),
            "tuple let must not take the array path"
        );
    }
}
