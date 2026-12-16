// ── .bad (Briev Assembly Dialect) AST ─────────────────────────────────
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
// 2026-09-21 (bad-dialect plan): AST for .bad programs. Fully standalone
// from the Briev Expr/Type world — .bad is pure assembly + contracts, so
// this module defines its own minimal node set. The line-oriented parser
// (src/parser/bad.rs) produces these; the backend (src/backend/bad/)
// consumes them.
//
// Structure mirrors the source's sequence semantics: a label or defn owns
// every instruction line that follows it until the next top-level item
// (zero braces, no indentation sensitivity — see plan 2026-09-21).

use crate::span::Span;

/// A whole .bad file. `items` preserves source order — label membership is
/// positional (instructions belong to the nearest preceding owner).
#[derive(Debug, Clone)]
pub struct BadProgram {
    pub items: Vec<BadTopLevel>,
    pub span: Span,
}

/// One top-level item. Order is load-bearing: labels/defns own the
/// instruction lines that follow them.
#[derive(Debug, Clone)]
pub enum BadTopLevel {
    /// `section .text` / `global _start` — assembly directives.
    Directive(BadDirective),
    /// `msg: .asciz "hello\n"` — data label + directive (colon-suffix form).
    Data(BadDataLabel),
    /// `_start [post: r0 == 0]` — a code label; owns following instructions.
    Label(BadLabel),
    /// `defn store_pair a, addr` — inlined-as-is reusable sequence.
    Defn(BadDefn),
    /// `alias result = r0` — source-level register sugar.
    Alias(BadAlias),
    /// `declarations { name: rN; … }` — file/recipe pins.
    Declarations(BadDeclarations),
    /// `call defn name(params) -> Ret { … }` — callable C-ABI function
    /// with an assembly+ body. Lowered to a label by the symbolic pass.
    Fn(BadFn),
    /// `defn name(params) { … }` — INLINE symbolic definition. Expanded
    /// at each call site; stack-free, no ABI, no `return`.
    SymDefn(BadFn),
    /// `raw x86_64 ... end raw` — target-verbatim assembly block
    /// (2026-09-22; named close 2026-10-01). Lines pass through
    /// UNPARSED, emitted only when the active family matches the
    /// target; skipped otherwise.
    RawBlock(BadRawBlock),
}

/// `raw x86_64` ... `end raw` — verbatim assembly for one target.
/// `name` (optional) makes it callable: `raw riscv64 uart_init` emits a
/// `uart_init:` label on the matching family, so portable code can
/// `call`/`jmp` it (2026-09-22, per-arch stdlib boot entries).
#[derive(Debug, Clone)]
pub struct BadRawBlock {
    pub target: String,
    /// Callable name emitted as a label on the matching family.
    pub name: Option<String>,
    /// Verbatim line text (trimmed), excluding the `raw` head and the
    /// `end raw` close.
    pub lines: Vec<String>,
    pub span: Span,
}

/// `section .text` / `global _start`.
#[derive(Debug, Clone)]
pub struct BadDirective {
    pub name: String,
    /// Everything after the name, verbatim (`.text`, `_start`).
    pub args: String,
    pub span: Span,
}

/// `msg: .asciz "hello\n"`.
#[derive(Debug, Clone)]
pub struct BadDataLabel {
    pub name: String,
    /// The directive after the colon (`.asciz`, `.word`, ...).
    pub directive: BadDirective,
    pub span: Span,
}

/// A code label and the items it owns (until the next top-level item).
#[derive(Debug, Clone)]
pub struct BadLabel {
    pub name: String,
    /// True for local labels (`.name:`) — scoped to the enclosing global
    /// label and uniquified at emission.
    pub local: bool,
    /// Label-level contracts: `[pre: ...] [post: ...]` on the label line.
    pub contracts: Vec<BadContract>,
    pub body: Vec<BadBodyItem>,
    /// ABI registers the recipe's parameters live in (leaf recipes that
    /// bind params directly to argument registers). The allocator must
    /// not assign a virtual there.
    pub reserved_regs: Vec<String>,
    /// True when the symbolic lowering pass produced this body. The
    /// W-tier raw-register analysis is skipped: the allocator already
    /// handled register lifetimes (call staging is ABI-correct).
    pub symbolic: bool,
    pub span: Span,
}

/// One item inside a label body: an instruction, an intermediate local
/// label (`.loop:` between instructions), or an anonymous branch site.
#[derive(Debug, Clone)]
pub enum BadBodyItem {
    Instr(BadInstr),
    Local(BadLocal),
    /// `site … end site` — an inline target dispatch (2026-10-01,
    /// plan `2026-10-01-bad-site-blocks.md`): exactly one row lowers per
    /// family — the matching `target =>` row, else the default row. The
    /// replacement for the retired attached-exception syntax.
    Site(BadSite),
    /// `let name[: Type] = expr;` — a symbolic value binding.
    Let(BadLet),
    /// `name = expr;` / `name += expr;` — assignment or compound
    /// assignment to a symbolic value.
    Assign(BadAssign),
    /// `when cond { … }` / `when cond: stmt` — one-way guard. `.bad` has
    /// no `else`.
    When(BadWhen),
    /// `loop { … }` — unbounded loop.
    Loop(BadLoop),
    /// `while cond { … }` — guarded loop.
    While(BadWhile),
    /// `break` — exit the innermost structured loop.
    Break(Span),
    /// `continue` — next iteration of the innermost structured loop.
    Continue(Span),
    /// `name(args);` / `call name(args);` — a call statement (engine verb,
    /// defn, or `fn`).
    CallStmt {
        text: String,
        span: Span,
    },
    /// `return;` / `return expr;` — only legal inside a `call defn`.
    Return {
        value: Option<String>,
        span: Span,
    },
    /// `raw [clobbers rN, ...] { … }` — verbatim physical instructions
    /// inside a symbolic body. The clobber list is the boundary contract.
    RawRegion {
        text: String,
        clobbers: Vec<String>,
        span: Span,
    },
}

/// `fn name(params) -> Ret { … }` — a callable function.
#[derive(Debug, Clone)]
pub struct BadFn {
    pub name: String,
    pub params: Vec<BadFnParam>,
    pub ret: Option<String>,
    pub body: Vec<BadBodyItem>,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub struct BadFnParam {
    pub name: String,
    pub ty: String,
}

/// `let name[: Type] = expr;` — the value text is parsed by the shared
/// Briev expression parser during symbolic lowering.
#[derive(Debug, Clone)]
pub struct BadLet {
    pub name: String,
    pub ty: Option<String>,
    pub value: String,
    pub span: Span,
}

/// `name = expr;` or `name += expr;` (`op` is empty for plain `=`,
/// otherwise the compound operator without the `=`).
#[derive(Debug, Clone)]
pub struct BadAssign {
    pub name: String,
    pub op: String,
    pub value: String,
    pub span: Span,
}

/// `when cond { … }` — no else branch by design.
#[derive(Debug, Clone)]
pub struct BadWhen {
    pub cond: String,
    pub then: Vec<BadBodyItem>,
    pub span: Span,
}

/// `loop { … }`.
#[derive(Debug, Clone)]
pub struct BadLoop {
    pub body: Vec<BadBodyItem>,
    pub span: Span,
}

/// `while cond { … }`.
#[derive(Debug, Clone)]
pub struct BadWhile {
    pub cond: String,
    pub body: Vec<BadBodyItem>,
    pub span: Span,
}

/// A local label definition inside a label body: `.loop:`.
#[derive(Debug, Clone)]
pub struct BadLocal {
    /// Name WITHOUT the leading dot.
    pub name: String,
    pub span: Span,
}

/// `alias result = r0` — pure source sugar, resolved before register
/// mapping; aliases never reach the backend.
#[derive(Debug, Clone)]
pub struct BadAlias {
    pub name: String,
    pub register: String,
    pub span: Span,
}

/// `declarations { name: rN; extern fn …; extern data …; stack N; … }`
/// — file-scoped pins plus the explicit boundary declarations.
#[derive(Debug, Clone)]
pub struct BadDeclarations {
    pub pins: Vec<(String, String)>,
    /// `extern fn name(params) -> Ret;` — a raw label / external symbol
    /// declared as a C-ABI call target with a typed signature. `call
    /// name(args)` then stages arguments per the ABI and emits `call`.
    pub extern_fns: Vec<BadExternFn>,
    /// `extern data name;` — an external data symbol, so `addr(name)` and
    /// a bare data-label reference resolve to its address.
    pub extern_data: Vec<String>,
    /// `stack N;` — reserve an N-byte stack in `.bss` and define
    /// `__bad_stack` (base) plus `__bad_stack_top` (base + N). The author
    /// still sets `sp` explicitly (`addr sp, __bad_stack_top`).
    pub stack: Option<BadStack>,
    pub span: Span,
}

/// `extern fn name(params) -> Ret;` inside `declarations { }`.
#[derive(Debug, Clone)]
pub struct BadExternFn {
    pub name: String,
    pub params: Vec<BadFnParam>,
    pub ret: Option<String>,
    pub span: Span,
}

/// `stack N;` inside `declarations { }`.
#[derive(Debug, Clone)]
pub struct BadStack {
    pub size: i64,
    pub span: Span,
}

/// The shape of a defn (plan §Grammar: two shapes, both line-oriented).
#[derive(Debug, Clone)]
pub enum BadDefnShape {
    /// Universal body lines (+ optional per-instruction exceptions). The
    /// body IS the default; no `default =>` row present. Local labels
    /// (`.name:`) are legal — every expansion hygienically renames them.
    Sequence(Vec<BadBodyItem>),
    /// Pure target table: `default? => instr; instr` rows. A `default`
    /// row must use universal core syntax; a target row replaces the
    /// whole defn on match.
    Branch(Vec<BadBranch>),
}

/// `defn store_pair a, addr` — inlined as-is at every call site.
#[derive(Debug, Clone)]
pub struct BadDefn {
    pub name: String,
    pub params: Vec<String>,
    pub shape: BadDefnShape,
    pub span: Span,
}

/// One instruction line.
#[derive(Debug, Clone)]
pub struct BadInstr {
    pub mnemonic: String,
    pub operands: Vec<BadOperand>,
    /// Inline contract (`[sp % 16 == 0]`) written BEFORE this instruction.
    pub contract: Option<BadContract>,
    /// The `^` / `^^` / `^^^` acknowledge prefix, if written. Silences the
    /// W-tier probable-error warnings for this line; `^^^` also overrides
    /// predicted errors. Recorded, never silent.
    pub ack: Option<Ack>,
    pub span: Span,
}

/// The acknowledge modifier — a `^` / `^^` / `^^^` prefix on an
/// instruction line. Scope by caret count; the keyword tail (`^ack`,
/// future `^seq`, `^vol`, …) is the future-expansion slot — the grammar
/// is open after `^`, never a naive one-character lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AckScope {
    /// `^` — this instruction.
    Instr,
    /// `^^` — the whole `;`-separated line.
    Line,
    /// `^^^` — full authority: overrides predicted errors too.
    Override,
}

/// A parsed ack prefix: scope + optional named warnings (`W1`, `W2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ack {
    pub scope: AckScope,
    /// Explicit warning names (`W1`). Empty = acknowledge all.
    pub warnings: Vec<String>,
    pub span: Span,
}

/// A `target => body` row. In a site or a branch defn, the body is
/// target-owned assembly (the mnemonic need not be core ISA); the
/// `default` row re-enters the core pipeline. `target == "default"` with
/// `is_default` marks the universal row.
#[derive(Debug, Clone)]
pub struct BadBranch {
    pub target: String,
    pub is_default: bool,
    pub body: Vec<BadInstr>,
    pub span: Span,
}

/// `site … end site` (2026-10-01, plan
/// `2026-10-01-bad-site-blocks.md`) — an anonymous branch site: the
/// branch-defn switch without the defn ceremony. Rows dispatch by
/// target header in any order; leading bare instruction lines (before
/// any header) are the default row, `default =>` is the explicit
/// spelling. Exactly one row lowers per family — the matching target
/// row, else the default; neither = a loud capability error naming the
/// family and the available targets. This replaces the retired
/// attached-exception syntax (`target =>` after an instruction), whose
/// backwards attachment read as unrelated lines and silently stacked
/// same-target rows on one anchor.
#[derive(Debug, Clone)]
pub struct BadSite {
    pub rows: Vec<BadBranch>,
    pub span: Span,
}

impl BadSite {
    pub fn selected_row(&self, family: &str) -> Option<&BadBranch> {
        self.rows
            .iter()
            .find(|row| row.target == family)
            .or_else(|| self.rows.iter().find(|row| row.is_default))
    }
}

/// An operand token. `42` / `-42` are immediates; identifier-shaped
/// tokens (r0, sp, msg, _start, defn params) are Names resolved at
/// lowering: params first (defn scope), then the register table, else
/// label/symbol. Anything with arithmetic shape (`addr + 8`, `MAX * 4`)
/// is an Expr — evaluated at lowering through the comptime pass
/// (`.const` table + defn-param immediates).
#[derive(Debug, Clone, PartialEq)]
pub enum BadOperand {
    Int(i64),
    /// Float literal (`1.5`, `3.14e-2`) — original text kept for
    /// literal-form targets (aarch64 `ldr =1.5`); pool targets key on
    /// the parsed value's bits.
    Float(String),
    Name(String),
    Expr(String),
}

/// Contract predicates (MVP grammar — chained compare on a register term,
/// plus the two special predicates). `[sp % 16 == 0]` and `[r0 == 0]` are
/// `Compare` chains evaluated left to right; `[r0 preserved]` /
/// `[r0 valid]` are the special forms.
#[derive(Debug, Clone)]
pub enum BadContractPred {
    /// `[r0 preserved]` — proven via callee-saved status or verified
    /// push/pop pairing.
    Preserved(String),
    /// `[r0 valid]` — register is mapped on the target (full pointer
    /// proofs deferred; documented in bad-dialect.md).
    Valid(String),
    /// `[sp % 16 == 0]`, `[r0 == 0]` — left-to-right op chain.
    Compare {
        lhs: String,
        ops: Vec<(BadCmpOp, i64)>,
    },
    /// `[frame: 32]` — the body keeps sp within 32 bytes, restores it
    /// exactly, and holds 16-alignment at every call. Label-level only.
    Frame(i64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadCmpOp {
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    Mod,
}

/// One `[...]` contract (label-level or inline): a conjunction of preds.
#[derive(Debug, Clone)]
pub struct BadContract {
    pub preds: Vec<BadContractPred>,
    pub span: Span,
}
