// ── Parser Shared Utilities ────────────────────────────────────────────
// 2026-07-12: Phase 1.6 — expect, advance, peek, error reporting, span tracking.
// Flat code: each function is max 2 levels of nesting.

use crate::ast::{Annotation, Expr, TopLevel};
use crate::errors::{Span, SyntaxError};
use crate::lexer::Token;
use std::collections::HashSet;

/// 2026-09-22 (order-free-modifiers plan): `<keywords>* <identifier> <name>`.
/// Modifier/strategy keywords compose in any order, then exactly one
/// structural identifier, then the name. This struct carries what
/// `consume_modifier_prefix` collected; the dispatch validates the
/// identifier against the modifier set.
#[derive(Debug, Clone, Default)]
pub struct ModifierPrefix {
    pub annotations: Vec<Annotation>,
    pub is_async: bool,
    pub sync_groups: Option<Vec<String>>,
}

pub struct Parser<'a> {
    pub tokens: Vec<(Token, std::ops::Range<usize>)>,
    pub pos: usize,
    pub source: &'a str,
    pub strict_mode: bool,
    /// 2026-07-24: Pending doc comment to attach to the next definition.
    pub pending_doc: Option<String>,
    /// 2026-07-25: Pending `>` split from `>>` in nested generics.
    /// When the type parser consumes `>>` as a single `>`, it sets this flag
    /// so the next `expect(Gt)` or `eat(Gt)` uses the pending token.
    pub pending_gt: bool,
    /// 2027-01-01 §11.3.1: only this outer delimiter belongs to the pattern.
    /// Drop when expressions take an explicit delimiter context.
    pub(super) pattern_stop: Option<usize>,
    /// 2026-08-04 (Phase 1): names that denote TYPES, pre-scanned from the
    /// token stream. Used to disambiguate the C-style cast `(Type) expr` from
    /// grouping `(expr)` — `(x) - 1` is grouping-minus, `(Int) -1` is a cast.
    /// Mirrors the C typedef-table approach; includes primitives, hashwords,
    /// and in-file `type`/`struct`/`obj`/`enum`/`meld` declaration names.
    pub known_types: HashSet<String>,
    /// 2026-11-08 (attr plan): advisory diagnostics collected during the
    /// parse (unclaimed bare attrs). The compiler surfaces them; the parser
    /// remains error-only.
    pub warnings: Vec<String>,
    /// 2026-09-22 (unified-metaprogramming plan): the most recently parsed
    /// `...name` rest parameter (TypeScript-style), recorded by
    /// `parse_parameter_list`. Compile-time `$defn`/`$txn` paths consume it
    /// into `Definition.variadic_param`; runtime `isr`/`op member` paths
    /// reject it.
    /// 2026-10-13 (typed variadic defn/txn plan): widened to the full
    /// `VariadicParam` — runtime `defn`/`txn` now ACCEPT a typed rest
    /// (`...xs: Int[<=8]`) and specialize it per call-site arity (the
    /// `isr`/`op member` rejection is unchanged).
    pub pending_variadic: Option<crate::ast::VariadicParam>,
    /// 2026-11-10 (fuzz finding, docs/plans/2026-11-10-exhaustive-defect-
    /// campaign.md): parse-step budget. The statement/tail-expression
    /// speculative parse (`parse_block_expr`, `parse_tail_body`) re-parses the
    /// same span on failure, which is exponential in nesting depth for
    /// malformed input (an 88-byte input took ~20 s; the frontend fuzzer
    /// recorded it as a `slow-unit`). The budget is linear in the token count,
    /// so a super-linear parse is rejected with `BacktrackLimit` instead of
    /// hanging. Valid programs use O(tokens) parse calls, far under budget.
    pub steps_remaining: u64,
    /// 2026-11-10 (fuzz finding): current parser recursion depth. Deeply
    /// nested input (e.g. ~1000 unmatched `{`) exhausted the native stack and
    /// ABORTED the compiler (`fatal runtime error: stack overflow`); the work
    /// budget above does not bound depth because each level costs one step.
    /// `enter_parse_depth` enforces `MAX_PARSE_DEPTH` so a crash becomes a
    /// house-style diagnostic. 256 levels is far beyond any real program.
    pub depth: u32,
}

/// 2026-11-10: maximum parser nesting depth (statements + expressions).
/// Chosen to fit the smallest supported thread stack even with debug-build
/// stack frames (~8 KiB/level measured); far beyond any real program.
pub const MAX_PARSE_DEPTH: u32 = 24;

impl<'a> Parser<'a> {
    pub fn new(tokens: Vec<(Token, std::ops::Range<usize>)>, source: &'a str) -> Self {
        let mut p = Parser {
            warnings: Vec::new(),
            known_types: HashSet::new(),
            steps_remaining: 50_000 + (tokens.len() as u64) * 200,
            depth: 0,
            tokens,
            pos: 0,
            source,
            strict_mode: false,
            pending_doc: None,
            pending_gt: false,
            pattern_stop: None,
            pending_variadic: None,
        };
        p.prescan_known_types();
        p
    }

    /// 2026-11-10: charge one parse step against the backtracking budget. See
    /// `steps_remaining`. Returns a house-style diagnostic when exhausted.
    pub fn charge_parse_step(&mut self) -> Result<(), crate::errors::SyntaxError> {
        if self.steps_remaining == 0 {
            let span = self.current_span();
            return Err(crate::errors::SyntaxError::BacktrackLimit { span });
        }
        self.steps_remaining -= 1;
        Ok(())
    }

    /// 2026-11-10: charge one nesting level. Pairs with a decrement in the
    /// caller (`parse_statement`/`parse_expression` wrappers). See `depth`.
    pub fn enter_parse_depth(&mut self) -> Result<(), crate::errors::SyntaxError> {
        if self.depth >= MAX_PARSE_DEPTH {
            let span = self.current_span();
            return Err(crate::errors::SyntaxError::BacktrackLimit { span });
        }
        self.depth += 1;
        Ok(())
    }

    /// 2026-08-04 (Phase 1): collect type names from the token stream for the
    /// C-style cast disambiguation. Primitives + hashwords (`Int`, `String`)
    /// are always types; `type`/`struct`/`obj`/`enum`/`meld` declaration names
    /// are collected from their declaration sites. Cheap, single pass.
    fn prescan_known_types(&mut self) {
        for name in [
            "Int", "UInt", "Float", "Float32", "F32", "Float64", "F64", "Double", "String", "Bool",
            "Void", "Char", "Blob", "Bit", "bits", "Ptr",
        ] {
            self.known_types.insert(name.to_string());
        }
        let toks = &self.tokens;
        let mut i = 0;
        while i < toks.len() {
            let is_decl = matches!(
                toks[i].0,
                Token::Type | Token::Struct | Token::Obj | Token::Enum | Token::Meld
            );
            if is_decl {
                if let Some((Token::Identifier(name), _)) = toks.get(i + 1) {
                    self.known_types.insert(name.clone());
                }
                i += 2;
                continue;
            }
            // Hashword categories are types: `Int`, `String`, `String<UTF8>`.
            if let Token::Identifier(name) = &toks[i].0 {
                if name.starts_with('#') {
                    self.known_types.insert(name.clone());
                }
            }
            i += 1;
        }
    }

    pub fn with_strict_mode(mut self, mode: bool) -> Self {
        self.strict_mode = mode;
        self
    }

    /// Peek at the current token without consuming it.
    pub fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos).map(|(t, _)| t)
    }

    /// Consume a run of modifier/strategy keywords in ANY order and return
    /// what was seen. Stops at the first non-modifier token (the structural
    /// identifier). Duplicate modifiers are a hard error. `bootstrap` is a
    /// FIXED compound (`bootstrap node`) and is NOT consumed here.
    /// 2026-10-01 (D14 remainder): the D14 shape-modifier vocabulary —
    /// contextual identifiers that head a `<...>` payload in a
    /// declaration prefix.
    fn is_shape_modifier(s: &str) -> bool {
        matches!(
            s,
            "stage" | "tile" | "split" | "unroll" | "vector" | "swizzle" | "fragment"
        )
    }

    /// Consume `<keyword><payload>` in a modifier run and record it.
    fn consume_shape_modifier(
        &mut self,
        prefix: &mut ModifierPrefix,
        keyword: &str,
    ) -> Result<(), SyntaxError> {
        self.pos += 1;
        let value = self.parse_shape_modifier_payload(keyword)?;
        self.record_shape_modifier(prefix, keyword, Some(value))
    }

    pub fn consume_modifier_prefix(&mut self) -> Result<ModifierPrefix, SyntaxError> {
        let mut prefix = ModifierPrefix::default();
        loop {
            // Data-driven: the annotation-name flavor of each keyword token.
            // `seq`/`pack`/`coll` before a struct/obj are LAYOUT flags the
            // struct/obj parser owns (`seq struct`, `pack seq struct`), so the
            // scanner skips them when the run heads for a struct.
            match self.peek() {
                Some(Token::Seq) if !self.peek_targets_struct_like() => {
                    self.record_annotation(&mut prefix, "seq")?;
                }
                // 2026-11-08 (P1): the numeric ambiguity pair (node/txn).
                // `approx` licenses float reassociation; `exact` pins precise
                // sequential evaluation; the two contradict (checked below).
                Some(Token::Approx) => self.record_numeric_modifier(&mut prefix, "approx")?,
                Some(Token::Exact) => self.record_numeric_modifier(&mut prefix, "exact")?,
                Some(Token::Pack) if !self.peek_targets_struct_like() => {
                    self.record_annotation(&mut prefix, "pack")?;
                }
                Some(Token::Coll) if !self.peek_targets_struct_like() => {
                    self.record_annotation(&mut prefix, "coll")?;
                }
                Some(Token::Accel) => self.record_annotation(&mut prefix, "accel")?,
                // `unbounded` — declare that this loop carries no termination
                // obligation. A WAIVER, not an assertion: the loop may end, and
                // showing that it does is simply not required (SPEC 10.9).
                // Contextual identifier, like `stage` / `irr`, so no lexer token
                // is added and the word stays available as an identifier.
                Some(Token::Identifier(word)) if word == "unbounded" => {
                    self.pos += 1;
                    prefix.annotations.push(Annotation {
                        name: "unbounded".to_string(),
                        value: None,
                    });
                    // Optional `until [C]`: the declared exit. When present the
                    // exit path owes `C && I => post`; when absent the loop
                    // exits only externally or via `halt`.
                    if self.eat_identifier("until") {
                        self.expect(Token::LBracket)?;
                        let condition = self.parse_expression()?;
                        self.expect(Token::RBracket)?;
                        prefix.annotations.push(Annotation {
                            name: "until".to_string(),
                            value: Some(condition),
                        });
                    }
                }
                // `checkfree` — promise that EVERY subscript in this defn's body
                // is statically in-bounds (SPEC §15.4a). An OBLIGATION, not a
                // hint: the typechecker rejects any subscript it cannot prove
                // from the facts that dominate it. Contextual identifier, like
                // `unbounded`, so no lexer token is added.
                Some(Token::Identifier(word)) if word == "checkfree" => {
                    self.pos += 1;
                    prefix.annotations.push(Annotation {
                        name: "checkfree".to_string(),
                        value: None,
                    });
                }
                // 2026-12-06 (typed-asm plan B5b/D3): `frame` — this defn moves
                // the stack pointer and restores it from the value captured at
                // entry. An OBLIGATION, not a hint: writing `sp` outside a
                // `frame defn` is a compile error, and inside one the restore
                // is checked. Contextual identifier, like `checkfree`.
                Some(Token::Identifier(word)) if word == "frame" => {
                    self.pos += 1;
                    prefix.annotations.push(Annotation {
                        name: "frame".to_string(),
                        value: None,
                    });
                }
                Some(Token::Out) => self.record_annotation(&mut prefix, "out")?,
                Some(Token::Mem) => self.record_annotation(&mut prefix, "mem")?,
                Some(Token::Reg) => self.record_annotation(&mut prefix, "reg")?,
                Some(Token::Vol) => self.record_annotation(&mut prefix, "vol")?,
                Some(Token::Async) => {
                    if prefix.is_async {
                        return Err(self.dup_modifier("async"));
                    }
                    self.pos += 1;
                    prefix.is_async = true;
                }
                Some(Token::Sync) => {
                    // `sync<group>` — the group barrier classifier.
                    // Parameterized (SPEC §12.1); validated by the dispatcher.
                    if prefix.sync_groups.is_some() {
                        return Err(self.dup_modifier("sync"));
                    }
                    self.pos += 1;
                    prefix.sync_groups = Some(self.parse_sync_groups()?);
                }
                Some(Token::Identifier(s))
                    if (s == "state" || s == "plain")
                        && matches!(
                            self.tokens.get(self.pos + 1).map(|(t, _)| t),
                            Some(Token::Let)
                        ) =>
                {
                    // 2026-10-17 (plain storage, SPEC §8.1): `state let` /
                    // `plain let` — checked storage-class assertions. A bare
                    // top-level let is INFERRED (proof surface => state, else
                    // plain); these declare the category and the compiler
                    // checks the declaration against the inference (a
                    // contradiction is an error). Contextual identifiers,
                    // not reserved tokens: the arm only fires when directly
                    // followed by `let` in a declaration prefix, so a
                    // variable named `state` or `plain` is unaffected. The
                    // check itself lives in analysis::storage_class (it needs
                    // the whole resolved unit); the annotation rides the
                    // existing let-modifiers plumbing.
                    let keyword = s.clone();
                    if prefix.annotations.iter().any(|a| a.name == keyword) {
                        return Err(self.dup_modifier(&keyword));
                    }
                    if prefix
                        .annotations
                        .iter()
                        .any(|a| a.name == "state" || a.name == "plain")
                    {
                        return Err(self.dup_modifier("state/plain"));
                    }
                    self.record_annotation(&mut prefix, &keyword)?;
                }
                Some(Token::Identifier(s))
                    if (s == "net" || s == "stdnet")
                        && matches!(
                            self.tokens.get(self.pos + 1).map(|(t, _)| t),
                            Some(Token::Lt)
                        ) =>
                {
                    // 2026-09-25 (E14b-7, rail-membership plan): `net<name>`
                    // / `stdnet<name>` — the supply-net strategy keywords.
                    // Contextual identifiers, not reserved tokens: the arm
                    // only fires when directly followed by `<` in a
                    // declaration prefix, where no comparison syntax can
                    // occur. Payload is a canonical identifier string
                    // ("NAME" or "pin:NAME,pin:NAME") carried as the
                    // annotation value; the analysis splits it — the
                    // compiler never reads the name as physics (Rule 15).
                    let keyword = s.clone();
                    if prefix.annotations.iter().any(|a| a.name == keyword) {
                        return Err(self.dup_modifier(&keyword));
                    }
                    self.pos += 1;
                    let payload = self.parse_net_modifier_payload(&keyword)?;
                    prefix.annotations.push(Annotation {
                        name: keyword,
                        value: Some(Expr::Quoted(payload.into_bytes())),
                    });
                }
                Some(Token::Identifier(s)) if s == "on" && self.prefix_is_thread_pin() => {
                    // 2026-11-15 (thread-assignment plan): `on thread <N>` /
                    // `on thread any` — the CPU-affinity ambiguity keyword.
                    // It selects WHERE a node fires, never whether it may fire
                    // concurrently (that stays `async`/`sync<group>`, Rule 22).
                    self.consume_thread_pin(&mut prefix)?;
                }
                Some(Token::Identifier(s))
                    if Self::is_shape_modifier(s)
                        && matches!(
                            self.tokens.get(self.pos + 1).map(|(t, _)| t),
                            Some(Token::Lt)
                        ) =>
                {
                    let keyword = s.clone();
                    // 2026-09-30 (gpu-syntax-decision-record D1/D14): shape
                    // declarations — contextual identifiers with a `<...>`
                    // payload, legal on node/txn only (validated by the
                    // dispatcher). 2026-10-01 (D14 remainder): the full D14
                    // vocabulary (see `is_shape_modifier`). Recorded as an
                    // annotation; the backend consumes it as an ambiguity
                    // override of the cost model (D2). Whether a lane HONORS
                    // a declaration is the dispatcher's decision — an
                    // unimplemented one errors loudly there, never silently.
                    self.consume_shape_modifier(&mut prefix, &keyword)?;
                }
                Some(Token::Identifier(s)) if s == "irr" => {
                    // 2026-09-30 (D29): `irr` — the site-local silencer for
                    // declared-size alignment warnings. Payload-less; warnings
                    // only, never errors (D29). Recorded as a value-less
                    // annotation; the size checks consult it per node.
                    self.pos += 1;
                    self.record_shape_modifier(&mut prefix, "irr", None)?;
                }
                _ => break,
            }
        }
        Ok(prefix)
    }

    /// 2026-11-15 (thread-assignment plan): consume `on thread <N>` /
    /// `on thread any` into a `thread` annotation. Contextual identifiers, not
    /// reserved tokens — the arm fires only for `on` directly followed by
    /// `thread` in a declaration prefix, so identifiers named `on`/`thread`
    /// stay usable. Payload forms:
    ///   `on thread 0`   -> Annotation{name:"thread", value:Some(Decimal(0))}
    ///   `on thread any` -> Annotation{name:"thread", value:None}
    fn consume_thread_pin(&mut self, prefix: &mut ModifierPrefix) -> Result<(), SyntaxError> {
        self.pos += 2; // consume `on thread`
        let value = self.parse_thread_pin_payload()?;
        self.record_annotation_value(prefix, "thread", value)
    }

    /// 2026-11-15 (thread-assignment plan): does the token stream at the
    /// current position spell `on thread`? Keeps `on` and `thread` as
    /// contextual identifiers rather than reserved tokens.
    fn prefix_is_thread_pin(&self) -> bool {
        matches!(
            self.tokens.get(self.pos + 1).map(|(t, _)| t),
            Some(Token::Identifier(w)) if w == "thread"
        )
    }

    /// `on thread <N>` payload — a non-negative integer thread index, or the
    /// bare `any` keyword meaning "compiler's choice". Returns the annotation
    /// value: `Some(Decimal(n))` for a pin, `None` for `any`.
    fn parse_thread_pin_payload(&mut self) -> Result<Option<Expr>, SyntaxError> {
        match self.peek() {
            Some(Token::Identifier(w)) if w == "any" => {
                self.pos += 1;
                Ok(None)
            }
            Some(Token::Integer(n)) => {
                let n = *n;
                self.pos += 1;
                Ok(Some(Expr::Decimal(n)))
            }
            _ => Err(SyntaxError::InvalidStatement {
                reason: "`on thread` expects a thread index (`on thread 0`) or \
                         `any` (`on thread any`)"
                    .to_string(),
                span: self.current_span(),
            }),
        }
    }

    /// Record an annotation carrying an optional value, erroring on a
    /// duplicate modifier of the same name.
    fn record_annotation_value(
        &mut self,
        prefix: &mut ModifierPrefix,
        name: &str,
        value: Option<Expr>,
    ) -> Result<(), SyntaxError> {
        if prefix.annotations.iter().any(|a| a.name == name) {
            return Err(self.dup_modifier(name));
        }
        prefix.annotations.push(Annotation {
            name: name.to_string(),
            value,
        });
        Ok(())
    }

    /// 2026-09-30 (D1/D14/D29): record one shape declaration or the
    /// payload-less `irr` silencer — duplicates are an error.
    fn record_shape_modifier(
        &mut self,
        prefix: &mut ModifierPrefix,
        keyword: &str,
        value: Option<Expr>,
    ) -> Result<(), SyntaxError> {
        if prefix.annotations.iter().any(|a| a.name == keyword) {
            return Err(self.dup_modifier(keyword));
        }
        prefix.annotations.push(Annotation {
            name: keyword.to_string(),
            value,
        });
        Ok(())
    }

    /// `stage<N>` / `tile<M,N>` — integer shape parameters.
    fn parse_shape_modifier_payload(&mut self, keyword: &str) -> Result<Expr, SyntaxError> {
        let start_span = self.current_span();
        self.expect(Token::Lt)?;
        let mut nums: Vec<Expr> = Vec::new();
        loop {
            match self.peek() {
                Some(Token::Integer(n)) => {
                    let n = *n;
                    self.pos += 1;
                    nums.push(Expr::Decimal(n));
                }
                _ => {
                    return Err(SyntaxError::InvalidStatement {
                        reason: format!("`{keyword}<...>` expects integer shape parameters"),
                        span: self.current_span(),
                    });
                }
            }
            if !self.eat(&Token::Comma) {
                break;
            }
        }
        self.expect(Token::Gt)?;
        // 2026-10-01 (D14 remainder): `tile<M,N>` carries 2 parameters,
        // `fragment<m,n,k>` carries 3 (the mma atom shape), every other
        // shape name carries 1.
        let want = match keyword {
            "tile" => 2,
            "fragment" => 3,
            _ => 1,
        };
        if nums.len() != want {
            return Err(SyntaxError::InvalidStatement {
                reason: format!(
                    "`{keyword}<...>` expects {want} integer(s), got {}",
                    nums.len()
                ),
                span: start_span,
            });
        }
        Ok(if nums.len() == 1 {
            nums.pop().unwrap()
        } else {
            Expr::Tuple(nums)
        })
    }

    /// Consume the current modifier token and record its annotation, or error
    /// on a duplicate.
    fn record_annotation(
        &mut self,
        prefix: &mut ModifierPrefix,
        name: &str,
    ) -> Result<(), SyntaxError> {
        self.pos += 1;
        if prefix.annotations.iter().any(|a| a.name == name) {
            return Err(self.dup_modifier(name));
        }
        prefix.annotations.push(Annotation {
            name: name.to_string(),
            value: None,
        });
        Ok(())
    }

    /// 2026-11-08 (P1): the numeric ambiguity pair — `approx` and `exact`
    /// contradict; any order is rejected (the default is already precise, so
    /// there is nothing for the pair to negotiate).
    fn record_numeric_modifier(
        &mut self,
        prefix: &mut ModifierPrefix,
        name: &str,
    ) -> Result<(), SyntaxError> {
        let other = if name == "approx" { "exact" } else { "approx" };
        if prefix.annotations.iter().any(|a| a.name == other) {
            return Err(self.dup_modifier(&format!("{name}/{other} (contradiction)")));
        }
        self.record_annotation(prefix, name)
    }

    /// `sync<group>` — parse the comma-separated domain list (SPEC §12.1).
    fn parse_sync_groups(&mut self) -> Result<Vec<String>, SyntaxError> {
        if self.eat(&Token::Lt) {
            let mut names = Vec::new();
            loop {
                names.push(self.expect_identifier()?);
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
            self.expect(Token::Gt)?;
            Ok(names)
        } else {
            Ok(vec![])
        }
    }

    /// 2026-09-25 (E14b-7): the payload of `net<...>` / `stdnet<...>` —
    /// either one bare net name (`<v3_3>`, `<VBUS>`) or a comma list of
    /// pin-qualified names (`<in: VBUS, vout: V3V3>`). Canonicalized to
    /// "NAME" or "pin:NAME,..." (identifiers cannot contain the
    /// separators, so the analysis split is unambiguous).
    fn parse_net_modifier_payload(&mut self, keyword: &str) -> Result<String, SyntaxError> {
        self.expect(Token::Lt)?;
        let mut parts: Vec<String> = Vec::new();
        loop {
            let first = self.expect_identifier()?;
            if self.eat(&Token::Colon) {
                let name = self.expect_identifier()?;
                parts.push(format!("{first}:{name}"));
            } else {
                parts.push(first);
            }
            if !self.eat(&Token::Comma) {
                break;
            }
        }
        self.expect(Token::Gt)?;
        if parts.is_empty() {
            return self.error_at_current(&format!(
                "`{keyword}<>` names nothing — give a net name (`{keyword}<VBUS>`) or \
                 pin-qualified names (`{keyword}<in: VBUS, vout: V3V3>`)"
            ));
        }
        Ok(parts.join(","))
    }

    /// True when the current `seq`/`pack`/`coll` modifier is heading for a
    /// struct/obj (a layout flag the struct parser owns) rather than a
    /// node/txn/let/defn. Lookahead over the modifier run to the first
    /// structural identifier.
    fn peek_targets_struct_like(&self) -> bool {
        let mut i = self.pos;
        while let Some((t, _)) = self.tokens.get(i) {
            if Self::is_modifier_token_after(t) {
                i += 1;
            } else if matches!(t, Token::Sync) {
                i = Self::skip_sync_groups(i, &self.tokens);
            } else {
                return matches!(t, Token::Struct | Token::Obj | Token::Union | Token::Type);
            }
        }
        false
    }

    /// True when the token is a bare modifier keyword (no parameter). `sync`
    /// is parameterized (`sync<g>`) and handled separately.
    fn is_modifier_token_after(t: &Token) -> bool {
        matches!(
            t,
            Token::Seq
                | Token::Pack
                | Token::Coll
                | Token::Accel
                | Token::Async
                | Token::Out
                | Token::Mem
                | Token::Reg
                | Token::Vol
        )
    }

    /// Skip a `sync<g>` parameter list, returning the index after the `>`.
    fn skip_sync_groups(mut i: usize, tokens: &[(Token, std::ops::Range<usize>)]) -> usize {
        i += 1; // sync
        if tokens.get(i).is_some_and(|(t, _)| matches!(t, Token::Lt)) {
            i += 1;
            while let Some((t, _)) = tokens.get(i) {
                if matches!(t, Token::Identifier(_) | Token::Comma) {
                    i += 1;
                } else {
                    break;
                }
            }
            if tokens.get(i).is_some_and(|(t, _)| matches!(t, Token::Gt)) {
                i += 1;
            }
        }
        i
    }

    /// 2026-09-22 (order-free-modifiers plan): true when the modifier run at
    /// the current position is heading for a `let` (the statement-level let
    /// modifiers). The statement parser only routes vol/out/mem/reg here when
    /// the run terminates at `let`.
    pub(crate) fn peek_targets_let(&self) -> bool {
        let mut i = self.pos;
        while let Some((t, _)) = self.tokens.get(i) {
            match t {
                Token::Mem | Token::Reg | Token::Vol | Token::Out => i += 1,
                _ => return matches!(t, Token::Let),
            }
        }
        false
    }

    pub(super) fn dup_modifier(&self, name: &str) -> SyntaxError {
        SyntaxError::UnexpectedToken {
            expected: format!("a structural identifier after modifiers (duplicate '{name}')"),
            found: format!(
                "{}",
                self.peek()
                    .map(|t| format!("{t}"))
                    .unwrap_or_else(|| "EOF".into())
            ),
            span: self.current_span(),
        }
    }

    /// Peek at the token after the current one without consuming anything.
    /// Used for lookahead disambiguation (e.g. `Int[8]` array vs `Int [pre]`
    /// contract after a return type).
    pub fn peek_next(&self) -> Option<&Token> {
        self.tokens.get(self.pos + 1).map(|(t, _)| t)
    }

    /// 2026-09-16: true when the token after the current one is an identifier.
    /// Used by the chain-capture/back-reference postfix disambiguation.
    pub fn peek_next_is_identifier(&self) -> bool {
        self.tokens
            .get(self.pos + 1)
            .is_some_and(|(t, _)| matches!(t, Token::Identifier(_)))
    }

    /// 2026-08-05 (Phase 3): `optional frgn` — true when the current token is
    /// the identifier `optional` and the following token is the `frgn` keyword.
    pub fn peek_next_is_frgn(&self) -> bool {
        matches!(self.peek_next(), Some(Token::Frgn))
    }

    /// 2026-08-05 (Phase 3): true when the current token is a canonical
    /// duration unit — the `cyc`/`ms` tokens or the contextual identifiers
    /// `cyc`, `ns`, `ms`, `s`, `min` (SPEC §16.1).
    pub fn lookahead_is_duration_unit(&self) -> bool {
        match self.peek() {
            Some(Token::Cyc) | Some(Token::Ms) => true,
            Some(Token::Identifier(u)) => {
                matches!(u.as_str(), "cyc" | "ns" | "ms" | "s" | "min")
            }
            _ => false,
        }
    }

    /// Peek at the current token and its span.
    pub fn peek_with_span(&self) -> Option<(&Token, &std::ops::Range<usize>)> {
        self.tokens.get(self.pos).map(|(t, s)| (t, s))
    }

    /// Check if the current token matches a specific kind.
    pub fn check(&self, kind: &Token) -> bool {
        self.peek().map_or(false, |t| {
            std::mem::discriminant(t) == std::mem::discriminant(kind)
        })
    }

    /// Expect a specific token, consume it, or return an error.
    pub fn expect(&mut self, kind: Token) -> Result<(), SyntaxError> {
        // 2026-07-25: Check for pending `>` from `>>` splitting in nested generics.
        if matches!(kind, Token::Gt) && self.pending_gt {
            self.pending_gt = false;
            return Ok(());
        }
        let (cur, span) = self
            .peek_with_span()
            .ok_or_else(|| SyntaxError::UnexpectedEOF {
                expected: format!("{:?}", kind),
                span: self.eof_span(),
            })?;
        if std::mem::discriminant(cur) == std::mem::discriminant(&kind) {
            self.pos += 1;
            Ok(())
        } else {
            // 2026-08-06 (diagnostics): `x => body` is a common lambda spelling
            // mistake — match arms use `=>`, lambda parameters use `->`.
            let mut found = format!("{}", cur);
            if matches!(kind, Token::Semicolon) && matches!(cur, Token::FatArrow) {
                found = format!(
                    "{} (hint: match arms use '=>'; lambda parameters use '->', e.g. `x -> body`)",
                    found
                );
            }
            Err(SyntaxError::UnexpectedToken {
                expected: format!("{:?}", kind),
                found,
                span: self.make_span(span.clone()),
            })
        }
    }

    /// 2026-07-24: Take the pending doc comment and return it, clearing the buffer.
    pub fn take_doc(&mut self) -> Option<String> {
        self.pending_doc.take()
    }

    /// 2026-07-24: Set the pending doc comment from a DocComment token.
    pub fn set_doc(&mut self, text: String) {
        self.pending_doc = Some(text);
    }

    /// Advance past the current token and return it.
    pub fn advance(&mut self) -> Option<(Token, std::ops::Range<usize>)> {
        let tok = self.tokens.get(self.pos).cloned();
        self.pos += 1;
        tok
    }

    /// 2026-09-21: Return the source text of the current token and advance.
    /// Used by raw-body parsers (bad fn) to accumulate verbatim text.
    pub fn token_text(&mut self) -> String {
        if let Some((tok, range)) = self.tokens.get(self.pos) {
            let text = self.source[range.clone()].to_string();
            self.pos += 1;
            text
        } else {
            String::new()
        }
    }

    /// Get the current token as an identifier string, or error.
    /// 2026-07-14: Also accepts keyword tokens that are commonly used as
    /// identifiers (reg, op, bank, asm, stage, cell, etc.).
    pub fn expect_identifier(&mut self) -> Result<String, SyntaxError> {
        match self.advance() {
            Some((Token::Identifier(name), _)) => Ok(name),
            Some((tok, span)) => {
                // 2026-08-22 (spec-conformance Phase 2; updated #306):
                // removed forms (`meld`) and truly reserved words (`sed`,
                // `pvt`) are rejected with their own messages. Contextual
                // `spec` and `reg` flow through keyword_as_identifier below
                // when the grammar unambiguously asks for a name.
                if let Some(msg) = Self::removed_word_message(&tok) {
                    return Err(SyntaxError::InvalidStatement {
                        reason: msg.to_string(),
                        span: self.make_span(span),
                    });
                }
                if let Some(name) = self.keyword_as_identifier(&tok) {
                    Ok(name)
                } else if let Some(kw) = Self::reserved_keyword_name(&tok) {
                    // 2026-08-17: a RESERVED keyword (modifier/strategy word
                    // like `out`, `vol`, `seq`) cannot be an identifier here —
                    // say so specifically instead of the generic "expected
                    // identifier, found 'out'".
                    Err(SyntaxError::ReservedKeyword {
                        keyword: kw.to_string(),
                        span: self.make_span(span),
                    })
                } else {
                    Err(SyntaxError::UnexpectedToken {
                        expected: "identifier".into(),
                        found: format!("{}", tok),
                        span: self.make_span(span),
                    })
                }
            }
            None => Err(SyntaxError::UnexpectedEOF {
                expected: "identifier".into(),
                span: self.eof_span(),
            }),
        }
    }

    /// Shortcut: check for Digit
    pub fn expect_integer(&mut self) -> Result<i64, SyntaxError> {
        match self.advance() {
            Some((Token::Integer(n), _)) => Ok(n),
            Some((tok, span)) => Err(SyntaxError::UnexpectedToken {
                expected: "integer".into(),
                found: format!("{}", tok),
                span: self.make_span(span),
            }),
            None => Err(SyntaxError::UnexpectedEOF {
                expected: "integer".into(),
                span: self.eof_span(),
            }),
        }
    }

    /// Get the current token as a string literal, or error.
    pub fn expect_string(&mut self) -> Result<String, SyntaxError> {
        match self.advance() {
            Some((Token::String(s), _)) => Ok(s),
            Some((tok, span)) => Err(SyntaxError::UnexpectedToken {
                expected: "string literal".into(),
                found: format!("{}", tok),
                span: self.make_span(span),
            }),
            None => Err(SyntaxError::UnexpectedEOF {
                expected: "string literal".into(),
                span: self.eof_span(),
            }),
        }
    }

    /// Check if the current token is any identifier.
    /// 2026-08-01 (C2): for `-> handler(val)` — an identifier arg name.
    pub fn peek_is_identifier(&self) -> bool {
        self.peek()
            .map_or(false, |t| matches!(t, Token::Identifier(_)))
    }

    /// Check if the current token is an identifier with a specific name.
    pub fn check_identifier(&self, name: &str) -> bool {
        self.peek()
            .map_or(false, |t| matches!(t, Token::Identifier(s) if s == name))
    }

    /// 2026-12-18 (#306): true for a metadata clause (`spec <key>:`) but not
    /// for a field/slot named `spec` (`spec: Type`, `spec,` or `spec }`).
    /// Requiring the key+colon shape keeps the struct, object, component and
    /// literal scanners in agreement and preserves shorthand literal fields.
    pub fn at_spec_metadata_clause(&self) -> bool {
        if !matches!(self.peek(), Some(Token::Spec)) {
            return false;
        }
        let key = matches!(
            self.peek_next(),
            Some(Token::Identifier(_) | Token::Spec | Token::Reg)
        );
        let colon = matches!(
            self.tokens.get(self.pos + 2).map(|(token, _)| token),
            Some(Token::Colon)
        );
        key && colon
    }

    /// Is the current token an identifier whose text is exactly `text`?
    ///
    /// 2026-11-16: `#` lexes as `Identifier("#")`, so recognising a removed
    /// `#`-directive needs a text match rather than a token variant.
    pub fn peek_identifier_text(&self, text: &str) -> bool {
        matches!(self.peek(), Some(Token::Identifier(s)) if s == text)
    }

    /// Look past the `#` identifier for the removed `#!exit` directive, so the
    /// diagnostic only fires for that directive and not for every stray `#`.
    ///
    /// `#!exit` lexes as `Identifier("#")`, `Not`, `Identifier("exit")` — the
    /// bang is its own token, not part of the word.
    pub fn next_is_exit_directive(&self) -> bool {
        matches!(
            self.tokens.get(self.pos + 1).map(|(t, _)| t),
            Some(Token::Not)
        ) && matches!(
            self.tokens.get(self.pos + 2).map(|(t, _)| t),
            Some(Token::Identifier(s)) if s == "exit"
        )
    }

    /// Check if the token AFTER the current one is an identifier with a
    /// specific name (the `bootstrap bad` disambiguation).
    pub fn lookahead_is_identifier(&self, name: &str) -> bool {
        self.tokens.get(self.pos + 1).map_or(
            false,
            |(t, _)| matches!(t, Token::Identifier(s) if s == name),
        )
    }

    /// Consume a specific identifier if present.
    pub fn eat_identifier(&mut self, name: &str) -> bool {
        if self.check_identifier(name) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    /// Consume a token if it matches, without error.
    pub fn eat(&mut self, kind: &Token) -> bool {
        if self.pattern_stop == Some(self.pos) {
            return false;
        }
        // 2026-07-25: Check for pending `>` from `>>` splitting in nested generics.
        if matches!(kind, Token::Gt) && self.pending_gt {
            self.pending_gt = false;
            return true;
        }
        if self.check(kind) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    /// Consume the OPTIONAL `;` that may terminate a `}`-closing body.
    ///
    /// 2026-12-09 (SPEC §5.3 body termination): `}` and `};` are equivalent
    /// after every body — a statement body (`when`, `hold`, `foreach`, `sync`,
    /// `defer`, `mutex`, a bare block) and an item body (`defn`, `txn`, `node`,
    /// `type`, `init`, …). The `}` alone is a complete terminator because the
    /// brace cannot be continued by anything that belongs to the construct;
    /// the `;` is a redundant, accepted separator. Nothing is parsed from the
    /// `;`, so both spellings produce the same AST — no analysis or codegen
    /// path may depend on which was written.
    ///
    /// Use this at EVERY body-closing terminator. `expect(Token::Semicolon)`
    /// after a `}` is the asymmetry this helper removes: it made `when c { … }`
    /// an error while `foreach x in xs { … }` was fine.
    pub fn eat_body_terminator(&mut self) -> bool {
        self.eat(&Token::Semicolon)
    }

    /// 2026-07-25: Consume `>` or `>>` as a type close bracket.
    /// `>>` in nested generics like `Foo<Bar<Int>>` is lexed as a single Shr token.
    /// This method consumes it as one `>` and sets pending_gt for the second.
    pub fn eat_type_close(&mut self) -> bool {
        if self.eat(&Token::Gt) {
            return true;
        }
        if self.eat(&Token::Shr) {
            self.pending_gt = true;
            return true;
        }
        false
    }

    /// 2026-12-19 (#289): True source position at end of input.
    ///
    /// The token stream has no synthetic EOF token, so `expect`-style helpers
    /// used to fall back to `Span::dummy()` once it was exhausted and every
    /// end-of-file syntax error rendered as `0:0`. Derive the EOF position
    /// from the source at this single shared origin instead. Undo: only if the
    /// lexer starts emitting an explicit EOF token carrying its own span.
    pub fn eof_span(&self) -> Span {
        let offset = self.source.len();
        let (line, column) = crate::lexer::source_position(self.source, offset);
        Span::new(offset, offset, line, column)
    }

    /// 2026-12-19 (#289): Current token span, or the true EOF position when
    /// the parser has consumed the whole token stream. This replaces the
    /// scattered `peek_with_span(...).unwrap_or(Span::dummy())` pattern so a
    /// later fallback cannot silently reintroduce `0:0` diagnostics.
    pub fn current_span(&self) -> Span {
        self.peek_with_span()
            .map(|(_, range)| self.make_span(range.clone()))
            .unwrap_or_else(|| self.eof_span())
    }

    /// Create a Span from a logos byte range.
    pub fn make_span(&self, range: std::ops::Range<usize>) -> Span {
        let start = range.start.min(self.source.len());
        let end = range.end.min(self.source.len());
        let (line, column) = crate::lexer::source_position(self.source, start);
        Span::new(start, end, line, column)
    }

    /// Report an error at the current position.
    pub fn error_at_current<T>(&self, msg: &str) -> Result<T, SyntaxError> {
        Err(SyntaxError::InvalidExpression {
            reason: msg.to_string(),
            span: self.current_span(),
        })
    }

    /// 2026-08-22 (spec-conformance plan Phase 2): an unrecognized
    /// declaration word at top level or statement head (SPEC §4.1: a wrong
    /// keyword spelling gives a suggested correction). A canonical keyword
    /// in the WRONG POSITION is not a spelling problem — say so instead of
    /// suggesting the word to itself (`endprogram` at top level).
    pub fn error_unknown_item<T>(&self, name: &str, position: &str) -> Result<T, SyntaxError> {
        static VOCAB: std::sync::OnceLock<crate::vocab::LanguageVocab> = std::sync::OnceLock::new();
        let vocab = VOCAB.get_or_init(crate::vocab::LanguageVocab::canonical);
        let reason = if vocab.is_removed_keyword(name) {
            // 2026-11-16 (D1, removed-surface gate): a name the vocab
            // records as removed gets its own diagnostic path — the
            // `#!exit` pattern generalised. The message names the keyword,
            // says it is gone, and points at what replaced it.
            format!(
                "'{name}' was removed from Briev — it is no longer part of the \
                 language. Check `spec/SPEC.md` for what replaced it; the \
                 vocabulary (`src/vocab.rs`) records the removal so the \
                 compiler can say so instead of silently mis-parsing."
            )
        } else if vocab.is_canonical_keyword(name) {
            format!(
                "'{name}' is not valid at this position ({position}) — check the \
                 surrounding syntax"
            )
        } else {
            match crate::vocab::keyword_hint(vocab, name) {
                Some(hint) => format!("unknown {position} '{name}' — {hint}"),
                None => format!("unknown {position} '{name}'"),
            }
        };
        self.error_at_current(&reason)
    }

    /// Report an error at a specific span.
    pub fn error_at<T>(&self, msg: &str, span: Span) -> Result<T, SyntaxError> {
        Err(SyntaxError::InvalidExpression {
            reason: msg.to_string(),
            span,
        })
    }

    /// 2026-08-05 (normative spec Phase 0): report a construct that is
    /// normative in spec/SPEC.md but not yet implemented. The compiler must
    /// reject it explicitly rather than accept placeholder/subset semantics.
    pub fn error_staged<T>(&self, feature: &str) -> Result<T, SyntaxError> {
        Err(SyntaxError::StagedFeature {
            feature: feature.to_string(),
            span: self.current_span(),
        })
    }

    /// 2026-07-26: Read the body of a `render struct/obj { ... }` block.
    /// The open brace `{` must already be consumed (via expect(LBrace)).
    /// Tracks brace depth through the token stream. Returns the raw HTML
    /// text sliced from the source between `{` and the matching `}`.
    /// Advances the parser position past the closing `}`.
    pub fn read_html_body(&mut self) -> Result<String, SyntaxError> {
        if let Some((Token::RenderMarkup, span)) = self.peek_with_span() {
            let raw = self.source[span.clone()].trim().to_string();
            self.advance();
            self.expect(Token::RBrace)?;
            return Ok(raw);
        }
        // Position of the first token after '{' — this is where HTML starts
        let start = self
            .peek_with_span()
            .map(|(_, s)| s.start)
            .unwrap_or(self.pos);
        let mut depth: u64 = 1;
        loop {
            let Some((tok, span)) = self.tokens.get(self.pos).cloned() else {
                return Err(SyntaxError::InvalidExpression {
                    reason: "unexpected end of file in render block body (missing })".into(),
                    span: self.eof_span(),
                });
            };
            match tok {
                Token::LBrace => {
                    depth += 1;
                    self.pos += 1;
                }
                Token::RBrace => {
                    depth -= 1;
                    self.pos += 1;
                    if depth == 0 {
                        let raw = &self.source[start..span.start];
                        return Ok(raw.trim().to_string());
                    }
                }
                _ => {
                    self.pos += 1;
                }
            }
        }
    }

    /// 2026-07-14: Bridge between lexer keyword tokens and parser identifier matching.
    /// Maps keyword tokens (Frgn, Struct, Enum, Ok, etc.) to their string representations.
    pub fn keyword_as_identifier(&self, tok: &Token) -> Option<String> {
        Some(match tok {
            Token::Export => "export".into(),
            Token::Defn => "defn".into(),
            Token::Let => "let".into(),
            Token::Const => "const".into(),
            Token::Txn => "txn".into(),
            Token::Node => "node".into(),
            Token::Async => "async".into(),
            Token::Await => "await".into(),
            Token::Term => "term".into(),
            Token::EndProgram => "endprogram".into(),
            Token::Rollback => "rollback".into(),
            Token::Defer => "defer".into(),
            Token::Mutex => "mutex".into(),
            Token::Import => "import".into(),
            Token::From => "from".into(),
            Token::As => "as".into(),
            Token::Frgn => "frgn".into(),
            Token::Op => "op".into(),
            Token::Type => "type".into(),
            Token::Trait => "trait".into(),
            Token::Impl => "impl".into(),
            Token::Cell => "cell".into(),
            Token::Struct => "struct".into(),
            Token::Render => "render".into(),
            Token::Fab => "fab".into(),
            Token::Enum => "enum".into(),
            Token::Trg => "trg".into(),
            Token::Within => "within".into(),
            Token::Match => "match".into(),
            // 2026-07-15: Template/Macro tokens removed
            Token::Quote => "quote".into(),
            Token::Dollar => "$".into(),
            Token::DollarBang => "$!".into(),
            Token::Foreach => "foreach".into(),
            Token::Break => "break".into(),
            Token::Sync => "sync".into(),
            Token::Underscore => "_".into(),
            Token::When => "when".into(),
            Token::Test => "test".into(),
            Token::Expect => "expect".into(),
            Token::Hold => "hold".into(),
            Token::Cyc => "cyc".into(),
            Token::Ms => "ms".into(),
            Token::Input => "input".into(),
            Token::Output => "output".into(),
            Token::BoolTrue => "true".into(),
            Token::BoolFalse => "false".into(),
            // 2026-09-06 (plan 2026-09-06-cpp-expressiveness.md): atomic
            // ordering constants in expression position — the trailing
            // argument of an atomic intrinsic (`AtomicLoad#(p, relaxed)`).
            // Consumed as ordering markers by the emitter/interpreter;
            // anywhere else they surface as an unknown-identifier error.
            Token::Relaxed => "relaxed".into(),
            Token::Acquire => "acquire".into(),
            Token::Release => "release".into(),
            Token::Bartered => "bartered".into(),
            // 2026-12-18 (#306): `spec` and `reg` are contextual keywords.
            // They retain their grammar roles (`spec Key: value;`, `reg let`)
            // but are valid names wherever the grammar unambiguously asks for
            // an identifier (fields, locals, parameters). Undo: remove these
            // two arms and reinstate the reserved-word rejections.
            Token::Spec => "spec".into(),
            Token::Reg => "reg".into(),
            _ => return None,
        })
    }

    /// 2026-08-17: report the keyword name for tokens that are RESERVED (a
    /// modifier/strategy/construct keyword that CANNOT be used as an
    /// identifier) — the complement of `keyword_as_identifier`. These are the
    /// words a user most often mistakes for a variable name (`out`, `vol`,
    /// `seq`, `pack`, ...). When `expect_identifier` hits one it emits a
    /// specific "reserved keyword" error instead of the generic
    /// "expected identifier, found 'out'".
    /// 2026-08-22 (spec-conformance Phase 2): message for tokens that are
    /// removed surface (§4.4) or reserved words (§4.1) when they appear
    /// where a name is expected. `None` for everything else.
    pub(crate) fn removed_word_message(tok: &Token) -> Option<&'static str> {
        Some(match tok {
            Token::Meld => {
                "`meld` was removed — structural sums (`Int | String`) and \
                            `coll` declarations replace it"
            }
            // 2026-12-18 (#306): `reg` is a contextual modifier and is now
            // accepted by keyword_as_identifier. `pvt`/`sed` remain truly
            // reserved and flow through ReservedKeyword below for the same
            // what/why/fix wording as every other reserved identifier.
            _ => return None,
        })
    }

    fn reserved_keyword_name(tok: &Token) -> Option<&'static str> {
        Some(match tok {
            Token::Out => "out",
            Token::Vol => "vol",
            Token::Seq => "seq",
            Token::Pack => "pack",
            Token::Coll => "coll",
            Token::Accel => "accel",
            Token::Atomic => "atomic",
            Token::Union => "union",
            Token::Trap => "trap",
            Token::Halt => "halt",
            Token::Spawn => "spawn",
            Token::BeginProgram => "beginprogram",
            Token::Pvt => "pvt",
            Token::Sed => "sed",
            _ => return None,
        })
    }

    /// Check if we're at end of file.
    pub fn is_at_end(&self) -> bool {
        self.pos >= self.tokens.len()
    }
}

#[cfg(test)]
mod source_location_tests {
    use super::Parser;
    use crate::errors::SyntaxError;
    use crate::lexer::{Token, tokenize};

    #[test]
    fn eof_span_tracks_short_and_multiline_source_ends() {
        let cases = [
            ("let", (3, 3, 1, 4)),
            ("let x: Int = 1;\nprintln!(\"x\")", (29, 29, 2, 14)),
            ("let x: Int = 1;\nprintln!(\"x\")\n", (30, 30, 3, 1)),
        ];
        for (src, expected) in cases {
            let parser = Parser::new(tokenize(src).unwrap(), src);
            let span = parser.eof_span();
            assert_eq!(
                (span.start, span.end, span.line, span.column),
                expected,
                "source: {src:?}"
            );
        }
    }

    #[test]
    fn expect_at_eof_reports_the_true_end_position() {
        let src = "println!(\"Hello World\")";
        let mut parser = Parser::new(tokenize(src).unwrap(), src);
        while parser.peek().is_some() {
            parser.advance();
        }
        match parser.expect(Token::Semicolon).unwrap_err() {
            SyntaxError::UnexpectedEOF { span, .. } => {
                assert_eq!((span.line, span.column), (1, 24));
            }
            other => panic!("expected UnexpectedEOF, got {other:?}"),
        }
    }

    #[test]
    fn missing_semicolon_keeps_useful_line_and_column() {
        let cases = [
            (
                "let",
                "line 1: expected identifier, found end of file at 1:4",
            ),
            (
                "println!(\"Hello World\")",
                "line 1: expected Semicolon, found end of file at 1:24",
            ),
            (
                "let x: Int = 1;\nprintln!(\"x\")",
                "line 2: expected Semicolon, found end of file at 2:14",
            ),
            (
                "let x: Int = 1;\nprintln!(\"x\")\n",
                "line 3: expected Semicolon, found end of file at 3:1",
            ),
        ];
        for (src, expected) in cases {
            let err = Parser::new(tokenize(src).unwrap(), src)
                .parse_program()
                .unwrap_err()
                .to_string();
            assert!(err.contains(expected), "source {src:?}: {err}");
        }
    }
}
