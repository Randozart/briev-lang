// ── Expression Parser ──────────────────────────────────────────────────
// 2026-07-12: Phase 1.1 — Parse all expression forms.
// Flat code: each function is max 2 levels, nested logic extracted to helpers.
// No IntrinsicCall — Sqrt#(x) is Call("Sqrt#", [x]).
// @ prefix forces any token to Quoted(bytes).

use super::helpers::Parser;
use super::quantity::is_quantity_suffix;
use crate::ast::{BinaryOpKind, Expr, ReflectKind, SpawnStorage, Type, UnaryOpKind};
use crate::errors::{Span, SyntaxError};
use crate::lexer::Token;

/// One message for every retired reflection spelling. The fix has to be inside
/// the diagnostic, because `^^` and the pre-wave-9 dotted forms have no
/// compatibility alias (the `#Float` → `Float` precedent, 2026-09-11).
/// 2026-11-23 (wave-10): `^` is a dead key on German, Nordic and French layouts,
/// so the accessor moved to `::`.
fn retired_reflection_spelling_error(span: Span) -> SyntaxError {
    SyntaxError::InvalidStatement {
        reason: "the frame accessor is spelled `::`: write `x::Length`, `x::Bytes`. \
                 `^^` was retired in wave-10 (`^` is a dead key on many keyboard \
                 layouts) and a single caret after a value is bitwise XOR (`a ^ b`)."
            .to_string(),
        span,
    }
}

/// True when the suffix identifier is a physics unit that should produce
/// `Expr::UnitLiteral` instead of `Expr::TaggedLiteral`. One shared suffix
/// table serves specs and expressions (2026-09-24 component laws).
fn is_unit_suffix(s: &str) -> bool {
    is_quantity_suffix(s)
}

/// Map a token to its unit-suffix spelling when the token is a legal
/// quantity-suffix candidate. A plain identifier is its own spelling; the
/// duration KEYWORD `ms` (Token::Ms) is the one unit that lexes as a keyword
/// rather than a contextual identifier (the others — s, ns, min, mm, cm, m —
/// are contextualized to Identifier by the lexer). 2026-10-05 (Phase 0.6b):
/// without the Ms arm, `10ms` failed to parse because peek_suffix only
/// accepted identifiers.
fn unit_suffix_token(tok: &Token) -> Option<String> {
    match tok {
        Token::Identifier(s) => Some(s.clone()),
        Token::Ms => Some("ms".to_string()),
        _ => None,
    }
}

impl<'a> Parser<'a> {
    /// Entry point: parse an expression at any precedence level.
    pub fn parse_expression(&mut self) -> Result<Expr, SyntaxError> {
        self.enter_parse_depth()?;
        let result = self.parse_expression_inner();
        self.depth -= 1;
        result
    }

    fn parse_expression_inner(&mut self) -> Result<Expr, SyntaxError> {
        self.charge_parse_step()?;
        self.parse_assignment()
    }

    /// Assignment: a = b  (lowest precedence)
    fn parse_assignment(&mut self) -> Result<Expr, SyntaxError> {
        let mut expr = self.parse_or()?;
        if self.eat(&Token::Eq) {
            let value = self.parse_assignment()?;
            expr = Expr::BinaryOp(BinaryOpKind::Eq, Box::new(expr), Box::new(value));
        } else if self.eat(&Token::TildeEq) {
            // 2026-08-01 (Phase 3): `a ~= b` — assign, then consume b.
            let value = self.parse_assignment()?;
            expr = Expr::BinaryOp(
                BinaryOpKind::Eq,
                Box::new(expr),
                Box::new(Expr::Consume(Box::new(value))),
            );
        }
        Ok(expr)
    }

    /// Logical OR: a || b
    fn parse_or(&mut self) -> Result<Expr, SyntaxError> {
        let mut expr = self.parse_and()?;
        while self.eat(&Token::OrOr) {
            let rhs = self.parse_and()?;
            expr = Expr::BinaryOp(BinaryOpKind::Or, Box::new(expr), Box::new(rhs));
        }
        Ok(expr)
    }

    /// Logical AND: a && b
    fn parse_and(&mut self) -> Result<Expr, SyntaxError> {
        let mut expr = self.parse_equality()?;
        while self.eat(&Token::AndAnd) {
            let rhs = self.parse_equality()?;
            expr = Expr::BinaryOp(BinaryOpKind::And, Box::new(expr), Box::new(rhs));
        }
        Ok(expr)
    }

    /// Equality: a == b, a != b
    fn parse_equality(&mut self) -> Result<Expr, SyntaxError> {
        let mut expr = self.parse_comparison()?;
        loop {
            if self.eat(&Token::EqEq) {
                let rhs = self.parse_comparison()?;
                expr = Expr::BinaryOp(BinaryOpKind::Eq, Box::new(expr), Box::new(rhs));
            } else if self.eat(&Token::Ne) {
                let rhs = self.parse_comparison()?;
                expr = Expr::BinaryOp(BinaryOpKind::Neq, Box::new(expr), Box::new(rhs));
            } else {
                break;
            }
        }
        Ok(expr)
    }

    /// Comparison: a < b, a > b, a <= b, a >= b
    fn parse_comparison(&mut self) -> Result<Expr, SyntaxError> {
        let mut expr = self.parse_bitor()?;
        loop {
            if self.eat(&Token::Lt) {
                let rhs = self.parse_bitor()?;
                expr = Expr::BinaryOp(BinaryOpKind::Lt, Box::new(expr), Box::new(rhs));
            } else if self.eat(&Token::Gt) {
                let rhs = self.parse_bitor()?;
                expr = Expr::BinaryOp(BinaryOpKind::Gt, Box::new(expr), Box::new(rhs));
            } else if self.eat(&Token::Le) {
                let rhs = self.parse_bitor()?;
                expr = Expr::BinaryOp(BinaryOpKind::Le, Box::new(expr), Box::new(rhs));
            } else if self.eat(&Token::Ge) {
                let rhs = self.parse_bitor()?;
                expr = Expr::BinaryOp(BinaryOpKind::Ge, Box::new(expr), Box::new(rhs));
            } else {
                break;
            }
        }
        Ok(expr)
    }

    /// 2026-07-18: Bitwise OR: a | b
    fn parse_bitor(&mut self) -> Result<Expr, SyntaxError> {
        let mut expr = self.parse_bitxor()?;
        while self.eat(&Token::Pipe) {
            let rhs = self.parse_bitxor()?;
            expr = Expr::BinaryOp(BinaryOpKind::BitOr, Box::new(expr), Box::new(rhs));
        }
        Ok(expr)
    }

    /// 2026-07-18: Bitwise XOR: a ^ b
    fn parse_bitxor(&mut self) -> Result<Expr, SyntaxError> {
        let mut expr = self.parse_bitand()?;
        while self.eat(&Token::BitXor) {
            let rhs = self.parse_bitand()?;
            expr = Expr::BinaryOp(BinaryOpKind::BitXor, Box::new(expr), Box::new(rhs));
        }
        Ok(expr)
    }

    /// 2026-07-18: Bitwise AND: a & b
    /// Note: `&` is also used as unary address-of in parse_unary.
    /// In binary position (between expressions) it's bitwise AND,
    /// in prefix position it's address-of. No ambiguity because
    /// binary `&` only matches after a left-hand expression.
    fn parse_bitand(&mut self) -> Result<Expr, SyntaxError> {
        let mut expr = self.parse_shift()?;
        while self.eat(&Token::Ampersand) {
            let rhs = self.parse_shift()?;
            expr = Expr::BinaryOp(BinaryOpKind::BitAnd, Box::new(expr), Box::new(rhs));
        }
        Ok(expr)
    }

    /// 2026-07-18: Shift: a << b, a >> b
    fn parse_shift(&mut self) -> Result<Expr, SyntaxError> {
        let mut expr = self.parse_term()?;
        while self.eat(&Token::Shl) {
            let rhs = self.parse_term()?;
            expr = Expr::BinaryOp(BinaryOpKind::Shl, Box::new(expr), Box::new(rhs));
        }
        while self.eat(&Token::Shr) {
            let rhs = self.parse_term()?;
            expr = Expr::BinaryOp(BinaryOpKind::Shr, Box::new(expr), Box::new(rhs));
        }
        Ok(expr)
    }

    /// Term: a + b, a - b
    fn parse_term(&mut self) -> Result<Expr, SyntaxError> {
        let mut expr = self.parse_factor()?;
        loop {
            if self.eat(&Token::Plus) {
                let rhs = self.parse_factor()?;
                expr = Expr::BinaryOp(BinaryOpKind::Add, Box::new(expr), Box::new(rhs));
            } else if self.eat(&Token::Minus) {
                let rhs = self.parse_factor()?;
                expr = Expr::BinaryOp(BinaryOpKind::Sub, Box::new(expr), Box::new(rhs));
            } else if self.eat(&Token::TildePlus) {
                // 2026-08-01 (Phase 3): `a ~+ b` — add, then consume b.
                let rhs = self.parse_factor()?;
                expr = Expr::BinaryOp(
                    BinaryOpKind::Add,
                    Box::new(expr),
                    Box::new(Expr::Consume(Box::new(rhs))),
                );
            } else if self.eat(&Token::TildeMinus) {
                // 2026-08-01 (Phase 3): `a ~- b` — subtract, then consume b.
                let rhs = self.parse_factor()?;
                expr = Expr::BinaryOp(
                    BinaryOpKind::Sub,
                    Box::new(expr),
                    Box::new(Expr::Consume(Box::new(rhs))),
                );
            } else {
                break;
            }
        }
        Ok(expr)
    }

    /// Factor: a * b, a / b, a % b
    fn parse_factor(&mut self) -> Result<Expr, SyntaxError> {
        let mut expr = self.parse_unary()?;
        loop {
            if self.eat(&Token::Star) {
                let rhs = self.parse_unary()?;
                expr = Expr::BinaryOp(BinaryOpKind::Mul, Box::new(expr), Box::new(rhs));
            } else if self.eat(&Token::Slash) {
                let rhs = self.parse_unary()?;
                expr = Expr::BinaryOp(BinaryOpKind::Div, Box::new(expr), Box::new(rhs));
            } else if self.eat(&Token::Percent) {
                let rhs = self.parse_unary()?;
                expr = Expr::BinaryOp(BinaryOpKind::Mod, Box::new(expr), Box::new(rhs));
            } else if self.eat(&Token::TildeStar) {
                // 2026-08-01 (Phase 3): `a ~* b` — multiply, then consume b.
                let rhs = self.parse_unary()?;
                expr = Expr::BinaryOp(
                    BinaryOpKind::Mul,
                    Box::new(expr),
                    Box::new(Expr::Consume(Box::new(rhs))),
                );
            } else if self.eat(&Token::TildeSlash) {
                // 2026-08-01 (Phase 3): `a ~/ b` — divide, then consume b.
                // (TildeSlash was the dead term-until token; now consumptive /.)
                let rhs = self.parse_unary()?;
                expr = Expr::BinaryOp(
                    BinaryOpKind::Div,
                    Box::new(expr),
                    Box::new(Expr::Consume(Box::new(rhs))),
                );
            } else {
                break;
            }
        }
        Ok(expr)
    }

    /// Unary: !a, -a, ~a, &a, *a (deref)
    fn parse_unary(&mut self) -> Result<Expr, SyntaxError> {
        if self.eat(&Token::Not) {
            let expr = self.parse_unary()?;
            return Ok(Expr::UnaryOp(UnaryOpKind::Not, Box::new(expr)));
        }
        if self.eat(&Token::Minus) {
            let expr = self.parse_unary()?;
            return Ok(Expr::UnaryOp(UnaryOpKind::Neg, Box::new(expr)));
        }
        if self.eat(&Token::Tilde) {
            let expr = self.parse_unary()?;
            return Ok(Expr::UnaryOp(UnaryOpKind::BitNot, Box::new(expr)));
        }
        // 2026-08-09 (Phase 10): `await task` — consume a task handle.
        if self.eat(&Token::Await) {
            let expr = self.parse_unary()?;
            return Ok(Expr::Await(Box::new(expr)));
        }
        // 2026-07-15: Unary * for pointer dereference. Higher precedence than
        // binary * (multiplication) since it's in parse_unary.
        if self.eat(&Token::Star) {
            let expr = self.parse_unary()?;
            return Ok(Expr::Deref(Box::new(expr)));
        }
        // 2026-07-17: Unary & for address-of. Used by <- arrow syntax to mark
        // collection targets for push/pop/discard.
        if self.eat(&Token::Ampersand) {
            let expr = self.parse_unary()?;
            return Ok(Expr::AddrOf(Box::new(expr)));
        }
        self.parse_as(true)
    }

    /// Type cast: expr as Type. Tighter than unary but looser than postfix.
    /// 2026-07-15: Unblocks volatile-io.bv, target-import.bv, etc.
    /// 2026-09-26 (E15): chains parse — the typechecker's multi-category
    /// diagnostic names exactly this form (`value as A as B`); the grammar
    /// now honors it.
    fn parse_as(&mut self, allow_index: bool) -> Result<Expr, SyntaxError> {
        let mut expr = self.parse_postfix(allow_index)?;
        while self.eat(&Token::As) {
            let ty = self.parse_type()?;
            expr = Expr::Cast(Box::new(expr), ty);
        }
        Ok(expr)
    }

    /// 2026-09-14 (rv64-finish plan Phase 4b): the pointer expression in
    /// `node n @ *<expr>` — like `parse_as` but WITHOUT consuming a `[` as
    /// an index (the following brackets are the contract).
    pub(crate) fn parse_address_wiring_expr(&mut self) -> Result<Expr, SyntaxError> {
        self.parse_as(false)
    }

    /// Postfix: a[b], a.f, a(args), a within { }

    /// 2026-08-22 (Phase 6b): multi-dimensional selectors exceed the flat
    /// Slice AST. Name the ellipsis form when one follows the comma.
    fn reject_multidim<T>(&mut self) -> Result<T, SyntaxError> {
        let mut probe = self.pos;
        let mut sees_ellipsis = false;
        while probe < self.tokens.len() {
            match &self.tokens[probe].0 {
                Token::RBracket => break,
                Token::Ellipsis => {
                    sees_ellipsis = true;
                    break;
                }
                _ => probe += 1,
            }
        }
        if sees_ellipsis {
            self.error_staged("multi-dimensional ellipsis slicing (`t[1:3, ...]`)")
        } else {
            self.error_staged("multi-dimensional indexing (`t[i, j]`)")
        }
    }

    /// 2026-11-08 (chaining plan): `.(Type)` — cast the previous result to
    /// `Type`; the postfix loop continues on the cast value, so `x.(Int).f()`
    /// is a method call on the cast. Returns `None` with the position unchanged
    /// when the tokens are not this form.
    fn try_parse_cast_step(&mut self, recv: &Expr) -> Result<Option<Expr>, SyntaxError> {
        let save = self.pos;
        if !self.eat(&Token::LParen) {
            return Ok(None);
        }
        let type_name = match self.peek() {
            Some(Token::Identifier(n)) if self.known_types.contains(n) => n.clone(),
            _ => {
                self.pos = save;
                return Ok(None);
            }
        };
        self.advance();
        if !self.eat(&Token::RParen) {
            self.pos = save;
            return Ok(None);
        }
        Ok(Some(Expr::Cast(
            Box::new(recv.clone()),
            Type::Custom(type_name),
        )))
    }

    /// 2026-11-08 (chaining plan): optional `it` receiver placement.
    /// `a.f(x, it)` = `f(x, a)` (receiver at the placeholder's position);
    /// `a.f(it, x)` = `a.f(x)` (receiver stays argument 0); absent = arg 0.
    /// At most one `it`; more is a parse error. A non-zero position is a
    /// function-style call, so the dot receiver is substituted into the
    /// argument list and the call is emitted as a plain (UFCS) call.
    fn desugar_receiver_it(
        &self,
        recv: Expr,
        name: String,
        mut args: Vec<Expr>,
    ) -> Result<Expr, SyntaxError> {
        let positions: Vec<usize> = args
            .iter()
            .enumerate()
            .filter(|(_, a)| matches!(a, Expr::Identifier(n) if n == "it"))
            .map(|(i, _)| i)
            .collect();
        if positions.len() > 1 {
            return Err(self
                .error_at_current::<()>(
                    "`it` may appear at most once in a call — it names the single \
                     position that receives the dot receiver",
                )
                .unwrap_err());
        }
        match positions.first() {
            None => Ok(Expr::MethodCall(Box::new(recv), name, args, None)),
            Some(0) => {
                args.remove(0);
                Ok(Expr::MethodCall(Box::new(recv), name, args, None))
            }
            Some(&k) => {
                args[k] = recv;
                Ok(Expr::Call(name, args, None))
            }
        }
    }

    fn parse_postfix(&mut self, allow_index: bool) -> Result<Expr, SyntaxError> {
        let mut expr = self.parse_primary()?;
        loop {
            // 2026-09-14 (rv64-finish plan Phase 4b): the address-wiring
            // expression (`node n @ *ptr`) must NOT treat a following `[` as
            // an index — those are the contract brackets (`[pre][post]`).
            if !allow_index && self.check(&Token::LBracket) {
                break;
            }
            // 2026-08-07 (Phase 7): iterable ranges — `a..b` (half-open) /
            // `a..=b` (inclusive), consumed by `foreach` (SPEC §11.4).
            if self.eat(&Token::DotDot) {
                let end = self.parse_postfix(true)?;
                expr = Expr::Range {
                    start: Box::new(expr),
                    end: Box::new(end),
                    inclusive: false,
                };
            } else if self.eat(&Token::DotDotEq) {
                let end = self.parse_postfix(true)?;
                expr = Expr::Range {
                    start: Box::new(expr),
                    end: Box::new(end),
                    inclusive: true,
                };
            } else if self.eat(&Token::LParen) {
                expr = self.parse_named_call(expr)?;
            } else if self.eat(&Token::Dot) {
                // 2026-11-23 (wave-10): a dot followed by a caret is the retired
                // reflection spelling, so name the current form instead of the
                // generic member-parse error. (`^^` itself is caught by its own
                // postfix arm; this arm covers `x.^Length` / `x.^^Length`, the
                // pre-wave-9 dotted spellings.)
                if self.check(&Token::BitXor) || self.check(&Token::CaretCaret) {
                    return self.error_at_current(
                        "the frame accessor is spelled `::`, not `.^` / `.^^`: write \
                         `x::Length`, `x::Bytes`. The dotted forms were retired in \
                         wave-9, and `^^` in wave-10.",
                    );
                }
                // 2026-11-08 (chaining plan): cast step in a chain — `.(Type)`.
                if self.check(&Token::LParen) {
                    if let Some(cast_expr) = self.try_parse_cast_step(&expr)? {
                        expr = cast_expr;
                        continue;
                    }
                }
                // Field access: a.f — the receiver is PRESERVED.
                // 2026-08-17 (tuple correctness, plan
                // 2026-08-17-hashmap-storage-tuple-correctness.md): a NUMERIC
                // field name `t.0`/`t.1` is a tuple ELEMENT access (the
                // typechecker's resolve_field_type already supports numeric
                // field names; the parser rejected them with expect_identifier).
                // `a.1$(args)` navigation chains are identifier-only; a numeric
                // name is always an element read.
                let name = if self.peek().is_some_and(|t| matches!(t, Token::Integer(_))) {
                    match self.advance() {
                        Some((Token::Integer(n), span)) => n.to_string(),
                        Some((tok, span)) => {
                            return Err(crate::errors::SyntaxError::UnexpectedToken {
                                expected: "an integer field name after '.'".into(),
                                found: format!("{}", tok),
                                span: self.make_span(span),
                            });
                        }
                        None => {
                            return Err(crate::errors::SyntaxError::UnexpectedEOF {
                                expected: "an integer field name after '.'".into(),
                                span: self.eof_span(),
                            });
                        }
                    }
                } else {
                    self.expect_identifier()?
                };
                // 2026-09-22 (syntax-cleanup plan): `Color.RGB(...)` — enum
                // variant construction via member access. When the receiver
                // is a bare identifier naming a DECLARED type, `.Variant` is
                // variant construction, desugaring to the same internal
                // `Enum::Variant` call string the former `::` form produced
                // (function names never contain `::`, so registries
                // disambiguate cleanly). Bare `Color.RGB` (no parens) is the
                // zero-arg call form — SPEC §8.3 unit variants. The `$`
                // navigation-call check below takes precedence; a numeric
                // member (`t.0`) is a tuple element read, never a variant.
                // Caveat (shared with the removed `::` form): a *variable*
                // whose name matches a declared type is indistinguishable
                // here — the parser cannot see bindings.
                if let Expr::Identifier(base) = &expr {
                    // A `$` navigation-call suffix takes precedence over enum
                    // construction — it is not a variant access.
                    if self.known_types.contains(base) && !name.ends_with('$') {
                        let enum_name = base.clone();
                        let qualified = format!("{}::{}", enum_name, name);
                        if self.eat(&Token::LParen) {
                            let mut args = Vec::new();
                            if !self.check(&Token::RParen) {
                                loop {
                                    args.push(self.parse_expression()?);
                                    if !self.eat(&Token::Comma) {
                                        break;
                                    }
                                }
                            }
                            self.expect(Token::RParen)?;
                            expr = Expr::Call(qualified, args, None);
                        } else {
                            expr = Expr::Call(qualified, Vec::new(), None);
                        }
                        continue;
                    }
                }
                // 2026-07-21: Navigation chain call: a.first$(args).
                // 2026-09-16: Unified under MethodCall — receiver is first-class.
                if name.ends_with('$') && self.check(&Token::LParen) {
                    let recv = expr;
                    self.expect(Token::LParen)?;
                    let mut args = Vec::new();
                    if !self.check(&Token::RParen) {
                        loop {
                            args.push(self.parse_expression()?);
                            if !self.eat(&Token::Comma) {
                                break;
                            }
                        }
                    }
                    self.expect(Token::RParen)?;
                    if args
                        .iter()
                        .any(|a| matches!(a, Expr::Identifier(n) if n == "it"))
                    {
                        return self.error_at_current(
                            "`it` is not valid on `$` navigation calls — it places the \
                             dot receiver in a runtime argument list",
                        );
                    }
                    expr = Expr::MethodCall(Box::new(recv), name, args, None);
                } else if self.check(&Token::Not) {
                    // 2026-09-16: Chained plugin intercept — obj.name!(args).
                    // The receiver is the expression built so far.
                    self.advance(); // consume !
                    if !self.eat(&Token::LParen) {
                        return self
                            .error_at_current("expected '(' after '!' for plugin-intercept call");
                    }
                    let mut p_args = Vec::new();
                    if !self.check(&Token::RParen) {
                        loop {
                            p_args.push(self.parse_expression()?);
                            if !self.eat(&Token::Comma) {
                                break;
                            }
                        }
                    }
                    self.expect(Token::RParen)?;
                    if p_args
                        .iter()
                        .any(|a| matches!(a, Expr::Identifier(n) if n == "it"))
                    {
                        return self.error_at_current(
                            "`it` is not valid on `!` plugin calls — plugin dispatch \
                             threads the receiver explicitly",
                        );
                    }
                    expr = Expr::PluginIntercept {
                        name,
                        args: p_args,
                        type_args: vec![],
                        receiver: Some(Box::new(expr)),
                    };
                } else if self.check(&Token::LParen) {
                    // 2026-07-31: Method call: a.f(x) — receiver preserved.
                    self.expect(Token::LParen)?;
                    let mut args = Vec::new();
                    if !self.check(&Token::RParen) {
                        loop {
                            args.push(self.parse_expression()?);
                            if !self.eat(&Token::Comma) {
                                break;
                            }
                        }
                    }
                    self.expect(Token::RParen)?;
                    expr = self.desugar_receiver_it(expr, name, args)?;
                } else {
                    expr = Expr::Field(Box::new(expr), name);
                }
            } else if self.at_reflection_postfix() {
                // 2026-11-23 (wave-10): the frame accessor and its retired
                // spellings share ONE arm; the helper carries the rationale and
                // the per-token decision so this loop keeps its branch count.
                self.parse_reflection_postfix(&mut expr)?;
            } else if self.eat(&Token::LBracket) {
                // 2026-09-28 (E3): `arr[*]` — the wildcard selector, every
                // element of the array. `*` here is the wildcard INSIDE the
                // containment `[]` (Rule 21): `[]` = bound, `*` = "all".
                // Only valid as a full single-dimension selector.
                if self.eat(&Token::Star) {
                    self.expect(Token::RBracket)?;
                    expr = Expr::Index(Box::new(expr), Box::new(Expr::Wildcard));
                    continue;
                }
                // 2026-08-22 (spec-conformance plan Phase 6b, SPEC §16.5):
                // `a[...]` — the FULL-RANGE ellipsis. Single-dimension it is
                // exactly `a[:]` (whole copy). A comma after any selector
                // means multi-dimensional indexing, which the flat Slice
                // AST cannot represent: staged error naming the fix.
                if self.eat(&Token::Ellipsis) {
                    if self.eat(&Token::Comma) {
                        return self.reject_multidim();
                    }
                    self.expect(Token::RBracket)?;
                    expr = Expr::Slice {
                        array: Box::new(expr),
                        start: None,
                        end: None,
                        stride: None,
                    };
                    continue;
                }
                // 2026-08-07 (Phase 7): NAMED selectors — `arr[name => sel]`
                // (SPEC §16.5). For a 1-D array the name LABELS the single
                // dimension; it lowers to the plain slice/index. The name is
                // validated as an identifier here; cross-checking it against a
                // declared dimension name is a follow-up once named dims
                // (const generics, §16.6) exist.
                let _named_dim = if matches!(self.peek(), Some(Token::Identifier(_)))
                    && matches!(self.peek_next(), Some(&Token::FatArrow))
                {
                    self.pos += 1; // consume the name
                    self.pos += 1; // consume `=>`
                    true
                } else {
                    false
                };
                // Check for slice syntax: arr[start:end:stride]
                if self.check(&Token::Colon) {
                    // Slice with implicit start: arr[:end] or arr[:]
                    self.pos += 1; // consume ':'
                    let end = if self.check(&Token::RBracket) || self.check(&Token::Colon) {
                        None
                    } else {
                        Some(Box::new(self.parse_expression()?))
                    };
                    let stride = if self.eat(&Token::Colon) {
                        if !self.check(&Token::RBracket) {
                            Some(Box::new(self.parse_expression()?))
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if self.eat(&Token::Comma) {
                        return self.reject_multidim();
                    }
                    self.expect(Token::RBracket)?;
                    expr = Expr::Slice {
                        array: Box::new(expr),
                        start: None,
                        end,
                        stride,
                    };
                } else {
                    // Index or slice with start
                    let first = self.parse_expression()?;
                    if self.eat(&Token::Colon) {
                        // It's a slice: arr[start:end] or arr[start:] or arr[start:end:stride]
                        let end = if self.check(&Token::RBracket) || self.check(&Token::Colon) {
                            None
                        } else {
                            Some(Box::new(self.parse_expression()?))
                        };
                        let stride = if self.eat(&Token::Colon) {
                            if !self.check(&Token::RBracket) {
                                Some(Box::new(self.parse_expression()?))
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        if self.eat(&Token::Comma) {
                            return self.reject_multidim();
                        }
                        self.expect(Token::RBracket)?;
                        expr = Expr::Slice {
                            array: Box::new(expr),
                            start: Some(Box::new(first)),
                            end,
                            stride,
                        };
                    } else {
                        // Index: arr[idx] or the 2D/3D sugar arr[i, j, ...]
                        // (2026-09-17, plan 2026-09-17-row-2d-index-desugar).
                        // Multi-index parses to the internal marker call
                        // __briev_multiindex__(base, i0, ...) — the desugar
                        // pass (analysis/desugar.rs) rewrites it to plain
                        // row-major 1D arithmetic before typecheck/analysis.
                        let mut idxs = vec![first];
                        while self.eat(&Token::Comma) {
                            idxs.push(self.parse_expression()?);
                        }
                        self.expect(Token::RBracket)?;
                        expr = if idxs.len() == 1 {
                            Expr::Index(Box::new(expr), Box::new(idxs.pop().unwrap()))
                        } else {
                            let mut args = vec![expr];
                            args.extend(idxs);
                            Expr::Call(
                                crate::analysis::desugar::MULTIINDEX_MARKER.to_string(),
                                args,
                                None,
                            )
                        };
                    }
                }
            } else if self.eat(&Token::Not) {
                // 2026-07-19: Plugin-intercept: name!(args)
                // ! after an expression is the plugin-intercept marker.
                if !self.eat(&Token::LParen) {
                    return self
                        .error_at_current("expected '(' after '!' for plugin-intercept call");
                }
                let p_name = match &expr {
                    Expr::Identifier(n) => n.clone(),
                    _ => {
                        return self
                            .error_at_current("only named functions can be plugin-intercepted");
                    }
                };
                let mut p_args = Vec::new();
                if !self.check(&Token::RParen) {
                    loop {
                        p_args.push(self.parse_expression()?);
                        if !self.eat(&Token::Comma) {
                            break;
                        }
                    }
                }
                self.expect(Token::RParen)?;
                expr = Expr::PluginIntercept {
                    name: p_name,
                    args: p_args,
                    type_args: vec![],
                    receiver: None,
                };
            } else {
                break;
            }
        }
        Ok(expr)
    }

    /// Primary: literals, identifiers, parenthesized, blocks, if/match/lambda
    /// 2026-07-27: After parsing a literal token at `end_pos`, check if the
    /// next token is an adjacent identifier (no whitespace). If so, it's a
    /// suffix discriminator (e.g., `f` in `3.14f`, `km` in `42km`).
    /// Returns the suffix string if found, advancing past the suffix token.
    fn peek_suffix(&mut self, end_pos: usize) -> Option<String> {
        // self.pos is already past the literal token (advance() incremented it).
        let next_idx = self.pos;
        if next_idx >= self.tokens.len() {
            return None;
        }
        let (next_tok, next_span) = &self.tokens[next_idx];
        // Check adjacency: next token starts right where current ends
        if next_span.start != end_pos {
            return None;
        }
        // A unit-suffix candidate is a plain identifier (Volt, ms-as-id, ns,
        // s, mm, cm, m, min) OR a duration KEYWORD token. `ms` is the one
        // duration unit with a dedicated keyword (Token::Ms) rather than a
        // contextual identifier, so it must be accepted here too — without
        // this arm `10ms` fails to parse as a quantity (0.6b). The mapping
        // token -> suffix spelling lives in unit_suffix_token so the table
        // has one home.
        let suf = unit_suffix_token(next_tok)?;
        // Consume the suffix token (skip past it)
        self.pos = next_idx + 1;
        Some(suf)
    }

    /// 2026-08-09 (Phase 5): parse `spawn Obj(args)` with a given storage
    /// class. The caller has ALREADY consumed the `spawn` token (pos is at the
    /// type name). `box`/`spill` keywords were consumed by the caller too.
    fn parse_spawn_body(&mut self, storage: SpawnStorage) -> Result<Expr, SyntaxError> {
        let type_name = self.expect_identifier()?;
        self.expect(Token::LParen)?;
        let mut args = Vec::new();
        if !self.check(&Token::RParen) {
            loop {
                args.push(self.parse_expression()?);
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
        }
        self.expect(Token::RParen)?;
        Ok(Expr::Spawn {
            type_name,
            args,
            storage,
        })
    }

    fn parse_named_call(&mut self, callee: Expr) -> Result<Expr, SyntaxError> {
        let Expr::Identifier(name) = callee else {
            return self.error_at_current("only named functions can be called");
        };
        let mut args = Vec::new();
        if self.eat(&Token::RParen) {
            return Ok(Expr::Call(name, args, None));
        }
        loop {
            // #276: seq is reserved except as an atomic ordering argument.
            let arg = if self.check(&Token::Seq)
                && crate::intrinsic_signatures::is_atomic_ordering_position(&name, args.len())
            {
                self.advance();
                Expr::Identifier("seq".into())
            } else {
                self.parse_expression()?
            };
            args.push(arg);
            if !self.eat(&Token::Comma) {
                break;
            }
        }
        self.expect(Token::RParen)?;
        Ok(Expr::Call(name, args, None))
    }

    fn parse_primary(&mut self) -> Result<Expr, SyntaxError> {
        match self.advance() {
            // ── Literals ────────────────────────────────────────────
            Some((Token::Integer(n), span)) => {
                // 2026-07-27: Check for adjacent suffix identifier (e.g., 42km, 0xFFh)
                if let Some(suf) = self.peek_suffix(span.end) {
                    if is_unit_suffix(&suf) {
                        Ok(Expr::UnitLiteral {
                            value: n as f64,
                            unit: suf,
                        })
                    } else {
                        Ok(Expr::TaggedLiteral(n, suf))
                    }
                } else {
                    Ok(Expr::Decimal(n))
                }
            }
            Some((Token::Float(f), span)) => {
                // 2026-07-27: Check for adjacent suffix identifier (e.g., 3.14f, 3.3V)
                if let Some(suf) = self.peek_suffix(span.end) {
                    if is_unit_suffix(&suf) {
                        Ok(Expr::UnitLiteral {
                            value: f,
                            unit: suf,
                        })
                    } else {
                        Ok(Expr::TaggedLiteral(f as i64, suf))
                    }
                } else {
                    Ok(Expr::Float(f))
                }
            }
            Some((Token::String(s), _)) => Ok(Expr::Quoted(s.into_bytes())),
            Some((Token::RawString(s), _)) => Ok(Expr::Quoted(s.into_bytes())),
            Some((Token::ByteString(s), _)) => {
                // 2026-08-06 (Phase 7): `#b"..."` is a Blob byte literal (SPEC
                // 16.2). Tagged with prefix "b" so the typechecker types it as
                // Data, not String.
                Ok(Expr::TaggedQuotedLiteral(s, "b".to_string()))
            }
            Some((Token::Char(c), _)) => Ok(Expr::Char(c)),
            Some((Token::BoolTrue, _)) => Ok(Expr::Bool(true)),
            Some((Token::BoolFalse, _)) => Ok(Expr::Bool(false)),
            // 2026-08-06 (beginprogram plan): the `beginprogram` precondition
            // marker — true exactly once at program start (SPEC entry-loop).
            Some((Token::BeginProgram, _)) => Ok(Expr::BeginProgram),

            // 2026-08-05 (Phase 3): the `@` raw-literal prefix is removed.
            // Raw/byte literals are `#r`/`#b` (SPEC §16.2). `@` in expression
            // position is no longer an expression start; prior-state `@`
            // references are a staged feature and will be implemented with
            // explicit syntax in a later phase.

            // ── Identifiers (including # names like Sqrt#) ──────────
            // 2026-08-07 (object instance pools): `spawn Obj(args)` — create
            // an obj instance + return a linear handle (SPEC §12.2).
            // 2026-08-09 (Phase 5): `box spawn Obj(args)` / `spill spawn
            // Obj(args)` — contextual storage-class keywords, recognized ONLY
            // immediately before `spawn` (elsewhere `box`/`spill` stay legal
            // identifiers — the compiler backend's own .bv uses `spill` as a
            // register word). `advance()` already consumed the `spawn` token,
            // so parse_spawn_body starts at the type name.
            Some((Token::Spawn, _)) => self.parse_spawn_body(SpawnStorage::Pooled),
            Some((Token::Identifier(name), span)) => {
                // 2026-08-05 (Phase 3): adjacent prefix-discriminator literals
                // (`sql"SELECT"`) are removed; domain literals use explicit
                // macro calls such as `sql!("SELECT")` (SPEC §16.2).
                // 2026-08-09 (Phase 5): contextual storage-class keywords
                // `box`/`spill` — recognized ONLY when immediately followed by
                // `spawn`. `advance()` already consumed the KEYWORD, so pos is
                // AT `spawn` — consume it, then parse the spawn body.
                if name == "box" && self.peek() == Some(&Token::Spawn) {
                    self.advance();
                    return self.parse_spawn_body(SpawnStorage::Box);
                }
                if name == "spill" && self.peek() == Some(&Token::Spawn) {
                    self.advance();
                    return self.parse_spawn_body(SpawnStorage::Spill);
                }
                // 2026-07-24: Struct literal: TypeName { field: expr; ... }
                // Only parse as struct literal when the name starts with
                // uppercase (PascalCase type names). This prevents `!first { ... }`
                // from being parsed as a struct literal — `{` must remain for
                // `when`/`foreach` block bodies.
                // 2026-07-26: Must also verify content after { looks like a struct
                // field (identifier: expr) to avoid consuming guard/block braces.
                if self.peek() == Some(&Token::LBrace)
                    && name.starts_with(|c: char| c.is_uppercase())
                {
                    if self.lookahead_is_struct_literal() {
                        return self.parse_struct_literal(name);
                    }
                }
                self.parse_identifier_or_special(name)
            }

            // 2026-07-23: #Self hashword for protocol contract self-reference.
            Some((Token::HashSelf, _)) => Ok(Expr::Identifier("#Self".to_string())),

            // ── Grouping: (expr) ────────────────────────────────────
            Some((Token::LParen, _)) => self.parse_grouping(),

            // ── Block: { stmts } ────────────────────────────────────
            Some((Token::LBrace, _)) => self.parse_block_expr(),

            // ── If expression ───────────────────────────────────────
            Some((Token::Match, _)) => self.parse_match_expr(),

            // ── List literal: [expr, ...] ───────────────────────────
            Some((Token::LBracket, _)) => self.parse_list_literal(),

            // 2026-07-15: Keywords used as identifiers (input, output, etc.)
            Some((tok, span)) => {
                // 2026-08-22 (spec-conformance Phase 2): removed/reserved
                // words reject with their own message in expression position.
                if let Some(msg) = Parser::removed_word_message(&tok) {
                    return Err(SyntaxError::InvalidExpression {
                        reason: msg.to_string(),
                        span: self.make_span(span),
                    });
                }
                if let Some(name) = self.keyword_as_identifier(&tok) {
                    return Ok(Expr::Identifier(name));
                }
                let msg = format!("unexpected token '{}'", tok);
                Err(SyntaxError::InvalidExpression {
                    reason: msg,
                    span: self.make_span(span),
                })
            }
            None => Err(SyntaxError::UnexpectedEOF {
                expected: "expression".into(),
                span: self.eof_span(),
            }),
        }
    }

    /// Handle identifiers that might be followed by => (lambda) or are keywords.
    fn parse_identifier_or_special(&mut self, name: String) -> Result<Expr, SyntaxError> {
        // Lambda: param => body
        if self.eat(&Token::Arrow) {
            let body = self.parse_expression()?;
            return Ok(Expr::Lambda(vec![name], Box::new(body)));
        }
        // 2026-07-25: fn? — compile-time existence check
        if self.eat(&Token::Question) {
            return Ok(Expr::Exists(name));
        }
        Ok(Expr::Identifier(name))
    }

    /// Parse a parenthesized expression or tuple.
    ///
    /// 2026-08-04 (Phase 1): also handles the C-style cast `(Type) expr`.
    /// `(Type)` is a cast only when (a) the identifier after `(` is a known
    /// type name, (b) it is immediately followed by `)`, and (c) the token
    /// after `)` can start an expression. This is the C typedef-table
    /// disambiguation: `(x) - 1` stays grouping-minus, `(Int) -1` is a cast.
    fn parse_grouping(&mut self) -> Result<Expr, SyntaxError> {
        if let Some(cast) = self.try_parse_c_style_cast()? {
            return Ok(cast);
        }
        let mut exprs = Vec::new();
        if !self.check(&Token::RParen) {
            loop {
                exprs.push(self.parse_expression()?);
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
        }
        self.expect(Token::RParen)?;
        // 2026-08-14 (generic `defn f<T>` dispatch): a MULTI-PARAM lambda —
        // `(a, b) -> body`. Each element must be a bare identifier; the
        // `->` after the `)` marks the lambda (the stdlib's `iter_fold`
        // closures use `(acc, x) -> ...`; the single-param `x -> body` form
        // is handled in parse_identifier_or_special).
        if self.eat(&Token::Arrow) && exprs.len() > 1 {
            let mut params = Vec::with_capacity(exprs.len());
            for e in &exprs {
                match e {
                    Expr::Identifier(n) => params.push(n.clone()),
                    _ => {
                        return self.error_at_current(
                            "lambda parameters must be bare identifiers — `(a, b) -> body`",
                        );
                    }
                }
            }
            let body = self.parse_expression()?;
            return Ok(Expr::Lambda(params, Box::new(body)));
        }
        if exprs.len() == 1 {
            Ok(exprs.into_iter().next().unwrap())
        } else {
            Ok(Expr::Tuple(exprs))
        }
    }

    /// 2026-08-04 (Phase 1): `(Type) expr` — the C-style cast. `(` is already
    /// consumed (parse_primary advanced past it). Returns Some(cast) when the
    /// lookahead proves a cast; None to fall through to grouping/tuple.
    fn try_parse_c_style_cast(&mut self) -> Result<Option<Expr>, SyntaxError> {
        // Pattern: Identifier(name) [ RParen ] <expr-start>
        let Some((Token::Identifier(name), _)) = self.peek_with_span() else {
            return Ok(None);
        };
        if !self.known_types.contains(name) {
            return Ok(None);
        }
        let Some(&Token::RParen) = self.tokens.get(self.pos + 1).map(|(t, _)| t) else {
            return Ok(None);
        };
        let Some(next) = self.tokens.get(self.pos + 2).map(|(t, _)| t) else {
            return Ok(None);
        };
        if !Self::token_starts_expression(next) {
            return Ok(None);
        }
        // Consume `Identifier` then `)`, then parse the operand at UNARY
        // precedence (matching C: `(Int) x + 1` = `((Int) x) + 1`; the outer
        // binary + is applied by the caller's precedence chain).
        let ty_name = name.clone();
        self.pos += 2;
        let ty = Self::simple_type_from_name(&ty_name);
        let operand = self.parse_unary()?;
        Ok(Some(Expr::Cast(Box::new(operand), ty)))
    }

    /// 2026-08-04 (Phase 1): construct the Type for a simple type NAME without
    /// consuming tokens (the `(Type) expr` form only supports bare type names —
    /// `Ptr<T>`/`Int[8]` casts use `expr as Ptr<Int>`). Mirrors parse_type's
    /// primitive dispatch.
    fn simple_type_from_name(name: &str) -> crate::ast::Type {
        match name {
            "Int" => crate::ast::Type::int(),
            "UInt" => crate::ast::Type::Custom("UInt".into()),
            "Float" | "Float32" | "F32" => crate::ast::Type::float(),
            "Float64" | "F64" | "Double" => crate::ast::Type::float64(),
            "String" => crate::ast::Type::string(),
            "Bool" => crate::ast::Type::bool_(),
            "Void" => crate::ast::Type::void(),
            "Char" => crate::ast::Type::char_(),
            "Blob" => crate::ast::Type::blob(),
            other => {
                // 2026-09-11 (fundamentals doctrine, Phase A4): the category
                // hashwords are retired — the C-cast paren form maps any
                // leftover `#Name` spelling to the bare fundamental.
                let bare = other.strip_prefix('#').unwrap_or(other);
                crate::ast::Type::Custom(bare.to_string())
            }
        }
    }

    /// Does this token begin an expression? Used by the C-style cast
    /// disambiguation — the token after `)` must start the cast operand.
    fn token_starts_expression(tok: &Token) -> bool {
        matches!(
            tok,
            Token::Identifier(_)
                | Token::Integer(_)
                | Token::Float(_)
                | Token::String(_)
                | Token::Char(_)
                | Token::BoolTrue
                | Token::BoolFalse
                | Token::LParen
                | Token::LBracket
                | Token::LBrace
                | Token::Not
                | Token::Minus
                | Token::Tilde
                | Token::Star
                | Token::Ampersand
                | Token::HashSelf
        )
    }

    /// Parse a block expression: { stmt; stmt; ... }
    fn parse_block_expr(&mut self) -> Result<Expr, SyntaxError> {
        // 2026-08-23: the `{` was already consumed by parse_primary's
        // advance() before dispatching here — parse statements directly.
        //
        // 2026-08-23 (nested match fix): parse_statement dispatches
        // Token::Match to the STATEMENT match form (block bodies + `;`),
        // but inside a block expression we need the EXPRESSION match form.
        // Route Match tokens to parse_match_expr directly and wrap in
        // Statement::Expression.
        let mut stmts = Vec::new();
        loop {
            if self.check(&Token::RBrace) || self.is_at_end() {
                break;
            }
            if self.check(&Token::Semicolon) {
                self.advance();
                continue;
            }
            // Match expression: use the expression form, not the statement form.
            if self.check(&Token::Match) {
                self.advance(); // consume 'match' keyword
                let expr = self.parse_match_expr()?;
                self.eat(&Token::Semicolon);
                stmts.push(crate::ast::Statement::Expression(expr));
                continue;
            }
            // Try parsing as a full statement (with semicolon).
            let saved = self.pos;
            match self.parse_statement() {
                Ok(stmt) => {
                    stmts.push(stmt);
                    continue;
                }
                Err(_) => {
                    // Restore and try as a bare tail expression.
                    self.pos = saved;
                }
            }
            // Tail expression: parsed WITHOUT semicolon expectation.
            let tail = self.parse_expression()?;
            stmts.push(crate::ast::Statement::Expression(tail));
            break;
        }
        self.expect(Token::RBrace)?;
        Ok(Expr::Block(stmts))
    }

    /// Parse a match expression.
    pub(crate) fn parse_match_expr(&mut self) -> Result<Expr, SyntaxError> {
        let expr = self.parse_expression()?;
        self.expect(Token::LBrace)?;
        let mut arms = Vec::new();
        while !self.check(&Token::RBrace) && !self.is_at_end() {
            // 2026-08-23: | alternatives within one arm — parse first
            // pattern, then loop on Pipe collecting alternatives.
            let mut patterns = vec![self.parse_pattern()?];
            while self.eat(&Token::Pipe) {
                patterns.push(self.parse_pattern()?);
            }
            let pattern = if patterns.len() == 1 {
                patterns.pop().unwrap()
            } else {
                crate::ast::Pattern::Multi(patterns)
            };
            // 2026-08-06: Guards use `when` (Briev has no `if`; SPEC §10.2/§11).
            // Previously parsed a bare identifier "if" — silently accepting a
            // non-keyword and rejecting the normative `when` guard.
            let guard = if self.eat(&Token::When) {
                Some(self.parse_expression()?)
            } else {
                None
            };
            // 2026-08-06: Match arms use `=>` (FatArrow), matching the
            // statement form (SPEC §8, line 194). Previously expected `->`
            // (Arrow), so `=>` failed to parse.
            self.expect(Token::FatArrow)?;
            let body = self.parse_expression()?;
            // 2026-08-06: Accept optional `;` as well as `,`. Canonical arms
            // are comma-separated (last arm may omit); the `.f` layout pass
            // terminates same-indent lines with `;`. Both produce the
            // identical AST.
            self.eat(&Token::Comma);
            self.eat(&Token::Semicolon);
            arms.push(crate::ast::MatchArm {
                pattern,
                guard,
                body: Box::new(body),
            });
        }
        self.expect(Token::RBrace)?;
        Ok(Expr::Match(Box::new(expr), arms))
    }

    /// Parse a list literal: [a, b, c]
    fn parse_list_literal(&mut self) -> Result<Expr, SyntaxError> {
        let mut elems = Vec::new();
        if !self.check(&Token::RBracket) {
            loop {
                elems.push(self.parse_expression()?);
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
        }
        self.expect(Token::RBracket)?;
        Ok(Expr::List(elems))
    }

    /// Parse a pattern for match arms.
    /// `Base.Variant(subs)` — the qualified enum pattern (the ONLY
    /// qualified form; `::` is illegal). Extracted from `parse_pattern`
    /// 2026-10-18 when the known_types gate was dropped (importers could
    /// not qualify before — the parser's known-type set never contains
    /// spliced names). The dot was already consumed by the caller.
    fn parse_qualified_dot_pattern(
        &mut self,
        base: String,
    ) -> Result<crate::ast::Pattern, SyntaxError> {
        self.pos += 1; // consume '.'
        let variant = self.expect_identifier()?;
        let qualified = format!("{}::{}", base, variant);
        let mut fields = Vec::new();
        if self.eat(&Token::LParen) {
            if !self.check(&Token::RParen) {
                loop {
                    fields.push(self.parse_pattern()?);
                    if !self.eat(&Token::Comma) {
                        break;
                    }
                }
            }
            self.expect(Token::RParen)?;
        }
        Ok(crate::ast::Pattern::EnumVariant(qualified, fields))
    }

    /// `(p1, p2, …)` — the tuple pattern. Extracted from `parse_pattern`
    /// 2026-10-18 (Praetor complexity).
    fn parse_tuple_pattern(&mut self) -> Result<crate::ast::Pattern, SyntaxError> {
        let mut elems = Vec::new();
        if !self.check(&Token::RParen) {
            loop {
                elems.push(self.parse_pattern()?);
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
        }
        self.expect(Token::RParen)?;
        Ok(crate::ast::Pattern::Tuple(elems))
    }

    /// True when the cursor is on any spelling that participates in frame-accessor
    /// parsing: the live `::`, or a retired form (`^^`, or a lone caret before an
    /// identifier) that must be rejected by name. 2026-11-23 (wave-10).
    fn at_reflection_postfix(&self) -> bool {
        if self.check(&Token::ColonColon) || self.check(&Token::CaretCaret) {
            return true;
        }
        self.check(&Token::BitXor) && matches!(self.peek(), Some(Token::Identifier(_)))
    }

    /// Consume a frame-accessor step, or reject a retired spelling.
    ///
    /// `x::Prop` reads a compiler-owned representation property — a stored header
    /// slot or a type-derivable fact (`x::Length`, `x::Bytes`); operations stay in
    /// the `#` family. It is READ-ONLY: a property is a fact about the value's
    /// frame, never assignable (writes go through `Store#` or the owning type's
    /// own ops).
    ///
    /// `::` does not mean "path" here — names are flat, and `Enum::Variant` stays
    /// rejected in pattern position. It means "resolved against the value's frame,
    /// not its declared instance members", which is why it reads correctly on a
    /// VALUE even though C++/Rust apply `::` only to types.
    ///
    /// The AST is unchanged from the retired `^^` spelling:
    /// `Expr::Reflect(base, name, ReflectKind::CompileTime)`. The tag survives for
    /// the interpreter and any pass that asks; the emitter's per-property table
    /// decides folding, exactly as before. History: wave-9 unified reflection onto
    /// `^^` because the dotted forms carried a runtime/compile-time split that had
    /// already lost its semantics (runtime `.^Size` deleted 2026-08-14 §6a);
    /// wave-10 retired the spelling for ergonomics, since `^` is a dead key on
    /// German/Nordic/AZERTY layouts.
    fn parse_reflection_postfix(&mut self, expr: &mut Expr) -> Result<(), SyntaxError> {
        if !self.eat(&Token::ColonColon) {
            // `^^` and a lone caret before an identifier are retired spellings
            // with no alias (the `#Float` → `Float` precedent, 2026-09-11).
            return Err(retired_reflection_spelling_error(self.current_span()));
        }
        let name = self.expect_identifier()?;
        *expr = Expr::Reflect(Box::new(expr.clone()), name, ReflectKind::CompileTime);
        Ok(())
    }

    /// True when the cursor sits on `::` — either the single `ColonColon` token
    /// or the legacy two-`Colon` spelling. One predicate keeps the pattern
    /// parser reading as one branch (2026-11-23, wave-10).
    fn at_double_colon(&self) -> bool {
        if self.check(&Token::ColonColon) {
            return true;
        }
        self.check(&Token::Colon)
            && matches!(
                self.tokens.get(self.pos + 1).map(|(t, _)| t),
                Some(Token::Colon)
            )
    }

    // 2027-01-01 §11.3.1: disambiguate bindings and constructors before
    // parsing either endpoint. Nested calls retain ordinary range and bit-or
    // precedence. Remove this scan if pattern parsing shares a Pratt cursor.
    fn pattern_delimiter(&self, start: usize) -> usize {
        let mut depth = 0usize;
        for (i, (token, _)) in self.tokens.iter().enumerate().skip(start) {
            match token {
                Token::LParen | Token::LBracket | Token::LBrace => depth += 1,
                Token::RParen | Token::RBracket | Token::RBrace if depth > 0 => depth -= 1,
                Token::RParen
                | Token::RBracket
                | Token::RBrace
                | Token::Comma
                | Token::Semicolon
                | Token::When
                | Token::FatArrow
                | Token::Pipe
                | Token::DotDot
                | Token::DotDotEq
                    if depth == 0 =>
                {
                    return i;
                }
                _ => {}
            }
        }
        self.tokens.len()
    }

    fn pattern_endpoint(&mut self, stop: usize) -> Result<Expr, SyntaxError> {
        let outer = self.pattern_stop.replace(stop);
        let value = self.parse_expression();
        self.pattern_stop = outer;
        let value = value?;
        if self.pos != stop {
            return self.error_at_current("expected a single range bound expression");
        }
        Ok(value)
    }

    pub(crate) fn parse_pattern(&mut self) -> Result<crate::ast::Pattern, SyntaxError> {
        let split = self.pattern_delimiter(self.pos);
        if matches!(
            self.tokens.get(split),
            Some((Token::DotDot | Token::DotDotEq, _))
        ) {
            let lo = self.pattern_endpoint(split)?;
            let inclusive = self.eat(&Token::DotDotEq);
            if !inclusive {
                self.expect(Token::DotDot)?;
            }
            let hi = self.pattern_endpoint(self.pattern_delimiter(self.pos))?;
            return Ok(if inclusive {
                crate::ast::Pattern::RangeInclusive(lo, hi)
            } else {
                crate::ast::Pattern::Range(lo, hi)
            });
        }
        self.parse_non_range_pattern()
    }

    fn parse_non_range_pattern(&mut self) -> Result<crate::ast::Pattern, SyntaxError> {
        // 2026-08-22 (spec-conformance plan Phase 4a): a parenthesized
        // pattern is a TUPLE pattern `(p1, p2, …)` — the Bool-tuple form
        // (`(true, true) => …`) and member-wise destructuring. A single
        // element keeps Product shape (`(x)` matches 1-tuples); use `x` for
        // plain bindings.
        if self.eat(&Token::LParen) {
            return self.parse_tuple_pattern();
        }
        match self.peek() {
            Some(Token::Underscore) => {
                self.pos += 1;
                Ok(crate::ast::Pattern::Wildcard)
            }
            Some(Token::Identifier(name)) => {
                let name = name.clone();
                self.pos += 1;
                // 2026-10-18 (fixture campaign): `::` is illegal in a PATTERN —
                // qualified variant patterns use the dot form
                // (`Enum.Variant(args)`). Give the honest diagnostic here instead
                // of letting the typed-binding branch eat the colon and
                // `parse_type` choke ("expected type" at the wrong site).
                //
                // 2026-11-23 (wave-10): `::` now lexes as ONE `ColonColon`
                // token, and it is a legal EXPRESSION operator (the frame
                // accessor, `x::Length`). This arm therefore has to reject the
                // token itself as well as the legacy two-`Colon` spelling, and
                // the message must say what `::` is so the two uses are not
                // confused. Briev's names are still flat: there is no path.
                if self.at_double_colon() {
                    return self.error_at_current(
                        "'::' is not a pattern syntax — qualified variant patterns use the dot form: \
                         Enum.Variant(args). Briev's names are flat, so `::` is never a path; it is \
                         the frame accessor (`x::Length`), which is an expression, not a pattern.",
                    );
                }
                // 2026-08-22 (spec-conformance plan Phase 3, SPEC §8.4): a
                // typed binding of a structural sum member — `number: Int =>`.
                // Distinguished from a plain Binding by the colon; the type
                // operand is a full type (union members are single types).
                if self.eat(&Token::Colon) {
                    let ty = self.parse_type()?;
                    return Ok(crate::ast::Pattern::TypedBinding(name, Box::new(ty)));
                }
                // 2026-09-22 (syntax-cleanup plan): `Color.RGB(subs)` — a
                // qualified enum pattern via member access. The pattern name
                // carries the `::` path internally; matching normalizes to
                // the bare variant (last segment).
                // 2026-10-18 (fixture campaign): the known_types gate is
                // DROPPED — the parser's known-type set never contains
                // spliced/imported names, so `Result.Ok(f)` in an IMPORTER
                // parsed as Binding and died at "expected FatArrow, found
                // '.'" (qualified patterns were impossible outside the
                // declaring module). `Ident . Ident` never parsed before
                // (Binding leaves the dot unconsumed), so this is strictly
                // additive.
                if self.check(&Token::Dot) {
                    return self.parse_qualified_dot_pattern(name);
                }
                // Enum variant with fields: Foo(a, b)
                if self.eat(&Token::LParen) {
                    let mut fields = Vec::new();
                    if !self.check(&Token::RParen) {
                        loop {
                            fields.push(self.parse_pattern()?);
                            if !self.eat(&Token::Comma) {
                                break;
                            }
                        }
                    }
                    self.expect(Token::RParen)?;
                    Ok(crate::ast::Pattern::EnumVariant(name, fields))
                } else {
                    Ok(crate::ast::Pattern::Binding(name))
                }
            }
            Some(Token::Integer(_))
            | Some(Token::String(_))
            | Some(Token::BoolTrue)
            | Some(Token::BoolFalse) => {
                let lit = self.parse_primary()?;
                Ok(crate::ast::Pattern::Literal(lit))
            }
            _ => self.error_at_current("expected pattern"),
        }
    }

    /// Parse a struct literal: TypeName { field: expr; ... }
    /// 2026-07-24: Constructs a value of a static struct type.
    /// 2026-07-31: Accepts semicolon OR comma separators, and the bare
    /// shorthand `TypeName { field, other }` where the value is the
    /// identifier `field`.
    fn parse_struct_literal(&mut self, type_name: String) -> Result<Expr, SyntaxError> {
        self.pos += 1; // consume {
        let mut fields = Vec::new();
        let mut specs = Vec::new();
        while !self.check(&Token::RBrace) && !self.is_at_end() {
            if self.at_spec_metadata_clause() {
                self.parse_component_spec_field(&mut specs)?;
            } else {
                self.parse_struct_field(&mut fields)?;
            }
            // 2026-07-31: Accept either `;` or `,` separators (and a single
            // trailing separator before the closing brace).
            if !self.eat(&Token::Semicolon) && !self.eat(&Token::Comma) {
                break;
            }
        }
        self.expect(Token::RBrace)?;
        Ok(Expr::StructLiteral {
            type_name,
            fields,
            specs,
        })
    }

    /// Parse one `spec Name: quantity;` entry in a component literal —
    /// the structured physics channel, separate from BOM annotation
    /// fields (2026-09-24 component laws).
    fn parse_component_spec_field(
        &mut self,
        specs: &mut Vec<(String, Expr)>,
    ) -> Result<(), SyntaxError> {
        self.pos += 1; // consume spec
        let name = self.expect_identifier()?;
        self.expect(Token::Colon)?;
        let value_pos = self.pos;
        let value = self.parse_expression()?;
        if name == "Resistance" {
            self.require_ascii_resistance(value_pos, &value)?;
        }
        // 2026-09-25 (quantities Phase 4): the envelopes LIFT to instance
        // literals — derating semantics. The instance value REPLACES the
        // type default for this instance; the dimension is a parse-time
        // hard error, never a silent wrong-dim entry.
        let envelope_dim = match name.as_str() {
            "Tolerance" => Some(crate::ast::QuantityDim::Volt),
            "Rating" => Some(crate::ast::QuantityDim::Watt),
            "MaxCurrent" => Some(crate::ast::QuantityDim::Amp),
            _ => None,
        };
        if let Some(dim) = envelope_dim {
            self.require_quantity_dim(value_pos, &value, dim, &name)?;
        }
        specs.push((name, value));
        Ok(())
    }

    /// 2026-09-25 (quantities Phase 4): an envelope spec value must be a
    /// quantity in the key's dimension — `spec MaxCurrent: 3.3V` is a
    /// parse error naming the expected spelling.
    fn require_quantity_dim(
        &self,
        pos: usize,
        expr: &Expr,
        dim: crate::ast::QuantityDim,
        name: &str,
    ) -> Result<(), SyntaxError> {
        let example = match dim {
            crate::ast::QuantityDim::Volt => "3.6V",
            crate::ast::QuantityDim::Watt => "0.25W",
            _ => "20mA",
        };
        let span = self
            .tokens
            .get(pos)
            .map(|(_, range)| self.make_span(range.clone()))
            .unwrap_or_else(|| self.make_span(0..0));
        let Expr::UnitLiteral { unit, .. } = expr else {
            return Err(SyntaxError::InvalidExpression {
                reason: format!(
                    "spec {name} must be a quantity with the key's unit (e.g. `{example}`)"
                ),
                span,
            });
        };
        let Some(crate::parser::quantity::UnitSuffix::Explicit { dim: sdim, .. }) =
            crate::parser::quantity::parse_unit_suffix(unit)
        else {
            return Err(SyntaxError::InvalidExpression {
                reason: format!(
                    "spec {name} must be a quantity with the key's unit (e.g. `{example}`)"
                ),
                span,
            });
        };
        if sdim == dim {
            return Ok(());
        }
        Err(SyntaxError::InvalidExpression {
            reason: format!(
                "spec {name} is in {} but the key expects {} — write the quantity like `{example}`",
                crate::parser::quantity::dimension_name(sdim),
                crate::parser::quantity::dimension_name(dim)
            ),
            span,
        })
    }

    /// Component resistance must state an explicit ASCII ohm unit: `330R`,
    /// `4k7`, or `4.7kOhm` are valid. `Ω` is never accepted (2026-09-24
    /// unit ergonomics).
    fn require_ascii_resistance(&self, pos: usize, expr: &Expr) -> Result<(), SyntaxError> {
        let span = self
            .tokens
            .get(pos)
            .map(|(_, range)| self.make_span(range.clone()))
            .unwrap_or_else(|| self.make_span(0..0));
        let Expr::UnitLiteral { unit, .. } = expr else {
            return Err(SyntaxError::InvalidExpression {
                reason: "spec Resistance must be a quantity with an ASCII ohm unit (e.g. `330R`)"
                    .into(),
                span,
            });
        };
        let resistance = crate::parser::quantity::is_resistance_suffix(unit);
        if resistance {
            return Ok(());
        }
        Err(SyntaxError::InvalidExpression {
            reason: format!(
                "spec Resistance needs an ASCII ohm unit — write `{unit}` as e.g. `330R`, `4k7`, or `4.7kOhm`"
            ),
            span,
        })
    }

    /// Parse one ordinary struct-literal field, including the bare
    /// shorthand `field` meaning `field: field`.
    fn parse_struct_field(&mut self, fields: &mut Vec<(String, Expr)>) -> Result<(), SyntaxError> {
        let name = self.expect_identifier()?;
        if self.eat(&Token::Colon) {
            let value = self.parse_expression()?;
            fields.push((name, value));
        } else {
            // 2026-07-31: Bare shorthand: `Arena { base, offset }` means
            // `Arena { base: base, offset: offset }`.
            fields.push((name.clone(), Expr::Identifier(name)));
        }
        Ok(())
    }

    /// 2026-07-26: Peek ahead after PascalCaseName { to check if the content
    /// looks like struct fields (identifier: expr) rather than guard/block
    /// bodies. Prevents `when TOTAL { let x ...` from being parsed as a
    /// struct literal when TOTAL is a PascalCase variable, not a type.
    /// 2026-07-31: Accepts the bare shorthand too: `T { a, b }` (identifier
    /// followed by ',' or '}') as well as `T { a: e }`.
    fn lookahead_is_struct_literal(&self) -> bool {
        // Look at the token after the current position (which is {)
        let after_brace = self.pos + 1;
        if after_brace >= self.tokens.len() {
            return false;
        }
        let next_tok = &self.tokens[after_brace].0;
        // 2026-09-11 (Part C): `T { }` — an EMPTY struct literal (pins-only
        // component constructions, zero-value placeholders). An identifier
        // immediately followed by `{}` is a construction, never a block:
        // blocks never attach directly to identifiers in Briev.
        // 2026-09-24 (component laws): `T { spec Name: …; }` is a component
        // literal with structured physics, never a block.
        if matches!(next_tok, Token::RBrace | Token::Spec) {
            return true;
        }
        // 2026-12-19 (#316): `reg` is a contextual keyword and can be the
        // first field in a struct literal (`T { reg: 1 }`). It is still only
        // a struct literal when followed by `:` or `,`, so `reg let ...`
        // blocks keep their existing interpretation.
        let next_is_ident = matches!(next_tok, Token::Identifier(_) | Token::Spec | Token::Reg);
        if !next_is_ident {
            return false;
        }
        // Check the token after the identifier — must be ':' or ',' for a
        // struct field (comma = bare shorthand); otherwise it's a block body.
        let after_ident = after_brace + 1;
        if after_ident >= self.tokens.len() {
            return false;
        }
        matches!(&self.tokens[after_ident].0, Token::Colon | Token::Comma)
    }

    pub fn parse_block(&mut self) -> Result<Vec<crate::ast::Statement>, SyntaxError> {
        self.expect(Token::LBrace)?;
        let mut stmts = Vec::new();
        while !self.check(&Token::RBrace) && !self.is_at_end() {
            stmts.push(self.parse_statement()?);
        }
        self.expect(Token::RBrace)?;
        Ok(stmts)
    }

    /// 2026-10-16 (tails plan §2): a defn body — statements, with a FINAL
    /// bare expression (no `;`) becoming `Statement::Tail` (the body's
    /// implicit value, an unconditional return; distinct from P-gated bare
    /// `term;`). A statement-level parse failure that is not a valid tail
    /// re-raises the STATEMENT's own error — a mid-body missing `;` stays
    /// the honest syntax error, not a mislocated "expected }".
    pub(crate) fn parse_tail_body(&mut self) -> Result<Vec<crate::ast::Statement>, SyntaxError> {
        self.expect(Token::LBrace)?;
        let mut stmts = Vec::new();
        loop {
            if self.check(&Token::RBrace) || self.is_at_end() {
                break;
            }
            if self.check(&Token::Semicolon) {
                self.advance();
                continue;
            }
            // A final `match` (the statement form parses without `;`) is the
            // body's tail too — the json-shaped defn. Only when it lands on
            // the closing brace; a mid-body match stays a statement.
            if self.check(&Token::Match) {
                self.advance();
                let expr = self.parse_match_expr()?;
                if self.check(&Token::RBrace) || self.is_at_end() {
                    stmts.push(crate::ast::Statement::Tail(expr));
                    break;
                }
                stmts.push(crate::ast::Statement::Expression(expr));
                continue;
            }
            let saved = self.pos;
            match self.parse_statement() {
                Ok(stmt) => {
                    stmts.push(stmt);
                    continue;
                }
                Err(e) => {
                    self.pos = saved;
                    match self.parse_expression() {
                        Ok(t) if self.check(&Token::RBrace) || self.is_at_end() => {
                            stmts.push(crate::ast::Statement::Tail(t));
                            break;
                        }
                        _ => {
                            self.pos = saved;
                            return Err(e);
                        }
                    }
                }
            }
        }
        self.expect(Token::RBrace)?;
        Ok(stmts)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lexer::tokenize;

    fn parse_expr(src: &str) -> Result<Expr, SyntaxError> {
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        p.parse_expression()
    }

    /// Both cast syntaxes lower to the same Expr::Cast(operand, ty).
    fn assert_cast_equiv(as_form: &str, paren_form: &str) {
        let a = parse_expr(as_form).expect(as_form);
        let b = parse_expr(paren_form).expect(paren_form);
        assert_eq!(a, b, "'{as_form}' must parse identically to '{paren_form}'");
    }

    // ─── wave-9 (one caret): reflection spelling ─────────────────────────

    #[test]
    fn dotted_reflection_is_a_parse_error() {
        // The pre-wave-9 spellings are retired with no alias; the error must name
        // the current one so the fix is in the message.
        // Built from fragments so no future mechanical sweep "fixes" the test's
        // own input.
        let dot = ".";
        let caret = "^";
        for dot_form in [
            format!("x{dot}{caret}Length"),
            format!("x{dot}{caret}{caret}Bytes"),
        ] {
            let err = parse_expr(&dot_form).expect_err(&dot_form);
            let msg = format!("{err}");
            assert!(
                msg.contains("::") && msg.contains("frame accessor"),
                "the rejection must name the `::` spelling: {msg}"
            );
        }
    }

    /// 2026-11-23 (wave-10, I-3): `^^` is retired with no alias, so the
    /// diagnostic has to carry the replacement spelling.
    #[test]
    fn old_caret_caret_spelling_is_rejected_naming_the_new_form() {
        let caret = "^";
        for src in [
            format!("x{caret}{caret}Length"),
            format!("wire{caret}{caret}Ready"),
        ] {
            let err = parse_expr(&src).expect_err(&src);
            let msg = format!("{err}");
            assert!(
                msg.contains("::") && msg.contains("x::Length"),
                "`^^` must be rejected naming `::`: {msg}"
            );
        }
    }

    /// I-1: `x::Prop` produces the identical AST node the old spelling did.
    /// Asserted on the AST, never on a formatted string, so the emission path
    /// cannot drift with the surface.
    #[test]
    fn frame_accessor_parses_to_reflect_ast() {
        let Expr::Reflect(base, name, kind) = parse_expr("x::Length").expect("x::Length") else {
            panic!("x::Length must parse as a Reflect");
        };
        assert!(
            matches!(base.as_ref(), Expr::Identifier(n) if n == "x"),
            "base must be the receiver"
        );
        assert_eq!(name, "Length");
        assert!(matches!(kind, ReflectKind::CompileTime));
    }

    #[test]
    fn frame_accessor_parses_every_property() {
        // Every property the emitter table knows, through the one spelling.
        for src in [
            "x::Length",
            "x::Ptr",
            "x::Size",
            "x::Bytes",
            "x::Alignment",
            "x::Type",
            "x::Element",
            "x::Available",
            "wire::Ready",
        ] {
            let Expr::Reflect(_, name, kind) = parse_expr(src).expect(src) else {
                panic!("{src} must parse as a Reflect");
            };
            assert_eq!(
                name,
                src.trim_start_matches("x::").trim_start_matches("wire::")
            );
            // The unified spelling carries the unified tag; the emitter's
            // per-property table decides folding, not this tag.
            assert!(matches!(kind, ReflectKind::CompileTime));
        }
    }

    #[test]
    fn xor_unaffected_by_caret_token() {
        // `^` stays bitwise XOR: `a ^ b` parses as BinaryOp(BitXor), and the
        // assignment form still works.
        let Expr::BinaryOp(op, _, _) = parse_expr("a ^ b").expect("xor") else {
            panic!("a ^ b must parse as a BinaryOp");
        };
        assert!(matches!(op, BinaryOpKind::BitXor));
        // The xor-ASSIGN spelling (`^=`) keeps its meaning too — it is a
        // distinct token that never collided with reflection. (Its statement
        // parsing lives in the .bld compound-assignment path; the token and its
        // BitXor binding are what this test pins.)
    }

    #[test]
    fn c_style_cast_string_matches_as() {
        assert_cast_equiv("n as String", "(String) n");
    }

    #[test]
    fn range_inclusive_pattern_parses() {
        // 2026-08-06 (Phase 7): `a..=b` lexes as DotDotEq and parses to a
        // RangeInclusive pattern; `a..b` stays half-open.
        let expr = parse_expr("match 5 { 1..=5 => 7, 1..5 => 3, _ => 0 }").unwrap();
        match expr {
            Expr::Match(_, arms) => {
                assert_eq!(arms.len(), 3);
                assert!(
                    matches!(arms[0].pattern, crate::ast::Pattern::RangeInclusive(..)),
                    "first arm must be inclusive"
                );
                assert!(
                    matches!(arms[1].pattern, crate::ast::Pattern::Range(..)),
                    "second arm must stay half-open"
                );
            }
            other => panic!("expected match, got {other:?}"),
        }
    }

    #[test]
    fn range_expression_parses() {
        // 2026-08-07 (Phase 7): `a..b` / `a..=b` are iterable range
        // EXPRESSIONS (distinct from range patterns) — consumed by foreach.
        let expr = parse_expr("0..=5").unwrap();
        assert!(
            matches!(
                expr,
                Expr::Range {
                    inclusive: true,
                    ..
                }
            ),
            "0..=5 must parse as an inclusive range, got {expr:?}"
        );
        let expr = parse_expr("0..5").unwrap();
        assert!(
            matches!(
                expr,
                Expr::Range {
                    inclusive: false,
                    ..
                }
            ),
            "0..5 must parse as a half-open range, got {expr:?}"
        );
        if let Expr::Range { start, end, .. } = expr {
            assert!(matches!(*start, Expr::Decimal(0)));
            assert!(matches!(*end, Expr::Decimal(5)));
        }
    }

    #[test]
    fn named_selector_lowers_to_plain_form() {
        // 2026-08-07 (Phase 7): `arr[name => sel]` (SPEC §16.5) is a LABEL on
        // the single 1-D dimension — it must parse to the exact same AST as
        // the plain slice/index. Cross-checking the name against a declared
        // dimension arrives with named dims (const generics, §16.6).
        let named = parse_expr("v[width => 1:3]").unwrap();
        let plain = parse_expr("v[1:3]").unwrap();
        assert_eq!(
            named, plain,
            "a named slice selector must equal the plain slice"
        );
        let named = parse_expr("v[time => 4]").unwrap();
        let plain = parse_expr("v[4]").unwrap();
        assert_eq!(
            named, plain,
            "a named index selector must equal the plain index"
        );
    }

    #[test]
    fn c_style_cast_int_matches_as() {
        assert_cast_equiv("f as Int", "(Int) f");
    }

    #[test]
    fn c_style_cast_float_matches_as() {
        assert_cast_equiv("x as Float", "(Float) x");
    }

    #[test]
    fn c_style_cast_hashword_matches_as() {
        // 2026-09-11 (Phase A transition): as/paren equivalence holds; the
        // bare-mapping end state is pinned by A4, when BOTH sites flip.
        assert_cast_equiv("b as String", "(String) b");
    }

    #[test]
    fn c_style_cast_custom_type_prescan() {
        // Custom types: the pre-scan must collect `type MyNum` declarations.
        let src = "type MyNum : Int { };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let first = p.parse_top_level().expect("type decl");
        assert!(matches!(first, crate::ast::TopLevel::TypeDef(_)));
        assert!(p.known_types.contains("MyNum"));
    }

    // 2026-09-22 (syntax-cleanup plan): enum variant construction and
    // matching use member access (`Color.RGB(...)`), desugaring to the
    // internal `Enum::Variant` call string the former `::` form produced.

    #[test]
    fn enum_dot_variant_construction_desugars() {
        let src = "enum Color { Red, RGB(Int, Int, Int) } Color.RGB(1, 2, 3)";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let _ = p.parse_top_level().expect("enum decl");
        let e = p.parse_expression().expect("variant construction");
        match e {
            Expr::Call(name, args, _) => {
                assert_eq!(name, "Color::RGB", "internal qualified name");
                assert_eq!(args.len(), 3);
            }
            other => panic!("expected Call, got {other:?}"),
        }
    }

    #[test]
    fn enum_dot_bare_variant_is_zero_arg_call() {
        let src = "enum Color { Red, Green } Color.Red";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let _ = p.parse_top_level().expect("enum decl");
        let e = p.parse_expression().expect("bare variant");
        match e {
            Expr::Call(name, args, _) => {
                assert_eq!(name, "Color::Red");
                assert!(args.is_empty());
            }
            other => panic!("expected Call, got {other:?}"),
        }
    }

    #[test]
    fn enum_dot_variant_pattern_desugars() {
        let src = "enum Color { Red, RGB(Int, Int, Int) } match c { Color.RGB(r, g, b) => r, Color.Red => 0 }";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let _ = p.parse_top_level().expect("enum decl");
        let e = p.parse_expression().expect("match");
        let Expr::Match(_, arms) = e else {
            panic!("expected Match, got {e:?}");
        };
        assert!(matches!(
            &arms[0].pattern,
            crate::ast::Pattern::EnumVariant(n, f) if n == "Color::RGB" && f.len() == 3
        ));
        assert!(matches!(
            &arms[1].pattern,
            crate::ast::Pattern::EnumVariant(n, f) if n == "Color::Red" && f.is_empty()
        ));
    }

    #[test]
    fn qualified_dot_pattern_parses_without_local_enum_decl() {
        // 2026-10-18 (fixture campaign): the dot form must parse when the
        // enum is NOT declared in this file — the importer case. The old
        // known_types gate never contained spliced names, so `Result.Ok(f)`
        // in an importer parsed as Binding and died at "expected FatArrow,
        // found '.'" (qualified patterns were impossible outside the
        // declaring module).
        let src = "match r { Result.Ok(f) => f, Result.Err(e) => 0 }";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let e = p.parse_expression().expect("match");
        let Expr::Match(_, arms) = e else {
            panic!("expected Match, got {e:?}");
        };
        assert!(matches!(
            &arms[0].pattern,
            crate::ast::Pattern::EnumVariant(n, f) if n == "Result::Ok" && f.len() == 1
        ));
        assert!(matches!(
            &arms[1].pattern,
            crate::ast::Pattern::EnumVariant(n, f) if n == "Result::Err" && f.len() == 1
        ));
    }

    #[test]
    fn double_colon_in_pattern_is_still_rejected() {
        // I-5: `::` is a legal EXPRESSION operator (the frame accessor) but never
        // a pattern. The diagnostic keeps the dot-form hint AND says what `::`
        // actually is, so the two uses are not confused; Briev's names remain
        // flat, so `::` is still never a path.
        let src = "match r { Result::Ok(n) => n, _ => 0 }";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p
            .parse_expression()
            .expect_err(":: must be rejected in a pattern");
        let msg = format!("{err:?}");
        assert!(
            msg.contains("not a pattern syntax") && msg.contains("frame accessor"),
            "expected the pattern-position `::` diagnostic, got {msg}"
        );
    }

    #[test]
    fn non_type_dot_member_is_not_enum_variant() {
        // A receiver that is NOT a declared type must stay member access.
        let e = parse_expr("x.field").unwrap();
        assert!(
            matches!(e, Expr::Field(_, ref n) if n == "field"),
            "expected Field access, got {e:?}"
        );
    }

    #[test]
    fn c_style_cast_binds_tighter_than_binary() {
        // (Int) x + 1 must be ((Int) x) + 1 — binary + applies at the outer level.
        let e = parse_expr("(Int) x + 1").unwrap();
        assert!(
            matches!(e, Expr::BinaryOp(BinaryOpKind::Add, _, _)),
            "expected outer Add, got {e:?}"
        );
    }

    #[test]
    fn grouping_still_parses_for_non_type() {
        // A lowercase name is not a known type → grouping, not cast.
        let e = parse_expr("(x) - 1").unwrap();
        assert!(
            matches!(e, Expr::BinaryOp(BinaryOpKind::Sub, _, _)),
            "expected grouping-minus, got {e:?}"
        );
    }

    #[test]
    fn grouping_single_expr_unchanged() {
        let e = parse_expr("(x)").unwrap();
        assert!(matches!(e, Expr::Identifier(ref n) if n == "x"));
    }

    #[test]
    fn tuple_grouping_unchanged() {
        let e = parse_expr("(a, b)").unwrap();
        assert!(matches!(e, Expr::Tuple(ref v) if v.len() == 2));
    }

    #[test]
    fn match_expr_uses_when_guard_and_fat_arrow() {
        let e = parse_expr("match n { _ when n < 0 => -1, 0 => 0, _ => 1 }").unwrap();
        let Expr::Match(scrutinee, arms) = e else {
            panic!("expected Expr::Match");
        };
        assert!(matches!(*scrutinee, Expr::Identifier(ref n) if n == "n"));
        assert_eq!(arms.len(), 3);
        assert!(arms[0].guard.is_some());
        assert!(arms[1].guard.is_none());
    }

    #[test]
    fn match_expr_accepts_semicolon_separators() {
        // 2026-08-06: The `.f` layout pass terminates same-indent match arms
        // with `;`. Canonical comma-separated form and the `.f` form must
        // produce the identical AST.
        let comma = parse_expr("match n { _ when n < 0 => -1, 0 => 0 }").unwrap();
        let semi = parse_expr("match n { _ when n < 0 => -1; 0 => 0; }").unwrap();
        assert_eq!(
            comma, semi,
            "`,` and `;` arm separators must parse identically"
        );
    }

    #[test]
    fn match_expr_single_arm_without_trailing_separator() {
        let e = parse_expr("match n { 0 => 0 }").unwrap();
        let Expr::Match(_, arms) = e else {
            panic!("expected Expr::Match")
        };
        assert_eq!(arms.len(), 1);
    }

    #[test]
    fn match_expr_rejects_if_guard() {
        // 2026-08-06: `if` is not a Briev keyword; guards are `when`. A guard
        // written with `if` must fail to parse, not be silently accepted as an
        // identifier.
        assert!(parse_expr("match n { _ if n < 0 => -1 }").is_err());
    }

    #[test]
    fn lambda_with_match_arrow_hints_at_arrow() {
        // 2026-08-06 (diagnostics): `x => body` is a common lambda spelling —
        // match arms use `=>`; lambda parameters use `->`. At statement level
        // the `=>` is unexpected and the error must hint.
        let src = "node s [true][false] { let f = x => x + 1; term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_program().err().expect("`=>` lambda must fail");
        let msg = format!("{}", err);
        assert!(
            msg.contains("hint: match arms use '=>'; lambda parameters use '->'"),
            "expected the arrow hint, got: {msg}"
        );
    }

    // ── 2026-08-09 (Phase 5): box/spill storage-class spawns ──────────

    #[test]
    fn box_spawn_parses_with_box_storage() {
        let expr = parse_expr("box spawn Counter(5)").unwrap();
        match expr {
            Expr::Spawn {
                type_name,
                args,
                storage,
            } => {
                assert_eq!(type_name, "Counter");
                assert_eq!(args.len(), 1);
                assert_eq!(storage, crate::ast::SpawnStorage::Box);
            }
            other => panic!("expected box spawn, got {other:?}"),
        }
    }

    #[test]
    fn spill_spawn_parses_with_spill_storage() {
        let expr = parse_expr("spill spawn Counter()").unwrap();
        match expr {
            Expr::Spawn {
                type_name,
                args,
                storage,
            } => {
                assert_eq!(type_name, "Counter");
                assert!(args.is_empty());
                assert_eq!(storage, crate::ast::SpawnStorage::Spill);
            }
            other => panic!("expected spill spawn, got {other:?}"),
        }
    }

    #[test]
    fn plain_spawn_stays_pooled() {
        let expr = parse_expr("spawn Counter()").unwrap();
        match expr {
            Expr::Spawn { storage, .. } => {
                assert_eq!(storage, crate::ast::SpawnStorage::Pooled);
            }
            other => panic!("expected spawn, got {other:?}"),
        }
    }

    #[test]
    fn box_without_spawn_is_a_plain_identifier() {
        // Contextual keyword: `box` alone (no `spawn` after) stays an
        // identifier — the compiler backend's own .bv uses `spill` as a
        // register word.
        let expr = parse_expr("box").unwrap();
        assert!(matches!(expr, Expr::Identifier(n) if n == "box"));
        let expr = parse_expr("spill").unwrap();
        assert!(matches!(expr, Expr::Identifier(n) if n == "spill"));
    }

    #[test]
    fn spill_identifier_in_call_position_stays_identifier() {
        // `let box = 5; box` — `box` used as a variable name is untouched.
        let expr = parse_expr("box + 1").unwrap();
        assert!(
            matches!(expr, Expr::BinaryOp(_, l, _) if matches!(l.as_ref(), Expr::Identifier(n) if n == "box"))
        );
    }

    // ── 2026-08-09 (Phase 10): await task ────────────────────────────

    #[test]
    fn await_parses_as_unary() {
        let expr = parse_expr("await t").unwrap();
        assert!(
            matches!(expr, Expr::Await(inner) if matches!(inner.as_ref(), Expr::Identifier(n) if n == "t"))
        );
    }

    #[test]
    fn spawn_defn_parses_as_task() {
        // `spawn compute(21)` — the callee is a defn, not an obj base; the
        // parser produces the same Spawn form (the typechecker classifies it).
        let expr = parse_expr("spawn compute(21)").unwrap();
        match expr {
            Expr::Spawn {
                type_name,
                args,
                storage,
            } => {
                assert_eq!(type_name, "compute");
                assert_eq!(args.len(), 1);
                assert_eq!(storage, crate::ast::SpawnStorage::Pooled);
            }
            other => panic!("expected spawn, got {other:?}"),
        }
    }

    // ── 2026-09-16: universal chaining ─────────────────────────────

    #[test]
    fn chained_plugin_intercept_parses() {
        // `data.serialize!()` — the plugin intercept now carries a receiver.
        let expr = parse_expr("data.serialize!()").unwrap();
        match expr {
            Expr::PluginIntercept { name, receiver, .. } => {
                assert_eq!(name, "serialize");
                assert!(receiver.is_some(), "chained plugin must carry a receiver");
            }
            other => panic!("expected plugin intercept, got {other:?}"),
        }
    }

    #[test]
    fn chained_plugin_intercept_after_method_parses() {
        // `a.b().serialize!(x)` — a full chain ending in a plugin call.
        let expr = parse_expr("a.b().serialize!(x)").unwrap();
        match expr {
            Expr::PluginIntercept {
                name,
                args,
                receiver,
                ..
            } => {
                assert_eq!(name, "serialize");
                assert_eq!(args.len(), 1);
                let recv = receiver.expect("must carry receiver");
                assert!(matches!(recv.as_ref(), Expr::MethodCall(..)));
            }
            other => panic!("expected plugin intercept, got {other:?}"),
        }
    }

    #[test]
    fn bare_plugin_intercept_has_no_receiver() {
        let expr = parse_expr("print!(1)").unwrap();
        match expr {
            Expr::PluginIntercept { name, receiver, .. } => {
                assert_eq!(name, "print");
                assert!(receiver.is_none(), "bare plugin must have no receiver");
            }
            other => panic!("expected plugin intercept, got {other:?}"),
        }
    }

    #[test]
    fn dollar_nav_chain_unifies_under_method_call() {
        // `a.First$()` must produce MethodCall (receiver preserved), not Call.
        let expr = parse_expr("a.First$()").unwrap();
        match expr {
            Expr::MethodCall(recv, name, args, _) => {
                assert_eq!(name, "First$");
                assert!(matches!(recv.as_ref(), Expr::Identifier(n) if n == "a"));
                assert!(args.is_empty());
            }
            other => panic!("expected MethodCall, got {other:?}"),
        }
    }

    #[test]
    fn dollar_nav_chain_continues() {
        // `Tag$("x").First$()` — bare call then chained method.
        let expr = parse_expr("Tag$(\"x\").First$()").unwrap();
        match expr {
            Expr::MethodCall(recv, name, ..) => {
                assert_eq!(name, "First$");
                assert!(matches!(recv.as_ref(), Expr::Call(n, ..) if n == "Tag$"));
            }
            other => panic!("expected MethodCall, got {other:?}"),
        }
    }

    #[test]
    fn shift_inside_args_stays_shift() {
        // `f(x >> y)` — `>>` inside an argument list is a shift.
        let expr = parse_expr("f(x >> y)").unwrap();
        match expr {
            Expr::Call(_, args, _) => {
                assert!(
                    matches!(&args[0], Expr::BinaryOp(crate::ast::BinaryOpKind::Shr, ..)),
                    "x >> y must stay a shift, got {:?}",
                    args[0]
                );
            }
            other => panic!("expected call, got {other:?}"),
        }
    }

    #[test]
    fn shift_ident_receiver_stays_shift() {
        // `m >> b` must be bitwise shift.
        let expr = parse_expr("m >> b").unwrap();
        assert!(
            matches!(expr, Expr::BinaryOp(crate::ast::BinaryOpKind::Shr, ..)),
            "m >> b must be a shift, got {expr:?}"
        );
    }

    #[test]
    fn shift_call_receiver_stays_shift() {
        // `f() >> n` — a bare call receiver stays shift.
        let expr = parse_expr("f() >> n").unwrap();
        assert!(
            matches!(expr, Expr::BinaryOp(crate::ast::BinaryOpKind::Shr, ..)),
            "f() >> n must be a shift, got {expr:?}"
        );
    }

    #[test]
    fn shift_method_call_receiver_stays_shift() {
        // `a.b() >> n` — the former chain-capture form is now a plain shift.
        let expr = parse_expr("a.b() >> n").unwrap();
        match expr {
            Expr::BinaryOp(crate::ast::BinaryOpKind::Shr, l, r) => {
                assert!(matches!(l.as_ref(), Expr::MethodCall(..)));
                assert!(matches!(r.as_ref(), Expr::Identifier(n) if n == "n"));
            }
            other => panic!("expected shift, got {other:?}"),
        }
    }

    #[test]
    fn it_places_receiver_at_placeholder() {
        // a.f(x, it) = f(x, a) — function-style call, receiver last.
        match parse_expr("a.f(1, it)").unwrap() {
            Expr::Call(name, args, _) => {
                assert_eq!(name, "f");
                assert!(matches!(&args[0], Expr::Decimal(1)));
                assert!(matches!(&args[1], Expr::Identifier(r) if r == "a"));
            }
            other => panic!("expected plain call, got {other:?}"),
        }
        // a.f(it) = a.f() — receiver stays argument 0.
        match parse_expr("a.f(it)").unwrap() {
            Expr::MethodCall(recv, name, args, _) => {
                assert_eq!(name, "f");
                assert!(args.is_empty(), "the placeholder is consumed: {args:?}");
                assert!(matches!(recv.as_ref(), Expr::Identifier(r) if r == "a"));
            }
            other => panic!("expected method call, got {other:?}"),
        }
        // Intrinsic form: a.Add#(1, it) = Add#(1, a).
        assert!(matches!(
            parse_expr("a.Add#(1, it)").unwrap(),
            Expr::Call(name, args, _) if name == "Add#" && args.len() == 2
        ));
    }

    #[test]
    fn it_appears_at_most_once() {
        let err = parse_expr("a.f(it, it)").unwrap_err().to_string();
        assert!(err.contains("at most once"), "got: {err}");
        let err = parse_expr("a.Nav$(it)").unwrap_err().to_string();
        assert!(err.contains("navigation"), "got: {err}");
    }

    #[test]
    fn cast_step_parses() {
        // `value.(Int)` — a chain cast step.
        let expr = parse_expr("value.(Int)").unwrap();
        match expr {
            Expr::Cast(inner, Type::Custom(n)) => {
                assert_eq!(n, "Int");
                assert!(matches!(inner.as_ref(), Expr::Identifier(v) if v == "value"));
            }
            other => panic!("expected cast, got {other:?}"),
        }
    }

    #[test]
    fn cast_step_then_method_parses() {
        // `x.(Int).f()` — method call on the cast value.
        let expr = parse_expr("x.(Int).f()").unwrap();
        match expr {
            Expr::MethodCall(recv, name, args, _) => {
                assert_eq!(name, "f");
                assert!(args.is_empty());
                assert!(matches!(recv.as_ref(), Expr::Cast(_, Type::Custom(n)) if n == "Int"));
            }
            other => panic!("expected MethodCall on cast, got {other:?}"),
        }
    }

    #[test]
    fn dot_identifier_is_field_access() {
        // `.name` must stay field access.
        let expr = parse_expr("a.b.c").unwrap();
        match expr {
            Expr::Field(inner, name) => {
                assert_eq!(name, "c");
                assert!(matches!(inner.as_ref(), Expr::Field(_, n) if n == "b"));
            }
            other => panic!("expected field access, got {other:?}"),
        }
    }

    #[test]
    fn dot_number_is_tuple_access() {
        // `.2` must stay tuple element access.
        let expr = parse_expr("t.2").unwrap();
        match expr {
            Expr::Field(recv, name) => {
                assert_eq!(name, "2");
                assert!(matches!(recv.as_ref(), Expr::Identifier(n) if n == "t"));
            }
            other => panic!("expected tuple field access, got {other:?}"),
        }
    }

    /// 2026-10-05 (Phase 0.6b): a duration unit that lexes as a KEYWORD
    /// (`ms` -> Token::Ms) must still parse as a quantity suffix. Before the
    /// fix `peek_suffix` accepted only identifiers, so `10ms` split into
    /// `Decimal(10)` + `Ms` and failed at the enclosing `)`. The other time
    /// units (s/ns/us/min) lex as contextual identifiers and already worked.
    #[test]
    fn keyword_duration_unit_parses_as_quantity() {
        for (src, want_value, want_unit) in [
            ("10ms", 10.0, "ms"),
            ("3.3Volt", 3.3, "Volt"),
            ("5s", 5.0, "s"),
        ] {
            match parse_expr(src).unwrap() {
                Expr::UnitLiteral { value, unit } => {
                    assert_eq!(unit, want_unit, "unit of `{src}`");
                    assert!((value - want_value).abs() < 1e-12, "value of `{src}`");
                }
                other => panic!("`{src}`: expected UnitLiteral, got {other:?}"),
            }
        }
    }
}
