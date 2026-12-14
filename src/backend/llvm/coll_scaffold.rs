// ── Coll Scaffold ─────────────────────────────────────────────────────
// 2026-08-15 (coll plan §3.4): synthesize the collection op surface for
// `coll obj` / `coll struct` declarations. A `coll` type declares its ONE
// sequence member (the storage shape); the compiler scaffolds the ops that
// make the existing structural probes fire — `op Count`/`op At` (iteration),
// the construction ops (`op InitEmpty`/`op Init`/`op InsertAt`/
// `op ExtractFrom`/`op CopyFrom`), and the default `op Grow`/`op Shrink`
// strategy entries. The compiler knows the capability (`coll`), never a
// type name.
//
// The synthesized members are ordinary `TypeDefOperator`/`Definition`
// members stored in `obj_members`, so `emit_member_body` runs them through
// the existing boxed-self path (no new codegen path).
//
// Layout contract (coll obj): the hidden `cap`/`len` slots are appended
// AFTER the declared slots (register_types.rs / mod.rs registration), so
// offset N (sequence) ... cap at (N+1), len at (N+2).

use crate::ast::top::{
    Contract, Definition, OutputType, Statement, TopLevel, TypeDef, TypeDefBody, TypeDefSlot,
    TypeParam,
};
use crate::ast::{Expr, Type};

// 2026-12-10 (type-facts plan): the coll storage derivation lives in
// `analysis::coll_storage` so frontend passes can reach the same derivation the
// backend uses. Re-exported here so existing `coll_scaffold::…` paths keep
// working.
pub use crate::analysis::coll_storage::{
    coll_storage_mode, derive_sequence_member, CollStorage,
};

/// Build the sequence-member access expression from its path: `data` → a
/// plain identifier; `inner.data` → `Field(Identifier("inner"), "data")`.
fn seq_access(path: &str) -> Expr {
    if let Some((base, field)) = path.split_once('.') {
        Expr::Field(
            Box::new(Expr::Identifier(base.to_string())),
            field.to_string(),
        )
    } else {
        Expr::Identifier(path.to_string())
    }
}

/// A synthesized `op Count() -> Int { term len; }` member. Reads the hidden
/// `len` slot through the boxed-self GEP (the same path a hand-written
/// `op Count { term len; }` uses).
fn synth_op_count() -> Definition {
    Definition {
        name: "Count".to_string(),
        type_params: vec![],
        parameters: vec![],
        output_type: Some(OutputType::single(Type::int())),
        outputs: vec![Type::int()],
        contract: default_coll_contract(),
        body: vec![Statement::Term(Some(Expr::Identifier("len".to_string())))],
        metadata: Default::default(),
        derivation: None,
        modifiers: vec![],
        annotations: vec![],
        variadic_param: None,
        span: None,
        doc: Some("scaffolded by `coll` (compiler-owned Length)".to_string()),
    }
}

/// A synthesized `op At(i: Int) -> T { term <seq>[i]; }` member. `seq_expr`
/// is the sequence member's access path (`inner.data` for a nested buffer,
/// `data` for a direct `Ptr<T>`).
fn synth_op_at(seq_expr: &str, elem_ty: crate::ast::Type) -> Definition {
    Definition {
        name: "At".to_string(),
        type_params: vec![],
        parameters: vec![("i".to_string(), Type::int())],
        output_type: Some(OutputType::single(elem_ty.clone())),
        outputs: vec![elem_ty.clone()],
        contract: default_coll_contract(),
        body: vec![Statement::Term(Some(Expr::Index(
            Box::new(seq_access(seq_expr)),
            Box::new(Expr::Identifier("i".to_string())),
        )))],
        metadata: Default::default(),
        derivation: None,
        modifiers: vec![],
        annotations: vec![],
        variadic_param: None,
        span: None,
        doc: Some("scaffolded by `coll` (indexed element read)".to_string()),
    }
}

/// 2026-11-03: indexed assignment needs the declared collection's write
/// capability as well as At. Reuse the derived sequence, never a type name.
/// Retire this synthesis only when collection declarations supply SetAt.
fn synth_op_set_at(seq_expr: &str, elem_ty: Type, length: Option<i64>) -> Definition {
    let mut member = synth_op_at(seq_expr, elem_ty.clone());
    member.name = "SetAt".into();
    member.parameters.push(("value".into(), elem_ty));
    member.output_type = Some(OutputType::single(Type::void()));
    member.outputs = vec![Type::void()];
    member.body = vec![
        Statement::Guarded(
            Expr::BinaryOp(
                crate::ast::BinaryOpKind::Or,
                Box::new(Expr::BinaryOp(
                    crate::ast::BinaryOpKind::Lt,
                    Box::new(Expr::Identifier("i".into())),
                    Box::new(Expr::Decimal(0)),
                )),
                Box::new(Expr::BinaryOp(
                    crate::ast::BinaryOpKind::Ge,
                    Box::new(Expr::Identifier("i".into())),
                    Box::new(
                        length
                            .map(Expr::Decimal)
                            .unwrap_or_else(|| Expr::Identifier("len".into())),
                    ),
                )),
            ),
            vec![Statement::Trap],
        ),
        Statement::Assign(
            Expr::Index(
                Box::new(seq_access(seq_expr)),
                Box::new(Expr::Identifier("i".into())),
            ),
            Expr::Identifier("value".into()),
        ),
        Statement::Term(None),
    ];
    member.doc = Some("scaffolded by `coll` (indexed element write)".into());
    member
}

/// A synthesized `txn init_empty() [true][len == 0] { data = Malloc#(cap); cap = CAP; len = 0; }`
/// member — the zero-arg construction. `seq_expr` is the sequence member;
/// `cap_expr` is where the capacity lives (a `data`-side capacity for a
/// nested buffer, or `cap` for a direct `Ptr<T>` coll). This slice keeps it
/// simple: allocate a default buffer, zero len.
fn synth_init_empty(
    seq_expr: &str,
    _seq_ty: crate::ast::Type,
    elem_ty: crate::ast::Type,
) -> Definition {
    // data = Malloc#(DEFAULT_CAP * elem_size) as Ptr<Elem>
    let default_cap: i64 = 16;
    let elem_size: i64 = 8; // this slice: word elements
    let alloc = Expr::Call(
        "Malloc#".to_string(),
        vec![Expr::Decimal(default_cap * elem_size)],
        None,
    );
    let data_assign = Statement::Assign(
        seq_access(seq_expr),
        Expr::Cast(Box::new(alloc), Type::Ptr(Box::new(elem_ty))),
    );
    let len_zero = Statement::Assign(Expr::Identifier("len".to_string()), Expr::Decimal(0));
    let cap_set = Statement::Assign(
        Expr::Identifier("cap".to_string()),
        Expr::Decimal(default_cap),
    );
    Definition {
        name: "init_empty".to_string(),
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: default_coll_contract(),
        body: vec![data_assign, cap_set, len_zero],
        metadata: Default::default(),
        derivation: None,
        modifiers: vec![],
        annotations: vec![],
        variadic_param: None,
        span: None,
        doc: Some("scaffolded by `coll` (empty construction)".to_string()),
    }
}

/// The default `op Grow` action: `Resize#(#Self, cap * 2)` — doubling.
/// Routes through the runtime realloc-or-copy (`coll_resize`), which
/// mutates the `[data, cap, len]` block in place.
fn default_grow_action() -> Expr {
    Expr::Call(
        "Resize#".to_string(),
        vec![
            Expr::Identifier("#Self".to_string()),
            Expr::BinaryOp(
                crate::ast::BinaryOpKind::Mul,
                Box::new(Expr::Identifier("cap".to_string())),
                Box::new(Expr::Decimal(2)),
            ),
        ],
        None,
    )
}

/// Resolve a coll's growth strategy action. A declared handle-only binding
/// (`op Grow: grow(#Lh)`, §15.2) wins over the compiler default — the action
/// calls the bound function with the receiver handle (`#Self`). The default
/// doubling is used when no override is declared.
///
/// 2026-08-15 (drain fix): there is NO auto-shrink. Auto-shrink-when-sparse
/// resizes on every pop in a drain pattern (`<- q; q <- x` keeps len ≤ 1 <
/// cap/2, so the shrink fires each iteration — an allocate/copy/free per
/// iteration that regressed queue_drain_idio badly and crashed clang's
/// LoopDeletionPass on the opaque in-loop call). Shrink stays explicit:
/// `TrimCap#` and a declared `op Shrink` binding (the handle-only binding is
/// validated; nothing auto-invokes it). SPEC §8.10 mandates grow-on-full
/// only.
fn strategy_action(td: &TypeDef, op: &str, default: Expr) -> Expr {
    for b in &td.body.op_bindings {
        if b.name == op {
            if let Expr::Call(fn_name, _, _) = &b.expr {
                return Expr::Call(
                    fn_name.clone(),
                    vec![Expr::Identifier("#Self".to_string())],
                    None,
                );
            }
        }
    }
    default
}

/// A synthesized `txn push(val: T) { data[len] = val; len = len + 1; }`
/// member — InsertAt. For a `HeapGrowable` coll obj, the body opens with the
/// grow-on-full guard: `if len == cap { <grow>; }` — the default `op Grow`
/// doubles the capacity before the store, so an insert past capacity is never
/// an out-of-bounds write (SPEC §8.10). The runtime resize mutates the block
/// in place, so the post-guard `data` read reloads the possibly-new pointer
/// from the slot — no register merge across the guard branch is required.
fn synth_push(seq_expr: &str, elem_ty: crate::ast::Type, grow_action: Option<Expr>) -> Definition {
    let data_write = Statement::Assign(
        Expr::Index(
            Box::new(seq_access(seq_expr)),
            Box::new(Expr::Identifier("len".to_string())),
        ),
        Expr::Identifier("val".to_string()),
    );
    let len_inc = Statement::Assign(
        Expr::Identifier("len".to_string()),
        Expr::BinaryOp(
            crate::ast::BinaryOpKind::Add,
            Box::new(Expr::Identifier("len".to_string())),
            Box::new(Expr::Decimal(1)),
        ),
    );
    let mut body = Vec::new();
    if let Some(grow) = grow_action {
        body.push(Statement::Guarded(
            Expr::BinaryOp(
                crate::ast::BinaryOpKind::Eq,
                Box::new(Expr::Identifier("len".to_string())),
                Box::new(Expr::Identifier("cap".to_string())),
            ),
            vec![Statement::Expression(grow)],
        ));
    }
    body.push(data_write);
    body.push(len_inc);
    Definition {
        name: "push".to_string(),
        type_params: vec![],
        parameters: vec![("val".to_string(), elem_ty)],
        output_type: None,
        outputs: vec![],
        contract: default_coll_contract(),
        body,
        metadata: Default::default(),
        derivation: None,
        modifiers: vec![],
        annotations: vec![],
        variadic_param: None,
        span: None,
        doc: Some("scaffolded by `coll` (InsertAt)".to_string()),
    }
}

/// A synthesized `defn get(i: Int) -> T { term data[i]; }` member — CopyFrom.
fn synth_get(seq_expr: &str, elem_ty: crate::ast::Type) -> Definition {
    Definition {
        name: "get".to_string(),
        type_params: vec![],
        parameters: vec![("i".to_string(), Type::int())],
        output_type: Some(OutputType::single(elem_ty.clone())),
        outputs: vec![elem_ty.clone()],
        contract: default_coll_contract(),
        body: vec![Statement::Term(Some(Expr::Index(
            Box::new(seq_access(seq_expr)),
            Box::new(Expr::Identifier("i".to_string())),
        )))],
        metadata: Default::default(),
        derivation: None,
        modifiers: vec![],
        annotations: vec![],
        variadic_param: None,
        span: None,
        doc: Some("scaffolded by `coll` (CopyFrom)".to_string()),
    }
}

/// A synthesized `txn init(val: T) { data = Malloc#(DEFAULT_CAP * size) as Ptr<T>; cap = DEFAULT_CAP; data[0] = val; len = 1; }`
/// member — the one-element construction. Allocates the data buffer (like
/// init_empty) so the first element store never hits an uninitialized pointer.
fn synth_init(seq_expr: &str, elem_ty: crate::ast::Type) -> Definition {
    let default_cap: i64 = 16;
    let elem_size: i64 = 8; // this slice: word elements
    let alloc = Expr::Call(
        "Malloc#".to_string(),
        vec![Expr::Decimal(default_cap * elem_size)],
        None,
    );
    let data_assign = Statement::Assign(
        seq_access(seq_expr),
        Expr::Cast(Box::new(alloc), Type::Ptr(Box::new(elem_ty.clone()))),
    );
    let cap_set = Statement::Assign(
        Expr::Identifier("cap".to_string()),
        Expr::Decimal(default_cap),
    );
    let data_write = Statement::Assign(
        Expr::Index(Box::new(seq_access(seq_expr)), Box::new(Expr::Decimal(0))),
        Expr::Identifier("val".to_string()),
    );
    let len_one = Statement::Assign(Expr::Identifier("len".to_string()), Expr::Decimal(1));
    Definition {
        name: "init".to_string(),
        type_params: vec![],
        parameters: vec![("val".to_string(), elem_ty)],
        output_type: None,
        outputs: vec![],
        contract: default_coll_contract(),
        body: vec![data_assign, cap_set, data_write, len_one],
        metadata: Default::default(),
        derivation: None,
        modifiers: vec![],
        annotations: vec![],
        variadic_param: None,
        span: None,
        doc: Some("scaffolded by `coll` (one-element construction)".to_string()),
    }
}

/// 2026-12-14: scaffolded ExtractFrom must commit the shorter length before
/// Term exits. Otherwise balanced drains overrun their proven capacity.
/// Retire with synthesis when declarations supply the same checked operation.
/// No auto-shrink (2026-08-15 drain fix): a shrink-when-sparse guard resizes
/// on every pop in a drain pattern — see `strategy_action`. Shrink stays
/// explicit (`TrimCap#`, a declared `op Shrink` binding).
fn synth_pop(seq_expr: &str, elem_ty: crate::ast::Type) -> Definition {
    Definition {
        name: "pop".to_string(),
        type_params: vec![],
        parameters: vec![],
        output_type: Some(OutputType::single(elem_ty.clone())),
        outputs: vec![elem_ty.clone()],
        contract: default_coll_contract(),
        body: vec![
            Statement::Guarded(
                Expr::BinaryOp(
                    crate::ast::BinaryOpKind::Le,
                    Box::new(Expr::Identifier("len".into())),
                    Box::new(Expr::Decimal(0)),
                ),
                vec![Statement::Trap],
            ),
            Statement::Assign(
                Expr::Identifier("len".into()),
                Expr::BinaryOp(
                    crate::ast::BinaryOpKind::Sub,
                    Box::new(Expr::Identifier("len".into())),
                    Box::new(Expr::Decimal(1)),
                ),
            ),
            Statement::Term(Some(Expr::Index(
                Box::new(seq_access(seq_expr)),
                Box::new(Expr::Identifier("len".into())),
            ))),
        ],
        metadata: Default::default(),
        derivation: None,
        modifiers: vec![],
        annotations: vec![],
        variadic_param: None,
        span: None,
        doc: Some("scaffolded by `coll` (ExtractFrom)".to_string()),
    }
}

fn default_coll_contract() -> Contract {
    Contract {
        pre_condition: Expr::Bool(true),
        post_condition: Expr::Bool(true),
        watchdog: None,
        explicit: false,
        post_authority: false,
        span: None,
    }
}

/// Synthesize the full member list for a `coll` type: the op-as-member
/// iteration ops, the construction/mutation members, and (for coll obj) the
/// default Grow/Shrink strategy entries appended to `operator_defs` by the
/// caller. Returns the members to store in `obj_members`.
///
/// The grow guard is wired only for `HeapGrowable` colls (a fixed `T[N]`
/// coll struct never grows — SPEC §8.10); a declared handle-only
/// `op Grow` binding wins over the default doubling. Shrink stays explicit
/// (`TrimCap#` / a declared `op Shrink` binding) — see `strategy_action`.
pub(crate) fn synthesize_members(
    td: &TypeDef,
    seq_expr: &str,
    elem_ty: crate::ast::Type,
    storage: CollStorage,
) -> Vec<TopLevel> {
    let mut members = Vec::new();
    let growable = storage == CollStorage::HeapGrowable;
    // The fixed N from a `T[N]` sequence member (fixed coll structs only).
    let fixed_n = td.body.slots.iter().find_map(|s| match &s.ty {
        crate::ast::Type::Vector(_, dims) => dims.first().and_then(|d| match d {
            crate::ast::Dimension::Anonymous(n) => Some(*n as i64),
            _ => None,
        }),
        _ => None,
    });
    // 2026-08-16 (Phase 3a): fixed `T[N]` colls get a constant-N Count (their
    // length == capacity == N, no hidden `len` slot). Growable coll obj's
    // Count reads the `len` slot as before.
    members.push(match fixed_n {
        Some(n) => TopLevel::TypeDefOperator(synth_op_count_fixed(n)),
        None => TopLevel::TypeDefOperator(synth_op_count()),
    });
    members.push(TopLevel::TypeDefOperator(synth_op_at(
        seq_expr,
        elem_ty.clone(),
    )));
    members.push(TopLevel::TypeDefOperator(synth_op_set_at(
        seq_expr,
        elem_ty.clone(),
        fixed_n,
    )));
    if growable {
        members.push(TopLevel::Definition(synth_init_empty(
            seq_expr,
            elem_ty.clone(),
            elem_ty.clone(),
        )));
        members.push(TopLevel::Definition(synth_push(
            seq_expr,
            elem_ty.clone(),
            Some(strategy_action(td, "Grow", default_grow_action())),
        )));
        members.push(TopLevel::Definition(synth_get(seq_expr, elem_ty.clone())));
        members.push(TopLevel::Definition(synth_pop(seq_expr, elem_ty.clone())));
        members.push(TopLevel::Definition(synth_init(seq_expr, elem_ty)));
    } else {
        // 2026-08-16 (Phase 3a): a fixed T[N] coll constructs through the
        // literal store path (construct_local_collection emits the inline
        // array writes directly), so no malloc-based Init/InitEmpty/InsertAt
        // members are synthesized — those would assign a Ptr to the array
        // field or write a nonexistent `len` slot. `op At`/Count/foreach stay.
    }
    // The op bindings (op InitEmpty: init_empty(#Lh), op InsertAt: push(#Lh,#Rh), ...)
    // live in operator_defs; they are appended by the caller.
    let _ = td;
    members
}

/// A synthesized `op Count() -> Int { term N; }` for a fixed `T[N]` coll —
/// its length is the compile-time N (SPEC §8.10: length == capacity == N).
fn synth_op_count_fixed(n: i64) -> Definition {
    Definition {
        name: "Count".to_string(),
        type_params: vec![],
        parameters: vec![],
        output_type: Some(OutputType::single(Type::int())),
        outputs: vec![Type::int()],
        contract: default_coll_contract(),
        body: vec![Statement::Term(Some(Expr::Decimal(n)))],
        metadata: Default::default(),
        derivation: None,
        modifiers: vec![],
        annotations: vec![],
        variadic_param: None,
        span: None,
        doc: Some("scaffolded by `coll` (fixed-length Count = N)".to_string()),
    }
}

/// Build the `operator_defs` bindings for a coll type: the op-name → member
/// function map. These are the bindings `construct_local_collection` and the
/// `<-`/`foreach` dispatch consult.
pub(crate) fn synthesize_bindings(_base: &str) -> Vec<crate::ast::top::OperatorBinding> {
    // 2026-08-15: the bindings are registered directly in the backend (see
    // emit_toplevel::register_coll_bindings) because an OperatorBinding's
    // `expr` must be a full function name and the existing resolution path
    // keys on `operator_defs`. This helper documents the shape; the real
    // registration is next to the coll member registration.
    Vec::new()
}

/// Build the `TypeDefBody` for a `coll` type including its synthesized
/// members, given the original body and the sequence-member derivation.
pub(crate) fn coll_body_with_members(
    td: &TypeDef,
    original: TypeDefBody,
    struct_types: &std::collections::HashMap<String, Vec<(String, crate::ast::Type)>>,
) -> TypeDefBody {
    let seq = derive_sequence_member(&original.slots, struct_types);
    let storage =
        coll_storage_mode(&original.slots, struct_types).unwrap_or(CollStorage::InlineFixed);
    let mut body = original;
    if let Some((seq_expr, elem_ty)) = seq {
        let members = synthesize_members(td, &seq_expr, elem_ty, storage);
        body.members.extend(members);
    }
    body
}

/// 2026-08-15 (coll plan §3.4): synthesize the op-as-member ops the
/// TYPECHECKER must see — `op Count`, `op At`, `op InsertAt`, `op ExtractFrom`,
/// `op CopyFrom`, `op Init`, `op InitEmpty`. The backend's `synthesize_members`
/// adds the full set; the typechecker only needs the op surface (element
/// types, push element type, iterability). Uses the SAME synthesis helpers so
/// the two never disagree. Element type comes from the sequence member; a
/// coll struct's fixed `T[N]` member has no element slot, so it gets Count
/// only (length is the constant N).
pub fn synthesize_members_for_check(
    td: &TypeDef,
    struct_slots: &std::collections::HashMap<String, Vec<(String, crate::ast::Type)>>,
) -> Vec<TopLevel> {
    // Derive the element type from the sequence member: a direct `Ptr<T>`
    // OR a nested buffer (`inner: ListBuffer<T>` whose slots contain a Ptr).
    let seq_ty = td.body.slots.iter().find_map(|s| match &s.ty {
        Type::Ptr(inner) => Some((s.name.clone(), (**inner).clone())),
        Type::Custom(n) | Type::Applied(n, _) => struct_slots.get(n).and_then(|fields| {
            fields.iter().find_map(|(f, t)| match t {
                Type::Ptr(inner) => Some((format!("{}.{}", s.name, f), (**inner).clone())),
                _ => None,
            })
        }),
        // 2026-08-16 (Phase 3a): a fixed `T[N]` sequence member gives the
        // typechecker the element type too — previously a coll struct got
        // Count only, so literal construction of a `coll struct` never saw
        // `op At`/`op Init`/`op InsertAt` and the backend fell to heap-seq.
        Type::Vector(inner, _) => Some((s.name.clone(), (**inner).clone())),
        _ => None,
    });
    let mut members = Vec::new();
    members.push(TopLevel::TypeDefOperator(synth_op_count()));
    let Some((seq_expr, elem_ty)) = seq_ty else {
        // coll struct (fixed T[N]): Count only — At/InsertAt need an element
        // store this slice; the validation errors on a Ptr coll struct, and a
        // T[N] member's At would be a constant-index read (future work).
        return members;
    };
    members.push(TopLevel::TypeDefOperator(synth_op_at(
        &seq_expr,
        elem_ty.clone(),
    )));
    members.push(TopLevel::TypeDefOperator(synth_op_set_at(
        &seq_expr,
        elem_ty.clone(),
        None,
    )));
    // op InsertAt(v: T) — the push element type the `<-` dispatch reads.
    members.push(TopLevel::TypeDefOperator(synth_insert_at_op(
        elem_ty.clone(),
    )));
    members.push(TopLevel::TypeDefOperator(synth_extract_from_op(
        elem_ty.clone(),
    )));
    members.push(TopLevel::TypeDefOperator(synth_copy_from_op(
        elem_ty.clone(),
    )));
    // op Init(v: T) — literal construction (first element).
    members.push(TopLevel::TypeDefOperator(synth_init_op(elem_ty)));
    members.push(TopLevel::TypeDefOperator(synth_init_empty_op()));
    members
}

fn synth_insert_at_op(elem_ty: Type) -> Definition {
    Definition {
        name: "InsertAt".to_string(),
        type_params: vec![],
        parameters: vec![("v".to_string(), elem_ty)],
        output_type: None,
        outputs: vec![],
        contract: default_coll_contract(),
        body: vec![],
        metadata: Default::default(),
        derivation: None,
        modifiers: vec![],
        annotations: vec![],
        variadic_param: None,
        span: None,
        doc: Some("scaffolded by `coll` (InsertAt)".to_string()),
    }
}

fn synth_extract_from_op(elem_ty: Type) -> Definition {
    Definition {
        name: "ExtractFrom".to_string(),
        type_params: vec![],
        parameters: vec![],
        output_type: Some(OutputType::single(elem_ty)),
        outputs: vec![],
        contract: default_coll_contract(),
        body: vec![],
        metadata: Default::default(),
        derivation: None,
        modifiers: vec![],
        annotations: vec![],
        variadic_param: None,
        span: None,
        doc: Some("scaffolded by `coll` (ExtractFrom)".to_string()),
    }
}

fn synth_copy_from_op(elem_ty: Type) -> Definition {
    Definition {
        name: "CopyFrom".to_string(),
        type_params: vec![],
        parameters: vec![],
        output_type: Some(OutputType::single(elem_ty)),
        outputs: vec![],
        contract: default_coll_contract(),
        body: vec![],
        metadata: Default::default(),
        derivation: None,
        modifiers: vec![],
        annotations: vec![],
        variadic_param: None,
        span: None,
        doc: Some("scaffolded by `coll` (CopyFrom)".to_string()),
    }
}

fn synth_init_op(elem_ty: Type) -> Definition {
    Definition {
        name: "Init".to_string(),
        type_params: vec![],
        parameters: vec![("v".to_string(), elem_ty)],
        output_type: None,
        outputs: vec![],
        contract: default_coll_contract(),
        body: vec![],
        metadata: Default::default(),
        derivation: None,
        modifiers: vec![],
        annotations: vec![],
        variadic_param: None,
        span: None,
        doc: Some("scaffolded by `coll` (Init)".to_string()),
    }
}

fn synth_init_empty_op() -> Definition {
    Definition {
        name: "InitEmpty".to_string(),
        type_params: vec![],
        parameters: vec![],
        output_type: None,
        outputs: vec![],
        contract: default_coll_contract(),
        body: vec![],
        metadata: Default::default(),
        derivation: None,
        modifiers: vec![],
        annotations: vec![],
        variadic_param: None,
        span: None,
        doc: Some("scaffolded by `coll` (InitEmpty)".to_string()),
    }
}

// Re-export TypeParam for the caller.
#[allow(unused)]
fn _type_param_usage(_p: TypeParam) {}
