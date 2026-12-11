// ── Coll storage + ownership (2026-12-10, type-facts plan) ──────────────
// The plan `.opencode/plans/2026-12-10-type-facts-storage-class.md` §3 Stage 1.
//
// WHY THIS MODULE EXISTS: the derivation of a `coll`'s storage class lived in
// `backend::llvm::coll_scaffold`, so the frontend passes that need the same
// fact (`hir::owned_storage`, `analysis::defn_liveness`) could not reach it and
// each re-derived it from Briev type NAMES (Golden Rule 19). Moving the
// derivation here gives every consumer ONE implementation. SPEC §8.10 is the
// authority: the author writes the storage shape (the one sequence member) and
// the compiler owns the rest.
//
// TWO FACTS, NOT ONE (§8 of the plan):
//   * `owns_heap_storage` — semantic: does this value own a heap block? It is
//     decided from the declaration and SURVIVES materialisation; release and
//     liveness passes read this one.
//   * `::StorageClass` (emit layer) — frozen, per point: what did the compiler
//     make of it? It may answer `NotMaterialized`. No pass may read it.
//
// TO UNDO: delete this module, restore the two functions to `coll_scaffold`, and
// return `owned_storage` to its `is_string`/`is_list` helpers.

use crate::ast::Type;
use crate::ast::top::TypeDefSlot;
use std::collections::HashMap;

/// The storage the compiler chooses for a `coll` (SPEC §8.10 — "storage is
/// the compiler's choice"; `seq coll` forces the contiguous element block).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CollStorage {
    /// Growable `Ptr<T>` sequence — a heap block `[data, cap, len]`. Never
    /// pooled (the value must outlive the creating scope). `seq` is already
    /// satisfied: the data buffer IS one contiguous block.
    HeapGrowable,
    /// Fixed `T[N]` sequence — an inline array. May pool (unpack to columns)
    /// when zero/literal-initialized as a named instance; `seq` forbids the
    /// columnar layout (inline only).
    InlineFixed,
}

/// Classify a coll type's storage from its one sequence member.
pub fn coll_storage_mode(
    slots: &[TypeDefSlot],
    struct_types: &std::collections::HashMap<String, Vec<(String, crate::ast::Type)>>,
) -> Option<CollStorage> {
    let seq = derive_sequence_member(slots, struct_types)?;
    // The sequence member's element store: Ptr<T> (growable) vs T[N] (fixed).
    for slot in slots {
        match &slot.ty {
            Type::Ptr(_) => return Some(CollStorage::HeapGrowable),
            Type::Vector(..) => return Some(CollStorage::InlineFixed),
            // Nested buffer (`inner: ListBuffer<T>`) — resolve its store.
            Type::Custom(n) | Type::Applied(n, _) => {
                if let Some(fields) = struct_types.get(n) {
                    if fields.iter().any(|(_, t)| matches!(t, Type::Ptr(_))) {
                        return Some(CollStorage::HeapGrowable);
                    }
                }
                return Some(CollStorage::InlineFixed);
            }
            _ => {}
        }
    }
    let _ = seq;
    None
}

/// Derive the sequence member's access path and element type from a coll
/// type's declared slots.
///
/// - `data: Ptr<T>` → seq expr `data`, elem `T` (direct pointer member).
/// - `inner: ListBuffer<T>` (a struct whose first slot is `data: Ptr<T>`) →
///   seq expr `inner.data`, elem `T` (nested buffer, one level).
/// - `T[N]` array → seq expr `data`, elem `T` (coll struct).
///
/// `struct_types` resolves a nested buffer's slots (one level). Returns
/// `(seq_expr, elem_ty)` or None if no single sequence member.
pub fn derive_sequence_member(
    slots: &[TypeDefSlot],
    struct_types: &std::collections::HashMap<String, Vec<(String, crate::ast::Type)>>,
) -> Option<(String, crate::ast::Type)> {
    let mut seq: Option<(String, crate::ast::Type)> = None;
    for slot in slots {
        let derived = match &slot.ty {
            // `data: Ptr<T>` — the sequence is the pointer; elements are `T`.
            Type::Ptr(inner) => Some((slot.name.clone(), (**inner).clone())),
            // `inner: ListBuffer<T>` — a nested struct whose first slot is a
            // `data: Ptr<T>`. Sequence path is `inner.data`, elem `T`.
            Type::Custom(n) => {
                // Resolve the nested struct's slots (one level) for a Ptr.
                struct_types.get(n).and_then(|fields| {
                    fields
                        .iter()
                        .find(|(_, t)| matches!(t, Type::Ptr(_)))
                        .map(|(field, ptr_ty)| {
                            let elem = match ptr_ty {
                                Type::Ptr(inner) => (**inner).clone(),
                                _ => Type::int(),
                            };
                            (format!("{}.{}", slot.name, field), elem)
                        })
                })
            }
            Type::Applied(n, args) => {
                struct_types.get(n).and_then(|fields| {
                    fields
                        .iter()
                        .find(|(_, t)| matches!(t, Type::Ptr(_)))
                        .map(|(field, _)| {
                            // elem from the applied type's arg (ListBuffer<T> → T)
                            let elem = args.first().cloned().unwrap_or_else(Type::int);
                            (format!("{}.{}", slot.name, field), elem)
                        })
                })
            }
            // 2026-08-16 (Phase 3a, coll struct literal): a fixed `T[N]`
            // sequence member — `coll struct Fixed { data: Int[4] }`. The
            // sequence is the inline array; elements are the inner type. This
            // is the arm that makes a `coll struct` derive (previously it
            // returned None and fell to the heap-seq literal path, which
            // misaligned the inline array reads by the [len] header).
            Type::Vector(inner, _) => Some((slot.name.clone(), (**inner).clone())),
            _ => None,
        };
        if derived.is_some() {
            if seq.is_some() {
                return None; // two sequence members — validation catches it too
            }
            seq = derived;
        }
    }
    seq
}

/// What a value of this type is responsible for owning.
///
/// Deliberately not `StorageClass` (SPEC §17.2): that answers "what did the
/// compiler make of it", which may be nothing, and is a per-point frozen fact.
/// This answers "does this value own a heap block", which is a property of the
/// declaration and does not change under materialisation.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ownership {
    /// Owns a heap block it must release (a growable `coll`, `String`).
    Owned,
    /// No heap block of its own (an inline `T[N]` sequence, a scalar).
    Inline,
    /// A view over someone else's storage. Reserved for the borrowed-return
    /// work; nothing produces it yet.
    Borrowed,
    /// The classifier could not place it. MUST be treated conservatively by
    /// callers and must never be read as `Inline` (a wrong `Inline` drops a
    /// release and leaks).
    Unknown,
}

/// The declared shape of a type, as seen by whichever phase asks.
///
/// Implementors: the HIR (from `HirProgram::type_defs`, `HirTypeDefKind::Object
/// /Struct { fields }` and `is_coll`), and the backend (from `ctx.struct_types`
/// plus its coll registry). The trait exists so one derivation serves both
/// without the universe — `ResolvedType::fields` is always empty.
pub trait TypeShapes {
    /// The type's declared slots, if it is a declared `obj`/`struct`.
    fn slots_of(&self, name: &str) -> Option<&[TypeDefSlot]>;
    /// Nested one-level slot lookup for `inner: ListBuffer<T>`-style members.
    fn nested_map(&self) -> &HashMap<String, Vec<(String, Type)>>;
    /// Is this a `coll` declaration (SPEC §8.10)?
    fn is_coll(&self, name: &str) -> bool;
}

/// The arms `::StorageClass` can report (SPEC §17.2), with **append-only**
/// discriminants: add new arms, never renumber (the pattern
/// `config/syscall-table.toml` follows — `storage_class_table_matches_variants`
/// fails if the table and this enum drift).
///
/// This is the FROZEN, per-point answer — what the compiler made of a value — and
/// it may be `NotMaterialized`. It is deliberately a different fact from
/// `Ownership` (see the module header).
///
/// The arms also answer the one question with consequences — *may I free this?*:
/// `HeapGrowable` yes (the program owns it), `Static` no (compile-time storage),
/// `InlineFixed` has no separate allocation, `NotMaterialized` has nothing to
/// free, `Unknown` must not be assumed.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StorageClassArm {
    /// No storage of its own at this point: the compiler removed the collection
    /// or never needed to build it. True whether it was folded away or was never
    /// created, which is why it is not called "dematerialised".
    NotMaterialized = 1,
    InlineFixed = 2,
    HeapGrowable = 3,
    /// The compiler could not classify the value. Kept distinct from
    /// `NotMaterialized`: "I cannot tell" is not "there is nothing".
    Unknown = 4,
    /// 2026-12-10 (Stage 2b): storage exists at COMPILE time — a string literal's
    /// `.rodata`, a global, or any pointer the program did not allocate for this
    /// value. The storage is real but NOT the program's to free.
    /// This was previously reported as `NotMaterialized`, which claimed there was
    /// no storage at all; that was factually wrong for literals.
    Static = 5,
}

impl StorageClassArm {
    /// The integer `x::StorageClass` evaluates to.
    pub fn number(self) -> i64 {
        self as i64
    }

    /// Every arm, for the table-sync gate.
    pub const ALL: [StorageClassArm; 5] = [
        StorageClassArm::NotMaterialized,
        StorageClassArm::InlineFixed,
        StorageClassArm::HeapGrowable,
        StorageClassArm::Unknown,
        StorageClassArm::Static,
    ];

    /// The name the config table uses for this arm.
    pub fn table_name(self) -> &'static str {
        match self {
            StorageClassArm::NotMaterialized => "NotMaterialized",
            StorageClassArm::InlineFixed => "InlineFixed",
            StorageClassArm::HeapGrowable => "HeapGrowable",
            StorageClassArm::Unknown => "Unknown",
            StorageClassArm::Static => "Static",
        }
    }
}

/// Declared ownership rows for compiler-owned primordials.
///
/// `String` is the only primordial that owns heap storage today; `Int`, `Bool`
/// and the rest carry values. This table is the ONE place a primordial name is
/// matched for ownership — beside where `analysis::storage_class` already lists
/// `Int`/`Bool`. "Zero names" is unachievable while primordials are
/// compiler-named, so the rule is: confined to one declared table, never a
/// per-pass guess.
pub fn primordial_ownership(name: &str) -> Option<Ownership> {
    match name {
        "String" => Some(Ownership::Owned),
        _ => None,
    }
}

/// Does a value of this type own a heap block it is responsible for?
///
/// Answers from the DECLARATION (primordial table, then `coll` storage shape),
/// never from layout and never from materialisation.
pub fn owns_heap_storage(ty: &Type, shapes: &impl TypeShapes) -> Ownership {
    let name = match ty {
        Type::Custom(n) | Type::Applied(n, _) | Type::Generic(n, _) => n,
        _ => return Ownership::Unknown,
    };
    if let Some(row) = primordial_ownership(name) {
        return row;
    }
    if !shapes.is_coll(name) {
        return Ownership::Unknown;
    }
    let Some(slots) = shapes.slots_of(name) else {
        return Ownership::Unknown;
    };
    match coll_storage_mode(slots, shapes.nested_map()) {
        Some(CollStorage::HeapGrowable) => Ownership::Owned,
        Some(CollStorage::InlineFixed) => Ownership::Inline,
        None => Ownership::Unknown,
    }
}

/// Which release primitive a released owner needs.
///
/// This is a REPRESENTATION distinction, deliberately not part of `Ownership`:
/// two types can both own heap storage and still need different releases (a
/// `String` frees a header; a growable `coll` goes through `coll_destroy`, an
/// object free plus an arena-aware data free). `owns_heap_storage` collapses
/// that on purpose — it answers "must I release this?", this answers "how?".
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OwnedKind {
    /// `String`: a header plus its bytes.
    Str,
    /// A growable `coll`: object free + arena-aware data free.
    Coll,
}

/// The release kind for a value of this type, or `None` when it owns nothing.
///
/// Derived, never name-matched: the primordial table decides `Str`, a declared
/// `coll` with growable storage decides `Coll`. The direction is conservative —
/// `Inline` and `Unknown` both return `None`, so a classifier gap can only skip
/// an optimisation, never call the wrong releaser.
pub fn owned_kind(ty: &Type, shapes: &impl TypeShapes) -> Option<OwnedKind> {
    if owns_heap_storage(ty, shapes) != Ownership::Owned {
        return None;
    }
    let name = match ty {
        Type::Custom(n) | Type::Applied(n, _) | Type::Generic(n, _) => n,
        _ => return None,
    };
    if primordial_ownership(name) == Some(Ownership::Owned) {
        return Some(OwnedKind::Str);
    }
    shapes.is_coll(name).then_some(OwnedKind::Coll)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    /// A hand-built shape table, so the predicate is tested without a compiler
    /// run. Mirrors what the HIR adapter supplies.
    struct Fake {
        slots: HashMap<String, Vec<TypeDefSlot>>,
        nested: HashMap<String, Vec<(String, Type)>>,
        colls: HashSet<String>,
    }

    fn slot(name: &str, ty: Type) -> TypeDefSlot {
        TypeDefSlot {
            name: name.to_string(),
            ty,
            bit_range: None,
        }
    }

    fn fake() -> Fake {
        let mut slots: HashMap<String, Vec<TypeDefSlot>> = HashMap::new();
        let mut nested: HashMap<String, Vec<(String, Type)>> = HashMap::new();
        let mut colls = HashSet::new();

        // struct ListBuffer<T> { data: Ptr<T> }
        nested.insert(
            "ListBuffer".into(),
            vec![("data".into(), Type::Ptr(Box::new(Type::int())))],
        );
        // coll obj List<T> { inner: ListBuffer<T> }
        slots.insert(
            "List".into(),
            vec![slot("inner", Type::Custom("ListBuffer".into()))],
        );
        colls.insert("List".into());

        // coll struct Fixed<T, N> { data: T[N] }
        slots.insert(
            "Fixed".into(),
            vec![slot(
                "data",
                Type::Vector(
                    Box::new(Type::int()),
                    vec![crate::ast::Dimension::Anonymous(4)],
                ),
            )],
        );
        colls.insert("Fixed".into());

        // A user-declared growable coll — no compiler change required.
        slots.insert(
            "Queue".into(),
            vec![slot("inner", Type::Custom("ListBuffer".into()))],
        );
        colls.insert("Queue".into());

        // A plain struct that happens to hold a Ptr — NOT a coll, so NOT owned.
        slots.insert(
            "Scratch".into(),
            vec![slot("p", Type::Ptr(Box::new(Type::int())))],
        );
        nested.insert(
            "Scratch".into(),
            vec![("p".into(), Type::Ptr(Box::new(Type::int())))],
        );

        Fake {
            slots,
            nested,
            colls,
        }
    }

    impl TypeShapes for Fake {
        fn slots_of(&self, name: &str) -> Option<&[TypeDefSlot]> {
            self.slots.get(name).map(|v| v.as_slice())
        }
        fn nested_map(&self) -> &HashMap<String, Vec<(String, Type)>> {
            &self.nested
        }
        fn is_coll(&self, name: &str) -> bool {
            self.colls.contains(name)
        }
    }

    /// Invariant 1 + 12: a growable `coll` owns heap storage, including an
    /// APPLIED `List<Int>` and a user-declared coll that no compiler edit was
    /// made for.
    #[test]
    fn growable_coll_owns_heap_storage() {
        let f = fake();
        assert_eq!(
            owns_heap_storage(&Type::Applied("List".into(), vec![Type::int()]), &f),
            Ownership::Owned
        );
        assert_eq!(
            owns_heap_storage(&Type::Applied("Queue".into(), vec![Type::int()]), &f),
            Ownership::Owned,
            "a user-declared coll needs no compiler change"
        );
    }

    /// Invariant 1: an inline `T[N]` coll owns nothing of its own.
    #[test]
    fn inline_coll_is_inline() {
        let f = fake();
        assert_eq!(
            owns_heap_storage(&Type::Applied("Fixed".into(), vec![Type::int()]), &f),
            Ownership::Inline
        );
    }

    /// The one primordial row: `String` owns; scalars do not.
    #[test]
    fn string_owns_and_int_does_not() {
        let f = fake();
        assert_eq!(
            owns_heap_storage(&Type::Custom("String".into()), &f),
            Ownership::Owned
        );
        assert_eq!(
            owns_heap_storage(&Type::Custom("Int".into()), &f),
            Ownership::Unknown,
            "an unowned primitive is Unknown, not Inline — Unknown must stay conservative"
        );
    }

    /// Invariant 7: a non-coll struct with a `Ptr` field is NOT owned, and an
    /// unplaceable type is `Unknown`, never `Inline`.
    #[test]
    fn unknown_is_not_inline() {
        let f = fake();
        assert_eq!(
            owns_heap_storage(&Type::Custom("Scratch".into()), &f),
            Ownership::Unknown
        );
        assert_eq!(
            owns_heap_storage(&Type::Custom("NoSuchType".into()), &f),
            Ownership::Unknown
        );
    }
    #[test]
    fn owned_kind_distinguishes_string_from_growable_coll() {
        // Two owned types, two releasers. A `String` frees a header; a growable
        // coll goes through `coll_destroy`. Collapsing them (as `Ownership`
        // deliberately does) would call the wrong release.
        let shapes = fake();
        assert_eq!(
            owned_kind(&Type::Custom("String".into()), &shapes),
            Some(OwnedKind::Str)
        );
        assert_eq!(
            owned_kind(&Type::Generic("List".into(), vec![]), &shapes),
            Some(OwnedKind::Coll)
        );
        // A user-declared growable coll: no compiler change required.
        assert_eq!(
            owned_kind(&Type::Custom("Queue".into()), &shapes),
            Some(OwnedKind::Coll)
        );
    }

    #[test]
    fn owned_kind_is_none_for_everything_that_owns_nothing() {
        // The conservative direction: `Inline` and `Unknown` both say "no
        // release", so a classifier gap can never select a releaser.
        let shapes = fake();
        assert_eq!(
            owned_kind(&Type::Custom("Fixed".into()), &shapes),
            None,
            "an inline coll has no separate allocation"
        );
        assert_eq!(owned_kind(&Type::Custom("Scratch".into()), &shapes), None);
        assert_eq!(owned_kind(&Type::int(), &shapes), None);
        assert_eq!(
            owned_kind(&Type::Custom("NeverDeclared".into()), &shapes),
            None
        );
    }
}

#[cfg(test)]
mod storage_class_table_tests {
    use super::*;

    /// Invariant 13: the config table and the compiler enum are in sync, and the
    /// numbers are append-only (renumbering an arm would silently change what
    /// every existing program comparing `::StorageClass` sees).
    #[test]
    fn storage_class_table_matches_variants() {
        let table: toml::Value = toml::from_str(include_str!("../../config/storage-class.toml"))
            .expect("config/storage-class.toml must parse");
        let rows = table
            .get("arms")
            .and_then(|a| a.as_table())
            .expect("config/storage-class.toml needs an [arms] table");

        assert_eq!(
            rows.len(),
            StorageClassArm::ALL.len(),
            "the table must have exactly one row per arm"
        );
        for arm in StorageClassArm::ALL {
            let row = rows
                .get(arm.table_name())
                .unwrap_or_else(|| panic!("missing arm {}", arm.table_name()));
            let n = row
                .get("n")
                .and_then(|v| v.as_integer())
                .expect("each row needs n");
            assert_eq!(
                n,
                arm.number(),
                "arm {} is numbered {n} in config but {} in the compiler (append-only: never renumber)",
                arm.table_name(),
                arm.number()
            );
        }
    }
}
