// ── .bad (Briev Assembly Dialect) parser ──────────────────────────────
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
// 2026-09-21 (bad-dialect plan): standalone line-oriented parser for .bad
// programs. NOT woven into the .bv lexer/parser pipeline — .bad is a
// separate dialect with a line-shaped grammar, so this module scans lines
// directly and classifies them by token shape (plan §Grammar). No
// indentation sensitivity. Outside braced blocks, a label or defn owns every
// instruction line that follows it until the next top-level line.
//
// Disambiguation is pure token shape:
//   `ident: ...`            → label (code) or data line (if `.dir` follows)
//   `defn ident params`     → defn head
//   `section/global/.x ...` → top-level directive
//   `alias x = r0`          → register alias
//   `targ` / `targ {`       → inline target block
//   `target => ...`         → target block or branch-defn row
//   `[preds]`               → inline contract for the NEXT instruction
//   anything else           → instruction owned by the nearest label/defn
//
// To undo: remove this file and src/ast/bad.rs, revert the ast/mod.rs
// `pub mod bad;` line, and drop the backend (src/backend/bad/).

pub(crate) mod script;

use crate::ast::bad::*;
use crate::errors::Span;

/// Parse failure with a house-style what/why/fix message.
#[derive(Debug, Clone)]
pub struct BadParseError {
    pub message: String,
    pub line: usize,
    pub span: Span,
}

impl std::fmt::Display for BadParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (line {})", self.message, self.line)
    }
}

/// Parse a whole .bad source file.
pub fn parse_bad(source: &str) -> Result<BadProgram, BadParseError> {
    Parser::new(source).parse()
}

struct Parser<'s> {
    /// (byte offset, trimmed content, 1-based line number)
    lines: Vec<(usize, &'s str, usize)>,
    pos: usize,
    items: Vec<BadTopLevel>,
    /// Inline contract waiting for the next instruction line.
    pending_contract: Option<BadContract>,
    /// Exactly one `bootstrap` entry per image.
    saw_bootstrap: bool,
}

/// Identification of the line being pushed — bundles the diagnostic
/// triple so the push helpers stay at ≤4 params.
struct LineCtx<'a> {
    content: &'a str,
    line: usize,
    span: Span,
}

/// Who currently owns instruction lines.
enum Owner {
    Label(usize),
    Defn {
        idx: usize,
        branch_rows: bool,
        seq_body: bool,
    },
}

impl<'s> Parser<'s> {
    fn new(source: &'s str) -> Self {
        let mut lines = Vec::new();
        let mut offset = 0;
        for (i, raw) in source.lines().enumerate() {
            let content = strip_comment(raw).trim();
            if !content.is_empty() {
                lines.push((offset, content, i + 1));
            }
            offset += raw.len() + 1;
        }
        Parser {
            lines,
            pos: 0,
            items: Vec::new(),
            pending_contract: None,
            saw_bootstrap: false,
        }
    }

    fn parse(mut self) -> Result<BadProgram, BadParseError> {
        let mut owner: Option<Owner> = None;
        while self.pos < self.lines.len() {
            let (off, content, line) = self.lines[self.pos];
            let span = Span::new(off, off + content.len(), line, 0);

            // Local label `.name:` — nests into the owning label's body
            // (directives never carry a colon, so the colon keeps the
            // token-shape disambiguation honest).
            if self.try_local(&mut owner, content, line, span)? {
                continue;
            }

            // `raw <target>` ... `end` — verbatim assembly for one target.
            // Captured BEFORE the top-level dispatch (the head line `raw
            // x86_64` is not a directive or label shape). A block closes
            // the current owner like any top-level item.
            if let Some(block) = self.try_raw_block(content, line, span.clone())? {
                owner = None;
                self.items.push(BadTopLevel::RawBlock(block));
                continue;
            }

            // `targ [target =>] ... end targ` — anonymous branch site
            // (2026-10-01, plan 2026-10-01-bad-site-blocks.md). A body
            // item: the owner STAYS open (unlike raw blocks). The head
            // may carry the first row header (`targ ptx => ...`) — the
            // `raw <target>` head convention. Unconditional call: the
            // fn early-returns for non-site lines.
            if self
                .try_site(content, line, span.clone(), &owner)?
                .is_some()
            {
                continue;
            }

            // `bootstrap Name { … }` — authored machine entry. Top-level
            // only; expands to `global Name` + `Name:` + body.
            if let Some(item) = self.try_declarations(content, line, span.clone())? {
                self.items.push(item);
                owner = None;
                continue;
            }

            if let Some(item) = self.try_fn(content, line, span.clone())? {
                self.items.push(item);
                owner = None;
                continue;
            }

            if let Some((dir, label)) = self.try_bootstrap(content, line, span.clone())? {
                self.items.push(BadTopLevel::Directive(dir));
                let idx = self.items.len();
                self.items.push(BadTopLevel::Label(label));
                owner = Some(Owner::Label(idx));
                continue;
            }

            // `data { … }` — data block with section inference. A
            // top-level block closes the current owner.
            if let Some(items) = self.try_data_block(content, line, span.clone())? {
                self.items.extend(items);
                owner = None;
                continue;
            }

            // Top-level shapes always close the current owner.
            if let Some(item) = self.try_top_level(content, line, span)? {
                match &item {
                    BadTopLevel::Label(_) => {
                        owner = Some(Owner::Label(self.items.len()));
                    }
                    BadTopLevel::Defn(_) => {
                        owner = Some(Owner::Defn {
                            idx: self.items.len(),
                            branch_rows: false,
                            seq_body: false,
                        });
                    }
                    _ => owner = None,
                }
                self.items.push(item);
                self.pos += 1;
                continue;
            }

            // Symbolic body items: let / assignment / when / loop / while /
            // break / continue. These belong to the nearest label/defn.
            if self.try_symbolic_item(&mut owner, content, line, span.clone())? {
                continue;
            }

            // `target => ...` / `default => ...`
            if let Some(branch) = self.try_branch_row(content, line, span)? {
                let owner = owner.as_mut().ok_or_else(|| BadParseError {
                    message: format!(
                        "`{content}` is a target row but nothing is open - target rows \
                         belong in branch defns or `targ ... end targ` blocks"
                    ),
                    line,
                    span,
                })?;
                let lctx = LineCtx {
                    content,
                    line,
                    span,
                };
                self.push_branch_row(owner, branch, &lctx)?;
                self.pos += 1;
                continue;
            }

            // Inline contract line `[preds]`.
            if content.starts_with('[') {
                let contract = self.parse_contract_line(content, line, span)?;
                self.pending_contract = Some(contract);
                self.pos += 1;
                continue;
            }

            // Instruction line — must have an owner.
            let instrs = self.parse_instr_line(content, line, span)?;
            let owner = owner.as_mut().ok_or_else(|| BadParseError {
                message: format!(
                    "instruction `{content}` has no owner - every instruction \
                     belongs to a label or defn declared above it"
                ),
                line,
                span,
            })?;
            let lctx = LineCtx {
                content,
                line,
                span,
            };
            self.push_instruction(owner, instrs, &lctx)?;
            self.pos += 1;
        }
        let end = self.lines.last().map(|(o, c, _)| o + c.len()).unwrap_or(0);
        Ok(BadProgram {
            items: self.items,
            span: Span::new(0, end, 0, 0),
        })
    }

    fn try_declarations(
        &mut self,
        content: &str,
        line: usize,
        span: Span,
    ) -> Result<Option<BadTopLevel>, BadParseError> {
        if !(content == "declarations {" || content == "declarations{") {
            return Ok(None);
        }
        self.pos += 1;
        let mut decls = BadDeclarations {
            pins: Vec::new(),
            extern_fns: Vec::new(),
            extern_data: Vec::new(),
            stack: None,
            span: span.clone(),
        };
        while self.pos < self.lines.len() {
            let (_, c, lno) = self.lines[self.pos];
            if c == "}" {
                self.pos += 1;
                return Ok(Some(BadTopLevel::Declarations(decls)));
            }
            let c = c.trim().trim_end_matches(';').trim();
            if !c.is_empty() {
                apply_decl_item(&mut decls, c, lno, span.clone())?;
            }
            self.pos += 1;
        }
        Err(BadParseError {
            message: "unterminated `declarations` block - add a `}` on its own line".to_string(),
            line,
            span,
        })
    }

    fn try_fn(
        &mut self,
        content: &str,
        line: usize,
        span: Span,
    ) -> Result<Option<BadTopLevel>, BadParseError> {
        let (rest, callable) = if let Some(r) = content.strip_prefix("call defn ") {
            (r, true)
        } else if let Some(r) = content.strip_prefix("defn ") {
            (r, false)
        } else if content.starts_with("fn ") {
            return Err(BadParseError {
                message: "`.bad` has no `fn` - write `defn name(params) { … }` for an INLINE                           definition, or `call defn name(params) -> Ret { … }` for a callable                           function"
                    .to_string(),
                line,
                span,
            });
        } else {
            return Ok(None);
        };
        let rest = rest.trim();
        let Some(open) = rest.find('(') else {
            if callable {
                return Err(BadParseError {
                    message: "`call defn` needs `call defn name(params) -> Ret { … }`".to_string(),
                    line,
                    span,
                });
            }
            // Raw-line `defn name params` — the existing inline raw form.
            return Ok(None);
        };
        let name = rest[..open].trim();
        if !is_ident(name) || name.starts_with('.') {
            return Err(BadParseError {
                message: format!("`{name}` is not a valid fn name"),
                line,
                span,
            });
        }
        let Some(close_rel) = rest[open + 1..].find(')') else {
            return Err(BadParseError {
                message: "`fn` parameter list is missing `)`".to_string(),
                line,
                span,
            });
        };
        let close = open + 1 + close_rel;
        let params = parse_fn_params(&rest[open + 1..close], line, span.clone())?;
        let after = rest[close + 1..].trim();
        let (ret, tail) = if let Some(after) = after.strip_prefix("->") {
            let Some(brace) = after.find('{') else {
                return Err(BadParseError {
                    message: "`fn` return type needs `{` at the end of the head line".to_string(),
                    line,
                    span,
                });
            };
            let r = after[..brace].trim();
            if r.is_empty() {
                return Err(BadParseError {
                    message: "`fn` needs a return type after `->`".to_string(),
                    line,
                    span,
                });
            }
            (Some(r.to_string()), after[brace..].trim())
        } else {
            (None, after)
        };
        if tail != "{" {
            return Err(BadParseError {
                message: "`fn` head must end with `{` and put `}` on its own line".to_string(),
                line,
                span,
            });
        }
        if !callable && ret.is_some() {
            return Err(BadParseError {
                message: "an INLINE `defn` cannot return a value - mark it `call defn … -> Ret`                           if callers need a result, or return through an output parameter"
                    .to_string(),
                line,
                span,
            });
        }
        let body = self.consume_block(line, span.clone())?;
        let f = BadFn {
            name: name.to_string(),
            params,
            ret,
            body,
            span,
        };
        Ok(Some(if callable {
            BadTopLevel::Fn(f)
        } else {
            BadTopLevel::SymDefn(f)
        }))
    }

    fn try_bootstrap(
        &mut self,
        content: &str,
        line: usize,
        span: Span,
    ) -> Result<Option<(BadDirective, BadLabel)>, BadParseError> {
        let Some(rest) = content.strip_prefix("bootstrap ") else {
            return Ok(None);
        };
        if self.saw_bootstrap {
            return Err(BadParseError {
                message: "a .bad image has at most ONE `bootstrap` entry - merge the steps \
                          or pick one entry per image"
                    .to_string(),
                line,
                span,
            });
        }
        let rest = rest.trim();
        let Some(head) = rest.strip_suffix('{') else {
            return Err(BadParseError {
                message: "`bootstrap <Name> {` needs `{` at the end of the head line and \
                          `}` on its own line"
                    .to_string(),
                line,
                span,
            });
        };
        let name = head.trim();
        if !is_ident(name) || name.starts_with('.') {
            return Err(BadParseError {
                message: format!("`{name}` is not a valid bootstrap symbol"),
                line,
                span,
            });
        }
        self.saw_bootstrap = true;
        let body = self.consume_block(line, span.clone())?;
        let dir = BadDirective {
            name: "global".to_string(),
            args: name.to_string(),
            span: span.clone(),
        };
        let label = BadLabel {
            name: name.to_string(),
            local: false,
            contracts: Vec::new(),
            body,
            reserved_regs: Vec::new(),
            symbolic: false,
            span,
        };
        Ok(Some((dir, label)))
    }

    fn try_data_block(
        &mut self,
        content: &str,
        line: usize,
        span: Span,
    ) -> Result<Option<Vec<BadTopLevel>>, BadParseError> {
        if !(content == "data {" || content == "data{") {
            return Ok(None);
        }
        self.pos += 1;
        let mut out = Vec::new();
        let mut current_section: Option<(String, bool)> = None;
        while self.pos < self.lines.len() {
            let (off, content, lno) = self.lines[self.pos];
            let sp = Span::new(off, off + content.len(), lno, 0);
            if content == "}" {
                self.pos += 1;
                if out.is_empty() {
                    return Err(BadParseError {
                        message: "empty `data { }` block - remove it or add data".to_string(),
                        line,
                        span,
                    });
                }
                return Ok(Some(out));
            }
            let Some(item) = self.try_top_level(content, lno, sp.clone())? else {
                return Err(BadParseError {
                    message: format!(
                        "`{content}` cannot appear in a `data` block - use `section`, \
                         `global`, a directive, or `label: .directive`"
                    ),
                    line: lno,
                    span: sp,
                });
            };
            match item {
                BadTopLevel::Directive(d) => {
                    if d.name == "section" {
                        current_section = Some((d.args.clone(), true));
                    }
                    out.push(BadTopLevel::Directive(d));
                }
                BadTopLevel::Data(d) => {
                    let inferred = infer_data_section(&d.directive.name);
                    let emit = match &current_section {
                        None => true,
                        Some((cur, explicit)) => !*explicit && cur != inferred,
                    };
                    if emit {
                        current_section = Some((inferred.to_string(), false));
                        out.push(BadTopLevel::Directive(BadDirective {
                            name: "section".to_string(),
                            args: inferred.to_string(),
                            span: d.span.clone(),
                        }));
                    }
                    out.push(BadTopLevel::Data(d));
                }
                _ => {
                    return Err(BadParseError {
                        message: "a `data` block holds directives and data labels only".to_string(),
                        line: lno,
                        span: sp,
                    });
                }
            }
            self.pos += 1;
        }
        Err(BadParseError {
            message: "unterminated `data` block - add a `}` on its own line".to_string(),
            line,
            span,
        })
    }

    /// `.name:` local label. Returns true when the line was consumed.
    fn try_local(
        &mut self,
        owner: &mut Option<Owner>,
        content: &str,
        line: usize,
        span: Span,
    ) -> Result<bool, BadParseError> {
        // `.name:` (legacy explicit local) or `local name:` (no dot).
        let source = if let Some(rest) = content.strip_prefix("local ") {
            if !is_local_label_shape(rest) {
                return Ok(false);
            }
            rest
        } else if content.starts_with('.') && is_local_label_shape(content) {
            content
        } else {
            return Ok(false);
        };
        match owner.as_ref() {
            Some(Owner::Label(i)) => {
                let i = *i;
                self.append_local(i, source, span);
            }
            Some(Owner::Defn {
                idx, branch_rows, ..
            }) => {
                let (idx, branch_rows) = (*idx, *branch_rows);
                self.append_defn_local(idx, branch_rows, source, span)?;
            }
            _ => {
                return Err(BadParseError {
                    message: format!(
                        "local label `{source}` is outside any label - \
                         `local name:` must follow a global label or sit inside \
                         a defn body (use `global name` for a top-level label)"
                    ),
                    line,
                    span,
                });
            }
        }
        self.pos += 1;
        Ok(true)
    }

    /// Try one symbolic body item. Returns true when the line was
    /// consumed (the item parser advances `self.pos` itself, including
    /// whole braced blocks).
    fn try_symbolic_item(
        &mut self,
        owner: &mut Option<Owner>,
        content: &str,
        line: usize,
        span: Span,
    ) -> Result<bool, BadParseError> {
        if let Some(item) = self.parse_symbolic_item(content, line, span.clone())? {
            self.push_body_item(owner, item, line, span)?;
            return Ok(true);
        }
        Ok(false)
    }

    fn parse_symbolic_item(
        &mut self,
        content: &str,
        line: usize,
        span: Span,
    ) -> Result<Option<BadBodyItem>, BadParseError> {
        let c = content.trim();
        if c == "else" || c.starts_with("else ") || c.starts_with("else{") {
            return Err(BadParseError {
                message: "`.bad` has no `else` - write a second `when` with the \
                          complementary condition, or use a `local` label"
                    .to_string(),
                line,
                span,
            });
        }
        if c == "break" || c == "break;" {
            self.pos += 1;
            return Ok(Some(BadBodyItem::Break(span)));
        }
        if let Some(value) = parse_return_stmt(c) {
            self.pos += 1;
            return Ok(Some(BadBodyItem::Return { value, span }));
        }
        if let Some(text) = parse_call_stmt(c) {
            self.pos += 1;
            return Ok(Some(BadBodyItem::CallStmt { text, span }));
        }
        if c == "continue" || c == "continue;" {
            self.pos += 1;
            return Ok(Some(BadBodyItem::Continue(span)));
        }
        if c == "raw {" || c.starts_with("raw ") {
            let clobbers = parse_raw_region_head(c, line, span.clone())?;
            let text = self.consume_raw_block(line, span.clone())?;
            return Ok(Some(BadBodyItem::RawRegion {
                text,
                clobbers,
                span,
            }));
        }
        if let Some(rest) = c.strip_prefix("let ") {
            let item = parse_let_text(rest, span.clone(), line)?;
            self.pos += 1;
            return Ok(Some(BadBodyItem::Let(item)));
        }
        if let Some(rest) = c.strip_prefix("when ") {
            return Ok(Some(self.parse_when(rest, line, span)?));
        }
        if c == "loop {" || c == "loop{" {
            let body = self.consume_block(line, span.clone())?;
            return Ok(Some(BadBodyItem::Loop(BadLoop { body, span })));
        }
        if let Some(rest) = c.strip_prefix("while ") {
            let (cond, rest_after) = split_cond_head(rest, line, span.clone())?;
            if !rest_after.trim().starts_with('{') || !rest_after.trim()[1..].trim().is_empty() {
                return Err(BadParseError {
                    message: "`while` takes `while <cond> {` with the block on its own \
                              lines - put `{` at the end of the head line"
                        .to_string(),
                    line,
                    span,
                });
            }
            let body = self.consume_block(line, span.clone())?;
            return Ok(Some(BadBodyItem::While(BadWhile { cond, body, span })));
        }
        if let Some(a) = parse_assignment_text(c, span.clone(), line)? {
            self.pos += 1;
            return Ok(Some(BadBodyItem::Assign(a)));
        }
        Ok(None)
    }

    fn parse_when(
        &mut self,
        rest: &str,
        line: usize,
        span: Span,
    ) -> Result<BadBodyItem, BadParseError> {
        let (cond, after) = split_cond_head(rest, line, span.clone())?;
        let after = after.trim();
        if after.starts_with(':') {
            let stmt = after[1..].trim();
            if stmt.is_empty() {
                return Err(BadParseError {
                    message: "`when <cond>:` needs a statement after the colon".to_string(),
                    line,
                    span,
                });
            }
            let then = self.parse_inline_items(stmt, line, span.clone())?;
            self.pos += 1;
            return Ok(BadBodyItem::When(BadWhen { cond, then, span }));
        }
        if after.starts_with('{') && after[1..].trim().is_empty() {
            let then = self.consume_block(line, span.clone())?;
            return Ok(BadBodyItem::When(BadWhen { cond, then, span }));
        }
        Err(BadParseError {
            message: "`when` takes `when <cond>: <stmt>` or `when <cond> {` with the \
                      block on its own lines"
                .to_string(),
            line,
            span,
        })
    }

    /// Parse the body lines of a braced block. The head line (ending in
    /// `{`) is at `self.pos`; on return `self.pos` is past the closing
    /// `}`. Blocks are line-delimited in .bad: `{` ends the head line and
    /// `}` sits alone.
    fn consume_block(
        &mut self,
        line: usize,
        span: Span,
    ) -> Result<Vec<BadBodyItem>, BadParseError> {
        let (_, head, _) = self.lines[self.pos];
        if !head.trim_end().ends_with('{') {
            return Err(BadParseError {
                message: "a symbolic block must end its head line with `{` and put \
                          `}` on its own line"
                    .to_string(),
                line,
                span,
            });
        }
        self.pos += 1;
        let mut items = Vec::new();
        while self.pos < self.lines.len() {
            let (off, content, lno) = self.lines[self.pos];
            let sp = Span::new(off, off + content.len(), lno, 0);
            if content.starts_with("} else") || content == "else" || content.starts_with("else ") {
                return Err(BadParseError {
                    message: "`.bad` has no `else` - write a second `when` with the \
                              complementary condition, or use a `local` label"
                        .to_string(),
                    line: lno,
                    span: sp,
                });
            }
            if content == "}" {
                self.pos += 1;
                return Ok(items);
            }
            if content.starts_with("local ") || content.starts_with('.') {
                return Err(BadParseError {
                    message: "symbolic blocks use structured control; manual local labels \
                              belong in a raw label body"
                        .to_string(),
                    line: lno,
                    span: sp,
                });
            }
            if content.starts_with('[') {
                return Err(BadParseError {
                    message: "inline register contracts attach to raw instructions; \
                              symbolic blocks have no register contracts yet"
                        .to_string(),
                    line: lno,
                    span: sp,
                });
            }
            if let Some(item) = self.parse_symbolic_item(content, lno, sp.clone())? {
                items.push(item);
                continue;
            }
            let instrs = self.parse_instr_line(content, lno, sp)?;
            for i in instrs {
                items.push(BadBodyItem::Instr(i));
            }
            self.pos += 1;
        }
        let (off, c, lno) = self.lines.last().copied().unwrap_or((0, "", line));
        Err(BadParseError {
            message: "unterminated symbolic block - add a `}` on its own line".to_string(),
            line: lno.max(line),
            span: Span::new(off, off + c.len(), lno, 0),
        })
    }

    /// Capture a `raw [clobbers ...] { … }` region verbatim. Braces are
    /// line-delimited: the head ends in `{`, the close is a lone `}`.
    fn consume_raw_block(&mut self, line: usize, span: Span) -> Result<String, BadParseError> {
        let (_, head, _) = self.lines[self.pos];
        if !head.trim_end().ends_with('{') {
            return Err(BadParseError {
                message: "inline `raw` must end its head line with `{` and put `}` on its own line"
                    .to_string(),
                line,
                span,
            });
        }
        self.pos += 1;
        let mut lines: Vec<String> = Vec::new();
        while self.pos < self.lines.len() {
            let (_, content, lno) = self.lines[self.pos];
            if content == "}" {
                self.pos += 1;
                return Ok(lines.join("\n"));
            }
            if content.is_empty() {
                self.pos += 1;
                continue;
            }
            if content.starts_with("local ") || content.starts_with("defn ") {
                return Err(BadParseError {
                    message: "inline `raw` takes physical instructions only - keep labels/defns                               out of the region"
                        .to_string(),
                    line: lno,
                    span: Span::new(0, 0, lno, 0),
                });
            }
            lines.push(content.to_string());
            self.pos += 1;
        }
        Err(BadParseError {
            message: "unterminated inline `raw` region - add a `}` on its own line".to_string(),
            line,
            span,
        })
    }

    fn parse_inline_items(
        &mut self,
        text: &str,
        line: usize,
        span: Span,
    ) -> Result<Vec<BadBodyItem>, BadParseError> {
        let t = text.trim().trim_end_matches(';').trim();
        if t == "break" {
            return Ok(vec![BadBodyItem::Break(span)]);
        }
        if t == "continue" {
            return Ok(vec![BadBodyItem::Continue(span)]);
        }
        if let Some(value) = parse_return_stmt(t) {
            return Ok(vec![BadBodyItem::Return { value, span }]);
        }
        if let Some(text) = parse_call_stmt(t) {
            return Ok(vec![BadBodyItem::CallStmt { text, span }]);
        }
        if let Some(rest) = t.strip_prefix("let ") {
            return Ok(vec![BadBodyItem::Let(parse_let_text(rest, span, line)?)]);
        }
        if let Some(a) = parse_assignment_text(t, span.clone(), line)? {
            return Ok(vec![BadBodyItem::Assign(a)]);
        }
        let instrs = self.parse_instr_line(t, line, span)?;
        Ok(instrs.into_iter().map(BadBodyItem::Instr).collect())
    }

    fn push_body_item(
        &mut self,
        owner: &mut Option<Owner>,
        item: BadBodyItem,
        line: usize,
        span: Span,
    ) -> Result<(), BadParseError> {
        if self.pending_contract.is_some() {
            return Err(BadParseError {
                message: "an inline contract attaches to an instruction; symbolic \
                          statements cannot carry register contracts"
                    .to_string(),
                line,
                span,
            });
        }
        match owner.as_mut() {
            Some(Owner::Label(i)) => {
                if let Some(BadTopLevel::Label(l)) = self.items.get_mut(*i) {
                    l.body.push(item);
                }
            }
            Some(Owner::Defn {
                idx, branch_rows, ..
            }) => {
                if *branch_rows {
                    return Err(BadParseError {
                        message: "defn mixes branch rows with a symbolic body - branch \
                                  defns contain only `target =>` rows"
                            .to_string(),
                        line,
                        span,
                    });
                }
                if let Some(BadTopLevel::Defn(d)) = self.items.get_mut(*idx) {
                    if matches!(d.shape, BadDefnShape::Branch(_)) {
                        d.shape = BadDefnShape::Sequence(Vec::new());
                    }
                    if let BadDefnShape::Sequence(body) = &mut d.shape {
                        body.push(item);
                    }
                }
            }
            _ => {
                return Err(BadParseError {
                    message: "symbolic statement is outside any label or defn - put it \
                              inside a global label, a `defn`, or a `bootstrap` body"
                        .to_string(),
                    line,
                    span,
                });
            }
        }
        Ok(())
    }

    fn append_local(&mut self, idx: usize, content: &str, span: Span) {
        let name = split_label(content)
            .map(|(n, _)| n.trim_start_matches('.').to_string())
            .unwrap_or_default();
        if let Some(BadTopLevel::Label(l)) = self.items.get_mut(idx) {
            l.body.push(BadBodyItem::Local(BadLocal { name, span }));
        }
    }

    /// `.name:` inside a defn body — hygienically renamed per expansion
    /// at lowering. Illegal in branch shapes (rows are one line each).
    fn defn_name_hint(&self) -> String {
        match self.items.last() {
            Some(BadTopLevel::Defn(d)) => d.name.clone(),
            _ => "?".to_string(),
        }
    }

    fn append_defn_local(
        &mut self,
        idx: usize,
        branch_rows: bool,
        content: &str,
        span: Span,
    ) -> Result<(), BadParseError> {
        let name = split_label(content)
            .map(|(n, _)| n.trim_start_matches('.').to_string())
            .unwrap_or_default();
        if let Some(BadTopLevel::Defn(d)) = self.items.get_mut(idx) {
            match &mut d.shape {
                BadDefnShape::Sequence(items) => {
                    items.push(BadBodyItem::Local(BadLocal { name, span }));
                    return Ok(());
                }
                BadDefnShape::Branch(rows) => {
                    // A provisional Branch shape with no rows yet is an
                    // unwritten sequence (the local came first) — convert
                    // it; real branch rows make locals an error.
                    if rows.is_empty() && !branch_rows {
                        d.shape = BadDefnShape::Sequence(vec![BadBodyItem::Local(BadLocal {
                            name,
                            span,
                        })]);
                        return Ok(());
                    }
                    return Err(BadParseError {
                        message: format!(
                            "local label `{content}` inside a branch defn - branch defns \
                             contain only `default => ...` / `target => ...` rows"
                        ),
                        line: span.line,
                        span,
                    });
                }
            }
        }
        Ok(())
    }

    /// Route a `target => ...` row to its owner. 2026-10-01
    /// (plan `2026-10-01-bad-site-blocks.md`): the inline-exception
    /// attachment was retired — target rows now belong ONLY in branch
    /// defns; everywhere else the parser points at `targ`.
    fn push_branch_row(
        &mut self,
        owner: &mut Owner,
        branch: BadBranch,
        lc: &LineCtx,
    ) -> Result<(), BadParseError> {
        let (content, line, span) = (lc.content, lc.line, lc.span);
        match owner {
            Owner::Defn {
                branch_rows,
                seq_body,
                ..
            } => {
                if *seq_body {
                    let why = if branch.is_default {
                        "the sequence body of a defn already lowers universally"
                    } else {
                        "attached exceptions were retired - write a `targ ... end targ` block"
                    };
                    return Err(BadParseError {
                        message: format!("`{content}` in a defn sequence body - {why}"),
                        line,
                        span,
                    });
                }
                // A site already pushed turned the defn into a Sequence —
                // a branch row after it would silently drop.
                if let Some(BadTopLevel::Defn(d)) = self.items.last_mut() {
                    match &mut d.shape {
                        BadDefnShape::Branch(rows) => {
                            *branch_rows = true;
                            rows.push(branch);
                        }
                        BadDefnShape::Sequence(_) => {
                            return Err(BadParseError {
                                message: format!(
                                    "`{content}` mixes a branch row into the sequence body \
                                     of `{}` - a defn is either a sequence (with sites) or \
                                     a branch table",
                                    d.name
                                ),
                                line,
                                span,
                            });
                        }
                    }
                }
            }
            Owner::Label(_) => {
                return Err(BadParseError {
                    message: format!(
                        "`{content}` - attached exceptions were retired; a target row now \
                         belongs in a branch defn or a `targ ... end targ` block"
                    ),
                    line,
                    span,
                });
            }
        }
        Ok(())
    }

    /// Pair each opener with its own terminator before parsing any raw operands.
    fn target_header(
        content: &str,
        span: Span,
        line: usize,
    ) -> Result<Option<(&'static str, Option<&str>)>, BadParseError> {
        let (head, head_rest) = match content.split_once(char::is_whitespace) {
            Some((h, r)) => (h, Some(r)),
            None => (content, None),
        };
        let (close, row) = match head {
            "targ" if head_rest.map(str::trim) == Some("{") => ("}", None),
            "targ{" if head_rest.is_none() => ("}", None),
            "targ" => ("end targ", head_rest),
            "site" => {
                return Err(BadParseError {
                    message: "replace `site … end site` with `targ … end targ` or `targ { … }`"
                        .into(),
                    line,
                    span,
                });
            }
            _ if matches!(content, "end targ" | "end site" | "}") => {
                return Err(BadParseError {
                    message: format!(
                        "unexpected `{content}` on line {line} - remove the extra closing delimiter"
                    ),
                    line,
                    span,
                });
            }
            _ => return Ok(None),
        };
        Ok(Some((close, row)))
    }

    /// Target blocks (`targ` and the original `site` form from
    /// `2026-10-01-bad-site-blocks.md`). Rows dispatch by target
    /// header in any order; leading bare instruction lines are the
    /// default row; `default =>` is the explicit spelling. Duplicate
    /// rows and nesting are loud. Consumes its own lines.
    fn try_site(
        &mut self,
        content: &str,
        line: usize,
        span: Span,
        owner: &Option<Owner>,
    ) -> Result<Option<()>, BadParseError> {
        let Some((close, row)) = Self::target_header(content, span, line)? else {
            return Ok(None);
        };
        // Owner check BEFORE consuming: a site is a body item.
        let owner_ok = match owner {
            Some(Owner::Label(_)) => true,
            Some(Owner::Defn { branch_rows, .. }) => !*branch_rows,
            None => false,
        };
        if !owner_ok {
            return Err(BadParseError {
                message: "target block needs an owner - place it in a label body or \
                          a defn sequence body"
                    .to_string(),
                line,
                span,
            });
        }
        // `targ <target> => instr; instr` — the head may open the first
        // row (the `raw <target>` head convention). Parsed BEFORE
        // consuming the head line — `parse_row_body` reads the current
        // line's offset.
        let mut open = self.parse_site_head_row(content, row, line, &span)?;
        self.pos += 1; // consume the `targ` head (after its row parsed)
        let mut rows: Vec<BadBranch> = Vec::new();
        loop {
            let Some((off, row_content, lno)) = self.lines.get(self.pos).cloned() else {
                return Err(BadParseError {
                    message: format!(
                        "`{content}` (line {line}) is not terminated - add `{close}` on its own line"
                    ),
                    line,
                    span,
                });
            };
            let trimmed = row_content.trim();
            if trimmed == close {
                self.pos += 1;
                break;
            }
            if matches!(trimmed, "end" | "end site" | "end targ" | "}") {
                return Err(BadParseError {
                    message: format!(
                        "unexpected `{trimmed}` on line {lno} - close the block from line {line} with `{close}`"
                    ),
                    line: lno,
                    span: Span::new(off, off + row_content.len(), lno, 0),
                });
            }
            let sline = SiteLine {
                raw_content: row_content,
                trimmed,
                lno,
                off,
            };
            if self.site_row_line(sline, &mut open, &mut rows)?.is_some() {
                continue;
            }
            let sp = Span::new(off, off + row_content.len(), lno, 0);
            let instrs = self.parse_instr_line(row_content, lno, sp)?;
            open.as_mut()
                .expect("default row seeded before instruction fill")
                .body
                .extend(instrs);
            self.pos += 1;
        }
        if let Some(prev) = open.take() {
            rows.push(prev);
        }
        if rows.is_empty() {
            return Err(BadParseError {
                message: format!(
                    "`{content}` (line {line}) has no rows - write a `default =>` \
                                  row, a `target =>` row, or leading default lines"
                ),
                line,
                span,
            });
        }
        site_check_dups(&rows, line, span)?;
        let site = BadSite { rows, span };
        self.push_site(site, owner);
        Ok(Some(()))
    }

    /// The `targ <target> => instr; instr` head row (the `raw <target>`
    /// head convention). Bare default lines belong on their own lines —
    /// a head rest without `=>` is an error.
    fn parse_site_head_row(
        &mut self,
        content: &str,
        head_rest: Option<&str>,
        line: usize,
        span: &Span,
    ) -> Result<Option<BadBranch>, BadParseError> {
        let Some(rest) = head_rest else {
            return Ok(None);
        };
        let Some((target, instrs)) = rest.split_once("=>") else {
            return Err(BadParseError {
                message: format!(
                    "`{content}` - the targ head takes no arguments; write `targ`, or \
                     `targ <target> =>` to open the first row"
                ),
                line,
                span: span.clone(),
            });
        };
        let target = target.trim();
        let is_default = target == "default";
        if !is_default {
            validate_ident(target, line, span.clone())?;
        }
        let body = self.parse_row_body(instrs, line, span.clone())?;
        Ok(Some(BadBranch {
            target: target.to_string(),
            is_default,
            body,
            span: span.clone(),
        }))
    }

    /// One line inside a site body: a row header (the open row flushes
    /// first) or the fall-through bare instruction line (fills the open
    /// row — seeding the implicit default when none is open).
    /// `Ok(None)` = fall through; `Ok(Some(()))` = line consumed.
    fn site_row_line(
        &mut self,
        line: SiteLine<'_>,
        open: &mut Option<BadBranch>,
        rows: &mut Vec<BadBranch>,
    ) -> Result<Option<()>, BadParseError> {
        if let Some(err) = site_line_error(line.trimmed, line.lno, line.off) {
            return Err(err);
        }
        let Some((target, rest)) = line.trimmed.split_once("=>") else {
            if open.is_none() {
                let sp = Span::new(line.off, line.off + line.raw_content.len(), line.lno, 0);
                *open = Some(BadBranch {
                    target: "default".to_string(),
                    is_default: true,
                    body: Vec::new(),
                    span: sp,
                });
            }
            return Ok(None);
        };
        if let Some(prev) = open.take() {
            rows.push(prev);
        }
        let sp = Span::new(line.off, line.off + line.raw_content.len(), line.lno, 0);
        let target = target.trim();
        let is_default = target == "default";
        if !is_default {
            validate_ident(target, line.lno, sp.clone())?;
        }
        let body = self.parse_row_body(rest, line.lno, sp.clone())?;
        *open = Some(BadBranch {
            target: target.to_string(),
            is_default,
            body,
            span: sp,
        });
        self.pos += 1;
        Ok(Some(()))
    }

    /// Push a parsed site into its owner's body (label body, or a defn
    /// sequence body — converting the provisional Branch shape).
    fn push_site(&mut self, site: BadSite, owner: &Option<Owner>) {
        match owner {
            Some(Owner::Label(i)) => {
                if let Some(BadTopLevel::Label(l)) = self.items.get_mut(*i) {
                    l.body.push(BadBodyItem::Site(site));
                }
            }
            Some(Owner::Defn { .. }) => {
                if let Some(BadTopLevel::Defn(d)) = self.items.last_mut() {
                    match &mut d.shape {
                        BadDefnShape::Branch(rows) if rows.is_empty() => {
                            d.shape = BadDefnShape::Sequence(vec![BadBodyItem::Site(site)]);
                        }
                        BadDefnShape::Sequence(items) => {
                            items.push(BadBodyItem::Site(site));
                        }
                        _ => {}
                    }
                }
            }
            None => {}
        }
    }

    /// Route an instruction line to its owner (label body or defn
    /// sequence body).
    fn push_instruction(
        &mut self,
        owner: &mut Owner,
        instrs: Vec<BadInstr>,
        lc: &LineCtx,
    ) -> Result<(), BadParseError> {
        match owner {
            Owner::Label(i) => {
                if let Some(BadTopLevel::Label(l)) = self.items.get_mut(*i) {
                    push_with_contract(instrs, &mut self.pending_contract, |i| {
                        l.body.push(BadBodyItem::Instr(i))
                    });
                }
            }
            Owner::Defn {
                seq_body,
                branch_rows,
                ..
            } => {
                if *branch_rows {
                    return Err(BadParseError {
                        message: format!(
                            "defn mixes branch rows with sequence body lines - \
                             a branch defn contains only `default => ...` / \
                             `target => ...` rows ('{}')",
                            lc.content
                        ),
                        line: lc.line,
                        span: lc.span,
                    });
                }
                *seq_body = true;
                let mut defn = match self.items.last_mut() {
                    Some(BadTopLevel::Defn(d)) => d.clone(),
                    _ => return Ok(()),
                };
                // First sequence line converts the provisional Branch
                // shape (see parse_defn) to Sequence.
                if matches!(defn.shape, BadDefnShape::Branch(_)) {
                    defn.shape = BadDefnShape::Sequence(Vec::new());
                }
                if let BadDefnShape::Sequence(body) = &mut defn.shape {
                    push_with_contract(instrs, &mut self.pending_contract, |i| {
                        body.push(BadBodyItem::Instr(i))
                    });
                }
                if let Some(BadTopLevel::Defn(d)) = self.items.last_mut() {
                    d.shape = defn.shape;
                }
            }
        }
        Ok(())
    }

    /// Try the top-level shapes; `Ok(None)` = not top-level.
    fn try_top_level(
        &mut self,
        content: &str,
        line: usize,
        span: Span,
    ) -> Result<Option<BadTopLevel>, BadParseError> {
        // `defn name params`
        if let Some(rest) = content.strip_prefix("defn ") {
            return Ok(Some(self.parse_defn(rest, line, span)?));
        }
        // `alias x = r0`
        if let Some(rest) = content.strip_prefix("alias ") {
            return Ok(Some(self.parse_alias(rest, line, span)?));
        }
        // `section X` / `global X` / `export name` / `import "path"`
        if let Some(rest) = content
            .strip_prefix("section ")
            .or_else(|| content.strip_prefix("global "))
            .or_else(|| content.strip_prefix("export "))
            .or_else(|| content.strip_prefix("import "))
        {
            let name = content.split_whitespace().next().unwrap_or("").to_string();
            return Ok(Some(BadTopLevel::Directive(BadDirective {
                name,
                args: rest.trim().to_string(),
                span,
            })));
        }
        // `.directive args`
        if content.starts_with('.') {
            let (name, args) = split_ws(content);
            return Ok(Some(BadTopLevel::Directive(BadDirective {
                name: name.to_string(),
                args: args.to_string(),
                span,
            })));
        }
        // `name: ...` — data line or code label.
        if let Some((name, rest)) = split_label(content) {
            return self.parse_name_colon(name.trim(), rest.trim(), line, span);
        }
        Ok(None)
    }

    /// The `name: ...` tail: data line (`.dir` follows) or code label
    /// with optional trailing contracts (`_start: [post: ...]`).
    fn parse_name_colon(
        &mut self,
        name: &str,
        rest: &str,
        line: usize,
        span: Span,
    ) -> Result<Option<BadTopLevel>, BadParseError> {
        validate_ident(name, line, span)?;
        if rest.starts_with('.') || rest.starts_with("section ") || rest.starts_with("global ") {
            return Ok(Some(self.parse_data_label(name, rest, span)?));
        }
        let contracts = self.parse_contract_list(rest, line, span)?;
        Ok(Some(BadTopLevel::Label(BadLabel {
            reserved_regs: Vec::new(),
            symbolic: false,
            name: name.to_string(),
            local: false,
            contracts,
            body: Vec::new(),
            span,
        })))
    }

    fn parse_alias(
        &mut self,
        rest: &str,
        line: usize,
        span: Span,
    ) -> Result<BadTopLevel, BadParseError> {
        let (name, reg) = rest.split_once('=').ok_or_else(|| BadParseError {
            message: format!("alias needs `alias name = register` form ('alias {rest}')"),
            line,
            span,
        })?;
        let (name, reg) = (name.trim().to_string(), reg.trim().to_string());
        validate_ident(&name, line, span)?;
        Ok(BadTopLevel::Alias(BadAlias {
            name,
            register: reg,
            span,
        }))
    }

    fn parse_data_label(
        &mut self,
        name: &str,
        rest: &str,
        span: Span,
    ) -> Result<BadTopLevel, BadParseError> {
        // Data: `msg: .asciz "hi"` — label + directive pair.
        let (dname, dargs) = split_ws(rest);
        Ok(BadTopLevel::Data(BadDataLabel {
            name: name.to_string(),
            directive: BadDirective {
                name: dname.to_string(),
                args: dargs.to_string(),
                span,
            },
            span,
        }))
    }

    fn parse_defn(
        &mut self,
        rest: &str,
        _line: usize,
        span: Span,
    ) -> Result<BadTopLevel, BadParseError> {
        let mut parts = rest.splitn(2, char::is_whitespace);
        let name = parts.next().unwrap_or("").trim().to_string();
        let params = parts
            .next()
            .map(|p| {
                p.split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        Ok(BadTopLevel::Defn(BadDefn {
            name,
            params,
            // Shape resolves as lines arrive: branch rows → Branch, else Sequence.
            shape: BadDefnShape::Branch(Vec::new()),
            span,
        }))
    }

    /// `raw x86_64` ... `end` — verbatim assembly for one target. Returns
    /// `None` when the line is not a raw-block head. The block is captured
    /// as-is (no mnemonic classification); `.end` terminates it, and an
    /// unterminated block before EOF is a loud error.
    fn try_raw_block(
        &mut self,
        content: &str,
        line: usize,
        span: Span,
    ) -> Result<Option<BadRawBlock>, BadParseError> {
        // Inline `raw { … }` / `raw clobbers … { … }` is a symbolic-body
        // region, not the top-level `raw <target> … end raw` form.
        let t = content.trim_end();
        if t == "raw {" || t.starts_with("raw clobbers ") {
            return Ok(None);
        }
        // A bare `raw` with no target is a clear error, not an instruction.
        if content.trim() == "raw" {
            return Err(BadParseError {
                message: "`raw` needs a target - write `raw x86_64` ... `end raw`".to_string(),
                line,
                span,
            });
        }
        let Some((head, rest)) = content.split_once(char::is_whitespace) else {
            return Ok(None);
        };
        if head != "raw" {
            return Ok(None);
        }
        // `raw <target> [name]` — the optional name makes the block
        // callable (a label emitted on the matching family).
        let mut parts = rest.split_whitespace();
        let target = parts.next().unwrap_or("");
        validate_ident(target, line, span.clone())?;
        let name = parts
            .next()
            .map(|n| {
                validate_ident(n, line, span.clone())?;
                Ok(n.to_string())
            })
            .transpose()?;
        let mut lines = Vec::new();
        self.pos += 1; // consume the `raw` head line
        loop {
            let Some((_, content, _)) = self.lines.get(self.pos).cloned() else {
                return Err(BadParseError {
                    message: format!(
                        "raw block `raw {target}` (line {line}) is not terminated - add an \
                         `end raw` line before the end of the file"
                    ),
                    line,
                    span,
                });
            };
            let trimmed = content.trim();
            if trimmed == "end raw" {
                self.pos += 1;
                break;
            }
            if trimmed == "end" {
                return Err(BadParseError {
                    message: format!(
                        "`end` (line {}) inside `raw {target}` (line {line}) - the close is \
                         `end raw`",
                        self.lines[self.pos].2
                    ),
                    line,
                    span,
                });
            }
            lines.push(trimmed.to_string());
            self.pos += 1;
        }
        Ok(Some(BadRawBlock {
            target: target.to_string(),
            name,
            lines,
            span,
        }))
    }

    /// `x86_64 => instr; instr` / `default => ...`
    fn try_branch_row(
        &mut self,
        content: &str,
        line: usize,
        span: Span,
    ) -> Result<Option<BadBranch>, BadParseError> {
        let Some((target, rest)) = content.split_once("=>") else {
            return Ok(None);
        };
        let target = target.trim();
        let is_default = target == "default";
        if !is_default {
            validate_ident(target, line, span)?;
        }
        let body = self.parse_row_body(rest, line, span.clone())?;
        Ok(Some(BadBranch {
            target: target.to_string(),
            is_default,
            body,
            span,
        }))
    }

    /// The instruction text after a `target =>` on the same line —
    /// `;`-separated segments, ack-prefixed. Shared by branch rows and
    /// site rows.
    fn parse_row_body(
        &mut self,
        rest: &str,
        line: usize,
        span: Span,
    ) -> Result<Vec<BadInstr>, BadParseError> {
        let mut body = Vec::new();
        let mut line_ack: Option<Ack> = None;
        for piece in split_semicolons(rest) {
            let piece = piece.trim();
            if piece.is_empty() {
                continue;
            }
            let (off, _, _) = self.lines[self.pos];
            let (seg_ack, seg) = parse_ack_prefix(piece, off, line, span.clone())?;
            let ack = seg_ack.or_else(|| line_ack.clone());
            let mut instr = self.parse_instr_text(seg, off, line)?;
            if let Some(a) = &ack {
                if matches!(a.scope, AckScope::Line | AckScope::Override) {
                    line_ack = Some(a.clone());
                }
            }
            instr.ack = ack;
            body.push(instr);
        }
        Ok(body)
    }

    /// `mnemonic ops` — a plain instruction line. A leading `^` / `^^` /
    /// `^^^` acknowledge prefix (optionally followed by a keyword tail
    /// and/or `W<n>` warning names) is stripped before parsing.
    fn parse_instr_line(
        &mut self,
        content: &str,
        line: usize,
        span: Span,
    ) -> Result<Vec<BadInstr>, BadParseError> {
        let (off, _, _) = self.lines[self.pos];
        let mut out = Vec::new();
        // A `^^` / `^^^` prefix scopes to the WHOLE line: the ack parsed
        // on the first segment propagates to every `;`-separated instr.
        let mut line_ack: Option<Ack> = None;
        for piece in split_semicolons(content) {
            let piece = piece.trim();
            if piece.is_empty() {
                continue;
            }
            let (seg_ack, seg) = parse_ack_prefix(piece, off, line, span.clone())?;
            // The first segment's `^` is the line's acknowledge marker;
            // `^^`/`^^^` propagate to the remaining segments.
            let ack = seg_ack.or_else(|| line_ack.clone());
            let mut instr = self.parse_instr_text(seg, off, line)?;
            if let Some(a) = &ack {
                if matches!(a.scope, AckScope::Line | AckScope::Override) {
                    line_ack = Some(a.clone());
                }
            }
            instr.ack = ack;
            instr.span = span.clone();
            out.push(instr);
        }
        if out.is_empty() {
            return Err(BadParseError {
                message: format!("instruction line `{content}` contains no instruction"),
                line,
                span,
            });
        }
        Ok(out)
    }

    fn parse_instr_text(
        &self,
        text: &str,
        off: usize,
        line: usize,
    ) -> Result<BadInstr, BadParseError> {
        let (mnemonic, rest) = split_ws(text);
        let mut operands = Vec::new();
        for piece in split_operands(rest) {
            let piece = piece.trim();
            if piece.is_empty() {
                continue;
            }
            operands.push(classify_operand(piece, line, off)?);
        }
        Ok(BadInstr {
            mnemonic: mnemonic.to_string(),
            operands,
            contract: None,
            ack: None,
            span: Span::new(off, off + text.len(), line, 0),
        })
    }

    fn parse_contract_line(
        &mut self,
        content: &str,
        line: usize,
        span: Span,
    ) -> Result<BadContract, BadParseError> {
        let inner = content
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .ok_or_else(|| BadParseError {
                message: format!("inline contract needs `[expr]` form ('{content}')"),
                line,
                span,
            })?;
        Ok(BadContract {
            preds: parse_preds(inner, line, span)?,
            span,
        })
    }

    /// Consume the entire label tail so an instruction cannot disappear as trailing text.
    /// Positional label contracts: one group = postcondition (implied),
    /// two groups = precondition then postcondition. `[frame: N]` keeps
    /// its keyword (a different proof kind). No `pre:`/`post:` keywords —
    /// position is the whole story.
    fn parse_contract_list(
        &mut self,
        content: &str,
        line: usize,
        span: Span,
    ) -> Result<Vec<BadContract>, BadParseError> {
        let mut out = Vec::new();
        let mut rest = content.trim();
        while !rest.is_empty() {
            let group = rest.strip_prefix('[').ok_or_else(|| {
                parse_error(
                    format!(
                        "unexpected `{rest}` after a code label: only contracts may follow \
                         the colon. Move instructions to the next line or use a `targ` block"
                    ),
                    line,
                    span,
                )
            })?;
            let (inner, tail) = group.split_once(']').ok_or_else(|| {
                parse_error(
                    format!("unclosed label contract `{rest}`: add a closing `]`"),
                    line,
                    span,
                )
            })?;
            out.push(BadContract {
                preds: parse_pred_group(inner.trim(), line, span)?,
                span,
            });
            rest = tail.trim_start();
        }
        match out.len() {
            1 => Ok(out), // single = post
            2 => Ok(out), // [pre, post] — order is the meaning
            0 => Ok(out),
            n => Err(BadParseError {
                message: format!(
                    "{n} contract groups on one label - a label takes at most two: \
                     `[pre] [post]` (a single group is the postcondition)"
                ),
                line,
                span,
            }),
        }
    }
}

// ── small scanners ─────────────────────────────────────────────────────

/// `.name:` shape test — ident after the dot, nothing after the colon
/// (directives never carry a colon, so the colon keeps the token-shape
/// disambiguation honest).
fn is_local_label_shape(content: &str) -> bool {
    match split_label(content) {
        Some((name, rest)) => is_ident(name) && rest.trim().is_empty(),
        None => false,
    }
}

/// Push a `;`-packed instruction run; the pending contract binds to the
/// FIRST of the run (exceptions from later lines attach to the LAST).
fn push_with_contract(
    instrs: Vec<BadInstr>,
    pending: &mut Option<BadContract>,
    mut push: impl FnMut(BadInstr),
) {
    let mut first = true;
    for mut instr in instrs {
        if first {
            instr.contract = pending.take();
            first = false;
        }
        push(instr);
    }
}

/// Strip a `//` comment, respecting string literals.
fn strip_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_str = false;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => in_str = !in_str,
            b'/' if !in_str && i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                return &line[..i];
            }
            _ => {}
        }
        i += 1;
    }
    line
}

fn split_ws(s: &str) -> (&str, &str) {
    match s.find(char::is_whitespace) {
        Some(i) => (&s[..i], s[i..].trim()),
        None => (s, ""),
    }
}

/// `name: rest` → Some((name, rest)); requires the colon to be the first
/// `:` and the name to be an identifier.
fn split_label(s: &str) -> Option<(&str, &str)> {
    let i = s.find(':')?;
    let name = &s[..i];
    if name.is_empty() || !name.chars().all(is_ident_char) {
        return None;
    }
    Some((name, &s[i + 1..]))
}

/// Split on `;` respecting quotes and brackets.
fn split_semicolons(s: &str) -> Vec<&str> {
    split_top(s, b';')
}

/// Split on commas respecting quotes, `[...]`, `(...)`.
fn split_operands(s: &str) -> Vec<&str> {
    split_top(s, b',')
}

fn split_top(s: &str, sep: u8) -> Vec<&str> {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut start = 0;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'"' => in_str = !in_str,
            b'[' | b'(' if !in_str => depth += 1,
            b']' | b')' if !in_str => depth -= 1,
            _ if !in_str && depth == 0 && b == sep => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

/// Strip a leading acknowledge prefix from an instruction segment.
///
/// `^ mov r5, 1` / `^^ mov r5, 1` / `^^^ mov r5, 1` — the caret count is
/// the scope (Instr / Line / Override). Optionally followed by a keyword
/// tail (`^ack`, the future expansion slot) and/or explicit `W<n>` warning
/// names (`^ W1 mov ...`, `^ack W1 mov ...`). Returns `(None, s)` when no
/// prefix is present.
fn parse_ack_prefix(
    s: &str,
    off: usize,
    line: usize,
    span: Span,
) -> Result<(Option<Ack>, &str), BadParseError> {
    let Some(scope) = parse_ack_scope(s, line, span)? else {
        return Ok((None, s));
    };
    let rest = s[carets_of(s)..].trim_start();
    // Optional keyword tail (`ack`, future `seq`/`vol`/...).
    let mut rest = rest;
    if let Some((kw, tail)) = rest.split_once(char::is_whitespace) {
        if kw == "ack" {
            rest = tail.trim_start();
        }
    }
    // Optional explicit warning names: `W1`, `W2`, ...
    let (warnings, rest) = parse_ack_warnings(rest);
    if warnings.is_empty() {
        if rest.is_empty() {
            return Err(BadParseError {
                message: format!(
                    "acknowledge prefix `{}` is not followed by an instruction",
                    &s[..carets_of(s).min(8)]
                ),
                line,
                span,
            });
        }
        return Ok((
            Some(Ack {
                scope,
                warnings: Vec::new(),
                span,
            }),
            rest,
        ));
    }
    if rest.is_empty() {
        return Err(BadParseError {
            message: format!(
                "acknowledge prefix `{}` names {} warning(s) but no instruction follows",
                &s[..carets_of(s).min(8)],
                warnings.len()
            ),
            line,
            span,
        });
    }
    Ok((
        Some(Ack {
            scope,
            warnings,
            span,
        }),
        rest,
    ))
}

/// Count the leading carets of an ack prefix.
fn carets_of(s: &str) -> usize {
    s.chars().take_while(|&c| c == '^').count()
}

/// Parse the caret count → scope; `None` when there is no prefix.
fn parse_ack_scope(s: &str, line: usize, span: Span) -> Result<Option<AckScope>, BadParseError> {
    let carets = carets_of(s);
    if carets == 0 {
        return Ok(None);
    }
    let scope = match carets {
        1 => AckScope::Instr,
        2 => AckScope::Line,
        3 => AckScope::Override,
        _ => {
            return Err(BadParseError {
                message: format!(
                    "acknowledge prefix `{}` has {carets} carets - use `^` (this instruction), \
                     `^^` (whole line), or `^^^` (full override of predicted errors)",
                    &s[..carets.min(8)]
                ),
                line,
                span,
            });
        }
    };
    Ok(Some(scope))
}

/// Consume leading `W<n>` warning names (space-separated).
fn parse_ack_warnings(rest: &str) -> (Vec<String>, &str) {
    let mut warnings = Vec::new();
    let mut rest = rest;
    loop {
        let head = rest.split_whitespace().next().unwrap_or("");
        if head.len() >= 2 && head.starts_with('W') && head[1..].chars().all(|c| c.is_ascii_digit())
        {
            warnings.push(head.to_string());
            rest = rest[head.len()..].trim_start();
        } else {
            break;
        }
    }
    (warnings, rest)
}

/// `1.5`, `3.14e-2`, `2E10` — a decimal float literal (validated by the
/// caller's f64 parse).
/// One operand token → its AST kind. Int; float literal; Name (or raw
/// memory-ref text like `[sp, #-16]!`, resolved at lowering); or an
/// arithmetic Expr (`addr + 8`, `MAX * 4`) for the comptime pass.
fn classify_operand(piece: &str, line: usize, off: usize) -> Result<BadOperand, BadParseError> {
    if let Ok(n) = piece.parse::<i64>() {
        return Ok(BadOperand::Int(n));
    }
    if is_float_literal(piece) {
        return piece
            .parse::<f64>()
            .map(|_| BadOperand::Float(piece.to_string()))
            .map_err(|_| BadParseError {
                message: format!("float literal `{piece}` does not parse"),
                line,
                span: Span::new(off, off + piece.len(), line, 0),
            });
    }
    if is_ident(piece) || piece.starts_with('[') || piece.starts_with('(') {
        return Ok(BadOperand::Name(piece.to_string()));
    }
    Ok(BadOperand::Expr(piece.to_string()))
}

fn is_float_literal(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty() || !(b[0].is_ascii_digit()) {
        return false;
    }
    s.contains('.') || s.contains('e') || s.contains('E')
}

fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.'
}

fn is_ident(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .next()
            .map(|c| c.is_alphabetic() || c == '_' || c == '.')
            .unwrap_or(false)
        && s.chars().all(is_ident_char)
}

/// One physical line inside a site body (borrowed view).
struct SiteLine<'a> {
    raw_content: &'a str,
    trimmed: &'a str,
    lno: usize,
    off: usize,
}

/// The site-body lines that are never instructions — each is a loud,
/// self-explaining error. `None` = the line may be a row header or a
/// bare instruction.
fn site_line_error(trimmed: &str, lno: usize, off: usize) -> Option<BadParseError> {
    let sp = Span::new(off, off + trimmed.len(), lno, 0);
    let err = |message: String| BadParseError {
        message,
        line: lno,
        span: sp,
    };
    if matches!(
        trimmed.split_whitespace().next(),
        Some("site" | "targ" | "targ{")
    ) {
        return Some(err(format!(
            "nested target block on line {lno} - target blocks do not nest. Close the outer block first"
        )));
    }
    if trimmed.starts_with('[') {
        return Some(err(format!(
            "contract line (line {lno}) inside a target block - target rows carry no \
             contracts (v1); put contracts on the surrounding label"
        )));
    }
    None
}

/// Duplicate site rows are ambiguous (which one wins?) — loud.
fn site_check_dups(rows: &[BadBranch], line: usize, span: Span) -> Result<(), BadParseError> {
    let mut seen: Vec<&str> = Vec::new();
    for r in rows {
        let key: &str = if r.is_default { "default" } else { &r.target };
        if seen.contains(&key) {
            return Err(BadParseError {
                message: format!(
                    "duplicate `{key} =>` row in target block (line {line}) - remove one"
                ),
                line,
                span,
            });
        }
        seen.push(key);
    }
    Ok(())
}

/// Parse `raw {` / `raw clobbers r3, r4 {` and return the clobber list.
fn parse_raw_region_head(
    content: &str,
    line: usize,
    span: Span,
) -> Result<Vec<String>, BadParseError> {
    let t = content.trim_end();
    let Some(head) = t.strip_suffix('{') else {
        return Err(BadParseError {
            message: "inline `raw` needs `raw {` or `raw clobbers rN, ... {`".to_string(),
            line,
            span,
        });
    };
    let head = head.trim();
    if head == "raw" {
        return Ok(Vec::new());
    }
    let Some(list) = head.strip_prefix("raw clobbers ") else {
        return Err(BadParseError {
            message: "inline `raw` takes `raw {` or `raw clobbers rN, ... {`".to_string(),
            line,
            span,
        });
    };
    let mut out = Vec::new();
    for part in list.split(',') {
        let name = part.trim();
        if name.is_empty() || !is_ident(name) {
            return Err(BadParseError {
                message: format!("`{name}` is not a valid clobber register"),
                line,
                span,
            });
        }
        out.push(name.to_string());
    }
    Ok(out)
}

/// Route one `declarations { }` line into the block's buckets.
fn apply_decl_item(
    decls: &mut BadDeclarations,
    c: &str,
    line: usize,
    span: Span,
) -> Result<(), BadParseError> {
    if let Some(rest) = c.strip_prefix("extern fn ") {
        decls.extern_fns.push(parse_extern_fn(rest, line, span)?);
        return Ok(());
    }
    if let Some(rest) = c.strip_prefix("extern data ") {
        decls.extern_data.push(parse_extern_data(rest, line, span)?);
        return Ok(());
    }
    if let Some(rest) = c.strip_prefix("stack ") {
        if decls.stack.is_some() {
            return Err(BadParseError {
                message: "`stack` is declared more than once - keep one size".to_string(),
                line,
                span,
            });
        }
        decls.stack = Some(parse_stack_decl(rest, line, span)?);
        return Ok(());
    }
    if c.starts_with("extern ") {
        return Err(parse_error(
            format!(
                "`{c}` - use `extern fn name(params) -> Ret` for a callable symbol, \
                 or `extern data name` for a data symbol"
            ),
            line,
            span,
        ));
    }
    decls.pins.push(parse_pin(c, line, span)?);
    Ok(())
}

fn parse_extern_data(rest: &str, line: usize, span: Span) -> Result<String, BadParseError> {
    let name = rest.trim();
    if !is_ident(name) || name.starts_with('.') {
        return Err(parse_error(
            format!("`{name}` is not a valid extern data name"),
            line,
            span,
        ));
    }
    Ok(name.to_string())
}

fn parse_stack_decl(rest: &str, line: usize, span: Span) -> Result<BadStack, BadParseError> {
    let size_text = rest.trim();
    let size = parse_stack_size(size_text).ok_or_else(|| {
        parse_error(
            format!(
                "`stack {size_text}` - the stack size must be a positive byte count \
                 (decimal or 0x hex, optional K/M suffix)"
            ),
            line,
            span.clone(),
        )
    })?;
    if size <= 0 {
        return Err(parse_error(
            "the stack size must be greater than zero".to_string(),
            line,
            span,
        ));
    }
    Ok(BadStack { size, span })
}

fn parse_pin(c: &str, line: usize, span: Span) -> Result<(String, String), BadParseError> {
    let Some((name, reg)) = c.split_once(':') else {
        return Err(parse_error(
            format!(
                "`{c}` - declarations hold `name: register` pins, `extern fn …`, \
                 `extern data …`, or `stack N`"
            ),
            line,
            span,
        ));
    };
    let name = name.trim();
    let reg = reg.trim();
    if !is_ident(name) || name.starts_with('.') {
        return Err(parse_error(
            format!("`{name}` is not a valid pin name"),
            line,
            span,
        ));
    }
    if reg.is_empty() || !is_ident(reg) {
        return Err(parse_error(
            format!("pin `{name}` needs a register after `:`"),
            line,
            span,
        ));
    }
    Ok((name.to_string(), reg.to_string()))
}

fn parse_error(message: String, line: usize, span: Span) -> BadParseError {
    BadParseError {
        message,
        line,
        span,
    }
}

/// `extern fn name(params) -> Ret` (the `extern fn ` prefix already
/// stripped). A raw label or external symbol with a C-ABI signature.
fn parse_extern_fn(
    rest: &str,
    line: usize,
    span: Span,
) -> Result<crate::ast::bad::BadExternFn, BadParseError> {
    let rest = rest.trim();
    let Some(open) = rest.find('(') else {
        return Err(BadParseError {
            message: "`extern fn` needs `name(params) -> Ret`".to_string(),
            line,
            span,
        });
    };
    let name = rest[..open].trim();
    if !is_ident(name) || name.starts_with('.') {
        return Err(BadParseError {
            message: format!("`{name}` is not a valid extern fn name"),
            line,
            span,
        });
    }
    let Some(close_rel) = rest[open + 1..].find(')') else {
        return Err(BadParseError {
            message: "`extern fn` parameter list is missing `)`".to_string(),
            line,
            span,
        });
    };
    let close = open + 1 + close_rel;
    let params = parse_fn_params(&rest[open + 1..close], line, span.clone())?;
    let after = rest[close + 1..].trim();
    let ret = if let Some(after) = after.strip_prefix("->") {
        let ty = after.trim();
        if ty.is_empty() {
            return Err(BadParseError {
                message: "`extern fn` return type is empty after `->`".to_string(),
                line,
                span,
            });
        }
        Some(ty.to_string())
    } else if after.is_empty() {
        None
    } else {
        return Err(BadParseError {
            message: format!("unexpected `{after}` after the `extern fn` parameter list"),
            line,
            span,
        });
    };
    Ok(crate::ast::bad::BadExternFn {
        name: name.to_string(),
        params,
        ret,
        span,
    })
}

/// Parse a `stack` size: decimal, `0x` hex, with an optional `K`/`M`
/// (×1024 / ×1024²) suffix.
fn parse_stack_size(text: &str) -> Option<i64> {
    let text = text.trim();
    let (digits, mult) = match text.chars().last() {
        Some('K') | Some('k') => (&text[..text.len() - 1], 1024i64),
        Some('M') | Some('m') => (&text[..text.len() - 1], 1024i64 * 1024),
        _ => (text, 1i64),
    };
    let digits = digits.trim();
    let value = if let Some(hex) = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        i64::from_str_radix(hex, 16).ok()?
    } else {
        digits.parse::<i64>().ok()?
    };
    value.checked_mul(mult)
}

fn parse_fn_params(
    text: &str,
    line: usize,
    span: Span,
) -> Result<Vec<crate::ast::bad::BadFnParam>, BadParseError> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for part in split_top(text, b',') {
        let part = part.trim();
        let Some((name, ty)) = part.split_once(':') else {
            return Err(BadParseError {
                message: format!("fn parameter `{part}` needs `name: Type`"),
                line,
                span,
            });
        };
        let name = name.trim();
        let ty = ty.trim();
        if !is_ident(name) || name.starts_with('.') {
            return Err(BadParseError {
                message: format!("`{name}` is not a valid fn parameter name"),
                line,
                span,
            });
        }
        if ty.is_empty() {
            return Err(BadParseError {
                message: format!("fn parameter `{name}` needs a type after `:`"),
                line,
                span,
            });
        }
        out.push(crate::ast::bad::BadFnParam {
            name: name.to_string(),
            ty: ty.to_string(),
        });
    }
    Ok(out)
}

fn parse_return_stmt(c: &str) -> Option<Option<String>> {
    let t = c.trim().trim_end_matches(';').trim();
    if t == "return" {
        return Some(None);
    }
    t.strip_prefix("return ")
        .map(|v| Some(v.trim().to_string()))
}

fn looks_like_call(c: &str) -> bool {
    let c = c.trim();
    let end = c
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '.'))
        .unwrap_or(c.len());
    end > 0 && c[end..].starts_with('(')
}

fn parse_call_stmt(c: &str) -> Option<String> {
    let c = c.trim().trim_end_matches(';').trim();
    if let Some(rest) = c.strip_prefix("call ") {
        let rest = rest.trim();
        // `call f` is the core call instruction; `call f(...)` is a
        // symbolic call statement.
        return looks_like_call(rest).then(|| rest.to_string());
    }
    if looks_like_call(c) {
        return Some(c.to_string());
    }
    None
}

/// Find the first top-level `=` that is a real assignment operator
/// (not `==`, `=>`, `<=`, `>=`, `!=`). Respects quotes/brackets/parens.
fn find_top_assign_eq(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 0i32;
    let mut in_str = false;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'"' => in_str = !in_str,
            b'[' | b'(' if !in_str => depth += 1,
            b']' | b')' if !in_str => depth -= 1,
            b'=' if !in_str && depth == 0 => {
                let next = bytes.get(i + 1).copied();
                let prev = if i == 0 {
                    None
                } else {
                    bytes.get(i - 1).copied()
                };
                if matches!(next, Some(b'=') | Some(b'>')) {
                    continue;
                }
                if matches!(prev, Some(b'=') | Some(b'<') | Some(b'>') | Some(b'!')) {
                    continue;
                }
                return Some(i);
            }
            _ => {}
        }
    }
    None
}

/// Split a `when` / `while` head at the first top-level `:` or `{`.
/// Returns `(condition, tail)` where the tail still starts with the
/// delimiter.
fn split_cond_head<'a>(
    rest: &'a str,
    line: usize,
    span: Span,
) -> Result<(String, &'a str), BadParseError> {
    let bytes = rest.as_bytes();
    let mut depth = 0i32;
    let mut in_str = false;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'"' => in_str = !in_str,
            b'[' | b'(' if !in_str => depth += 1,
            b']' | b')' if !in_str => depth -= 1,
            b':' | b'{' if !in_str && depth == 0 => {
                let cond = rest[..i].trim();
                if cond.is_empty() {
                    return Err(BadParseError {
                        message: "`when`/`while` need a condition before `:` or `{`".to_string(),
                        line,
                        span,
                    });
                }
                return Ok((cond.to_string(), &rest[i..]));
            }
            _ => {}
        }
    }
    Err(BadParseError {
        message: "`when`/`while` need `:` (one statement) or `{` (block) after the \
                  condition"
            .to_string(),
        line,
        span,
    })
}

fn parse_let_text(
    rest: &str,
    span: Span,
    line: usize,
) -> Result<crate::ast::bad::BadLet, BadParseError> {
    let rest = rest.trim().trim_end_matches(';').trim();
    let Some(eq) = find_top_assign_eq(rest) else {
        return Err(BadParseError {
            message: "`let` needs `let name[: Type] = value`".to_string(),
            line,
            span,
        });
    };
    let left = rest[..eq].trim();
    let value = rest[eq + 1..].trim();
    if value.is_empty() {
        return Err(BadParseError {
            message: "`let` needs a value after `=`".to_string(),
            line,
            span,
        });
    }
    let (name, ty) = match left.split_once(':') {
        Some((n, t)) => (n.trim(), Some(t.trim().to_string())),
        None => (left, None),
    };
    if name.is_empty() || !is_ident(name) || name.starts_with('.') {
        return Err(BadParseError {
            message: format!("`{name}` is not a valid symbolic value name"),
            line,
            span,
        });
    }
    if matches!(&ty, Some(t) if t.is_empty()) {
        return Err(BadParseError {
            message: "a `let` type annotation needs a type after `:`".to_string(),
            line,
            span,
        });
    }
    Ok(crate::ast::bad::BadLet {
        name: name.to_string(),
        ty,
        value: value.to_string(),
        span,
    })
}

fn parse_assignment_text(
    content: &str,
    span: Span,
    line: usize,
) -> Result<Option<crate::ast::bad::BadAssign>, BadParseError> {
    let c = content.trim().trim_end_matches(';').trim();
    let Some(eq) = find_top_assign_eq(c) else {
        return Ok(None);
    };
    let left = c[..eq].trim_end();
    let value = c[eq + 1..].trim();
    if value.is_empty() {
        return Err(BadParseError {
            message: "assignment needs a value after `=`".to_string(),
            line,
            span,
        });
    }
    let (name, op) = if let Some(n) = left.strip_suffix("<<") {
        (n, "<<")
    } else if let Some(n) = left.strip_suffix(">>") {
        (n, ">>")
    } else if let Some(n) = left.strip_suffix('+') {
        (n, "+")
    } else if let Some(n) = left.strip_suffix('-') {
        (n, "-")
    } else if let Some(n) = left.strip_suffix('*') {
        (n, "*")
    } else if let Some(n) = left.strip_suffix('/') {
        (n, "/")
    } else if let Some(n) = left.strip_suffix('%') {
        (n, "%")
    } else if let Some(n) = left.strip_suffix('&') {
        (n, "&")
    } else if let Some(n) = left.strip_suffix('|') {
        (n, "|")
    } else if let Some(n) = left.strip_suffix('^') {
        (n, "^")
    } else {
        (left, "")
    };
    let name = name.trim();
    if name.is_empty() || !is_ident(name) || name.starts_with('.') {
        // Not a symbolic assignment; let the instruction path diagnose it.
        return Ok(None);
    }
    Ok(Some(crate::ast::bad::BadAssign {
        name: name.to_string(),
        op: op.to_string(),
        value: value.to_string(),
        span,
    }))
}

/// Infer a data section from a directive. Explicit `section` wins.
fn infer_data_section(directive: &str) -> &'static str {
    match directive {
        ".asciz" | ".string" | ".ascii" | ".double" | ".float" => ".rodata",
        ".zero" | ".space" | ".skip" | ".comm" | ".lcomm" => ".bss",
        _ => ".data",
    }
}

fn validate_ident(s: &str, line: usize, span: Span) -> Result<(), BadParseError> {
    if is_ident(s) {
        Ok(())
    } else {
        Err(BadParseError {
            message: format!("`{s}` is not a valid identifier"),
            line,
            span,
        })
    }
}

// ── contract predicate parsing ────────────────────────────────────────

/// `r0 == 0 && sp % 16 == 0` / `r0 preserved` / `r0 valid`.
fn parse_preds(s: &str, line: usize, span: Span) -> Result<Vec<BadContractPred>, BadParseError> {
    let mut preds = Vec::new();
    for part in s.split("&&") {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        preds.push(parse_one_pred(part, line, span)?);
    }
    if preds.is_empty() {
        return Err(BadParseError {
            message: format!("contract `[{s}]` has no predicates"),
            line,
            span,
        });
    }
    Ok(preds)
}

fn parse_one_pred(s: &str, line: usize, span: Span) -> Result<BadContractPred, BadParseError> {
    let mut toks = s.split_whitespace();
    let lhs = toks.next().unwrap_or("").to_string();
    if lhs.is_empty() {
        return Err(BadParseError {
            message: format!("contract predicate `{s}` is empty"),
            line,
            span,
        });
    }
    match toks.next() {
        Some("preserved") => return Ok(BadContractPred::Preserved(lhs)),
        Some("valid") => return Ok(BadContractPred::Valid(lhs)),
        _ => {}
    }
    // Chained compares: `r0 % 16 == 0`
    let mut ops = Vec::new();
    let mut tail = s.splitn(2, char::is_whitespace).nth(1).unwrap_or("").trim();
    while let Some((op, after)) = take_cmp_op(tail) {
        let num_part = after.trim_start();
        let num_end = num_part
            .find(|c: char| !(c.is_ascii_digit() || c == '-'))
            .unwrap_or(num_part.len());
        let val: i64 = num_part[..num_end].parse().map_err(|_| BadParseError {
            message: format!("contract predicate `{s}` needs a number after the operator"),
            line,
            span,
        })?;
        ops.push((op, val));
        tail = num_part[num_end..].trim_start();
        if tail.is_empty() {
            break;
        }
    }
    if ops.is_empty() {
        return Err(BadParseError {
            message: format!(
                "contract predicate `{s}` is not one of `name preserved`, `name valid`, \
                 or a comparison like `name % 16 == 0`"
            ),
            line,
            span,
        });
    }
    Ok(BadContractPred::Compare { lhs, ops })
}

fn take_cmp_op(s: &str) -> Option<(BadCmpOp, &str)> {
    for (tok, op) in [
        ("==", BadCmpOp::Eq),
        ("!=", BadCmpOp::Ne),
        ("<=", BadCmpOp::Le),
        (">=", BadCmpOp::Ge),
        ("<", BadCmpOp::Lt),
        (">", BadCmpOp::Gt),
        ("%", BadCmpOp::Mod),
    ] {
        if let Some(rest) = s.strip_prefix(tok) {
            return Some((op, rest));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn parse_ok(src: &str) -> BadProgram {
        parse_bad(src).unwrap_or_else(|e| panic!("parse failed: {}", e))
    }

    #[test]
    fn parses_label_instructions_and_data() {
        let p = parse_ok(
            "section .text\nglobal _start\n\n_start:\n    mov r0, 1\n    syscall\n\n\
             section .data\nmsg: .asciz \"hi\\n\"\n",
        );
        assert_eq!(p.items.len(), 5);
        assert!(matches!(&p.items[0], BadTopLevel::Directive(d) if d.name == "section"));
        assert!(matches!(&p.items[1], BadTopLevel::Directive(d) if d.name == "global"));
        let BadTopLevel::Label(l) = &p.items[2] else {
            panic!("expected label")
        };
        assert_eq!(l.name, "_start");
        assert_eq!(l.body.len(), 2);
        let BadBodyItem::Instr(first) = &l.body[0] else {
            panic!("expected instr")
        };
        assert_eq!(first.mnemonic, "mov");
        assert_eq!(
            first.operands,
            vec![BadOperand::Name("r0".into()), BadOperand::Int(1)]
        );
        let BadTopLevel::Data(d) = &p.items[4] else {
            panic!("expected data")
        };
        assert_eq!(d.name, "msg");
        assert_eq!(d.directive.name, ".asciz");
    }

    #[test]
    fn parses_sequence_defn_and_branch_defn() {
        let p = parse_ok(
            "defn push2 a, b\n    push a\n    push b\n\ndefn store_pair x, addr\n    \
             default => store x, addr; store x, addr + 8\n    \
             x86_64 => movq [addr], x\n",
        );
        let BadTopLevel::Defn(d1) = &p.items[0] else {
            panic!("expected defn")
        };
        assert_eq!(d1.name, "push2");
        assert_eq!(d1.params, vec!["a", "b"]);
        assert!(matches!(&d1.shape, BadDefnShape::Sequence(b) if b.len() == 2));
        let BadTopLevel::Defn(d2) = &p.items[1] else {
            panic!("expected defn")
        };
        let BadDefnShape::Branch(rows) = &d2.shape else {
            panic!("expected branch shape")
        };
        assert_eq!(rows.len(), 2);
        assert!(rows[0].is_default);
        assert_eq!(
            rows[0].body.len(),
            2,
            "semicolons split into two instructions"
        );
        assert_eq!(rows[1].target, "x86_64");
    }

    #[test]
    fn parses_site_with_implicit_default_and_override() {
        // 2026-10-01 (bad-site-blocks plan): leading bare lines are the
        // default row; `ptx =>` opens a target row; `end targ` closes.
        let p = parse_ok(
            "_start:\n    targ\n    mov r2, 8\n    ptx => mov.u64 %rd2, 8\n    \
             st.global.u64 [%rd2], %rd3\n    end targ\n    ret\n",
        );
        let BadTopLevel::Label(l) = &p.items[0] else {
            panic!("expected label")
        };
        assert_eq!(l.body.len(), 2, "site + ret");
        let BadBodyItem::Site(site) = &l.body[0] else {
            panic!("expected site")
        };
        assert_eq!(site.rows.len(), 2);
        assert!(site.rows[0].is_default, "leading bare lines = default row");
        assert_eq!(site.rows[0].body.len(), 1);
        assert_eq!(site.rows[1].target, "ptx");
        assert_eq!(site.rows[1].body.len(), 2, "same-line `;` segments");
        let BadBodyItem::Instr(ret_i) = &l.body[1] else {
            panic!("expected instr")
        };
        assert_eq!(ret_i.mnemonic, "ret", "owner stays open after the site");
    }

    #[test]
    fn parses_site_with_explicit_default_and_no_default() {
        let p = parse_ok(
            "f:\n    targ\n    default => mov r2, 0\n    x86_64 => movq $0, %r2\n    \
             end targ\n",
        );
        let BadTopLevel::Label(l) = &p.items[0] else {
            panic!("label")
        };
        let BadBodyItem::Site(site) = &l.body[0] else {
            panic!("site")
        };
        assert!(site.rows[0].is_default, "explicit `default =>` row");
        assert_eq!(site.rows[1].target, "x86_64");
        // No default at all is legal — the capability error fires at the
        // lowerer only when an unmatched family actually reaches it.
        let only = parse_ok("f:\n    targ\n    ptx => bar.sync 0\n    end targ\n");
        let BadTopLevel::Label(l2) = &only.items[0] else {
            panic!("label")
        };
        let BadBodyItem::Site(s2) = &l2.body[0] else {
            panic!("site")
        };
        assert_eq!(s2.rows.len(), 1);
        assert!(!s2.rows[0].is_default);
    }

    #[test]
    fn site_head_may_open_the_first_row() {
        // `targ ptx =>` — the `raw <target>` head convention: the head
        // line carries the first row header (2026-10-01 design session).
        let p = parse_ok(
            "f:\n    targ ptx =>\n    ld.global.f32 %fs1, [%rd6]\n    \
             st.global.f32 [%rd5], %fs1\n    end targ\n",
        );
        let BadTopLevel::Label(l) = &p.items[0] else {
            panic!("label")
        };
        let BadBodyItem::Site(site) = &l.body[0] else {
            panic!("site")
        };
        assert_eq!(site.rows.len(), 1);
        assert_eq!(site.rows[0].target, "ptx");
        assert_eq!(site.rows[0].body.len(), 2);
        // Same-line instructions after the head arrow, too.
        let one = parse_ok("f:\n    targ ptx => bar.sync 0\n    end targ\n");
        let BadTopLevel::Label(l2) = &one.items[0] else {
            panic!("label")
        };
        let BadBodyItem::Site(s2) = &l2.body[0] else {
            panic!("site")
        };
        assert_eq!(s2.rows[0].body.len(), 1);
        // `default =>` on the head is legal.
        let d = parse_ok("f:\n    targ default => nop\n    ptx => bar.sync 0\n    end targ\n");
        let BadTopLevel::Label(l3) = &d.items[0] else {
            panic!("label")
        };
        let BadBodyItem::Site(s3) = &l3.body[0] else {
            panic!("site")
        };
        assert!(s3.rows[0].is_default);
        assert_eq!(s3.rows[1].target, "ptx");
        // Head rest that is not a row header is an error.
        let err = parse_bad("f:\n    targ mov r2, 8\n    end targ\n").unwrap_err();
        assert!(
            err.message.contains("targ head takes no arguments"),
            "{}",
            err.message
        );
    }

    #[test]
    fn targ_selects_rows_and_preserves_the_owner() {
        for (start, end) in [("targ", "end targ"), ("targ {", "}"), ("targ{", "}")] {
            let program = parse_ok(&format!(
                "f:\n {start}\n add r0, r0, r1\n x86_64 => nop\n {end} // done\n ret\n"
            ));
            let BadTopLevel::Label(label) = &program.items[0] else {
                panic!("label")
            };
            let [BadBodyItem::Site(block), BadBodyItem::Instr(ret)] = label.body.as_slice() else {
                panic!("expected target block followed by return");
            };
            assert_eq!(
                block.selected_row("x86_64").unwrap().body[0].mnemonic,
                "nop"
            );
            assert_eq!(
                block.selected_row("aarch64").unwrap().body[0].mnemonic,
                "add"
            );
            assert_eq!(ret.mnemonic, "ret");
        }
        parse_ok("defn twice v\n targ default => add v, v, v\n end targ\n");
    }

    #[test]
    fn targ_requires_matching_delimiters_and_distinct_rows() {
        for bad in [
            "targ\n nop\n }",
            "targ {\n nop\n end targ",
            "site\n nop\n end site",
            "site ptx => nop\n end site",
            "targ\n nop\n end site",
            "targ {\n nop",
            "targ {\n }",
            "end targ",
            "}",
            "targ {\n targ ptx => nop\n }",
            "targ\n targ {\n end targ",
            "targ\n nop\n default => nop\n end targ",
        ] {
            assert!(parse_bad(&format!("f:\n{bad}\n")).is_err(), "{bad}");
        }
    }

    #[test]
    fn site_error_rows() {
        // Attached exceptions are retired — the parser points at targ.
        let err = parse_bad("l:\n    add r0, r0, 1\n    x86_64 => nop\n").unwrap_err();
        assert!(err.message.contains("retired"), "{}", err.message);
        // Orphan target row: same pointer.
        let err = parse_bad("x86_64 => lea r0, [r1]\n").unwrap_err();
        assert!(err.message.contains("target rows"), "{}", err.message);
        // Sequence body of a defn: same pointer.
        let err = parse_bad("defn f a\n    push a\n    x86_64 => pop a\n").unwrap_err();
        assert!(err.message.contains("retired"), "{}", err.message);
        // Duplicate rows are loud.
        let err =
            parse_bad("l:\n    targ\n    ptx => nop\n    ptx => nop\n    end targ\n").unwrap_err();
        assert!(err.message.contains("duplicate"), "{}", err.message);
        // Bare `end` inside a site points at `end targ`.
        let err = parse_bad("l:\n    targ\n    nop\n    end\n").unwrap_err();
        assert!(err.message.contains("end targ"), "{}", err.message);
        // Nesting is loud.
        let err = parse_bad("l:\n    targ\n    targ\n    end targ\n    end targ\n").unwrap_err();
        assert!(err.message.contains("do not nest"), "{}", err.message);
        // Contract lines carry no meaning in site rows (v1) — loud.
        let err = parse_bad("l:\n    targ\n    [r0 valid]\n    nop\n    end targ\n").unwrap_err();
        assert!(err.message.contains("target rows"), "{}", err.message);
        // Unterminated site.
        let err = parse_bad("l:\n    targ\n    nop\n").unwrap_err();
        assert!(err.message.contains("not terminated"), "{}", err.message);
    }

    #[test]
    fn label_tails_cannot_discard_instructions_or_partial_contracts() {
        for tail in [
            "retry: mov r0, 42",
            "x86_64: nop",
            "retry: [r0 valid] mov r0, 42",
            "retry: [r0 valid] ignored [r1 valid]",
        ] {
            let err = parse_bad(&format!("entry:\n{tail}\n    ret\n")).unwrap_err();
            assert_eq!(err.line, 2);
            assert!(err.message.contains("next line"), "{tail}: {err}");
        }
        for tail in ["retry: [r0 valid", "retry: [r0 valid] [r1 valid"] {
            let err = parse_bad(tail).unwrap_err();
            assert!(err.message.contains("closing"), "{tail}: {err}");
        }
        parse_ok("retry: [r0 valid] // postcondition\n    ret\nmsg: .asciz \"a: b\"\n");
    }

    #[test]
    fn parses_label_contracts_positionally() {
        // Two groups: first = pre, second = post. Keywords are gone.
        let p = parse_ok("_start: [r0 valid] [r10 preserved]\n    ret\n");
        let BadTopLevel::Label(l) = &p.items[0] else {
            panic!("expected label")
        };
        assert_eq!(l.contracts.len(), 2);
        assert!(matches!(&l.contracts[0].preds[0], BadContractPred::Valid(r) if r == "r0"));
        assert!(matches!(&l.contracts[1].preds[0], BadContractPred::Preserved(r) if r == "r10"));
    }

    #[test]
    fn single_group_is_the_postcondition_and_keywords_are_rejected() {
        let p = parse_ok("_start: [r0 valid]\n    ret\n");
        let BadTopLevel::Label(l) = &p.items[0] else {
            panic!("expected label")
        };
        assert_eq!(l.contracts.len(), 1, "single group = post");
        let err = parse_bad("_start: [post: r0 == 0]\n    ret\n").unwrap_err();
        assert!(err.message.contains("positional"), "{}", err.message);
    }

    #[test]
    fn comment_respects_strings() {
        let p = parse_ok("d: .asciz \"a//b\" // trailing\n");
        let BadTopLevel::Data(d) = &p.items[0] else {
            panic!("expected data")
        };
        assert_eq!(d.directive.args, "\"a//b\"");
    }

    #[test]
    fn errors_on_ownerless_instruction() {
        let err = parse_bad("mov r0, 1\n").unwrap_err();
        assert!(err.message.contains("no owner"), "{}", err.message);
    }

    #[test]
    fn site_inside_a_defn_sequence_body() {
        // A site is a body item — legal inside defn sequence bodies, and
        // it converts the provisional Branch shape like any sequence line.
        let p = parse_ok(
            "defn f a\n    push a\n    targ\n    x86_64 => pop a\n    \
             riscv64 => pop a\n    end targ\n",
        );
        let BadTopLevel::Defn(d) = &p.items[0] else {
            panic!("defn")
        };
        let BadDefnShape::Sequence(body) = &d.shape else {
            panic!("sequence")
        };
        assert_eq!(body.len(), 2, "push + site");
        let BadBodyItem::Site(site) = &body[1] else {
            panic!("site")
        };
        assert_eq!(site.rows.len(), 2);
        assert!(site.rows.iter().all(|r| !r.is_default));
    }

    #[test]
    fn branch_row_after_site_in_defn_is_a_shape_mix_error() {
        let err = parse_bad(
            "defn f a\n    targ\n    x86_64 => pop a\n    end targ\n    \
             aarch64 => pop a\n",
        )
        .unwrap_err();
        assert!(
            err.message.contains("branch row into the sequence"),
            "{}",
            err.message
        );
    }
}

/// `pre: r0 valid` / `post: ...` / bare preds → one contract's preds.
fn parse_pred_group(
    inner: &str,
    line: usize,
    span: Span,
) -> Result<Vec<BadContractPred>, BadParseError> {
    for kw in ["pre:", "post:"] {
        if inner.starts_with(kw) {
            return Err(BadParseError {
                message: format!(
                    "contract keywords are gone - contracts are positional: one group is \
                     the postcondition, two groups are `[pre] [post]` ('{inner}')"
                ),
                line,
                span,
            });
        }
    }
    if let Some(body) = inner.strip_prefix("frame:") {
        return parse_frame_group(body, line, span);
    }
    parse_preds(inner, line, span)
}

/// `[frame: 32]` — the byte bound.
fn parse_frame_group(
    body: &str,
    line: usize,
    span: Span,
) -> Result<Vec<BadContractPred>, BadParseError> {
    let n: i64 = body.trim().parse().map_err(|_| BadParseError {
        message: format!("frame contract needs a byte bound: `[frame: 32]` ('{body}')"),
        line,
        span,
    })?;
    Ok(vec![BadContractPred::Frame(n)])
}

#[cfg(test)]
mod semicolon_tests {
    use super::tests::parse_ok;
    use super::*;

    #[test]
    fn packed_lines_split_in_every_context() {
        // Label body, defn sequence body, and branch row all accept the
        // same packed line — one rule everywhere.
        let p = parse_ok(
            "t:\n    mov r0, 1; mov r1, 2; ret\n\ndefn f x\n    push x; pop x\n\n\
             defn g x\n    default => mov r0, x; ret\n",
        );
        let BadTopLevel::Label(t) = &p.items[0] else {
            panic!("label")
        };
        assert_eq!(t.body.len(), 3, "label body: packed line = 3 instructions");
        let BadTopLevel::Defn(d) = &p.items[1] else {
            panic!("defn")
        };
        let BadDefnShape::Sequence(body) = &d.shape else {
            panic!("sequence")
        };
        assert_eq!(body.len(), 2, "defn body: packed line = 2 instructions");
        let BadTopLevel::Defn(g) = &p.items[2] else {
            panic!("defn g")
        };
        let BadDefnShape::Branch(rows) = &g.shape else {
            panic!("branch shape")
        };
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].body.len(),
            2,
            "branch-row packed line = 2 instructions"
        );
    }

    #[test]
    fn contract_binds_first_instruction_of_a_packed_line() {
        let p =
            parse_ok("t:\n    [sp % 16 == 0]\n    push r0; call f\n    ret\n\ndefn f\n    ret\n");
        let BadTopLevel::Label(l) = &p.items[0] else {
            panic!("label")
        };
        let BadBodyItem::Instr(push) = &l.body[0] else {
            panic!("push")
        };
        let BadBodyItem::Instr(call) = &l.body[1] else {
            panic!("call")
        };
        assert!(
            push.contract.is_some(),
            "contract binds to the FIRST packed"
        );
        assert!(call.contract.is_none());
    }

    #[test]
    fn ack_prefix_scopes_by_caret_count() {
        let p = parse_ok(
            "t:\n    ^ mov r5, 1\n    ^^ mov r5, 1; call f\n    ^^^ mov r5, 1\n    \
             ret\n",
        );
        let BadTopLevel::Label(l) = &p.items[0] else {
            panic!("label")
        };
        let BadBodyItem::Instr(single) = &l.body[0] else {
            panic!("single")
        };
        let ack = single.ack.as_ref().expect("^ parses to Instr ack");
        assert_eq!(ack.scope, AckScope::Instr);
        assert!(ack.warnings.is_empty());
        let BadBodyItem::Instr(packed) = &l.body[1] else {
            panic!("packed")
        };
        let ack = packed.ack.as_ref().expect("^^ parses to Line ack");
        assert_eq!(ack.scope, AckScope::Line);
        let BadBodyItem::Instr(call) = &l.body[2] else {
            panic!("call")
        };
        let ack = call.ack.as_ref().expect("^^ propagates across ; segments");
        assert_eq!(ack.scope, AckScope::Line);
        let BadBodyItem::Instr(override_) = &l.body[3] else {
            panic!("override")
        };
        let ack = override_.ack.as_ref().expect("^^^ parses to Override ack");
        assert_eq!(ack.scope, AckScope::Override);
    }

    #[test]
    fn ack_parses_keyword_tail_and_named_warnings() {
        let p = parse_ok("t:\n    ^ack W1 mov r5, 1\n    ^ W2 W3 mov r6, 2\n    ^ W1 mov r7, 3\n");
        let BadTopLevel::Label(l) = &p.items[0] else {
            panic!("label")
        };
        let BadBodyItem::Instr(kw) = &l.body[0] else {
            panic!("kw")
        };
        let ack = kw.ack.as_ref().expect("^ack parses");
        assert_eq!(ack.scope, AckScope::Instr);
        assert_eq!(ack.warnings, vec!["W1".to_string()]);
        let BadBodyItem::Instr(warns) = &l.body[1] else {
            panic!("warns")
        };
        let ack = warns.ack.as_ref().expect("W2 W3 parses");
        assert_eq!(ack.warnings, vec!["W2".to_string(), "W3".to_string()]);
        let BadBodyItem::Instr(w1) = &l.body[2] else {
            panic!("w1")
        };
        let ack = w1.ack.as_ref().expect("W1 parses");
        assert_eq!(ack.warnings, vec!["W1".to_string()]);
    }

    #[test]
    fn ack_prefix_errors_are_loud() {
        let err = parse_bad("t:\n    ^^^^ mov r5, 1\n").unwrap_err();
        assert!(err.message.contains("carets"), "{}", err.message);
        let err = parse_bad("t:\n    ^\n").unwrap_err();
        assert!(
            err.message.contains("not followed by an instruction"),
            "{}",
            err.message
        );
    }

    #[test]
    fn raw_block_captures_verbatim_and_terminates() {
        let p = parse_ok("raw x86_64\n    .code32\n    cli\n    movl $0x1000, %eax\nend raw\n");
        let BadTopLevel::RawBlock(b) = &p.items[0] else {
            panic!("raw block")
        };
        assert_eq!(b.target, "x86_64");
        assert_eq!(b.lines, vec![".code32", "cli", "movl $0x1000, %eax"]);
    }

    #[test]
    fn raw_block_unterminated_is_a_loud_error() {
        let err = parse_bad("raw x86_64\n    cli\n").unwrap_err();
        assert!(err.message.contains("not terminated"), "{}", err.message);
    }

    #[test]
    fn raw_block_head_needs_a_target() {
        let err = parse_bad("raw\n    cli\nend raw\n").unwrap_err();
        assert!(err.message.contains("needs a target"), "{}", err.message);
    }

    #[test]
    fn raw_block_bare_end_is_a_loud_hint() {
        // 2026-10-01 (bad-site-blocks plan): named closes — the bare
        // `end` points at `end raw`, it never silently closes.
        let err = parse_bad("raw x86_64\n    cli\nend\n").unwrap_err();
        assert!(err.message.contains("end raw"), "{}", err.message);
    }
}
