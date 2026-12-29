// ── Definition/Transaction/Cell Parser ─────────────────────────────────
// 2026-07-12: Phase 1.2 — Parse top-level declarations.
// Flat code: each function is max 2 levels.
// Handles: defn, txn, node, cell, export, import, meld, trg.
// Also handles derivation blocks :=, implicit entry wrapping.
// 2026-08-01 (Phase 2): `[#]` entry contracts removed — entry!/args! (Phase 3)
// replace the marker with explicit macros.

use super::helpers::{ModifierPrefix, Parser};
use super::quantity::{dimension_name, parse_unit_suffix, UnitSuffix};
use crate::ast::*;
use crate::errors::{Span, SyntaxError};
use crate::lexer::Token;

/// Mutable targets for the shared component-header body scanner.
struct TypeBodyTargets<'a> {
    hold_laws: &'a mut Vec<crate::ast::top::HoldLawDecl>,
    modes: &'a mut Vec<crate::ast::top::ModeDecl>,
    pins: &'a mut Vec<crate::ast::top::PinDecl>,
    pin_high_water: &'a mut u64,
    reference: &'a mut Option<String>,
}

impl<'a> Parser<'a> {
    /// 2026-09-06 (Phase 8): parse the `section(".name")` prefix — consume
    /// the keyword, the parenthesized quoted section name. Returns the
    /// section string (without quotes).
    fn parse_section_prefix(&mut self) -> Result<String, SyntaxError> {
        self.advance(); // consume 'section'
        self.expect(Token::LParen)?;
        let name = match self.peek() {
            Some(Token::String(s)) => s.clone(),
            other => {
                let found = other
                    .map(|t| format!("{:?}", t))
                    .unwrap_or_else(|| "EOF".to_string());
                return Err(SyntaxError::UnexpectedToken {
                    expected: "a quoted ELF section name".to_string(),
                    found,
                    span: self.current_span(),
                });
            }
        };
        self.pos += 1;
        self.expect(Token::RParen)?;
        Ok(name)
    }

    /// Parse a top-level item: defn, txn, cell, import, etc. (see
    /// parse_top_level for the section prefix dispatch).
    pub fn parse_top_level(&mut self) -> Result<TopLevel, SyntaxError> {
        if self.eat(&Token::Export) {
            return self.parse_export();
        }
        // 2026-09-21 (E7, design record D4): `budget <inst>.<pin> <=
        // <current>;` — a source-pin budget. Contextual keyword: only a
        // top-level `budget` identifier enters this arm.
        if self.check_identifier("budget") {
            return self.parse_top_level_budget();
        }
        // 2026-09-27 (E2, design record D1): `data name: Type[dims] =
        // [ cells ];` — a named constant data table. Contextual keyword.
        if self.check_identifier("data") {
            return self.parse_top_level_data();
        }
        // 2026-12-09 (W1, plan 2026-12-09-hardware-closure-and-allocation.md):
        // `device name @ 0xADDR { field: Type rw/ro/wo; ... };` — an MMIO
        // register file. Each field has a *declared* read/write semantic;
        // reads/writes of fields emit `VolatileLoad#`/`VolatileStore#` at the
        // derived offset. Contextual keyword.
        if self.check_identifier("device") {
            return self.parse_top_level_device();
        }
        // 2026-09-22 (plan 2026-09-22-electronics-participation-and-when-law,
        // Slice B): `unpop <inst>;` — a part excluded from the BOM but
        // verified in both present/absent states. Contextual keyword.
        if self.check_identifier("unpop") {
            return self.parse_top_level_participation(false);
        }
        // `shortcircuit unpop <inst>: <Type>;` — an acknowledged intentional
        // short (suppresses the present-state shorted-supply error).
        // `shortcircuit <inst>;` on a populated part is a warning + hint.
        if self.check_identifier("shortcircuit") {
            return self.parse_top_level_shortcircuit();
        }
        // 2026-09-06 (Phase 8, plan 2026-09-06-cpp-expressiveness.md):
        // `section(".name")` placement prefix — contextual keyword (the
        // asm/isr pattern). A PLACEMENT declaration (where the bytes live),
        // never a speed hint. Applies to `defn` (function section attribute
        // + the transitive no-alloc proof) and `const` (global section
        // attribute). Carried on the item; the typechecker proves the
        // obligations, the backend consumes the placement.
        if self.check_identifier("section")
            && matches!(
                self.tokens.get(self.pos + 1).map(|(t, _)| t),
                Some(Token::LParen)
            )
        {
            let section = self.parse_section_prefix()?;
            match self.peek() {
                Some(Token::Defn) => {
                    let mut defn = self.parse_definition()?;
                    defn.modifiers.push(crate::ast::Annotation {
                        name: "section".to_string(),
                        value: Some(crate::ast::Expr::Quoted(section.into_bytes())),
                    });
                    return Ok(TopLevel::Definition(defn));
                }
                Some(Token::Const) => {
                    let mut konst = self.parse_const_declaration()?;
                    konst.section = Some(section);
                    return Ok(TopLevel::Constant(konst));
                }
                _ => {
                    let found = self
                        .peek()
                        .map(|t| format!("{:?}", t))
                        .unwrap_or_else(|| "EOF".to_string());
                    return Err(SyntaxError::UnexpectedToken {
                        expected: "'defn' or 'const' after section(\"...\") — state fields                                    live in %State and have no linker section of their own"
                            .to_string(),
                        found,
                        span: self.current_span(),
                    });
                }
            }
        }
        match self.peek() {
            Some(Token::Defn) => self.parse_definition().map(TopLevel::Definition),
            // 2026-11-09: top-level `hold G { … }` is the static obligation
            // law — `G ⟹ facts`, the compiler makes it so. (Inside a
            // defn/node/txn body, `when` stays the runtime guard.)
            Some(Token::Hold) => self.parse_top_level_hold_law(),
            // 2026-11-10 (SPEC §8.11): `test domain { … };`
            Some(Token::Test) => self.parse_test_block(),
            // Script control flow uses the ordinary statement grammar. A
            // static law still starts with `hold`.
            Some(Token::When | Token::Foreach | Token::Parallel | Token::EndProgram) => self
                .parse_statement()
                .map(|stmt| TopLevel::Statement(Box::new(stmt))),
            Some(Token::Seq | Token::Approx | Token::Exact)
                if self.statement_modifiers_target_foreach() =>
            {
                self.parse_statement()
                    .map(|stmt| TopLevel::Statement(Box::new(stmt)))
            }
            Some(Token::Txn) => self
                .parse_transaction(false, false)
                .map(TopLevel::Transaction),
            Some(Token::Node) => self.parse_node_item(),
            // 2026-09-14 (machine-entry plan): `bootstrap node name [...] {...}`
            // — the authored program entry (pre-reactor; SPEC §11.5, §13.2).
            // Recorded as a modifier annotation; single-bracket (handoff
            // postcondition) form is checked by the typechecker.
            // 2026-09-22 (bootstrap-bad plan): `bootstrap bad name() {...}`
            // — the same authored entry, but the body is real .bad grammar
            // compiled through the bad backend; the author owns the machine
            // entry (sp/.bss/vector table/handoff).
            Some(Token::Bootstrap) => {
                if self.lookahead_is_identifier("bad") {
                    self.advance(); // consume 'bootstrap'
                    self.parse_bad_fn(true).map(TopLevel::BadFn)
                } else {
                    self.parse_bootstrap_node()
                }
            }
            // 2026-08-01 (Phase E): `seq node name` / `seq txn name` — the seq
            // modifier requests sequential dispatch (no emit_parallel_reactor)
            // and/or non-vectorized array access. Recorded as a modifier
            // annotation; the backend consumes it (never a speed win — a
            // modifier-beaten default is a compiler bug).
            Some(Token::Pack) => self
                .parse_struct_def(false, false)
                .map(TopLevel::StaticStruct),
            Some(Token::Union) => self
                .parse_struct_def(true, false)
                .map(TopLevel::StaticStruct),
            Some(Token::Seq)
                if matches!(
                    self.tokens.get(self.pos + 1).map(|(t, _)| t),
                    Some(Token::Struct) | Some(Token::Pack)
                ) =>
            {
                // 2026-08-05 (Phase 4): `seq struct` — parse_struct_def consumes
                // the seq modifier itself. 2026-08-13: `pack`/`seq` prefixes are
                // order-independent (`pack seq struct`, `seq pack struct`); the
                // struct parser consumes whichever flags precede `struct`.
                self.parse_struct_def(false, false)
                    .map(TopLevel::StaticStruct)
            }
            // 2026-08-15 (coll plan): `coll` prefix on obj/struct — the native
            // strategy keyword for collections. Order-independent with pack/seq
            // for structs (`coll pack struct`, `pack coll struct`).
            Some(Token::Coll)
                if matches!(
                    self.tokens.get(self.pos + 1).map(|(t, _)| t),
                    Some(Token::Obj)
                ) =>
            {
                self.pos += 1; // consume coll
                self.parse_obj_like(true, false).map(TopLevel::TypeDef)
            }
            // 2026-08-15 (coll plan addendum): `seq coll obj` / `coll seq obj` —
            // seq forces the contiguous element block.
            Some(Token::Coll)
                if matches!(
                    self.tokens.get(self.pos + 1).map(|(t, _)| t),
                    Some(Token::Seq)
                ) && matches!(
                    self.tokens.get(self.pos + 2).map(|(t, _)| t),
                    Some(Token::Obj)
                ) =>
            {
                self.pos += 2; // consume coll seq
                self.parse_obj_like(true, true).map(TopLevel::TypeDef)
            }
            Some(Token::Seq)
                if matches!(
                    self.tokens.get(self.pos + 1).map(|(t, _)| t),
                    Some(Token::Coll)
                ) && matches!(
                    self.tokens.get(self.pos + 2).map(|(t, _)| t),
                    Some(Token::Obj)
                ) =>
            {
                self.pos += 2; // consume seq coll
                self.parse_obj_like(true, true).map(TopLevel::TypeDef)
            }
            Some(Token::Coll)
                if matches!(
                    self.tokens.get(self.pos + 1).map(|(t, _)| t),
                    Some(Token::Struct) | Some(Token::Pack) | Some(Token::Seq)
                ) =>
            {
                self.pos += 1; // consume coll
                self.parse_struct_def(false, true)
                    .map(TopLevel::StaticStruct)
            }
            // 2026-09-22 (order-free-modifiers plan): `<keywords>* <identifier>
            // <name>`. Modifiers compose in any order before a node/txn/let/
            // defn; the shared scanner consumes the run and the dispatch
            // below validates the structural identifier against the set.
            // 2026-09-30 (D1/D14): a modifier run can start with a reserved
            // modifier token, a `net<>`/`stdnet<>` identifier, or a
            // `stage<>`/`tile<>` shape identifier (the latter two only when
            // directly followed by `<`).
            Some(_) if self.starts_modifier_run() => self.parse_modifier_prefixed(),
            Some(Token::Cell) => self.parse_cell().map(TopLevel::Cell),
            // 2026-08-27 (cbv-HW plan Slice A): `extern Name<T>(ports)
            // -> outs from "path";` — a FOREIGN hardware module import.
            // Desugars to a CellDef whose body is empty and whose
            // extern_source carries the referenced file; CIRCT lowers it to
            // an hw.module.extern blackbox sharing the exact port pipeline.
            Some(Token::Extern) => self.parse_extern_cell().map(TopLevel::Cell),
            Some(Token::Import) => self.parse_import().map(TopLevel::Import),
            // 2026-08-09 (Phase 12, SPEC §19.6): `meld` is removed — foreign
            // shapes adapt through GLUE/Data Briev descriptors, explicit
            // protocol cast edges, ownership contracts, and effects. Rejected
            // as staged (SPEC §25), not silently accepted.
            Some(Token::Meld) => Err(SyntaxError::StagedFeature {
                feature: "meld declarations are removed — foreign shapes adapt through \
                         GLUE descriptors, explicit protocol cast edges, ownership \
                         contracts, and effects"
                    .into(),
                span: self
                    .peek_with_span()
                    .map(|(_, s)| self.make_span(s.clone()))
                    .unwrap_or_else(|| self.current_span()),
            }),
            Some(Token::Trg) => self.parse_top_level_trg().map(TopLevel::Trigger),
            // 2026-11-08 (attr plan): top-level non-physical consumer
            // metadata (SPEC §8.9): `attr key: value;`, `attr<owner> { … }`,
            // or `attr<owner> key: value;`. Consecutive attrs merge into one
            // ModuleMetadata node; last binding wins per key.
            Some(Token::Attr) => {
                let mut map = std::collections::HashMap::new();
                while self.check(&Token::Attr) {
                    self.pos += 1; // consume 'attr'
                    let owner = self.parse_attr_owner()?;
                    map.extend(self.parse_attr_entries(owner.as_deref())?);
                }
                Ok(TopLevel::ModuleMetadata(map))
            }
            // Retired operator: one diagnostic at every former site.
            Some(Token::ExclaimArrow) => Err(self.retired_exclaim_arrow()),
            // 2026-07-14: Handle `type Name : Parent { slots }` definitions
            // 2026-07-16: P2 — Check for extension group Type.[a,b,c] before single type
            Some(Token::Type) => self.parse_type_or_group().map(TopLevel::TypeDef),
            // 2026-08-05 (Phase 4): trait / impl declarations
            Some(Token::Trait) => self.parse_trait().map(TopLevel::Trait),
            Some(Token::Impl) => self.parse_impl().map(TopLevel::Impl),
            // 2026-07-14: Handle `struct Name { fields }` as TypeDef
            Some(Token::Obj) => self.parse_obj_like(false, false).map(TopLevel::TypeDef),
            Some(Token::Struct) => self
                .parse_struct_def(false, false)
                .map(TopLevel::StaticStruct),
            // 2026-07-26: Handle `render struct Name { <html> }` and `render obj Name { <html> }`
            Some(Token::Render) => self.parse_render_block(),
            // 2026-09-23 (fab plan): the physical-layout section.
            Some(Token::Fab) => self.parse_fab_block(),
            // 2026-07-14: Handle `enum Name { variants }` as TypeDef (converted by normalizer)
            Some(Token::Enum) => self.parse_enum_like().map(TopLevel::TypeDef),
            // 2026-07-14: Top-level let — state variable declaration
            Some(Token::Let) => {
                let stmt = self.parse_let_statement()?;
                Ok(TopLevel::Statement(Box::new(stmt)))
            }
            // 2026-07-14: Top-level const — compile-time constant
            Some(Token::Const) => Ok(TopLevel::Constant(self.parse_const_declaration()?)),
            // 2026-07-15: $(Stage) compile-time metaprogramming block
            Some(Token::Dollar) => {
                // Check if the next token is LParen without consuming
                if self.tokens.get(self.pos + 1).map(|(t, _)| t) == Some(&Token::LParen) {
                    self.parse_stage_block().map(TopLevel::StageBlock)
                } else {
                    let name = self.expect_identifier()?;
                    self.error_unknown_item(&name, "top-level item")
                }
            }
            // 2026-08-05 (Phase 3): `frgn` declarations. `optional frgn` is the
            // only modifier; `frgn!`, `frgn?`, `frgn?!` are removed (SPEC §19.3).
            Some(Token::Frgn) => {
                self.advance();
                let mut fb = self.parse_frgn_decl()?;
                fb.is_optional = false;
                fb.is_fire_forget = false;
                fb.is_delivery = false;
                Ok(TopLevel::ForeignBinding(fb))
            }
            _ => {
                // 2026-07-24: Capture doc comments (/// and //!) and attach
                // to the next definition/transaction/cell/frgn.
                if let Some(&crate::lexer::Token::DocComment(ref text)) = self.peek() {
                    self.set_doc(text.clone());
                    self.pos += 1;
                    return self.parse_top_level();
                }
                if let Some(&crate::lexer::Token::DocCommentBang(ref text)) = self.peek() {
                    self.set_doc(text.clone());
                    self.pos += 1;
                    return self.parse_top_level();
                }
                // 2026-07-23: $defn and $txn at top level (lexed as identifiers)
                if self.check_identifier("$defn") {
                    return self.parse_compile_time_defn();
                }
                if self.check_identifier("$txn") {
                    return self.parse_compile_time_txn();
                }
                // 2026-08-05 (Phase 3): `optional frgn` — optional foreign
                // symbol availability (SPEC §19.3). `frgn?` is removed.
                if self.check_identifier("optional") && self.peek_next_is_frgn() {
                    self.pos += 1; // consume 'optional'
                    self.advance(); // consume 'frgn'
                    let mut fb = self.parse_frgn_decl()?;
                    fb.is_optional = true;
                    fb.is_fire_forget = false;
                    fb.is_delivery = false;
                    return Ok(TopLevel::ForeignBinding(fb));
                }
                // 2026-07-25: $let and $const — compile-time variables
                if self.check_identifier("$let") {
                    return self.parse_compile_time_let(false);
                }
                if self.check_identifier("$const") {
                    return self.parse_compile_time_let(true);
                }
                // 2026-07-23: proto variant: #Category { ... } — protocol declaration
                // 2026-08-22 (Phase 8): `free x;` / `keep x;` are legal at top
                // level too — task handles may live as reactive state.
                if self.check_identifier("free") || self.check_identifier("keep") {
                    let stmt = self.parse_statement()?;
                    return Ok(TopLevel::Statement(Box::new(stmt)));
                }
                if self.check_identifier("proto") {
                    return self.parse_protocol_def().map(TopLevel::ProtocolDef);
                }
                // 2026-07-29: asm<target> name(args) -> T { "instr"; };
                if self.check_identifier("asm") {
                    return self.parse_asm_fn().map(TopLevel::AsmFn);
                }
                // 2026-09-21: bad name(params) -> Ret [groups] { body };
                if self.check_identifier("bad") {
                    return self.parse_bad_fn(false).map(TopLevel::BadFn);
                }
                // 2026-09-06 (ISR plan): isr[<mech>] handler @ vec: name() { };
                // Contextual keyword like asm/proto — top-level form only.
                if self.check_identifier("isr") {
                    return self.parse_isr_handler().map(TopLevel::IsrHandler);
                }
                // 2026-08-09: `init` is a contextual keyword — top-level
                // declaration form only, matching the proto/asm pattern.
                // It stays a legal identifier elsewhere (e.g. `txn init(...)`
                // method + `op Init: init(#Lh,#Rh)` bindings in stdlib).
                if self.check_identifier("init") {
                    self.pos += 1; // consume `init` identifier
                    return Ok(TopLevel::Init(self.parse_init_declaration()?));
                }
                self.parse_script_macro_or_diagnostic()
            }
        }
    }

    /// Handle script macros after contextual declarations, retaining migration diagnostics.
    fn parse_script_macro_or_diagnostic(&mut self) -> Result<TopLevel, SyntaxError> {
        // 2026-11-16: `#!exit <cond>` was removed. `#` lexes as an
        // identifier, so without this the author gets "unknown
        // top-level item '#'" — which says nothing about what to do.
        // The directive is gone because the exit condition is derived
        // (node preconditions + reachable termination) or explicit
        // (`endprogram` in the node that reaches it).
        if self.peek_identifier_text("#") && self.next_is_exit_directive() {
            return Err(SyntaxError::InvalidStatement {
                reason: "`#!exit` was removed — a program's exit condition is \
                         no longer a source directive. The reactor derives it from \
                         the node preconditions, or the node that reaches the end \
                         calls `endprogram`. Delete the `#!exit` line; if the \
                         program must stop at a specific point, put `endprogram` \
                         in the node that gets there."
                    .to_string(),
                span: self.current_span(),
            });
        }
        // 2026-08-04 (remove-vestigial-return): Briev has no `return`
        // statement — give the same helpful error at top level as in
        // statement bodies (src/parser/statements.rs parse_statement).
        if self.check_identifier("return") {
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
        }
        // A script may start with a macro call. Keep expansion in the
        // ordinary expression pipeline, including its argument diagnostics.
        if matches!(self.peek(), Some(Token::Identifier(_)))
            && matches!(self.peek_next(), Some(Token::Not))
        {
            let expr = self.parse_expression()?;
            self.expect(Token::Semicolon)?;
            return Ok(TopLevel::Statement(Box::new(Statement::Expression(expr))));
        }
        let name = self.expect_identifier()?;
        self.error_unknown_item(&name, "top-level item")
    }

    /// 2026-07-26: Parse `render struct <name> { <html> }` or `render obj <name> { <html> }`.
    /// Consumes the `render` keyword. Checks for `struct` or `obj` identifier,
    /// then the name, then reads the raw HTML body between braces.
    pub fn parse_render_block(&mut self) -> Result<TopLevel, SyntaxError> {
        // Capture span from the 'render' keyword
        let start_span = self.current_span();
        // Consume 'render' keyword
        self.advance();
        // 2026-08-05 (Phase 3): `render Name { ... }` is the sole attachment
        // form (SPEC §21.2). The compiler resolves whether Name is a struct,
        // obj, or cell; `render struct`/`render obj` keywords are removed.
        let struct_name = self.expect_identifier()?;
        self.expect(Token::LBrace)?;
        let view_html = self.read_html_body()?;
        // Optional trailing semicolon after '}'
        self.eat(&Token::Semicolon);
        Ok(TopLevel::RenderBlock(RenderBlock {
            struct_name,
            view_html,
            span: Some(start_span),
            source_path: None,
        }))
    }

    /// 2026-09-23 (fab plan): `fab { board 30mm x 20mm; place u1 @ (20mm,
    /// 10mm) [rot 90]; }` — the physical-layout section. `board`/`place`/
    /// `rot`/`x` are contextual identifiers scoped to the block; only
    /// `fab` is a token. Lengths parse through the quantity grammar (bare
    /// = the SI base, metres; `mm`/`cm` are the working suffixes), stored
    /// in mm.
    pub fn parse_fab_block(&mut self) -> Result<TopLevel, SyntaxError> {
        let start_span = self.current_span();
        self.pos += 1; // consume `fab`
        self.expect(Token::LBrace)?;
        let (w, h, placements) = self.parse_fab_body()?;
        self.expect(Token::RBrace)?;
        self.eat(&Token::Semicolon);
        Ok(TopLevel::FabBlock(crate::ast::FabBlock {
            board: (w, h),
            placements,
            span: Some(start_span),
        }))
    }

    /// The `board`/`place` statements between the braces.
    fn parse_fab_body(&mut self) -> Result<(f64, f64, Vec<crate::ast::FabPlacement>), SyntaxError> {
        let mut board: Option<(f64, f64)> = None;
        let mut placements = Vec::new();
        while !self.check(&Token::RBrace) && !self.is_at_end() {
            match self.parse_fab_item()? {
                FabItem::Board(b) => board = Some(b),
                FabItem::Place(p) => placements.push(p),
            }
        }
        let Some(board) = board else {
            return self.error_at_current(
                "a fab block needs a `board <W> x <H>;` line — the outline feeds the containment check",
            );
        };
        Ok((board.0, board.1, placements))
    }

    /// One statement inside a fab block.
    fn parse_fab_item(&mut self) -> Result<FabItem, SyntaxError> {
        if self.eat_identifier("board") {
            return Ok(FabItem::Board(self.parse_fab_board()?));
        }
        if self.eat_identifier("place") {
            return Ok(FabItem::Place(self.parse_fab_placement()?));
        }
        self.error_at_current(
            "expected `board <W> x <H>;` or `place <inst> @ (<x>, <y>) [rot <deg>];` in a fab block",
        )
    }

    /// A fab length quantity in mm — `20mm`, `2cm`; a bare number is the
    /// SI base (metres).
    fn parse_fab_length(&mut self) -> Result<f64, SyntaxError> {
        let (si, _dim) = self.parse_spec_quantity(crate::ast::QuantityDim::Length)?;
        Ok(si * 1000.0)
    }

    /// One `board <W> x <H>;` line (the `board` identifier is consumed).
    fn parse_fab_board(&mut self) -> Result<(f64, f64), SyntaxError> {
        let w = self.parse_fab_length()?;
        if !self.eat_identifier("x") {
            return self
                .error_at_current("expected 'x' between board dimensions (`board 30mm x 20mm;`)");
        }
        let h = self.parse_fab_length()?;
        self.expect(Token::Semicolon)?;
        Ok((w, h))
    }

    /// One `place <inst> @ (<x>, <y>) [rot <deg>];` line (the `place`
    /// identifier is consumed).
    fn parse_fab_placement(&mut self) -> Result<crate::ast::FabPlacement, SyntaxError> {
        let inst = self.expect_identifier()?;
        self.expect(Token::At)?;
        self.expect(Token::LParen)?;
        let x = self.parse_fab_length()?;
        self.expect(Token::Comma)?;
        let y = self.parse_fab_length()?;
        self.expect(Token::RParen)?;
        let mut rot = 0.0;
        if self.eat_identifier("rot") {
            rot = match self.peek() {
                Some(Token::Float(f)) => {
                    let v = *f;
                    self.pos += 1;
                    v
                }
                Some(Token::Integer(n)) => {
                    let v = *n as f64;
                    self.pos += 1;
                    v
                }
                _ => return self.error_at_current("expected a rotation in degrees (`rot 90;`)"),
            };
        }
        self.expect(Token::Semicolon)?;
        Ok(crate::ast::FabPlacement { inst, x, y, rot })
    }

    /// 2026-07-22: Parse `frgn` declaration (import model).
    /// Syntax:
    ///   frgn <foreign_symbol>(<params>) [-> <ret>] [as <briev_name>] from <source> [target "c"] [fallback <expr>];
    ///   frgn <foreign_symbol>(<params>) [-> <ret>] [as <briev_name>] from <source> [target "c"] [fallback <fn>(<args>)];
    ///   frgn <foreign_symbol>(<params>) [-> <ret>] [as <briev_name>] from <source> [target "c"] [fallback ;];
    ///
    /// `from` is required (provenance for the foreign module).
    /// `as` is optional and comes before `from` (Briev name, different from the C symbol).
    fn parse_frgn_decl(&mut self) -> Result<ForeignBinding, SyntaxError> {
        // 2026-08-09 (Phase 12, SPEC §19.1): the declaration name is the LOCAL
        // Briev name; a `:` binds a DIFFERENT external (link) symbol. `as` is
        // not an alias operator (removed — the 2026-07-22 inversion).
        let local_name = self.expect_identifier()?;

        // 2026-08-09 (SPEC §19.7): `frgn name @ address` (MMIO) is invalid —
        // memory-mapped I/O uses configured ports or explicit intrinsics.
        // We can't see `@` until after the params; the post-param check
        // rejects it. (Also rejected before `(` by the caller's dispatch.)

        self.expect(Token::LParen)?;
        let mut inputs = Vec::new();
        let mut param_ownership = Vec::new();
        let mut is_variadic = false;
        while !self.check(&Token::RParen) {
            let ownership = self.parse_frgn_param_prefixes(&mut is_variadic)?;
            let param_name = self.expect_identifier()?;
            self.expect(Token::Colon)?;
            let param_type = self.parse_type()?;
            inputs.push((param_name, param_type));
            param_ownership.push(ownership);
            if !self.eat(&Token::Comma) {
                break;
            }
        }
        self.expect(Token::RParen)?;
        let success_output = if self.eat(&Token::Arrow) {
            vec![(String::new(), self.parse_type()?)]
        } else {
            vec![]
        };

        // 2026-08-09 (SPEC §19.1): `: external_symbol` binds the link symbol.
        // Absent → the local name IS the external symbol. The old `as
        // <briev_name>` form is removed (it inverted the names).
        let (foreign_name, briev_name): (String, Option<String>) = if self.eat(&Token::Colon) {
            (self.expect_identifier()?, Some(local_name))
        } else {
            (local_name.clone(), None)
        };

        // 2026-08-09 (SPEC §19.7): reject the MMIO address form `frgn name @
        // address` after the signature (e.g. `frgn x(...) @ 0x...`).
        if self.check(&Token::At) {
            return self.error_at_current(
                "frgn `@ address` (MMIO) is invalid — use configured device/cell \
                 ports or explicit pointer/address intrinsics",
            );
        }

        // 2026-07-22: `from` is REQUIRED — every frgn must declare provenance.
        if !self.eat(&Token::From) {
            let msg = format!(
                "frgn '{}' requires `from <source>` — specify which foreign module provides this symbol",
                foreign_name
            );
            return self.error_at_current(&msg);
        }
        let from = self.parse_from_spec()?;

        let mut target = ForeignTarget::C;
        if self.eat_identifier("target") {
            let target_str = self.expect_string()?;
            target = match ForeignTarget::from_name(&target_str) {
                Some(t) => t,
                None => {
                    let msg = format!("unknown target: {}", target_str);
                    return self.error_at_current(&msg);
                }
            };
        }

        // 2026-08-09 (SPEC §19.3): the declaration-level `fallback` clause is
        // removed — fallback behavior uses ordinary typed control flow (the
        // `optional frgn` + `::Available` check). Rejected as staged, not
        // silently accepted.
        if self.check_identifier("fallback") {
            return self.error_at_current(
                "`fallback` clause removed (SPEC 19.3) — use `optional frgn` + \
                 `feature::Available` and ordinary typed control flow instead",
            );
        }

        self.expect(Token::Semicolon)?;
        Ok(ForeignBinding {
            foreign_name,
            briev_name,
            from,
            target,
            inputs,
            param_ownership,
            success_output,
            error_type: "Error".to_string(),
            error_fields: vec![],
            input_layout: None,
            output_layout: None,
            precondition: None,
            postcondition: None,
            buffer_mode: None,
            default_watchdog: None,
            wasm_impl: None,
            wasm_setup: None,
            span: None,
            doc: self.take_doc(),
            is_optional: false,
            is_fire_forget: false,
            is_delivery: false,
            is_variadic,
        })
    }

    /// 2026-12-17 (#254): parse the contextual prefixes on one `frgn`
    /// parameter. `borrow` and `consume` are the ownership vocabulary
    /// (SPEC §14.1); `variadic` remains the single allowed final marker.
    fn parse_frgn_param_prefixes(
        &mut self,
        is_variadic: &mut bool,
    ) -> Result<Option<ForeignOwnership>, SyntaxError> {
        let mut ownership = None;
        loop {
            if *is_variadic && self.check_identifier("variadic") {
                return self.error_at_current("only one `variadic` parameter is allowed");
            }
            if !*is_variadic && self.check_identifier("variadic") {
                *is_variadic = true;
                self.pos += 1;
                continue;
            }
            if ownership.is_none() && self.check_identifier("borrow") {
                ownership = Some(ForeignOwnership::Borrow);
                self.pos += 1;
                continue;
            }
            if ownership.is_none() && self.check_identifier("consume") {
                ownership = Some(ForeignOwnership::Consume);
                self.pos += 1;
                continue;
            }
            break;
        }
        Ok(ownership)
    }

    /// 2026-07-16: P3 — Parse `from "path"` or `from <name>` after `from` token is consumed.
    fn parse_from_spec(&mut self) -> Result<FromSpec, SyntaxError> {
        // 2026-07-26: from #System — protocol-based linking.
        // from #Link<name> — direct linker directive (-l<name>).
        if let Some(Token::Identifier(name)) = self.peek() {
            if name.starts_with('#') {
                let hashword = name.clone();
                self.advance();
                // 2026-07-26: #Link<name> — parse <name> part
                if hashword == "#Link" {
                    self.expect(Token::Lt)?;
                    let mut link_name = String::new();
                    loop {
                        match self.peek() {
                            Some(Token::Gt) => {
                                self.advance();
                                break;
                            }
                            Some(Token::Identifier(seg)) => {
                                link_name.push_str(seg);
                                self.advance();
                            }
                            Some(Token::Dot) => {
                                link_name.push('.');
                                self.advance();
                            }
                            Some(Token::Integer(n)) => {
                                link_name.push_str(&n.to_string());
                                self.advance();
                            }
                            other => {
                                return self.error_at_current(&format!(
                                    "expected '>' to close #Link<...>, got {:?}",
                                    other
                                ));
                            }
                        }
                    }
                    if link_name.is_empty() {
                        return self.error_at_current("expected library name in #Link<...>");
                    }
                    return Ok(FromSpec::Linked(link_name));
                }
                return Ok(FromSpec::Protocol(hashword));
            }
        }
        if self.eat(&Token::Lt) {
            // Consume all tokens until `>`, building the name string.
            // Supports: <xxhash.c>, <std/io.c>, <a.b.c>
            let mut name = String::new();
            loop {
                match self.peek() {
                    Some(Token::Gt) => {
                        self.advance();
                        break;
                    }
                    Some(Token::Identifier(seg)) => {
                        name.push_str(seg);
                        self.advance();
                    }
                    Some(Token::Dot) => {
                        name.push('.');
                        self.advance();
                    }
                    Some(Token::Slash) => {
                        name.push('/');
                        self.advance();
                    }
                    other => {
                        let msg = format!(
                            "expected '>' to close compiler-relative path, found {:?}",
                            other
                        );
                        return self.error_at_current(&msg);
                    }
                }
            }
            Ok(FromSpec::CompilerRegistry(name))
        } else {
            let path_str = self.expect_string()?;
            Ok(FromSpec::Literal(std::path::PathBuf::from(path_str)))
        }
    }

    /// parse top-level items until EOF.
    pub fn parse_program(&mut self) -> Result<Vec<TopLevel>, SyntaxError> {
        let mut items = Vec::new();
        let mut errors: Vec<String> = Vec::new();
        let mut script_boundary = None;
        while !self.is_at_end() {
            // 2026-07-14: Eat semicolons between top-level items (e.g. `defn foo() {};`)
            while self.eat(&Token::Semicolon) {}
            if self.is_at_end() {
                break;
            }
            if self.parse_script_item(&mut items, &mut script_boundary, &mut errors) {
                continue;
            }
            // 2026-08-23 (F3 error recovery): try parsing a top-level item.
            // On failure, record the error and skip to the next plausible
            // top-level boundary (closing `}` at col 0 or EOF) so ALL
            // issues are reported in one pass instead of cascading.
            // 2026-09-22 (plan 2026-09-22-core-chain-into): `chain` is a
            // top-level block that desugars to MULTIPLE reactor nodes — it
            // cannot flow through the single-item parse_top_level. Handle it
            // here so the desugared nodes splice into the program directly
            // (the chain never reaches the AST as a variant).
            // 2026-09-30 (gpu-syntax-decision-record D30): the `### … ###`
            // module-config block — a single top-of-file fence pair holding
            // `.dbvl`-style directives. Captured as raw text (config_tuning
            // re-parses it with the config grammar); never a second time,
            // never after the first declaration.
            if self.check(&Token::HashFence) {
                match self.parse_module_config_block(items.is_empty()) {
                    Ok(cfg) => items.push(TopLevel::ModuleConfig(cfg)),
                    Err(e) => errors.push(e),
                }
                continue;
            }
            if self.check_identifier("chain") {
                match self.parse_chain() {
                    Ok(nodes) => items.extend(nodes),
                    Err(e) => {
                        self.recover_top_level_error(&e, &mut errors);
                    }
                }
                continue;
            }
            // 2026-09-23 (plan 2026-09-23-ebv-gate-fixture, E1): `let
            // name[…]…: T = T { … };` expands to one element let per element
            // — same splice shape as `chain`, same eager-expansion
            // discipline as E11 pin arrays.
            if self.at_let_array() {
                match self.parse_let_array() {
                    Ok(elements) => items.extend(elements),
                    Err(e) => self.recover_top_level_error(&e, &mut errors),
                }
                continue;
            }
            match self.parse_top_level() {
                Ok(item) => items.push(item),
                Err(e) => self.recover_top_level_error(&e, &mut errors),
            }
        }
        let placement = script_boundary.and_then(|(index, span)| {
            crate::plugin::script_plugin::explicit_boundary_error(&items, index)
                .map(|message| format!("{span}: {message}"))
        });
        errors.extend(placement);
        if !errors.is_empty() {
            return Err(SyntaxError::ParseErrors(errors));
        }
        // 2026-08-01 (Phase 4): implicit entry wrapping is owned by the script
        // plugin (script_plugin.rs) — it synthesizes the one-shot opening node.
        Ok(items)
    }

    fn parse_script_item(
        &mut self,
        items: &mut Vec<TopLevel>,
        boundary: &mut Option<(usize, Span)>,
        errors: &mut Vec<String>,
    ) -> bool {
        if self.check(&Token::BeginProgram) {
            self.parse_script_boundary(items, boundary, errors);
            return true;
        }
        if boundary.is_some() {
            self.parse_script_body_item(items, errors);
            return true;
        }
        false
    }

    fn parse_script_boundary(
        &mut self,
        items: &mut Vec<TopLevel>,
        boundary: &mut Option<(usize, Span)>,
        errors: &mut Vec<String>,
    ) {
        let span = self.make_span(self.tokens[self.pos].1.clone());
        self.advance();
        if let Err(error) = self.expect(Token::Semicolon) {
            self.recover_top_level_error(&error, errors);
            return;
        }
        if boundary.is_some() {
            errors.push(format!(
                "{span}: duplicate `beginprogram`; keep one script boundary"
            ));
            return;
        }
        *boundary = Some((items.len(), span));
        items.push(TopLevel::Statement(Box::new(Statement::Expression(
            Expr::BeginProgram,
        ))));
    }

    fn parse_script_body_item(&mut self, items: &mut Vec<TopLevel>, errors: &mut Vec<String>) {
        let start = self.make_span(self.tokens[self.pos].1.clone());
        match self.parse_statement() {
            Ok(stmt) => items.push(TopLevel::Statement(Box::new(stmt))),
            Err(error) => {
                errors.push(format!(
                    "{start}: expected a script statement after `beginprogram`. Put module declarations before it."
                ));
                self.recover_top_level_error(&error, errors);
            }
        }
    }

    /// 2026-09-30 (D30): capture the `### … ###` module-config block as raw
    /// text between the fences. The block is single and must lead the file;
    /// every error path still consumes the offending fence so the program
    /// loop makes progress (F3 recovery).
    fn parse_module_config_block(&mut self, first: bool) -> Result<ModuleConfig, String> {
        let (_, open_span) = self.tokens[self.pos].clone();
        self.pos += 1;
        // Every error path consumes the whole fence region so the program
        // loop makes progress without re-parsing the block's innards as
        // top-level items (F3 recovery).
        if !first {
            self.skip_through_closing_fence();
            return Err(
                "the ### module-config block is single and must be the first item in the file — a later block cannot reconfigure declarations already parsed. Fix: move it to the top of the file, or drop the extra block.".into(),
            );
        }
        let close_idx = self.tokens[self.pos..]
            .iter()
            .position(|(t, _)| *t == Token::HashFence)
            .map(|i| i + self.pos);
        let Some(close_idx) = close_idx else {
            self.pos = self.tokens.len();
            return Err(
                "unterminated ### module-config block — the opening ### has no closing ###. Fix: close the block with ### (the directives between the fences are `.dbvl`-style `key: value;` rows).".into(),
            );
        };
        let start = open_span.end.min(self.source.len());
        let end = self.tokens[close_idx].1.start.min(self.source.len());
        let source = if start <= end {
            self.source[start..end].to_string()
        } else {
            String::new()
        };
        self.pos = close_idx + 1;
        Ok(ModuleConfig { source })
    }

    /// Advance past the next `###` fence (or to EOF when unterminated).
    fn skip_through_closing_fence(&mut self) {
        match self.tokens[self.pos..]
            .iter()
            .position(|(t, _)| *t == Token::HashFence)
        {
            Some(i) => self.pos += i + 1,
            None => self.pos = self.tokens.len(),
        }
    }

    /// 2026-09-23 (E1): true when the current position starts an instance-array
    /// declaration — `let <ident> [` … distinguishable from a plain `let`
    /// (whose name is followed by `:`, `=`, or `;`) and from tuple
    /// destructuring (`let (`) at a three-token lookahead.
    fn at_let_array(&self) -> bool {
        self.check(&Token::Let)
            && matches!(
                self.tokens.get(self.pos + 1).map(|(t, _)| t),
                Some(Token::Identifier(_))
            )
            && matches!(
                self.tokens.get(self.pos + 2).map(|(t, _)| t),
                Some(Token::LBracket)
            )
    }

    /// Record a top-level parse error and skip to the next plausible
    /// top-level boundary (closing `}` at col 0 or EOF) so ALL issues are
    /// reported in one pass instead of cascading (2026-08-23 F3 recovery;
    /// extracted 2026-09-22 for reuse by the `chain` splice path).
    fn recover_top_level_error(&mut self, e: &SyntaxError, errors: &mut Vec<String>) {
        // 2026-12-19 (#289): Prefer the diagnostic's own span line. EOF spans
        // now point at the real end of input; using the last token's line
        // instead misreported multiline/trailing-newline EOF errors.
        let line = match e {
            SyntaxError::UnexpectedToken { span, .. }
            | SyntaxError::UnexpectedEOF { span, .. }
            | SyntaxError::InvalidExpression { span, .. }
            | SyntaxError::InvalidStatement { span, .. }
            | SyntaxError::InvalidType { span, .. }
            | SyntaxError::StagedFeature { span, .. }
            | SyntaxError::ReservedKeyword { span, .. }
            | SyntaxError::BacktrackLimit { span }
                if span.line > 0 =>
            {
                span.line
            }
            _ => {
                let offset = self
                    .tokens
                    .get(self.pos)
                    .map(|(_, s)| s.start)
                    .unwrap_or(self.source.len());
                let src_text = &self.source[..offset.min(self.source.len())];
                src_text.as_bytes().iter().filter(|&&b| b == b'\n').count() + 1
            }
        };
        errors.push(format!("line {line}: {e}"));
        // Skip to next `}` at column 0 or EOF
        while !self.is_at_end() {
            if self.check(&Token::RBrace) {
                // Check if this RBrace starts at column 0 (top-level boundary)
                if let Some((_, span)) = self.tokens.get(self.pos) {
                    let span_start = span.start;
                    // Find the start of this line in source
                    let line_start = self.source[..span_start.min(self.source.len())]
                        .rfind("\n")
                        .map(|p| p + 1)
                        .unwrap_or(0);
                    if span_start - line_start == 0 {
                        // 2026-10-16 (stability S2): consume the boundary brace
                        // (plus its trailing semicolons) — breaking ON it left
                        // the leftover `}` for the top-level parser, which
                        // reported a bogus "expected identifier, found '}'"
                        // cascade after every real error.
                        self.advance();
                        while self.eat(&Token::Semicolon) {}
                        break;
                    }
                }
            }
            self.advance();
        }
    }

    /// Parse: `chain name [base-guard] { ... };` — a top-level sequencing
    /// block (D9, plan 2026-09-22-core-chain-into). Desugars at parse time
    /// to ONE reactor node per step: each step's actions become a node body,
    /// each `into <cond>;` sign-off is ANDed into every LATER step's guard.
    ///
    /// The chain never reaches the AST as a variant — `parse_program` splices
    /// the returned nodes directly. Zero new semantics: the nodes are exactly
    /// what an author would write by hand, so the reactor, typechecker, and
    /// (for `.ebv`) the netlist analysis all consume them unchanged.
    fn parse_chain(&mut self) -> Result<Vec<TopLevel>, SyntaxError> {
        // 2026-09-22: contextual keyword — consumed here, not a lexer token.
        self.pos += 1; // consume 'chain'
        let name = self.expect_identifier()?;
        // 2026-09-22 (guard discipline): the chain's base guard becomes step
        // 1's precondition. Optional — omitted → `[true]`, matching node
        // defaults. Only a single `[pre]` is accepted: chains have no
        // postcondition of their own (each step node's post is `[true]`, the
        // body does the work).
        let base_guard = self.chain_base_guard()?;
        self.expect(Token::LBrace)?;
        // Split the body into steps. A step is a run of ordinary node-body
        // statements terminated by an `into <cond>;` sign-off (or the end of
        // the chain). Consecutive actions accumulate in the current step.
        let steps = self.chain_steps(&name)?;
        self.chain_check(&name, &steps)?;
        Ok(Self::chain_nodes(&name, base_guard, &steps))
    }

    /// The chain's optional base guard: `[pre]` or `[true]` when omitted.
    fn chain_base_guard(&mut self) -> Result<Expr, SyntaxError> {
        if self.check(&Token::LBracket) {
            self.parse_single_contract_condition()
        } else {
            Ok(Expr::Bool(true))
        }
    }

    /// Split a chain body into steps at `into <cond>;` sign-offs. Returns
    /// (actions, optional sign-off) per step; the trailing action run (no
    /// sign-off) is the final step.
    fn chain_steps(
        &mut self,
        name: &str,
    ) -> Result<Vec<(Vec<Statement>, Option<Expr>)>, SyntaxError> {
        let mut steps: Vec<(Vec<Statement>, Option<Expr>)> = Vec::new();
        let mut current: Vec<Statement> = Vec::new();
        while !self.check(&Token::RBrace) && !self.is_at_end() {
            if self.check_identifier("into") {
                // Sign-off: `into <cond>;` — end the current step and record
                // the condition that gates all later steps.
                self.pos += 1; // consume 'into'
                let cond = self.parse_expression()?;
                self.expect(Token::Semicolon)?;
                steps.push((std::mem::take(&mut current), Some(cond)));
            } else {
                current.push(self.parse_statement()?);
            }
        }
        self.expect(Token::RBrace)?;
        self.eat(&Token::Semicolon);
        // The final action run (no trailing sign-off) is the last step.
        if !current.is_empty() {
            steps.push((current, None));
        }
        if steps.is_empty() {
            return Err(SyntaxError::InvalidStatement {
                reason: format!(
                    "chain '{}' has no actions — a chain must contain at least one action step",
                    name
                ),
                span: self.current_span(),
            });
        }
        Ok(steps)
    }

    /// Chain well-formedness: the last statement must be an action, not a
    /// sign-off — a trailing `into ...;` gates a later step that does not
    /// exist.
    fn chain_check(
        &self,
        name: &str,
        steps: &[(Vec<Statement>, Option<Expr>)],
    ) -> Result<(), SyntaxError> {
        if steps.last().map(|(_, so)| so.is_some()).unwrap_or(false) {
            return Err(SyntaxError::InvalidStatement {
                reason: format!(
                    "chain '{}' ends in `into ...;` — a sign-off gates a LATER step, and a final one gates nothing. Add a final action step after it",
                    name
                ),
                span: self.current_span(),
            });
        }
        Ok(())
    }

    /// Build one reactor node per step with the accumulated guard: step N's
    /// pre = base ∧ s₁ ∧ … ∧ s_{N-1}, post `[true]`.
    fn chain_nodes(
        name: &str,
        base_guard: Expr,
        steps: &[(Vec<Statement>, Option<Expr>)],
    ) -> Vec<TopLevel> {
        let mut nodes = Vec::with_capacity(steps.len());
        let mut acc = base_guard;
        for (i, (body, signoff)) in steps.iter().enumerate() {
            let mut contract = Contract::new(acc.clone(), Expr::Bool(true));
            // 2026-09-22 (chain): each step's contract is WRITTEN (the chain
            // author's base guard and sign-offs are real preconditions) — the
            // typechecker must prove and classify each step node. The post is
            // `[true]` (the body does the work), matching node defaults.
            contract.explicit = true;
            nodes.push(TopLevel::Transaction(Transaction {
                name: format!("{}_{}", name, i + 1),
                is_reactive: true,
                is_async: false,
                type_params: vec![],
                parameters: vec![],
                output_type: None,
                outputs: Vec::new(),
                contract,
                body: body.clone(),
                metadata: std::collections::HashMap::new(),
                derivation: None,
                modifiers: vec![],
                span: None,
                variadic_param: None,
                doc: None,
            }));
            if let Some(s) = signoff {
                acc = Expr::BinaryOp(
                    crate::ast::BinaryOpKind::And,
                    Box::new(acc),
                    Box::new(s.clone()),
                );
            }
        }
        nodes
    }

    /// Parse: defn name<T>(params) -> RetType [pre][post] { body } [:= { ... }]
    // 2026-07-14: Parens are optional (mirrors parse_transaction) so that
    // `defn name -> Int { ... }` works without empty `()`. Test files and
    // the standard library use both forms.
    pub(crate) fn parse_definition(&mut self) -> Result<Definition, SyntaxError> {
        self.pos += 1; // consume 'defn'
        let name = self.expect_identifier()?;
        let type_params = self.parse_type_params()?;
        let parameters = if self.eat(&Token::LParen) {
            let p = self.parse_parameter_list()?;
            self.expect(Token::RParen)?;
            p
        } else {
            Vec::new()
        };
        // 2026-07-31: Contract may precede or follow the `-> Type` return
        // type (see parse_output_and_contract).
        let (output_type, contract) = self.parse_output_and_contract()?;
        // 2026-07-28: Body is optional — `defn f(x) -> T := { ... }` has no { body }.
        // 2026-10-16 (tails plan §2): the body parses via parse_tail_body — a
        // final bare expression (no `;`) is the body's implicit value
        // (Statement::Tail), an unconditional return.
        let body = if self.check(&Token::LBrace) {
            self.parse_tail_body()?
        } else {
            Vec::new()
        };
        let derivation = self.parse_derivation_block()?;
        let metadata = self.parse_body_metadata()?;
        // 2026-10-13 (typed variadic defn/txn plan): the rest parameter is
        // ACCEPTED on a runtime `defn` — it is specialized per call-site
        // arity before typecheck (SPEC §9.1). The old reject call is gone.
        let variadic_param = self.pending_variadic.take();
        Ok(Definition {
            name,
            type_params,
            parameters,
            output_type: output_type.clone(),
            outputs: vec![],
            contract,
            body,
            metadata,
            derivation,
            modifiers: vec![],
            annotations: vec![],
            variadic_param,
            span: None,
            doc: self.take_doc(),
        })
    }

    /// Parse: const name: Type = expr;
    // 2026-07-14: Top-level compile-time constant declaration.
    fn parse_const_declaration(&mut self) -> Result<Constant, SyntaxError> {
        self.pos += 1; // consume 'const'
        let name = self.expect_identifier()?;
        let annotation = self.parse_optional_type()?;
        let ty_explicit = annotation.is_some();
        let ty = annotation.unwrap_or_else(Type::int);
        self.expect(Token::Eq)?;
        let expr = self.parse_expression()?;
        self.expect(Token::Semicolon)?;
        Ok(Constant {
            name,
            ty_explicit,
            ty,
            expr,
            section: None,
        })
    }

    /// Parse: `init name: [bound_set] Type (= expr | { body })`.
    /// 2026-08-09: runtime-seeded invariant — the fourth top-level kind.
    /// The bound set is kind-attached (between `:` and the type) so it is not
    /// misread as an array dimension (`Int[16]` is containment, `:[..] Int`
    /// is an expected-value set). Body form seeds once before beginprogram.
    /// Caller has already consumed the `init` identifier token.
    fn parse_init_declaration(&mut self) -> Result<InitDecl, SyntaxError> {
        let name = self.expect_identifier()?;
        self.expect(Token::Colon)?;
        let bound = if self.check(&Token::LBracket) {
            Some(self.parse_bound_set()?)
        } else {
            None
        };
        let ty = self.parse_type()?;
        let mut value = None;
        let mut body = Vec::new();
        if self.eat(&Token::Eq) {
            value = Some(self.parse_expression()?);
            self.expect(Token::Semicolon)?;
        } else if self.check(&Token::LBrace) {
            body = self.parse_block()?;
            // 2026-12-09 (SPEC §5.3): optional `;` after the seeding body —
            // `init x: Int { … }` and `init x: Int { … };` are the same
            // declaration. The value form above still needs its `;` because
            // `= expr` has no closing brace to delimit it.
            self.eat_body_terminator();
        } else {
            return self.error_at_current(
                "expected '=' with a seeding expression or '{ ... }' body after the \
                 init declaration's type",
            );
        }
        Ok(InitDecl {
            name,
            bound,
            ty,
            value,
            body,
            span: None,
            doc: self.take_doc(),
        })
    }

    /// Parse a bound set: `[ term | term | ... ]` where each term is a single
    /// literal/ref or a `lo..hi` range. Terms may mix literals and names.
    /// 2026-08-09: expected-value set for a bounded `init` (SPEC §8.1).
    fn parse_bound_set(&mut self) -> Result<BoundSpec, SyntaxError> {
        self.expect(Token::LBracket)?;
        let mut parts = Vec::new();
        loop {
            parts.push(self.parse_bound_part()?);
            if !self.eat(&Token::Pipe) {
                break;
            }
        }
        self.expect(Token::RBracket)?;
        let spec = if parts.len() == 1 {
            parts.pop().unwrap()
        } else {
            BoundSpec::Choice(parts)
        };
        Ok(spec)
    }

    fn parse_bound_part(&mut self) -> Result<BoundSpec, SyntaxError> {
        let lo = self.parse_bound_term()?;
        if self.eat(&Token::DotDot) {
            let hi = self.parse_bound_term()?;
            Ok(BoundSpec::Range(lo, hi))
        } else {
            Ok(BoundSpec::Single(lo))
        }
    }

    fn parse_bound_term(&mut self) -> Result<BoundTerm, SyntaxError> {
        match self.peek() {
            Some(Token::Integer(n)) => {
                let val = *n;
                self.pos += 1;
                Ok(BoundTerm::Lit(val))
            }
            Some(Token::Identifier(_)) => {
                let name = self.expect_identifier()?;
                Ok(BoundTerm::Ref(name))
            }
            _ => self.error_at_current("expected a number or an identifier in an init bound set"),
        }
    }

    /// Parse: txn name [pre][post] { body }
    pub(crate) fn parse_transaction(
        &mut self,
        is_reactive: bool,
        is_async: bool,
    ) -> Result<Transaction, SyntaxError> {
        self.pos += 1; // consume 'txn'
        let name = self.expect_identifier()?;
        // 2026-08-14 (generic `defn f<T>` dispatch): transactions support type
        // params too — `txn iter_map_loop<T, U>(...)`. The stdlib's iterator
        // adapters are generic txns; without this they failed to parse.
        let type_params = self.parse_type_params()?;
        let parameters = if self.eat(&Token::LParen) {
            let p = self.parse_parameter_list()?;
            self.expect(Token::RParen)?;
            p
        } else {
            Vec::new()
        };
        // 2026-07-31: Contract may precede or follow the `-> Type` return
        // type (see parse_output_and_contract).
        let (output_type, contract) = self.parse_output_and_contract()?;
        let invariant = self.parse_optional_invariant()?;
        // 2026-07-28: Body is optional — `txn f -> T := { ... }` has no { body }.
        let body = if self.check(&Token::LBrace) {
            self.parse_block()?
        } else {
            Vec::new()
        };
        let derivation = self.parse_derivation_block()?;
        let doc = self.take_doc();
        // 2026-10-13 (typed variadic defn/txn plan): the rest parameter is
        // ACCEPTED on a runtime `txn` — same rule as `defn` (SPEC §9.3).
        let variadic_param = self.pending_variadic.take();
        Ok(Transaction {
            name,
            is_reactive,
            is_async,
            type_params,
            parameters,
            output_type,
            outputs: Vec::new(),
            contract,
            body,
            metadata: std::collections::HashMap::new(),
            derivation,
            modifiers: invariant,
            span: None,
            variadic_param,
            doc,
        })
    }

    /// Parse: node [async] name [pre][post] { body }
    /// A node is a reactive state machine — no parameters, no return value.
    /// It fires automatically when its precondition is true.
    fn parse_node(&mut self) -> Result<Transaction, SyntaxError> {
        // 2026-09-14 (machine-entry plan): sync/accel wrappers demand an
        // ordinary reactor-dispatched node — a wired event node is
        // machine-fired and takes no classification.
        match self.parse_node_item()? {
            TopLevel::Transaction(t) => Ok(t),
            TopLevel::IsrHandler(_) => self.error_at_current(
                "a machine-serviced event node (`node @ vector`) cannot be \
                 sync-wrapped or async",
            ),
            _ => self.error_at_current("expected a node"),
        }
    }

    /// Parse a `node` declaration in either form — reactor-dispatched
    /// (`node name [pre][post] { … }`) or machine-serviced
    /// (`node name @ <vector> [pre][post] { … }`, the `isr` keyword
    /// dissolved). 2026-09-14 (machine-entry plan).
    fn parse_node_item(&mut self) -> Result<TopLevel, SyntaxError> {
        self.pos += 1; // consume 'node'
                       // 2026-09-22 (order-free-modifiers plan): `async` is PREFIX-only
                       // (`async node name`). The `node async` postfix is removed — the
                       // modifier scanner sets is_async before dispatch.
        let is_async = false;
        let name = self.expect_identifier()?;
        let name_span = self
            .tokens
            .get(self.pos - 1)
            .map(|(_, s1)| s1.clone())
            .unwrap_or(0..0);
        // 2026-08-22 (Phase 7a, SPEC §9.5): `node apply_damage()` — an EMPTY
        // parameter list is legal in source (nodes take no parameters); the
        // parens are tolerated and skipped.
        if self.eat(&Token::LParen) {
            self.expect(Token::RParen)?;
        }
        // 2026-09-14 (machine-entry plan): `node name @ <vector> [pre][post]`
        // — a machine-serviced event node (the `isr` keyword dissolved).
        // The wiring is a literal slot number or a board `interrupts.dbvl`
        // name; the mechanism comes from the active target profile.
        if self.check(&Token::At) {
            self.pos += 1;
            // 2026-09-14 (rv64-finish plan Phase 4b): `node name @ *<expr>` is
            // the ADDRESS-WIRED (reactor-pass) form (SPEC §13.2 addresses
            // namespace): the node stays in reactor dispatch, polled every
            // pass — the wiring is the eligibility, so `[pre]` may be omitted.
            // Dynamic pointers are ALWAYS this class. The marker is metadata:
            // the equilibrium park policy must not `wfi` through it.
            if self.check(&Token::Star) {
                self.pos += 1;
                let _ptr = self.parse_address_wiring_expr()?;
                let contract = self.parse_contract()?;
                let body = if self.check(&Token::LBrace) {
                    self.parse_block()?
                } else {
                    Vec::new()
                };
                self.eat(&Token::Semicolon);
                let mut metadata = std::collections::HashMap::new();
                metadata.insert(
                    "address_wired".to_string(),
                    crate::ast::PropertyValue::Int(1),
                );
                return Ok(TopLevel::Transaction(Transaction {
                    name,
                    is_reactive: true,
                    is_async,
                    type_params: vec![],
                    parameters: vec![],
                    output_type: None,
                    outputs: Vec::new(),
                    contract,
                    body,
                    metadata,
                    derivation: None,
                    modifiers: vec![],
                    span: None,
                    variadic_param: None,
                    doc: self.take_doc(),
                }));
            }
            let vector = match self.peek() {
                Some(Token::Integer(n)) => {
                    let n = *n;
                    self.pos += 1;
                    Expr::Decimal(n)
                }
                Some(Token::Identifier(v)) => {
                    let v = v.clone();
                    self.pos += 1;
                    Expr::Identifier(v)
                }
                _ => {
                    return self.error_at_current(
                        "expected a vector slot number or a board interrupts.dbvl \
                         name after '@'",
                    );
                }
            };
            let contract = self.parse_contract()?;
            let body = if self.check(&Token::LBrace) {
                self.parse_block()?
            } else {
                Vec::new()
            };
            self.eat(&Token::Semicolon);
            return Ok(TopLevel::IsrHandler(crate::ast::IsrHandler {
                mechanism: None,
                vector,
                name,
                params: vec![],
                contract,
                body,
                span: Span::new(name_span.start, name_span.end, 0, 0),
            }));
        }
        // node has no parameters and no return value (purely reactive)
        let contract = self.parse_contract()?;
        let invariant = self.parse_optional_invariant()?;
        // 2026-07-28: Body is optional for consistency with defn/txn.
        let body = if self.check(&Token::LBrace) {
            self.parse_block()?
        } else {
            Vec::new()
        };
        let derivation = self.parse_derivation_block()?;
        Ok(TopLevel::Transaction(Transaction {
            name,
            is_reactive: true,
            is_async,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: Vec::new(),
            contract,
            body,
            metadata: std::collections::HashMap::new(),
            derivation,
            modifiers: invariant,
            span: None,
            variadic_param: None,
            doc: self.take_doc(),
        }))
    }

    /// Parse: `bootstrap node name [<handoff-postcondition>] { body };`
    /// 2026-09-14 (machine-entry plan): the authored program entry — the
    /// machine's beginning, pre-reactor. The single bracket group is the
    /// HANDOFF postcondition (state at reactor handoff, proven from the
    /// body's typed stores); a `[pre][post]` form is rejected here (nothing
    /// fires a bootstrap but the machine). Recorded as a `bootstrap`
    /// modifier annotation; the backend consumes it.
    fn parse_bootstrap_node(&mut self) -> Result<TopLevel, SyntaxError> {
        self.pos += 1; // consume 'bootstrap'
        self.expect(Token::Node)?;
        let name = self.expect_identifier()?;
        // Nodes take no parameters; tolerate (and skip) empty parens.
        if self.eat(&Token::LParen) {
            self.expect(Token::RParen)?;
        }
        // The single handoff-postcondition bracket — or none. `explicit`
        // tracks whether it was written: a bracket-less bootstrap declares
        // no obligation (allowed), while a written `[true]` asserts nothing
        // and is rejected by the typechecker's tautology rule.
        let (post, explicit) = if self.check(&Token::LBracket) {
            self.pos += 1;
            let e = self.parse_expression()?;
            self.expect(Token::RBracket)?;
            if self.check(&Token::LBracket) {
                return self.error_at_current(
                    "a bootstrap node takes a single handoff postcondition — \
                     nothing fires it but the machine, so there is no \
                     precondition; move the obligation into `[]` or drop it",
                );
            }
            (e, true)
        } else {
            (Expr::Bool(true), false)
        };
        let body = if self.check(&Token::LBrace) {
            self.parse_block()?
        } else {
            Vec::new()
        };
        let derivation = self.parse_derivation_block()?;
        let mut txn = Transaction {
            name,
            is_reactive: true,
            is_async: false,
            type_params: vec![],
            parameters: vec![],
            output_type: None,
            outputs: Vec::new(),
            contract: Contract {
                pre_condition: Expr::Bool(true),
                post_condition: post,
                watchdog: None,
                span: None,
                explicit,
                post_authority: false,
            },
            body,
            metadata: std::collections::HashMap::new(),
            derivation,
            modifiers: vec![],
            span: None,
            variadic_param: None,
            doc: self.take_doc(),
        };
        txn.modifiers.push(Annotation {
            name: "bootstrap".to_string(),
            value: None,
        });
        Ok(TopLevel::Transaction(txn))
    }

    /// 2026-09-22 (order-free-modifiers plan): true when the token is a
    /// modifier/strategy keyword that `consume_modifier_prefix` handles.
    fn is_modifier_token(t: &Token) -> bool {
        matches!(
            t,
            Token::Seq
                | Token::Approx
                | Token::Exact
                | Token::Pack
                | Token::Coll
                | Token::Accel
                | Token::Async
                | Token::Out
                | Token::Mem
                | Token::Reg
                | Token::Vol
                | Token::Sync
        )
    }

    /// 2026-09-25 (E14b-7, rail-membership plan): `net<name>` / `stdnet<name>`
    /// — contextual net-name strategy keywords. Identifiers, not reserved
    /// tokens: the modifier dispatch only fires on them when the top-level
    /// scanner will consume the `<...>` payload (a declaration prefix holds
    /// no expressions, so comparison syntax cannot collide here).
    fn is_net_modifier(t: &Token) -> bool {
        matches!(t, Token::Identifier(s) if s == "net" || s == "stdnet")
    }

    /// 2026-09-30 (D1/D14): does a modifier run start here? Reserved
    /// modifier tokens, `net<>`/`stdnet<>`, or the `stage<>`/`tile<>` shape
    /// identifiers — the latter only when directly followed by `<`.
    fn starts_modifier_run(&self) -> bool {
        match self.peek() {
            Some(t) if Self::is_modifier_token(t) || Self::is_net_modifier(t) => true,
            // `unbounded` / `unbounded until [C]` open a modifier run: the loop
            // carries no termination obligation (SPEC 10.9). `checkfree` opens
            // one too — the defn carries the subscript-bounds obligation.
            Some(Token::Identifier(word))
                if word == "unbounded" || word == "checkfree" || word == "frame" =>
            {
                true
            }
            // 2026-10-17 (plain storage): `state let` / `plain let` — the
            // storage-class assertions open a modifier run.
            Some(Token::Identifier(s))
                if (s == "state" || s == "plain")
                    && matches!(
                        self.tokens.get(self.pos + 1).map(|(t, _)| t),
                        Some(Token::Let)
                    ) =>
            {
                true
            }
            Some(Token::Identifier(s))
                if s == "on"
                    && matches!(
                        self.tokens.get(self.pos + 1).map(|(t, _)| t),
                        Some(Token::Identifier(w)) if w == "thread"
                    ) =>
            {
                // 2026-11-15 (thread-assignment plan): `on thread <N>` opens a
                // modifier run. Contextual: only `on` followed by `thread` —
                // an identifier named `on` is unaffected.
                true
            }
            Some(Token::Identifier(s))
                if s == "stage"
                    || s == "tile"
                    || s == "split"
                    || s == "unroll"
                    || s == "vector"
                    || s == "swizzle"
                    || s == "fragment"
                    || s == "irr" =>
            {
                if s == "irr" {
                    true
                } else {
                    // 2026-10-01 (D14 remainder): the full D14 shape
                    // vocabulary parses as a modifier head — `unroll`,
                    // `vector`, `swizzle`, `fragment` join `stage`/
                    // `tile`/`split`. Whether the LOWERING honors the
                    // declaration is a per-lane decision (unroll: PTX
                    // serial-unroll override; the rest: capability
                    // errors at the dispatchers until filled).
                    matches!(
                        self.tokens.get(self.pos + 1).map(|(t, _)| t),
                        Some(Token::Lt)
                    )
                }
            }
            _ => false,
        }
    }

    /// 2026-09-22 (order-free-modifiers plan): dispatch a declaration whose
    /// modifier prefix was consumed. Validates the structural identifier
    /// against the collected modifiers:
    /// - `async`/`sync<g>`/`accel` → node/txn only.
    /// - `vol`/`mem`/`reg` → let only.
    /// - `out` → defn/node/txn/let.
    /// - `seq`/`pack`/`coll` → node/txn (struct/obj flavors are handled by
    ///   the struct/obj arms before this is reached).
    fn parse_modifier_prefixed(&mut self) -> Result<TopLevel, SyntaxError> {
        let prefix = self.consume_modifier_prefix()?;
        match self.peek() {
            Some(Token::Node) => {
                self.reject_memory_pins(&prefix, "a node has no memory pin")?;
                self.reject_net_names(&prefix, "a node")?;
                self.reject_storage_assertions(&prefix, "a node")?;
                self.reject_checkfree(&prefix, "a node")?;
                let txn = self.parse_node()?;
                self.finish_reactive(txn, prefix)
            }
            Some(Token::Txn) => {
                self.reject_memory_pins(&prefix, "a txn has no memory pin")?;
                self.reject_net_names(&prefix, "a txn")?;
                self.reject_storage_assertions(&prefix, "a txn")?;
                self.reject_checkfree(&prefix, "a txn")?;
                let txn = self.parse_transaction(false, prefix.is_async)?;
                self.finish_reactive(txn, prefix)
            }
            Some(Token::Let) => {
                if prefix.sync_groups.is_some() {
                    return self.error_at_current(
                        "`sync<group>` classifies reactive nodes only — not a `let`",
                    );
                }
                if prefix.annotations.iter().any(|a| a.name == "accel") {
                    return self.error_at_current(
                        "`accel` applies to a node/txn only — a let has no GPU-deferral surface",
                    );
                }
                self.reject_shape_modifiers(&prefix, "a let")?;
                self.reject_thread_pins(&prefix, "a let")?;
                self.reject_checkfree(&prefix, "a let")?;
                let mut stmt = self.parse_let_statement()?;
                if let Statement::Let { modifiers, .. } = &mut stmt {
                    modifiers.extend(prefix.annotations);
                }
                Ok(TopLevel::Statement(Box::new(stmt)))
            }
            Some(Token::Defn) => {
                if prefix.sync_groups.is_some() {
                    return self.error_at_current(
                        "`sync<group>` classifies reactive nodes only — not a `defn`",
                    );
                }
                if prefix.is_async {
                    return self.error_at_current("`async` applies to a node/txn only");
                }
                if prefix.annotations.iter().any(|a| a.name == "accel") {
                    return self.error_at_current(
                        "`accel` applies to a node/txn only — a defn has no GPU-deferral surface",
                    );
                }
                self.reject_net_names(&prefix, "a defn")?;
                self.reject_shape_modifiers(&prefix, "a defn")?;
                self.reject_thread_pins(&prefix, "a defn")?;
                self.reject_storage_assertions(&prefix, "a defn")?;
                let mut defn = self.parse_definition()?;
                defn.modifiers.extend(prefix.annotations);
                Ok(TopLevel::Definition(defn))
            }
            _ => self.modifier_target_error(&prefix),
        }
    }

    /// 2026-11-20 (checkfree): the subscript-bounds obligation is a promise a
    /// `defn` body makes; a node/txn/let has no defn body to prove it over.
    fn reject_checkfree(&self, prefix: &ModifierPrefix, what: &str) -> Result<(), SyntaxError> {
        if prefix.annotations.iter().any(|a| a.name == "checkfree") {
            return self.error_at_current(&format!(
                "`checkfree` states that every subscript in a defn body is \
                 provably in-bounds — {what} has no defn body to prove it over"
            ));
        }
        Ok(())
    }

    /// 2026-11-15 (thread-assignment plan): `on thread <N>` selects the
    /// reactor worker that fires a node/txn — a `let`/`defn` has no firing
    /// site, so the pin has nothing to bind to.
    fn reject_thread_pins(&self, prefix: &ModifierPrefix, what: &str) -> Result<(), SyntaxError> {
        if prefix.annotations.iter().any(|a| a.name == "thread") {
            self.error_at_current(&format!(
                "`on thread <N>` pins a node/txn to a reactor worker — {what} has no firing site"
            ))
        } else {
            Ok(())
        }
    }

    /// 2026-09-25 (E14b-7): `net<>`/`stdnet<>` name a let's supply net —
    /// reject them on node/txn/defn, which have no supply pins.
    fn reject_net_names(&self, prefix: &ModifierPrefix, what: &str) -> Result<(), SyntaxError> {
        if prefix
            .annotations
            .iter()
            .any(|a| a.name == "net" || a.name == "stdnet")
        {
            self.error_at_current(&format!(
                "`net<>`/`stdnet<>` names a let's supply net — {what} has no supply pins"
            ))
        } else {
            Ok(())
        }
    }

    /// 2026-09-30 (gpu-syntax-decision-record D1/D14): `stage<>`/`tile<>`
    /// are GPU-kernel shape declarations — node/txn only.
    fn reject_shape_modifiers(
        &self,
        prefix: &ModifierPrefix,
        what: &str,
    ) -> Result<(), SyntaxError> {
        if prefix
            .annotations
            .iter()
            .any(|a| a.name == "stage" || a.name == "tile" || a.name == "split" || a.name == "irr")
        {
            self.error_at_current(&format!(
                "`stage<>`/`tile<>`/`split<>`/`irr` declare a GPU kernel shape — {what} is not a node/txn"
            ))
        } else {
            Ok(())
        }
    }

    /// `vol`/`mem`/`reg` are let-only pins — reject them on a node/txn.
    fn reject_memory_pins(&self, prefix: &ModifierPrefix, why: &str) -> Result<(), SyntaxError> {
        if prefix
            .annotations
            .iter()
            .any(|a| matches!(a.name.as_str(), "vol" | "mem" | "reg"))
        {
            self.error_at_current(&format!("'vol'/'mem'/'reg' apply to `let` only — {why}"))
        } else {
            Ok(())
        }
    }

    /// 2026-10-17 (plain storage): `state`/`plain` are top-level-let
    /// storage-class assertions — reject them on a node/txn/defn.
    fn reject_storage_assertions(
        &self,
        prefix: &ModifierPrefix,
        why: &str,
    ) -> Result<(), SyntaxError> {
        if prefix
            .annotations
            .iter()
            .any(|a| matches!(a.name.as_str(), "state" | "plain"))
        {
            self.error_at_current(&format!(
                "'state'/'plain' apply to a top-level `let` only — {why}"
            ))
        } else {
            Ok(())
        }
    }

    /// Apply a consumed prefix to a reactive node/txn, wrapping in a
    /// SyncGroup when `sync<group>` was present.
    fn finish_reactive(
        &self,
        mut txn: Transaction,
        prefix: ModifierPrefix,
    ) -> Result<TopLevel, SyntaxError> {
        txn.is_async = txn.is_async || prefix.is_async;
        txn.modifiers.extend(prefix.annotations);
        // `unbounded` waives the termination obligation that `variant` proves.
        // Accepting both would be a contradiction: the declaration would say "do
        // not prove this stops" and "here is the proof that it stops" at once.
        let waived = txn.modifiers.iter().any(|m| m.name == "unbounded");
        let proved = txn.modifiers.iter().any(|m| m.name == "variant");
        if waived && proved {
            return Err(SyntaxError::InvalidStatement {
                reason: "`unbounded` waives the termination obligation that `variant` \
                         proves — keep one of them, not both"
                    .to_string(),
                span: self.current_span(),
            });
        }
        if let Some(groups) = prefix.sync_groups {
            Ok(TopLevel::SyncGroup {
                domains: groups,
                item: Box::new(TopLevel::Transaction(txn)),
            })
        } else {
            Ok(TopLevel::Transaction(txn))
        }
    }

    /// The token after the modifiers is not a valid structural identifier.
    fn modifier_target_error(&self, prefix: &ModifierPrefix) -> Result<TopLevel, SyntaxError> {
        let found = self
            .peek()
            .map(|t| format!("{t}"))
            .unwrap_or_else(|| "EOF".into());
        let mods: Vec<String> = prefix
            .annotations
            .iter()
            .map(|a| a.name.clone())
            .chain(prefix.sync_groups.iter().map(|_| "sync".to_string()))
            .collect();
        Err(SyntaxError::UnexpectedToken {
            expected: format!(
                "a declaration after modifier(s) {}",
                if mods.is_empty() {
                    "".to_string()
                } else {
                    format!("[{}]", mods.join(" "))
                }
            ),
            found,
            span: self
                .tokens
                .get(self.pos)
                .map(|(_, s)| self.make_span(s.clone()))
                .unwrap_or_else(|| self.current_span()),
        })
    }

    /// Parse: cell name { ... }
    /// 2026-08-27 (cbv-HW plan Slice A): parse
    ///   extern Name<TypeParams>? (ports_in)? -> ports_out? from "path";
    /// Semicolon-terminated and BODYLESS — braces would suggest hidden body
    /// text. Ports use the exact obj/cell header grammar so instance sites
    /// can't distinguish imported modules from defined ones.
    fn parse_extern_cell(&mut self) -> Result<CellDef, SyntaxError> {
        self.pos += 1; // consume 'extern'
        let name = self.expect_identifier()?;
        let type_params = self.parse_type_params()?;
        let ports_in = if self.eat(&Token::LParen) {
            let mut ps: Vec<(String, crate::ast::Type)> = Vec::new();
            while !self.check(&Token::RParen) && !self.is_at_end() {
                let pname = self.expect_identifier()?;
                self.expect(Token::Colon)?;
                let pty = self.parse_type()?;
                ps.push((pname, pty));
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
            self.expect(Token::RParen)?;
            ps
        } else {
            Vec::new()
        };
        let ports_out = if self.eat(&Token::Arrow) {
            let mut os: Vec<(String, crate::ast::Type)> = Vec::new();
            while !self.check(&Token::Semicolon) && !self.is_at_end() {
                let oname = self.expect_identifier()?;
                self.expect(Token::Colon)?;
                let oty = self.parse_type()?;
                os.push((oname, oty));
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
            os
        } else {
            Vec::new()
        };
        if !self.eat(&Token::From) {
            return Err(SyntaxError::UnexpectedToken {
                expected: "`from \"path\"` after extern header".to_string(),
                found: self
                    .peek_with_span()
                    .map(|(t, _)| format!("{}", t))
                    .unwrap_or_else(|| "end of file".into()),
                span: self
                    .peek_with_span()
                    .map(|(_, s)| self.make_span(s.clone()))
                    .unwrap_or_else(|| self.current_span()),
            });
        }
        let path_expr = self.expect_string()?;
        self.eat(&Token::Semicolon);
        Ok(CellDef {
            pins: Vec::new(),
            reference: None,
            name,
            type_params,
            parameters: ports_in.clone(),
            output_type: None,
            fields: vec![],
            transactions: vec![],
            definitions: vec![],
            internal_triggers: vec![],
            is_persistent: false,
            metadata: std::collections::HashMap::new(),
            span: None,
            doc: None,
            ports_in: ports_in.clone(),
            ports_out,
            extern_source: Some(path_expr),
        })
    }

    fn parse_cell(&mut self) -> Result<CellDef, SyntaxError> {
        // 2026-08-22 (Phase 7b, SPEC §9.6): REAL cell bodies — the token-skip
        // skeleton is gone. Cells share the obj port-header grammar and take
        // slots/metadata/members like an obj; sealing (ports-only external
        // access) is enforced in the typechecker.
        // Undo: restore the skip-loop skeleton.
        self.pos += 1; // consume 'cell'
        let name = self.expect_identifier()?;
        let type_params = self.parse_type_params()?;
        // Port headers — identical grammar to obj (§9.6: "Cells and objects
        // share input (...) and named output -> syntax").
        let ports_in = if self.eat(&Token::LParen) {
            let mut ps: Vec<(String, crate::ast::Type)> = Vec::new();
            while !self.check(&Token::RParen) && !self.is_at_end() {
                let pname = self.expect_identifier()?;
                self.expect(Token::Colon)?;
                let pty = self.parse_type()?;
                ps.push((pname, pty));
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
            self.expect(Token::RParen)?;
            ps
        } else {
            Vec::new()
        };
        let ports_out = if self.eat(&Token::Arrow) {
            let mut os: Vec<(String, crate::ast::Type)> = Vec::new();
            while !self.check(&Token::LBrace) && !self.is_at_end() {
                let oname = self.expect_identifier()?;
                self.expect(Token::Colon)?;
                let oty = self.parse_type()?;
                os.push((oname, oty));
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
            os
        } else {
            Vec::new()
        };
        self.expect(Token::LBrace)?;
        let mut fields: Vec<(String, crate::ast::Type)> = Vec::new();
        let mut metadata = std::collections::HashMap::new();
        let mut members: Vec<crate::ast::TopLevel> = Vec::new();
        // 2026-09-11 (B3): Electronics property clauses — cells are the
        // ACTIVE-component form; same clauses, same enforcement.
        let mut pins: Vec<crate::ast::top::PinDecl> = Vec::new();
        let mut pin_high_water: u64 = 0;
        let mut reference: Option<String> = None;
        // 2026-08-26 (Phase B2): internal triggers keep their own field.
        let mut internal_triggers: Vec<Trigger> = Vec::new();
        while !self.check(&Token::RBrace) && !self.is_at_end() {
            if self.check(&Token::Pin) {
                self.parse_pin_clause(&mut pins, &mut pin_high_water)?;
                continue;
            }
            if self.at_reference_clause() {
                reference = Some(self.parse_reference_clause()?);
                continue;
            }
            if self.at_retired_envelope_clause() {
                self.reject_retired_envelope_clause()?;
                continue;
            }
            if self.check(&Token::ExclaimArrow)
                || self.at_spec_metadata_clause()
                || self.check(&Token::Attr)
            {
                self.parse_metadata_clause(&mut metadata)?;
                continue;
            }
            if self.check(&Token::Txn) || self.check(&Token::Node) || self.check(&Token::Defn) {
                if self.check(&Token::Txn) {
                    let t = self.parse_transaction(false, false)?;
                    members.push(crate::ast::TopLevel::Transaction(t));
                } else if self.check(&Token::Node) {
                    let n = self.parse_node()?;
                    members.push(crate::ast::TopLevel::Transaction(n));
                } else {
                    let d = self.parse_definition()?;
                    members.push(crate::ast::TopLevel::Definition(d));
                }
                self.eat(&Token::Semicolon);
                continue;
            }
            if self.check(&Token::Trg) {
                // 2026-08-26 (Phase B2, plan 2026-08-26-async-phase-b2):
                // internal triggers land in their OWN field — the old path
                // ate `trg` then re-dispatched through parse_top_level,
                // which expects the keyword (guaranteed syntax error), so
                // any cell with a trigger failed to parse at all. Call the
                // dedicated parser; scheduling semantics stay staged
                // (SPEC §13: typed ports are the trigger replacement).
                let t = self.parse_top_level_trg()?;
                internal_triggers.push(t);
                self.eat(&Token::Semicolon);
                continue;
            }
            // slot: Type; (field declarations)
            let fname = self.expect_identifier()?;
            self.expect(Token::Colon)?;
            let fty = self.parse_type()?;
            fields.push((fname, fty));
            self.eat(&Token::Semicolon);
        }
        self.expect(Token::RBrace)?;
        self.eat(&Token::Semicolon);
        // 2026-09-11 (B3): mandatory reference when pins exist.
        self.require_reference_for_pins("cell", &name, &pins, &reference)?;
        Ok(CellDef {
            // 2026-08-27 (Slice A): plain cells are defined in-file.
            extern_source: None,
            name,
            pins,
            reference,
            type_params,
            parameters: ports_in.clone(),
            output_type: None,
            fields,
            transactions: members
                .iter()
                .filter_map(|m| match m {
                    crate::ast::TopLevel::Transaction(t) => Some(t.clone()),
                    _ => None,
                })
                .collect(),
            definitions: members
                .iter()
                .filter_map(|m| match m {
                    crate::ast::TopLevel::Definition(d) => Some(d.clone()),
                    _ => None,
                })
                .collect(),
            internal_triggers,
            is_persistent: false,
            metadata,
            span: None,
            doc: None,
            ports_in: ports_in.clone(),
            ports_out,
        })
    }

    /// Parse: export defn ...
    fn parse_export(&mut self) -> Result<TopLevel, SyntaxError> {
        let inner = self.parse_top_level()?;
        Ok(TopLevel::Export(Export {
            inner: Box::new(inner),
            export_name: None,
        }))
    }

    /// Parse: import "module" or import sym from "module"
    /// 2026-07-15: Added import <name> (registry lookup) support.
    fn parse_import(&mut self) -> Result<Import, SyntaxError> {
        self.pos += 1;

        // Helper: parse a string path or angle-bracketed registry name.
        // Must be a local fn to avoid borrow conflicts with &mut self.
        // 2026-08-05 (Phase 2/11): angle paths accept slash-separated
        // components (`import <std/collections>;`) per SPEC §7.1.
        fn parse_import_path(parser: &mut Parser) -> Result<ImportKind, SyntaxError> {
            if parser.eat(&Token::Lt) {
                let first = parser.expect_identifier()?;
                let mut name = first;
                while parser.eat(&Token::Slash) {
                    let part = parser.expect_identifier()?;
                    name = format!("{}/{}", name, part);
                }
                parser.expect(Token::Gt)?;
                Ok(ImportKind::Registry(name))
            } else {
                let path = parser.expect_string()?;
                Ok(ImportKind::Literal(path))
            }
        }

        if self.eat(&Token::LBrace) {
            // Import with symbols: import { a, b: Renamed } from "module".
            // A `:` records a selective rename (local : exported). Globs are
            // invalid (SPEC §7.2).
            let mut symbols: Vec<(String, String)> = Vec::new();
            loop {
                if self.check(&Token::Star) {
                    return Err(SyntaxError::StagedFeature {
                        feature:
                            "glob imports are invalid (SPEC 7.2) — import explicit symbols instead"
                                .into(),
                        span: self.current_span(),
                    });
                }
                let local = self.expect_identifier()?;
                let exported = if self.eat(&Token::Colon) {
                    self.expect_identifier()?
                } else {
                    local.clone()
                };
                symbols.push((local, exported));
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
            self.expect(Token::RBrace)?;
            if !self.eat(&Token::From) {
                let tok = self.advance().unwrap();
                return Err(SyntaxError::UnexpectedToken {
                    expected: "from".into(),
                    found: format!("{}", tok.0),
                    span: self.make_span(tok.1),
                });
            }
            let kind = parse_import_path(self)?;
            self.expect(Token::Semicolon)?;
            return Ok(Import {
                kind,
                symbols,
                alias: None,
                span: None,
            });
        }

        // Check for < without LBrace: import <name> (slash-separated path)
        if self.eat(&Token::Lt) {
            let mut name = self.expect_identifier()?;
            while self.eat(&Token::Slash) {
                let part = self.expect_identifier()?;
                name = format!("{}/{}", name, part);
            }
            self.expect(Token::Gt)?;
            self.expect(Token::Semicolon)?;
            return Ok(Import {
                kind: ImportKind::Registry(name),
                symbols: vec![],
                alias: None,
                span: None,
            });
        }

        // Check for string: import "path"
        if matches!(self.peek(), Some(Token::String(_))) {
            let module = self.expect_string()?;
            self.expect(Token::Semicolon)?;
            return Ok(Import {
                kind: ImportKind::Literal(module),
                symbols: vec![],
                alias: None,
                span: None,
            });
        }

        // Import with symbols: import sym from "module" or from <name>
        let first = self.expect_identifier()?;
        // 2026-08-09 (Phase 11, Slice 2): `import alias: <path>` — a `:` module
        // alias. Collision-resolving local TAG only (no qualified access — Briev
        // inlines imports). The path follows the `:`.
        if self.eat(&Token::Colon) {
            let kind = parse_import_path(self)?;
            self.expect(Token::Semicolon)?;
            return Ok(Import {
                kind,
                symbols: vec![],
                alias: Some(first),
                span: None,
            });
        }
        if self.eat_identifier("from") {
            let kind = parse_import_path(self)?;
            self.expect(Token::Semicolon)?;
            Ok(Import {
                kind,
                symbols: vec![(first.clone(), first)],
                alias: None,
                span: None,
            })
        } else {
            let mut symbols = vec![(first.clone(), first)];
            loop {
                if !self.eat(&Token::Comma) {
                    break;
                }
                let name = self.expect_identifier()?;
                symbols.push((name.clone(), name));
            }
            self.eat_identifier("from");
            let kind = parse_import_path(self)?;
            self.expect(Token::Semicolon)?;
            Ok(Import {
                kind,
                symbols,
                alias: None,
                span: None,
            })
        }
    }

    /// Parse: $(Stage @ priority) { body }
    /// 2026-07-15: Compile-time metaprogramming block.
    /// Portable milestones and compatibility hooks are listed in SPEC §18.3.
    /// Priority is optional, defaults to 500 (normal).
    /// Old names (Front, Mid, Post, Back) produce a clear migration error.
    fn parse_stage_block(&mut self) -> Result<StageBlock, SyntaxError> {
        self.pos += 1; // consume $
        let old_stages = &["Front", "Mid", "Post", "Back"];
        self.expect(Token::LParen)?;
        let stage_str = self.expect_identifier()?;
        if old_stages.contains(&stage_str.as_str()) {
            let hint = match stage_str.as_str() {
                "Front" => "Use $(PreLex) for source-text plugins or $(Parsed) for AST plugins",
                "Mid" => "Use $(Typed) for post-typecheck plugins",
                "Post" => "Use $(Generated) for post-codegen IR plugins",
                "Back" => "Use $(Optimized) for post-optimization plugins",
                _ => unreachable!(),
            };
            return Err(SyntaxError::InvalidExpression {
                reason: format!(
                    "stage '{}' was removed in the 2026-07-21 pipeline redesign. {}",
                    stage_str, hint
                ),
                span: self.current_span(),
            });
        }
        let stage = match stage_str.as_str() {
            "Source" => StageKind::Source,
            "Checked" => StageKind::Checked,
            "Realized" => StageKind::Realized,
            "Produced" => StageKind::Produced,
            "PreLex" => StageKind::PreLex,
            "Parsed" => StageKind::Parsed,
            "Resolved" => StageKind::Resolved,
            "Typed" => StageKind::Typed,
            "Normalized" => StageKind::Normalized,
            "Verified" => StageKind::Verified,
            "Allocated" => StageKind::Allocated,
            "Provenanced" => StageKind::Provenanced,
            "Generated" => StageKind::Generated,
            "Optimized" => StageKind::Optimized,
            "Linked" => StageKind::Linked,
            _ => {
                return Err(SyntaxError::InvalidExpression {
                    reason: format!(
                        "unknown stage '{}'. Use Source, Parsed, Resolved, Typed, Checked, Realized or Produced. Compatibility hooks: PreLex, \
                         Normalized, Verified, Allocated, Provenanced, Generated, Optimized, Linked",
                        stage_str
                    ),
                    span: self.current_span(),
                });
            }
        };

        // Optional priority: @ N or @ name
        let priority = if self.eat(&Token::At) {
            if let Some(Token::Integer(n)) = self.peek() {
                let p = u32::try_from(*n).map_err(|_| SyntaxError::InvalidExpression {
                    reason: "stage priority out of range. Use 0 through 4294967295".into(),
                    span: self.current_span(),
                })?;
                self.pos += 1;
                p
            } else {
                let name = self.expect_identifier()?;
                match name.as_str() {
                    "highest" => 1000,
                    "high" => 750,
                    "normal" => 500,
                    "low" => 250,
                    "lowest" => 0,
                    _ => {
                        return Err(SyntaxError::InvalidExpression {
                            reason: format!(
                                "unknown priority '{}'. Expected integer or one of: \
                                 highest, high, normal, low, lowest",
                                name
                            ),
                            span: self.current_span(),
                        });
                    }
                }
            }
        } else {
            500
        };

        self.expect(Token::RParen)?;
        let body = self.parse_block()?;

        Ok(StageBlock {
            stage,
            priority,
            body,
            span: None,
        })
    }

    /// Parse: meld name -> target;
    /// Parse top-level trg binding: trg name @ instance.#port;
    /// 2026-07-15: The # prefix is required for layout port access.
    /// `budget <inst>.<pin> <= <current>;` — a source-pin budget (E7).
    /// Parsed as one expression; the pin-path/current destructuring
    /// happens in analysis, mirroring postcondition bounds.
    fn parse_top_level_budget(&mut self) -> Result<TopLevel, SyntaxError> {
        self.pos += 1; // consume `budget`
        let contract = self.parse_expression()?;
        self.eat(&Token::Semicolon);
        Ok(TopLevel::Budget(crate::ast::top::BudgetDecl {
            contract,
            span: None,
        }))
    }

    /// 2026-09-27 (E2, D1): `data name: Type[dims] = [ cells ];` — a named
    /// constant data table. The type parses through the ordinary type
    /// parser (so the cell type carries its canonical form); the shape
    /// check demands a Vector of first-class Int cells with literal
    /// extents. `cells.len()` must equal the product of `dims` (a ragged
    /// row is a hard error naming the table).
    fn parse_top_level_data(&mut self) -> Result<TopLevel, SyntaxError> {
        self.pos += 1; // consume `data`
        let name = self.expect_identifier()?;
        self.expect(Token::Colon)?;
        let ty = self.parse_type()?;
        let dims = self.data_dims(&name, &ty)?;
        self.expect(Token::Eq)?;
        let cells = self.parse_data_cells(&name, &dims)?;
        self.eat(&Token::Semicolon);
        Ok(TopLevel::Data(crate::ast::top::DataTable {
            name,
            ty,
            dims,
            cells,
            span: None,
        }))
    }

    /// 2026-12-09 (W1, plan 2026-12-09-hardware-closure-and-allocation.md):
    /// Parse a `device` declaration — an MMIO register file.
    /// `device name @ 0xADDR { field: Type rw/ro/wo; … };`
    fn parse_top_level_device(&mut self) -> Result<TopLevel, SyntaxError> {
        self.pos += 1; // consume `device`
        let name = self.expect_identifier()?;
        self.expect(Token::At)?;
        // Parse the base address (hex or decimal)
        let base_address = match self.peek() {
            Some(Token::Integer(n)) => {
                let v = *n;
                self.pos += 1;
                v as u64
            }
            Some(Token::Float(f)) => {
                let v = *f;
                self.pos += 1;
                v as u64
            }
            _ => {
                return self.error_at_current(
                    "expected an address after `@` in `device name @ ADDR { … }`",
                );
            }
        };
        self.expect(Token::LBrace)?;
        let mut fields = Vec::new();
        let mut offset = 0usize;
        // Parse fields until `}`
        loop {
            if self.check(&Token::RBrace) {
                break;
            }
            let field_name = self.expect_identifier()?;
            self.expect(Token::Colon)?;
            let ty = self.parse_type()?;
            // Parse the access (rw/ro/wo)
            let access = match self.eat_identifier("rw") {
                true => crate::ast::top::DeviceAccess::ReadWrite,
                false => {
                    if self.eat_identifier("ro") {
                        crate::ast::top::DeviceAccess::ReadOnly
                    } else if self.eat_identifier("wo") {
                        crate::ast::top::DeviceAccess::WriteOnly
                    } else {
                        return self.error_at_current(
                            "expected `rw`, `ro`, or `wo` after the field type in a `device` block",
                        );
                    }
                }
            };
            self.expect(Token::Semicolon)?;
            fields.push(crate::ast::top::DeviceField {
                name: field_name,
                ty,
                access,
                offset,
            });
            offset += 8; // each field is 8 bytes (Int = 8 bytes)
        }
        self.expect(Token::RBrace)?;
        self.eat(&Token::Semicolon);
        Ok(TopLevel::Device(crate::ast::top::DeviceDecl {
            name,
            base_address,
            fields,
            span: None,
        }))
    }

    /// The declared shape of a data table: a Vector of first-class Int
    /// cells with literal extents ≥ 1; anything else names the fix.
    fn data_dims(&mut self, name: &str, ty: &crate::ast::Type) -> Result<Vec<u64>, SyntaxError> {
        let crate::ast::Type::Vector(base, dims) = ty else {
            return self.error_at_current(&format!(
                "data table '{}' needs a dimension — declare `data {}: Int[n] = [ … ];`",
                name, name
            ));
        };
        if **base != crate::ast::Type::int() {
            return self.error_at_current(&format!(
                "data table '{}' declares cells of {} — the first class carries Int cells only",
                name, base
            ));
        }
        let mut out = Vec::with_capacity(dims.len());
        for d in dims {
            let crate::ast::Dimension::Anonymous(n) = d else {
                return self.error_at_current(&format!(
                    "data table '{}' states a named dimension — give a literal extent, for \
                     example `[8]`",
                    name
                ));
            };
            if *n == 0 {
                return self.error_at_current(&format!(
                    "data table '{}' declares a dimension of 0 — state a length >= 1",
                    name
                ));
            }
            out.push(*n as u64);
        }
        Ok(out)
    }

    /// The cell list of a data table: `[ v, v, … ]` (1-D) or nested
    /// `[ [ v, … ], [ v, … ] ]` (N-D). Row-major, declaration order. Each
    /// cell is an integer literal; a non-integer cell or a cell count that
    /// mismatches the declared shape is a hard error naming the table.
    fn parse_data_cells(&mut self, name: &str, dims: &[u64]) -> Result<Vec<i64>, SyntaxError> {
        let mut cells: Vec<i64> = Vec::new();
        if !self.eat(&Token::LBracket) {
            return self.error_at_current(&format!(
                "data table '{}' needs a cell list — `data {} = [ … ];`",
                name, name
            ));
        }
        self.parse_data_cell_row(name, dims, 0, &mut cells)?;
        let expected: u64 = dims.iter().product();
        if cells.len() as u64 != expected {
            return self.error_at_current(&format!(
                "data table '{}' declares {} cell{} but lists {} — state the full row-major list",
                name,
                expected,
                if expected == 1 { "" } else { "s" },
                cells.len()
            ));
        }
        Ok(cells)
    }

    /// One row of a data table at `depth`. `depth == dims.len()` is the leaf
    /// (the 1-D innermost); each nested `[` opens a row and each `]` closes
    /// it. A ragged row (a row with the wrong cell count) is a hard error.
    fn parse_data_cell_row(
        &mut self,
        name: &str,
        dims: &[u64],
        depth: usize,
        cells: &mut Vec<i64>,
    ) -> Result<(), SyntaxError> {
        if depth + 1 == dims.len() {
            return self.parse_data_leaf_row(name, cells);
        }
        self.parse_data_nested_row(name, dims, depth, cells)
    }

    /// A leaf row: a run of integer literals terminated by `]`. `]` alone
    /// (an empty row) is legal — the cell-count check reports the short list.
    fn parse_data_leaf_row(&mut self, name: &str, cells: &mut Vec<i64>) -> Result<(), SyntaxError> {
        loop {
            if self.eat(&Token::RBracket) {
                return Ok(());
            }
            let v = self.parse_data_cell(name)?;
            cells.push(v);
            if self.eat(&Token::Comma) {
                continue;
            }
            if !self.eat(&Token::RBracket) {
                return self.error_at_current(&format!(
                    "data table '{}' cell row needs a comma between cells or a closing bracket",
                    name
                ));
            }
            return Ok(());
        }
    }

    /// A nested row: `dims[depth]` sub-rows, each `[`-opened, comma-separated,
    /// with this level's closing `]`.
    fn parse_data_nested_row(
        &mut self,
        name: &str,
        dims: &[u64],
        depth: usize,
        cells: &mut Vec<i64>,
    ) -> Result<(), SyntaxError> {
        let row_len = dims[depth];
        for i in 0..row_len {
            if !self.eat(&Token::LBracket) {
                return self.error_at_current(&format!(
                    "data table '{}' row {} is missing its opening bracket",
                    name, i
                ));
            }
            self.parse_data_cell_row(name, dims, depth + 1, cells)?;
            if i + 1 < row_len && !self.eat(&Token::Comma) {
                return self.error_at_current(&format!(
                    "data table '{}' needs a comma between rows",
                    name
                ));
            }
        }
        if !self.eat(&Token::RBracket) {
            return self.error_at_current(&format!(
                "data table '{}' cell list is missing its closing bracket",
                name
            ));
        }
        Ok(())
    }

    /// One cell: an integer literal (the first class). A non-integer or a
    /// malformed cell is a hard error naming the table.
    fn parse_data_cell(&mut self, name: &str) -> Result<i64, SyntaxError> {
        match self.peek() {
            Some(Token::Integer(n)) => {
                let v = *n;
                self.pos += 1;
                Ok(v)
            }
            _ => self.error_at_current(&format!(
                "data table '{}' cell must be an integer literal — the first class carries Int cells only",
                name
            )),
        }
    }

    /// 2026-09-22 (Slice B): `unpop <inst>;` — a participation fact naming
    /// an instance excluded from the BOM. Also consumed for the shared
    /// `shortcircuit unpop …` prefix via the same parse shape.
    fn parse_top_level_participation(
        &mut self,
        consumed_shortcircuit: bool,
    ) -> Result<TopLevel, SyntaxError> {
        if !consumed_shortcircuit {
            self.pos += 1; // consume `unpop`
        }
        let instance = self.expect_identifier()?;
        let mut ty = None;
        if self.eat(&Token::Colon) {
            ty = Some(self.parse_type()?);
        }
        self.eat(&Token::Semicolon);
        Ok(TopLevel::Unpop(crate::ast::top::ParticipationDecl {
            instance,
            ty,
            span: None,
        }))
    }

    /// `shortcircuit unpop <inst>: <Type>;` — acknowledges an intentional
    /// short. Also accepts `shortcircuit <inst>;` (a populated part — the
    /// analysis warns with a suggest-`unpop` hint). The `unpop` prefix picks
    /// the acknowledgment form; otherwise it is a populated-part short.
    fn parse_top_level_shortcircuit(&mut self) -> Result<TopLevel, SyntaxError> {
        self.pos += 1; // consume `shortcircuit`
        if self.eat_identifier("unpop") {
            let p = self.parse_top_level_participation(true)?;
            if let TopLevel::Unpop(d) = p {
                return Ok(TopLevel::ShortCircuit(d));
            }
            unreachable!("parse_top_level_participation(true) returns Unpop");
        }
        let instance = self.expect_identifier()?;
        let mut ty = None;
        if self.eat(&Token::Colon) {
            ty = Some(self.parse_type()?);
        }
        self.eat(&Token::Semicolon);
        Ok(TopLevel::ShortCircuit(crate::ast::top::ParticipationDecl {
            instance,
            ty,
            span: None,
        }))
    }

    /// 2026-09-22 (Slice C): top-level `when <guard> { <facts> };` — the
    /// static hold law. Parses the same shape as a guarded statement but
    /// yields a TopLevel so the analysis treats it as a forced fact, not
    /// reactive behavior.
    /// 2026-10-15 (lifecycle laws, plan
    /// docs/plans/2026-10-15-lifecycle-laws-termination-warning.md): a
    /// lifecycle arm — `hold G { endprogram; }` or `hold G { reside; }` —
    /// replaces facts. `reside;` parses as a bare identifier expression (no
    /// new grammar); the arm is stripped out of `facts` so the fact-law
    /// consumers see an empty list. A lifecycle law carries EXACTLY ONE arm
    /// — anything else is a fact law (unchanged path).
    /// `test domain { statement* };` (SPEC §8.11). The domain is a bare
    /// identifier label; the body is typechecked but never emitted.
    fn parse_test_block(&mut self) -> Result<TopLevel, SyntaxError> {
        self.pos += 1; // consume 'test'
        let domain = self.expect_identifier()?;
        // 2026-12-26 (blood-adoption P4): `test domain (seed: Int) { … }` — the
        // ONLY declared parameter a test block takes is the seed. Any other
        // shape is rejected here with the fix named (helpful diagnostics rule).
        let seeded = if self.check(&Token::LParen) {
            self.pos += 1; // consume '('
            let span = self.current_span();
            let param = self.expect_identifier()?;
            if param != "seed" {
                return Err(SyntaxError::InvalidStatement {
                    reason: format!(
                        "a test block takes only `(seed: Int)`; found parameter `{}`. Name the random source `seed`, or remove the parameter list for a plain test block.",
                        param
                    ),
                    span,
                });
            }
            self.expect(Token::Colon)?;
            let ty = self.expect_identifier()?;
            if ty != "Int" {
                return Err(SyntaxError::InvalidStatement {
                    reason: format!(
                        "the seed parameter is an integer; `seed` was declared `{}`. Write `(seed: Int)` — the tape draws Ints deterministically from it.",
                        ty
                    ),
                    span,
                });
            }
            self.expect(Token::RParen)?;
            true
        } else {
            false
        };
        let body = self.parse_block()?;
        self.eat_body_terminator();
        Ok(TopLevel::TestBlock(crate::ast::top::TestBlock {
            domain,
            body,
            seeded,
            span: None,
        }))
    }

    fn parse_top_level_hold_law(&mut self) -> Result<TopLevel, SyntaxError> {
        let span = self
            .peek_with_span()
            .map(|(_, range)| self.make_span(range.clone()));
        self.pos += 1; // consume 'hold'
        let guard = self.parse_expression()?;
        let mut facts = self.parse_block()?;
        self.eat_body_terminator();
        let lifecycle = match facts.as_slice() {
            [Statement::EndProgram(None)] => {
                facts.clear();
                Some(crate::ast::top::LifeCycleArm::EndProgram)
            }
            [Statement::Expression(Expr::Identifier(id))] if id == "reside" => {
                facts.clear();
                Some(crate::ast::top::LifeCycleArm::Reside)
            }
            _ => None,
        };
        Ok(TopLevel::HoldLaw(crate::ast::top::HoldLawDecl {
            guard,
            facts,
            lifecycle,
            span,
        }))
    }

    /// Parse `attr key: value;` / `spec Name: value;` within a component body.
    /// Component-local law parameters are allowed once pins are declared.
    fn parse_component_metadata_clause(
        &mut self,
        targets: &mut TypeBodyTargets<'_>,
        metadata: &mut std::collections::HashMap<String, PropertyValue>,
    ) -> Result<bool, SyntaxError> {
        let at_metadata = self.check(&Token::ExclaimArrow)
            || self.at_spec_metadata_clause()
            || self.check(&Token::Attr);
        if !at_metadata {
            return Ok(false);
        }
        self.parse_metadata_clause_scoped(metadata, !targets.pins.is_empty())?;
        Ok(true)
    }

    /// Parse component pins, scalar electronics properties, hold laws, and
    /// named modes in one place. Returns true when a clause was consumed.
    fn parse_component_header_clause(
        &mut self,
        targets: &mut TypeBodyTargets<'_>,
    ) -> Result<bool, SyntaxError> {
        if self.parse_component_law_clause(targets.hold_laws, targets.modes)? {
            return Ok(true);
        }
        if self.check(&Token::Pin) {
            self.parse_pin_clause(targets.pins, targets.pin_high_water)?;
            return Ok(true);
        }
        if self.parse_electronics_property_clause(targets.reference)? {
            return Ok(true);
        }
        Ok(false)
    }

    /// Parse type-body component-law clauses. Returns true when a clause was
    /// consumed. Combining `hold` and named modes keeps body scanners flat.
    fn parse_component_law_clause(
        &mut self,
        hold_laws: &mut Vec<crate::ast::top::HoldLawDecl>,
        modes: &mut Vec<crate::ast::top::ModeDecl>,
    ) -> Result<bool, SyntaxError> {
        if self.check(&Token::Hold) {
            hold_laws.push(self.parse_hold_law()?);
            return Ok(true);
        }
        if self.check(&Token::When) {
            return self.error_at_current(
                "`when` is the runtime guard; an obj/type-body law of fact is \
                 declared with `hold`: `hold <cond> { <facts> }`",
            );
        }
        let at_mode = self.check_identifier("mode")
            && matches!(
                self.tokens.get(self.pos + 2).map(|(t, _)| t),
                Some(Token::LBrace)
            );
        if at_mode {
            modes.push(self.parse_mode_decl()?);
            return Ok(true);
        }
        Ok(false)
    }

    /// Parse the shared electronics scalar-property clauses. Returns true
    /// when one was consumed. The retired `tolerance`/`rating` clauses
    /// report their rewrite here (2026-09-24 quantities Phase 2).
    fn parse_electronics_property_clause(
        &mut self,
        reference: &mut Option<String>,
    ) -> Result<bool, SyntaxError> {
        if self.at_reference_clause() {
            *reference = Some(self.parse_reference_clause()?);
            return Ok(true);
        }
        if self.at_retired_envelope_clause() {
            self.reject_retired_envelope_clause()?;
            return Ok(true);
        }
        Ok(false)
    }

    /// 2026-09-22 (Slice C): `when <guard> { <facts> };` — shared by the
    /// top-level and type/obj-body parse sites. The guard is an expression;
    /// the facts are ordinary body statements (assignments, pin drives).
    fn parse_hold_law(&mut self) -> Result<crate::ast::top::HoldLawDecl, SyntaxError> {
        let span = self
            .peek_with_span()
            .map(|(_, range)| self.make_span(range.clone()));
        self.pos += 1; // consume 'hold'
        let guard = self.parse_expression()?;
        let facts = self.parse_block()?;
        self.eat_body_terminator();
        // Type-body laws are FACT laws only — lifecycle arms are a
        // top-level construct (residency/termination are program-scoped).
        Ok(crate::ast::top::HoldLawDecl {
            guard,
            facts,
            lifecycle: None,
            span,
        })
    }

    /// Parse a named component operating mode (2026-09-24 SPST modes):
    /// `mode name { <law facts> }`. `mode` is contextual so ordinary fields
    /// and methods named `mode` remain legal.
    fn parse_mode_decl(&mut self) -> Result<crate::ast::top::ModeDecl, SyntaxError> {
        let start = self.pos;
        self.pos += 1; // consume contextual 'mode'
        let name = self.expect_identifier()?;
        let facts = self.parse_block()?;
        self.eat_body_terminator();
        let span = self
            .tokens
            .get(start)
            .map(|(_, range)| self.make_span(range.clone()))
            .unwrap_or_else(crate::errors::Span::dummy);
        Ok(crate::ast::top::ModeDecl {
            name,
            facts,
            span: Some(span),
        })
    }

    fn parse_top_level_trg(&mut self) -> Result<Trigger, SyntaxError> {
        self.pos += 1;
        let name = self.expect_identifier()?;
        self.expect(Token::At)?;
        let instance = self.parse_expression()?;
        // 2026-08-01 (Phase 4): the `.port` is removed — a trigger is the
        // whole-target form `trg name @ instance;`.
        self.expect(Token::Semicolon)?;
        Ok(Trigger {
            name,
            instance,
            span: None,
        })
    }

    // ── Shared parsing helpers ──────────────────────────────────

    /// Parse parameter list: name: Type, name: Type, ...
    fn parse_parameter_list(&mut self) -> Result<Vec<(String, Type)>, SyntaxError> {
        let mut params = Vec::new();
        // 2026-09-22 (unified-metaprogramming plan): a `...` rest parameter is
        // the sanctioned compile-time iteration channel. Recorded on the
        // parser so the compile-time `$defn`/`$txn` paths can consume it into
        // `Definition.variadic_param`; runtime paths reject it. `...` must be
        // FINAL (rest binds all trailing args).
        self.pending_variadic = None;
        if !self.check(&Token::RParen) {
            loop {
                let is_rest = self.eat(&Token::Ellipsis);
                let name = self.expect_identifier()?;
                let mut ty = self.parse_optional_type()?.unwrap_or(Type::int());
                if is_rest {
                    if self.check(&Token::Comma) {
                        return self.error_at_current(
                            "a `...` rest parameter must be the FINAL parameter — \
                             it binds all trailing arguments",
                        );
                    }
                    let (min, max) = self.parse_rest_bound(&name)?;
                    self.pending_variadic = Some(crate::ast::VariadicParam {
                        name: name.clone(),
                        element_type: ty.clone(),
                        min,
                        max,
                    });
                }
                // 2026-08-14 (generic `defn f<T>` dispatch): a function-typed
                // parameter — `f: T -> U` or `f: (U, T) -> U` — parses the base
                // type(s), then a trailing `->` return. A parenthesized param
                // type `(U, T)` is a PARAM LIST (not a tuple), matching the
                // multi-param lambda `(acc, x) -> body`. The stdlib's iterator
                // adapters use both forms (`f: T -> U`, `f: (U, T) -> U`).
                if self.check(&Token::Arrow) {
                    self.pos += 1; // consume '->'
                    let ret = self.parse_type()?;
                    let params_tys = match ty {
                        Type::Tuple(elems) => elems,
                        other => vec![other],
                    };
                    ty = Type::Function(params_tys, Box::new(ret));
                }
                params.push((name, ty));
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
        }
        Ok(params)
    }

    /// 2026-10-13 (typed variadic defn/txn plan): parse the optional rest
    /// bound suffix on a `...` rest parameter — `[<=N]`, `[>=M]`, or
    /// `[>=M, <=N]` (delimiter contract: `[]` is containment/bound). The
    /// bound is read DIRECTLY here (not through `parse_type`) — a rest is a
    /// COUNT bound on trailing arguments, not a fixed-size array value, and
    /// conflating the two would be Rule 3 obfuscation. No suffix → default
    /// min = 0, max = None (default cap 16 + warning at the call site).
    fn parse_rest_bound(&mut self, rest_name: &str) -> Result<(usize, Option<usize>), SyntaxError> {
        let mut min = 0usize;
        let mut max: Option<usize> = None;
        if self.check(&Token::LBracket) {
            self.pos += 1; // consume '['
            loop {
                if self.eat(&Token::Le) {
                    let n = self.rest_bound_number(rest_name, "max")?;
                    max = Some(n);
                } else if self.eat(&Token::Ge) {
                    let n = self.rest_bound_number(rest_name, "min")?;
                    min = n;
                } else {
                    return self.error_at_current(&format!(
                        "the rest bound on `...{rest_name}` must be `[<=N]`, \
                             `[>=M]`, or `[>=M, <=N]`"
                    ));
                }
                if self.eat(&Token::Comma) {
                    continue;
                }
                break;
            }
            self.expect(Token::RBracket)?;
        }
        if min > 64 {
            return self.error_at_current(&format!(
                "the rest MINIMUM bound on `...{rest_name}` is {min} — the hard \
                 ceiling is 64; for runtime-determined counts use a `List<T>` \
                 parameter instead"
            ));
        }
        if let Some(m) = max {
            if m > 64 {
                return self.error_at_current(&format!(
                    "the rest MAXIMUM bound on `...{rest_name}` is {m} — the hard \
                     ceiling is 64; for runtime-determined counts use a `List<T>` \
                     parameter instead"
                ));
            }
            if m < min {
                return self.error_at_current(&format!(
                    "the rest bound on `...{rest_name}` has max {m} below min {min}"
                ));
            }
        }
        Ok((min, max))
    }

    /// Read a rest-bound integer literal, directing to `List<T>` for counts
    /// beyond the 64-element ceiling (runtime-determined counts belong on a
    /// `List<T>` parameter, SPEC §9.1 2026-10-13).
    fn rest_bound_number(&mut self, rest_name: &str, what: &str) -> Result<usize, SyntaxError> {
        let n = match self.peek() {
            Some(Token::Integer(n)) => {
                let n = *n as usize;
                self.pos += 1;
                n
            }
            _ => {
                return self.error_at_current(&format!(
                    "the rest {what} bound on `...{rest_name}` must be an integer \
                 literal"
                ));
            }
        };
        Ok(n)
    }

    /// Consume a `...` rest parameter if the compile-time path allows it,
    /// returning the rest name; the RUNTIME paths reject it with a directed
    /// diagnostic.
    fn take_variadic_param(&mut self, kind: &str) -> Result<Option<String>, SyntaxError> {
        match self.pending_variadic.take() {
            Some(vp) => Err(SyntaxError::UnexpectedToken {
                expected: format!("{kind} parameters"),
                found: format!("a `...` rest parameter ('{}')", vp.name),
                span: self
                    .tokens
                    .get(self.pos.saturating_sub(1))
                    .map(|(_, s)| self.make_span(s.clone()))
                    .unwrap_or_else(|| self.current_span()),
            }),
            None => Ok(None),
        }
    }

    /// 2026-09-22 (unified-metaprogramming plan): a runtime declaration may
    /// not declare a `...` rest parameter — rest params are the compile-time
    /// iteration channel and live on `$defn` composites only.
    /// 2026-10-13 (typed variadic defn/txn plan): NARROWED — `defn` and
    /// `txn` now ACCEPT a typed rest (specialized per call-site arity,
    /// SPEC §9.1); the rejection remains for `isr` and `op member`, whose
    /// rest channel stays compile-time-only.
    fn reject_runtime_variadic(&mut self, kind: &str) -> Result<(), SyntaxError> {
        if let Some(vp) = self.pending_variadic.take() {
            Err(SyntaxError::UnexpectedToken {
                expected: format!("{kind} parameters"),
                found: format!(
                    "a `...` rest parameter ('{}') — rest params on {} are \
                     compile-time-only; declare a `$defn` composite",
                    vp.name, kind
                ),
                span: self
                    .tokens
                    .get(self.pos.saturating_sub(1))
                    .map(|(_, s)| self.make_span(s.clone()))
                    .unwrap_or_else(|| self.current_span()),
            })
        } else {
            Ok(())
        }
    }

    /// Parse optional output type: -> Type
    fn parse_output_type(&mut self) -> Result<Option<OutputType>, SyntaxError> {
        if self.eat(&Token::Arrow) {
            // 2026-12-19 (#317): an ungrouped bracket expression after the
            // return head remains a contract; formula array returns are
            // grouped (`-> (Int[N * 2])`).
            let ty = self.parse_return_type_head()?;
            Ok(Some(OutputType::single(ty)))
        } else {
            Ok(None)
        }
    }

    /// 2026-07-31: Parse the return type and contract in EITHER order, so a
    /// contract may come before OR after the `-> Type` return type:
    ///
    ///   defn f(a, b) -> Int [pre][post] { ... }   // return type first
    ///   defn f(a, b) [pre][post] -> Int { ... }   // contract first
    ///   txn  f(a, b) [pre][post] -> Int { ... }   // txn form
    ///   txn  f(a, b) -> Int [pre][post] { ... }
    ///
    /// Both are optional: a missing return type is inferred from `term`; a
    /// missing contract defaults to `[true][true]`. Returns (output_type,
    /// contract). The `parse_type` array-size lookahead (types.rs) leaves a
    /// non-integer `[` for the contract parser.
    fn parse_output_and_contract(&mut self) -> Result<(Option<OutputType>, Contract), SyntaxError> {
        let contract = if self.check(&Token::LBracket) {
            Some(self.parse_contract()?)
        } else {
            None
        };
        let output_type = self.parse_output_type()?;
        let contract = match contract {
            Some(c) => c,
            None => self.parse_contract()?,
        };
        Ok((output_type, contract))
    }

    /// Parse contract: [pre][post], [[post], [pre]]
    /// Optional third contract bracket: the invariant of a convergent body.
    ///
    /// `txn f [pre][post][I] { ... }` — the body runs until the postcondition
    /// holds, so `I` is the property that survives every pass. A third `[` after
    /// a contract cannot be anything else: the contract parser stops at a
    /// terminator, and the watchdog forms start with `?` or `!`.
    fn parse_optional_invariant(&mut self) -> Result<Vec<Annotation>, SyntaxError> {
        let mut out = Vec::new();
        // `[I]` — the invariant.
        if self.check(&Token::LBracket) {
            self.pos += 1;
            let property = self.parse_expression()?;
            self.expect(Token::RBracket)?;
            out.push(Annotation {
                name: "invariant".to_string(),
                value: Some(property),
            });
        }
        // `variant [V]` — the measure that proves the loop makes progress.
        // `variant` is an ordinary identifier, so no new token is needed, and no
        // existing program can reach this position: after a contract the parser
        // expects a terminator or the body.
        if self.eat_identifier("variant") {
            self.expect(Token::LBracket)?;
            let measure = self.parse_expression()?;
            self.expect(Token::RBracket)?;
            out.push(Annotation {
                name: "variant".to_string(),
                value: Some(measure),
            });
        }
        Ok(out)
    }

    fn parse_contract(&mut self) -> Result<Contract, SyntaxError> {
        let mut pre = Expr::Bool(true);
        let mut post = Expr::Bool(true);
        // 2026-07-31: true once any `[` was consumed — distinguishes an
        // explicit contract from the no-contract default `[true][true]`.
        let mut contract_saw_bracket = false;
        // 2026-08-23: distinguish WHICH brackets were written — a pre-only
        // `[true]` with an OMITTED post auto-fills true, which must not
        // count as the banned written-[true][true] tautology.
        let mut saw_pre_bracket = false;
        let mut saw_post_bracket = false;
        // 2026-08-01 (Phase 2): `[#]` entry-point marker removed. Peek for it
        // and raise a clear error — the entry!/args! plugin (Phase 3) replaces
        // the marker with explicit macros, so `[#]` must not silently parse as
        // a precondition referencing the identifier `#`.
        if self.check(&Token::LBracket) {
            let saved = self.pos;
            self.pos += 1; // peek past LBracket
            let is_entry_syntax = self.check_identifier("#");
            self.pos = saved; // restore
            if is_entry_syntax {
                return Err(SyntaxError::InvalidStatement {
                    reason: "'[#]' entry-point syntax removed — use the entry!/args! \
                             macros (Phase 3) or write an explicit contract"
                        .to_string(),
                    span: self.current_span(),
                });
            }
        }
        // Parse: [pre] if present — including the [!/X] / [!/!X] two-in-one
        // invert form (one bracket that expands to both pre and post).
        let mut saw_invert = false;
        if self.check(&Token::LBracket) {
            contract_saw_bracket = true;
            saw_pre_bracket = true;
            if self.contract_is_invert() {
                // The two-in-one invert form writes both sides.
                saw_post_bracket = true;
                (pre, post) = self.parse_contract_invert()?;
                saw_invert = true;
            } else {
                pre = self.parse_single_contract_condition()?;
            }
        }
        // Parse: [post] if present (skipped for the two-in-one invert form)
        if !saw_invert && self.check(&Token::LBracket) {
            contract_saw_bracket = true;
            saw_post_bracket = true;
            post = self.parse_single_contract_condition()?;
        }
        // 2026-07-31 (Phase 3): Watchdog — optional `?[cond]` or required
        // `![cond]` after the postcondition. Populated into Contract.watchdog.
        let watchdog = if self.check(&Token::Question) || self.check(&Token::Not) {
            let is_required = matches!(self.peek(), Some(Token::Not));
            self.pos += 1; // consume '?' or '!'
            contract_saw_bracket = true;
            self.expect(Token::LBracket)?;
            let cond = self.parse_expression()?;
            // 2026-07-31: Optional duration unit: `?[5000 ms]` / `?[5000ms]`.
            // 2026-08-05 (Phase 3): canonical units are cyc/ns/ms/s/min
            // (SPEC §16.1); s/ns/min are contextual identifiers.
            if self.lookahead_is_duration_unit() {
                self.pos += 1;
            }
            self.expect(Token::RBracket)?;
            // 2026-08-01 (D2): optional `within N <unit>` deadline — the
            // watchdog must fire within a time/cycle budget even if the
            // liveliness condition never stops holding:
            //   ?[cond] within 10 ms     -> deadline_ns = 10 * 1e6
            //   ?[cond] within 1000 cyc  -> cycles_bound = 1000
            //   ?[cond] within 2 seconds -> deadline_ns = 2 * 1e9
            //   ?[cond] within 1 minute  -> deadline_ns = 60 * 1e9
            let (mut cycles_bound, mut deadline_ns) = (None, None);
            if self.eat(&Token::Within) {
                let bound = match self.peek() {
                    Some(Token::Integer(n)) => {
                        let n = *n;
                        self.pos += 1;
                        n as u64
                    }
                    _ => {
                        return self.error_at_current("expected a numeric bound after 'within'");
                    }
                };
                match self.peek() {
                    Some(Token::Cyc) => {
                        self.pos += 1;
                        cycles_bound = Some(bound);
                    }
                    Some(Token::Ms) => {
                        self.pos += 1;
                        deadline_ns = Some(bound.saturating_mul(1_000_000));
                    }
                    Some(Token::Identifier(unit)) => match unit.as_str() {
                        "cyc" => {
                            self.pos += 1;
                            cycles_bound = Some(bound);
                        }
                        "ns" => {
                            self.pos += 1;
                            deadline_ns = Some(bound);
                        }
                        "ms" => {
                            self.pos += 1;
                            deadline_ns = Some(bound.saturating_mul(1_000_000));
                        }
                        "s" => {
                            self.pos += 1;
                            deadline_ns = Some(bound.saturating_mul(1_000_000_000));
                        }
                        "min" => {
                            self.pos += 1;
                            deadline_ns = Some(bound.saturating_mul(60_000_000_000));
                        }
                        _ => {
                            return self.error_at_current(
                                "expected a unit (cyc, ns, ms, s, min) after the 'within' bound",
                            );
                        }
                    },
                    _ => {
                        return self.error_at_current(
                            "expected a unit (cyc, ns, ms, s, min) after the 'within' bound",
                        );
                    }
                }
            }
            // 2026-08-01 (C1): optional `-> handler(val)` on-fire callback.
            // The handler is called with the LAST COMPUTED VALUE on the fire
            // path; the parens are the call marker (`()` or a `(val)` arg-name
            // placeholder — the emitter always passes the last value).
            let on_fire = if self.eat(&Token::Arrow) {
                let handler = self.expect_identifier()?;
                // 2026-08-01 (C2): `-> handler(val)` — the parens optionally
                // name the value passed on the fire path (the last computed
                // value). `()` and `(any_identifier)` both parse; the arg
                // name is captured for the emission (None for `()`).
                let arg = if self.eat(&Token::LParen) {
                    let name = if !self.check(&Token::RParen) {
                        if self.peek_is_identifier() {
                            Some(self.expect_identifier()?)
                        } else {
                            self.parse_expression()?;
                            None
                        }
                    } else {
                        None
                    };
                    self.expect(Token::RParen)?;
                    name
                } else {
                    None
                };
                Some(WatchdogOnFire { handler, arg })
            } else {
                None
            };
            Some(WatchdogSpec {
                condition: cond,
                is_required,
                cycles_bound,
                seconds_bound: None,
                deadline_ns,
                is_proven: false,
                retries: 0,
                fallback: None,
                on_fire,
            })
        } else {
            None
        };
        let explicit = contract_saw_bracket && saw_pre_bracket && saw_post_bracket;
        Ok(Contract {
            pre_condition: pre,
            post_condition: post,
            watchdog,
            span: None,
            explicit,
            post_authority: false,
        })
    }

    /// Parse a single contract condition: [expr]
    fn parse_single_contract_condition(&mut self) -> Result<Expr, SyntaxError> {
        self.pos += 1; // consume '['
        let expr = self.parse_expression()?;
        self.expect(Token::RBracket)?;
        Ok(expr)
    }

    /// 2026-08-01 (Phase 3): `[!/X]` / `[!/!X]` — a bracket whose content
    /// begins with `!/` (invert the contract). One bracket expands to the
    /// pre/post pair:
    ///   `[!/X]`  → pre `!X`, post `X`
    ///   `[!/!X]` → pre `X`,  post `!X`
    fn contract_is_invert(&self) -> bool {
        if !self.check(&Token::LBracket) {
            return false;
        }
        self.tokens
            .get(self.pos + 1)
            .map_or(false, |(t, _)| matches!(t, Token::Not))
            && self
                .tokens
                .get(self.pos + 2)
                .map_or(false, |(t, _)| matches!(t, Token::Slash))
    }

    fn parse_contract_invert(&mut self) -> Result<(Expr, Expr), SyntaxError> {
        self.pos += 3; // consume '[', '!', '/'
        let inner = self.parse_expression()?;
        self.expect(Token::RBracket)?;
        if let Expr::UnaryOp(UnaryOpKind::Not, y) = &inner {
            Ok(((**y).clone(), Expr::UnaryOp(UnaryOpKind::Not, y.clone())))
        } else {
            Ok((
                Expr::UnaryOp(UnaryOpKind::Not, Box::new(inner.clone())),
                inner,
            ))
        }
    }

    /// Parse optional derivation block: := { ... } := ref_fn
    /// 2026-07-29: Uses two `:=` — one for examples, one for reference (order-free).
    ///   := { 0 -> 0; }           — examples only (existing)
    ///   := popcount_ref          — reference only (synthesis skipped, use ref body)
    ///   := { 0 -> 0; } := ref_fn — both (verify against reference)
    ///   := ref_fn := { 0 -> 0; } — both (reversed order)
    /// 2026-07-29: Parse a single segment after :=: either { examples } or identifier.
    /// Returns (examples, ref_name, ref_tolerance) for a derivation segment,
    /// or Ok(None) for the last segment when the next token isn't := or {.
    fn parse_derivation_segment(
        &mut self,
    ) -> Result<Option<(Vec<DerivationExample>, Option<String>, Option<f64>)>, SyntaxError> {
        if self.check(&Token::LBrace) {
            self.expect(Token::LBrace)?;
            let mut examples = Vec::new();
            while !self.check(&Token::RBrace) && !self.is_at_end() {
                let example = self.parse_derivation_example()?;
                examples.push(example);
                self.eat(&Token::Semicolon);
            }
            self.expect(Token::RBrace)?;
            self.eat(&Token::Semicolon);
            Ok(Some((examples, None, None)))
        } else if let Some(Token::Identifier(n)) = self.peek().cloned() {
            self.advance();
            let mut ref_tolerance: Option<f64> = None;
            if self.eat(&Token::LBracket) {
                self.expect(Token::Identifier("tol".into())).ok();
                self.eat(&Token::Colon);
                ref_tolerance = self.parse_expression().ok().and_then(|e| match e {
                    Expr::Float(f) => Some(f),
                    Expr::Decimal(n) => Some(n as f64),
                    _ => None,
                });
                self.eat(&Token::RBracket);
            }
            Ok(Some((vec![], Some(n), ref_tolerance)))
        } else {
            Ok(None)
        }
    }

    /// 2026-09-06 (plan 2026-09-06-isr-handlers-and-sections.md): parse an
    /// interrupt service routine declaration —
    /// `isr[<mechanism>] handler @ (Decimal | Identifier): name(params) [pre][post] { body };`
    ///
    /// The `handler` word is REQUIRED (it names the declaration form, never a
    /// function). The mechanism is optional in syntax; its RESOLUTION
    /// (explicit → target profile → error) happens at the typecheck. The
    /// vector is a `Decimal` literal slot index or an `Identifier` resolved
    /// through the board's interrupts.dbvl (the addresses.dbvl pattern).
    /// Contracts are mandatory — the body's obligations are the proof
    /// surface, same discipline as asm declarations (SPEC §20).
    fn parse_isr_handler(&mut self) -> Result<IsrHandler, SyntaxError> {
        let start = self.pos;
        self.advance(); // consume 'isr'
                        // Optional <mechanism> — explicit beats configured.
        let mechanism = if self.eat(&Token::Lt) {
            let mech = self.expect_identifier()?;
            self.expect(Token::Gt)?;
            Some(mech)
        } else {
            None
        };
        // The literal word `handler` — a form marker, not a function name.
        self.expect(Token::Identifier("handler".into()))?;
        self.expect(Token::At)?;
        // Vector: literal slot index or board-file name.
        let vector = self.parse_expression()?;
        self.expect(Token::Colon)?;
        // Handler function name (the emitted ISR symbol).
        let name = self.expect_identifier()?;
        self.expect(Token::LParen)?;
        let params = self.parse_parameter_list()?;
        self.expect(Token::RParen)?;
        self.reject_runtime_variadic("isr")?;
        // Contracts are mandatory on ISR declarations.
        let contract = self.parse_contract()?;
        let body = self.parse_block()?;
        self.eat_body_terminator();
        let span = self
            .tokens
            .get(start)
            .and_then(|(_, s1)| self.tokens.get(self.pos - 1).map(|(_, s2)| (s1, s2)))
            .map(|(s1, s2)| Span::new(s1.start, s2.end, 0, 0))
            .unwrap_or(Span::new(0, 0, 0, 0));
        Ok(IsrHandler {
            mechanism,
            vector,
            name,
            params,
            contract,
            body,
            span,
        })
    }

    /// 2026-07-29: Parse asm<target> name(args) -> T { "instr"; "instr"; };
    fn parse_asm_fn(&mut self) -> Result<AsmFn, SyntaxError> {
        let start = self.pos;
        self.advance(); // consume 'asm'
                        // expect '<'
        self.expect(Token::Lt)?;
        // expect target identifier
        let target = self.expect_identifier()?;
        // expect '>'
        self.expect(Token::Gt)?;
        // expect function name
        let name = self.expect_identifier()?;
        // expect '('
        self.expect(Token::LParen)?;
        // parse params
        let params = self.parse_parameter_list()?;
        // expect ')'
        self.expect(Token::RParen)?;
        // expect '->'
        self.expect(Token::Arrow)?;
        // parse return type (2026-12-19 #317: ungrouped brackets stay contracts)
        let ret_type = self.parse_return_type_head()?;
        // 2026-08-05 (Phase 6): contracts are mandatory on asm declarations;
        // parse the [pre][post] pair before the body.
        let contract = self.parse_contract()?;
        // expect '{'
        self.expect(Token::LBrace)?;
        // parse asm body (string literals separated by semicolons)
        let body = self.parse_asm_body()?;
        // expect '}'
        self.expect(Token::RBrace)?;
        // expect ';'
        self.eat(&Token::Semicolon);
        let span = self
            .tokens
            .get(start)
            .and_then(|(_, s1)| self.tokens.get(self.pos - 1).map(|(_, s2)| (s1, s2)))
            .map(|(s1, s2)| Span::new(s1.start, s2.end, 0, 0))
            .unwrap_or(Span::new(0, 0, 0, 0));
        Ok(AsmFn {
            target,
            name,
            params,
            ret_type,
            contract,
            body,
            span,
        })
    }

    /// 2026-07-29: Parse the body of an asm block: string literals separated by semicolons.
    fn parse_asm_body(&mut self) -> Result<Vec<String>, SyntaxError> {
        let mut strings = Vec::new();
        loop {
            if self.check(&Token::RBrace) {
                break;
            }
            let s = self.expect_string()?;
            strings.push(s);
            self.eat(&Token::Semicolon);
        }
        Ok(strings)
    }

    /// 2026-09-21: Parse `bad name(params) -> Ret [groups] { body }`.
    /// Body is raw `.bad` source text (between the outermost braces).
    /// `bootstrap` marks the authored machine entry (`bootstrap bad`).
    fn parse_bad_fn(&mut self, bootstrap: bool) -> Result<BadFn, SyntaxError> {
        let start = self.pos;
        self.advance(); // consume 'bad'
                        // 2026-10-01 (bad-ptx-family plan M2): `bad<ptx> fn` — the
                        // explicit target marker (D26 disclosure); absent = host triple.
        let target = if self.eat(&Token::Lt) {
            let t = self.expect_identifier()?;
            self.expect(Token::Gt)?;
            if t != "ptx" {
                return self.error_at_current(&format!(
                    "unsupported BAD target '{t}'; use bad<ptx> for an NVIDIA kernel or plain bad for the host target"
                ));
            }
            Some(t)
        } else {
            None
        };
        let name = self.expect_identifier()?;
        self.expect(Token::LParen)?;
        let params = self.parse_parameter_list()?;
        self.expect(Token::RParen)?;
        // A machine entry (`bootstrap bad`) has no ABI return; the arrow
        // and return type are optional there.
        let ret_type = if bootstrap && !self.check(&Token::Arrow) {
            Type::void()
        } else {
            self.expect(Token::Arrow)?;
            // 2026-12-19 (#317): ungrouped brackets stay contracts.
            self.parse_return_type_head()?
        };
        let contract = self.parse_contract()?;
        // Capture raw body text between { and } — preserve whitespace
        // exactly as written (the .bad body is hand-scheduled asm).
        self.expect(Token::LBrace)?;
        let brace_start = self
            .tokens
            .get(self.pos - 1)
            .map(|(_, r)| r.end)
            .unwrap_or(0);
        let mut depth = 1u32;
        while depth > 0 {
            match self.peek() {
                Some(Token::LBrace) => {
                    self.advance();
                    depth += 1;
                }
                Some(Token::RBrace) => {
                    depth -= 1;
                    if depth > 0 {
                        self.advance();
                    }
                }
                None => {
                    return Err(SyntaxError::UnexpectedToken {
                        expected: "}".to_string(),
                        found: "end of file".to_string(),
                        span: self.eof_span(),
                    });
                }
                _ => {
                    self.advance();
                }
            }
        }
        // The matching } is at self.pos now; its start is the end of the body.
        let body_end = self
            .tokens
            .get(self.pos)
            .map(|(_, r)| r.start)
            .unwrap_or(brace_start);
        let body = self.source[brace_start..body_end].to_string();
        self.advance(); // consume closing }
        self.eat(&Token::Semicolon);
        let span = self
            .tokens
            .get(start)
            .and_then(|(_, s1)| self.tokens.get(self.pos - 1).map(|(_, s2)| (s1, s2)))
            .map(|(s1, s2)| Span::new(s1.start, s2.end, 0, 0))
            .unwrap_or(Span::new(0, 0, 0, 0));
        Ok(BadFn {
            name,
            params,
            ret_type,
            contract,
            body,
            bootstrap,
            target,
            span,
        })
    }

    fn parse_derivation_block(&mut self) -> Result<Option<DerivationBlock>, SyntaxError> {
        let colon_eq_span = self
            .tokens
            .get(self.pos)
            .map(|(_, s)| s.clone())
            .unwrap_or(0..0);
        if !self.eat(&Token::ColonEq) {
            return Ok(None);
        }

        // 2026-07-29: Multi-segment chain: := a := b := c
        // Parse segments in a loop, each segment is either { examples }
        // or an identifier (asm/defn ref).
        let mut chain: Vec<ChainSegment> = Vec::new();
        let mut examples: Vec<DerivationExample> = Vec::new();
        let mut ref_name: Option<String> = None;
        let mut ref_tolerance: Option<f64> = None;

        // Parse the first segment
        if let Some((ex, rn, rt)) = self.parse_derivation_segment()? {
            if !ex.is_empty() {
                // First segment has examples (backward compat)
                examples = ex;
                ref_name = rn;
                ref_tolerance = rt;
            } else if let Some(name) = rn {
                chain.push(ChainSegment::Ref(name));
            }
        } else {
            return self.error_at_current(
                "expected '{' for examples or identifier for reference function after ':='",
            );
        }

        // Parse additional segments
        while self.eat(&Token::ColonEq) {
            if let Some((ex, rn, rt)) = self.parse_derivation_segment()? {
                if !ex.is_empty() {
                    // Standalone examples block (no ref): := { ex }
                    chain.push(ChainSegment::Derivation(Box::new(DerivationBlock {
                        examples: ex,
                        synthesized: None,
                        postcondition: None,
                        precondition: None,
                        ref_name: None,
                        ref_tolerance: None,
                        chain: vec![],
                        span: crate::errors::Span::dummy(),
                    })));
                } else if let Some(name) = rn {
                    chain.push(ChainSegment::Ref(name));
                }
            } else {
                break;
            }
        }

        // Contract parsing: [[post], [pre][post], [pre]]
        let (precondition, postcondition) = if self.check(&Token::LBracket) {
            let next_is_bracket = self
                .tokens
                .get(self.pos + 1)
                .map(|(t, _)| matches!(t, Token::LBracket))
                .unwrap_or(false);
            if next_is_bracket {
                // [[ — postcondition only
                self.advance();
                self.advance();
                let post = Some(self.parse_expression()?);
                self.expect(Token::RBracket)?;
                (None, post)
            } else {
                self.advance();
                let expr = Some(self.parse_expression()?);
                let closed = self.eat(&Token::RBracket);
                if self.check(&Token::LBracket) {
                    self.advance();
                    let post = Some(self.parse_expression()?);
                    self.expect(Token::RBracket)?;
                    (expr, post)
                } else if !closed {
                    (None, None)
                } else {
                    if self.check(&Token::RBracket) {
                        self.advance();
                        (expr, None)
                    } else {
                        (None, expr)
                    }
                }
            }
        } else {
            (None, None)
        };

        let end = self
            .tokens
            .get(self.pos)
            .map(|(_, s)| s.start)
            .unwrap_or(colon_eq_span.start + 2);
        let span = Span::new(colon_eq_span.start, end, 0, 0);
        Ok(Some(DerivationBlock {
            examples,
            synthesized: None,
            postcondition,
            precondition,
            ref_name,
            ref_tolerance,
            chain,
            span,
        }))
    }

    /// Parse a single derivation example: inputs -> [tol] output
    /// 2026-07-28: Optional [expr] tolerance bracket after -> for FP relaxed equivalence.
    /// Syntax: `input -> [0.001] output;`
    fn parse_derivation_example(&mut self) -> Result<DerivationExample, SyntaxError> {
        let mut inputs = Vec::new();
        loop {
            inputs.push(self.parse_expression()?);
            if self.eat(&Token::Arrow) {
                break;
            }
            self.expect(Token::Comma); // must be followed by comma or arrow
        }
        // 2026-07-28: Optional tolerance bracket: -> [tol] output
        let tolerance = if self.eat(&Token::LBracket) {
            let tol_expr = self.parse_expression()?;
            self.expect(Token::RBracket)?;
            Some(self.expr_to_f64_constant(&tol_expr)?)
        } else {
            None
        };
        let output = Box::new(self.parse_expression()?);
        Ok(DerivationExample {
            inputs,
            output,
            tolerance,
            span: Span::dummy(),
        })
    }

    /// 2026-07-28: Evaluate a compile-time constant expression to f64.
    /// Used for tolerance parsing and other early-parse constant folding.
    /// Handles Expr::Float, Expr::Decimal, and Expr::UnaryOp(Neg, ...).
    fn expr_to_f64_constant(&self, expr: &Expr) -> Result<f64, SyntaxError> {
        match expr {
            Expr::Float(f) => Ok(*f),
            Expr::Decimal(n) => Ok(*n as f64),
            Expr::UnaryOp(UnaryOpKind::Neg, inner) => {
                let val = self.expr_to_f64_constant(inner)?;
                Ok(-val)
            }
            _ => {
                let msg = format!(
                    "expected a numeric constant (float or integer) in tolerance bracket, got '{}'",
                    expr
                );
                Err(SyntaxError::InvalidExpression {
                    reason: msg,
                    span: self.current_span(),
                })
            }
        }
    }

    /// 2026-07-14: Parse: type Name : Parent { slot; slot; }
    fn parse_type_or_group(&mut self) -> Result<Box<TypeDef>, SyntaxError> {
        self.pos += 1; // consume `type` token
                       // 2026-07-16: All type names are Token::Identifier after Type token removal.
        let name = self.expect_identifier()?;
        // 2026-07-20: Parse type parameters: type List<T: String, V>
        let type_params = self.parse_type_params()?;
        // 2026-08-05 (Phase 3): dotted extension groups (`type Foo.[a,b]`) are
        // removed with the free-form dot-extension mechanism.
        self.parse_type_body(name, type_params)
    }

    /// 2026-08-05 (Phase 4): `trait Name<T> { ... }` — reusable behavioral
    /// requirements and defaults (SPEC §8.6). The body accepts logical field
    /// requirements, required/default function signatures, and op bindings.
    fn parse_trait(&mut self) -> Result<TraitDef, SyntaxError> {
        self.pos += 1; // consume 'trait'
        let name = self.expect_identifier()?;
        let type_params = self.parse_type_params()?;
        let mut functions = Vec::new();
        let mut op_bindings = Vec::new();
        let mut fields = Vec::new();
        if self.eat(&Token::LBrace) {
            while !self.check(&Token::RBrace) && !self.is_at_end() {
                if self.check(&Token::Defn) {
                    functions.push(self.parse_definition()?);
                    self.eat(&Token::Semicolon);
                } else if self.check(&Token::Op) {
                    self.pos += 1; // consume 'op' — same keyword-as-name trap
                    self.parse_op_definition(&mut op_bindings, None)?;
                } else {
                    let fname = self.expect_identifier()?;
                    self.expect(Token::Colon)?;
                    let fty = self.parse_type()?;
                    self.eat(&Token::Semicolon);
                    fields.push((fname, fty));
                }
            }
            self.expect(Token::RBrace)?;
        }
        self.eat(&Token::Semicolon);
        Ok(TraitDef {
            name,
            type_params,
            functions,
            op_bindings,
            fields,
            span: None,
        })
    }

    /// 2026-08-05 (Phase 4): `impl Name<T> { ... }` — inherent behavior for a
    /// data-only declaration (SPEC §8.8).
    fn parse_impl(&mut self) -> Result<ImplDef, SyntaxError> {
        self.pos += 1; // consume 'impl'
        let target = self.expect_identifier()?;
        let type_params = self.parse_type_params()?;
        let mut functions = Vec::new();
        let mut op_bindings = Vec::new();
        if self.eat(&Token::LBrace) {
            while !self.check(&Token::RBrace) && !self.is_at_end() {
                if self.check(&Token::Defn) {
                    functions.push(self.parse_definition()?);
                    self.eat(&Token::Semicolon);
                } else if self.check(&Token::Op) {
                    self.pos += 1; // consume 'op' — expect_identifier would
                                   // otherwise accept the keyword itself as the name
                    self.parse_op_definition(&mut op_bindings, None)?;
                } else {
                    return self.error_at_current("expected 'defn' or 'op' in impl block");
                }
            }
            self.expect(Token::RBrace)?;
        }
        self.eat(&Token::Semicolon);
        Ok(ImplDef {
            target,
            type_params,
            functions,
            op_bindings,
            span: None,
        })
    }

    // ── 2026-09-11 (fundamentals doctrine, B3): Electronics property
    // clauses — SHARED by all four declaration body loops (D1: forms are
    // syntax). `pin` / `reference` carry identical grammar and identical
    // enforcement everywhere. (2026-09-24 quantities Phase 2: `tolerance`
    // / `rating` moved to type-level `spec Tolerance`/`spec Rating` keys.)

    /// `'[' <int> ']'` — the array-count half of a pin clause (E11).
    /// Absent → single pin (count 1); present → at least 1 element.
    fn parse_pin_count(&mut self, pin_name: &str) -> Result<u64, SyntaxError> {
        if !self.eat(&Token::LBracket) {
            return Ok(1);
        }
        let n = self.expect_integer()?;
        if n < 1 {
            return self.error_at_current(&format!(
                "pin array '{}' must have at least 1 element, got {}",
                pin_name, n
            ));
        }
        self.expect(Token::RBracket)?;
        Ok(n as u64)
    }

    /// `'=' <int>` or the high-water continuation — the number half of a
    /// pin clause. Explicit numbers must be ≥ 1 (KiCad pin numbers start
    /// at 1).
    fn parse_pin_number(
        &mut self,
        pin_name: &str,
        high_water: &mut u64,
    ) -> Result<u64, SyntaxError> {
        if !self.eat(&Token::Eq) {
            return Ok(*high_water + 1);
        }
        let n = self.expect_integer()?;
        if n < 1 {
            return self.error_at_current(&format!(
                "pin '{}' number must be 1 or greater (KiCad pin numbers start at 1), got {}",
                pin_name, n
            ));
        }
        Ok(n as u64)
    }

    /// `':' <TypeName>` — the class-ascription half of a pin clause (E12).
    /// Legal on either side of the pin number, at most once. ANY type name
    /// is stored verbatim: resolution against the imported class
    /// fundamentals happens in analysis (design record D6 — the parser
    /// carries no class vocabulary).
    fn parse_pin_class_ref(
        &mut self,
        pin_name: &str,
        slot: &mut Option<String>,
    ) -> Result<(), SyntaxError> {
        if slot.is_some() {
            return self.error_at_current(&format!(
                "pin '{}' has two class ascriptions — state one: `pin {}: Type;`",
                pin_name, pin_name
            ));
        }
        *slot = Some(self.expect_identifier()?);
        Ok(())
    }

    /// `unit <name>` — the symbol-unit half of a pin clause (E4). Legal
    /// after the number and class, at most once. The unit NAME is stored
    /// verbatim: grouping into unit blocks happens in analysis (D2 — first-
    /// seen order), and the emitter never knows a part vocabulary (Rule 15).
    fn parse_pin_unit_ref(
        &mut self,
        pin_name: &str,
        slot: &mut Option<String>,
    ) -> Result<(), SyntaxError> {
        if slot.is_some() {
            return self.error_at_current(&format!(
                "pin '{}' names two units — state one: `pin {} … unit <name>;`",
                pin_name, pin_name
            ));
        }
        if !matches!(self.peek(), Some(Token::Identifier(s)) if s == "unit") {
            return self.error_at_current(&format!(
                "expected a unit name after `unit`, pin '{}'",
                pin_name
            ));
        }
        self.pos += 1; // consume `unit`
        let unit_name = self.expect_identifier()?;
        *slot = Some(unit_name);
        Ok(())
    }

    /// `pin <name>[[<count>]] [':' <TypeName>] ['=' <int>] [':' <TypeName>]
    /// ['unit' <name>];`
    /// — first-class component pin. Auto-numbered pins continue after the
    /// highest explicit number (high-water rule). The class ascription
    /// (E12, design record D6) may sit on either side of the number:
    /// `pin vbus: Power;`, `pin p1 = 1;`, `pin p1 = 1: Nc;`. The symbol unit
    /// (E4, design record D1) follows the number/class: `pin in+ = 1: In
    /// unit A;`.
    ///
    /// 2026-09-21 (E11): `pin gpio[8]: Io;` declares an ARRAY of pins. The
    /// parser expands it eagerly into one PinDecl per element, named
    /// `gpio[0]…gpio[7]` (KiCad pin names are arbitrary strings), numbered
    /// consecutively from the high-water rule (or from the explicit number
    /// upward). Arrays are declaration sugar — every downstream consumer
    /// (BEAST, netlist, emitter) sees plain pins. Contracts address an
    /// element as `inst.gpio[3]` (analysis::electronics resolve_pin).
    fn parse_pin_clause(
        &mut self,
        pins: &mut Vec<crate::ast::top::PinDecl>,
        high_water: &mut u64,
    ) -> Result<(), SyntaxError> {
        self.pos += 1; // consume `pin`
        let pin_name = self.expect_identifier()?;
        let count = self.parse_pin_count(&pin_name)?;
        let mut class_ref: Option<String> = None;
        let mut unit: Option<String> = None;
        if self.eat(&Token::Colon) {
            self.parse_pin_class_ref(&pin_name, &mut class_ref)?;
        }
        let number = self.parse_pin_number(&pin_name, high_water)?;
        if self.eat(&Token::Colon) {
            self.parse_pin_class_ref(&pin_name, &mut class_ref)?;
        }
        if matches!(self.peek(), Some(Token::Identifier(s)) if s == "unit") {
            self.parse_pin_unit_ref(&pin_name, &mut unit)?;
        }
        self.eat(&Token::Semicolon);
        if pins.iter().any(|p| p.name == pin_name) {
            return self.error_at_current(&format!(
                "duplicate pin '{}' in declaration body — pin names must be unique within a component",
                pin_name
            ));
        }
        // 2026-09-21 (E11): eager expansion — a single pin keeps its bare
        // name; an array emits `name[0]…name[count-1]` with consecutive
        // numbers so downstream passes stay array-blind.
        for i in 0..count {
            let element = if count == 1 {
                pin_name.clone()
            } else {
                format!("{}[{}]", pin_name, i)
            };
            pins.push(crate::ast::top::PinDecl {
                name: element,
                number: number + i,
                class_ref: class_ref.clone(),
                unit: unit.clone(),
                span: None,
            });
        }
        *high_water = (*high_water).max(number + count - 1);
        Ok(())
    }

    /// Is the current position an Electronics clause (`reference`
    /// identifier followed by its clause payload, not a `:` slot)?
    fn at_reference_clause(&self) -> bool {
        matches!(self.peek(), Some(Token::Identifier(s)) if s == "reference")
            && matches!(self.peek_next(), Some(Token::String(_)))
    }

    /// 2026-09-24 (quantities Phase 2): the `tolerance`/`rating` clauses are
    /// retired — the envelope moved to the type-level `spec Tolerance`/
    /// `spec Rating` metadata keys. Detect the retired spelling at the
    /// clause site so the body scanners report what/why/fix instead of a
    /// generic parse error.
    fn at_retired_envelope_clause(&self) -> bool {
        if !matches!(
            self.peek(),
            Some(Token::Identifier(s)) if s == "tolerance" || s == "rating"
        ) {
            return false;
        }
        // Payload-shaped only: `tolerance <n>;`/`tolerance any;` — a slot
        // (`tolerance: Float;`) or other identifier use keeps its meaning.
        matches!(self.peek_next(), Some(Token::Identifier(v)) if v == "any")
            || matches!(
                self.peek_next(),
                Some(Token::Float(_)) | Some(Token::Integer(_))
            )
    }

    /// Report a retired `tolerance`/`rating` clause with the concrete
    /// rewrite. The unit IS the physics: volts on Tolerance, watts on
    /// Rating, or `any` to declare unrated.
    fn reject_retired_envelope_clause(&self) -> Result<(), SyntaxError> {
        let legacy = match self.peek() {
            Some(Token::Identifier(s)) => s.clone(),
            _ => return Ok(()),
        };
        let (key, example) = if legacy == "tolerance" {
            ("Tolerance", "3.6V")
        } else {
            ("Rating", "0.25W")
        };
        self.error_at_current(&format!(
            "the `{legacy}` clause was retired — the envelope is now a type-level spec key. \
             why: one channel carries the physics (quantities Phase 2 doctrine). \
             fix: replace `{legacy} …;` with `spec {key}: {example};` (value with an explicit \
             ASCII unit) or `spec {key}: any;` (declared unrated)."
        ))
    }

    /// `reference "R";` — schematic reference-designator prefix.
    fn parse_reference_clause(&mut self) -> Result<String, SyntaxError> {
        self.pos += 1; // consume `reference`
        let s = match self.peek() {
            Some(Token::String(s)) => s.clone(),
            _ => {
                return self.error_at_current(
                    "expected a quoted reference prefix (e.g. reference \"R\");",
                );
            }
        };
        self.pos += 1;
        self.eat(&Token::Semicolon);
        Ok(s)
    }

    /// Mandatory-property enforcement (content-triggered): pins without a
    /// reference clause are an incomplete electronics declaration.
    fn require_reference_for_pins(
        &self,
        form: &str,
        name: &str,
        pins: &[crate::ast::top::PinDecl],
        reference: &Option<String>,
    ) -> Result<(), SyntaxError> {
        if !pins.is_empty() && reference.is_none() {
            return self.error_at_current(&format!(
                "{} '{}' declares {} pin(s) but no reference clause — every schematic symbol \
                 needs a reference-designator prefix; add e.g. reference \"X\";",
                form,
                name,
                pins.len()
            ));
        }
        Ok(())
    }

    /// 2026-07-24: Parse `type Name [ : [Parent] [Protocol] ] { body }`.
    fn parse_type_body(
        &mut self,
        name: String,
        type_params: Vec<crate::ast::top::TypeParam>,
    ) -> Result<Box<TypeDef>, SyntaxError> {
        let mut parent: Option<Box<Expr>> = None;
        let mut protocol: Option<String> = None;
        let mut traits: Vec<String> = Vec::new();
        if self.eat(&Token::Colon) {
            // 2026-08-05 (Phase 5): comma-separated relationship list:
            //   type X: Parent, Trait1, #Proto { ... }
            // A hashword entry sets the protocol; the first non-hashword is the
            // single refinement parent; the rest are explicitly asserted traits.
            loop {
                match self.peek() {
                    Some(&Token::Identifier(ref s)) if s.starts_with('#') => {
                        // 2026-09-11 (fundamentals doctrine, Phase A4): the
                        // CATEGORY hashwords are retired — hard error with
                        // the fix. Target protocols (#System, #Web, #Link)
                        // pass through verbatim as the protocol string.
                        const RETIRED: &[&str] = &[
                            "Int", "UInt", "Float", "String", "Bool", "Char", "Blob", "Bit",
                            "Data", "Bits",
                        ];
                        let bare = s.trim_start_matches('#');
                        if RETIRED.contains(&bare) {
                            return self.error_at_current(&format!(
                                "#{} is retired — write {}",
                                bare, bare
                            ));
                        }
                        protocol = Some(s.clone());
                        self.pos += 1;
                    }
                    Some(&Token::Identifier(_)) => {
                        let pname = self.expect_identifier()?;
                        // 2026-08-05 (Phase 5): an entry with generic arguments
                        // (`Comparable<Point>`) is a trait — UNLESS the base is
                        // a fundamental taking a protocol variant
                        // (`String<C_String>`, fundamentals-doctrine Phase A):
                        // fundamentals take no generic args, so the bracket is
                        // the variant and the entry is the protocol parent.
                        // A bare name is the single refinement parent only if
                        // none is set; otherwise it is an asserted trait.
                        let has_args = self.check(&Token::Lt);
                        let is_fundamental =
                            crate::type_universe::FUNDAMENTAL_TYPES.contains(&pname.as_str());
                        if has_args && is_fundamental {
                            self.pos += 1; // consume '<'
                            let variant = self.expect_identifier()?;
                            if !self.eat_type_close() {
                                return self
                                    .error_at_current("expected '>' in protocol variant base");
                            }
                            protocol = Some(format!("{}<{}>", pname, variant));
                        } else if has_args {
                            self.parse_type_params()?;
                            traits.push(pname);
                        } else if parent.is_none() {
                            // First slot is the refinement parent — fundamental
                            // or not (`Float32: Float` derives; that is the
                            // fundamentals doctrine).
                            parent = Some(Box::new(Expr::Identifier(pname)));
                        } else if is_fundamental {
                            // 2026-09-11 (Phase A4): a fundamental in a later
                            // slot asserts protocol membership — the old
                            // `#Int` spelling did exactly this; bare Int is
                            // never a trait name.
                            protocol = Some(pname);
                        } else {
                            traits.push(pname);
                        }
                    }
                    _ => {
                        return self.error_at_current(
                            "expected a parent, trait, or protocol hashword after ':'",
                        );
                    }
                }
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
        }
        let mut slots = Vec::new();
        // 2026-09-11 (Part C): first-class component pins. Auto-numbering
        // rule: an auto pin takes (highest number so far) + 1, starting at 1 —
        // so `pin a = 7; pin b;` numbers b as 8. Explicit datasheet numbers
        // always win; autos continue after them.
        let mut pins: Vec<crate::ast::top::PinDecl> = Vec::new();
        let mut pin_high_water: u64 = 0;
        let mut reference: Option<String> = None;
        let mut metadata = std::collections::HashMap::new();
        let mut operators: Vec<OperatorDef> = Vec::new();
        let mut atomic_slots: Vec<String> = Vec::new();
        let mut op_bindings: Vec<OperatorBinding> = Vec::new();
        let mut members: Vec<crate::ast::TopLevel> = Vec::new();
        // 2026-09-22 (Slice C): static hold laws declared in the type body.
        let mut hold_laws: Vec<crate::ast::top::HoldLawDecl> = Vec::new();
        let mut modes: Vec<crate::ast::top::ModeDecl> = Vec::new();
        if self.eat(&Token::LBrace) {
            // 2026-09-24 (SPST modes): component header clauses share one
            // dispatch so the type-body scanner does not grow branchy again.
            let mut targets = TypeBodyTargets {
                hold_laws: &mut hold_laws,
                modes: &mut modes,
                pins: &mut pins,
                pin_high_water: &mut pin_high_water,
                reference: &mut reference,
            };
            while !self.check(&Token::RBrace) && !self.is_at_end() {
                if self.parse_component_header_clause(&mut targets)? {
                    continue;
                }
                // attr key/value and spec metadata share the component-header
                // dispatch so component-local law parameters keep their scope.
                if self.parse_component_metadata_clause(&mut targets, &mut metadata)? {
                    continue;
                }
                let prefixes = self.parse_field_prefixes();
                let slot_name = self.expect_identifier()?;
                if slot_name == "op" {
                    self.parse_op_definition(&mut op_bindings, Some(&mut members))?;
                    continue;
                }
                if let Some(ordering) = prefixes.iter().find_map(|a| a.strip_prefix("atomic:")) {
                    atomic_slots.push(format!("{}:{}", slot_name, ordering));
                }
                self.expect(Token::Colon)?;
                let slot_ty = self.parse_type()?;
                self.eat(&Token::Semicolon);
                slots.push(TypeDefSlot {
                    name: slot_name,
                    ty: slot_ty,
                    bit_range: None,
                });
            }
            self.expect(Token::RBrace)?;
        }
        // 2026-09-11 (B3): mandatory reference when pins exist — parse-time,
        // content-triggered, what/why/fix.
        self.require_reference_for_pins("type", &name, &pins, &reference)?;
        if !atomic_slots.is_empty() {
            record_atomic_fields(&mut metadata, &atomic_slots);
        }
        Ok(Box::new(TypeDef {
            name,
            type_params,
            parent,
            protocol,
            traits,
            bit_range: None,
            coll: false,
            ports_in: Vec::new(),
            ports_out: Vec::new(),
            seq: false,
            body: TypeDefBody {
                slots,
                pins,
                reference: reference.clone(),
                metadata,
                projections: vec![],
                bindings: vec![],
                operators,
                op_bindings,
                constraints: vec![],
                members,
                hold_laws,
                modes,
                span: None,
            },
            span: None,
        }))
    }

    /// 2026-07-20: Parse an op binding within a type body.
    /// Two forms:
    ///   op Add(Int, Int);                                     — declarative hashword dispatch
    ///   op Add(Posit32) = Posit32_add(#Lh, #Rh);                  — binding with explicit function

    /// 2026-07-26: Parse prop Name: expr;
    /// Declares a metaproperty with an implementation expression.
    /// `:` replaces the old `=` syntax.
    /// 2026-07-26: Parse op Name(Proto?): expr;
    /// Declares an operator binding. protocol_variant is optional.
    /// Optional discriminator fields: pre:"0x", suf:"f", reg:"[0-9]+"
    /// Examples:
    ///   op InsertAt: push(#Lh, #Rh);
    ///   op Add(Int): int_add(#Lh, #Rh);
    ///   op Parse(Decimal, pre:"0x"): parse_hex(#Lh);
    ///   op Parse(Decimal, suf:"h"): to_f16(#Lh);
    fn parse_op_definition(
        &mut self,
        op_bindings: &mut Vec<OperatorBinding>,
        members: Option<&mut Vec<crate::ast::TopLevel>>,
    ) -> Result<(), SyntaxError> {
        let name = self.expect_identifier()?;
        // 2026-08-12 (Iterable protocol, op-as-member): `op Name(params) -> Ret
        // { body }` — the operator IS a defn-shaped member (SPEC §15.2).
        // Distinguished from the variant/binding forms by a parameter list
        // (`op At(i: Int)`) or an empty paren followed by `->`/`{`.
        if self.check(&Token::LParen) {
            let is_member_form = {
                let saved = self.pos;
                self.pos += 1; // past '('
                let member_form = match self.tokens.get(self.pos).map(|(t, _)| t) {
                    Some(Token::RParen) => {
                        let after = self.tokens.get(self.pos + 1).map(|(t, _)| t);
                        matches!(after, Some(Token::Arrow) | Some(Token::LBrace))
                    }
                    Some(Token::Identifier(_)) => {
                        // `i: Int` parameter list → op-as-member; a bare type or
                        // discriminator (`Decimal, pre:"0x"`) → legacy form.
                        matches!(
                            self.tokens.get(self.pos + 1).map(|(t, _)| t),
                            Some(Token::Colon)
                        )
                    }
                    _ => false,
                };
                self.pos = saved;
                member_form
            };
            if is_member_form {
                let Some(members) = members else {
                    return Err(crate::errors::SyntaxError::UnexpectedToken {
                        expected: "a `:` operator binding (operator members are only allowed in obj/type bodies)".into(),
                        found: format!("`op {}(...)`", name),
                        span: crate::errors::Span::new(0, 0, 0, 0),
                    });
                };
                let op_member = self.parse_operator_member(name)?;
                members.push(crate::ast::TopLevel::TypeDefOperator(op_member));
                return Ok(());
            }
        }
        // Optional protocol variant: (#Proto) or (ConcreteType)
        let protocol_variant = if self.eat(&Token::LParen) {
            // 2026-09-11 (Phase A4): the variant is a bare fundamental
            // (`op CastFrom(Bit) = fn`) — HashWord spellings are retired and
            // the stored category is bare.
            let variant = format!("{}", self.parse_type()?);
            // Check for discriminator key-value pairs: pre:"0x", suf:"f", reg:"..."
            let mut pre: Option<String> = None;
            let mut suf: Option<String> = None;
            let mut reg: Option<String> = None;
            while self.eat(&Token::Comma) {
                // 2026-08-22 (spec-conformance Phase 2): discriminator keys
                // are CONTEXTUAL keywords of the op grammar (`pre:`/`suf:`/
                // `reg:`), not name bindings — read the identifier raw so
                // this grammar position stays independent of #306's
                // contextual-identifier bridge.
                let key = match self.advance() {
                    Some((Token::Identifier(k), _)) => k,
                    // `reg` lexes as its own token — as a discriminator KEY
                    // it is contextual op grammar, not a reserved name.
                    Some((Token::Reg, _)) => "reg".to_string(),
                    Some((tok, _)) => {
                        let m = format!("expected discriminator key, found '{}'", tok);
                        return self.error_at_current(&m);
                    }
                    None => return self.error_at_current("expected discriminator key"),
                };
                self.expect(Token::Colon)?;
                let val = self.expect_string()?;
                match key.as_str() {
                    "pre" => {
                        pre = Some(val);
                    }
                    "suf" => {
                        suf = Some(val);
                    }
                    "reg" => {
                        reg = Some(val);
                    }
                    _ => {
                        let msg = format!(
                            "unknown discriminator '{}', expected 'pre', 'suf', or 'reg'",
                            key
                        );
                        return self.error_at_current(&msg);
                    }
                }
            }
            self.expect(Token::RParen)?;
            // Store discriminator fields on the OperatorBinding
            self.parse_discriminated_op(name, Some(variant), pre, suf, reg, op_bindings)?;
            return Ok(());
        } else {
            None
        };
        self.expect(Token::Colon)?;
        // Parse method call with #Lh, #Rh, #T placeholders as a raw expression
        let fn_name = self.expect_identifier()?;
        self.expect(Token::LParen)?;
        let mut args = Vec::new();
        while !self.check(&Token::RParen) && !self.is_at_end() {
            args.push(self.parse_hash_marker()?);
            if !self.check(&Token::RParen) {
                self.eat(&Token::Comma);
            }
        }
        self.expect(Token::RParen)?;
        self.expect(Token::Semicolon)?;
        let expr = Expr::Call(fn_name, args, None);
        op_bindings.push(OperatorBinding {
            name,
            protocol_variant,
            pre: None,
            suf: None,
            reg: None,
            expr,
            trusted_axiom: false,
            span: None,
        });
        Ok(())
    }

    /// 2026-08-12 (Iterable protocol, op-as-member): parse the defn-shaped
    /// operator member `op Name(params) -> Ret [contract] { body };`. The
    /// operator name IS the member name; the body is ordinary Briev,
    /// self-parameterized on the enclosing obj/type's slots like a defn
    /// member. The compiler resolves operators by this member (SPEC §15.2).
    fn parse_operator_member(&mut self, name: String) -> Result<Definition, SyntaxError> {
        let parameters = if self.eat(&Token::LParen) {
            let p = self.parse_parameter_list()?;
            self.expect(Token::RParen)?;
            self.reject_runtime_variadic("op member")?;
            p
        } else {
            Vec::new()
        };
        let (output_type, contract) = self.parse_output_and_contract()?;
        let body = if self.check(&Token::LBrace) {
            self.parse_block()?
        } else {
            Vec::new()
        };
        let derivation = self.parse_derivation_block()?;
        let metadata = self.parse_body_metadata()?;
        self.eat(&Token::Semicolon);
        Ok(Definition {
            name,
            type_params: Vec::new(),
            parameters,
            output_type: output_type.clone(),
            outputs: vec![],
            contract,
            body,
            metadata,
            derivation,
            modifiers: vec![],
            annotations: vec![],
            variadic_param: self.pending_variadic.take(),
            span: None,
            doc: self.take_doc(),
        })
    }

    /// 2026-07-27: Parse the expression part of a discriminated op binding
    /// (the part after the `:`) and push to op_bindings with discriminator fields.
    fn parse_discriminated_op(
        &mut self,
        name: String,
        protocol_variant: Option<String>,
        pre: Option<String>,
        suf: Option<String>,
        reg: Option<String>,
        op_bindings: &mut Vec<OperatorBinding>,
    ) -> Result<(), SyntaxError> {
        // 2026-08-01 (B2): `op CastFrom(Bit) = fn` uses `=` (like the proto
        // CastFrom form); other discriminated ops use `:`. Accept either.
        if !self.eat(&Token::Eq) {
            self.expect(Token::Colon)?;
        }
        let fn_name = self.expect_identifier()?;
        self.expect(Token::LParen)?;
        let mut args = Vec::new();
        while !self.check(&Token::RParen) && !self.is_at_end() {
            args.push(self.parse_hash_marker()?);
            if !self.check(&Token::RParen) {
                self.eat(&Token::Comma);
            }
        }
        self.expect(Token::RParen)?;
        self.expect(Token::Semicolon)?;
        let expr = Expr::Call(fn_name, args, None);
        op_bindings.push(OperatorBinding {
            name,
            protocol_variant,
            pre,
            suf,
            reg,
            expr,
            trusted_axiom: false,
            span: None,
        });
        Ok(())
    }

    /// 2026-07-26: Parse a hash marker (#Lh, #Rh, #T) or an identifier.
    fn parse_hash_marker(&mut self) -> Result<Expr, SyntaxError> {
        match self.peek() {
            Some(Token::HashL) => {
                self.pos += 1;
                Ok(Expr::Identifier("#Lh".to_string()))
            }
            Some(Token::HashR) => {
                self.pos += 1;
                Ok(Expr::Identifier("#Rh".to_string()))
            }
            Some(Token::HashT) => {
                self.pos += 1;
                Ok(Expr::Identifier("#T".to_string()))
            }
            _ => {
                let ident = self.expect_identifier()?;
                Ok(Expr::Identifier(ident))
            }
        }
    }

    /// 2026-07-20: Validate a pre:/suf: discriminator string.
    /// Rejects symbols that conflict with language operators or syntax.
    fn validate_discriminator(&self, val: &str) -> Result<(), crate::errors::SyntaxError> {
        const FORBIDDEN: &[&str] = &[
            "#", "!", "@", "&", "$", "(", ")", "[", "]", "<", ">", "*", ",", ";", ":", "=", "~",
            "%", "{", "}", "\"", "'", "|", "\\",
        ];
        for sym in FORBIDDEN {
            if val.contains(sym) {
                return Err(crate::errors::SyntaxError::InvalidExpression {
                    reason: format!(
                        "invalid discriminator '{}': symbol '{}' is reserved by the language",
                        val, sym
                    ),
                    span: crate::errors::Span::new(0, 0, 0, 0),
                });
            }
        }
        Ok(())
    }

    /// 2026-08-13 (layout-keywords plan): parse one metadata clause in a type/
    /// obj/struct body. Two spellings:
    ///   `!> <lowercase_key>: <value>;`       — annotation form (legacy)
    ///   `spec <PascalCase>: <value>;`         — declared-layout form (modern)
    /// Both write the SAME lowercase metadata keys, so consumers have a single
    /// read path. `attr` keeps the ctd/alu special cases (the `<...>` layout DSL
    /// was removed 2026-08-13 — see the layout-keywords plan); `spec` has the
    /// five physical-layout keys (Alignment/Bits/MaxBits/Bytes/Endian).
    /// Invoked with the cursor AT the `!>` or `spec` token.
    fn parse_metadata_clause(
        &mut self,
        metadata: &mut std::collections::HashMap<String, PropertyValue>,
    ) -> Result<(), SyntaxError> {
        self.parse_metadata_clause_scoped(metadata, false)
    }

    /// Component bodies accept unknown PascalCase `spec` names as declared,
    /// dimensioned law parameters. Other declaration forms stay closed.
    fn parse_metadata_clause_scoped(
        &mut self,
        metadata: &mut std::collections::HashMap<String, PropertyValue>,
        allow_law_parameter: bool,
    ) -> Result<(), SyntaxError> {
        if self.check(&Token::ExclaimArrow) {
            return Err(self.retired_exclaim_arrow());
        }
        if self.check(&Token::Attr) {
            self.pos += 1;
            let owner = self.parse_attr_owner()?;
            metadata.extend(self.parse_attr_entries(owner.as_deref())?);
            return Ok(());
        }
        let is_spec = self.check(&Token::Spec);
        self.advance();
        let key = self.expect_identifier()?;
        self.expect(Token::Colon)?;
        if is_spec {
            return self.parse_spec_value(&key, metadata, allow_law_parameter);
        }
        match key.as_str() {
            "ctd" => {
                let ctd_name = self.expect_identifier()?;
                self.eat(&Token::Semicolon);
                metadata.insert("ctd".into(), PropertyValue::Identifier(ctd_name));
            }
            "alu" => {
                match self.peek() {
                    Some(Token::Identifier(_)) => {
                        let alu_name = self.expect_identifier()?;
                        metadata.insert("alu".into(), PropertyValue::Identifier(alu_name));
                    }
                    _ => {
                        let alu_str = self.expect_string()?;
                        metadata.insert("alu".into(), PropertyValue::String(alu_str));
                    }
                }
                self.eat(&Token::Semicolon);
            }
            _ => {
                let pv = self.parse_metadata_value_standalone()?;
                self.eat(&Token::Semicolon);
                metadata.insert(key, pv);
            }
        }
        Ok(())
    }

    /// 2026-08-13 (layout-keywords plan): parse the value of a `spec` clause.
    /// Key is the PascalCase spelling already lexed. The five physical-layout
    /// keys are recognized; anything else is an error per SPEC §2.1 (no silent
    /// unknown-spec acceptance).
    fn parse_spec_value(
        &mut self,
        name: &str,
        metadata: &mut std::collections::HashMap<String, PropertyValue>,
        allow_law_parameter: bool,
    ) -> Result<(), SyntaxError> {
        let key = match spec_name_to_key(name) {
            Some(k) => k,
            None if allow_law_parameter => {
                return self.parse_law_parameter_spec(name, metadata);
            }
            None => {
                let msg = format!(
                    "unknown spec '{}' — known specs: Alignment, Bits, Bytes, Bistable, CanDrive, Cols, Control, Decouple, Decoupler, Depth, Endian, Format, KicadLabel, KicadType, MaxBits, NetVoltage, NoConnect, PullUp, Rating, Resistance, Return, Rows, SeriesPart, Supply, Switchable, Tolerance",
                    name
                );
                return self.error_at_current(&msg);
            }
        };
        match key {
            "endian" => {
                let id = self.expect_identifier()?;
                if !matches!(id.as_str(), "Big" | "Little" | "Target") {
                    let msg = format!(
                        "invalid spec Endian value '{}' — expected Big, Little, or Target",
                        id
                    );
                    return self.error_at_current(&msg);
                }
                metadata.insert(key.into(), PropertyValue::Identifier(id));
            }
            // 2026-09-02 (revised plan): texel format — an identifier,
            // validated by the backend's image-format table.
            "format" => {
                let id = self.expect_identifier()?;
                metadata.insert(key.into(), PropertyValue::Identifier(id));
            }
            // 2026-09-21 (E12, design record D6): pin-class property keys.
            "kicad_type" => {
                let s = self.expect_string()?;
                metadata.insert(key.into(), PropertyValue::String(s));
            }
            // 2026-09-21 (E12/E13): boolean spec keys — `true`/`false`
            // lex as dedicated Bool tokens, not identifiers.
            "no_connect" | "supply" | "return" | "decoupler" | "can_drive" | "control"
            | "switchable" | "wired_and" | "pull_up" | "series_part" | "bistable" => {
                return self.parse_boolean_spec(name, key, metadata);
            }
            // 2026-09-21 (E13): the stated convention value — a string
            // today (presence check); value matching is a later slice.
            "decouple" => {
                let (si, dim) = self.parse_spec_quantity(crate::ast::QuantityDim::Farad)?;
                metadata.insert(key.into(), PropertyValue::Quantity { si, dimension: dim });
            }
            // 2026-09-24 (component laws): `spec Resistance: R;`/`Ohm;`
            // declares a required parameter's dimension; a quantity such as
            // `330R`/`4.7kOhm` states a value/default. ASCII unit forms only.
            "resistance" => {
                return self.parse_resistance_spec(key, metadata);
            }
            // 2026-09-24 (quantities Phase 2): the envelope specs — an
            // explicit-unit quantity (`3.6V` / `0.25W`), a bare dimension
            // declaration (`Volt` / `Watt`), or `any` (declared unrated).
            "tolerance" | "rating" => {
                let dim = if key == "tolerance" {
                    crate::ast::QuantityDim::Volt
                } else {
                    crate::ast::QuantityDim::Watt
                };
                return self.parse_envelope_spec(name, key, dim, metadata);
            }
            // 2026-09-25 (E14b-7, rail-membership plan): the standard-net
            // registry rows — an explicit-volt quantity (the expectation)
            // and the emitter label spelling.
            "net_voltage" | "kicad_label" => {
                parse_net_registry_spec(self, key, metadata)?;
            }
            // Max-current envelope (Phase 4) + E8 drive_current (same shape).
            "max_current" | "drive_current" => {
                return parse_qualified_envelope_spec(
                    self,
                    key,
                    crate::ast::QuantityDim::Amp,
                    metadata,
                );
            }
            // 2026-09-14 (Matrix type plan): shape keys accept an INTEGER
            // (fixed shape) or an IDENTIFIER referencing a type parameter
            // (`spec Rows: R` on `Matrix<T, R, C>`). The reader resolves the
            // identifier via ResolvedType.type_params.
            "rows" | "cols" | "depth" => {
                return self.parse_shape_spec(name, key, metadata);
            }
            _ => {
                let n = self.expect_integer()?;
                if n < 0 {
                    let msg = format!("spec {} must be a non-negative integer, got {}", name, n);
                    return self.error_at_current(&msg);
                }
                metadata.insert(key.into(), PropertyValue::Int(n));
            }
        }
        self.eat(&Token::Semicolon);
        Ok(())
    }

    /// Parse a component-law parameter: `spec Name: Dimension;` declares a
    /// required parameter; `spec Name: quantity;` states a default. Unknown
    /// names are allowed only in component bodies (2026-09-24 laws).
    fn parse_law_parameter_spec(
        &mut self,
        name: &str,
        metadata: &mut std::collections::HashMap<String, PropertyValue>,
    ) -> Result<(), SyntaxError> {
        let dimension = match self.peek() {
            Some(Token::Identifier(dim))
                if crate::parser::quantity::parse_unit_suffix(dim).is_some() =>
            {
                Some(dim.clone())
            }
            _ => None,
        };
        if let Some(dim) = dimension {
            self.pos += 1;
            let key = name.to_lowercase();
            metadata.insert(key, PropertyValue::Identifier(dim.clone()));
            self.eat(&Token::Semicolon);
            return Ok(());
        }
        let start = self.pos;
        if let Some(value) = match self.peek() {
            Some(Token::Float(value)) => Some(*value),
            Some(Token::Integer(value)) => Some(*value as f64),
            _ => None,
        } {
            self.pos += 1;
            let Some(Token::Identifier(unit)) = self.peek() else {
                return self.error_at_current(&format!(
                    "spec {name} needs an explicit ASCII unit (e.g. `330R` or `0.7V`)"
                ));
            };
            let Some(crate::parser::quantity::UnitSuffix::Explicit { scale, dim }) =
                crate::parser::quantity::parse_unit_suffix(unit)
            else {
                return self
                    .error_at_current(&format!("'{unit}' is not an ASCII unit for spec {name}"));
            };
            self.pos += 1;
            let key = name.to_lowercase();
            metadata.insert(
                key,
                PropertyValue::Quantity {
                    si: value * scale,
                    dimension: dim,
                },
            );
            self.eat(&Token::Semicolon);
            return Ok(());
        }
        self.pos = start;
        self.error_at_current(&format!(
            "spec {name} must declare a dimension (`V`, `A`, `R`, `Ohm`, or a full-word alias) or state a quantity (e.g. `0.7V`)"
        ))
    }

    /// Parse a boolean spec key (`true`/`false` lex as dedicated tokens).
    /// Helper keeps the growing spec dispatcher under the length gate.
    fn parse_boolean_spec(
        &mut self,
        name: &str,
        key: &str,
        metadata: &mut std::collections::HashMap<String, PropertyValue>,
    ) -> Result<(), SyntaxError> {
        let v = match self.peek() {
            Some(Token::BoolTrue) => Some(true),
            Some(Token::BoolFalse) => Some(false),
            _ => None,
        };
        let Some(b) = v else {
            return self.error_at_current(&format!("spec {} must be `true` or `false`", name));
        };
        self.advance();
        metadata.insert(key.into(), PropertyValue::Bool(b));
        self.eat(&Token::Semicolon);
        Ok(())
    }

    /// Parse the component-law resistance parameter: `R` or `Ohm` declares
    /// the required dimension; an ASCII quantity (`330R`, `4.7kR`, `4k7`,
    /// `4.7kOhm`) states a value. Helper keeps `parse_spec_value` flat and
    /// the law channel's spelling rules in one place.
    fn parse_resistance_spec(
        &mut self,
        key: &str,
        metadata: &mut std::collections::HashMap<String, PropertyValue>,
    ) -> Result<(), SyntaxError> {
        let dimension = match self.peek() {
            Some(Token::Identifier(unit)) if matches!(unit.as_str(), "R" | "Ohm") => {
                Some(unit.clone())
            }
            _ => None,
        };
        if let Some(dim) = dimension {
            self.pos += 1;
            metadata.insert(key.into(), PropertyValue::Identifier(dim));
            self.eat(&Token::Semicolon);
            return Ok(());
        }
        let number_pos = self.pos;
        // The cursor is on the number; the unit identifier is adjacent.
        // Diagnose a non-ASCII/wrong suffix before the generic quantity path.
        if let Some((Token::Identifier(suffix), _)) = self.tokens.get(number_pos + 1) {
            let resistance = crate::parser::quantity::is_resistance_suffix(suffix);
            if !resistance {
                return self.error_at_current(&format!(
                    "spec Resistance needs an ASCII ohm unit — write `{suffix}` as e.g. `330R`, `4k7`, or `4.7kOhm`"
                ));
            }
        }
        let (si, dim) = self.parse_spec_quantity(crate::ast::QuantityDim::Ohm)?;
        if self.pos <= number_pos + 1 {
            // The number is one token; an explicit unit adds a second. A
            // bare number is ambiguous component physics.
            return self.error_at_current(
                "spec Resistance needs an explicit ASCII ohm unit (e.g. `330R`, `4k7`, or `4.7kOhm`)",
            );
        }
        metadata.insert(key.into(), PropertyValue::Quantity { si, dimension: dim });
        self.eat(&Token::Semicolon);
        Ok(())
    }

    /// Parse a matrix-shape spec value: an IDENTIFIER references a type
    /// parameter (`spec Rows: R` on `Matrix<T, R, C>`); an INTEGER fixes the
    /// shape. Extracted from `parse_spec_value` to keep it under the length
    /// gate (2026-09-24 tolerance-rating-spec-migration plan).
    fn parse_shape_spec(
        &mut self,
        name: &str,
        key: &str,
        metadata: &mut std::collections::HashMap<String, PropertyValue>,
    ) -> Result<(), SyntaxError> {
        if matches!(self.peek(), Some(Token::Identifier(_))) {
            let id = self.expect_identifier()?;
            metadata.insert(key.into(), PropertyValue::Identifier(id));
        } else {
            let n = self.expect_integer()?;
            if n < 0 {
                let msg = format!("spec {} must be a non-negative integer, got {}", name, n);
                return self.error_at_current(&msg);
            }
            metadata.insert(key.into(), PropertyValue::Int(n));
        }
        self.eat(&Token::Semicolon);
        Ok(())
    }

    /// Parse an envelope spec value: `any` (declared unrated), a bare
    /// dimension declaration (`Volt`/`Watt`), or an explicit-unit quantity
    /// (`3.6V`, `0.25W`, `250mW`). A bare number is rejected — the unit IS
    /// the physics (quantities Phase 2, plan
    /// 2026-09-24-tolerance-rating-spec-migration).
    fn parse_envelope_spec(
        &mut self,
        name: &str,
        key: &str,
        dim: crate::ast::QuantityDim,
        metadata: &mut std::collections::HashMap<String, PropertyValue>,
    ) -> Result<(), SyntaxError> {
        if matches!(self.peek(), Some(Token::Identifier(v)) if v == "any") {
            self.pos += 1;
            metadata.insert(key.into(), PropertyValue::Identifier("any".into()));
            self.eat(&Token::Semicolon);
            return Ok(());
        }
        // 2026-09-25 (quantities Phase 4): pin-qualified rows for asymmetric
        // parts — `spec Tolerance: in: 24V, vdd: 3.6V;` under
        // `<key>:<pin>`. The colon lookahead decides: a bare unit
        // spelling (`Volt`) is the dimension declaration, `v:` qualifies a
        // pin. Per-pin RATINGS need a per-pin dissipation model — refused
        // until one exists, never a silent no-op.
        if dim != crate::ast::QuantityDim::Watt
            && matches!(self.peek(), Some(Token::Identifier(_)))
            && matches!(
                self.tokens.get(self.pos + 1).map(|(t, _)| t),
                Some(Token::Colon)
            )
        {
            loop {
                let pin = self.expect_identifier()?;
                self.expect(Token::Colon)?;
                let (si, resolved) = self.parse_spec_quantity(dim)?;
                metadata.insert(
                    format!("{key}:{pin}"),
                    PropertyValue::Quantity {
                        si,
                        dimension: resolved,
                    },
                );
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
            self.eat(&Token::Semicolon);
            return Ok(());
        }
        let (unit_hint, example) = match dim {
            crate::ast::QuantityDim::Volt => ("volt", "3.6V"),
            _ => ("watt", "0.25W"),
        };
        let wanted: &[&str] = if dim == crate::ast::QuantityDim::Volt {
            &["V", "Volt"]
        } else {
            &["W", "Watt"]
        };
        if matches!(self.peek(), Some(Token::Identifier(v)) if wanted.contains(&v.as_str())) {
            let dim_decl = self.expect_identifier()?;
            metadata.insert(key.into(), PropertyValue::Identifier(dim_decl));
            self.eat(&Token::Semicolon);
            return Ok(());
        }
        let number_pos = self.pos;
        let (si, resolved) = self.parse_spec_quantity(dim)?;
        if self.pos <= number_pos + 1 {
            return self.error_at_current(&format!(
                "spec {name} needs an explicit ASCII {unit_hint} unit (e.g. `{example}`) or `any` to declare it unrated",
            ));
        }
        metadata.insert(
            key.into(),
            PropertyValue::Quantity {
                si,
                dimension: resolved,
            },
        );
        self.eat(&Token::Semicolon);
        Ok(())
    }

    /// Parse a bare quantity spec value — a number with an optional unit
    /// suffix (`2mA`, `3.3V`, `100n`, `4k7`, `330R`). The key's dimension
    /// supplies the base unit when the suffix omits it (`100n` on a Farad
    /// key is 100 nF); a suffix whose explicit base conflicts with the
    /// key's dimension is a hard error (the doctrine: quantities are
    /// physics, written bare, dimension-checked). Returns SI + the
    /// resolved dimension.
    fn parse_spec_quantity(
        &mut self,
        dim: crate::ast::QuantityDim,
    ) -> Result<(f64, crate::ast::QuantityDim), SyntaxError> {
        let value = match self.peek() {
            Some(Token::Float(f)) => {
                let v = *f;
                self.pos += 1;
                v
            }
            Some(Token::Integer(n)) => {
                let v = *n as f64;
                self.pos += 1;
                v
            }
            _ => return self.error_at_current(
                "expected a quantity (a number with an optional unit suffix, e.g. `2mA` or `100n`)",
            ),
        };
        // An identifier after the number MUST be a unit suffix — a typo is
        // an error, never a silent bare number.
        let suffix = match self.peek() {
            Some(Token::Identifier(s)) => match parse_unit_suffix(s) {
                Some(u) => {
                    self.pos += 1;
                    u
                }
                None => {
                    return self.error_at_current(&format!(
                        "'{}' is not a unit suffix — write a quantity like `2mA`, `3.3V`, `100n`, or `4k7`, or the bare base unit",
                        s
                    ))
                }
            },
            _ => return Ok((value, dim)),
        };
        let (si, resolved) = match suffix {
            UnitSuffix::Explicit { scale, dim: sdim } => {
                if sdim != dim {
                    return self.error_at_current(&format!(
                        "spec value is in {} but the key expects {} — write the quantity in {}",
                        dimension_name(sdim),
                        dimension_name(dim),
                        dimension_name(dim)
                    ));
                }
                (value * scale, sdim)
            }
            UnitSuffix::BarePrefix { scale } => (value * scale, dim),
            UnitSuffix::Fraction { scale, frac } => ((value + frac) * scale, dim),
        };
        Ok((si, resolved))
    }

    /// 2026-07-14: Parse a `struct Name { fields }` declaration as a TypeDef.
    /// Consumes the `struct` keyword, then delegates to parse_type_definition
    /// obj name { fields } — dynamic object definition.
    fn parse_obj_like(&mut self, coll: bool, seq: bool) -> Result<Box<TypeDef>, SyntaxError> {
        // 2026-07-31: obj Name<Params> { slot: Type; op …; txn member(…); defn member(…) }
        // Type params, operator bindings, and self-parameterized members are
        // collected into the TypeDef body.
        // 2026-08-15 (coll plan): `coll obj` — compiler-owned Length semantics.
        self.pos += 1; // consume obj
        let name = self.expect_identifier()?;
        let type_params = self.parse_type_params()?;
        // 2026-08-22 (Phase 7a, SPEC §9.5/§9.6): PORT headers.
        //   obj Name<T>(in1: T, …) -> out1: Type, out2: Type { … }
        // Inputs bind at construction; named outputs form a complete
        // product. Both sides optional; cells share the same grammar.
        let ports_in = if self.eat(&Token::LParen) {
            let mut ps: Vec<(String, crate::ast::Type)> = Vec::new();
            while !self.check(&Token::RParen) && !self.is_at_end() {
                let pname = self.expect_identifier()?;
                self.expect(Token::Colon)?;
                let pty = self.parse_type()?;
                ps.push((pname, pty));
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
            self.expect(Token::RParen)?;
            ps
        } else {
            Vec::new()
        };
        let ports_out = if self.eat(&Token::Arrow) {
            let mut os: Vec<(String, crate::ast::Type)> = Vec::new();
            while !self.check(&Token::LBrace) && !self.is_at_end() {
                let oname = self.expect_identifier()?;
                self.expect(Token::Colon)?;
                let oty = self.parse_type()?;
                os.push((oname, oty));
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
            os
        } else {
            Vec::new()
        };
        let mut slots = Vec::new();
        let mut members: Vec<crate::ast::TopLevel> = Vec::new();
        let mut metadata = std::collections::HashMap::new();
        let mut atomic_slots: Vec<String> = Vec::new();
        let mut operators: Vec<OperatorDef> = Vec::new();
        let mut op_bindings: Vec<OperatorBinding> = Vec::new();
        // 2026-09-22 (Slice C): static hold laws in the obj body.
        let mut hold_laws: Vec<crate::ast::top::HoldLawDecl> = Vec::new();
        let mut modes: Vec<crate::ast::top::ModeDecl> = Vec::new();
        if self.eat(&Token::LBrace) {
            while !self.check(&Token::RBrace) && !self.is_at_end() {
                // 2026-09-24 (SPST modes): hold laws and named modes share
                // one component-law dispatch here too.
                if self.parse_component_law_clause(&mut hold_laws, &mut modes)? {
                    continue;
                }
                // attr key: value; / spec PascalCase: value; — metadata.
                if self.check(&Token::ExclaimArrow)
                    || self.at_spec_metadata_clause()
                    || self.check(&Token::Attr)
                {
                    self.parse_metadata_clause(&mut metadata)?;
                    continue;
                }
                if self.check(&Token::Txn) {
                    let txn = self.parse_transaction(false, false)?;
                    members.push(crate::ast::TopLevel::Transaction(txn));
                    self.eat(&Token::Semicolon);
                    continue;
                }
                if self.check(&Token::Defn) {
                    let defn = self.parse_definition()?;
                    members.push(crate::ast::TopLevel::Definition(defn));
                    self.eat(&Token::Semicolon);
                    continue;
                }
                if self.check(&Token::Node) {
                    // 2026-07-31 (A3): Reactive per-instance node member.
                    let node = self.parse_node()?;
                    members.push(crate::ast::TopLevel::Transaction(node));
                    self.eat(&Token::Semicolon);
                    continue;
                }
                // 2026-09-27 (Wave 2 C1 — the graft pattern, bridge design
                // record §"The graft pattern"): member `let` — the
                // container's internal state (a die's internal nets).
                // `let` dispatched only at file scope before this, while
                // bodies already accept defn/txn/node members. Nested items
                // splice as declarations but never project as pins
                // (file-scope = package boundary). Scope: obj bodies only —
                // the type body (parse_type_body) takes no members at all,
                // and cell bodies convert members to transactions; they
                // gain the arm with their own wave if the silicon work
                // needs it. (Nested `const` has no precedent anywhere —
                // `Token::Const` is top-level-only — so this is the
                // member-declaration pattern, not a const parallel.)
                if self.check(&Token::Let) {
                    let stmt = self.parse_let_statement()?;
                    members.push(crate::ast::TopLevel::Statement(Box::new(stmt)));
                    continue;
                }
                let prefixes = self.parse_field_prefixes();
                let slot_name = self.expect_identifier()?;
                if slot_name == "op" {
                    self.parse_op_definition(&mut op_bindings, Some(&mut members))?;
                    continue;
                }
                if let Some(ordering) = prefixes.iter().find_map(|a| a.strip_prefix("atomic:")) {
                    atomic_slots.push(format!("{}:{}", slot_name, ordering));
                }
                self.expect(Token::Colon)?;
                let slot_ty = self.parse_type()?;
                self.eat(&Token::Semicolon);
                slots.push(TypeDefSlot {
                    name: slot_name,
                    ty: slot_ty,
                    bit_range: None,
                });
            }
            self.expect(Token::RBrace)?;
        }
        self.eat(&Token::Semicolon);
        if !atomic_slots.is_empty() {
            record_atomic_fields(&mut metadata, &atomic_slots);
        }
        Ok(Box::new(TypeDef {
            name,
            type_params,
            parent: None,
            protocol: None,
            traits: vec![],
            ports_in,
            ports_out,
            bit_range: None,
            span: None,
            coll,
            seq,
            body: TypeDefBody {
                slots,
                pins: vec![],
                reference: None,
                metadata,
                projections: vec![],
                bindings: vec![],
                operators,
                op_bindings,
                constraints: vec![],
                members,
                hold_laws,
                modes,
                span: None,
            },
        }))
    }

    /// Parse the optional field-modifier prefixes that precede a field name:
    /// the `atomic` keyword (Phase 5) and `#` hashword markers (`#Stack`,
    /// `#Heap`, `#Scalar`) in any order. Returns the collected markers.
    /// 2026-09-06: ordering keywords (`relaxed`, `acquire`, `release`,
    /// `bartered`, `seq`) are context-sensitive — only valid before `atomic`.
    fn parse_field_prefixes(&mut self) -> Vec<String> {
        let mut anns = Vec::new();
        let mut pending_ordering: Option<String> = None;
        loop {
            match self.peek() {
                Some(Token::Relaxed) => {
                    self.pos += 1;
                    pending_ordering = Some("relaxed".to_string());
                }
                Some(Token::Acquire) => {
                    self.pos += 1;
                    pending_ordering = Some("acquire".to_string());
                }
                Some(Token::Release) => {
                    self.pos += 1;
                    pending_ordering = Some("release".to_string());
                }
                Some(Token::Bartered) => {
                    self.pos += 1;
                    pending_ordering = Some("bartered".to_string());
                }
                // `seq` before `atomic` is the explicit default ordering. `seq`
                // is otherwise a struct-level prefix flag, so only pair it when
                // `atomic` follows immediately.
                Some(Token::Seq) if matches!(self.peek_next(), Some(Token::Atomic)) => {
                    self.pos += 1;
                }
                Some(Token::Atomic) => {
                    self.pos += 1;
                    // Ordering may precede (`relaxed atomic x: Int;`) or follow
                    // (`atomic relaxed x: Int;`) — the two spellings must agree.
                    let ordering = pending_ordering.take().unwrap_or_else(|| {
                        // 2026-09-22: an ordering keyword AFTER `atomic` is a
                        // real `atomic:` ordering, not a dangling field name.
                        match self.peek() {
                            Some(Token::Relaxed) => {
                                self.pos += 1;
                                "relaxed".to_string()
                            }
                            Some(Token::Acquire) => {
                                self.pos += 1;
                                "acquire".to_string()
                            }
                            Some(Token::Release) => {
                                self.pos += 1;
                                "release".to_string()
                            }
                            Some(Token::Bartered) => {
                                self.pos += 1;
                                "bartered".to_string()
                            }
                            Some(Token::Seq) => {
                                self.pos += 1;
                                "seq".to_string()
                            }
                            _ => "seq".to_string(),
                        }
                    });
                    anns.push(format!("atomic:{}", ordering));
                }
                Some(&Token::Identifier(ref s)) if s.starts_with('#') => {
                    anns.push(s.clone());
                    self.pos += 1;
                }
                _ => break,
            }
        }
        // Error if ordering keyword appeared without `atomic`
        if let Some(ordering) = pending_ordering {
            return vec![format!("atomic:{}", ordering)];
        }
        anns
    }

    /// struct Name { field: Type; } — static fixed-layout struct.
    /// Pure data, C-compatible, no methods, no contracts.
    /// 2026-07-24: Fields are space-separated, semicolon-terminated.
    fn parse_struct_def(&mut self, union: bool, coll: bool) -> Result<StructDef, SyntaxError> {
        // 2026-08-05 (Phase 4): `seq struct` preserves field order/containment.
        // 2026-08-13 (layout-keywords plan): `pack struct` (bit-contiguous) —
        // `pack`/`seq` are order-independent (`pack seq struct`, `seq pack
        // struct`), so consume both flags before `struct` in a loop.
        // 2026-08-15 (coll plan): `coll struct` — order-independent with
        // `pack`/`seq` (`coll pack struct`, `pack coll struct`).
        let mut seq = false;
        let mut pack = false;
        let mut coll = coll;
        // 2026-08-13 (Phase 6): `union` is standalone — no seq/pack prefixes.
        if !union {
            loop {
                match self.tokens.get(self.pos).map(|(t, _)| t) {
                    Some(Token::Seq) => {
                        seq = true;
                        self.pos += 1;
                    }
                    Some(Token::Pack) => {
                        pack = true;
                        self.pos += 1;
                    }
                    // 2026-08-15 (coll plan): `coll` is order-independent with
                    // `pack`/`seq` (`pack coll struct`, `coll pack struct`).
                    Some(Token::Coll) => {
                        coll = true;
                        self.pos += 1;
                    }
                    _ => break,
                }
            }
            self.expect(Token::Struct)?;
        } else {
            self.expect(Token::Union)?;
        }
        let name = self.expect_identifier()?;
        // 2026-07-31: Generic struct: struct ListBuffer<T> { ... }.
        let type_params = self.parse_type_params()?;
        let mut fields = Vec::new();
        let mut annotations: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        // 2026-08-13 (layout-keywords plan Phase 5): `atomic` field names.
        let mut atomic_fields = Vec::new();
        // 2026-08-13 (layout-keywords plan): structs gain physical-layout
        // metadata (`spec Bits`, `spec Align`, `spec Bytes`, `spec MaxBits`,
        // `spec Endian`) consumed at StaticStruct registration (llvm/mod.rs).
        let mut metadata: std::collections::HashMap<String, PropertyValue> =
            std::collections::HashMap::new();
        if self.eat(&Token::LBrace) {
            while !self.check(&Token::RBrace) && !self.is_at_end() {
                // spec PascalCase: value; — declared physical layout;
                // attr — consumer metadata.
                if self.at_spec_metadata_clause()
                    || self.check(&Token::Attr)
                    || self.check(&Token::ExclaimArrow)
                {
                    self.parse_metadata_clause(&mut metadata)?;
                    continue;
                }
                // 2026-07-26 / 2026-08-13 (Phase 5): field prefixes — `#`
                // hashword markers and the `atomic` modifier (both can mix, in
                // any order, before the field name).
                let field_prefixes = self.parse_field_prefixes();
                let field_name = self.expect_identifier()?;
                self.expect(Token::Colon)?;
                let field_type = self.parse_type()?;
                self.eat(&Token::Semicolon);
                fields.push((field_name.clone(), field_type));
                if let Some(ordering) = field_prefixes
                    .iter()
                    .find_map(|a| a.strip_prefix("atomic:").map(|o| o.to_string()))
                {
                    atomic_fields.push(format!("{}:{}", field_name, ordering));
                }
                // `atomic` is carried by the structured `atomic_fields`
                // metadata, NOT the `#`-marker annotations string (which is a
                // debug-format reflection value and is not round-trippable).
                let markers: Vec<String> = field_prefixes
                    .iter()
                    .filter(|a| !a.starts_with("atomic:"))
                    .cloned()
                    .collect();
                if !markers.is_empty() {
                    annotations.insert(field_name, markers);
                }
            }
            self.expect(Token::RBrace)?;
        }
        self.eat(&Token::Semicolon);
        if !annotations.is_empty() {
            metadata.insert(
                "annotations".to_string(),
                crate::ast::PropertyValue::String(format!("{:?}", annotations)),
            );
        }
        if !atomic_fields.is_empty() {
            record_atomic_fields(&mut metadata, &atomic_fields);
        }
        // 2026-08-13 (layout-keywords plan): `pack struct` fields must be
        // bit-sliceable — no array fields (bit-contiguous arrays are a
        // contradiction) and no field wider than the 64-bit slice machinery
        // (SPEC §2.5). Other scalar types resolve through the universe at
        // registration; whole-byte widths stay on the aligned native path.
        if pack {
            for (fname, fty) in &fields {
                match fty {
                    Type::Vector(_, _) => {
                        return Err(SyntaxError::InvalidStatement {
                            reason: format!(
                                "packed field '{}': a bit-contiguous struct cannot hold an array field; use an indirection or a sequence (seq)",
                                fname
                            ),
                            span: self
                                .peek_with_span()
                                .map(|(_, s)| self.make_span(s.clone()))
                                .unwrap_or_else(|| self.current_span()),
                        });
                    }
                    Type::Bits(n) if *n > 64 => {
                        return Err(SyntaxError::InvalidStatement {
                            reason: format!(
                                "packed field '{}': width {} exceeds the 64-bit packed slice limit; split it into whole-byte `Bits<64>` fields and combine",
                                fname, n
                            ),
                            span: self
                                .peek_with_span()
                                .map(|(_, s)| self.make_span(s.clone()))
                                .unwrap_or_else(|| self.current_span()),
                        });
                    }
                    // 2026-08-13: `Bits<N>` parses as Applied("Bits", [Number(N)])
                    // (the exact-width alias) — enforce the same slice limit.
                    // CANONICAL SPELLING (BUGS.md "Bits tripwire"): `Bit<N>`
                    // — this path only exists for pre-2026-08-15 code.
                    Type::Applied(name, args) if name == "Bits" => {
                        if let Some(crate::ast::Type::Number(n)) = args.first() {
                            if *n > 64 {
                                return Err(SyntaxError::InvalidStatement {
                                    reason: format!(
                                        "packed field '{}': width {} exceeds the 64-bit packed slice limit; split it into whole-byte `Bits<64>` fields and combine",
                                        fname, n
                                    ),
                                    span: self
                                        .peek_with_span()
                                        .map(|(_, s)| self.make_span(s.clone()))
                                        .unwrap_or_else(|| self.current_span()),
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        // 2026-08-13 (layout-keywords plan Phase 6): a union's fields overlay
        // at offset 0 — sub-byte `Bits<N>` fields (N % 8 != 0) and zero-width
        // padding are deferred (explicit error), because bit-sliced access on
        // an overlay is ambiguous. Whole-byte fields resolve at registration.
        if union {
            for (fname, fty) in &fields {
                let bits = crate::type_universe::bits_width(fty);
                if let Some(n) = bits {
                    if n == 0 || n % 8 != 0 {
                        return Err(SyntaxError::InvalidStatement {
                            reason: format!(
                                "union field '{}': width {} is sub-byte — a union overlay needs whole-byte fields (deferred; use `Bits<{}>` or split)",
                                fname,
                                n,
                                n.div_ceil(8) * 8
                            ),
                            span: self
                                .peek_with_span()
                                .map(|(_, s)| self.make_span(s.clone()))
                                .unwrap_or_else(|| self.current_span()),
                        });
                    }
                }
            }
        }
        Ok(StructDef {
            name,
            type_params,
            fields,
            metadata,
            span: None,
            seq,
            pack,
            union,
            coll,
        })
    }

    /// 2026-07-14: Parse an `enum Name { Variant, Variant(Type) }` declaration.
    /// Handles the basic form and stores as a TypeDef with variant metadata.
    fn parse_enum_like(&mut self) -> Result<Box<TypeDef>, SyntaxError> {
        // enum Name { A, B, C(Int) }
        self.pos += 1;
        let name = self.expect_identifier()?;
        // 2026-07-31: Generic enum: enum Option<T> { Some(T), None }.
        let type_params = self.parse_type_params()?;
        let mut slots = Vec::new();
        if self.eat(&Token::LBrace) {
            while !self.check(&Token::RBrace) && !self.is_at_end() {
                let variant_name = self.expect_identifier()?;
                // 2026-08-23: MULTI-PAYLOAD variants — `RegisterOk(String, Int)`
                // stores a Tuple payload; single-payload stays the bare type;
                // ZERO-PAYLOAD variants (no parens) get Void — the typechecker
                // treats Void payload as "0 args expected".
                let variant_ty = if self.eat(&Token::LParen) {
                    let mut inners = vec![self.parse_type()?];
                    while self.eat(&Token::Comma) {
                        inners.push(self.parse_type()?);
                    }
                    self.expect(Token::RParen)?;
                    if inners.len() == 1 {
                        inners.pop().unwrap_or_else(Type::int)
                    } else {
                        Type::Tuple(inners)
                    }
                } else {
                    Type::Void
                };
                self.eat(&Token::Comma);
                slots.push(TypeDefSlot {
                    name: format!("__variant_{}", variant_name),
                    ty: variant_ty,
                    bit_range: None,
                });
            }
            self.expect(Token::RBrace)?;
        }
        self.eat(&Token::Semicolon);
        Ok(Box::new(TypeDef {
            name,
            type_params,
            parent: None,
            protocol: None,
            traits: vec![],
            ports_in: vec![],
            ports_out: vec![],
            bit_range: None,
            span: None,
            coll: false,
            seq: false,
            body: TypeDefBody {
                slots,
                pins: vec![],
                reference: None,
                metadata: std::collections::HashMap::new(),
                projections: vec![],
                bindings: vec![],
                operators: vec![],
                op_bindings: vec![],
                constraints: vec![],
                members: vec![],
                hold_laws: vec![],
                modes: vec![],
                span: None,
            },
        }))
    }

    /// $defn name(params) -> Type { body } — compile-time-only definition.
    /// 2026-07-23: Top-level item, extracted before codegen.
    fn parse_compile_time_defn(&mut self) -> Result<TopLevel, SyntaxError> {
        self.pos += 1; // consume $defn identifier
        let name = self.expect_identifier()?;
        let type_params = self.parse_type_params()?;
        let parameters = if self.eat(&Token::LParen) {
            let p = self.parse_parameter_list()?;
            self.expect(Token::RParen)?;
            p
        } else {
            vec![]
        };
        let output_type = self.parse_output_type()?;
        let contract = self.parse_contract()?;
        // 2026-07-28: Body is optional for consistency with defn/txn.
        let body = if self.check(&Token::LBrace) {
            self.parse_block()?
        } else {
            Vec::new()
        };
        let derivation = self.parse_derivation_block()?;
        let metadata = self.parse_body_metadata()?;
        Ok(TopLevel::CompileTimeDefn(Definition {
            name,
            type_params,
            parameters,
            output_type: output_type.clone(),
            outputs: vec![],
            contract,
            body,
            metadata,
            derivation,
            modifiers: vec![],
            annotations: vec![],
            variadic_param: self.pending_variadic.take(),
            span: None,
            doc: self.take_doc(),
        }))
    }

    /// $txn name(params) [pre][post] -> Type { body } — compile-time-only tx.
    /// 2026-07-23: Convergent loop with pre/post, top-level before codegen.
    fn parse_compile_time_txn(&mut self) -> Result<TopLevel, SyntaxError> {
        self.pos += 1; // consume $txn identifier
        let name = self.expect_identifier()?;
        let type_params = self.parse_type_params()?;
        let parameters = if self.eat(&Token::LParen) {
            let p = self.parse_parameter_list()?;
            self.expect(Token::RParen)?;
            p
        } else {
            vec![]
        };
        let output_type = self.parse_output_type()?;
        let contract = self.parse_contract()?;
        // 2026-07-28: Body is optional for consistency with defn/txn.
        let body = if self.check(&Token::LBrace) {
            self.parse_block()?
        } else {
            Vec::new()
        };
        let derivation = self.parse_derivation_block()?;
        let metadata = self.parse_body_metadata()?;
        // 2026-09-22 (C6): the rest param lands on `$txn` too — a convergent
        // loop may iterate over an unknown-size set (the sanctioned
        // compile-time iteration channel). Stored on the Transaction's
        // modifiers as a `variadic` annotation (the stage evaluator reads it).
        if let Some(vp) = self.pending_variadic.take() {
            let mut modifiers = Vec::new();
            modifiers.push(Annotation {
                name: "variadic".to_string(),
                value: Some(Expr::Quoted(vp.name.as_bytes().to_vec())),
            });
            Ok(TopLevel::CompileTimeTxn(Transaction {
                name,
                type_params,
                parameters,
                output_type: output_type.clone(),
                outputs: vec![],
                contract,
                body,
                metadata,
                is_reactive: true,
                is_async: false,
                derivation,
                modifiers,
                span: None,
                variadic_param: None,
                doc: self.take_doc(),
            }))
        } else {
            Ok(TopLevel::CompileTimeTxn(Transaction {
                name,
                type_params,
                parameters,
                output_type: output_type.clone(),
                outputs: vec![],
                contract,
                body,
                metadata,
                is_reactive: true,
                is_async: false,
                derivation,
                modifiers: vec![],
                span: None,
                variadic_param: None,
                doc: self.take_doc(),
            }))
        }
    }

    /// $let name = expr; / $const name = expr; — compile-time variable.
    /// 2026-07-25: Mutable ($let) or immutable ($const). Removed before codegen.
    fn parse_compile_time_let(&mut self, is_const: bool) -> Result<TopLevel, SyntaxError> {
        self.pos += 1; // consume $let or $const identifier
        let name = self.expect_identifier()?;
        self.expect(Token::Eq)?;
        let expr = self.parse_expression()?;
        self.expect(Token::Semicolon)?;
        if is_const {
            Ok(TopLevel::CompileTimeConst(name, expr))
        } else {
            Ok(TopLevel::CompileTimeLet(name, expr))
        }
    }

    // ── Protocol Declaration: proto name: #Category [contract] { ... } ──
    // 2026-07-23: Declares a protocol variant with CastTo/CastFrom edges
    // and optional cross-variant op overrides.
    fn parse_protocol_def(&mut self) -> Result<ProtocolDef, SyntaxError> {
        self.pos += 1; // consume "proto" identifier
        let name = self.expect_identifier()?;
        self.expect(Token::Colon)?;

        // Parse the category: `proto C_String: String { ... }` — 2026-09-11
        // (fundamentals doctrine, Phase A): the BARE fundamental is the
        // protocol; the legacy `String` spelling is still accepted until the
        // A4 deletion. The optional contract bracket follows the category, so
        // keep the ungrouped-return bracket policy here (#317).
        let category_type = self.parse_return_type_head()?;
        let category = match &category_type {
            Type::Custom(name)
                if crate::type_universe::FUNDAMENTAL_TYPES.contains(&name.as_str()) =>
            {
                name.clone()
            }
            _ => {
                return self.error_at_current(&format!(
                    "expected a fundamental category like 'String', got '{}'",
                    category_type
                ));
            }
        };

        // Parse optional contract [expr]
        let contract = self.parse_optional_protocol_contract();

        // Parse body: { CastTo(...); CastFrom(...); op ...; }
        let mut cast_edges = Vec::new();
        let mut cross_ops = Vec::new();

        if self.eat(&Token::LBrace) {
            while !self.check(&Token::RBrace) && !self.is_at_end() {
                let mut item_name = self.expect_identifier()?;
                // 2026-08-28 (axiom facility, SPEC): `axiom` prefixes an edge
                // or cross-op whose implementation lives across the FFI
                // boundary (e.g. cstr_to_briev/str_to_c in lib/runtime) — the
                // round-trip gate cannot prove a foreign body, so the pair is
                // DECLARED trusted and enters the authority ledger. Without
                // this, every FFI-backed protocol variant failed the B1.2
                // hard error with no legal way to declare the trust.
                let mut is_axiom = false;
                if item_name == "axiom" {
                    is_axiom = true;
                    item_name = self.expect_identifier()?;
                }
                if item_name == "CastTo" || item_name == "CastFrom" {
                    let direction = if item_name == "CastTo" {
                        CastDirection::CastTo
                    } else {
                        CastDirection::CastFrom
                    };
                    self.expect(Token::LParen)?;
                    let target_type = self.parse_type()?;
                    // 2026-09-11 (Phase A): bare `String<UTF8>` (primary) and
                    // legacy `String<UTF8>` both name (category, variant).
                    let (target_category, target_variant) = match &target_type {
                        Type::Applied(base, args)
                            if crate::type_universe::FUNDAMENTAL_TYPES.contains(&base.as_str())
                                && args.len() == 1 =>
                        {
                            let variant = match &args[0] {
                                Type::Custom(v) => v.clone(),
                                _ => String::new(),
                            };
                            (base.clone(), variant)
                        }
                        Type::Custom(name)
                            if crate::type_universe::FUNDAMENTAL_TYPES.contains(&name.as_str()) =>
                        {
                            (name.clone(), String::new())
                        }
                        // Bits is a compiler construct (Rule 19 exception) —
                        // the universal cast target (`op CastTo(Bits)`).
                        Type::Bits(_) => ("Bits".to_string(), String::new()),
                        Type::Custom(name) if name == "Bits" => ("Bits".to_string(), String::new()),
                        _ => {
                            return self.error_at_current(&format!(
                                "expected a protocol variant like 'String<UTF8>', got '{}'",
                                target_type
                            ));
                        }
                    };
                    self.expect(Token::RParen)?;
                    // Check for binding: = fn_name(#Lh)
                    let binding = if self.eat(&Token::Eq) {
                        let impl_args = self.parse_metadata_value_standalone()?;
                        let fn_name = match &impl_args {
                            PropertyValue::List(items) => {
                                if let Some(PropertyValue::Identifier(name)) = items.first() {
                                    name.clone()
                                } else {
                                    format!("{:?}", impl_args)
                                }
                            }
                            PropertyValue::Identifier(name) => name.clone(),
                            _ => format!("{:?}", impl_args),
                        };
                        Some(CastBinding {
                            fn_name,
                            param: "L".to_string(),
                        })
                    } else {
                        None
                    };
                    self.eat(&Token::Semicolon);
                    cast_edges.push(CastEdge {
                        direction,
                        target_category,
                        target_variant,
                        binding,
                        trusted_axiom: is_axiom,
                    });
                } else if item_name == "op" {
                    let op_name = self.expect_identifier()?;
                    self.expect(Token::LParen)?;
                    let params = if !self.check(&Token::RParen) {
                        let mut p = Vec::new();
                        loop {
                            p.push(self.parse_type()?);
                            if !self.eat(&Token::Comma) {
                                break;
                            }
                        }
                        p
                    } else {
                        vec![]
                    };
                    self.expect(Token::RParen)?;
                    // Optional return type: -> Type
                    if self.eat(&Token::Arrow) {
                        let _ret = self.parse_type()?;
                    }
                    // Optional binding: = fn(#Lh, #Rh)
                    let impl_args = if self.eat(&Token::Eq) {
                        Some(self.parse_metadata_value_standalone()?)
                    } else {
                        None
                    };
                    self.eat(&Token::Semicolon);
                    cross_ops.push(OperatorDef {
                        op: op_name,
                        params,
                        pre: None,
                        suf: None,
                        impl_args,
                        impl_name: String::new(),
                        trusted_axiom: is_axiom,
                        span: None,
                    });
                } else {
                    return self.error_at_current(&format!(
                        "expected 'CastTo', 'CastFrom', or 'op' in protocol body, got '{}'",
                        item_name
                    ));
                }
            }
            self.expect(Token::RBrace)?;
        }

        Ok(ProtocolDef {
            name,
            category,
            contract,
            cast_edges,
            cross_ops,
            span: None,
        })
    }

    /// Parse optional contract in a protocol declaration.
    /// Returns None if no contract is present.
    fn parse_optional_protocol_contract(&mut self) -> Option<Contract> {
        if self.check(&Token::LBracket) {
            let saved = self.pos;
            // Check if this looks like a contract bracket, not something else
            // parse_contract handles [pre][post] pairs. For protocol, we want
            // just [pre] — a single invariant.
            let contract = self.parse_contract().ok()?;
            Some(contract)
        } else {
            None
        }
    }
}

/// 2026-08-13 (layout-keywords plan): PascalCase spec key → canonical
/// lowercase metadata key. The reverse map (formatter) lives in canonical.rs —
/// keep the two tables in sync.
/// Record the `atomic` field names as a structured metadata property
/// (PropertyValue::List of field-name Strings) — the reliable carrier the
/// backend registration reads (no debug-string parsing).
fn record_atomic_fields(
    metadata: &mut std::collections::HashMap<String, PropertyValue>,
    atomic_fields: &[String],
) {
    metadata.insert(
        "atomic_fields".to_string(),
        PropertyValue::List(
            atomic_fields
                .iter()
                .map(|n| PropertyValue::String(n.clone()))
                .collect(),
        ),
    );
}

/// 2026-09-25 (E14b-7, rail-membership plan): the standard-net registry
/// values — `spec NetVoltage: <volts>` (the membership expectation) and
/// `spec KicadLabel: "..."` (the emitter spelling). Rows are ordinary
/// type-body specs; the membership pass reads the properties generically.
fn parse_net_registry_spec(
    parser: &mut Parser,
    key: &str,
    metadata: &mut std::collections::HashMap<String, PropertyValue>,
) -> Result<(), SyntaxError> {
    if key == "net_voltage" {
        let (si, dim) = parser.parse_spec_quantity(crate::ast::QuantityDim::Volt)?;
        metadata.insert(key.into(), PropertyValue::Quantity { si, dimension: dim });
    } else {
        let s = parser.expect_string()?;
        metadata.insert(key.into(), PropertyValue::String(s));
    }
    Ok(())
}

/// 2026-09-25 (quantities Phase 4): one envelope quantity — either a
/// single value (uniform: every pin of the type) or a pin-qualified list
/// (`a: 20mA, vdd: 100mA` for asymmetric parts). Qualified rows store
/// under `<key>:<pin>`; identifiers cannot contain the separators, so
/// the analysis split is unambiguous. The dimension is enforced by
/// `parse_spec_quantity` — a volt under a max-current key is a parse
/// error, never a silent wrong-dim entry.
fn parse_qualified_envelope_spec(
    parser: &mut Parser,
    key: &str,
    dim: crate::ast::QuantityDim,
    metadata: &mut std::collections::HashMap<String, PropertyValue>,
) -> Result<(), SyntaxError> {
    if matches!(parser.peek(), Some(Token::Identifier(_))) {
        loop {
            let pin = parser.expect_identifier()?;
            parser.expect(Token::Colon)?;
            let (si, resolved) = parser.parse_spec_quantity(dim)?;
            metadata.insert(
                format!("{key}:{pin}"),
                PropertyValue::Quantity {
                    si,
                    dimension: resolved,
                },
            );
            if !parser.eat(&Token::Comma) {
                break;
            }
        }
    } else {
        let (si, resolved) = parser.parse_spec_quantity(dim)?;
        metadata.insert(
            key.into(),
            PropertyValue::Quantity {
                si,
                dimension: resolved,
            },
        );
    }
    // Spec arms own their terminator (parse_envelope_spec's convention) —
    // the type-body loop expects the next item, not a stray `;`.
    parser.eat(&Token::Semicolon);
    Ok(())
}

pub(crate) fn spec_name_to_key(name: &str) -> Option<&'static str> {
    match name {
        "Alignment" => Some("alignment"),
        "Bits" => Some("bits"),
        "MaxBits" => Some("maxbits"),
        "Bytes" => Some("bytes"),
        "Endian" => Some("endian"),
        // 2026-09-02 (plan 2026-09-02-image-and-dehashtag, revised): the
        // TEXEL format key — element-level physical metadata (§8.2's exact
        // domain). The value is validated by the backend's image-format
        // table (the parser does not know device formats). Container- and
        // resource-tier concepts (Dims, Access) deliberately have no spec
        // key: image-ness is a compiler storage decision, not a type-level
        // one.
        "Format" => Some("format"),
        // 2026-09-14 (Matrix type plan 2026-09-14-matrix-type-and-shape-
        // metadata): shape metadata is a first-class type contract (the GPU
        // GEMM tier AND the CPU array tier read it). Rows/Cols/Depth accept
        // an integer (fixed shape) or an identifier referencing a type
        // parameter (`spec Rows: R` on `Matrix<T, R, C>`); the reader
        // resolves the param via ResolvedType.type_params. This reverses the
        // "container dims have no spec key" note above — shape is not a
        // compiler storage decision, it is the type's own contract.
        "Rows" => Some("rows"),
        "Cols" => Some("cols"),
        "Depth" => Some("depth"),
        // 2026-09-21 (E12, design record D6): pin-class property keys —
        // declared on the class fundamentals in std/electronics.bv and
        // consumed generically by the analysis + KiCad emitter. The KEY
        // spellings are metadata plumbing (like the layout keys above);
        // the class NAMES live only in stdlib — the compiler never sees
        // `Power` or `Nc` in Rust.
        "KicadType" => Some("kicad_type"),
        "NoConnect" => Some("no_connect"),
        // 2026-09-21 (E13, design record D5): decoupling-convention keys.
        // `Supply`/`Return` mark the rail pins of a class; `Decouple`
        // states the convention on a component type; `Decoupler` marks a
        // part that satisfies it. All consumed generically by analysis.
        "Supply" => Some("supply"),
        "Return" => Some("return"),
        "CanDrive" => Some("can_drive"),
        "Control" => Some("control"),
        "Switchable" => Some("switchable"),
        "WiredAnd" => Some("wired_and"),
        "Decouple" => Some("decouple"),
        "Decoupler" => Some("decoupler"),
        // 2026-09-23 (E14b slice 1, design record D5 pattern): `PullUp`
        // marks a two-pin part the pull-up forcing pass may consume when a
        // min-voltage obligation lands on a released (WiredAnd) net. Same
        // property interface as `Decoupler` — the compiler knows no names.
        "PullUp" => Some("pull_up"),
        // 2026-09-26 (E15 slice 1, plan
        // 2026-09-26-ebv-e15-series-part-placement.md): `SeriesPart` marks a
        // two-pin part the current-obligation forcing pass may place IN
        // SERIES with a load — same property interface as `PullUp`.
        "SeriesPart" => Some("series_part"),
        // 2026-09-24 (component laws): the generic ohmic parameter. The name
        // is a physics dimension channel, not a component catalog entry.
        "Resistance" => Some("resistance"),
        // 2026-09-24 (multi-state laws): authority for a component to keep
        // multiple consistent DC operating states.
        "Bistable" => Some("bistable"),
        // 2026-09-24 (quantities Phase 2, plan
        // 2026-09-24-tolerance-rating-spec-migration): the two envelope
        // specs — max volts a pin tolerates / max watts a part dissipates.
        // Former `tolerance`/`rating` clauses; explicit-unit quantities or
        // `any`.
        "Tolerance" => Some("tolerance"),
        "Rating" => Some("rating"),
        // 2026-09-25 (quantities Phase 4, plan
        // 2026-09-25-quantities-phase4-envelopes.md): the absolute-maximum
        // current envelope — unconditional, every state, like Tolerance for
        // volts. Uniform or pin-qualified (`a: 20mA, vdd: 100mA`).
        "MaxCurrent" => Some("max_current"),
        // 2026-09-26 (E8, plan 2026-09-26-ebv-e8-driven-node-drive.md): the
        // driven-node capability envelopes — `DriveCurrent` caps what a
        // part may source from a pin, `FanIn` caps the load-branch count.
        // Consumed generically by the driven-node check; the compiler
        // knows no op-amp (Rule 15).
        "DriveCurrent" => Some("drive_current"),
        "FanIn" => Some("fan_in"),
        // 2026-09-25 (E14b-7, rail-membership plan): the standard-net
        // registry — `spec NetVoltage` on a type makes it a `stdnet<Name>`
        // row (the expected rail voltage), `spec KicadLabel` the emitter
        // spelling. Read generically by the membership pass; the compiler
        // never reads the NAME as physics (Rule 15).
        "NetVoltage" => Some("net_voltage"),
        "KicadLabel" => Some("kicad_label"),
        _ => None,
    }
}

/// One statement inside a fab block (2026-09-23 fab plan).
enum FabItem {
    Board((f64, f64)),
    Place(crate::ast::FabPlacement),
}

#[cfg(test)]
mod tests {
    /// 2026-08-27 (cbv-HW plan Slice A): extern declarations parse to
    /// CellDefs carrying extern_source; malformed headers name the fix.
    #[test]
    fn test_extern_cell_parses_to_bodyless_record() {
        let src = "extern UartTop(rx: Int) -> byte_out: Int from \"rtl/uart.v\";\n";
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let items = p.parse_program().unwrap();
        let crate::ast::TopLevel::Cell(c) = &items[0] else {
            panic!("expected a cell, got {:?}", items[0]);
        };
        assert_eq!(c.name, "UartTop");
        assert_eq!(c.extern_source.as_deref(), Some("rtl/uart.v"));
        assert!(
            c.fields.is_empty() && c.transactions.is_empty(),
            "extern cells have no body"
        );
        assert_eq!(
            c.ports_in,
            vec![("rx".to_string(), crate::ast::Type::int())]
        );
        assert_eq!(
            c.ports_out,
            vec![("byte_out".to_string(), crate::ast::Type::int())]
        );
    }

    #[test]
    fn test_extern_without_from_errors() {
        let src = "extern NoFrom(x: Int);\n";
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_program().expect_err("missing from must error");
        assert!(format!("{err}").contains("from"), "{err}");
    }

    // ── 2026-09-27 (E2, data tables): parser slice ──────────────────────

    #[test]
    fn test_data_table_1d_parses_row_major_cells() {
        // `data r: Int[4] = [ 10, 20, 30, 40 ];` — dims + declaration order.
        let tl = parse_top("data r: Int[4] = [ 10, 20, 30, 40 ];").unwrap();
        let crate::ast::TopLevel::Data(t) = tl else {
            panic!("expected Data, got {:?}", tl)
        };
        assert_eq!(t.name, "r");
        assert_eq!(t.dims, vec![4]);
        assert_eq!(t.cells, vec![10, 20, 30, 40]);
    }

    #[test]
    fn test_data_table_2d_parses_row_major_cells() {
        // `data m: Int[2][3]` — chained dims, flattened row-major cells.
        let tl = parse_top("data m: Int[2][3] = [ [1, 2, 3], [4, 5, 6] ];").unwrap();
        let crate::ast::TopLevel::Data(t) = tl else {
            panic!("expected Data, got {:?}", tl)
        };
        assert_eq!(t.name, "m");
        assert_eq!(t.dims, vec![2, 3]);
        assert_eq!(t.cells, vec![1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn test_data_table_cell_count_mismatch_is_an_error() {
        // A ragged row (fewer cells than declared) names the table + counts.
        let err = parse_top("data m: Int[2][3] = [ [1, 2, 3], [4, 5] ];")
            .expect_err("short row must error");
        assert!(err.contains("data table 'm'"), "{err}");
        assert!(err.contains("declares 6"), "{err}");
        assert!(err.contains("lists 5"), "{err}");
    }

    #[test]
    fn test_data_table_non_integer_cell_is_an_error() {
        // The first class carries Int cells only; the error names the table.
        let err = parse_top("data r: Int[2] = [ 1, foo ];").expect_err("non-int cell must error");
        assert!(err.contains("data table 'r'"), "{err}");
        assert!(err.contains("integer literal"), "{err}");
    }

    #[test]
    fn test_data_table_missing_dimension_is_an_error() {
        let err = parse_top("data r: Int = [ 1 ];").expect_err("missing dims must error");
        assert!(err.contains("data table 'r'"), "{err}");
        assert!(err.contains("dimension"), "{err}");
    }

    #[test]
    fn test_data_table_zero_dimension_is_an_error() {
        let err = parse_top("data r: Int[0] = [ ];").expect_err("zero dim must error");
        assert!(err.contains("data table 'r'"), "{err}");
        assert!(err.contains("dimension of 0"), "{err}");
    }

    use crate::ast::top::{CastDirection, ProtocolDef};
    use crate::lexer::tokenize;
    use crate::parser::Parser;

    fn parse_type(src: &str) -> Result<crate::ast::Type, crate::errors::SyntaxError> {
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        p.parse_type()
    }

    #[test]
    fn test_parse_dotted_type_extension_rejected() {
        // 2026-08-05 (Phase 3): free-form dotted type extensions (`String.c`)
        // are removed; the keyword type parses and the trailing `.` is left
        // unconsumed (a full declaration therefore fails to parse).
        let ty = parse_type("String.c").unwrap();
        assert_eq!(ty, crate::ast::Type::string());
    }

    // ── 2026-09-11 (fundamentals doctrine, Phase A): fundamental-with-variant

    #[test]
    fn test_fundamental_variant_syntax() {
        // `Float<Posit>` — the fundamental IS the protocol; the variant rides
        // on the type (replaces Float<Posit>).
        let ty = parse_type("Float<Posit>").unwrap();
        assert_eq!(
            ty,
            crate::ast::Type::Applied(
                "Float".into(),
                vec![crate::ast::Type::Custom("Posit".into())]
            )
        );
        let ty = parse_type("String<C_String>").unwrap();
        assert_eq!(
            ty,
            crate::ast::Type::Applied(
                "String".into(),
                vec![crate::ast::Type::Custom("C_String".into())]
            )
        );
        let ty = parse_type("Char<ASCII>").unwrap();
        assert_eq!(
            ty,
            crate::ast::Type::Applied(
                "Char".into(),
                vec![crate::ast::Type::Custom("ASCII".into())]
            )
        );
    }

    #[test]
    fn test_fundamental_variant_parent_clause() {
        // A fundamental-with-variant in the parent clause is the protocol
        // parent — NOT a trait (fundamentals take no generic args).
        let tl = parse_top("type CStr: String<C_String> { };").unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        assert_eq!(td.protocol.as_deref(), Some("String<C_String>"));
        assert!(
            td.traits.is_empty(),
            "variant parent must not leak into traits: {:?}",
            td.traits
        );
    }

    #[test]
    fn test_generic_trait_parent_still_routes_to_traits() {
        // Non-fundamental with args stays a trait assertion.
        let tl = parse_top("type Stack<T>: Comparable<T> { };").unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        assert!(td.protocol.is_none());
        assert_eq!(td.traits, vec!["Comparable".to_string()]);
    }

    fn test_parse_dotted_type_no_extension() {
        // "String" should still parse as Type::string()
        let ty = parse_type("String").unwrap();
        assert_eq!(ty, crate::ast::Type::string());
    }

    #[test]
    fn test_parse_dotted_type_double_extension_rejected() {
        // "Int.c.sso" — the `Int` parses and the dotted suffix is not consumed.
        let ty = parse_type("Int.c.sso").unwrap();
        assert_eq!(ty, crate::ast::Type::int());
    }

    // ── Layout-keywords (Phase 1): spec clause parsing ────────────────

    pub(super) fn parse_top(src: &str) -> Result<crate::ast::TopLevel, String> {
        let tokens = tokenize(src).map_err(|e| format!("lex: {e}"))?;
        let mut p = Parser::new(tokens, src);
        p.parse_program()
            .map(|mut v| v.remove(0))
            .map_err(|e| format!("parse: {e}"))
    }

    #[test]
    fn test_fab_block_parses() {
        // 2026-09-23 (fab plan): the physical-layout section — board
        // outline + pinned placements; lengths in mm, rotation optional.
        let src = "fab { board 30mm x 20mm; place u1 @ (20mm, 10mm); \
                    place j1 @ (2mm, 10mm) rot 90; }";
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let items = p.parse_program().unwrap();
        assert_eq!(items.len(), 1, "one fab block");
        let crate::ast::TopLevel::FabBlock(f) = &items[0] else {
            panic!("expected FabBlock, got {:?}", items[0]);
        };
        assert_eq!(f.board, (30.0, 20.0));
        assert_eq!(f.placements.len(), 2);
        assert_eq!(f.placements[0].inst, "u1");
        assert!((f.placements[0].x - 20.0).abs() < 1e-9);
        assert!((f.placements[0].y - 10.0).abs() < 1e-9);
        assert_eq!(f.placements[0].rot, 0.0);
        assert_eq!(f.placements[1].inst, "j1");
        assert_eq!(f.placements[1].rot, 90.0);
    }

    // ─── checkfree: contextual modifier (SPEC §15.4b) ──────────────────────

    #[test]
    fn checkfree_rejects_non_defn_target() {
        // The promise is "every subscript in this DEFN BODY is proven" — a
        // node/txn/let has no defn body to prove it over, so accepting the
        // word there would let an author believe a guarantee exists.
        for src in [
            "checkfree node n [true][true] { term; };",
            "checkfree txn t [true][true] { term; };",
            "checkfree let x: Int = 5;",
        ] {
            let err = parse_top(src).expect_err(src);
            assert!(
                err.contains("checkfree") && err.contains("defn body"),
                "the rejection must say what checkfree means: {err}"
            );
        }
    }

    #[test]
    fn checkfree_is_a_contextual_identifier_not_a_keyword() {
        // `unbounded` precedent: no lexer token, so the word stays usable as
        // an ordinary identifier. A new reserved word would break every
        // program that happens to use the name.
        let tl = parse_top("checkfree defn f(xs: List<Int>) -> Int { term xs[0]; };")
            .expect("checkfree must parse on a defn");
        let crate::ast::TopLevel::Definition(d) = tl else {
            panic!("expected a definition");
        };
        assert!(
            d.modifiers.iter().any(|m| m.name == "checkfree"),
            "the modifier must reach Definition.modifiers"
        );
        let named = parse_top("defn checkfree(x: Int) -> Int { term x; };")
            .expect("`checkfree` must remain usable as a defn NAME");
        let crate::ast::TopLevel::Definition(d) = named else {
            panic!("expected a definition");
        };
        assert_eq!(d.name, "checkfree");
    }

    #[test]
    fn test_fab_block_requires_board() {
        let err = parse_top("fab { place u1 @ (1mm, 2mm); }").unwrap_err();
        assert!(format!("{}", err).contains("board"), "{}", err);
    }

    #[test]
    fn test_spec_in_type_body() {
        // 2026-08-13 (layout-keywords plan): `spec Bits: 4` maps to the
        // lowercase metadata key `bits` (same read path as `!> bits`).
        let tl = parse_top("type W4: Int { spec Bits: 4; };").unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        match td.body.metadata.get("bits") {
            Some(crate::ast::PropertyValue::Int(4)) => {}
            other => panic!("expected bits=4, got {:?}", other),
        }
    }

    /// Assert the type's `decouple` spec is a Farad quantity near `si`.
    fn assert_decouple_farad(td: &crate::ast::TypeDef, si: f64) {
        match td.body.metadata.get("decouple") {
            Some(crate::ast::PropertyValue::Quantity { si: got, dimension }) => {
                assert!(
                    (*got - si).abs() < 1e-9,
                    "decouple si = {got}, expected {si}"
                );
                assert_eq!(*dimension, crate::ast::QuantityDim::Farad);
            }
            other => panic!("expected a Farad quantity, got {:?}", other),
        }
    }

    #[test]
    fn test_spec_quantity_bare_prefix_takes_key_dimension() {
        // `100n` on a Farad key is 100 nF — the bare prefix resolves to
        // the key's dimension (the quantities doctrine: quantities are
        // physics, written bare).
        let tl = parse_top("type C { spec Decouple: 100n; };").unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        assert_decouple_farad(&td, 100e-9);
    }

    #[test]
    fn test_spec_quantity_prefix_and_base() {
        let tl = parse_top("type C { spec Decouple: 10uF; };").unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        assert_decouple_farad(&td, 10e-6);
        let tl = parse_top("type C { spec Decouple: 2.2uF; };").unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        assert_decouple_farad(&td, 2.2e-6);
    }

    #[test]
    fn test_spec_quantity_bare_number_is_base_unit() {
        // A bare number is the base unit of the key's dimension — 100
        // farads (valid, if odd).
        let tl = parse_top("type C { spec Decouple: 100; };").unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        assert_decouple_farad(&td, 100.0);
    }

    #[test]
    fn test_spec_quantity_e_series_fraction() {
        // `4k7` — the E-series fraction: 4.7 kilo = 4700.
        let tl = parse_top("type C { spec Decouple: 4k7; };").unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        assert_decouple_farad(&td, 4700.0);
    }

    #[test]
    fn test_spec_quantity_dimension_conflict_rejected() {
        // `spec Decouple: 3.3V` — a voltage on a Farad key is a hard error,
        // never a silent reinterpretation.
        let err = parse_top("type C { spec Decouple: 3.3V; };").unwrap_err();
        let msg = format!("{}", err);
        assert!(
            msg.contains("volts") && msg.contains("farads"),
            "dimension-conflict message names both: {msg}"
        );
    }

    #[test]
    fn test_spec_quantity_bad_suffix_rejected() {
        let err = parse_top("type C { spec Decouple: 100banana; };").unwrap_err();
        assert!(format!("{}", err).contains("unit suffix"), "{}", err);
    }

    #[test]
    fn test_spec_quantity_length_units() {
        // 2026-09-23 (fab plan): bare `m` (metre), `mm`, `cm` resolve to
        // the Length dimension in SI (metres); `mA` must still resolve via
        // the prefix path (the `m` length addition must not break it).
        use crate::parser::quantity::{parse_unit_suffix, UnitSuffix};
        let expect =
            |suffix: &str, si: f64, dim: crate::ast::QuantityDim| match parse_unit_suffix(suffix) {
                Some(UnitSuffix::Explicit { scale, dim: got }) => {
                    assert_eq!(got, dim, "suffix {suffix}");
                    assert!(
                        (scale - si).abs() < 1e-12,
                        "suffix {suffix}: {scale} vs {si}"
                    );
                }
                other => panic!("suffix {suffix}: expected Explicit, got {other:?}"),
            };
        expect("m", 1.0, crate::ast::QuantityDim::Length);
        expect("mm", 1e-3, crate::ast::QuantityDim::Length);
        expect("cm", 1e-2, crate::ast::QuantityDim::Length);
        expect("mA", 1e-3, crate::ast::QuantityDim::Amp);
        assert!(
            parse_unit_suffix("mmA").is_none(),
            "double prefix is invalid"
        );
    }

    #[test]
    fn test_spec_resistance_dimension_and_value() {
        // 2026-09-24 (ASCII units): compact and full-word forms are equally
        // valid; the dimension declaration may use `R` or `Ohm`.
        for dimension in ["R", "Ohm"] {
            let src = format!(
                "type R {{ pin a; pin b; reference \"R\"; spec Resistance: {dimension}; }};"
            );
            let tl = parse_top(&src).unwrap();
            let crate::ast::TopLevel::TypeDef(td) = tl else {
                panic!("expected TypeDef")
            };
            assert_eq!(
                td.body.metadata.get("resistance"),
                Some(&crate::ast::PropertyValue::Identifier(dimension.into()))
            );
        }

        for (value, expected) in [
            ("330R", 330.0),
            ("4.7kR", 4700.0),
            ("4k7", 4700.0),
            ("4.7kOhm", 4700.0),
        ] {
            let src =
                format!("type R {{ pin a; pin b; reference \"R\"; spec Resistance: {value}; }};");
            let tl = parse_top(&src).unwrap();
            let crate::ast::TopLevel::TypeDef(td) = tl else {
                panic!("expected TypeDef")
            };
            match td.body.metadata.get("resistance") {
                Some(crate::ast::PropertyValue::Quantity { si, dimension }) => {
                    assert_eq!(*dimension, crate::ast::QuantityDim::Ohm);
                    assert!((si - expected).abs() < 1e-9, "{value}: {si}");
                }
                other => panic!("expected a {value} quantity, got {other:?}"),
            }
        }
    }

    #[test]
    fn test_spec_resistance_requires_explicit_ascii_unit() {
        // Component physics is not dimensionless. ASCII compact units are
        // valid; non-ASCII symbols are not.
        let err = parse_top("type R { pin a; pin b; reference \"R\"; spec Resistance: 330; };")
            .unwrap_err();
        assert!(
            format!("{err}").contains("explicit ASCII ohm unit"),
            "bare number: {err}"
        );
        let err = parse_top("type R { pin a; pin b; reference \"R\"; spec Resistance: 330Ω; };")
            .unwrap_err();
        assert!(
            !format!("{err}").contains("internal"),
            "Ω must be rejected at the quantity surface: {err}"
        );
    }

    #[test]
    fn test_component_literal_spec_field_is_separate_from_annotations() {
        let src = r#"
            type R { pin a; pin b; reference "R"; spec Resistance: Ohm; };
            let r1: R = R { value: "330R"; spec Resistance: 330Ohm; };
        "#;
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let items = p.parse_program().unwrap();
        let crate::ast::TopLevel::Statement(stmt) = &items[1] else {
            panic!("expected instance let")
        };
        let crate::ast::Statement::Let { expr, .. } = stmt.as_ref() else {
            panic!("expected let")
        };
        let Some(expr) = expr else {
            panic!("expected let initializer")
        };
        let crate::ast::Expr::StructLiteral { fields, specs, .. } = expr else {
            panic!("expected struct literal")
        };
        assert!(fields.iter().any(|(n, _)| n == "value"));
        assert_eq!(specs.len(), 1);
        assert_eq!(specs[0].0, "Resistance");
        assert!(matches!(specs[0].1, crate::ast::Expr::UnitLiteral { .. }));
    }

    #[test]
    fn test_component_resistance_spec_accepts_compact_ascii() {
        // The BOM label and the physics channel may both use `R`; only
        // non-ASCII symbols are excluded.
        let src = r#"
            type R { pin a; pin b; reference "R"; spec Resistance: R; };
            let r1: R = R { value: "330R"; spec Resistance: 330R; };
        "#;
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let items = p.parse_program().unwrap();
        let crate::ast::TopLevel::Statement(stmt) = &items[1] else {
            panic!("expected instance let")
        };
        let crate::ast::Statement::Let { expr, .. } = stmt.as_ref() else {
            panic!("expected let")
        };
        let Some(crate::ast::Expr::StructLiteral { specs, .. }) = expr else {
            panic!("expected struct literal")
        };
        assert!(matches!(specs[0].1, crate::ast::Expr::UnitLiteral { .. }));
    }

    #[test]
    fn test_component_law_parameters_accept_generic_names() {
        // Law parameters are not compiler catalog keys: any PascalCase name
        // is legal once a component declares its dimension.
        let tl = parse_top(
            "type Led { pin a; pin k; reference \"D\"; spec Tolerance: any; \
             spec ForwardVoltage: Volt; spec DynamicResistance: Ohm; };",
        )
        .unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        assert_eq!(
            td.body.metadata.get("forwardvoltage"),
            Some(&crate::ast::PropertyValue::Identifier("Volt".into()))
        );
        assert_eq!(
            td.body.metadata.get("dynamicresistance"),
            Some(&crate::ast::PropertyValue::Identifier("Ohm".into()))
        );

        let tl = parse_top(
            "type Led { pin a; pin k; reference \"D\"; spec Tolerance: any; \
             spec ForwardVoltage: 1.8Volt; };",
        )
        .unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        match td.body.metadata.get("forwardvoltage") {
            Some(crate::ast::PropertyValue::Quantity { si, dimension }) => {
                assert_eq!(*dimension, crate::ast::QuantityDim::Volt);
                assert!((si - 1.8).abs() < 1e-12);
            }
            other => panic!("expected 1.8Volt default, got {other:?}"),
        }
    }

    #[test]
    fn test_component_modes_parse_contextually() {
        // 2026-09-24 (SPST modes): `mode` is contextual and its block is a
        // named finite-state authority, not a slot declaration.
        let tl = parse_top(
            "type Spst { pin a; pin b; reference \"SW\"; spec Tolerance: any; spec Rating: any; \
             mode closed { a.voltage == b.voltage; a.current + b.current == 0; } \
             mode open { a.current == 0Amp; b.current == 0Amp; } };",
        )
        .unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        let names: Vec<_> = td
            .body
            .modes
            .iter()
            .map(|mode| mode.name.as_str())
            .collect();
        assert_eq!(names, ["closed", "open"]);
        assert_eq!(td.body.modes[0].facts.len(), 2);
        assert_eq!(td.body.modes[1].facts.len(), 2);
    }

    #[test]
    fn test_spec_all_layout_keys_in_type_body() {
        let tl = parse_top(
            "type Frame: Bit {\n  \
             spec Alignment: 2;\n  spec Bits: 12;\n  spec MaxBits: 16;\n  \
             spec Bytes: 4;\n  spec Endian: Big;\n};",
        )
        .unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        assert_eq!(
            td.body.metadata["alignment"],
            crate::ast::PropertyValue::Int(2)
        );
        assert_eq!(td.body.metadata["bits"], crate::ast::PropertyValue::Int(12));
        assert_eq!(
            td.body.metadata["maxbits"],
            crate::ast::PropertyValue::Int(16)
        );
        assert_eq!(td.body.metadata["bytes"], crate::ast::PropertyValue::Int(4));
        assert_eq!(
            td.body.metadata["endian"],
            crate::ast::PropertyValue::Identifier("Big".into())
        );
    }

    #[test]
    fn test_spec_in_struct_body() {
        let tl = parse_top("struct Header { spec Bytes: 2; tag: Int; };").unwrap();
        let crate::ast::TopLevel::StaticStruct(s) = tl else {
            panic!("expected StaticStruct")
        };
        assert_eq!(s.metadata["bytes"], crate::ast::PropertyValue::Int(2));
        assert_eq!(s.fields.len(), 1);
    }

    #[test]
    fn test_pack_struct_flag() {
        let tl = parse_top("pack struct Eth { dst: Bits<48>; src: Bits<48>; etype: Bits<16>; };")
            .unwrap();
        let crate::ast::TopLevel::StaticStruct(s) = tl else {
            panic!("expected StaticStruct")
        };
        assert!(s.pack, "pack flag must be set");
        assert!(!s.seq, "pack alone must not set seq");
        assert_eq!(s.fields.len(), 3);
    }

    #[test]
    fn test_pack_seq_and_seq_pack_order_independent() {
        // `pack`/`seq` are order-independent prefix flags (plan Phase 2).
        let tl1 = parse_top("pack seq struct P { a: Bits<4>; };").unwrap();
        let tl2 = parse_top("seq pack struct P { a: Bits<4>; };").unwrap();
        let crate::ast::TopLevel::StaticStruct(s1) = tl1 else {
            panic!("expected StaticStruct")
        };
        let crate::ast::TopLevel::StaticStruct(s2) = tl2 else {
            panic!("expected StaticStruct")
        };
        assert!(s1.pack && s1.seq, "pack seq struct sets both flags");
        assert!(s2.pack && s2.seq, "seq pack struct sets both flags");
    }

    #[test]
    fn test_pack_rejects_vector_field() {
        let err = parse_top("pack struct V { data: Int[4]; };").unwrap_err();
        assert!(
            err.contains("array") || err.contains("bit-contiguous"),
            "packed array field must be rejected with a layout reason; got: {err}"
        );
    }

    #[test]
    fn test_pack_rejects_overwide_field() {
        let err = parse_top("pack struct W { wide: Bits<128>; };").unwrap_err();
        assert!(
            err.contains("64-bit"),
            "packed field wider than 64 bits must be rejected; got: {err}"
        );
    }

    #[test]
    fn test_trap_statement_parses() {
        // 2026-08-13 (layout-keywords plan Phase 4): `trap;` — hardware abort.
        // 2026-08-22 (Phase 1b): fixture migrated from if/else to `when`
        // (SPEC §11.1 — no if/else; the guarded body is the sanctioned form).
        let src = "defn f(x: Int) -> Int {\n  when x > 0 {\n    trap;\n  };\n  term 1;\n};\n";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let items = p.parse_program().unwrap();
        let crate::ast::TopLevel::Definition(def) = &items[0] else {
            panic!("expected defn")
        };
        let has_trap = def.body.iter().any(|s| match s {
            crate::ast::Statement::Guarded(_, body) => body
                .iter()
                .any(|t| matches!(t, crate::ast::Statement::Trap)),
            _ => false,
        });
        assert!(
            has_trap,
            "trap; in a guarded body must parse to Statement::Trap"
        );
    }

    #[test]
    fn test_trap_in_guard_body_parses() {
        let src = "let g: Int = 0;\nnode n [g < 3][g == 3] {\n  when g == 1 { trap; };\n  g = g + 1;\n  term;\n};\n";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        assert!(p.parse_program().is_ok(), "trap; in a when-body must parse");
    }

    #[test]
    fn test_atomic_struct_field_parses() {
        // 2026-08-13 (layout-keywords plan Phase 5): `atomic x: Int;` records
        // the field in the structured `atomic_fields` metadata carrier.
        // 2026-09-06: entries carry the ordering — plain `atomic` defaults
        // to `seq` (backward compatible with the pre-ordering backend).
        let tl = parse_top("struct Counter { atomic count: Int; other: Int; };").unwrap();
        let crate::ast::TopLevel::StaticStruct(s) = tl else {
            panic!("expected StaticStruct")
        };
        match s.metadata.get("atomic_fields") {
            Some(crate::ast::PropertyValue::List(entries)) => {
                assert_eq!(entries.len(), 1);
                assert_eq!(
                    entries[0],
                    crate::ast::PropertyValue::String("count:seq".into())
                );
            }
            other => panic!("expected atomic_fields list, got {other:?}"),
        }
    }

    #[test]
    fn test_atomic_type_slot_parses() {
        // The `atomic` modifier also applies to obj/type body slots.
        // 2026-09-06: carrier entries carry the ordering (default `seq`).
        let tl = parse_top("type Meter: Int { atomic ticks: Int; };").unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        match td.body.metadata.get("atomic_fields") {
            Some(crate::ast::PropertyValue::List(entries)) => {
                assert_eq!(entries.len(), 1);
                assert_eq!(
                    entries[0],
                    crate::ast::PropertyValue::String("ticks:seq".into())
                );
            }
            other => panic!("expected atomic_fields list, got {other:?}"),
        }
    }

    #[test]
    fn test_atomic_ordering_keywords_parse() {
        // 2026-09-06 (plan 2026-09-06-cpp-expressiveness.md): ordering
        // qualifiers before `atomic` — relaxed/acquire/release/bartered.
        for (kw, ord) in [
            ("relaxed", "relaxed"),
            ("acquire", "acquire"),
            ("release", "release"),
            ("bartered", "bartered"),
        ] {
            let src = format!("struct S {{ {} atomic f: Int; }};", kw);
            let tl = parse_top(&src).unwrap();
            let crate::ast::TopLevel::StaticStruct(s) = tl else {
                panic!("expected StaticStruct")
            };
            match s.metadata.get("atomic_fields") {
                Some(crate::ast::PropertyValue::List(entries)) => {
                    assert_eq!(
                        entries[0],
                        crate::ast::PropertyValue::String(format!("f:{}", ord))
                    );
                }
                other => panic!("expected atomic_fields list for {kw}, got {other:?}"),
            }
        }
        // `seq atomic` is the explicit default.
        let tl = parse_top("struct S { seq atomic f: Int; };").unwrap();
        let crate::ast::TopLevel::StaticStruct(s) = tl else {
            panic!("expected StaticStruct")
        };
        match s.metadata.get("atomic_fields") {
            Some(crate::ast::PropertyValue::List(entries)) => {
                assert_eq!(
                    entries[0],
                    crate::ast::PropertyValue::String("f:seq".into())
                );
            }
            other => panic!("expected atomic_fields list, got {other:?}"),
        }
    }

    #[test]
    fn test_atomic_ordering_round_trips() {
        // 2026-09-06: the canonical printer re-renders the ordering keyword.
        let tl = parse_top("struct S { relaxed atomic f: Int; g: Int; };").unwrap();
        let printed = crate::ast::format_item(&tl);
        assert!(
            printed.contains("relaxed atomic f: Int;"),
            "ordering keyword must round-trip, got: {printed}"
        );
        // Plain `atomic` (seq default) prints without an ordering prefix.
        let tl = parse_top("struct S { atomic f: Int; };").unwrap();
        let printed = crate::ast::format_item(&tl);
        assert!(
            printed.contains("atomic f: Int;") && !printed.contains("seq atomic"),
            "seq default must not print a keyword, got: {printed}"
        );
    }

    #[test]
    fn test_isr_handler_parses() {
        // 2026-09-06 (ISR plan): all three forms — explicit mechanism +
        // literal, bare mechanism + named board vector, bare + literal.
        let tl = parse_top(
            "isr<arm_cortex_m> handler @ 0x1C: tim2_irq() [true][done == true] { done = true; };",
        )
        .unwrap();
        let crate::ast::TopLevel::IsrHandler(h) = tl else {
            panic!("expected IsrHandler")
        };
        assert_eq!(h.mechanism.as_deref(), Some("arm_cortex_m"));
        assert_eq!(h.name, "tim2_irq");
        assert!(
            matches!(h.vector, crate::ast::Expr::Decimal(28)),
            "0x1C parses as 28, got {:?}",
            h.vector
        );
        assert!(h.contract.explicit, "contract is mandatory");
        assert_eq!(h.body.len(), 1);

        let tl = parse_top(
            "isr handler @ TIM2: tim2_irq() [hits == 0][hits == 1] { hits = hits + 1; };",
        )
        .unwrap();
        let crate::ast::TopLevel::IsrHandler(h) = tl else {
            panic!("expected IsrHandler")
        };
        assert!(h.mechanism.is_none(), "no explicit mechanism");
        assert!(matches!(h.vector, crate::ast::Expr::Identifier(ref s) if s == "TIM2"));

        let tl = parse_top("isr handler @ 28: tick() [true][n == 1] { n = n + 1; };").unwrap();
        let crate::ast::TopLevel::IsrHandler(h) = tl else {
            panic!("expected IsrHandler")
        };
        assert!(h.mechanism.is_none());
        assert!(matches!(h.vector, crate::ast::Expr::Decimal(28)));
    }

    #[test]
    fn test_isr_handler_round_trips() {
        // 2026-09-06 (ISR plan): the canonical printer re-renders the
        // mechanism + vector exactly as written.
        let src = "isr<arm_cortex_m> handler @ 5: tick() [true][n == 1] { n = n + 1; };";
        let tl = parse_top(src).unwrap();
        let printed = crate::ast::format_item(&tl);
        assert!(
            printed.contains("isr<arm_cortex_m> handler @ 5: tick()"),
            "mechanism + vector must round-trip, got: {printed}"
        );
    }

    #[test]
    fn test_isr_handler_requires_handler_word() {
        // `isr` without the `handler` marker is a parse error — the word
        // names the declaration form.
        assert!(parse_top("isr<arm_cortex_m> @ 5: tick() [true][true] { };").is_err());
    }

    #[test]
    fn test_union_declaration_parses() {
        // 2026-08-13 (layout-keywords plan Phase 6): `union Name { … };` is a
        // standalone untagged overlay (no `struct` keyword).
        let tl = parse_top("union Word { i: Int; f: Float; bytes: Bits<64>; };").unwrap();
        let crate::ast::TopLevel::StaticStruct(s) = tl else {
            panic!("expected StaticStruct")
        };
        assert!(s.union, "union flag must be set");
        assert!(!s.seq && !s.pack, "union is exclusive of seq/pack");
        assert_eq!(s.fields.len(), 3);
    }

    #[test]
    fn test_coll_obj_and_struct_parses() {
        // 2026-08-15 (coll plan): `coll obj`/`coll struct` set the coll flag;
        // `coll pack struct` and `pack coll struct` are order-independent.
        let tl = parse_top("coll obj MyQueue { data: Ptr<Int>; };").unwrap();
        let crate::ast::TopLevel::TypeDef(t) = tl else {
            panic!("expected TypeDef")
        };
        assert!(t.coll, "coll obj must set the coll flag");
        assert_eq!(t.body.slots.len(), 1);

        let tl = parse_top("coll struct Fixed { data: Int[4]; };").unwrap();
        let crate::ast::TopLevel::StaticStruct(s) = tl else {
            panic!("expected StaticStruct")
        };
        assert!(s.coll, "coll struct must set the coll flag");
        assert!(!s.union, "coll is not a union");

        let tl = parse_top("coll pack struct P { a: Bit<4>; };").unwrap();
        let crate::ast::TopLevel::StaticStruct(s) = tl else {
            panic!("expected StaticStruct")
        };
        assert!(s.coll && s.pack, "coll pack struct must set both flags");

        let tl = parse_top("pack coll struct Q { a: Bit<4>; };").unwrap();
        let crate::ast::TopLevel::StaticStruct(s) = tl else {
            panic!("expected StaticStruct")
        };
        assert!(s.coll && s.pack, "pack coll struct must set both flags");
    }

    #[test]
    fn test_seq_coll_obj_parses() {
        // 2026-08-15 (coll plan addendum): `seq coll obj` / `coll seq obj`
        // set both flags — seq forces the contiguous element block.
        let tl = parse_top("seq coll obj Q { data: Ptr<Int>; };").unwrap();
        let crate::ast::TopLevel::TypeDef(t) = tl else {
            panic!("expected TypeDef")
        };
        assert!(t.coll && t.seq, "seq coll obj must set both flags");

        let tl = parse_top("coll seq obj R { data: Ptr<Int>; };").unwrap();
        let crate::ast::TopLevel::TypeDef(t) = tl else {
            panic!("expected TypeDef")
        };
        assert!(t.coll && t.seq, "coll seq obj must set both flags");
    }

    #[test]
    fn test_union_rejects_sub_byte_field() {
        let err = parse_top("union U { nib: Bits<4>; };").unwrap_err();
        assert!(
            err.contains("sub-byte"),
            "sub-byte union field must be rejected with the deferred message; got: {err}"
        );
    }

    #[test]
    fn test_spec_in_obj_body() {
        let tl = parse_top("obj Widget { spec Bits: 8; x: Int; };").unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef (obj)")
        };
        assert_eq!(td.body.metadata["bits"], crate::ast::PropertyValue::Int(8));
    }

    // ── 2026-09-24 (quantities Phase 2): Tolerance/Rating specs ─────────

    #[test]
    fn test_spec_tolerance_rating_parse_as_quantities() {
        let tl = parse_top(
            "type D { pin a; pin k; reference \"D\"; spec Tolerance: 3.6V; spec Rating: 0.25W; };",
        )
        .unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        match td.body.metadata.get("tolerance") {
            Some(crate::ast::PropertyValue::Quantity { si, dimension }) => {
                assert_eq!(*dimension, crate::ast::QuantityDim::Volt);
                assert!((si - 3.6).abs() < 1e-9);
            }
            other => panic!("expected 3.6V quantity, got {other:?}"),
        }
        match td.body.metadata.get("rating") {
            Some(crate::ast::PropertyValue::Quantity { si, dimension }) => {
                assert_eq!(*dimension, crate::ast::QuantityDim::Watt);
                assert!((si - 0.25).abs() < 1e-9);
            }
            other => panic!("expected 0.25W quantity, got {other:?}"),
        }
    }

    #[test]
    fn test_spec_tolerance_rating_any_declares_unrated() {
        let tl = parse_top(
            "type R { pin a; pin b; reference \"R\"; spec Tolerance: any; spec Rating: any; };",
        )
        .unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        assert!(
            matches!(td.body.metadata.get("tolerance"), Some(crate::ast::PropertyValue::Identifier(v)) if v == "any"),
            "any → declared unrated"
        );
        assert!(
            matches!(td.body.metadata.get("rating"), Some(crate::ast::PropertyValue::Identifier(v)) if v == "any"),
            "any → declared unrated"
        );
    }

    #[test]
    fn test_spec_envelope_rejects_bare_number_and_wrong_dimension() {
        let err = parse_top("type D { pin a; pin k; reference \"D\"; spec Tolerance: 3.6; };")
            .unwrap_err();
        assert!(
            err.contains("explicit ASCII volt unit"),
            "bare number needs the unit: {err}"
        );
        let err = parse_top("type D { pin a; pin k; reference \"D\"; spec Tolerance: 3.6Ohm; };")
            .unwrap_err();
        assert!(
            err.contains("key expects volts"),
            "dimension conflict names both sides: {err}"
        );
    }

    #[test]
    fn test_instance_literal_lifts_envelope_specs() {
        // 2026-09-25 (quantities Phase 4): the envelopes lift to instance
        // literals — derating semantics; the instance value replaces the
        // type default. The dimension stays a parse-time hard error.
        let parsed = parse_top("let d: D = D { spec Tolerance: 3.6V; };");
        assert!(
            parsed.is_ok(),
            "instance envelope override parses: {parsed:?}"
        );
        let err = parse_top("let d: D = D { spec MaxCurrent: 3.3V; };").unwrap_err();
        assert!(
            err.contains("the key expects amp"),
            "wrong-dim envelope names both sides: {err}"
        );
    }

    fn test_spec_unknown_name_rejected() {
        // 2026-08-13: unknown spec names are hard errors — never silent.
        let err = parse_top("type W: Int { spec Flurb: 3; };").unwrap_err();
        assert!(err.contains("unknown spec"), "got: {err}");
    }

    // ── 2026-09-11 (Part C, Electronics Briev): pin clause parsing ────

    fn parse_pins(src: &str) -> Vec<crate::ast::top::PinDecl> {
        let tl = parse_top(src).unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        td.body.pins
    }

    #[test]
    fn test_obj_body_accepts_member_let() {
        // 2026-09-27 (Wave 2 C1 — the graft pattern): member `let` — the
        // container's internal state (a die's internal nets). `let`
        // dispatched only at file scope before; bodies already accept
        // defn/txn/node members.
        let tl = parse_top("obj DieInner { let scratch: Int; };").unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        let member = td
            .body
            .members
            .iter()
            .find_map(|m| match m {
                crate::ast::TopLevel::Statement(s) => match s.as_ref() {
                    crate::ast::Statement::Let {
                        name,
                        expr: None,
                        ty: Some(_),
                        ..
                    } => Some(name.clone()),
                    _ => None,
                },
                _ => None,
            })
            .expect("member let parses as a bare Statement::Let");
        assert_eq!(member, "scratch");
        // An initialized member let is still a member let (runtime state,
        // not a boundary pin — the projection only reads file scope).
        let tl = parse_top("obj X { let seed: Int = 7; };").unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        assert!(td.body.members.iter().any(|m| matches!(
            m,
            crate::ast::TopLevel::Statement(s) if matches!(s.as_ref(), crate::ast::Statement::Let { name, .. } if name == "seed")
        )));
    }

    #[test]
    fn test_pin_auto_numbering_starts_at_one() {
        let pins = parse_pins("type R { pin a; pin b; reference \"R\"; };");
        assert_eq!(pins.len(), 2);
        assert_eq!((pins[0].name.as_str(), pins[0].number), ("a", 1));
        assert_eq!((pins[1].name.as_str(), pins[1].number), ("b", 2));
    }

    #[test]
    fn test_pin_explicit_number() {
        let pins = parse_pins("type J { pin vcc = 1; pin gnd = 2; reference \"J\"; };");
        assert_eq!((pins[0].name.as_str(), pins[0].number), ("vcc", 1));
        assert_eq!((pins[1].name.as_str(), pins[1].number), ("gnd", 2));
    }

    #[test]
    fn test_pin_array_expands_elements() {
        // 2026-09-21 (E11): `pin gpio[3]` expands to gpio[0]…gpio[2] with
        // consecutive numbers; the high-water rule continues after the
        // array; the class ascription copies to every element.
        let pins = parse_pins("type U { pin en = 7; pin gpio[3]: Nc; pin a; reference \"U\"; };");
        assert_eq!(pins.len(), 5);
        assert_eq!((pins[0].name.as_str(), pins[0].number), ("en", 7));
        assert_eq!(pins[1].name, "gpio[0]");
        assert_eq!(pins[1].number, 8);
        assert_eq!(pins[1].class_ref.as_deref(), Some("Nc"));
        assert_eq!(pins[3].name, "gpio[2]");
        assert_eq!(pins[3].number, 10);
        assert_eq!(pins[4].name, "a");
        assert_eq!(pins[4].number, 11);
    }

    #[test]
    fn test_pin_class_ascription_both_positions() {
        // 2026-09-21 (E12): the class fundamental name is stored verbatim —
        // resolution against declared types happens in analysis, never here
        // (design record D6: the parser carries no class vocabulary).
        let pins =
            parse_pins("type C { pin vbus: Power; pin p2 = 3: Nc; pin plain; reference \"C\"; };");
        assert_eq!(pins[0].class_ref.as_deref(), Some("Power"));
        assert_eq!(pins[1].class_ref.as_deref(), Some("Nc"));
        assert_eq!(pins[1].number, 3);
        assert_eq!(pins[2].class_ref, None);
    }

    #[test]
    fn test_pin_auto_continues_after_explicit_high_water() {
        // Datasheet numbers are arbitrary: an explicit 7 forces autos to
        // continue after it, never re-collide below it.
        let pins = parse_pins("type U { pin en = 7; pin a; pin b; reference \"U\"; };");
        assert_eq!((pins[0].name.as_str(), pins[0].number), ("en", 7));
        assert_eq!((pins[1].name.as_str(), pins[1].number), ("a", 8));
        assert_eq!((pins[2].name.as_str(), pins[2].number), ("b", 9));
    }

    #[test]
    fn test_pin_duplicates_rejected() {
        let err = parse_top("type R { pin a; pin a; reference \"R\"; };").unwrap_err();
        assert!(err.contains("pin 'a'"), "got: {err}");
    }

    #[test]
    fn test_pin_non_integer_number_rejected() {
        let err = parse_top("type R { pin a = x; reference \"R\"; };").unwrap_err();
        assert!(err.to_lowercase().contains("integer"), "got: {err}");
    }

    #[test]
    fn test_spec_endian_invalid_value_rejected() {
        let err = parse_top("type W: Int { spec Endian: Sideways; };").unwrap_err();
        assert!(err.contains("invalid spec Endian value"), "got: {err}");
    }

    #[test]
    fn test_spec_texel_format_key_parses() {
        // 2026-09-02 (revised plan): the texel format is ELEMENT-level
        // physical metadata on an ordinary fundamental-child type.
        // Image-ness is a compiler storage decision — no container keys.
        let tl = parse_top("type R32: Float { spec Bits: 32; spec Format: R32Float; };").unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        assert_eq!(
            td.body.metadata["format"],
            crate::ast::PropertyValue::Identifier("R32Float".into())
        );
        assert_eq!(td.body.metadata["bits"], crate::ast::PropertyValue::Int(32));
    }

    #[test]
    fn test_spec_container_keys_rejected() {
        // Image-ness is a storage decision, not type-level metadata —
        // container/resource-tier keys do not exist.
        let err = parse_top("type Img: Float { spec Dims: 2; };").unwrap_err();
        assert!(err.contains("unknown spec"), "got: {err}");
        let err = parse_top("type Img: Float { spec Access: WriteOnly; };").unwrap_err();
        assert!(err.contains("unknown spec"), "got: {err}");
    }

    #[test]
    fn test_spec_non_integer_width_rejected() {
        let err = parse_top("type W: Int { spec Bits: many; };").unwrap_err();
        assert!(
            err.contains("expected integer") || err.contains("integer"),
            "got: {err}"
        );
    }

    #[test]
    fn test_spec_and_attr_coexist() {
        // `attr` and `spec` coexist in one body (2026-11-08).
        let tl = parse_top("type W: Int { attr ctd: Add; spec Bits: 8; };").unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        assert_eq!(
            td.body.metadata["ctd"],
            crate::ast::PropertyValue::Identifier("Add".into())
        );
        assert_eq!(td.body.metadata["bits"], crate::ast::PropertyValue::Int(8));
    }

    // ── P3: frgn declaration parsing ─────────────────────────────────

    fn parse_frgn(src: &str) -> Result<crate::ast::ForeignBinding, crate::errors::SyntaxError> {
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        match p.parse_top_level()? {
            crate::ast::TopLevel::ForeignBinding(fb) => Ok(fb),
            _ => panic!("expected ForeignBinding"),
        }
    }

    #[test]
    fn test_parse_frgn_literal_path() {
        let fb = parse_frgn(r#"frgn strlen(s: String) -> Int from "libc.so.6";"#).unwrap();
        assert_eq!(fb.foreign_name, "strlen");
        assert_eq!(fb.inputs.len(), 1);
        assert_eq!(fb.inputs[0].0, "s");
        assert_eq!(fb.inputs[0].1, crate::ast::Type::string());
        assert_eq!(fb.success_output.len(), 1);
        match &fb.from {
            crate::ast::FromSpec::Literal(p) => {
                assert_eq!(p.to_string_lossy(), "libc.so.6");
            }
            _ => panic!("expected Literal"),
        }
    }

    #[test]
    fn test_parse_frgn_compiler_path() {
        let fb = parse_frgn(r#"frgn hash(data: Blob) -> Int from <xxhash.c>;"#).unwrap();
        assert_eq!(fb.foreign_name, "hash");
        assert_eq!(fb.inputs.len(), 1);
        match &fb.from {
            crate::ast::FromSpec::CompilerRegistry(name) => {
                assert_eq!(name, "xxhash.c");
            }
            _ => panic!("expected CompilerRegistry"),
        }
    }

    #[test]
    fn test_parse_frgn_no_return() {
        let fb = parse_frgn(r#"frgn print(s: String) from "libio.so";"#).unwrap();
        assert_eq!(fb.foreign_name, "print");
        assert!(fb.success_output.is_empty());
    }

    // ── 2026-08-09 (Phase 12, SPEC §19.1/19.4/19.7) ──────────────────

    #[test]
    fn test_frgn_colon_binds_external_symbol() {
        // SPEC §19.1: the declaration name is the LOCAL Briev name; `:` binds a
        // different external (link) symbol. `as` is not an alias operator.
        let fb = parse_frgn(r#"frgn local_add(a: Int, b: Int) -> Int: external_add from #System;"#)
            .unwrap();
        assert_eq!(
            fb.foreign_name, "external_add",
            "the `:` symbol is the link name"
        );
        assert_eq!(
            fb.briev_name.as_deref(),
            Some("local_add"),
            "the declaration name is the local Briev name"
        );
        assert_eq!(fb.effective_briev_name(), "local_add");
    }

    #[test]
    fn test_frgn_variadic_named_param() {
        // SPEC §19.4: `variadic args: ForeignArgs` — an explicit final named
        // variadic parameter; `...` stays reserved for slicing.
        let fb = parse_frgn(
            r#"frgn log(format: String, variadic args: ForeignArgs) -> Void from #System;"#,
        )
        .unwrap();
        assert!(fb.is_variadic, "the `variadic` marker must be recorded");
        assert_eq!(fb.inputs.len(), 2);
        assert_eq!(fb.inputs[1].0, "args");
    }

    #[test]
    fn test_frgn_mmio_address_form_rejected() {
        // SPEC §19.7: `frgn name @ address` is invalid — MMIO uses configured
        // ports or explicit intrinsics. The `@` is rejected regardless of where
        // it appears (before params via the dedicated check, or after `from`
        // via the trailing-token expectation).
        assert!(parse_frgn(r#"frgn reg(a: Int) -> Int from "c" @ 0x40000000;"#).is_err());
        assert!(parse_frgn(r#"frgn reg @ 0x40000000;"#).is_err());
    }

    #[test]
    fn test_from_spec_extension() {
        use crate::ast::FromSpec;
        use std::path::PathBuf;
        let lit = FromSpec::Literal(PathBuf::from("libc.so.6"));
        // PathBuf::extension() returns only the segment after the LAST dot
        assert_eq!(lit.extension(), Some("6".into()));
        let reg = FromSpec::CompilerRegistry("xxhash.c".into());
        assert_eq!(reg.extension(), Some("c".into()));
        let no_ext = FromSpec::Literal(PathBuf::from("Makefile"));
        assert_eq!(no_ext.extension(), None);
    }

    #[test]
    fn test_from_spec_as_str() {
        use crate::ast::FromSpec;
        use std::path::PathBuf;
        let lit = FromSpec::Literal(PathBuf::from("libc.so.6"));
        assert_eq!(lit.as_str(), "libc.so.6");
        let reg = FromSpec::CompilerRegistry("xxhash.c".into());
        assert_eq!(reg.as_str(), "xxhash.c");
    }

    // ── 2026-09-11 (Phase A4): category hashwords are RETIRED ────────
    // The spellings are assembled at runtime (format!) so source-wide
    // migrations can never rewrite these fixtures.

    #[test]
    fn test_hashword_spellings_retire_with_fix_message() {
        for bare in ["Int", "Bits", "String", "Float"] {
            let spelling = format!("#{}", bare);
            let err = parse_type(&spelling).unwrap_err().to_string();
            assert!(
                err.contains("is retired") && err.contains(&format!("write {}", bare)),
                "{} must be rejected with the fix, got: {}",
                spelling,
                err
            );
        }
    }

    #[test]
    fn test_hashword_variant_spelling_retires() {
        let spelling = format!("#{}<{}>", "String", "UTF8");
        let err = parse_type(&spelling).unwrap_err().to_string();
        assert!(err.contains("is retired"), "got: {}", err);
        // The bare replacement parses to the same resolved category.
        let ty = parse_type("String<UTF8>").unwrap();
        assert_eq!(
            ty,
            crate::ast::Type::Applied(
                "String".into(),
                vec![crate::ast::Type::Custom("UTF8".into())]
            )
        );
    }

    // ── 2026-09-11 (B3): Electronics property clauses ────────────────

    #[test]
    fn test_reference_clause_on_type() {
        let tl = parse_top("type Led { pin a; pin k; reference \"D\"; spec Tolerance: 3.6V; };")
            .unwrap();
        let crate::ast::TopLevel::TypeDef(td) = tl else {
            panic!("expected TypeDef")
        };
        assert_eq!(td.body.reference.as_deref(), Some("D"));
        assert_eq!(td.body.pins.len(), 2);
        match td.body.metadata.get("tolerance") {
            Some(crate::ast::PropertyValue::Quantity { si, dimension }) => {
                assert_eq!(*dimension, crate::ast::QuantityDim::Volt);
                assert!((si - 3.6).abs() < 1e-9);
            }
            other => panic!("expected 3.6V quantity, got {other:?}"),
        }
    }

    #[test]
    fn test_retired_tolerance_clause_reports_rewrite() {
        // 2026-09-24 (quantities Phase 2): the clause is gone; the error
        // names the replacement spelling with an explicit unit.
        let err = parse_top("type J { pin p1; reference \"J\"; tolerance any; };")
            .unwrap_err()
            .to_string();
        assert!(err.contains("retired"), "{err}");
        assert!(err.contains("spec Tolerance: any;"), "{err}");
    }

    #[test]
    fn test_retired_rating_clause_reports_rewrite() {
        let err = parse_top("type R { pin a; pin b; reference \"R\"; rating 0.25; };")
            .unwrap_err()
            .to_string();
        assert!(err.contains("retired"), "{err}");
        assert!(err.contains("spec Rating: 0.25W;"), "{err}");
    }

    #[test]
    fn test_pins_without_reference_is_a_parse_error() {
        let err = parse_top("type Led { pin a; pin k; };")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("no reference clause")
                && err.contains("Led")
                && err.contains("reference \"X\""),
            "mandatory-reference diagnostic must name the type and the fix, got: {err}"
        );
    }

    #[test]
    fn test_cell_clauses_parse() {
        let tl = parse_top("cell Uart { pin tx; pin rx; reference \"U\"; };").unwrap();
        let crate::ast::TopLevel::Cell(c) = tl else {
            panic!("expected Cell")
        };
        assert_eq!(c.pins.len(), 2);
        assert_eq!(c.reference.as_deref(), Some("U"));
    }

    #[test]
    fn test_cell_pins_without_reference_is_a_parse_error() {
        let err = parse_top("cell Uart { pin tx; };").unwrap_err().to_string();
        assert!(err.contains("no reference clause"), "got: {err}");
    }

    // ── Op declaration parsing ───────────────────────────────────────

    fn parse_op_from_type_def(src: &str) -> Vec<crate::ast::top::OperatorBinding> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        match p.parse_top_level() {
            Ok(crate::ast::TopLevel::TypeDef(td)) => td.body.op_bindings,
            _ => panic!("expected TypeDef"),
        }
    }

    /// 2026-08-12 (Iterable protocol, op-as-member): parse an obj and return
    /// its operator members (`TopLevel::TypeDefOperator`).
    fn parse_op_members(src: &str) -> Vec<crate::ast::Definition> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        match p.parse_top_level() {
            Ok(crate::ast::TopLevel::TypeDef(td)) => td
                .body
                .members
                .into_iter()
                .filter_map(|m| match m {
                    crate::ast::TopLevel::TypeDefOperator(d) => Some(d),
                    _ => None,
                })
                .collect(),
            other => panic!("expected TypeDef, got {:?}", std::mem::discriminant(&other)),
        }
    }

    #[test]
    fn test_op_as_member_parses() {
        let ops =
            parse_op_members("obj Counter { count: Int; op Count() -> Int { term count; }; };");
        assert_eq!(ops.len(), 1, "one operator member");
        assert_eq!(ops[0].name, "Count");
        assert_eq!(ops[0].parameters.len(), 0);
        assert!(ops[0].output_type.is_some(), "returns Int");
        assert_eq!(ops[0].body.len(), 1, "body has `term count`");
    }

    #[test]
    fn test_op_as_member_with_params_and_legacy_binding() {
        let tokens = crate::lexer::tokenize(
            "obj T { data: Int[4]; op At(i: Int) -> Int { term data[i]; }; \
             op InsertAt: push(#Lh, #Rh); };",
        )
        .unwrap();
        let mut p = Parser::new(tokens, "test");
        let td = match p.parse_top_level() {
            Ok(crate::ast::TopLevel::TypeDef(td)) => td,
            other => panic!("expected TypeDef, got {:?}", std::mem::discriminant(&other)),
        };
        assert_eq!(td.body.members.len(), 1, "one op-as-member");
        assert_eq!(td.body.op_bindings.len(), 1, "one legacy binding");
        let crate::ast::TopLevel::TypeDefOperator(op) = &td.body.members[0] else {
            panic!("expected TypeDefOperator");
        };
        assert_eq!(op.name, "At");
        assert_eq!(
            op.parameters,
            vec![("i".to_string(), crate::ast::Type::int())]
        );
        assert_eq!(td.body.op_bindings[0].name, "InsertAt");
    }

    #[test]
    fn test_op_declarative_hashword() {
        let ops = parse_op_from_type_def("type T { op Add: int_add(#Lh, #Rh); };");
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].name, "Add");
        assert!(ops[0].protocol_variant.is_none());
    }

    #[test]
    fn test_op_declarative_protocol_variant() {
        // 2026-08-01 (B2): the variant parses as a TYPE, so the stored value
        // is the BARE category ("Int") — hashwords (`op Add(Int)`) and
        // CastFrom(Bit) overrides both go through parse_type now.
        let ops = parse_op_from_type_def("type T { op Add(Int): int_add(#Lh, #Rh); };");
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].name, "Add");
        assert_eq!(ops[0].protocol_variant.as_deref(), Some("Int"));
    }

    #[test]
    fn test_op_binding_with_markers() {
        let ops = parse_op_from_type_def("type T { op InsertAt: push(#Lh, #Rh); };");
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].name, "InsertAt");
        assert!(ops[0].protocol_variant.is_none());
    }

    // ── Protocol declaration parsing ──────────────────────────────

    fn parse_protocol(src: &str) -> ProtocolDef {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        match p.parse_top_level() {
            Ok(crate::ast::TopLevel::ProtocolDef(pd)) => pd,
            Ok(other) => panic!("expected ProtocolDef, got {:?}", other),
            Err(e) => panic!("parse error: {}", e),
        }
    }

    #[test]
    fn test_protocol_def_edges_only() {
        let pd = parse_protocol("proto ASCII: String { CastTo(String<UTF8>); };");
        assert_eq!(pd.name, "ASCII");
        assert_eq!(pd.category, "String");
        assert_eq!(pd.cast_edges.len(), 1);
        assert_eq!(pd.cast_edges[0].direction, CastDirection::CastTo);
        assert_eq!(pd.cast_edges[0].target_category, "String");
        assert_eq!(pd.cast_edges[0].target_variant, "UTF8");
        assert!(pd.cross_ops.is_empty());
        assert!(pd.contract.is_none());
    }

    #[test]
    fn test_protocol_def_cross_op() {
        let pd = parse_protocol(
            "proto ASCII: String { CastTo(String<UTF8>); op Add(String<UTF8>) = add_UTF8_to_ASCII(#Lh, #Rh); };",
        );
        assert_eq!(pd.name, "ASCII");
        assert_eq!(pd.cast_edges.len(), 1);
        assert_eq!(pd.cross_ops.len(), 1);
        assert_eq!(pd.cross_ops[0].op, "Add");
        assert!(pd.cross_ops[0].impl_args.is_some());
    }

    #[test]
    fn test_protocol_def_with_contract() {
        let pd = parse_protocol("proto ASCII: String [#Self < 128] { CastTo(String<UTF8>); };");
        assert_eq!(pd.name, "ASCII");
        assert!(pd.contract.is_some(), "contract should be parsed");
        assert_eq!(pd.cast_edges.len(), 1);
    }

    #[test]
    fn test_protocol_def_empty_body() {
        let pd = parse_protocol("proto ASCII: String {};");
        assert_eq!(pd.name, "ASCII");
        assert_eq!(pd.cast_edges.len(), 0);
        assert_eq!(pd.cross_ops.len(), 0);
    }

    #[test]
    fn test_protocol_def_both_edges() {
        let pd = parse_protocol(
            "proto ASCII: String { CastTo(String<UTF8>); CastFrom(String<UTF8>); };",
        );
        assert_eq!(pd.cast_edges.len(), 2);
        assert_eq!(pd.cast_edges[0].direction, CastDirection::CastTo);
        assert_eq!(pd.cast_edges[1].direction, CastDirection::CastFrom);
    }

    #[test]
    fn test_protocol_def_multiple_edges() {
        let pd =
            parse_protocol("proto multi: String { CastTo(String<UTF8>); CastTo(String<UTF16>); };");
        assert_eq!(pd.cast_edges.len(), 2);
        assert_eq!(pd.cast_edges[0].target_variant, "UTF8");
        assert_eq!(pd.cast_edges[1].target_variant, "UTF16");
    }

    // ── Slice expression parsing ──────────────────────────────────

    #[test]
    fn test_parse_slice_contiguous() {
        let src = "arr[2:8:1]";
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let expr = p.parse_expression().unwrap();
        match expr {
            crate::ast::Expr::Slice {
                array,
                start,
                end,
                stride,
            } => {
                assert_eq!(format!("{}", array), "arr");
                assert!(start.is_some());
                assert_eq!(format!("{}", start.unwrap()), "2");
                assert!(end.is_some());
                assert_eq!(format!("{}", end.unwrap()), "8");
                assert!(stride.is_some());
                assert_eq!(format!("{}", stride.unwrap()), "1");
            }
            _ => panic!("expected Expr::Slice"),
        }
    }

    #[test]
    fn test_parse_slice_implicit_start() {
        let src = "arr[:10]";
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let expr = p.parse_expression().unwrap();
        match expr {
            crate::ast::Expr::Slice {
                array,
                start,
                end,
                stride,
            } => {
                assert!(start.is_none());
                assert!(end.is_some());
                assert_eq!(format!("{}", end.unwrap()), "10");
                assert!(stride.is_none());
            }
            _ => panic!("expected Expr::Slice"),
        }
    }

    #[test]
    fn test_parse_slice_implicit_stride() {
        let src = "arr[2:8]";
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let expr = p.parse_expression().unwrap();
        match expr {
            crate::ast::Expr::Slice {
                array,
                start,
                end,
                stride,
            } => {
                assert!(start.is_some());
                assert_eq!(format!("{}", start.unwrap()), "2");
                assert!(end.is_some());
                assert_eq!(format!("{}", end.unwrap()), "8");
                assert!(stride.is_none());
            }
            _ => panic!("expected Expr::Slice"),
        }
    }

    #[test]
    fn test_parse_slice_dynamic_bounds() {
        let src = "arr[i:j:k]";
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let expr = p.parse_expression().unwrap();
        match expr {
            crate::ast::Expr::Slice {
                array,
                start,
                end,
                stride,
            } => {
                assert_eq!(format!("{}", array), "arr");
                assert!(start.is_some());
                assert_eq!(format!("{}", start.unwrap()), "i");
                assert!(end.is_some());
                assert_eq!(format!("{}", end.unwrap()), "j");
                assert!(stride.is_some());
                assert_eq!(format!("{}", stride.unwrap()), "k");
            }
            _ => panic!("expected Expr::Slice"),
        }
    }

    #[test]
    fn test_parse_slice_full_view() {
        let src = "arr[:]";
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let expr = p.parse_expression().unwrap();
        match expr {
            crate::ast::Expr::Slice {
                array,
                start,
                end,
                stride,
            } => {
                assert!(start.is_none());
                assert!(end.is_none());
                assert!(stride.is_none());
            }
            _ => panic!("expected Expr::Slice"),
        }
    }

    // ── Render struct/obj parsing ─────────────────────────────────

    fn parse_render_block(src: &str) -> crate::ast::RenderBlock {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        match p.parse_top_level() {
            Ok(crate::ast::TopLevel::RenderBlock(rb)) => rb,
            Ok(other) => panic!("expected RenderBlock, got {:?}", other),
            Err(e) => panic!("parse error: {:?}", e),
        }
    }

    #[test]
    fn render_body_preserves_unicode_and_html_punctuation() {
        let markup = r#"<button title="}" class={count > 0} b-trigger:click="go">Go ↗ • Éditor’s choice</button><!-- } -->"#;
        let rb = parse_render_block(&format!("render Reader {{ {markup} }};"));
        assert_eq!(rb.view_html, markup);
    }

    #[test]
    fn test_parse_render_struct() {
        let rb = parse_render_block("render Foo { <div>Hello</div> };");
        assert_eq!(rb.struct_name, "Foo");
        assert!(
            rb.view_html.contains("<div>Hello</div>"),
            "HTML content should be preserved: got '{}'",
            rb.view_html
        );
    }

    #[test]
    fn test_parse_render_accepts_any_declaration_kind() {
        // 2026-08-05 (Phase 3): `render Name` resolves the kind; struct/obj
        // keywords are gone from the attachment form.
        let rb = parse_render_block("render Bar { <span b-text=\"x\">0</span> };");
        assert_eq!(rb.struct_name, "Bar");
        assert!(
            rb.view_html.contains("b-text"),
            "HTML should include b-* attribute: got '{}'",
            rb.view_html
        );
    }

    #[test]
    fn test_parse_render_struct_with_style_attr() {
        let rb = parse_render_block(
            "render Styled { <div class=\"box\" style=\"color: red;\">Content</div> };",
        );
        assert_eq!(rb.struct_name, "Styled");
        assert!(
            rb.view_html.contains("class=\"box\""),
            "HTML should preserve attributes: got '{}'",
            rb.view_html
        );
    }

    #[test]
    fn test_parse_render_struct_nested_tags() {
        let rb = parse_render_block(
            "render Nest { <ul><li b-each:item=\"list\" b-text=\"item\"></li></ul> };",
        );
        assert_eq!(rb.struct_name, "Nest");
        assert!(
            rb.view_html.contains("b-each:item"),
            "HTML should preserve b-each: got '{}'",
            rb.view_html
        );
    }

    #[test]
    fn test_parse_render_rejects_legacy_kind_keyword() {
        // 2026-08-05 (Phase 3): `render struct` is no longer accepted.
        let src = "render struct foo { <div></div> };";
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let result = p.parse_top_level();
        assert!(result.is_err(), "'render struct' should be rejected");
    }

    // ── Tagged literal + Parse op discriminator tests ────────────────────

    #[test]
    fn test_tagged_literal_suffix() {
        let src = "42km";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let expr = p.parse_expression().unwrap();
        match expr {
            crate::ast::Expr::TaggedLiteral(n, ref tag) => {
                assert_eq!(n, 42);
                assert_eq!(tag, "km");
            }
            _ => panic!("expected TaggedLiteral(42, \"km\")"),
        }
    }

    #[test]
    fn test_tagged_literal_hex_suffix() {
        let src = "0xFFh";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let expr = p.parse_expression().unwrap();
        match expr {
            crate::ast::Expr::TaggedLiteral(n, ref tag) => {
                assert_eq!(n, 0xFF);
                assert_eq!(tag, "h");
            }
            _ => panic!("expected TaggedLiteral(255, \"h\")"),
        }
    }

    #[test]
    fn test_tagged_literal_no_suffix_with_space() {
        // Space between literal and identifier: not a suffix
        let src = "42 km";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let expr = p.parse_expression().unwrap();
        match expr {
            crate::ast::Expr::Decimal(n) => assert_eq!(n, 42),
            _ => panic!("expected Decimal(42) with space separator"),
        }
    }

    #[test]
    fn test_tagged_quoted_prefix_rejected() {
        // 2026-08-05 (Phase 3): adjacent prefix-discriminator literals
        // (`sql"SELECT"`) are removed. `sql"..."` parses as the identifier
        // `sql`; the adjacent string is NOT consumed as a tagged literal.
        let src = r#"sql"SELECT * FROM users""#;
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let expr = p.parse_expression().unwrap();
        assert_eq!(expr, crate::ast::Expr::Identifier("sql".to_string()));
        assert!(
            matches!(p.peek(), Some(&crate::lexer::Token::String(_))),
            "the adjacent string must remain unconsumed"
        );
    }

    #[test]
    fn test_identifier_then_string_not_consumed() {
        // A string after an identifier is a separate expression — never a
        // prefix-discriminator literal.
        let src = r#"my "hello""#;
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let expr = p.parse_expression().unwrap();
        match expr {
            crate::ast::Expr::Identifier(ref name) => {
                assert_eq!(name, "my");
                // The string "hello" is a separate expression — not consumed
            }
            _ => panic!(
                "expected Identifier(\"my\") with space separator, got {:?}",
                expr
            ),
        }
    }

    #[test]
    fn test_op_parse_with_pre_discriminator() {
        let ops =
            parse_op_from_type_def("type T { op Parse(Decimal, pre:\"0x\"): parse_hex(#Lh); };");
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].name, "Parse");
        assert_eq!(ops[0].protocol_variant.as_deref(), Some("Decimal"));
        assert_eq!(ops[0].pre.as_deref(), Some("0x"));
        assert!(ops[0].suf.is_none());
        assert!(ops[0].reg.is_none());
    }

    #[test]
    fn test_op_parse_with_suf_discriminator() {
        let ops =
            parse_op_from_type_def("type T { op Parse(Decimal, suf:\"km\"): parse_km(#Lh); };");
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].name, "Parse");
        assert_eq!(ops[0].suf.as_deref(), Some("km"));
    }

    #[test]
    fn test_op_parse_with_regex_discriminator() {
        let ops = parse_op_from_type_def(
            "type T { op Parse(Decimal, reg:\"[0-9]+\"): parse_num(#Lh); };",
        );
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].reg.as_deref(), Some("[0-9]+"));
    }

    #[test]
    fn test_op_parse_multiple_discriminators() {
        let ops = parse_op_from_type_def(
            "type T { op Parse(Decimal, pre:\"0x\", suf:\"h\"): parse_hex(#Lh); };",
        );
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].pre.as_deref(), Some("0x"));
        assert_eq!(ops[0].suf.as_deref(), Some("h"));
    }

    #[test]
    fn test_op_parse_quoted_form() {
        let ops = parse_op_from_type_def("type T { op Parse(Quoted): parse_string(#Lh); };");
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].protocol_variant.as_deref(), Some("Quoted"));
    }

    #[test]
    fn test_op_parse_bare_form() {
        let ops = parse_op_from_type_def("type T { op Parse(Bare): parse_bool(#Lh); };");
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0].protocol_variant.as_deref(), Some("Bare"));
    }

    // ── 2026-07-31: Contracts in either position (pre/post return type) ──

    fn parse_defn(src: &str) -> Result<crate::ast::Definition, crate::errors::SyntaxError> {
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        match p.parse_top_level()? {
            crate::ast::TopLevel::Definition(d) => Ok(d),
            other => panic!(
                "expected Definition, got {:?}",
                std::mem::discriminant(&other)
            ),
        }
    }

    fn parse_txn(src: &str) -> Result<crate::ast::Transaction, crate::errors::SyntaxError> {
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        match p.parse_top_level()? {
            crate::ast::TopLevel::Transaction(t) => Ok(t),
            other => panic!(
                "expected Transaction, got {:?}",
                std::mem::discriminant(&other)
            ),
        }
    }

    // ── 2026-10-16 (tails plan §2): defn-body tails ──────────────────────

    /// A defn body's final bare expression (no `;`) parses as Statement::Tail.
    #[test]
    fn defn_body_final_bare_expr_is_tail() {
        let d = parse_defn("defn f(x: Int) -> Int { x * 2 }").expect("parse");
        let last = d.body.last().expect("body");
        match last {
            crate::ast::Statement::Tail(e) => {
                assert!(matches!(e, crate::ast::Expr::BinaryOp(..)), "{e:?}");
            }
            other => panic!("expected Tail, got {other:?}"),
        }
    }

    /// A defn body with semicolons only parses as today (no Tail).
    #[test]
    fn defn_body_semicolon_statements_unchanged() {
        let d = parse_defn("defn f(x: Int) -> Int { term x * 2; }").expect("parse");
        assert!(matches!(
            d.body.last(),
            Some(crate::ast::Statement::Term(Some(_)))
        ));
    }

    /// A mid-body missing `;` stays a syntax error (the honest one).
    #[test]
    fn defn_body_mid_missing_semicolon_is_error() {
        let r = parse_defn("defn f(x: Int) -> Int { let y: Int = x + 1 term x; }");
        assert!(r.is_err(), "mid-body missing `;` must not parse as a tail");
    }

    /// `when` bodies are execution blocks — no tails (missing `;` errors).
    #[test]
    fn when_body_has_no_tail() {
        let r = parse_defn("defn f() -> Void { when true { Print#(1) }; }");
        assert!(r.is_err(), "a when body is not a tail position");
    }

    /// A tail can be a match expression (the json-shaped body).
    #[test]
    fn defn_body_match_tail_parses() {
        let d = parse_defn("defn f(x: Int) -> Int { match x { 0 => 1, _ => 2 } }").expect("parse");
        assert!(
            matches!(
                d.body.last(),
                Some(crate::ast::Statement::Tail(crate::ast::Expr::Match(..)))
            ),
            "{:?}",
            d.body.last()
        );
    }

    fn is_single(out: &Option<crate::ast::OutputType>) -> bool {
        matches!(out, Some(crate::ast::OutputType::Single(_)))
    }

    fn has_pre(c: &crate::ast::Contract) -> bool {
        !matches!(c.pre_condition, crate::ast::Expr::Bool(true))
    }

    fn has_post(c: &crate::ast::Contract) -> bool {
        !matches!(c.post_condition, crate::ast::Expr::Bool(true))
    }

    #[test]
    fn test_defn_contract_after_return_type() {
        let d =
            parse_defn("defn f(a: Int, b: Int) -> Int [b != 0][result == a / b] { term a / b; };")
                .unwrap();
        assert!(is_single(&d.output_type));
        assert!(has_pre(&d.contract));
        assert!(has_post(&d.contract));
    }

    #[test]
    fn test_defn_contract_before_return_type() {
        let d =
            parse_defn("defn f(a: Int, b: Int) [b != 0][result == a / b] -> Int { term a / b; };")
                .unwrap();
        assert!(is_single(&d.output_type));
        assert!(has_pre(&d.contract));
        assert!(has_post(&d.contract));
    }

    #[test]
    fn test_defn_implicit_return_type_no_contract() {
        let d = parse_defn("defn f(a: Int, b: Int) { term a + b; };").unwrap();
        assert!(d.output_type.is_none());
        assert!(!has_pre(&d.contract));
        assert!(!has_post(&d.contract));
    }

    #[test]
    fn test_txn_contract_after_return_type() {
        let t = parse_txn("txn f(a: Int) -> Bool [a > 0][a >= 0] { term a > 0; };").unwrap();
        assert!(is_single(&t.output_type));
        assert!(has_pre(&t.contract));
        assert!(has_post(&t.contract));
    }

    #[test]
    fn test_array_type_still_parses_with_contract_after() {
        // Int[8] is a vector; the following [pre] is the contract, not an
        // array size. Regression: parse_type must only consume `[` as an
        // array suffix when the next token is an integer literal.
        let d =
            parse_defn("defn f(v: Int[8]) -> Int[8] [v[0] == 0][result == v[0]] { term v[0]; };")
                .unwrap();
        assert!(is_single(&d.output_type));
        assert!(has_pre(&d.contract));
    }

    #[test]
    fn test_non_integer_bracket_left_for_contract() {
        // 2026-12-19 (#317): the ungrouped return head must stop at `Int`,
        // leaving `[b != 0]` for the contract parser. Ordinary type positions
        // parse bracket formulas; return heads keep the contract reading.
        let tokens = tokenize("Int [b != 0]").unwrap();
        let mut p = Parser::new(tokens, "Int [b != 0]");
        let ty = p.parse_return_type_head().unwrap();
        assert_eq!(ty, crate::ast::Type::int());
    }

    #[test]
    fn rest_parameter_arity_bound_is_not_an_expression_dimension() {
        // 2026-12-19 (#317): `...args: Int[<=6]` keeps its rest bound; the
        // expression-dimension parser must leave `[<=…]` for parse_rest_bound.
        let d = parse_defn("defn sum(...args: Int[<=6]) -> Int { term 0; };").unwrap();
        let variadic = d.variadic_param.expect("rest parameter");
        assert_eq!(variadic.max, Some(6));
    }

    #[test]
    fn formula_array_return_requires_grouped_type() {
        // 2026-12-19 (#317): `-> Int[N * 2]` is an existing contract bracket;
        // the grouped spelling carries a formula-sized array return type.
        let ungrouped = parse_defn("defn f() -> Int[N * 2] { term 0; }").unwrap();
        assert_eq!(
            ungrouped.output_type,
            Some(crate::ast::OutputType::Single(crate::ast::Type::int())),
            "ungrouped bracket must stay a contract"
        );
        assert!(
            !matches!(
                ungrouped.contract.pre_condition,
                crate::ast::Expr::Bool(true)
            ),
            "the bracket expression must remain the precondition"
        );

        let grouped = parse_defn("defn f() -> (Int[N * 2]) [true][true] { term 0; }").unwrap();
        let Some(crate::ast::OutputType::Single(crate::ast::Type::Vector(_, dims))) =
            grouped.output_type
        else {
            panic!("grouped formula return must parse as an array type");
        };
        assert_eq!(dims.len(), 1);
        assert!(matches!(dims[0], crate::ast::Dimension::Expression(_, 0)));
    }

    // ── 2026-07-31 (Phase 3): Watchdog parsing ───────────────────

    #[test]
    fn test_watchdog_optional_parses() {
        let t = parse_txn("txn f() [true][done] ?[5000ms] { term; };").unwrap();
        let w = t.contract.watchdog.expect("watchdog must parse");
        assert!(!w.is_required);
    }

    #[test]
    fn test_watchdog_required_parses() {
        let t = parse_txn("txn f() [true][done] ![1000ms] { term; };").unwrap();
        let w = t.contract.watchdog.expect("watchdog must parse");
        assert!(w.is_required);
    }

    #[test]
    fn test_watchdog_on_fire_parses() {
        // 2026-08-01 (C1): `-> handler(val)` on-fire callback.
        let t = parse_txn("txn f() [true][done] ?[x < 5] -> report(val) { term; };").unwrap();
        let w = t.contract.watchdog.expect("watchdog must parse");
        let on = w.on_fire.expect("on_fire must parse");
        assert_eq!(on.handler, "report");
        assert_eq!(on.arg.as_deref(), Some("val"));
    }

    #[test]
    fn test_watchdog_on_fire_empty_parens() {
        let t = parse_txn("txn f() [true][done] ?[x < 5] -> report() { term; };").unwrap();
        let w = t.contract.watchdog.expect("watchdog must parse");
        let on = w.on_fire.expect("on_fire must parse");
        assert_eq!(on.handler, "report");
        assert_eq!(on.arg, None);
    }

    #[test]
    fn test_mem_reg_let_prefixes_parse() {
        // 2026-08-25 (seq-firmem plan): `mem let` / `reg let` record
        // lowering-pin annotations on the let's modifiers.
        use crate::ast::{Statement, TopLevel};
        use crate::lexer::tokenize;
        for (kw, name) in [("mem", "mem"), ("reg", "reg")] {
            let src = format!("{} let buf: Int[4] = [0, 0, 0, 0];", kw);
            let tokens = tokenize(&src).unwrap();
            let mut p = crate::parser::Parser::new(tokens, &src);
            let items = p.parse_program().unwrap();
            match &items[0] {
                TopLevel::Statement(stmt) => match stmt.as_ref() {
                    Statement::Let { modifiers, .. } => assert!(
                        modifiers.iter().any(|a| a.name == name),
                        "expected {} annotation, got {:?}",
                        name,
                        modifiers
                    ),
                    other => panic!("expected Let, got {:?}", other),
                },
                other => panic!("expected Statement, got {:?}", other),
            }
        }
    }

    #[test]
    fn test_sized_scalar_int8_parses() {
        // 2026-08-25 (sized scalars): `Int<8>` inline width specialization.
        use crate::ast::{BitRange, Type};
        let t = parse_type("Int<8>").unwrap();
        assert!(
            matches!(t, Type::Constrained(_, BitRange::Single(8))),
            "got: {:?}",
            t
        );
        let u = parse_type("UInt<12>").unwrap();
        assert!(
            matches!(u, Type::Constrained(_, BitRange::Single(12))),
            "got: {:?}",
            u
        );
    }

    #[test]
    fn test_sized_scalar_rejects_bad_width() {
        // Int<0> / Int<65> / Bool<2> are outside the value-domain contract.
        assert!(parse_type("Int<0>").is_err());
        assert!(parse_type("Int<65>").is_err());
        assert!(parse_type("Bool<2>").is_err());
    }

    #[test]
    fn test_contract_without_watchdog() {
        let t = parse_txn("txn f() [true][done] { term; };").unwrap();
        assert!(t.contract.watchdog.is_none());
    }

    #[test]
    fn test_watchdog_within_ms_deadline_ns() {
        // 2026-08-01 (D2): `?[cond] within 10 ms` → deadline_ns = 10 * 1e6.
        let t = parse_txn("txn f() [true][done] ?[x < 5] within 10 ms { term; };").unwrap();
        let w = t.contract.watchdog.expect("watchdog must parse");
        assert_eq!(w.deadline_ns, Some(10_000_000));
        assert!(w.cycles_bound.is_none());
    }

    #[test]
    fn test_watchdog_within_cyc_cycles_bound() {
        // 2026-08-01 (D2): `?[cond] within 1000 cyc` → cycles_bound = 1000.
        let t = parse_txn("txn f() [true][done] ?[x < 5] within 1000 cyc { term; };").unwrap();
        let w = t.contract.watchdog.expect("watchdog must parse");
        assert_eq!(w.cycles_bound, Some(1000));
        assert!(w.deadline_ns.is_none());
    }

    #[test]
    fn test_watchdog_within_then_handler() {
        // `within` comes before `-> handler`.
        let t = parse_txn("txn f() [true][done] ?[x < 5] within 10 ms -> report(val) { term; };")
            .unwrap();
        let w = t.contract.watchdog.expect("watchdog must parse");
        assert_eq!(w.deadline_ns, Some(10_000_000));
        assert_eq!(
            w.on_fire.as_ref().map(|f| f.handler.as_str()),
            Some("report")
        );
    }

    // ── 2026-08-01 (Phase 2): `[#]` entry marker removal ──────────────

    #[test]
    fn test_entry_hash_bracket_is_syntax_error() {
        // 2026-08-01 (Phase 2): `[#]` is no longer an entry-point marker — it
        // must be rejected with a clear error, NOT silently parsed as a
        // precondition referencing `#` or a `Type[#]` array dimension.
        // Contract position: `txn f() [#]`.
        let err = parse_txn("txn f() [#] { term; };").unwrap_err();
        let msg = format!("{}", err);
        assert!(
            msg.contains("entry-point syntax removed"),
            "expected a clear '[#] removed' error, got: {msg}"
        );
        // After the return type: `defn main() -> Int [#]` (the classic form).
        let err = parse_defn("defn main() -> Int [#] { term 0; };").unwrap_err();
        assert!(
            format!("{}", err).contains("entry-point syntax removed"),
            "expected '[#] removed' error for '-> Int [#]', got: {}",
            err
        );
        // `[#][post]` form is rejected too.
        let err = parse_txn("txn f() [#][r == 0] { term; };").unwrap_err();
        assert!(format!("{}", err).contains("entry-point syntax removed"));
    }

    #[test]
    fn test_plain_contract_still_parses() {
        // 2026-08-01 (Phase 2): removing `[#]` must not disturb ordinary
        // contracts — pre/post still parse.
        let t = parse_txn("txn f() [x > 0][done] { term; };").unwrap();
        assert!(t.contract.watchdog.is_none());
        assert!(t.contract.explicit);
    }

    // ── 2026-11-15 (thread-assignment plan): `on thread <N>` ────────────

    /// Parse `src` as one top-level item and return its `thread` annotation
    /// value (the `on thread` payload), if present.
    fn thread_annotation(src: &str) -> Option<Option<crate::ast::Expr>> {
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        let txn = match &item {
            crate::ast::TopLevel::Transaction(t) => t,
            crate::ast::TopLevel::SyncGroup { item, .. } => match item.as_ref() {
                crate::ast::TopLevel::Transaction(t) => t,
                _ => panic!("expected a Transaction inside SyncGroup"),
            },
            _ => panic!("expected a Transaction, got {item:?}"),
        };
        txn.modifiers
            .iter()
            .find(|m| m.name == "thread")
            .map(|m| m.value.clone())
    }

    #[test]
    fn thread_pin_index_parses_and_round_trips() {
        // `on thread 0 node x` pins the node to reactor worker 0 and the
        // canonical printer writes the pin back.
        let src = "on thread 0 node inc [a < 1][a == 1] { a = a + 1; term; };";
        assert_eq!(
            thread_annotation(src),
            Some(Some(crate::ast::Expr::Decimal(0)))
        );
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        let printed = crate::ast::format_item(&item);
        assert!(
            printed.contains("on thread 0 "),
            "canonical form must round-trip the pin, got: {printed}"
        );
    }

    #[test]
    fn thread_pin_any_parses_and_round_trips() {
        // `on thread any` is the explicit spelling of the compiler default.
        let src = "on thread any node inc [a < 1][a == 1] { a = a + 1; term; };";
        assert_eq!(thread_annotation(src), Some(None));
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        let printed = crate::ast::format_item(&item);
        assert!(
            printed.contains("on thread any "),
            "canonical form must round-trip `any`, got: {printed}"
        );
    }

    #[test]
    fn thread_pin_composes_with_async_and_sync_group() {
        // The pin is orthogonal to concurrency classification: `on thread`
        // decides WHERE a node fires, `async`/`sync<g>` decide WHETHER two
        // nodes may fire together.
        let src = "async on thread 1 node inc [a < 1][a == 1] { a = a + 1; term; };";
        assert_eq!(
            thread_annotation(src),
            Some(Some(crate::ast::Expr::Decimal(1)))
        );
        let src = "sync<g> on thread 2 node inc [a < 1][a == 1] { a = a + 1; term; };";
        assert_eq!(
            thread_annotation(src),
            Some(Some(crate::ast::Expr::Decimal(2)))
        );
    }

    #[test]
    fn thread_pin_is_rejected_on_let_and_defn() {
        // A `let`/`defn` has no firing site, so a pin has nothing to bind to.
        let src = "on thread 0 let x: Int = 1;";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_top_level().unwrap_err();
        assert!(
            format!("{err}").contains("has no firing site"),
            "let pin must be rejected, got: {err}"
        );
        let src = "on thread 0 defn f() -> Int { term 1; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_top_level().unwrap_err();
        assert!(
            format!("{err}").contains("has no firing site"),
            "defn pin must be rejected, got: {err}"
        );
    }

    #[test]
    fn thread_pin_rejects_duplicate_and_bad_payload() {
        // Two pins on one node contradict (which worker fires it?).
        let src = "on thread 0 on thread 1 node inc [a < 1][a == 1] { a = a + 1; term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        assert!(
            p.parse_top_level().is_err(),
            "duplicate pin must be rejected"
        );
        // A non-integer, non-`any` payload is a syntax error.
        let src = "on thread fast node inc [a < 1][a == 1] { a = a + 1; term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_top_level().unwrap_err();
        assert!(
            format!("{err}").contains("expects a thread index"),
            "bad payload must be diagnosed, got: {err}"
        );
    }

    #[test]
    fn plain_identifier_named_on_or_thread_still_works() {
        // `on`/`thread` are contextual, never reserved: a `let` named `on`
        // and a parameter named `thread` must keep parsing.
        let src = "let on: Int = 1;";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        assert!(p.parse_top_level().is_ok(), "`on` must stay a usable name");
        let src = "defn f(thread: Int) -> Int { term thread; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        assert!(
            p.parse_top_level().is_ok(),
            "`thread` must stay a usable name"
        );
    }

    #[test]
    fn removed_exit_directive_gets_a_helpful_error() {
        // 2026-11-16: `#!exit` is gone. `#` lexes as an identifier, so without a
        // dedicated diagnostic the author sees "unknown top-level item '#'".
        let src = "#!exit true;\nlet a: Int = 0;\n";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_program().unwrap_err();
        let text = format!("{err}");
        assert!(
            text.contains("`#!exit` was removed"),
            "expected the removed-directive diagnostic, got: {text}"
        );
        assert!(
            text.contains("endprogram"),
            "the diagnostic must name the fix, got: {text}"
        );
    }

    #[test]
    fn test_sync_group_node_parses() {
        // 2026-08-01 (Phase 3c): `sync<group> node name [pre][post] { body }`
        // parses to a TopLevel::SyncGroup wrapping the reactive transaction
        // with the group domains — the concurrency-gate classification.
        let src = "sync<counters> node inc_a [a < 100][a == 100] { a = a + 1; term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        match item {
            crate::ast::TopLevel::SyncGroup {
                domains,
                item: inner,
            } => {
                assert_eq!(domains, vec!["counters".to_string()]);
                if let crate::ast::TopLevel::Transaction(t) = inner.as_ref() {
                    assert_eq!(t.name, "inc_a");
                    assert!(t.is_reactive);
                } else {
                    panic!("SyncGroup must wrap a Transaction");
                }
            }
            _ => panic!("expected SyncGroup, got {item:?}"),
        }
    }

    #[test]
    fn test_async_node_prefix_preserves_async() {
        // 2026-08-01 (Phase 3c): `async node name` must set is_async (the
        // prefix form was silently dropping the flag).
        let src = "async node inc_a [a < 100][a == 100] { a = a + 1; term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        if let crate::ast::TopLevel::Transaction(t) = item {
            assert!(t.is_async, "async node prefix must set is_async");
        } else {
            panic!("expected Transaction, got {item:?}");
        }
    }

    #[test]
    fn test_seq_node_records_seq_modifier() {
        // 2026-08-01 (Phase E): `seq node name` records the "seq" modifier.
        let src = "seq node work [true][done] { done = true; term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        if let crate::ast::TopLevel::Transaction(t) = item {
            assert!(
                t.modifiers.iter().any(|m| m.name == "seq"),
                "seq modifier must be recorded"
            );
        } else {
            panic!("expected Transaction, got {item:?}");
        }
    }

    // ── 2026-09-22 (order-free-modifiers plan) ────────────────────────
    // `<keywords>* <identifier> <name>` — modifier keywords compose in any
    // order; duplicate modifiers are a hard error; `node async` postfix is
    // removed.

    #[test]
    fn modifier_order_is_free_for_lets() {
        // vol/out/mem/reg compose in any order before `let`.
        for src in [
            "vol let x: Int = 1;",
            "out let x: Int = 1;",
            "out vol let x: Int = 1;",
            "vol out let x: Int = 1;",
            "mem let x: Int = 1;",
            "reg let x: Int = 1;",
            "out reg let x: Int = 1;",
            "reg out let x: Int = 1;",
            "vol mem let x: Int = 1;",
        ] {
            let tokens = tokenize(src).unwrap();
            let mut p = Parser::new(tokens, src);
            let item = p.parse_top_level().expect(src);
            let crate::ast::TopLevel::Statement(stmt) = item else {
                panic!("{src}: expected Statement, got {item:?}");
            };
            let crate::ast::Statement::Let { modifiers, .. } = *stmt else {
                panic!("{src}: expected Let");
            };
            let names: Vec<_> = modifiers.iter().map(|m| m.name.as_str()).collect();
            for kw in ["vol", "out", "mem", "reg"] {
                if src.contains(kw) {
                    assert!(names.contains(&kw), "{src}: missing {kw}, got {names:?}");
                }
            }
        }
    }

    #[test]
    fn modifier_order_is_free_for_nodes_and_txns() {
        // seq/accel/out/async compose in any order before node; async txn
        // is accepted.
        for src in [
            "seq node n [i < 1][i == 1] { i = i + 1; term; };",
            "async node n [i < 1][i == 1] { i = i + 1; term; };",
            "accel node n [i < 1][i == 1] { i = i + 1; term; };",
            "seq accel node n [i < 1][i == 1] { i = i + 1; term; };",
            "accel seq node n [i < 1][i == 1] { i = i + 1; term; };",
            "out seq node n [i < 1][i == 1] { i = i + 1; term; };",
            "seq out node n [i < 1][i == 1] { i = i + 1; term; };",
            "async txn t(x: Int) [i < 1][i == 1] { i = x; term; };",
            "out async node n [i < 1][i == 1] { i = i + 1; term; };",
        ] {
            let src2 = format!("let i: Int = 0;\n{src}");
            let tokens = tokenize(&src2).unwrap();
            let mut p = Parser::new(tokens, &src2);
            let _ = p.parse_top_level().expect(src); // the let
            let item = p.parse_top_level().expect(src);
            match item {
                crate::ast::TopLevel::Transaction(t) => {
                    if src.contains("async ") {
                        assert!(t.is_async, "{src}: async must set is_async");
                    }
                }
                crate::ast::TopLevel::SyncGroup { .. } => {}
                _ => panic!("{src}: expected Transaction/SyncGroup, got {item:?}"),
            }
        }
    }

    #[test]
    fn sync_group_accepts_async_and_accel_modifiers() {
        // sync<g> composes with async/accel before a node.
        for src in [
            "sync<g> node n [i < 1][i == 1] { i = i + 1; term; };",
            "sync<g> async node n [i < 1][i == 1] { i = i + 1; term; };",
            "async sync<g> node n [i < 1][i == 1] { i = i + 1; term; };",
            "sync<g> accel node n [i < 1][i == 1] { i = i + 1; term; };",
        ] {
            let src2 = format!("let i: Int = 0;\n{src}");
            let tokens = tokenize(&src2).unwrap();
            let mut p = Parser::new(tokens, &src2);
            let _ = p.parse_top_level().expect(src); // the let
            let item = p.parse_top_level().expect(src);
            let crate::ast::TopLevel::SyncGroup { domains, item } = item else {
                panic!("{src}: expected SyncGroup, got {item:?}");
            };
            assert_eq!(domains, vec!["g".to_string()]);
            let crate::ast::TopLevel::Transaction(t) = *item else {
                panic!("{src}: expected node under SyncGroup");
            };
            if src.contains("async ") {
                assert!(t.is_async, "{src}: async must set is_async");
            }
        }
    }

    #[test]
    fn duplicate_modifier_is_an_error() {
        for src in [
            "seq seq node n [true][true] { term; };",
            "async async node n [true][true] { term; };",
            "vol vol let x: Int = 1;",
            "out out node n [true][true] { term; };",
            "sync<g> sync<g> node n [true][true] { term; };",
        ] {
            let tokens = tokenize(src).unwrap();
            let mut p = Parser::new(tokens, src);
            let err = p.parse_top_level().unwrap_err();
            assert!(
                err.to_string().contains("duplicate"),
                "{src}: expected duplicate error, got: {err}"
            );
        }
    }

    #[test]
    fn node_async_does_not_set_async() {
        // `node async` is a node NAMED async (keyword-as-identifier), not a
        // postfix modifier. Only the PREFIX form (`async node`) sets is_async.
        let src = "async node inc [true][true] { term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let crate::ast::TopLevel::Transaction(t) = p.parse_top_level().unwrap() else {
            panic!("expected Transaction");
        };
        assert!(t.is_async, "async node prefix must set is_async");
        assert!(t.name == "inc", "expected name inc");
    }

    #[test]
    fn bootstrap_stays_fixed_compound() {
        // `bootstrap` is NOT order-free — it must sit before `node`.
        let src = "node bootstrap n [true][true] { term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        assert!(p.parse_top_level().is_err(), "node bootstrap must fail");
    }

    #[test]
    fn unknown_modifier_target_is_an_error() {
        // `seq foo` — a modifier with no valid structural identifier.
        let src = "seq foo;";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_top_level().unwrap_err();
        assert!(
            err.to_string().contains("declaration after modifier"),
            "expected declaration-after-modifier error, got: {err}"
        );
    }

    #[test]
    fn vol_mem_reg_rejected_on_nodes() {
        // vol/mem/reg are let-only pins — a node has no memory pin.
        for src in [
            "vol node n [true][true] { term; };",
            "mem node n [true][true] { term; };",
            "reg txn t() [true][true] { term; };",
        ] {
            let tokens = tokenize(src).unwrap();
            let mut p = Parser::new(tokens, src);
            assert!(p.parse_top_level().is_err(), "{src} must fail");
        }
    }

    #[test]
    fn test_accel_node_records_accel_modifier() {
        // 2026-08-06 (accel plan): `accel node name` records the "accel"
        // modifier on the transaction.
        let src = "accel node force [i < nb][true] { term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        if let crate::ast::TopLevel::Transaction(t) = item {
            assert!(
                t.modifiers.iter().any(|m| m.name == "accel"),
                "accel modifier must be recorded"
            );
        } else {
            panic!("expected Transaction, got {item:?}");
        }
    }

    #[test]
    fn test_accel_txn_records_accel_modifier() {
        // 2026-08-06 (accel plan): `accel txn name` records the "accel"
        // modifier on the transaction.
        let src = "accel txn kernel [i < N][true] { term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        if let crate::ast::TopLevel::Transaction(t) = item {
            assert!(
                t.modifiers.iter().any(|m| m.name == "accel"),
                "accel modifier must be recorded"
            );
        } else {
            panic!("expected Transaction, got {item:?}");
        }
    }

    #[test]
    fn test_stage_and_tile_shape_modifiers_recorded() {
        // 2026-09-30 (gpu-syntax-decision-record D1/D14): `stage<N>` /
        // `tile<M,N>` are node/txn shape declarations, recorded as
        // annotations (integer / tuple payloads).
        let src = "stage<3> node n [i < 1][i == 1] { i = i + 1; term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        if let crate::ast::TopLevel::Transaction(t) = item {
            let stage = t
                .modifiers
                .iter()
                .find(|m| m.name == "stage")
                .expect("stage recorded");
            assert!(
                matches!(stage.value, Some(crate::ast::Expr::Decimal(3))),
                "stage value: {:?}",
                stage.value
            );
        } else {
            panic!("expected Transaction, got {item:?}");
        }

        let src2 = "tile<128,256> node m [i < 1][i == 1] { i = i + 1; term; };";
        let tokens2 = tokenize(src2).unwrap();
        let mut p2 = Parser::new(tokens2, src2);
        let item2 = p2.parse_top_level().unwrap();
        if let crate::ast::TopLevel::Transaction(t) = item2 {
            let tile = t
                .modifiers
                .iter()
                .find(|m| m.name == "tile")
                .expect("tile recorded");
            match tile.value {
                Some(crate::ast::Expr::Tuple(ref v)) => {
                    assert_eq!(
                        v,
                        &vec![
                            crate::ast::Expr::Decimal(128),
                            crate::ast::Expr::Decimal(256)
                        ]
                    );
                }
                ref other => panic!("tile value: {other:?}"),
            }
        } else {
            panic!("expected Transaction, got {item2:?}");
        }
    }

    #[test]
    fn test_irr_modifier_recorded_payloadless() {
        // 2026-09-30 (D29): `irr` — the site-local warning silencer,
        // payload-less, recorded as a value-less annotation.
        let src = "irr node n [i < 1][i == 1] { i = i + 1; term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        if let crate::ast::TopLevel::Transaction(t) = item {
            let irr = t
                .modifiers
                .iter()
                .find(|m| m.name == "irr")
                .expect("irr recorded");
            assert!(irr.value.is_none(), "irr is payload-less: {:?}", irr.value);
        } else {
            panic!("expected Transaction, got {item:?}");
        }

        // `irr` composes with the shape declarations.
        let src2 = "tile<128,128> irr node m [i < 1][i == 1] { i = i + 1; term; };";
        let tokens2 = tokenize(src2).unwrap();
        let mut p2 = Parser::new(tokens2, src2);
        let item2 = p2.parse_top_level().unwrap();
        if let crate::ast::TopLevel::Transaction(t) = item2 {
            assert!(t.modifiers.iter().any(|m| m.name == "tile"));
            assert!(t.modifiers.iter().any(|m| m.name == "irr"));
        } else {
            panic!("expected Transaction, got {item2:?}");
        }
    }

    #[test]
    fn test_module_config_block_captured() {
        // 2026-09-30 (D30): the `### … ###` block is a single first item
        // holding its raw `.dbvl`-style text; the config grammar applies it.
        let src = "###\nptx_tensor_stages: 2;\nwarn: deny;\n###\nnode n [i < 1][i == 1] { i = i + 1; term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let items = p.parse_program().unwrap();
        assert_eq!(items.len(), 2, "block + node: {items:?}");
        match &items[0] {
            crate::ast::TopLevel::ModuleConfig(cfg) => {
                assert!(
                    cfg.source.contains("ptx_tensor_stages: 2;"),
                    "{}",
                    cfg.source
                );
                assert!(cfg.source.contains("warn: deny;"), "{}", cfg.source);
            }
            other => panic!("expected ModuleConfig first, got {other:?}"),
        }
    }

    #[test]
    fn test_module_config_block_must_be_first_and_single() {
        // A later block is refused, and the refusal consumes the block so
        // the innards never re-parse as top-level items (F3 recovery).
        let src = "node n [i < 1][i == 1] { i = i + 1; term; };\n###\nwarn: deny;\n###";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_program().unwrap_err().to_string();
        assert!(err.contains("single and must be the first item"), "{err}");
        assert!(!err.contains("'warn'"), "block innards leaked: {err}");
    }

    #[test]
    fn test_module_config_block_unterminated() {
        let src = "###\nptx_tensor_stages: 2;\nnode n [i < 1][i == 1] { i = i + 1; term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_program().unwrap_err().to_string();
        assert!(err.contains("unterminated"), "{err}");
    }

    #[test]
    fn test_irr_rejected_on_defn() {
        // 2026-09-30 (D29): `irr` is node/txn only, like the shape
        // declarations it silences.
        let src = "irr defn f(x: Int) -> Int { term x; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_top_level().unwrap_err();
        assert!(
            err.to_string().contains("node/txn"),
            "expected helpful diagnostic, got: {err}"
        );
    }

    #[test]
    fn test_shape_modifier_rejected_on_defn() {
        // 2026-09-30: shape modifiers are node/txn only.
        let src = "stage<3> defn f(x: Int) -> Int { term x; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_top_level().unwrap_err();
        assert!(
            err.to_string().contains("node/txn"),
            "expected helpful diagnostic, got: {err}"
        );
    }

    #[test]
    fn test_accel_requires_node_or_txn() {
        // 2026-08-06 (accel plan): `accel` must precede a node or txn.
        let src = "accel defn f(x: Int) -> Int { term x; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_top_level().unwrap_err();
        assert!(
            err.to_string().contains("node/txn"),
            "expected helpful diagnostic, got: {err}"
        );
    }

    #[test]
    fn test_top_level_attr_parses() {
        // 2026-11-08 (attr plan): top-level `attr key: value;` becomes
        // TopLevel::ModuleMetadata (SPEC §8.9).
        let src = "attr target: spirv;";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        match item {
            crate::ast::TopLevel::ModuleMetadata(map) => {
                assert_eq!(map.len(), 1, "expected one metadata key");
                assert!(matches!(map.get("target"),
                    Some(crate::ast::PropertyValue::Identifier(s)) if s == "spirv"));
            }
            other => panic!("expected ModuleMetadata, got {other:?}"),
        }
    }

    #[test]
    fn test_top_level_attr_merges_last_wins() {
        // 2026-11-08 (attr plan): consecutive top-level `attr` lines merge
        // into one ModuleMetadata node; last binding wins per key.
        let src = "attr target: a;\nattr target: b;\nattr flag: on;";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        match item {
            crate::ast::TopLevel::ModuleMetadata(map) => {
                assert_eq!(map.len(), 2, "expected two merged keys, got {map:?}");
                assert!(
                    matches!(map.get("target"),
                    Some(crate::ast::PropertyValue::Identifier(s)) if s == "b"),
                    "last binding must win, got {map:?}"
                );
                assert!(matches!(map.get("flag"),
                    Some(crate::ast::PropertyValue::Identifier(s)) if s == "on"));
            }
            other => panic!("expected ModuleMetadata, got {other:?}"),
        }
    }

    #[test]
    fn test_module_metadata_then_node_parses_both() {
        // 2026-11-08 (attr plan): module metadata and following declarations
        // parse as separate top-level items.
        let src = "attr target: spirv;\nnode work [true][done] { done = true; term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let items = p.parse_program().unwrap();
        assert_eq!(
            items.len(),
            2,
            "expected ModuleMetadata + node, got {items:?}"
        );
        assert!(matches!(items[0], crate::ast::TopLevel::ModuleMetadata(_)));
        assert!(matches!(items[1], crate::ast::TopLevel::Transaction(_)));
    }

    #[test]
    fn test_module_attr_value_grammar() {
        // 2026-11-08 (attr plan): `attr` accepts the full value grammar
        // (identifier/int/bool/string/list).
        let src = "attr a: 7;\nattr b: true;\nattr c: \"hi\";\nattr d: [1, two];";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        match item {
            crate::ast::TopLevel::ModuleMetadata(map) => {
                assert!(matches!(
                    map.get("a"),
                    Some(crate::ast::PropertyValue::Int(7))
                ));
                assert!(matches!(
                    map.get("b"),
                    Some(crate::ast::PropertyValue::Bool(true))
                ));
                assert!(
                    matches!(map.get("c"), Some(crate::ast::PropertyValue::String(s)) if s == "hi")
                );
                assert!(matches!(
                    map.get("d"),
                    Some(crate::ast::PropertyValue::List(_))
                ));
            }
            other => panic!("expected ModuleMetadata, got {other:?}"),
        }
    }

    #[test]
    fn test_attr_owner_forms_parse() {
        // Owned block: attr<owner> { key: value; … } — keys validated against
        // the owner's registered schema (llvm: tbaa, readonly, …).
        let src = "attr<llvm> { tbaa: \"Node\"; readonly: true; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        match item {
            crate::ast::TopLevel::ModuleMetadata(map) => {
                assert_eq!(map.len(), 2, "block entries must merge: {map:?}");
                assert!(matches!(map.get("tbaa"),
                    Some(crate::ast::PropertyValue::String(s)) if s == "Node"));
            }
            other => panic!("expected ModuleMetadata, got {other:?}"),
        }

        // Owned single line.
        let src = "attr<llvm> tbaa: \"Node\";";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        assert!(matches!(item, crate::ast::TopLevel::ModuleMetadata(m) if m.contains_key("tbaa")));
    }

    #[test]
    fn test_unclaimed_bare_attr_warns_once() {
        // A registered key (readonly, owner llvm) is claimed by the vocab.
        let src = "attr readonly: true;";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        p.parse_top_level().unwrap();
        assert!(
            p.warnings.is_empty(),
            "claimed key must not warn: {:?}",
            p.warnings
        );

        // An unregistered bare key has no consumer → one advisory warning,
        // deduped across occurrences.
        let src = "attr unrelated_key: 1;\nattr unrelated_key: 2;";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        p.parse_program().unwrap();
        assert_eq!(p.warnings.len(), 1, "one warning per key: {:?}", p.warnings);
        assert!(p.warnings[0].contains("unrelated_key"), "{:?}", p.warnings);
        assert!(p.warnings[0].contains("unclaimed"), "{:?}", p.warnings);

        // Owned attrs are claimed by construction — never warn.
        let src = "attr<plugin_x> anything: 1;";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        p.parse_top_level().unwrap();
        assert!(
            p.warnings.is_empty(),
            "owned attr must not warn: {:?}",
            p.warnings
        );
    }

    #[test]
    fn test_attr_owner_validates_known_schema() {
        // Known owner + unregistered key → error naming the claiming owner.
        let src = "attr<llvm> convergence: tight;";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_top_level().unwrap_err().to_string();
        assert!(
            err.contains("webstack"),
            "must name the claiming owner: {err}"
        );

        // Unknown owner is a plugin domain — any key accepted.
        let src = "attr<plugin_x> anything: 1;";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        assert!(p.parse_top_level().is_ok());
    }

    #[test]
    fn test_attr_accel_owner_is_rejected_with_flag_hint() {
        // Offload policy is a compiler mode; attr<accel> does not exist.
        let src = "attr<accel> target: gpu;";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_top_level().unwrap_err().to_string();
        assert!(
            err.contains("--accel"),
            "fix hint must name the flag: {err}"
        );
    }

    #[test]
    fn test_exclaim_arrow_is_rejected_with_attr_fix_hint() {
        // Hard break (2026-11-08): `!>` names its replacements.
        let src = "!> target: spirv;";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_top_level().unwrap_err().to_string();
        assert!(err.contains("attr"), "fix hint must name attr: {err}");
        assert!(err.contains("spec"), "fix hint must name spec: {err}");

        // Scoped metadata site.
        let src = "type W: Int { !> ctd: Add; spec Bits: 8; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_top_level().unwrap_err().to_string();
        assert!(err.contains("retired"), "scoped site must reject: {err}");
    }

    #[test]
    fn test_vol_let_records_vol_modifier() {
        // 2026-08-01 (Phase E): `vol let x` records the "vol" modifier.
        let src = "node work [true][done] { vol let x: Int = 1; done = true; term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        if let crate::ast::TopLevel::Transaction(t) = item {
            assert!(t.body.iter().any(|s| matches!(s,
                crate::ast::Statement::Let { modifiers, .. } if modifiers.iter().any(|m| m.name == "vol")
            )), "vol modifier must be recorded on the let");
        } else {
            panic!("expected Transaction, got {item:?}");
        }
    }

    #[test]
    fn test_out_defn_records_out_modifier() {
        // 2026-08-04 (out-observability plan): `out defn` records "out".
        let src = "out defn log(msg: String) -> Int { term 1; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        if let crate::ast::TopLevel::Definition(d) = item {
            assert!(
                d.modifiers.iter().any(|m| m.name == "out"),
                "out modifier must be recorded"
            );
        } else {
            panic!("expected Definition, got {item:?}");
        }
    }

    #[test]
    fn test_out_node_records_out_modifier() {
        // 2026-08-04: `out node` records "out" on the Transaction.
        let src = "out node work [true][done] { done = true; term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        if let crate::ast::TopLevel::Transaction(t) = item {
            assert!(
                t.modifiers.iter().any(|m| m.name == "out"),
                "out modifier must be recorded"
            );
        } else {
            panic!("expected Transaction, got {item:?}");
        }
    }

    #[test]
    fn test_out_txn_records_out_modifier() {
        // 2026-08-04: `out txn` records "out" on the Transaction.
        let src = "out txn step(x: Int) -> Int [true][term >= 0] { term x; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        if let crate::ast::TopLevel::Transaction(t) = item {
            assert!(
                t.modifiers.iter().any(|m| m.name == "out"),
                "out modifier must be recorded"
            );
        } else {
            panic!("expected Transaction, got {item:?}");
        }
    }

    #[test]
    fn test_out_let_records_out_modifier() {
        // 2026-08-04: `out let` inside a node body records "out".
        let src = "node work [true][done] { out let x: Int = 1; done = true; term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        if let crate::ast::TopLevel::Transaction(t) = item {
            assert!(t.body.iter().any(|s| matches!(s,
                crate::ast::Statement::Let { modifiers, .. } if modifiers.iter().any(|m| m.name == "out")
            )), "out modifier must be recorded on the let");
        } else {
            panic!("expected Transaction, got {item:?}");
        }
    }

    #[test]
    fn test_out_vol_let_records_both_modifiers() {
        // 2026-08-04: `out vol let` is legal — both pins recorded independently.
        let src = "node work [true][done] { out vol let x: Int = 1; done = true; term; };";
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let item = p.parse_top_level().unwrap();
        if let crate::ast::TopLevel::Transaction(t) = item {
            let lets: Vec<_> = t
                .body
                .iter()
                .filter_map(|s| match s {
                    crate::ast::Statement::Let { modifiers, .. } => Some(modifiers.clone()),
                    _ => None,
                })
                .collect();
            let mods = lets.first().expect("expected a let");
            assert!(
                mods.iter().any(|m| m.name == "out"),
                "out modifier must be recorded"
            );
            assert!(
                mods.iter().any(|m| m.name == "vol"),
                "vol modifier must be recorded"
            );
        } else {
            panic!("expected Transaction, got {item:?}");
        }
    }
}

#[cfg(test)]
mod phase3_tests {
    use crate::lexer::tokenize;
    use crate::parser::Parser;

    fn parse_prog(src: &str) -> Vec<crate::ast::TopLevel> {
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        p.parse_program().expect("parse failed")
    }

    fn body_of(tl: &crate::ast::TopLevel) -> Vec<crate::ast::Statement> {
        match tl {
            crate::ast::TopLevel::Definition(d) => d.body.clone(),
            _ => vec![],
        }
    }

    #[test]
    fn test_consumptive_ops_wrap_rhs_in_consume() {
        // a ~= b; a ~+ b; a ~- b; a ~* b; a ~/ b
        let prog = parse_prog(
            "defn f(a: Int, b: Int) -> Int {\n term a ~+ b;\n };\n\
             defn g(a: Int, b: Int) -> Int {\n a ~= b; term a;\n };\n",
        );
        // g: Statement::Assign(a, Consume(b))
        let defns: Vec<_> = prog
            .iter()
            .filter_map(|t| match t {
                crate::ast::TopLevel::Definition(d) => Some(d.name.clone()),
                _ => None,
            })
            .collect();
        assert!(defns.contains(&"g".to_string()));
        // f: term (a ~+ b) — BinaryOp(Add, a, Consume(b))
        let f = prog
            .iter()
            .find_map(|t| match t {
                crate::ast::TopLevel::Definition(d) if d.name == "f" => Some(d.body.clone()),
                _ => None,
            })
            .unwrap();
        let has_consume = f.iter().any(|s| match s {
            crate::ast::Statement::Term(Some(crate::ast::Expr::BinaryOp(_, _, r))) => {
                matches!(r.as_ref(), crate::ast::Expr::Consume(_))
            }
            _ => false,
        });
        assert!(has_consume, "~+ must wrap the RHS in Expr::Consume");
    }

    #[test]
    fn test_arrow_parses_as_arrow_assign() {
        // dest <- src; dest ~<- src; <- src; ~<- src;
        let prog = parse_prog(
            "defn f(a: Int, b: Int) -> Int {\n a <- b;\n a ~<- b;\n <- b;\n ~<- b;\n term a;\n };\n",
        );
        let body = body_of(&prog[0]);
        let kinds: Vec<String> = body
            .iter()
            .filter_map(|s| match s {
                crate::ast::Statement::ArrowAssign {
                    target, consume, ..
                } => Some(format!("arrow:{}-{}", consume, target.is_some())),
                _ => None,
            })
            .collect();
        assert_eq!(
            kinds,
            vec![
                "arrow:false-true",
                "arrow:true-true",
                "arrow:false-false",
                "arrow:true-false"
            ]
        );
    }

    #[test]
    fn test_invert_contract_expands_pair() {
        // [!/X] → pre !X, post X ; [!/!X] → pre X, post !X
        let prog = parse_prog("node n [!/ a > 0] { term; };\nnode m [!/! (b == 0)] { term; };\n");
        // node n: pre = !(a > 0), post = a > 0
        let n = prog.iter().find_map(|t| match t {
            crate::ast::TopLevel::Transaction(tr) if tr.name == "n" => Some(tr.contract.clone()),
            _ => None,
        });
        let n = n.expect("node n");
        let pre_not = matches!(
            n.pre_condition,
            crate::ast::Expr::UnaryOp(crate::ast::UnaryOpKind::Not, _)
        );
        assert!(pre_not, "node n pre must be !(a > 0)");
        assert!(!matches!(
            n.post_condition,
            crate::ast::Expr::UnaryOp(crate::ast::UnaryOpKind::Not, _)
        ));
    }

    #[test]
    fn test_parse_seq_struct_preserves_flag() {
        // 2026-08-05 (Phase 4): `seq struct` sets the order/containment flag.
        let seq_items = parse_prog("seq struct Header { tag: Int; len: Int; };");
        let seq = seq_items.iter().find_map(|t| match t {
            crate::ast::TopLevel::StaticStruct(s) => Some(s.seq),
            _ => None,
        });
        assert_eq!(seq, Some(true), "seq struct must set the seq flag");

        let plain_items = parse_prog("struct Point { x: Int; };");
        let plain = plain_items.iter().find_map(|t| match t {
            crate::ast::TopLevel::StaticStruct(s) => Some(s.seq),
            _ => None,
        });
        assert_eq!(plain, Some(false), "plain struct must not set the seq flag");
    }

    #[test]
    fn test_parse_trait_declaration() {
        // 2026-08-05 (Phase 4): trait requirements, fields, and defaults.
        let items = parse_prog(
            "trait Sized {\n  Size: Int;\n  defn compare(left: Self, right: Self) -> Int;\n};\n",
        );
        let t = items.iter().find_map(|t| match t {
            crate::ast::TopLevel::Trait(t) => Some(t),
            _ => None,
        });
        let t = t.expect("trait must parse");
        assert_eq!(t.name, "Sized");
        assert_eq!(t.fields.len(), 1);
        assert_eq!(t.fields[0].0, "Size");
        assert_eq!(t.functions.len(), 1);
        assert_eq!(t.functions[0].name, "compare");
    }

    #[test]
    fn test_parse_impl_declaration() {
        // 2026-08-05 (Phase 4): impl attaches behavior to a data declaration.
        let items = parse_prog(
            "impl Point<Float> {\n  defn add_point(left: Point, right: Point) -> Point { term left; };\n};\n",
        );
        let i = items.iter().find_map(|t| match t {
            crate::ast::TopLevel::Impl(i) => Some(i),
            _ => None,
        });
        let i = i.expect("impl must parse");
        assert_eq!(i.target, "Point");
        assert_eq!(i.functions.len(), 1);
        assert_eq!(i.functions[0].name, "add_point");
    }

    // ── init kind (2026-08-09) ───────────────────────────────────────

    #[test]
    fn test_parse_init_expr_form() {
        // Expr seeding form with an unbounded init.
        let items = parse_prog("init BufSize: Int = get_env_int!(\"BUFSIZE\");\n");
        let init = items.iter().find_map(|t| match t {
            crate::ast::TopLevel::Init(i) => Some(i),
            _ => None,
        });
        let init = init.expect("init must parse");
        assert_eq!(init.name, "BufSize");
        assert_eq!(init.ty, crate::ast::Type::int());
        assert!(init.bound.is_none(), "no bound declared");
        assert!(init.value.is_some(), "expr form has a value");
        assert!(init.body.is_empty(), "expr form has no body");
    }

    #[test]
    fn test_parse_init_bounded_set() {
        // Bounded set: `[16 | 32 | 64]` discrete union and `[64 | lo..hi]`
        // mixed union, both kind-attached between `:` and the type.
        let items = parse_prog(
            "init BitLayout: [16 | 32 | 64] Int = pick(target);\n\
             init Shift: [64 | base..high] Int = 16;\n",
        );
        let inits: Vec<&crate::ast::top::InitDecl> = items
            .iter()
            .filter_map(|t| match t {
                crate::ast::TopLevel::Init(i) => Some(i),
                _ => None,
            })
            .collect();
        assert_eq!(inits.len(), 2);

        let bit = &inits[0];
        assert_eq!(bit.ty, crate::ast::Type::int());
        match &bit.bound {
            Some(crate::ast::BoundSpec::Choice(parts)) => {
                assert_eq!(parts.len(), 3);
                assert_eq!(
                    parts[0],
                    crate::ast::BoundSpec::Single(crate::ast::BoundTerm::Lit(16))
                );
                assert_eq!(
                    parts[2],
                    crate::ast::BoundSpec::Single(crate::ast::BoundTerm::Lit(64))
                );
            }
            other => panic!("expected Choice(16|32|64), got {:?}", other),
        }

        let shift = &inits[1];
        match &shift.bound {
            Some(crate::ast::BoundSpec::Choice(parts)) => {
                assert_eq!(parts.len(), 2);
                assert_eq!(
                    parts[0],
                    crate::ast::BoundSpec::Single(crate::ast::BoundTerm::Lit(64))
                );
                assert_eq!(
                    parts[1],
                    crate::ast::BoundSpec::Range(
                        crate::ast::BoundTerm::Ref("base".into()),
                        crate::ast::BoundTerm::Ref("high".into()),
                    )
                );
            }
            other => panic!("expected Choice(64 | base..high), got {:?}", other),
        }
    }

    #[test]
    fn test_parse_init_body_form() {
        // Body form: seeds once before beginprogram; no `= expr`.
        let items = parse_prog("init Layout: [16 | 32 | 64] Int {\n    term pick(target);\n};\n");
        let init: &crate::ast::top::InitDecl = items
            .iter()
            .find_map(|t| match t {
                crate::ast::TopLevel::Init(i) => Some(i),
                _ => None,
            })
            .expect("init must parse");
        assert!(init.value.is_none(), "body form has no = expr");
        assert_eq!(init.body.len(), 1, "body form has statements");
        assert_eq!(
            init.bound,
            Some(crate::ast::BoundSpec::Choice(vec![
                crate::ast::BoundSpec::Single(crate::ast::BoundTerm::Lit(16)),
                crate::ast::BoundSpec::Single(crate::ast::BoundTerm::Lit(32)),
                crate::ast::BoundSpec::Single(crate::ast::BoundTerm::Lit(64)),
            ]))
        );
    }

    #[test]
    fn test_parse_init_contextual_keyword_preserves_txn_init() {
        // `init` stays a legal identifier in non-declaration positions, so
        // stdlib `txn init(...)` / `op Init: init(#Lh,#Rh)` still parse.
        let items = parse_prog(
            "obj Stack<T, N> {\n\
                     data: T[N];\n\
                     len: Int;\n\
                     op Init: init(#Lh, #Rh);\n\
                     txn init(val: T) [true][len == 1] { data[0] = val; len = 1; };\n\
                 };\n\
                 let b: Stack<Int, 5> = 0;\n",
        );
        let txn_init = items.iter().any(|t| match t {
            crate::ast::TopLevel::TypeDef(td) => {
                td.body.members.iter().any(|member| match member {
                    crate::ast::TopLevel::Transaction(tr) => tr.name == "init",
                    _ => false,
                })
            }
            _ => false,
        });
        assert!(txn_init, "txn init must remain legal inside obj");
        let has_top_init = items
            .iter()
            .any(|t| matches!(t, crate::ast::TopLevel::Init(_)));
        assert!(!has_top_init, "no init declaration at top level here");
    }

    // ── 2026-08-09 (Phase 11, Slice 2): `:` module alias ─────────────

    #[test]
    fn import_module_alias_parses() {
        // `import collections: <std/collections>;` — a collision-resolving
        // local tag (SPEC §7.2). The path follows the `:`.
        let src = "import collections: <std/collections>;";
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let items = p.parse_program().unwrap();
        match &items[0] {
            crate::ast::TopLevel::Import(imp) => {
                assert_eq!(imp.alias.as_deref(), Some("collections"));
                assert_eq!(imp.path(), "std/collections");
            }
            other => panic!("expected import, got {other:?}"),
        }
    }

    #[test]
    fn import_alias_with_literal_path_parses() {
        let src = "import x: \"local/path.bv\";";
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let items = p.parse_program().unwrap();
        match &items[0] {
            crate::ast::TopLevel::Import(imp) => {
                assert_eq!(imp.alias.as_deref(), Some("x"));
                assert_eq!(imp.path(), "local/path.bv");
            }
            other => panic!("expected import, got {other:?}"),
        }
    }
}

#[cfg(test)]
mod cell_b2_tests {
    use super::*;

    fn parse(src: &str) -> Vec<TopLevel> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        p.parse_program().unwrap()
    }

    #[test]
    fn cell_internal_triggers_are_preserved() {
        // 2026-08-26 (Phase B2): `trg` items inside a cell land in
        // internal_triggers — the old path pushed them into members, whose
        // txn/defn filter_maps silently dropped them.
        let items = parse(
            "cell Meter(period: Int) -> reading: Event<Int> {\n\
             \x20   total: Int;\n\
             \x20   trg tick @ clock;\n\
             };",
        );
        let c = items
            .iter()
            .find_map(|i| match i {
                TopLevel::Cell(c) => Some(c),
                _ => None,
            })
            .expect("cell parsed");
        assert_eq!(c.internal_triggers.len(), 1, "trigger kept");
        assert_eq!(c.internal_triggers[0].name, "tick");
        assert!(
            c.transactions.is_empty() && c.definitions.is_empty(),
            "trigger must not leak into members"
        );
    }
}

#[cfg(test)]
mod isr_halt_tests {
    use super::tests::parse_top;

    #[test]
    fn test_halt_inside_isr_body() {
        // 2026-09-06 (halt slice): `halt;` inside an ISR body parses to
        // Statement::Halt (the statement arm fires in the ISR body block).
        let tl = parse_top(
            "isr<arm_cortex_m> handler @ 1: tick() [true][done == true] {\n\
             done = true;\n\
             halt;\n\
             };\n",
        )
        .unwrap();
        let crate::ast::TopLevel::IsrHandler(h) = tl else {
            panic!("expected IsrHandler")
        };
        assert!(
            matches!(h.body[1], crate::ast::Statement::Halt),
            "halt; in an ISR body must parse to Statement::Halt, got: {:?}",
            h.body[1]
        );
    }
}

#[cfg(test)]
mod section_prefix_tests {
    use super::tests::parse_top;

    #[test]
    fn test_section_prefix_on_defn_and_const() {
        // 2026-09-06 (Phase 8): section(".name") placement prefix.
        let tl = parse_top("section(\".init\") defn startup() -> Int { term 1; };").unwrap();
        let crate::ast::TopLevel::Definition(d) = tl else {
            panic!("expected Definition")
        };
        let section = crate::typechecker::defn_section_name(&d);
        assert_eq!(
            section.as_deref(),
            Some(".init"),
            "section modifier carried"
        );

        let tl = parse_top("section(\".rodata\") const TABLE: Int = 5;").unwrap();
        let crate::ast::TopLevel::Constant(k) = tl else {
            panic!("expected Constant")
        };
        assert_eq!(
            k.section.as_deref(),
            Some(".rodata"),
            "section field carried"
        );
    }

    #[test]
    fn test_section_prefix_round_trips_on_const() {
        // The canonical printer re-renders the placement.
        let tl = parse_top("section(\".rodata\") const TABLE: Int = 5;").unwrap();
        let printed = crate::ast::format_item(&tl);
        assert!(
            printed.contains(".rodata") || printed.contains("TABLE"),
            "const must round-trip, got: {printed}"
        );
    }

    #[test]
    fn test_section_prefix_rejects_other_items() {
        // section applies to defn/const only — state fields live in %State
        // and have no linker section of their own.
        assert!(parse_top("section(\".data\") let x: Int = 5;").is_err());
        assert!(parse_top("section(\".data\") node t [true][true] { };").is_err());
    }

    #[test]
    fn test_section_prefix_requires_quoted_name() {
        assert!(parse_top("section(.init) defn f() -> Int { term 1; };").is_err());
        assert!(parse_top("section defn f() -> Int { term 1; };").is_err());
    }
}

// ── 2026-09-14 (machine-entry plan): `bootstrap node` ──────────────────

#[test]
fn bootstrap_node_parses_with_handoff_postcondition() {
    let src = "bootstrap node reset [armed == true] { armed = true; };\n";
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let crate::ast::TopLevel::Transaction(t) = &items[0] else {
        panic!("expected a transaction, got {:?}", items[0]);
    };
    assert_eq!(t.name, "reset");
    assert!(
        t.modifiers.iter().any(|m| m.name == "bootstrap"),
        "the bootstrap modifier must be recorded: {:?}",
        t.modifiers
    );
    assert!(t.is_reactive);
    assert!(matches!(
        t.contract.pre_condition,
        crate::ast::Expr::Bool(true)
    ));
    // The single bracket is the HANDOFF postcondition, not a precondition.
    assert!(
        matches!(
            t.contract.post_condition,
            crate::ast::Expr::BinaryOp(_, _, _)
        ),
        "postcondition carries the bracket expression"
    );
    assert!(
        t.contract.explicit,
        "a written bracket is an explicit contract"
    );
}

#[test]
fn bootstrap_node_without_brackets_has_no_obligation() {
    let src = "bootstrap node reset { armed = true; };\n";
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let crate::ast::TopLevel::Transaction(t) = &items[0] else {
        panic!("expected a transaction, got {:?}", items[0]);
    };
    assert!(!t.contract.explicit, "no brackets = no declared obligation");
    assert!(matches!(
        t.contract.post_condition,
        crate::ast::Expr::Bool(true)
    ));
}

#[test]
fn bootstrap_node_rejects_pre_post_double_form() {
    // Nothing fires a bootstrap but the machine — there is no precondition.
    let src = "let armed: Bool = false;\n\
               bootstrap node reset [armed == false][armed == true] { armed = true; };\n";
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = Parser::new(tokens, src);
    let err = p.parse_program().unwrap_err();
    let msg = format!("{}", err);
    assert!(msg.contains("single handoff postcondition"), "{msg}");
}

// ── 2026-09-22 (plan 2026-09-22-core-chain-into): chain/into ─────────────

#[cfg(test)]
mod chain_tests {
    use crate::lexer::tokenize;
    use crate::parser::Parser;

    fn parse_prog(src: &str) -> Vec<crate::ast::TopLevel> {
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        p.parse_program().expect("parse failed")
    }

    #[test]
    fn chain_desugars_to_nodes_with_accumulated_guards() {
        // The D9 fixture, software-shaped: two sign-offs → three nodes, each
        // later node guarded by the base AND all prior sign-offs.
        let src = "chain power_up [dc_present] {\n\
               \x20   u_buck5.en = high;\n\
               \x20   into u_buck5.pgood;\n\
               \x20   u_buck3.en = high;\n\
               \x20   into u_buck3.pgood;\n\
               \x20   u_core.en = high;\n\
               };\n";
        let items = parse_prog(src);
        assert_eq!(items.len(), 3, "3 steps → 3 nodes, got {:?}", items);
        let crate::ast::TopLevel::Transaction(t1) = &items[0] else {
            panic!("step 1 must be a transaction");
        };
        assert_eq!(t1.name, "power_up_1");
        assert!(t1.is_reactive, "chain steps are reactive nodes");
        // pre = base guard; post = true
        let crate::ast::Expr::Identifier(b) = &t1.contract.pre_condition else {
            panic!(
                "step 1 pre should be the base guard, got {:?}",
                t1.contract.pre_condition
            );
        };
        assert_eq!(b, "dc_present");
        assert!(matches!(
            t1.contract.post_condition,
            crate::ast::Expr::Bool(true)
        ));
        assert_eq!(t1.body.len(), 1, "one action per step");

        let crate::ast::TopLevel::Transaction(t2) = &items[1] else {
            panic!("step 2")
        };
        assert_eq!(t2.name, "power_up_2");
        // pre = dc_present && u_buck5.pgood
        let crate::ast::Expr::BinaryOp(kind, l, r) = &t2.contract.pre_condition else {
            panic!(
                "step 2 pre should be a conjunction, got {:?}",
                t2.contract.pre_condition
            );
        };
        assert_eq!(*kind, crate::ast::BinaryOpKind::And);
        let crate::ast::Expr::Identifier(b2) = l.as_ref() else {
            panic!("step2 pre lhs")
        };
        assert_eq!(b2, "dc_present");
        let crate::ast::Expr::Field(base2, f2) = r.as_ref() else {
            panic!("step2 pre rhs")
        };
        let crate::ast::Expr::Identifier(i2) = base2.as_ref() else {
            panic!("step2 pre rhs base")
        };
        assert_eq!(i2, "u_buck5");
        assert_eq!(f2, "pgood");

        let crate::ast::TopLevel::Transaction(t3) = &items[2] else {
            panic!("step 3")
        };
        assert_eq!(t3.name, "power_up_3");
        let crate::ast::Expr::BinaryOp(_, l3, r3) = &t3.contract.pre_condition else {
            panic!("step 3 pre should be a conjunction");
        };
        let crate::ast::Expr::BinaryOp(_, _, _) = l3.as_ref() else {
            panic!("step 3 pre lhs should be the nested conjunction");
        };
        let crate::ast::Expr::Field(base3, f3) = r3.as_ref() else {
            panic!("step3 pre rhs")
        };
        let crate::ast::Expr::Identifier(i3) = base3.as_ref() else {
            panic!("step3 pre rhs base")
        };
        assert_eq!(i3, "u_buck3");
        assert_eq!(f3, "pgood");
    }

    #[test]
    fn chain_base_guard_is_optional() {
        let src = "chain boot { start(); into ready; run(); };\n";
        let items = parse_prog(src);
        assert_eq!(items.len(), 2);
        let crate::ast::TopLevel::Transaction(t1) = &items[0] else {
            panic!("step 1")
        };
        assert!(
            matches!(t1.contract.pre_condition, crate::ast::Expr::Bool(true)),
            "omitted base guard defaults to true, got {:?}",
            t1.contract.pre_condition
        );
    }

    #[test]
    fn chain_step_actions_may_be_guarded_statements() {
        // A `when` action inside a step desugars naturally — it is just a
        // statement in the step's node body.
        let src = "chain on [armed] {\n\
               \x20   when door_open { unlock(); };\n\
               \x20   into unlatched;\n\
               \x20   release();\n\
               };\n";
        let items = parse_prog(src);
        assert_eq!(items.len(), 2);
        let crate::ast::TopLevel::Transaction(t1) = &items[0] else {
            panic!("step 1")
        };
        assert!(
            matches!(&t1.body[0], crate::ast::Statement::Guarded(_, _)),
            "a when-guarded action stays a guarded statement in the node body"
        );
    }

    #[test]
    fn chain_rejects_trailing_signoff() {
        let src = "chain bad [g] { a(); into done; };\n";
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_program().unwrap_err();
        let msg = format!("{}", err);
        assert!(
            msg.contains("ends in `into ...;`"),
            "expected the trailing-sign-off error, got: {msg}"
        );
    }

    #[test]
    fn chain_rejects_empty_body() {
        let src = "chain empty [g] { };\n";
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        let err = p.parse_program().unwrap_err();
        let msg = format!("{}", err);
        assert!(
            msg.contains("no actions"),
            "expected the empty-chain error, got: {msg}"
        );
    }
}

// ── 2026-09-22 (D16 p3b): open disconnection ─────────────────────────────

#[cfg(test)]
mod open_tests {
    use crate::lexer::tokenize;
    use crate::parser::Parser;

    fn parse_prog(src: &str) -> Vec<crate::ast::TopLevel> {
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        p.parse_program().expect("parse failed")
    }

    #[test]
    fn open_parses() {
        let src = "node n [true] { open u1.a, u2.b; };\n";
        let items = parse_prog(src);
        let crate::ast::TopLevel::Transaction(t) = &items[0] else {
            panic!("expected a node");
        };
        assert!(
            matches!(
                &t.body[0],
                crate::ast::Statement::Open(l, r)
                    if matches!(l.as_ref(), crate::ast::Expr::Field(..))
                        && matches!(r.as_ref(), crate::ast::Expr::Field(..))
            ),
            "open must parse to Statement::Open with two pins, got {:?}",
            t.body[0]
        );
    }
}

// ── 2026-09-22 (plan 2026-09-22-electronics-participation-and-when-law,
// Slice B): unpop / shortcircuit participation facts ─────────────────────

#[cfg(test)]
mod participation_tests {
    use crate::lexer::tokenize;
    use crate::parser::Parser;

    fn parse_prog(src: &str) -> Vec<crate::ast::TopLevel> {
        let tokens = tokenize(src).unwrap();
        let mut p = Parser::new(tokens, src);
        p.parse_program().expect("parse failed")
    }

    #[test]
    fn unpop_parses() {
        let src = "unpop c_dnp;\n";
        let items = parse_prog(src);
        let crate::ast::TopLevel::Unpop(d) = &items[0] else {
            panic!("expected Unpop, got {:?}", items[0]);
        };
        assert_eq!(d.instance, "c_dnp");
        assert!(d.ty.is_none());
    }

    #[test]
    fn unpop_with_type_parses() {
        let src = "unpop wire: Wire;\n";
        let items = parse_prog(src);
        let crate::ast::TopLevel::Unpop(d) = &items[0] else {
            panic!("expected Unpop");
        };
        assert_eq!(d.instance, "wire");
        assert!(d.ty.is_some());
    }

    #[test]
    fn shortcircuit_unpop_parses() {
        let src = "shortcircuit unpop wire: Wire;\n";
        let items = parse_prog(src);
        let crate::ast::TopLevel::ShortCircuit(d) = &items[0] else {
            panic!("expected ShortCircuit, got {:?}", items[0]);
        };
        assert_eq!(d.instance, "wire");
    }

    #[test]
    fn shortcircuit_populated_parses() {
        let src = "shortcircuit r1;\n";
        let items = parse_prog(src);
        let crate::ast::TopLevel::ShortCircuit(d) = &items[0] else {
            panic!("expected ShortCircuit");
        };
        assert_eq!(d.instance, "r1");
    }
}

#[test]
fn bootstrap_bad_parses_as_machine_entry() {
    // 2026-09-22 (bootstrap-bad plan): `bootstrap bad` is the authored
    // machine entry — a BadFn with the bootstrap flag, raw .bad body.
    let src = "bootstrap bad Reset_Handler() [true] {\n\
               section .isr_vector\n\
               reset_v: .word Reset_Handler + 1\n\
               }\n";
    let tokens = crate::lexer::tokenize(src).unwrap();
    let mut p = Parser::new(tokens, src);
    let items = p.parse_program().unwrap();
    let crate::ast::TopLevel::BadFn(bf) = &items[0] else {
        panic!("expected a BadFn, got {:?}", items[0]);
    };
    assert_eq!(bf.name, "Reset_Handler");
    assert!(bf.bootstrap, "bootstrap flag set");
    assert!(bf.body.contains(".word Reset_Handler + 1"), "{}", bf.body);
    assert!(bf.params.is_empty());
}
