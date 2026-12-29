// ── Top-Level Declaration AST Definitions ──────────────────────────────
// 2026-07-12: Phase 0.2 — New architecture top-level types.
// No InopDeclaration — removed in 2026-07-22 Ship of Theseus cleanup.
// Added Export struct. 2026-08-01 (Phase 2): Contract.is_entry removed — the
// [#] entry-point marker is replaced by the entry!/args! macros (Phase 3).
//
// 2026-07-13: Added backend-compat types (TriggerDeclaration, ForeignSignature,
// EnumDefinition, etc.) and expanded TopLevel variants so that legacy backend
// code (mod.rs, dispatch.rs, circt.rs, verilog.rs, c.rs) can still pattern-match.
// These will be migrated to the new AST types as each backend is rewritten.

use crate::ast::{BitRange, DerivationBlock, Expr, Formatting, PropertyValue, Type};
use crate::span::Span;
use std::collections::HashMap;
use std::path::PathBuf;

// ── TopLevel ───────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub enum TopLevel {
    Definition(Definition),
    /// 2026-08-12 (Iterable protocol, op-as-member): a behavioral member whose
    /// name IS a disclosed operator (`op Count() -> Int { … }` inside an
    /// obj/type body). Defn-shaped: params, optional return, body. The
    /// operator identity is the `name`; the compiler resolves operators by
    /// this member, never by a binding RHS or a bare member-name string.
    /// Replaces the `op X: member(#Y)` binding form (SPEC §15.2).
    TypeDefOperator(Definition),
    Transaction(Transaction),
    /// 2026-09-21 (E7, design record D4): a source-pin current budget —
    /// `budget u1.out <= 250mA;`. One comparison expression; analysis
    /// destructures it (pin path vs current literal, either order) and
    /// checks the pin's net derived draw against the limit.
    Budget(BudgetDecl),
    /// 2026-09-22 (plan 2026-09-22-electronics-participation-and-when-law,
    /// Slice B): a part excluded from the BOM but whose board is verified in
    /// BOTH states — `unpop c_dnp;`. Present = the part conducts as its type
    /// declares; absent = its pins are open (Nc-exempt from dangling). The
    /// compiler enumerates the 2^n state space up to a bound and refuses
    /// beyond it. "The only reason to declare absence is to pin the claim
    /// that the board holds either way."
    Unpop(ParticipationDecl),
    /// 2026-09-22 (Slice B): an acknowledged intentional short —
    /// `shortcircuit unpop wire: Wire;` suppresses the shorted-supply error
    /// for that part's present state. On a populated part it is a warning
    /// with a suggest-`unpop` hint.
    ShortCircuit(ParticipationDecl),
    /// 2026-09-22 (Slice C, plan 2026-09-22-electronics-participation-and-
    /// when-law.md): the static `hold` law at TOP LEVEL — `hold G { F₁;
    /// …; Fₙ }` declares `G ⟹ F₁ ∧ … ∧ Fₙ`, and the compiler must make it
    /// so. The meaning is decided by position: in a defn/node/txn, `when`
    /// stays guarded/reactive behavior (Statement::Guarded); at top level,
    /// in an obj, or in a type, it is a static forced fact — the compiler
    /// propagates the consequence and errors if anything contradicts an
    /// in-force fact under a satisfiable guard. "Make it so" is propagate +
    /// verify, never synthesis (the solver adds no parts).
    HoldLaw(HoldLawDecl),
    /// 2026-11-10: test declaration (SPEC §8.11).
    TestBlock(TestBlock),
    Cell(CellDef),
    Import(Import),
    Export(Export),
    Trigger(Trigger),
    /// 2026-12-09 (W1, plan 2026-12-09-hardware-closure-and-allocation.md):
    /// An MMIO register file. `device name @ 0xADDR { field: Type rw/ro/wo;
    /// … };` Each field has a *declared* read/write semantic; reads/writes
    /// of fields emit `VolatileLoad#`/`VolatileStore#` at the derived offset.
    Device(DeviceDecl),
    // ── Backend-compat variants (old AST) ─────────────────────────────
    Constant(Constant),
    ForeignBinding(ForeignBinding),
    Obj(StructDefinition),
    Enum(EnumDefinition),
    TriggerBinding {
        name: String,
        ty: Option<Type>,
        instance: Expr,
        port: String,
        modifiers: Vec<Annotation>,
    },
    StateDecl(StateDecl),
    Signature(Signature),
    LinkDependency(LinkDependency),
    ResourceDecl(ResourceDeclaration),
    /// Static struct: `struct Name { field: Type; }`. Fixed-layout, C-compatible.
    /// 2026-07-24: Pure data, no methods. Offsets computed from platform ABI.
    StaticStruct(StructDef),
    TypeDef(Box<TypeDef>),
    Codec(CodecDeclaration),
    Assertion {
        pre: Expr,
        chain: Vec<String>,
    },
    Fuzzed {
        item: Box<TopLevel>,
        cases: Vec<FuzzCase>,
    },
    Statement(Box<Statement>),
    // 2026-07-15: $(Stage) compile-time metaprogramming block
    StageBlock(StageBlock),
    /// $defn name(params) -> Type { body } — compile-time-only definition.
    /// 2026-07-23: Top-level item, extracted before codegen.
    CompileTimeDefn(Definition),
    /// $txn name(params) [pre][post] -> Type { body } — compile-time-only tx.
    /// 2026-07-23: Convergent loop with pre/post, top-level before codegen.
    CompileTimeTxn(Transaction),
    /// 2026-07-29: Inline assembly function declaration (DEPRECATED — use BadFn).
    AsmFn(AsmFn),
    /// 2026-09-21: bad assembly function — `bad name(params) -> Ret [pre][post] { body }`.
    /// Body is real .bad grammar compiled per-target through the bad backend.
    BadFn(BadFn),
    /// 2026-09-06 (plan 2026-09-06-isr-handlers-and-sections.md): interrupt
    /// service routine declaration —
    /// `isr[<mechanism>] handler @ (literal | Name): name(params) { body };`
    /// The mechanism (explicit or from the target profile) owns the vector
    /// table layout; the compiler emits the calling convention and derives
    /// the table from the declared handler set.
    IsrHandler(IsrHandler),
    RenderBlock(RenderBlock),
    /// 2026-09-23 (fab plan): the physical-layout section — board outline
    /// + pinned part placements; everything unplaced flows to the
    /// auto-placer.
    FabBlock(FabBlock),
    Stylesheet(String),
    SvgComponent {
        name: String,
        content: String,
    },
    SyncGroup {
        domains: Vec<String>,
        item: Box<TopLevel>,
    },
    Cfg(CfgGuard),
    // 2026-07-23: Protocol variant declaration: proto name: #Category { ... }
    ProtocolDef(ProtocolDef),
    /// 2026-08-05 (Phase 4): `trait Name<T> { ... }` — reusable behavioral
    /// requirements/defaults (SPEC §8.6). No storage or target meaning.
    Trait(TraitDef),
    /// 2026-08-05 (Phase 4): `impl Name<T> { ... }` — inherent behavior for
    /// data-only declarations (struct/enum/imported shape) (SPEC §8.8).
    Impl(ImplDef),
    /// $let name = expr; — compile-time mutable variable.
    /// 2026-07-25: Persists across stage blocks, removed before codegen.
    CompileTimeLet(String, Expr),
    /// $const name = expr; — compile-time immutable constant.
    /// 2026-07-25: Same lifetime, error on reassignment.
    CompileTimeConst(String, Expr),
    /// 2026-11-08 (attr plan): module-level `attr key: value;` metadata.
    /// A shortcut for attaching metadata to the script (SPEC §8.9); consumed
    /// by backends and plugins via AnalysisResults.module_metadata.
    /// Multiple consecutive top-level `attr` bindings merge (last wins per key).
    ModuleMetadata(HashMap<String, PropertyValue>),
    /// 2026-08-09: `init` — runtime-seeded invariant (SPEC §8.1). Set exactly
    /// once before `beginprogram`/any transition fires; provably immutable
    /// thereafter. Optionally declares an expected value set.
    Init(InitDecl),
    /// 2026-09-27 (E2): a constant data table — `data name: Type[dims] =
    /// [ cells ];`. A compile-time named binding of integer cells in row-major
    /// order, usable in instance `value`/`package` positions by index.
    Data(DataTable),
    /// 2026-09-30 (gpu-syntax-decision-record D30): the single top-of-file
    /// `### … ###` module-config block, held as its raw `.dbvl`-style text.
    /// config_tuning parses it with the config grammar and applies it with
    /// block > `--config-dir` > built-in precedence (D30); unknown keys are
    /// errors there, so the AST stays grammar-agnostic.
    ModuleConfig(ModuleConfig),
}

/// 2026-09-30 (D30): the raw text between the `###` fences. A single block
/// per file, first item only (enforced by the parser).
#[derive(Debug, Clone)]
pub struct ModuleConfig {
    pub source: String,
}

/// 2026-09-27 (E2, design record D1): a named constant data table. `dims` is
/// the declared per-row shape (1-D: one length; N-D: chained lengths);
/// `cells` is the row-major cell list (declaration order — the determinism
/// rule). Cells are integer literals for the first class.
#[derive(Debug, Clone)]
pub struct DataTable {
    pub name: String,
    /// The declared type as parsed — `Int[2][2]` (a Vector of the cell
    /// type). The typechecker binds the table name at this type so an
    /// indexed field (`value: w[i][j]`) infers the cell type; resolution
    /// to a literal cell is analysis's job.
    pub ty: Type,
    /// Declared dimensions (1-D: `[8]`; 2-D: `[16][8]`; …), in declaration
    /// order — the same extents as `ty`. `cells.len()` must equal the
    /// product of `dims`.
    pub dims: Vec<u64>,
    /// Row-major cell list, declaration order.
    pub cells: Vec<i64>,
    pub span: Option<Span>,
}

// ── InitDecl ──────────────────────────────────────────────────────────

/// 2026-08-09: `init name: [bound_set] Type = expr` — a runtime-seeded
/// invariant. The bound set declares the value is *one of* `[a | b | c]`
/// (finite proof domain for capacity / bounded loops / lifetime proofs).
#[derive(Debug, Clone)]
pub struct InitDecl {
    pub name: String,
    /// Expected value set; `None` means unbounded.
    pub bound: Option<BoundSpec>,
    pub ty: Type,
    /// `= expr` seeding form (expr/no body), or body form (no value).
    pub value: Option<Expr>,
    pub body: Vec<Statement>,
    pub span: Option<Span>,
    /// 2026-07-24: Doc comment text (/// or /** */).
    pub doc: Option<String>,
}

/// Expected-value declaration for an `init`: a bounded set of single values,
/// ranges, and discrete unions, e.g. `[64 | lo..hi]` or `[16 | 32 | 64]`.
/// The set gives the compiler a finite proof domain over expected values.
#[derive(Debug, Clone, PartialEq)]
pub enum BoundSpec {
    /// A single expected value.
    Single(BoundTerm),
    /// A range of expected values `lo..hi` (inclusive).
    Range(BoundTerm, BoundTerm),
    /// A discrete union of options `[a | b | c]` (values and ranges may mix).
    Choice(Vec<BoundSpec>),
}

/// A bound term: a numeric literal or a reference to another symbol whose
/// value the compiler resolves (e.g. another `init`'s seeded value).
#[derive(Debug, Clone, PartialEq)]
pub enum BoundTerm {
    Lit(i64),
    Ref(String),
}

// ── Variadic parameter ────────────────────────────────────────────────

/// 2026-10-13 (typed variadic defn/txn plan): the final `...name: T[bound]`
/// rest parameter on a `defn`/`txn`/`$defn`/`$txn`. `element_type` is the
/// homogeneous element type — a VALUE type on a runtime `defn`/`txn`
/// (static-arity specialization, SPEC §9.1 2026-10-13) or `Expr` on a
/// compile-time composite (§18.2). `min`/`max` are the arity bounds
/// (0 ≤ count ≤ max; default min = 0, default max = 16, hard ceiling 64).
/// A composite rest ignores the bounds (its `...` is unbounded by design).
// 2026-12-10: PartialEq added so `Definition` (and through it `Statement`) can
// DERIVE its equality. A hand-written `Statement` PartialEq with a `_ => false`
// catch-all is not compiler-checked for new variants; `Wait` and `Expect` both
// silently fell through it (see plans/2026-12-10-w6-wait-gate-and-statement-equality.md).
#[derive(Debug, Clone, PartialEq)]
pub struct VariadicParam {
    pub name: String,
    pub element_type: Type,
    pub min: usize,
    pub max: Option<usize>,
}

// ── Definition ─────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct Definition {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub parameters: Vec<(String, Type)>,
    pub output_type: Option<OutputType>,
    pub outputs: Vec<Type>,
    pub contract: Contract,
    pub body: Vec<Statement>,
    pub metadata: HashMap<String, PropertyValue>,
    pub derivation: Option<DerivationBlock>,
    pub modifiers: Vec<Annotation>,
    pub annotations: Vec<TypeBinding>,
    pub span: Option<Span>,
    /// 2026-09-22 (unified-metaprogramming plan): the final `...name` rest
    /// parameter (TypeScript-style) on a compile-time `$defn`/`$txn`. Binds
    /// ALL trailing call-site arguments as a compile-time list — the
    /// sanctioned compile-time iteration channel (a `foreach` over it unrolls
    /// at expansion). `None` = not variadic.
    /// 2026-10-13 (typed variadic defn/txn plan): widened from
    /// `Option<String>` to `Option<VariadicParam>` — runtime `defn`/`txn`
    /// now carry a TYPED rest (`...xs: Int[<=8]`) specialized per call-site
    /// arity before typecheck; composites keep the unbounded `Expr` rest
    /// (the element type distinguishes the two, SPEC §9.1 + §18.2).
    pub variadic_param: Option<VariadicParam>,
    /// 2026-07-24: Doc comment text (/// or /** */), without the /// prefix.
    pub doc: Option<String>,
}

// ── Transaction ────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct Transaction {
    pub name: String,
    pub is_reactive: bool,
    pub is_async: bool,
    pub type_params: Vec<TypeParam>,
    pub parameters: Vec<(String, Type)>,
    pub output_type: Option<OutputType>,
    pub outputs: Vec<Type>,
    pub contract: Contract,
    pub body: Vec<Statement>,
    pub metadata: HashMap<String, PropertyValue>,
    pub derivation: Option<DerivationBlock>,
    pub modifiers: Vec<Annotation>,
    pub span: Option<Span>,
    /// 2026-10-13 (typed variadic defn/txn plan): the final `...name: T[bound]`
    /// rest parameter on a `txn` — same rule as `defn` (SPEC §9.3):
    /// specialized per call-site arity, reactor analyzes each
    /// specialization as an ordinary transaction.
    pub variadic_param: Option<VariadicParam>,
    /// 2026-07-24: Doc comment text.
    pub doc: Option<String>,
}

// ── Contract ───────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct Contract {
    pub pre_condition: Expr,
    pub post_condition: Expr,
    pub watchdog: Option<WatchdogSpec>,
    pub span: Option<Span>,
    /// 2026-07-31: Whether the contract was written explicitly in source.
    /// A defn/txn with no brackets has a default `[true][true]` — that is NOT
    /// a tautology; only an explicit `[true][true]` is rejected at proof time.
    pub explicit: bool,
    /// 2026-08-27: Whether the postcondition is taken on authority instead of
    /// proof (SPEC §10.1). The pre is still proven; the post remains visible
    /// and usable to callers; only the author's own discharge is skipped.
    pub post_authority: bool,
}

impl Contract {
    pub fn new(pre: Expr, post: Expr) -> Self {
        Contract {
            pre_condition: pre,
            post_condition: post,
            watchdog: None,
            span: None,
            explicit: false,
            post_authority: false,
        }
    }

    /// A contract the prover is expected to discharge.
    ///
    /// [`Contract::new`] leaves `explicit` false, marking a generated default
    /// rather than a proposition, and `verify_bodies` skips those. A tool that
    /// builds AST nodes directly is stating a real contract, so this sets it.
    pub fn proven(pre: Expr, post: Expr) -> Self {
        Contract {
            explicit: true,
            ..Contract::new(pre, post)
        }
    }
}

impl Definition {
    /// A `defn` with only the fields the prover reads filled in.
    ///
    /// Creates an untyped mathematical word-model declaration. Source callers
    /// must retain parameter/result/local types and supply a resolved scalar
    /// model to `verify_bodies_with_types`; type erasure is not source assurance.
    pub fn prover_defn(name: impl Into<String>, contract: Contract, body: Vec<Statement>) -> Self {
        Definition {
            name: name.into(),
            type_params: Vec::new(),
            parameters: Vec::new(),
            output_type: None,
            outputs: Vec::new(),
            contract,
            body,
            metadata: std::collections::HashMap::new(),
            derivation: None,
            modifiers: Vec::new(),
            annotations: Vec::new(),
            span: None,
            variadic_param: None,
            doc: None,
        }
    }
}

// ── Export ─────────────────────────────────────────────────────────────

/// export defn — wraps a definition for library-mode export.
#[derive(Debug, Clone)]
pub struct Export {
    pub inner: Box<TopLevel>,
    pub export_name: Option<String>,
}

// ── Cell ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct CellDef {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub parameters: Vec<(String, Type)>,
    pub output_type: Option<OutputType>,
    pub fields: Vec<(String, crate::ast::types::Type)>,
    pub transactions: Vec<Transaction>,
    pub definitions: Vec<Definition>,
    pub internal_triggers: Vec<Trigger>,
    pub is_persistent: bool,
    pub metadata: HashMap<String, PropertyValue>,
    pub span: Option<Span>,
    /// 2026-08-22 (Phase 7b, SPEC §9.6): declared ports — same grammar as
    /// obj headers; the ONLY externally visible names (sealing).
    pub ports_in: Vec<(String, crate::ast::types::Type)>,
    pub ports_out: Vec<(String, crate::ast::types::Type)>,
    /// 2026-09-11 (fundamentals doctrine, B3): Electronics property clauses —
    /// uniform on every declaration form (D1: forms are syntax). Pins are
    /// electrical nodes; reference is the schematic designator prefix
    /// (mandatory when pins exist). The voltage/power envelope lives in the
    /// type-level `spec Tolerance`/`spec Rating` metadata (2026-09-24
    /// quantities Phase 2 — the `tolerance`/`rating` clauses are retired).
    pub pins: Vec<PinDecl>,
    pub reference: Option<String>,
    /// 2026-08-27 (cbv-HW plan Slice A): set on `extern Name(ports) -> outs
    /// from "path";` declarations — the cell's DEFINITION lives in the
    /// referenced HDL source; CIRCT emits an `hw.module.extern` blackbox,
    /// other targets reject the construct (software binaries have no RTL
    /// linkage).
    pub extern_source: Option<String>,
    /// 2026-07-24: Doc comment text.
    pub doc: Option<String>,
}

// ── Statement ──────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub enum Statement {
    /// let name: Type = expr;
    Let {
        name: String,
        names: Vec<String>,
        ty: Option<Type>,
        expr: Option<Expr>,
        modifiers: Vec<Annotation>,
    },
    /// dest = expr;
    Assign(Expr, Expr),
    /// 2026-08-01 (Phase 3): the arrow — `dest <- value;` (copy into lhs),
    /// `dest ~<- value;` (copy into lhs then destroy/remove the rhs — the
    /// destructive extract), and `<- value;` / `~<- value;` discards (target
    /// None). The dispatch finds the collection by the op binding on each side
    /// (InsertAt on the lhs = insert; ExtractFrom/CopyFrom on the rhs = read
    /// or destructive extract) — the old `&` fake-pointer marker is removed.
    ArrowAssign {
        target: Option<Box<Expr>>,
        value: Box<Expr>,
        consume: bool,
    },
    /// term; or term expr;
    Term(Option<Expr>),
    /// 2026-10-16 (tails plan §2): a defn-body tail — the final bare
    /// expression of a defn body (no `;`), the block's implicit value. An
    /// UNCONDITIONAL value return — NOT P-gated (distinct from
    /// `Term(Some)`, which is P-gated in txn/node bodies; a tail must not
    /// be). Parser sugar only: never user-spelled, no keyword. Produced
    /// exclusively by the defn-body parser (match-arm block tails ride the
    /// existing Expr::Block trailing-statement value machinery).
    Tail(Expr),
    /// 2026-08-17 (foreach break): `break;` — exit the innermost enclosing
    /// `foreach` immediately (search-until-found early exit). Valid only
    /// lexically inside a `foreach` body. `foreach` stays exhaustive by
    /// default; `break` is an exit FORM of it — NOT a for/while/loop keyword.
    Break,
    /// 2026-08-13 (layout-keywords plan Phase 4): `trap;` — hardware abort
    /// (SPEC §8.8). Compiles to `call void @llvm.trap(); unreachable`, a
    /// never-type in the typechecker, and an abort diagnostic in the
    /// reference interpreter. Valid as a statement, a guarded body, and a
    /// match-arm value.
    Trap,
    /// 2026-09-06 (halt slice): `halt;` — the bare-metal stop, trap's
    /// deliberate sibling (SPEC §8.8.2). Never-type: control flow past it
    /// is dead. The backend emits a wfi spin loop on ARM/RISC-V target
    /// triples (the halt survives spurious wakeups) and the trap abort
    /// elsewhere; the reference interpreter reports the stop
    /// (RuntimeError::Halt). Where trap aborts because something is wrong,
    /// halt stops because the work is done.
    Halt,
    /// 2026-08-22 (spec-conformance Phase 8, SPEC §12.2): `yield;` — a
    /// cooperative cancellation point. No-op in the eager reference
    /// scheduler; grows into the concurrent scheduler's suspension point.
    /// Legal in any function body; advisory warning when never spawned.
    /// 2026-08-23 (merge note): main added this variant independently while
    /// backend-foundation carried an identical fix-forward for the same
    /// red-tree gap (9f0b205a) — reconciled to ONE variant here.
    Yield,
    /// 2026-08-23 (SPEC §10.x): `check <expr>;` — liveness check.
    /// Compile-time proven/rejected, or runtime assertion for unprovable loops.
    /// After a successful check, the solver records expr as a known fact.
    Check(Expr),
    /// endprogram; or endprogram code; — process boundary (replaces term!).
    /// 2026-08-05 (Phase 3): the interpreter signals program termination; true
    /// process-exit codegen is staged (SPEC §11.5).
    EndProgram(Option<Expr>),
    /// when condition { body } or [condition] stmt;
    Guarded(Expr, Vec<Statement>),
    /// [condition]; — convergence gate (static assertion, re-convergence point)
    Gate(Expr),
    /// 2026-12-09 (W6, plan 2026-12-09-hardware-closure-and-allocation.md):
    /// `wait <e>;` — a timing gate. Blocks execution until the condition is
    /// true. Desugars to a reactive node precondition `[e]`.
    Wait(Expr),
    /// expr;
    Expression(Expr),
    /// 2026-11-10 (SPEC §8.11): `expect <bool>;` — a test assertion. Only
    /// legal inside a `test` body; typechecks to Bool and never emits.
    Expect(Expr),
    /// { ... }
    Block(Vec<Statement>),
    /// key <~ value;
    MetadataAssignment(String, PropertyValue),
    /// escape expr;
    Rollback(Option<Expr>),
    /// 2026-08-01 (Phase 5): `free x;` — a VERIFIED lifetime hint: the backing
    /// of the local/field `x` is freed here; a later read of `x` is a compile
    /// error. The scheduler excludes a manually-freed field from its auto-free.
    FreeHint(String),
    /// 2026-08-01 (Phase 5): `keep x;` — a SUPPRESS hint: the scheduler must
    /// NOT auto-free `x` (it escapes or is freed elsewhere). A `keep` on a
    /// field the scheduler would not free anyway is redundant (a warning).
    KeepHint(String),
    /// foreach(item in list) { ... }
    Foreach {
        item: String,
        list: Box<Expr>,
        body: Vec<Statement>,
        /// 2026-11-08 (seq-loop decision): statement-level modifiers.
        /// Currently only `seq`: the declared iteration order is part of the
        /// observable semantics — no reordering/overlap/parallelization.
        modifiers: Vec<Annotation>,
    },
    /// trg name @ instance; — whole-target form (the .port is removed).
    TrgBinding { name: String, instance: Expr },
    /// asm "instruction" { clobbers }
    InlineAsm {
        asm_string: String,
        clobbers: Vec<String>,
        span: Option<Span>,
    },
    /// sync { ... }
    SyncBlock(Vec<Statement>),
    /// 2026-08-09 (Phase 10): `defer { ... }` — cleanup registered for the
    /// current transaction/reactive firing; runs LIFO on `term`, `rollback`,
    /// and `endprogram`. Replaces the legacy `#on_exit` (SPEC §11).
    Defer(Vec<Statement>),
    /// 2026-08-09 (Phase 10): `mutex { ... }` — a serial section (replaces
    /// the legacy `sync {}`). Members execute without interleaving.
    Mutex(Vec<Statement>),
    /// $defn name(params) -> Type { body } — compile-time-only definition.
    /// 2026-07-23: Only valid inside $(Stage) blocks. Body can call $ intrinsics.
    InlineDefn(Definition),
    /// match expr { pattern => body; ... }; — compile-time match.
    /// 2026-07-24: Added for clean $defn branching (replaces when chains).
    Match {
        expr: Box<Expr>,
        arms: Vec<StmtMatchArm>,
    },
    /// 2026-09-22 (D16 p3b): author-expressed disconnection — `open a.pin,
    /// b.pin;`. The two pins would interact if connected, but the wire is
    /// open; analyse as such. A negative constraint the compiler can never
    /// infer from the positive wiring closure.
    Open(Box<Expr>, Box<Expr>),
}

/// 2026-07-24: A single arm in a statement-level match. 2026-08-22
/// (spec-conformance plan Phase 4a): unified onto the rich expression-match
/// pattern grammar (`ast::expr::Pattern`) — one grammar, both forms (DRY).
/// `patterns` holds the `|`-separated alternatives (`0x30 | 0x31 => …`);
/// first match wins. Statement arms take block bodies.
#[derive(Debug, Clone, PartialEq)]
pub struct StmtMatchArm {
    pub patterns: Vec<crate::ast::expr::Pattern>,
    pub body: Vec<Statement>,
}

// ── Supporting Types ───────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
pub struct TypeParam {
    pub name: String,
    pub bound: Option<Type>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OutputType {
    Single(Type),
    Union(Vec<OutputType>),
    Tuple(Vec<OutputType>),
    Array(Box<OutputType>),
    Named(String, Box<OutputType>),
}

impl OutputType {
    pub fn single(ty: Type) -> Self {
        OutputType::Single(ty)
    }

    pub fn all_types(&self) -> Vec<Type> {
        match self {
            OutputType::Single(ty) => vec![ty.clone()],
            OutputType::Union(types) | OutputType::Tuple(types) => {
                types.iter().flat_map(|t| t.all_types()).collect()
            }
            OutputType::Array(inner) => inner.all_types(),
            OutputType::Named(_, inner) => inner.all_types(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct WatchdogSpec {
    pub condition: Expr,
    pub is_required: bool,
    pub cycles_bound: Option<u64>,
    pub seconds_bound: Option<u64>,
    /// 2026-08-01 (D2): the `within N ms/seconds/minute` deadline in
    /// NANOSECONDS (10 ms = 10_000_000). Integer `seconds_bound` truncates
    /// sub-second deadlines to 0; the emission compares Now#() - start against
    /// this directly.
    pub deadline_ns: Option<u64>,
    pub is_proven: bool,
    pub retries: u64,
    pub fallback: Option<Box<Expr>>,
    /// 2026-08-01 (C1): `-> handler(val)` on-fire callback. The loop calls the
    /// handler with the last computed value on the fire path — never a
    /// reference to state that may be reset.
    pub on_fire: Option<WatchdogOnFire>,
}

/// The `-> handler(val)` on-fire callback of a watchdog.
#[derive(Debug, Clone, PartialEq)]
pub struct WatchdogOnFire {
    pub handler: String,
    /// 2026-08-01 (C2): the value passed to the handler — `val` in
    /// `-> handler(val)`. Names the field/let whose current value the loop
    /// passes on the fire path (the "last computed value"). None for
    /// `-> handler()` (no argument).
    pub arg: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SigModifier {
    Out,
    Inline,
    Export(Option<String>),
}

/// Whether an import path is a literal file path or a registry lookup.
#[derive(Debug, Clone, PartialEq)]
pub enum ImportKind {
    /// import "path" — file/project-anchored path
    Literal(String),
    /// import <name> — compiler registry lookup
    Registry(String),
}

#[derive(Debug, Clone)]
pub struct Import {
    pub kind: ImportKind,
    /// 2026-08-06 (Phase 11): (local_name, exported_name) pairs. A selective
    /// rename `import { Local: Exported }` binds the module's `Exported` name
    /// as `Local`; unrenamed symbols push `(name, name)`.
    pub symbols: Vec<(String, String)>,
    /// 2026-08-09 (Phase 11, Slice 2): a `:` module alias
    /// (`import collections: <std/collections>;`). A collision-resolving local
    /// TAG only — Briev inlines imports into one namespace with no
    /// module-qualified access operator, so the alias records provenance and
    /// lets two imports of the same exported name coexist (SPEC §7.2). Not a
    /// new access form.
    pub alias: Option<String>,
    pub span: Option<Span>,
}

impl Import {
    /// Get the path string regardless of import kind.
    /// For `Literal("path")` returns `"path"`.
    /// For `Registry("name")` returns `"name"` (without angle brackets).
    pub fn path(&self) -> &str {
        match &self.kind {
            ImportKind::Literal(p) => p.as_str(),
            ImportKind::Registry(n) => n.as_str(),
        }
    }

    /// Compatibility accessor — returns the same as `path()`.
    /// Allows existing code using `.module` to continue working
    /// after the field was renamed to `.kind`.
    pub fn module(&self) -> &str {
        self.path()
    }

    /// Create a new literal import with the given path.
    pub fn literal(path: impl Into<String>, symbols: Vec<(String, String)>) -> Self {
        Import {
            kind: ImportKind::Literal(path.into()),
            symbols,
            alias: None,
            span: None,
        }
    }

    /// Create a new registry import with the given name.
    pub fn registry(name: impl Into<String>, symbols: Vec<(String, String)>) -> Self {
        Import {
            kind: ImportKind::Registry(name.into()),
            symbols,
            alias: None,
            span: None,
        }
    }
}

/// A compile-time $(Stage) block.
/// The body is executed at compile time during the specified pipeline stage.
/// 2026-07-15: Phase 1b — Plugin architecture.
#[derive(Debug, Clone)]
pub struct StageBlock {
    pub stage: StageKind,
    pub priority: u32,
    pub body: Vec<Statement>,
    pub span: Option<Span>,
}

/// Pipeline stages at which compile-time plugins can run.
/// 2026-07-21: Expanded from 4 to 11 granular stages.
/// 2026-12-29: Ord represents callback order, independent of pass boundaries.
/// Portable milestones (SPEC §18.3) coexist with these compatibility targets:
///   PreLex        — Source$ (source text, mutable)
///   Parsed–Provenanced — AST (implicit, tree operations)
///   Generated–Optimized — Ir$ (text operations)
///   Linked        — Bin$ (binary path operations)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StageKind {
    /// Authored input before preprocessing.
    Source,
    /// Raw source text before lexing. Default: Source$.
    PreLex,
    /// Freshly parsed AST, imports not resolved. Default: AST.
    Parsed,
    /// All imports resolved and merged. Default: AST.
    Resolved,
    /// Type checking complete. Full TypeUniverse. Default: AST.
    Typed,
    /// Backend normalization applied. Default: AST.
    Normalized,
    /// Protocol round-trip verification done. Default: AST.
    Verified,
    /// Allocation strategies assigned. Default: AST.
    Allocated,
    /// Pointer provenance validated. Default: AST.
    Provenanced,
    /// Required checks succeeded for this revision and policy.
    Checked,
    /// Target implementation decisions are available.
    Realized,
    /// Backend IR generated (.ll, .mlir, .ts). Default: Ir$.
    Generated,
    /// Backend optimizations applied. Default: Ir$.
    Optimized,
    /// Final binary linked. Default: Bin$.
    Linked,
    /// The requested artifact was successfully produced.
    Produced,
}

impl StageKind {
    /// True if this stage operates on AST data (tree operations).
    pub fn is_ast_stage(&self) -> bool {
        matches!(
            self,
            StageKind::Parsed
                | StageKind::Resolved
                | StageKind::Typed
                | StageKind::Normalized
                | StageKind::Verified
                | StageKind::Allocated
                | StageKind::Provenanced
        )
    }

    /// True if this stage operates on IR text.
    pub fn is_ir_stage(&self) -> bool {
        matches!(self, StageKind::Generated | StageKind::Optimized)
    }
}

#[derive(Debug, Clone)]
pub struct Trigger {
    pub name: String,
    pub instance: Expr,
    pub span: Option<Span>,
}

/// 2026-12-09 (W1, plan 2026-12-09-hardware-closure-and-allocation.md):
/// An MMIO register file. `device name @ 0xADDR { field: Type rw/ro/wo; … };`
/// Each field has a *declared* read/write semantic; reads/writes of fields
/// emit `VolatileLoad#`/`VolatileStore#` at the derived offset (base + offset).
#[derive(Debug, Clone)]
pub struct DeviceDecl {
    pub name: String,
    pub base_address: u64,
    pub fields: Vec<DeviceField>,
    pub span: Option<Span>,
}

/// One field in a `DeviceDecl`. The access is *declared*, not guessed.
#[derive(Debug, Clone)]
pub struct DeviceField {
    pub name: String,
    pub ty: Type,
    pub access: DeviceAccess,
    pub offset: usize, // derived from field order
}

/// The declared read/write semantic for a device field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceAccess {
    ReadWrite, // rw
    ReadOnly,  // ro
    WriteOnly, // wo
}

#[derive(Debug, Clone, PartialEq)]
pub struct Annotation {
    pub name: String,
    pub value: Option<Expr>,
}

impl Annotation {
    /// Check if this annotation is speculative (#? prefix).
    pub fn speculative(&self) -> bool {
        self.name.starts_with('?')
    }

    /// Extract the string value from the annotation's value field.
    pub fn string_value(&self) -> Option<String> {
        self.value.as_ref().and_then(|v| {
            if let Expr::Quoted(bytes) = v {
                Some(String::from_utf8_lossy(bytes).to_string())
            } else {
                None
            }
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypeBinding {
    pub name: String,
    pub ty: Type,
    pub span: Option<Span>,
}

// ── Backend-Compat Types (old AST) ─────────────────────────────────────

#[derive(Debug, Clone)]
pub struct Constant {
    pub name: String,
    /// Whether the source supplied a type, so frontend resolution can infer
    /// from a compile-time value without replacing an explicit annotation.
    pub ty_explicit: bool,
    pub ty: Type,
    pub expr: Expr,
    /// 2026-09-06 (Phase 8, plan 2026-09-06-cpp-expressiveness.md): the
    /// linker section for the emitted global — `section(".rodata")
    /// const X: Int = 5;`. Placement is a declaration (where the bytes
    /// live), never a speed hint. None = the default section.
    pub section: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ResultType {
    Projection(Vec<Type>),
    TrueAssertion,
    VoidType,
}

impl ResultType {
    /// 2026-07-16: P5 — Get the first return type, if any.
    pub fn return_type(&self) -> Option<Type> {
        match self {
            ResultType::Projection(ts) => ts.first().cloned(),
            _ => None,
        }
    }

    /// 2026-10-07 (frgn void signature agreement): does this result declare
    /// `void` in LLVM? The frgn DECLARE loop (llvm/mod.rs) and every frgn
    /// CALL site (`emit_direct_frgn_call`, cast-lane `ExtCall`) must use
    /// this one predicate — `call i32 @f` against `declare void @f` is a
    /// funcref signature mismatch. Omission of a result (`frgn f(x: Int)`,
    /// no `->`) is void, as is an explicit `-> Void` projection.
    pub fn is_void(&self) -> bool {
        match self {
            ResultType::VoidType | ResultType::TrueAssertion => true,
            ResultType::Projection(ts) => {
                ts.is_empty() || ts.iter().any(|t| matches!(t, Type::Void))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum ForeignTarget {
    Native,
    Wasm,
    C,
    Python,
    Js,
    Swift,
    Go,
    Metropolitan,
}

impl ForeignTarget {
    /// 2026-07-16: P3 — Look up a target variant by string name.
    pub fn from_name(name: &str) -> Option<ForeignTarget> {
        match name {
            "native" => Some(ForeignTarget::Native),
            "wasm" => Some(ForeignTarget::Wasm),
            "c" => Some(ForeignTarget::C),
            "python" => Some(ForeignTarget::Python),
            "js" => Some(ForeignTarget::Js),
            "swift" => Some(ForeignTarget::Swift),
            "go" => Some(ForeignTarget::Go),
            "metropolitan" => Some(ForeignTarget::Metropolitan),
            _ => None,
        }
    }
}

/// 2026-07-16: P3 — Where a frgn function's implementation comes from.
#[derive(Debug, Clone)]
pub enum FromSpec {
    /// from "path/to/file" — literal path (CWD-relative or absolute).
    Literal(PathBuf),
    /// from <name> — compiler-relative lookup (same pattern as import <name>).
    CompilerRegistry(String),
    /// from #System — the base protocol (platform system library linking).
    /// 2026-10-07 (host-boundary decision record): `#System` is the ONLY
    /// protocol hashword; there is no `#<Name>` protocol namespace (a
    /// language is reached by file extension, a browser host by a
    /// host-module path).
    Protocol(String),
    /// 2026-07-26: from #Link<user32> — link against system library -l<name>.
    /// No per-target config or registry lookup. `-l<name>` is emitted directly.
    Linked(String),
}

impl Default for FromSpec {
    fn default() -> Self {
        Self::Literal(PathBuf::new())
    }
}

impl FromSpec {
    /// Extract the file extension for convention derivation.
    pub fn extension(&self) -> Option<String> {
        match self {
            Self::Literal(p) => p
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_string()),
            Self::CompilerRegistry(name) => name.rsplit('.').next().map(|s| s.to_string()),
            Self::Protocol(_) => None,
            Self::Linked(_) => None,
        }
    }

    /// Return the string representation for registry matching.
    pub fn as_str(&self) -> String {
        match self {
            Self::Literal(p) => p.to_string_lossy().to_string(),
            Self::CompilerRegistry(n) => n.clone(),
            Self::Protocol(n) => n.clone(),
            Self::Linked(n) => format!("#Link<{}>", n),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ForeignSignature {
    pub name: String,
    pub from: FromSpec,
    pub inputs: Vec<(String, Type)>,
    pub result_type: ResultType,
    pub wasm_impl: Option<String>,
    pub wasm_setup: Option<String>,
    pub span: Option<Span>,
}

impl Default for ForeignSignature {
    fn default() -> Self {
        ForeignSignature {
            name: String::new(),
            from: FromSpec::default(),
            inputs: Vec::new(),
            result_type: ResultType::VoidType,
            wasm_impl: None,
            wasm_setup: None,
            span: None,
        }
    }
}

/// Ownership intent for one parameter of a foreign declaration.
///
/// 2026-12-17 (#254, SPEC §14.1): the first implemented slice is the two
/// boundary categories needed to decide reclamation: `borrow` (the foreign
/// callee does not retain the value) and `consume` (ownership transfers to the
/// foreign callee). The other ownership categories remain specified-only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForeignOwnership {
    Borrow,
    Consume,
}

impl ForeignOwnership {
    pub fn word(self) -> &'static str {
        match self {
            Self::Borrow => "borrow",
            Self::Consume => "consume",
        }
    }
}

/// Foreign function binding — a `frgn` declaration that wraps an external function.
/// 2026-07-22: Treated as an import. `foreign_name` is the C/foreign symbol the
/// linker looks for. `briev_name` (from `as` clause) is what Briev code calls it.
#[derive(Debug, Clone)]
pub struct ForeignBinding {
    /// The C/foreign symbol name — what the linker looks for in the foreign module.
    pub foreign_name: String,
    /// The Briev name for this foreign function. `None` means `foreign_name` is used.
    /// Set via the `as <briev_name>` clause in `frgn` declarations.
    pub briev_name: Option<String>,
    pub from: FromSpec,
    pub target: ForeignTarget,
    pub inputs: Vec<(String, Type)>,
    /// Parallel to `inputs`; empty or `None` means unresolved intent. A
    /// process-global initializer reaching an unresolved object-pointer
    /// parameter is diagnosed at the call site instead of guessing.
    pub param_ownership: Vec<Option<ForeignOwnership>>,
    pub success_output: Vec<(String, Type)>,
    pub error_type: String,
    pub error_fields: Vec<(String, Type)>,
    pub input_layout: Option<()>,
    pub output_layout: Option<()>,
    pub precondition: Option<String>,
    pub postcondition: Option<String>,
    pub buffer_mode: Option<String>,
    pub default_watchdog: Option<(u64, u64, u64, Box<Expr>)>,
    pub wasm_impl: Option<String>,
    pub wasm_setup: Option<String>,
    pub span: Option<Span>,
    /// 2026-07-24: Doc comment text.
    pub doc: Option<String>,
    /// 2026-07-25: frgn? — optional, must check fn? before calling.
    pub is_optional: bool,
    /// 2026-07-25: frgn! — fire-and-forget, non-blocking, void return.
    pub is_fire_forget: bool,
    /// 2026-07-25: frgn?! — fire-and-forget with Bool(delivered) return.
    pub is_delivery: bool,
    /// 2026-08-09 (Phase 12, SPEC §19.4): a variadic foreign signature has an
    /// explicit final named variadic parameter (`variadic args: ForeignArgs`).
    /// GLUE supplies the ABI behavior; `...` is reserved for slicing.
    pub is_variadic: bool,
}

impl ForeignBinding {
    /// 2026-07-22: Construct a ForeignBinding.
    pub fn new(
        foreign_name: String,
        briev_name: Option<String>,
        from: FromSpec,
        target: ForeignTarget,
    ) -> Self {
        ForeignBinding {
            foreign_name,
            briev_name,
            from,
            target,
            inputs: vec![],
            param_ownership: vec![],
            success_output: vec![],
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
            doc: None,
            is_optional: false,
            is_fire_forget: false,
            is_delivery: false,
            is_variadic: false,
        }
    }

    /// The effective Briev name — uses `briev_name` if set, otherwise `foreign_name`.
    pub fn effective_briev_name(&self) -> &str {
        self.briev_name.as_deref().unwrap_or(&self.foreign_name)
    }
}

#[derive(Debug, Clone)]
pub enum LinkRef {
    Explicit(u64),
    Linked(String),
    Stdin,
    Timer(u64),
    Signal(String),
    Deref(Box<Expr>),
}

#[derive(Debug, Clone)]
pub struct TriggerDeclaration {
    pub name: String,
    pub ty: Type,
    pub address: LinkRef,
    pub bit_range: Option<BitRange>,
    pub stages: Vec<String>,
    pub condition: Option<Expr>,
    pub is_wake: bool,
    pub is_const: bool,
    pub span: Option<Span>,
    pub annotations: Vec<TypeBinding>,
    pub modifiers: Vec<Annotation>,
}

#[derive(Debug, Clone)]
pub struct EnumDefinition {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    pub variants: Vec<EnumVariant>,
    pub span: Option<Span>,
}

#[derive(Debug, Clone)]
pub enum EnumVariant {
    Unit(String),
    Tuple(String, Vec<Type>),
    Struct(String, Vec<(String, Type)>),
}

#[derive(Debug, Clone)]
pub struct StateDecl {
    pub name: String,
    pub ty: Type,
    pub span: Option<Span>,
}

#[derive(Debug, Clone)]
pub struct Signature {
    pub name: String,
    pub params: Vec<(String, Type)>,
    pub outputs: Vec<Type>,
    pub span: Option<Span>,
}

#[derive(Debug, Clone)]
pub struct LinkDependency {
    pub path: String,
    pub source_lang: LinkLanguage,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LinkLanguage {
    C,
    Cpp,
    Rust,
    Zig,
    Python,
    Java,
    AssemblyScript,
    Bitcode,
    Object,
}

#[derive(Debug, Clone)]
pub struct ResourceDeclaration {
    pub name: String,
    pub ty: Type,
    pub span: Option<Span>,
}

#[derive(Debug, Clone)]
pub struct StructDef {
    pub name: String,
    /// 2026-07-31: Type parameters (`struct ListBuffer<T>`) — a generic,
    /// C-compatible data container. Instantiated at first use.
    pub type_params: Vec<TypeParam>,
    pub fields: Vec<(String, Type)>,
    pub metadata: HashMap<String, PropertyValue>,
    pub span: Option<Span>,
    /// 2026-08-05 (Phase 4): `seq struct` preserves field order and
    /// containment (SPEC §8.2). A plain struct is layout-adaptive.
    pub seq: bool,
    /// 2026-08-13 (layout-keywords plan): `pack struct` — bit-contiguous,
    /// zero-padding physical layout (SPEC §8.2). Bit order couples to the
    /// declared `spec Endian` (Default Target = native; `packed_field_offsets`
    /// derives each field's bit offset).
    pub pack: bool,
    /// 2026-08-13 (layout-keywords plan Phase 6): `union` — an untagged
    /// overlay: all fields share storage at offset 0; size is the largest
    /// aligned field storage (SPEC §8.2). Exclusive with `pack`/`seq`.
    pub union: bool,
    /// 2026-08-15 (coll plan): `coll struct` — the native strategy keyword
    /// for declaring collections. Compiler-owned Length semantics: this
    /// slice is fixed `T[N]` only (length == capacity == N, compile-time
    /// constant, C ABI preserved). The compiler scaffolds the op surface
    /// (`op Count`/`op At`/construction) from the one sequence member.
    pub coll: bool,
}

#[derive(Debug, Clone)]
pub struct StructDefinition {
    pub name: String,
    pub type_params: Vec<String>,
    pub parent: Option<Type>,
    pub fields: Vec<StructField>,
    pub transactions: Vec<Transaction>,
    pub view_html: Option<String>,
    pub span: Option<Span>,
    pub modifiers: Vec<Annotation>,
    pub variants: Vec<StructVariant>,
}

#[derive(Debug, Clone)]
pub struct StructVariant {
    pub contract: Option<Contract>,
    pub fields: Vec<StructField>,
    pub additions: Vec<StructField>,
    pub removals: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    Public,
    Sedentary,
    Private,
}

#[derive(Debug, Clone)]
pub struct StructField {
    pub name: String,
    pub ty: Type,
    pub default: Option<Expr>,
    pub visibility: Visibility,
}

#[derive(Debug, Clone)]
pub struct TypeDef {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    /// 2026-07-24: Parent type (e.g., Int for i64). Optional.
    /// Replaces the old `base` field which was `Box<Expr>` from `<:` syntax.
    pub parent: Option<Box<Expr>>,
    /// 2026-07-24: Protocol hashword (e.g., "Int", "String"). Optional.
    /// If both parent and protocol are None, the type is abstract.
    pub protocol: Option<String>,
    /// 2026-08-05 (Phase 5): explicitly asserted traits in the relationship
    /// list (`type Name: Parent, Comparable, Int`). Conformance is structural.
    pub traits: Vec<String>,
    pub bit_range: Option<BitRange>,
    pub body: TypeDefBody,
    pub span: Option<Span>,
    /// 2026-08-22 (spec-conformance Phase 7a, SPEC §9.5): declared PORTS.
    /// Inputs `(name: Type, …)` bind at construction; named outputs
    /// `-> name: Type, …` form a complete product. Ports appear in member
    /// contracts (`[damage.Ready]`) and bodies, and are the only externally
    /// visible names on cells (§9.6 sealing).
    pub ports_in: Vec<(String, crate::ast::types::Type)>,
    pub ports_out: Vec<(String, crate::ast::types::Type)>,
    /// 2026-08-15 (coll plan): `coll obj` — the native strategy keyword for
    /// declaring collections. Compiler-owned Length semantics: the compiler
    /// appends hidden `cap`/`len` slots and scaffolds the op surface
    /// (`op Count`/`op At`/`op Init`/`op InsertAt`/`op ExtractFrom` and the
    /// default `op Grow`/`op Shrink` strategies) from the one sequence member.
    pub coll: bool,
    /// 2026-08-15 (coll plan addendum): `seq coll obj` — the compiler chooses
    /// storage but MUST keep the elements in one contiguous memory block. For
    /// a growable `Ptr<T>` coll the data buffer already IS one block; for a
    /// fixed `T[N]` coll it forbids the columnar/pooled layout.
    pub seq: bool,
}

/// 2026-08-05 (Phase 4): `trait Name<T> { ... }` — reusable behavioral
/// requirements, logical field requirements, defaults, and op bindings.
/// Structural conformance is verified in Phase 5.
#[derive(Debug, Clone)]
pub struct TraitDef {
    pub name: String,
    pub type_params: Vec<TypeParam>,
    /// Required function signatures (no body) and default functions (body).
    pub functions: Vec<Definition>,
    /// Required/default op bindings.
    pub op_bindings: Vec<OperatorBinding>,
    /// Logical field requirements (`Size: Int;`).
    pub fields: Vec<(String, Type)>,
    pub span: Option<Span>,
}

/// 2026-08-05 (Phase 4): `impl Name<T> { ... }` — inherent behavior attached to
/// a data-only declaration. Coherence rules enforced in Phase 5.
#[derive(Debug, Clone)]
pub struct ImplDef {
    /// The target declaration name (`impl Point { ... }`).
    pub target: String,
    pub type_params: Vec<TypeParam>,
    pub functions: Vec<Definition>,
    pub op_bindings: Vec<OperatorBinding>,
    pub span: Option<Span>,
}

#[derive(Debug, Clone)]
pub struct TypeDefBody {
    pub slots: Vec<TypeDefSlot>,
    /// 2026-09-11 (Part C, Electronics Briev): first-class component pins —
    /// `pin a = 1;` (explicit number) or `pin a;` (auto: highest-so-far + 1).
    /// Type-level, never instance-literal fields. The netlist derivation
    /// (analysis::electronics) and the KiCad backend read these structurally.
    pub pins: Vec<PinDecl>,
    /// 2026-09-11 (B3): Electronics property clauses — uniform on all four
    /// declaration forms. `reference` is the schematic designator prefix;
    /// mandatory (parse-enforced) whenever pins exist. The voltage/power
    /// envelope lives in `metadata` under the type-level `spec Tolerance`/
    /// `spec Rating` keys (2026-09-24 quantities Phase 2 — the
    /// `tolerance`/`rating` clauses are retired).
    pub reference: Option<String>,
    pub metadata: HashMap<String, PropertyValue>,
    pub projections: Vec<ProjectionDef>,
    pub bindings: Vec<TypeBinding>,
    pub operators: Vec<OperatorDef>,
    /// 2026-07-26: Operator bindings: op Name(Proto?): expr;
    pub op_bindings: Vec<OperatorBinding>,
    pub constraints: Vec<Expr>,
    /// 2026-07-31: obj member declarations (txn/defn) — self-parameterized
    /// methods on the obj. Populated by parse_obj_like.
    pub members: Vec<TopLevel>,
    /// 2026-09-22 (Slice C): static `hold` laws declared in the type/obj
    /// body — `hold G { F₁; …; }`. Each instance of this type inherits the
    /// law; the compiler obliges it (propagate + verify).
    pub hold_laws: Vec<HoldLawDecl>,
    /// 2026-09-24 (SPST component modes): explicitly named, mutually
    /// exclusive operating states. Each instance is solved once per mode.
    /// Component behavior remains stdlib/user vocabulary — the compiler knows
    /// mode machinery, never `closed` or `open`.
    pub modes: Vec<ModeDecl>,
    pub span: Option<Span>,
}

/// 2026-09-24 (SPST component modes): one named operating state. The body
/// uses ordinary constitutive-law equation facts; elaboration shares the
/// `when`-law path. Mode exclusivity is structural, not guarded ambiguity.
#[derive(Debug, Clone)]
pub struct ModeDecl {
    pub name: String,
    pub facts: Vec<Statement>,
    pub span: Option<Span>,
}

/// 2026-09-21 (E12, design record D6): electrical class of a pin — declared
/// as a FUNDAMENTAL in `std/electronics.bv` (`Power`, `Ground`, `In`,
/// `Out`, `Io`, `IoOd`, `Nc`), never a compiler keyword. The pin clause
/// ascribes the type by name (`pin vbus: Power;`); resolution and property
/// lookup (`spec KicadType` / `spec NoConnect`) happen in analysis against
/// the imported declarations. No enum here: a closed class set is compiler
/// vocabulary the language cannot extend (Rules 14/15).

/// 2026-09-11 (Part C, Electronics Briev): one `pin` declaration inside a
/// component type body. `number` is the KiCad pin number — explicit from
/// `pin a = 7;` or auto-assigned by the parser (highest number so far + 1,
/// starting at 1) for `pin a;`. Name is the contract-facing handle
/// (`r1.a.voltage`); number is the physical mapping. `class_ref` is the
/// ascribed class-fundamental name, if any.
#[derive(Debug, Clone)]
pub struct PinDecl {
    pub name: String,
    pub number: u64,
    pub class_ref: Option<String>,
    /// 2026-09-27 (E4): the symbol unit this pin belongs to (`unit A`).
    /// None = the type's single default unit.
    pub unit: Option<String>,
    pub span: Option<Span>,
}

/// 2026-09-21 (E7, design record D4): one `budget` statement. The whole
/// comparison is kept as an expression — the LHS/R destructuring (pin
/// path, current literal, either order) happens in analysis, mirroring
/// how postcondition bounds are read.
#[derive(Debug, Clone)]
pub struct BudgetDecl {
    pub contract: Expr,
    pub span: Option<Span>,
}

/// 2026-09-22 (Slice B): a participation fact — which instance is unpopulated
/// (`unpop c_dnp;`) or an acknowledged short (`shortcircuit …;`). The
/// optional type is the `unpop wire: Wire;` spelling (declaration-site type
/// hint for diagnostics); analysis resolves the instance by name.
#[derive(Debug, Clone)]
pub struct ParticipationDecl {
    pub instance: String,
    pub ty: Option<Type>,
    pub span: Option<Span>,
}

/// 2026-09-22 (Slice C): the static `hold` law — `hold G { F₁; …; Fₙ }`
/// (renamed from `when` 2026-11-09). The guard and the forced facts it
/// implies. Position decides semantics: top level / obj / type → static
/// forced fact (this struct); defn/node/txn → runtime guard (`when`,
/// Statement::Guarded, unchanged).
/// 2026-11-10 (SPEC §8.11): `test domain { … };` — a top-level test block.
/// Typechecked but never lowered/emitted; the reference interpreter runs the
/// body. `domain` groups tests and is a declaration label, not a value.
#[derive(Debug, Clone)]
pub struct TestBlock {
    pub domain: String,
    pub body: Vec<Statement>,
    /// 2026-12-26 (blood-adoption P4): `test domain (seed: Int) { … }` — a
    /// seeded property block. The interpreter binds `tape` and `pick#`/
    /// `span#` draw deterministically from the seed; a failure shrinks and
    /// prints a replay token (`b1v_…`). Unseeded blocks keep the §8.11
    /// reference-interpreter semantics unchanged.
    pub seeded: bool,
    pub span: Option<Span>,
}

#[derive(Debug, Clone)]
pub struct HoldLawDecl {
    pub guard: Expr,
    pub facts: Vec<Statement>,
    /// 2026-10-15 (lifecycle laws, plan
    /// docs/plans/2026-10-15-lifecycle-laws-termination-warning.md): a
    /// lifecycle arm — `hold G { endprogram; }` or `hold G { reside; }` —
    /// instead of facts. A lifecycle law carries EXACTLY ONE lifecycle arm
    /// and no facts (fact laws are separate); the parser strips the arm out
    /// of `facts` into this field so every existing fact consumer (the
    /// hold-law pass, electronics participation) sees an empty fact list and
    /// needs no changes. `EndProgram` lowers to a monitor txn (the reactor
    /// evaluates `G` every tick and ends the process when it holds);
    /// `Reside` is compile-time only — open-ended residency intent that
    /// suppresses the no-terminator warning while `G` is satisfiable.
    pub lifecycle: Option<LifeCycleArm>,
    pub span: Option<Span>,
}

/// The lifecycle arm of a top-level hold-law (see `HoldLawDecl::lifecycle`).
#[derive(Debug, Clone, PartialEq)]
pub enum LifeCycleArm {
    /// `hold G { endprogram; }` — the law `G ⟹ ended`, enforced by a
    /// reactor monitor.
    EndProgram,
    /// `hold G { reside; }` — open-ended residency intent; compile-time.
    Reside,
}

#[derive(Debug, Clone)]
pub struct TypeDefSlot {
    pub name: String,
    pub ty: Type,
    pub bit_range: Option<BitRange>,
}

#[derive(Debug, Clone)]
pub struct ProjectionDef {
    pub name: String,
    pub expr: Expr,
    pub span: Option<Span>,
}

/// 2026-07-20: Operator definition from a type body.
/// Two forms:
///   op Add(Int, Int);              — declarative: params are hashword categories
///   op InsertAt(#RingBuffer) = fn(#L,#R); — binding: explicit implementation
///
/// The `impl_args` field stores the implementation function + marker references
/// as a PropertyValue, matching the format produced by parse_metadata_value_standalone():
///   Identifier("ring_push")                    — convention-based (no markers)
///   List([Identifier("ring_push"), HashL, HashR]) — marker-based (#L = first arg)
#[derive(Debug, Clone)]
pub struct OperatorDef {
    pub op: String,
    /// 2026-07-20: Parameter types (hashwords or concrete types).
    pub params: Vec<Type>,
    /// 2026-07-20: Optional prefix discriminator for Parse ops: pre: "0x"
    pub pre: Option<String>,
    /// 2026-07-20: Optional suffix discriminator for Parse ops: suf: "h"
    pub suf: Option<String>,
    /// 2026-07-20: Implementation args: fn name + marker references.
    /// None for declarative ops, Some(PropertyValue) for binding ops.
    pub impl_args: Option<PropertyValue>,
    /// Old-style implementation name string (from `op Add ~> "string"`).
    pub impl_name: String,
    pub span: Option<Span>,
    /// 2026-08-27: Authority marker (SPEC §8.8). When true, the op binding is
    /// taken on authority instead of derived — its semantics are not
    /// discharged against a default; recorded in the verification ledger.
    pub trusted_axiom: bool,
}

/// 2026-07-26: Operator binding: op Name(Proto?): expr;
/// Replaces the old op Name(Types) -> Type = fn(#L, #R) form.
/// protocol_variant is None for concrete bindings (InsertAt, Init, etc.)
/// or Some("Int") / Some("MyType") for overloaded operators.
/// pre/suf/reg are discriminator fields for op Parse:
///   op Parse(Decimal, pre:"0x", reg:"[0-9a-fA-F]+"): parse_hex(#L);
#[derive(Debug, Clone)]
pub struct OperatorBinding {
    pub name: String,
    pub protocol_variant: Option<String>,
    pub pre: Option<String>,
    pub suf: Option<String>,
    pub reg: Option<String>,
    pub expr: Expr,
    pub span: Option<Span>,
    /// 2026-08-27: Authority marker — binding taken on trust, not derived.
    pub trusted_axiom: bool,
}

// 2026-07-23: Protocol variant declaration: proto name: #Category { ... }
// Defines a protocol variant with CastTo/CastFrom edges and optional contract.
#[derive(Debug, Clone)]
pub struct ProtocolDef {
    pub name: String,
    pub category: String,
    pub contract: Option<Contract>,
    pub cast_edges: Vec<CastEdge>,
    pub cross_ops: Vec<OperatorDef>,
    pub span: Option<Span>,
}

#[derive(Debug, Clone)]
pub struct CastEdge {
    pub direction: CastDirection,
    pub target_category: String,
    pub target_variant: String,
    /// 2026-07-23: Required binding — the transformation function.
    /// e.g., CastTo(String<UTF8>) = ASCII_to_UTF8(#L);
    pub binding: Option<CastBinding>,
    /// 2026-08-27: Authority marker (SPEC §8.7). When true, the equivalence
    /// proof is taken on trust; the binding must still exist but the body
    /// need not be proven. Recorded as "axiom-discharged" in verification
    /// output; either direction discharges the round-trip obligation.
    pub trusted_axiom: bool,
}

#[derive(Debug, Clone)]
pub struct CastBinding {
    /// The function name or expression defining the transform.
    pub fn_name: String,
    /// The parameter slot (#L for self, #R for target).
    pub param: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CastDirection {
    CastTo,
    CastFrom,
}

#[derive(Debug, Clone)]
pub struct CodecDeclaration {
    pub name: String,
    pub parse_handler: Option<String>,
    pub format_handler: Option<String>,
    pub constraints: Vec<Expr>,
    pub span: Option<Span>,
}

#[derive(Debug, Clone)]
pub struct FuzzCase {
    pub bindings: Vec<(String, Expr)>,
    pub expected: Expr,
    pub span: Option<Span>,
}

#[derive(Debug, Clone)]
pub struct RenderBlock {
    pub struct_name: String,
    pub view_html: String,
    pub span: Option<Span>,
    /// Resolved source of an imported fragment. Root fragments use the build input.
    pub source_path: Option<std::path::PathBuf>,
}

/// 2026-09-23 (fab plan): a part's pinned board placement.
#[derive(Debug, Clone)]
pub struct FabPlacement {
    pub inst: String,
    /// mm, relative to the board origin (centre).
    pub x: f64,
    pub y: f64,
    /// degrees; default 0.
    pub rot: f64,
}

/// The physical-layout section: the board outline + pinned placements.
#[derive(Debug, Clone)]
pub struct FabBlock {
    /// Board outline, mm (W, H).
    pub board: (f64, f64),
    pub placements: Vec<FabPlacement>,
    pub span: Option<Span>,
}

#[derive(Debug, Clone)]
pub struct CfgGuard {
    pub condition: CfgCondition,
    pub items: Vec<TopLevel>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum CfgCondition {
    Eq(String, String),
    Ne(String, String),
    And(Box<CfgCondition>, Box<CfgCondition>),
    Or(Box<CfgCondition>, Box<CfgCondition>),
    Not(Box<CfgCondition>),
    Bool(bool),
}

// ── AsmFn ─────────────────────────────────────────────────────────────

/// 2026-07-29: Assembly function declaration.
/// asm<x86_64> name(params) -> ReturnType { "instruction"; };
/// Target-annotated inline assembly body. Cross-verified against other
/// bodies in the := chain at compile time (see verification-chain plan).
#[derive(Debug, Clone, PartialEq)]
pub struct AsmFn {
    pub target: String,
    pub name: String,
    pub params: Vec<(String, Type)>,
    pub ret_type: Type,
    /// 2026-08-05 (Phase 6): contracts are mandatory (present and non-trivial)
    /// on asm declarations (SPEC §20).
    pub contract: Contract,
    pub body: Vec<String>,
    pub span: Span,
}

// ── BadFn ─────────────────────────────────────────────────────────────

/// 2026-09-21: bad assembly function — replaces `asm<Target>` (AsmFn).
///
/// ```text
/// bad add(a: Int, b: Int) -> Int [result == a + b] {
///     Add r0, r5, r4
/// }
/// ```
///
/// Body is real `.bad` grammar compiled per-target through the bad backend.
/// Params bind via `abi_args` (Int → r-regs, Float → f-regs); the trailing
/// bracket is an implied postcondition (Briev expression over params and
/// `result`); the leading bracket (if present) is a precondition.
#[derive(Debug, Clone, PartialEq)]
pub struct BadFn {
    pub name: String,
    pub params: Vec<(String, Type)>,
    pub ret_type: Type,
    pub contract: Contract,
    /// Raw `.bad` source text (between the outermost braces).
    pub body: String,
    /// `bootstrap bad` — the body IS the authored machine entry (reset
    /// vector / `.text.start`). The compiler emits no owned `_start` when
    /// one is present; the author owns sp, `.bss`, the vector table, and
    /// the handoff (`call main` / park / jump). 2026-09-22.
    pub bootstrap: bool,
    /// 2026-10-01 (bad-ptx-family plan M2): an explicit target marker —
    /// `bad<ptx> fn` authors a GPU kernel unit. `None` = the host triple
    /// (every pre-existing form). A targeted fn is NOT a host object: the
    /// accel bridge consumes it (compile.rs), keyed by the fn name.
    pub target: Option<String>,
    pub span: Span,
}

// ── IsrHandler ────────────────────────────────────────────────────────

/// 2026-09-06 (plan 2026-09-06-isr-handlers-and-sections.md): an interrupt
/// service routine declaration.
///
/// ```text
/// isr<arm_cortex_m> handler @ 0x1C: tim2_irq() { ... };
/// isr handler @ TIM2: tim2_irq() { ... };   // vector via board file
/// ```
///
/// The MECHANISM (explicit in `<>`, or resolved from the active target
/// profile) owns the vector table layout + calling convention — the
/// compiler emits the prologue/epilogue and derives the whole table from
/// the declared handler set. The vector is a literal slot index or a
/// name resolved through the board file (`interrupts.dbvl`, the
/// addresses.dbvl pattern).
#[derive(Debug, Clone, PartialEq)]
pub struct IsrHandler {
    /// Explicit mechanism (`isr<arm_cortex_m>`); None = resolve from the
    /// active target profile (else compile error with the fix).
    pub mechanism: Option<String>,
    /// Vector binding — `Expr::Decimal(n)` literal slot index, or
    /// `Expr::Identifier(name)` resolved through the board's
    /// interrupts.dbvl.
    pub vector: Expr,
    /// Handler function name (the emitted ISR symbol).
    pub name: String,
    /// Parameters (empty is the common case; a payload register is
    /// mechanism-defined — validation lives in the typecheck).
    pub params: Vec<(String, Type)>,
    /// Contracts are mandatory — the body's obligations are the proof
    /// surface (same discipline as asm declarations, SPEC §20).
    pub contract: Contract,
    /// Handler body.
    pub body: Vec<Statement>,
    pub span: Span,
}

impl CfgCondition {
    pub fn evaluate(
        &self,
        target_os: &str,
        target_arch: &str,
        board: &str,
    ) -> Result<bool, String> {
        match self {
            CfgCondition::Eq(key, val) => {
                let actual = match key.as_str() {
                    "target_os" => target_os,
                    "target_arch" => target_arch,
                    "board" => board,
                    _ => return Err(format!("unknown cfg key \"{}\"", key)),
                };
                Ok(actual == val)
            }
            CfgCondition::Ne(key, val) => {
                let actual = match key.as_str() {
                    "target_os" => target_os,
                    "target_arch" => target_arch,
                    "board" => board,
                    _ => return Err(format!("unknown cfg key \"{}\"", key)),
                };
                Ok(actual != val)
            }
            CfgCondition::And(a, b) => {
                if !a.evaluate(target_os, target_arch, board)? {
                    return Ok(false);
                }
                b.evaluate(target_os, target_arch, board)
            }
            CfgCondition::Or(a, b) => {
                if a.evaluate(target_os, target_arch, board)? {
                    return Ok(true);
                }
                b.evaluate(target_os, target_arch, board)
            }
            CfgCondition::Not(c) => Ok(!c.evaluate(target_os, target_arch, board)?),
            CfgCondition::Bool(b) => Ok(*b),
        }
    }
}

#[cfg(test)]
mod statement_equality_tests {
    use super::{Definition, Statement, StmtMatchArm};
    use crate::ast::{Contract, Expr};

    /// Invariant 1 (`plans/2026-12-10-w6-wait-gate-and-statement-equality.md`):
    /// `Statement` equality must be structural and reflexive for EVERY variant.
    ///
    /// This was a hand-written `impl PartialEq` with a `_ => false` catch-all,
    /// which the compiler cannot check for new variants. `Wait` (2026-12-09) and
    /// `Expect` (2026-11-10) both fell through it: `Wait(x) == Wait(x)` returned
    /// `false`, so identical HIR/AST swan-song maps compared unequal and the
    /// drift assertion at `src/backend/mod.rs:976` fired. The impl is now
    /// derived, so this test guards against anyone re-introducing a manual one.
    #[test]
    fn statement_equality_is_structural_for_every_variant() {
        let t = Statement::Wait(Expr::Bool(true));
        assert_eq!(t, t.clone(), "wait must be reflexive");
        assert_ne!(
            Statement::Wait(Expr::Bool(true)),
            Statement::Wait(Expr::Bool(false)),
            "wait must compare its condition"
        );

        let e = Statement::Expect(Expr::Bool(true));
        assert_eq!(e, e.clone(), "expect must be reflexive");
        assert_ne!(
            Statement::Expect(Expr::Bool(true)),
            Statement::Expect(Expr::Bool(false)),
            "expect must compare its condition"
        );

        let m = Statement::Match {
            expr: Box::new(Expr::Identifier("x".to_string())),
            arms: vec![StmtMatchArm {
                patterns: Vec::new(),
                body: Vec::new(),
            }],
        };
        assert_eq!(m, m.clone(), "match must be reflexive");

        // A variant whose payload carries a `Definition` (the reason the impl
        // used to be manual). Two structurally identical definitions are EQUAL
        // now; the old impl answered `false` unconditionally, which was itself a
        // drift false-positive.
        let defn = Definition {
            name: "d".to_string(),
            type_params: Vec::new(),
            parameters: Vec::new(),
            output_type: None,
            outputs: Vec::new(),
            contract: Contract::new(Expr::Bool(true), Expr::Bool(true)),
            body: Vec::new(),
            metadata: Default::default(),
            derivation: None,
            modifiers: Vec::new(),
            annotations: Vec::new(),
            span: None,
            variadic_param: None,
            doc: None,
        };
        assert_eq!(
            Statement::InlineDefn(defn.clone()),
            Statement::InlineDefn(defn),
            "identical inline definitions must be equal"
        );

        // The class of bug this test exists for: a variant with no arm in a
        // manual impl compares unequal to itself. Assert reflexivity for the
        // payload-free variants too, so a future catch-all cannot hide again.
        for s in [
            Statement::Trap,
            Statement::Halt,
            Statement::Yield,
            Statement::Break,
        ] {
            assert_eq!(s, s.clone(), "payload-free variant must be reflexive");
        }
    }
}
