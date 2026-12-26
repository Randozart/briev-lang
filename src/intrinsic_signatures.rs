// ── Intrinsic Signature Registry ────────────────────────────────────────
// 2026-07-14: Generic operations. Types inferred from arguments.
// Adding a new intrinsic: add one arm here + one arm in execute_intrinsic().
// Every generic op uses vec![] for param_types — type is inferred.
//
// 2026-07-15: ReturnKind replaces return_type: Option<Type> for
// backend-agnostic type dispatch. Native("Int") means "backend's native
// integer type" — LLVM maps to i64 { primitive <~ Int, bytes <~ 8 }.
// Inferred means polymorphic (return matches argument type).

use crate::ast::{Expr, Type};

/// Atomic ordering arguments follow the value operands. Address-based and
/// element-addressed CAS additionally accept a failure order.
pub(crate) fn atomic_ordering_start(name: &str) -> Option<usize> {
    match name {
        "Fence#" => Some(0),
        "AtomicLoad#" => Some(1),
        "AtomicLoadN#" | "AtomicStore#" | "AtomicAdd#" | "AtomicSub#" | "AtomicXchg#"
        | "AtomicAnd#" | "AtomicOr#" | "AtomicXor#" => Some(2),
        "AtomicStoreN#" | "AtomicCas#" => Some(3),
        "AtomicAddAt#" | "AtomicSubAt#" | "AtomicXchgAt#" => Some(3),
        "AtomicCasAt#" => Some(4),
        _ => None,
    }
}

pub(crate) fn is_atomic_ordering_position(name: &str, index: usize) -> bool {
    let Some(start) = atomic_ordering_start(name) else {
        return false;
    };
    index == start || (matches!(name, "AtomicCas#" | "AtomicCasAt#") && index == start + 1)
}

pub(crate) fn atomic_ordering_word(expr: &Expr) -> Option<&str> {
    match expr {
        Expr::Identifier(word)
            if matches!(
                word.as_str(),
                "relaxed" | "acquire" | "release" | "bartered" | "seq"
            ) =>
        {
            Some(word)
        }
        _ => None,
    }
}

/// The front-end spelling of a memory ordering. Backends map these words to
/// their target's strongest available equivalent; the ordering itself is a
/// semantic request, never a tuning knob.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AtomicOrder {
    Relaxed,
    Acquire,
    Release,
    Bartered,
    Seq,
}

impl AtomicOrder {
    pub(crate) fn from_word(word: &str) -> Option<Self> {
        match word {
            "relaxed" => Some(Self::Relaxed),
            "acquire" => Some(Self::Acquire),
            "release" => Some(Self::Release),
            "bartered" => Some(Self::Bartered),
            "seq" => Some(Self::Seq),
            _ => None,
        }
    }

    pub(crate) fn from_expr(expr: &Expr) -> Option<Self> {
        Self::from_word(atomic_ordering_word(expr)?)
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Relaxed => "relaxed",
            Self::Acquire => "acquire",
            Self::Release => "release",
            Self::Bartered => "bartered",
            Self::Seq => "seq",
        }
    }
}

/// Reject extra arguments and unsupported ordering words on the ordering-bearing
/// atomics. CAS pairs are checked by [`check_cas_ordering`] immediately after.
pub(crate) fn validate_atomic_orderings(
    name: &str,
    args: &[Expr],
) -> Result<(), crate::errors::TypeError> {
    let Some(start) = atomic_ordering_start(name) else {
        return Ok(());
    };
    if matches!(name, "AtomicCas#" | "AtomicCasAt#") {
        return Ok(());
    }
    let max = start + 1;
    if args.len() > max {
        return Err(crate::errors::TypeError::TypeMismatch {
            expected: format!("at most {max} arguments"),
            found: format!("{} arguments", args.len()),
            context: format!("call to '{name}'"),
        });
    }
    if let Some(order_expr) = args.get(start) {
        let Some(order) = AtomicOrder::from_expr(order_expr) else {
            return Err(crate::errors::TypeError::TypeMismatch {
                expected: "relaxed, acquire, release, bartered or seq".into(),
                found: order_expr.to_string(),
                context: format!("ordering of '{name}'"),
            });
        };
        // A read cannot release and a write cannot acquire. Rejecting these
        // before codegen prevents invalid native IR rather than leaving the
        // backend to diagnose an impossible instruction.
        let read_only = matches!(name, "AtomicLoad#" | "AtomicLoadN#");
        if read_only && matches!(order, AtomicOrder::Release | AtomicOrder::Bartered) {
            return Err(crate::errors::TypeError::TypeMismatch {
                expected: "relaxed, acquire or seq for an atomic load".into(),
                found: order.word().into(),
                context: format!("ordering of '{name}'"),
            });
        }
        let write_only = matches!(name, "AtomicStore#" | "AtomicStoreN#");
        if write_only && matches!(order, AtomicOrder::Acquire | AtomicOrder::Bartered) {
            return Err(crate::errors::TypeError::TypeMismatch {
                expected: "relaxed, release or seq for an atomic store".into(),
                found: order.word().into(),
                context: format!("ordering of '{name}'"),
            });
        }
    }
    Ok(())
}

/// The width-parameterized atomic load/store require a compile-time width:
/// LLVM and PTX atomic instructions encode the width in the opcode. Rejecting
/// a dynamic or unsupported width here keeps a typo from silently becoming an
/// 8-byte access in the emitter (#276).
pub(crate) fn validate_atomic_width(
    name: &str,
    args: &[Expr],
) -> Result<(), crate::errors::TypeError> {
    let (index, label) = match name {
        "AtomicLoadN#" => (1, "AtomicLoadN#"),
        "AtomicStoreN#" => (2, "AtomicStoreN#"),
        _ => return Ok(()),
    };
    let Some(width) = args.get(index) else {
        return Ok(());
    };
    const SUPPORTED: &[i64] = &[1, 2, 4, 8];
    match width {
        Expr::Decimal(bytes) if SUPPORTED.contains(bytes) => Ok(()),
        Expr::Decimal(bytes) => Err(crate::errors::TypeError::TypeMismatch {
            expected: "atomic byte width 1, 2, 4 or 8".into(),
            found: bytes.to_string(),
            context: format!("width of '{label}'"),
        }),
        other => Err(crate::errors::TypeError::TypeMismatch {
            expected: "literal atomic byte width 1, 2, 4 or 8".into(),
            found: other.to_string(),
            context: format!("width of '{label}'"),
        }),
    }
}

/// Failed CAS only reads the location. Derive a legal read order from the
/// success order when the caller omits failure ordering (#276, 2026-12-16).
pub(crate) fn default_cas_failure_order(success: &str) -> &str {
    match success {
        "release" => "relaxed",
        "bartered" => "acquire",
        order => order,
    }
}

pub(crate) fn check_cas_ordering(
    name: &str,
    args: &[Expr],
) -> Result<(), crate::errors::TypeError> {
    let (start, max) = match name {
        "AtomicCas#" => (3, 5),
        "AtomicCasAt#" => (4, 6),
        _ => return Ok(()),
    };
    if args.len() > max {
        return Err(crate::errors::TypeError::TypeMismatch {
            expected: format!("at most {max} arguments"),
            found: format!("{} arguments", args.len()),
            context: format!("call to '{name}'"),
        });
    }
    let Some(success) = args.get(start) else {
        return Ok(());
    };
    let Some(success) = atomic_ordering_word(success) else {
        return Err(crate::errors::TypeError::TypeMismatch {
            expected: "relaxed, acquire, release, bartered or seq".into(),
            found: success.to_string(),
            context: format!("success ordering of '{name}'"),
        });
    };
    let Some(failure) = args.get(start + 1) else {
        return Ok(());
    };
    let permitted = match default_cas_failure_order(success) {
        "seq" => &["relaxed", "acquire", "seq"][..],
        "acquire" => &["relaxed", "acquire"][..],
        _ => &["relaxed"][..],
    };
    if atomic_ordering_word(failure).is_some_and(|word| permitted.contains(&word)) {
        return Ok(());
    }
    Err(crate::errors::TypeError::TypeMismatch {
        expected: permitted.join(", "),
        found: failure.to_string(),
        context: format!("failure ordering of '{name}' with '{success}' on success"),
    })
}

/// How an intrinsic's return type is determined.
/// 2026-07-15: Backend-agnostic type dispatch.
#[derive(Debug, Clone, PartialEq)]
pub enum ReturnKind {
    /// Backend-native type — exact representation depends on target.
    /// LLVM: Int → i64 { primitive <~ Int, bytes <~ 8 }
    ///       Float → double { primitive <~ Float, bytes <~ 8 }
    Native(&'static str),
    /// Result exactly preserves the first operand, including refinements.
    FirstArgument,
    /// Requires operation-specific inference, e.g. a callback's return type.
    Inferred,
    /// Fixed concrete type (pointer, void, etc.).
    Exact(Type),
    /// 2026-08-17 (plan 2026-08-17-error-intrinsic-piggybank-hashmap-completion.md):
    /// the intrinsic NEVER returns (e.g. `Error#`). A body ending in a Never
    /// call typechecks as any return type without a trailing `term`.
    Never,
}

/// The signature of a compiler-known # intrinsic.
pub struct Signature {
    pub name: &'static str,
    pub parameters: Vec<(&'static str, Type)>,
    pub return_kind: ReturnKind,
    /// If true, this intrinsic has observable side effects (DCE guard).
    pub observable: bool,
    /// If true, this intrinsic accepts additional arguments beyond declared
    /// parameters (e.g., SysCall# takes num + up to 6 more). Default false.
    /// 2026-07-26: Added for variadic intrinsics to avoid false arity errors.
    pub variadic: bool,
}

/// Look up the signature of a # intrinsic by name.
pub fn get_intrinsic_signature(name: &str) -> Option<Signature> {
    match name {
        // 2026-08-17 (plan 2026-08-17-error-intrinsic-piggybank-hashmap-completion.md):
        // `Error#("msg")` is a COMPILE-TIME failure — a reachable error means
        // the program does not compile (the message is the diagnostic); a
        // provably-unreachable one is dead code, eliminated. The typechecker
        // handles the reachability + message; this registers the name so
        // `infer_call` routes to it and Never makes an error-only body
        // typecheck as any return type.
        "Error#" => Some(Signature {
            name: "Error#",
            parameters: vec![("message", Type::string())],
            return_kind: ReturnKind::Never,
            observable: false,
            variadic: false,
        }),
        // ── Arithmetic (return matches input type) ────────────────────
        "Add#" => Some(Signature {
            name: "Add#",
            parameters: vec![],
            return_kind: ReturnKind::FirstArgument,
            observable: false,
            variadic: false,
        }),
        "Sub#" => Some(Signature {
            name: "Sub#",
            parameters: vec![],
            return_kind: ReturnKind::FirstArgument,
            observable: false,
            variadic: false,
        }),
        "Mul#" => Some(Signature {
            name: "Mul#",
            parameters: vec![],
            return_kind: ReturnKind::FirstArgument,
            observable: false,
            variadic: false,
        }),
        "Div#" => Some(Signature {
            name: "Div#",
            parameters: vec![],
            return_kind: ReturnKind::FirstArgument,
            observable: false,
            variadic: false,
        }),
        "Rem#" => Some(Signature {
            name: "Rem#",
            parameters: vec![],
            return_kind: ReturnKind::FirstArgument,
            observable: false,
            variadic: false,
        }),
        "Neg#" => Some(Signature {
            name: "Neg#",
            parameters: vec![],
            return_kind: ReturnKind::FirstArgument,
            observable: false,
            variadic: false,
        }),
        "Abs#" => Some(Signature {
            name: "Abs#",
            parameters: vec![],
            return_kind: ReturnKind::FirstArgument,
            observable: false,
            variadic: false,
        }),

        // ── Comparison (returns Bool, but type-inferred) ──────────────
        "Eq#" => Some(Signature {
            name: "Eq#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "Neq#" => Some(Signature {
            name: "Neq#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "Lt#" => Some(Signature {
            name: "Lt#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "Gt#" => Some(Signature {
            name: "Gt#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "Le#" => Some(Signature {
            name: "Le#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "Ge#" => Some(Signature {
            name: "Ge#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),

        // ── Bitwise (return matches input type) ─────────────────────────
        "BitAnd#" => Some(Signature {
            name: "BitAnd#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "BitOr#" => Some(Signature {
            name: "BitOr#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "BitXor#" => Some(Signature {
            name: "BitXor#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "Shl#" => Some(Signature {
            name: "Shl#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "Shr#" => Some(Signature {
            name: "Shr#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "BitNot#" => Some(Signature {
            name: "BitNot#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        // ── Bit manipulation (SPEC §17.3; vocab:260 lists the names, the
        //   signatures were the gap) ───────────────────────────────────────
        "BitReverse#" => Some(Signature {
            name: "BitReverse#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "Popcount#" => Some(Signature {
            name: "Popcount#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "LeadingZeros#" => Some(Signature {
            name: "LeadingZeros#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "TrailingZeros#" => Some(Signature {
            name: "TrailingZeros#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        // 2026-12-05 (C-intrinsic tier W1, plan §D-A1/D-A2): rotate and
        // byteswap. Registry keeps `parameters: vec![]` (exact type equality in
        // the typechecker would reject Int32/Bit<32> callers); the minimum
        // arity is declared in `declared_min_arity`.
        "RotateLeft#" => Some(Signature {
            name: "RotateLeft#",
            parameters: vec![],
            return_kind: ReturnKind::FirstArgument,
            observable: false,
            variadic: false,
        }),
        "RotateRight#" => Some(Signature {
            name: "RotateRight#",
            parameters: vec![],
            return_kind: ReturnKind::FirstArgument,
            observable: false,
            variadic: false,
        }),
        "ByteSwap#" => Some(Signature {
            name: "ByteSwap#",
            parameters: vec![],
            return_kind: ReturnKind::FirstArgument,
            observable: false,
            variadic: false,
        }),
        // 2026-12-05 (C-intrinsic tier W2, plan §D-A3/D-A4/D-A5): the integer
        // arithmetic tier — widening multiply high, overflow-checked
        // arithmetic (C23 <stdckdint.h>), and saturating float→int.
        //
        // Overflow is TWO names per operation, not one tuple: Briev tuples are
        // malloc'd heap images, so `(Int, Bool)` would allocate per call. Both
        // names lower from the SAME `llvm.s*.with.overflow` call (pure, so
        // EarlyCSE merges the pair at a shared site).
        "MulHigh#" => Some(Signature {
            name: "MulHigh#",
            parameters: vec![],
            return_kind: ReturnKind::FirstArgument,
            observable: false,
            variadic: false,
        }),
        "UMulHigh#" => Some(Signature {
            name: "UMulHigh#",
            parameters: vec![],
            return_kind: ReturnKind::FirstArgument,
            observable: false,
            variadic: false,
        }),
        "AddOverflow#" => Some(Signature {
            name: "AddOverflow#",
            parameters: vec![],
            return_kind: ReturnKind::FirstArgument,
            observable: false,
            variadic: false,
        }),
        "SubOverflow#" => Some(Signature {
            name: "SubOverflow#",
            parameters: vec![],
            return_kind: ReturnKind::FirstArgument,
            observable: false,
            variadic: false,
        }),
        "MulOverflow#" => Some(Signature {
            name: "MulOverflow#",
            parameters: vec![],
            return_kind: ReturnKind::FirstArgument,
            observable: false,
            variadic: false,
        }),
        "AddWouldOverflow#" => Some(Signature {
            name: "AddWouldOverflow#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Bool"),
            observable: false,
            variadic: false,
        }),
        "SubWouldOverflow#" => Some(Signature {
            name: "SubWouldOverflow#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Bool"),
            observable: false,
            variadic: false,
        }),
        "MulWouldOverflow#" => Some(Signature {
            name: "MulWouldOverflow#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Bool"),
            observable: false,
            variadic: false,
        }),
        "ToIntSat#" => Some(Signature {
            name: "ToIntSat#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        "ToUIntSat#" => Some(Signature {
            name: "ToUIntSat#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        // 2026-12-05 (C-intrinsic tier W3, plan §D-A6/A7/A8/A11): float
        // semantics — sign transfer, the missing rounding modes, NaN/Inf
        // classification, and the common libm set.
        //
        // `Round#` is half-AWAY-FROM-ZERO (C `round`), `RoundEven#` is
        // half-to-even (IEEE default, C `rint`/`nearbyint`), `Trunc#` is toward
        // zero and does NOT convert to Int. `IsNaN#`/`IsInf#`/`IsFinite#` are
        // one `llvm.is.fpclass` each. `Tanh#`/`Atan2#` have no LLVM intrinsic
        // and are float-ABI libm calls (never the i64 external fallback).
        "Copysign#" => Some(Signature {
            name: "Copysign#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        "RoundEven#" => Some(Signature {
            name: "RoundEven#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        "Trunc#" => Some(Signature {
            name: "Trunc#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        "Round#" => Some(Signature {
            name: "Round#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        "IsNaN#" => Some(Signature {
            name: "IsNaN#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Bool"),
            observable: false,
            variadic: false,
        }),
        "IsInf#" => Some(Signature {
            name: "IsInf#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Bool"),
            observable: false,
            variadic: false,
        }),
        "IsFinite#" => Some(Signature {
            name: "IsFinite#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Bool"),
            observable: false,
            variadic: false,
        }),
        "Ln#" => Some(Signature {
            name: "Ln#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        "Log2#" => Some(Signature {
            name: "Log2#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        "Exp2#" => Some(Signature {
            name: "Exp2#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        "Tanh#" => Some(Signature {
            name: "Tanh#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        "Atan2#" => Some(Signature {
            name: "Atan2#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        // 2026-12-05 (C-intrinsic tier W4, plan §D-A9/D-A10): memory tier.
        // `MemMove#` is overlap-safe (llvm.memmove); `MemCmp#` is C's tri-state
        // byte comparison (a declared libc call — there is no llvm.memcmp).
        "MemMove#" => Some(Signature {
            name: "MemMove#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::void()),
            observable: true,
            variadic: false,
        }),
        "MemCmp#" => Some(Signature {
            name: "MemCmp#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        // ── Logical (unary, no short-circuit) ────────────────────────────
        "Not#" => Some(Signature {
            name: "Not#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        // ── Pointer operations ─────────────────────────────────────────
        "Deref#" => Some(Signature {
            name: "Deref#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "Index#" => Some(Signature {
            name: "Index#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "Ptr#" => Some(Signature {
            name: "Ptr#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        // 2026-09-06 (plan 2026-09-06-cpp-expressiveness.md): pointer arithmetic
        "PtrAdd#" => Some(Signature {
            name: "PtrAdd#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "PtrSub#" => Some(Signature {
            name: "PtrSub#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "PtrDiff#" => Some(Signature {
            name: "PtrDiff#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        "PtrEq#" => Some(Signature {
            name: "PtrEq#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "PtrLt#" => Some(Signature {
            name: "PtrLt#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        // ── Capacity (coll plan §3.6; compiler-owned coll capacity) ─────
        // Capacity#(h) -> Int — read the hidden cap slot.
        "Capacity#" => Some(Signature {
            name: "Capacity#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        // Resize#(h, cap), EnsureCap#(h, n), TrimCap#(h) — capacity writes
        // (return void; the coll handle is mutated in place).
        "Resize#" => Some(Signature {
            name: "Resize#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::void()),
            observable: false,
            variadic: false,
        }),
        "EnsureCap#" => Some(Signature {
            name: "EnsureCap#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::void()),
            observable: false,
            variadic: false,
        }),
        "TrimCap#" => Some(Signature {
            name: "TrimCap#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::void()),
            observable: false,
            variadic: false,
        }),

        // ── Float math (returns native Float) ─────────────────────────
        "Sqrt#" => Some(Signature {
            name: "Sqrt#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        "Sin#" => Some(Signature {
            name: "Sin#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        "Cos#" => Some(Signature {
            name: "Cos#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        "Fabs#" => Some(Signature {
            name: "Fabs#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        // 2026-09-17 (M2a softmax): scalar float max/min — single hardware
        // instructions (PTX max/min.f32, GLSL FMax/FMin, llvm.maxnum/minnum);
        // the branchless-select primitive for kernel bodies (kernels are
        // bounded structured control flow — no data-dependent branches).
        "Max#" => Some(Signature {
            name: "Max#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "Min#" => Some(Signature {
            name: "Min#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "Ceil#" => Some(Signature {
            name: "Ceil#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        "Floor#" => Some(Signature {
            name: "Floor#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        "Exp#" => Some(Signature {
            name: "Exp#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        "Pow#" => Some(Signature {
            name: "Pow#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        // 2026-09-17: fused multiply-add — single-instruction `a*b+c` on GPU.
        "Fma#" => Some(Signature {
            name: "Fma#",
            parameters: vec![
                ("a", Type::float()),
                ("b", Type::float()),
                ("c", Type::float()),
            ],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),

        // ── Runtime (observable) ────────────────────────────────────
        // 2026-07-19: GetEnv#/GetEnvInt# moved to stdlib env.bv via ! plugin.
        // 2026-07-28: one generic `Print#` (2026-08-01 audit) — the backend
        // dispatches the emission by the argument's protocol category
        // (String → __print_str, Float → __print_float, else __print_int).
        // Empty parameters = type-inferred (any arg); observable prevents DCE.
        // PrintChar# remains the INTERNAL newline/char primitive (there is no
        // distinct Char type — a char is an Int code point, so it cannot be
        // type-dispatched; the print plugin's newline uses it).
        "Print#" => Some(Signature {
            name: "Print#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::int()),
            observable: true,
            variadic: false,
        }),

        // ── Memory (observable) ─────────────────────────────────────
        "Malloc#" => Some(Signature {
            name: "Malloc#",
            parameters: vec![("size", Type::int())],
            return_kind: ReturnKind::Exact(Type::ptr(Type::bits(8))),
            observable: true,
            variadic: false,
        }),
        "Alloc#" => Some(Signature {
            name: "Alloc#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::ptr(Type::bits(8))),
            observable: true,
            variadic: false,
        }),
        "Free#" => Some(Signature {
            name: "Free#",
            parameters: vec![("ptr", Type::ptr(Type::bits(8)))],
            return_kind: ReturnKind::Exact(Type::void()),
            observable: true,
            variadic: false,
        }),
        "Load#" => Some(Signature {
            name: "Load#",
            parameters: vec![],
            // 2026-12-18 (#310): registry kind stays the conservative raw
            // result; `infer_intrinsic_call` refines a one-argument typed
            // Ptr<T>/PtrConst<T> call to T and the LLVM emitter emits the
            // matching typed load. Explicit-width/raw calls stay Int.
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: false,
        }),
        "Store#" => Some(Signature {
            name: "Store#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::void()),
            observable: true,
            variadic: false,
        }),
        // 2026-08-27 (plan 2026-08-27-cbv-foreign-hardware-and-mmio.md Slice C):
        // typed MMIO access — pointee width comes from the Ptr<T> argument's
        // element type (NOT a byte-count argument like raw Load#/Store#).
        // Rule 4 naming: PascalCase + #. VolatileStore# yields Bool (success
        // by construction on targets that reach it; call sites use it as an
        // expression statement or bind the result).
        "VolatileLoad#" => Some(Signature {
            name: "VolatileLoad#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: true,
            variadic: false,
        }),
        "VolatileStore#" => Some(Signature {
            name: "VolatileStore#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::bool_()),
            observable: true,
            variadic: false,
        }),
        "Copy#" => Some(Signature {
            name: "Copy#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::void()),
            observable: true,
            variadic: false,
        }),
        "Fill#" => Some(Signature {
            name: "Fill#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::void()),
            observable: true,
            variadic: false,
        }),

        // ── String ───────────────────────────────────────────────────
        // ── Value-category semantics ──────────────────────────────────
        // 2026-08-12 (Iterable protocol): the UTF8 CHAR count of a String —
        // a COMPUTED property (the scan), so it is an intrinsic, not
        // reflection. `::Length` is the stored byte count (SPEC §17.1).
        // 2026-12-11: `StringData#(s)` — the String's [len][bytes] data region.
        // The header is a compiler fact, so the +8 offset lives in the backend
        // instead of in every stdlib site that wrote `(s as Data) as Int + 8`
        // (52 such sites; see .opencode/plans/2026-12-11-projection-and-layout-ratchet.md).
        // Pointer-typed, so call sites need no ptrtoint/inttoptr round trip.
        "StringData#" => Some(Signature {
            name: "StringData#",
            parameters: vec![("s", Type::string())],
            return_kind: ReturnKind::Exact(Type::ptr(Type::bits(8))),
            observable: false,
            variadic: false,
        }),
        "CharCount#" => Some(Signature {
            name: "CharCount#",
            parameters: vec![("s", Type::string())],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        "Length#" => Some(Signature {
            name: "Length#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        "ToInt#" => Some(Signature {
            name: "ToInt#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        "ToFloat#" => Some(Signature {
            name: "ToFloat#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        "ToString#" => Some(Signature {
            name: "ToString#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),

        // ── Collection ───────────────────────────────────────────────
        "Get#" => Some(Signature {
            name: "Get#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "Insert#" => Some(Signature {
            name: "Insert#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::void()),
            observable: true,
            variadic: false,
        }),
        // 2026-08-14 (UOL §6b): the intrinsic forms of the disclosed collection
        // ops — `Count#`/`At#`/`Slice#`/`InsertAt#`/`ExtractFrom#`/`CopyFrom#`
        // dispatch to the type's declared op members (generative rule, §6b.2).
        // Signatures give precise arity errors; the typechecker infers the
        // receiver/return from the op member. `observable` marks the mutating
        // forms (DCE guard, §6b.3). (The legacy `Get#`/`Insert#` are
        // reconciled with the op surface by the §11 intrinsic audit.)
        "Count#" => Some(Signature {
            name: "Count#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        "At#" => Some(Signature {
            name: "At#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "Slice#" => Some(Signature {
            name: "Slice#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "InsertAt#" => Some(Signature {
            name: "InsertAt#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::void()),
            observable: true,
            variadic: false,
        }),
        "ExtractFrom#" => Some(Signature {
            name: "ExtractFrom#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: true,
            variadic: false,
        }),
        "CopyFrom#" => Some(Signature {
            name: "CopyFrom#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: true,
            variadic: false,
        }),

        // ── GPU ───────────────────────────────────────────────────────
        "GetGlobalId#" => Some(Signature {
            name: "GetGlobalId#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        "SubgroupFAdd#" => Some(Signature {
            name: "SubgroupFAdd#",
            parameters: vec![("v", Type::float())],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        "SubgroupFMax#" => Some(Signature {
            name: "SubgroupFMax#",
            parameters: vec![("v", Type::float())],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        "SubgroupFMin#" => Some(Signature {
            name: "SubgroupFMin#",
            parameters: vec![("v", Type::float())],
            return_kind: ReturnKind::Native("Float"),
            observable: false,
            variadic: false,
        }),
        // 2026-09-17: warp shuffle intrinsics — GPU-unique hardware primitives
        // for lane-to-lane data exchange. CPU fallback is identity (single-lane).
        "ShuffleDown#" => Some(Signature {
            name: "ShuffleDown#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "ShuffleXor#" => Some(Signature {
            name: "ShuffleXor#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        // 2026-09-17: warp vote/broadcast — GPU-unique lane coordination primitives.
        "SubgroupBallot#" => Some(Signature {
            name: "SubgroupBallot#",
            parameters: vec![("pred", Type::bool_())],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        "SubgroupBroadcast#" => Some(Signature {
            name: "SubgroupBroadcast#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "GetGlobalSize#" => Some(Signature {
            name: "GetGlobalSize#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        "GetLocalId#" => Some(Signature {
            name: "GetLocalId#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        "WorkgroupSize#" => Some(Signature {
            name: "WorkgroupSize#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        // 2026-07-15: Additional GPU intrinsics
        "GetGroupId#" => Some(Signature {
            name: "GetGroupId#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        "GetNumGroups#" => Some(Signature {
            name: "GetNumGroups#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        // 2026-08-23: workgroup barrier — GPU-target only; CPU fallback is a
        // no-op (single-threaded execution trivially passes the barrier).
        "Barrier#" => Some(Signature {
            name: "Barrier#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::bool_()),
            observable: true,
            variadic: false,
        }),
        // 2026-08-23 (process.bv revival): process/environment intrinsics.
        "Spawn#" => Some(Signature {
            name: "Spawn#",
            parameters: vec![("command", Type::string())],
            return_kind: ReturnKind::Exact(Type::int()),
            observable: true,
            variadic: false,
        }),
        "SpawnWithOutput#" => Some(Signature {
            name: "SpawnWithOutput#",
            parameters: vec![("command", Type::string())],
            return_kind: ReturnKind::Exact(Type::string()),
            observable: true,
            variadic: false,
        }),
        "SetEnv#" => Some(Signature {
            name: "SetEnv#",
            parameters: vec![("name", Type::string()), ("value", Type::string())],
            return_kind: ReturnKind::Exact(Type::int()),
            observable: true,
            variadic: false,
        }),
        "GetCwd#" => Some(Signature {
            name: "GetCwd#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::string()),
            observable: true,
            variadic: false,
        }),
        // 2026-11-20 (wave-6 W6-3): CLOCK_MONOTONIC nanoseconds. Domain
        // spelled [0, i64::MAX] — an honest wrap bound at ~292y uptime.
        //
        // 2026-11-25 (P2b): the return stays `Int` — `Bit<64>` is not assignable
        // to `Int`, and the value IS an Int to every program that uses it. The
        // wasm32 mismatch this note used to describe (`icmp slt i32` over two i64
        // registers) is fixed where it belongs: the comparison asks the OPERANDS
        // for their width instead of re-deriving it from the Briev type.
        "ClockMonotonicNs#" => Some(Signature {
            name: "ClockMonotonicNs#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::int()),
            observable: true,
            variadic: false,
        }),
        "ChDir#" => Some(Signature {
            name: "ChDir#",
            parameters: vec![("path", Type::string())],
            return_kind: ReturnKind::Exact(Type::int()),
            observable: true,
            variadic: false,
        }),
        "Dims#" => Some(Signature {
            name: "Dims#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),

        // ── Pointers (compile-time address resolution) ──────────────
        "AddressOf#" => Some(Signature {
            name: "AddressOf#",
            parameters: vec![("id", Type::string())],
            return_kind: ReturnKind::Exact(Type::ptr(Type::bits(8))),
            observable: false,
            variadic: false,
        }),

        // ── Callbacks ────────────────────────────────────────────────
        // 2026-08-03: call a function-pointer value: CallPtr#(cb, args...).
        // `cb` is a fn(...) value (opaque pointer across the FFI boundary).
        // Fully variadic — the typechecker infers the return from cb's fn
        // type (see ReturnKind::Inferred special-case).
        "CallPtr#" => Some(Signature {
            name: "CallPtr#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: true,
        }),

        // 2026-09-10 (task machine migration): segment dispatch — like
        // CallPtr# but threads the machine defn's hidden %state into the
        // segment fn (whose body may call state-taking runtime defns).
        "TaskCall#" => Some(Signature {
            name: "TaskCall#",
            parameters: vec![],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: true,
        }),

        // 2026-09-10 (Family F, Asm#): two-mode asm escape hatch - abstract
        // ops lowered per target through config/asm-lowering.dbvl, or raw
        // dialect-specific templates. The typechecker cannot prove asm
        // semantics, so the result is inferred and the op is observable
        // (never DCE'd). The strict profile forbids it at source level.
        "Asm#" => Some(Signature {
            name: "Asm#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: true,
        }),

        // 2026-12-06 (typed-asm plan B5a): physical register access. The
        // register is named by the TARGET's own spelling ("rax", "x0"), which
        // the `.bad` register table (config/bad-registers.dbvl) already maps
        // per target — one table, two consumers. Reads are always legal; a
        // write to a read-only register is rejected, and a write to `sp`
        // needs a `frame defn` (B5b) because it moves the stack under the
        // caller.
        "ReadPhysReg#" => Some(Signature {
            name: "ReadPhysReg#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: true,
        }),
        "WritePhysReg#" => Some(Signature {
            name: "WritePhysReg#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: true,
        }),

        // ── Host cancellation ─────────────────────────────────────────
        // 2026-08-03: per-process cancel flag the host can raise via
        // __briev_set_cancel. A long-running Briev loop polls
        // CancelRequested#() explicitly (no implicit polling) and bails.
        "CancelRequested#" => Some(Signature {
            name: "CancelRequested#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Bool"),
            observable: false,
            variadic: false,
        }),
        "ClearCancel#" => Some(Signature {
            name: "ClearCancel#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::void()),
            observable: false,
            variadic: false,
        }),

        // ── Captured-environ (Family F) ──────────────────────────────
        // 2026-09-23 (frgn-elimination round 2): `Environ#()` — the
        // process environ ARRAY pointer (a compiler-owned global the owned
        // _start captured). A value-returning intrinsic (postpended `#`),
        // NOT a hashword: hashwords are never value expressions. env.bv
        // composes it with the pure-Briev briev_getenv_{briev,int}_impl
        // walkers in cast_lanes.bv. Distinct from the retired GetEnv#/
        // GetEnvInt# LOOKUP intrinsics: Environ is the array, Env was the
        // KEY=VALUE walk. Also distinct from a future Args# (argc+argv —
        // two globals, a different contract; CLI argv retired 2026-09-10).
        "Environ#" => Some(Signature {
            name: "Environ#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),

        // ── Captured-argv (daily-driver quick wins, 2026-10-12) ──────
        // `Argc#()` / `Args#()` — the captured argc/argv globals the
        // backend-owned main stores (@__briev_argc / @__briev_argv).
        // The Environ# global-load shape; cli.bv's pure-Briev walkers
        // (cstr_len + byte compare) compose them. The interpreter
        // materializes the process argv into its virtual heap as a real
        // NULL-terminated C-string pointer array (Rule 5 — same walkers,
        // both engines).
        "Argc#" => Some(Signature {
            name: "Argc#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        "Args#" => Some(Signature {
            name: "Args#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),

        // ── OS SysCall (observable, variadic) ──────────────────────────
        // 2026-07-15: Returns native Int (result or errno).
        // 2026-07-26: variadic — first arg is syscall number, up to 6 more args.
        "SysCall#" => Some(Signature {
            name: "SysCall#",
            parameters: vec![("num", Type::int())],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: true,
        }),

        // ── POSIX SysConf (observable) ─────────────────────────────────
        // 2026-07-15: Returns native Int (page size, CPU count, etc.).
        "SysConf#" => Some(Signature {
            name: "SysConf#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: false,
        }),

        // ── Atomic operations (LLVM atomicrmw / load atomic / fence) ──
        // 2026-07-15: All return native Int except Fence# (void).
        "AtomicLoad#" => Some(Signature {
            name: "AtomicLoad#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        "AtomicStore#" => Some(Signature {
            name: "AtomicStore#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: false,
        }),
        "AtomicCas#" => Some(Signature {
            name: "AtomicCas#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: false,
        }),
        "AtomicXchg#" => Some(Signature {
            name: "AtomicXchg#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: false,
        }),
        "AtomicAdd#" => Some(Signature {
            name: "AtomicAdd#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: false,
        }),
        // 2026-10-01 (plan 2026-10-01-atomic-element-rmw.md): the
        // element-addressed atomic family — the kernel idiom (atomic_ref
        // vs raw-pointer fetch_add). `AtomicAddAt#(buf, i, v) -> old`.
        // Int-only: GPU Float arrays are f32 storage vs CPU f64; Int is
        // i64 in both worlds. Optional trailing ordering argument, same
        // vocabulary as the pointer family.
        "AtomicAddAt#" => Some(Signature {
            name: "AtomicAddAt#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: false,
        }),
        "AtomicSubAt#" => Some(Signature {
            name: "AtomicSubAt#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: false,
        }),
        "AtomicXchgAt#" => Some(Signature {
            name: "AtomicXchgAt#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: false,
        }),
        "AtomicCasAt#" => Some(Signature {
            name: "AtomicCasAt#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: false,
        }),
        // 2026-09-06 (plan 2026-09-06-cpp-expressiveness.md): the RMW family
        // completion + width-parameterized load. All accept a trailing
        // ordering argument (relaxed/acquire/release/bartered/seq).
        "AtomicSub#" => Some(Signature {
            name: "AtomicSub#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: false,
        }),
        "AtomicOr#" => Some(Signature {
            name: "AtomicOr#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: false,
        }),
        "AtomicAnd#" => Some(Signature {
            name: "AtomicAnd#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: false,
        }),
        "AtomicXor#" => Some(Signature {
            name: "AtomicXor#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: false,
        }),
        // AtomicLoadN#(ptr, bytes, order?) — 1/2/4/8-byte atomic load.
        // LLVM atomics require power-of-two sizes up to word width.
        "AtomicLoadN#" => Some(Signature {
            name: "AtomicLoadN#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        // AtomicStoreN#(ptr, val, bytes, order?) — 1/2/4/8-byte atomic store.
        "AtomicStoreN#" => Some(Signature {
            name: "AtomicStoreN#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: false,
        }),

        // ── Portable SIMD (plan 2026-09-06-cpp-expressiveness.md) ─────
        // 2026-09-06: memory-to-memory element-wise intrinsics —
        // SimdAdd#(dst, a, b, count) etc. Chunked <4 x T> vector ops with a
        // scalar tail; dst may alias a/b (overlap-safe chunking). Forced
        // vectorization for the cases the auto-vectorizer's profitability
        // heuristics decline (unknown aliasing). Void return (results flow
        // through memory).
        "SimdAdd#" => Some(Signature {
            name: "SimdAdd#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::void()),
            observable: true,
            variadic: false,
        }),
        "SimdSub#" => Some(Signature {
            name: "SimdSub#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::void()),
            observable: true,
            variadic: false,
        }),
        "SimdMul#" => Some(Signature {
            name: "SimdMul#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::void()),
            observable: true,
            variadic: false,
        }),
        "SimdFma#" => Some(Signature {
            name: "SimdFma#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::void()),
            observable: true,
            variadic: false,
        }),
        "Fence#" => Some(Signature {
            name: "Fence#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::void()),
            observable: true,
            variadic: false,
        }),

        // ── Dynamic linker (platform library functions) ──────────────
        // 2026-07-15: Return pointers (DlOpen#, DlSym#) or Int (DlClose#).
        "DlOpen#" => Some(Signature {
            name: "DlOpen#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::ptr(Type::bits(8))),
            observable: true,
            variadic: false,
        }),
        "DlSym#" => Some(Signature {
            name: "DlSym#",
            parameters: vec![],
            return_kind: ReturnKind::Exact(Type::ptr(Type::bits(8))),
            observable: false,
            variadic: false,
        }),
        "DlClose#" => Some(Signature {
            name: "DlClose#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: false,
        }),

        // ── String operations (runtime + compile-time) ──────────────
        // 2026-07-25: Migrated from $ intrinsics — usable at runtime.
        "StrSplit#" => Some(Signature {
            name: "StrSplit#",
            parameters: vec![("s", Type::string()), ("pat", Type::string())],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "EnvGet#" => Some(Signature {
            name: "EnvGet#",
            parameters: vec![("name", Type::string())],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),

        // ── System queries (observable — reads host state) ──────────
        "SysQuery#" => Some(Signature {
            name: "SysQuery#",
            parameters: vec![("query", Type::string())],
            return_kind: ReturnKind::Inferred,
            observable: false,
            variadic: false,
        }),
        "TimeNow#" => Some(Signature {
            name: "TimeNow#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),

        // ── External I/O (observable — side effects) ────────────────
        "HttpFetch#" => Some(Signature {
            name: "HttpFetch#",
            parameters: vec![("url", Type::string())],
            return_kind: ReturnKind::Inferred,
            observable: true,
            variadic: false,
        }),
        "ShellCmd#" => Some(Signature {
            name: "ShellCmd#",
            parameters: vec![("cmd", Type::string())],
            return_kind: ReturnKind::Inferred,
            observable: true,
            variadic: false,
        }),

        // ── Debugging (stack trace) ──────────────────────────────────
        // 2026-07-15: Returns frame count (native Int).
        "Backtrace#" => Some(Signature {
            name: "Backtrace#",
            parameters: vec![],
            return_kind: ReturnKind::Native("Int"),
            observable: true,
            variadic: false,
        }),

        // ── Seeded test-block tape (2026-12-26, blood-adoption P4) ───
        // Test-only draw intrinsics. `tape` is the receiver-bind and `n` /
        // `lo, hi` the draw bounds; the reference interpreter's tape
        // executes them deterministically (interpreter/intrinsics.rs).
        // `tape` is deliberately not readable outside seeded blocks: the
        // typechecker binds it only there (typechecker/mod.rs TestBlock arm).
        "Pick#" => Some(Signature {
            name: "Pick#",
            parameters: vec![("tape", Type::int()), ("n", Type::int())],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),
        "Span#" => Some(Signature {
            name: "Span#",
            parameters: vec![
                ("tape", Type::int()),
                ("lo", Type::int()),
                ("hi", Type::int()),
            ],
            return_kind: ReturnKind::Native("Int"),
            observable: false,
            variadic: false,
        }),

        _ => None,
    }
}

/// 2026-09-08: every name the registry serves. Kept in one place so the
/// master-syntax-reference completeness test (src/vocab.rs) can iterate the
/// registry without string-scraping the match. MUST be updated when an
/// intrinsic is added — the test that consumes it will not find the new name
/// in the doc otherwise, which is exactly the drift it exists to catch.
pub const REGISTERED_INTRINSICS: &[&str] = &[
    "Error#",
    "Add#",
    "Sub#",
    "Mul#",
    "Div#",
    "Rem#",
    "Neg#",
    "Abs#",
    "Eq#",
    "Neq#",
    "Lt#",
    "Gt#",
    "Le#",
    "Ge#",
    "BitAnd#",
    "BitOr#",
    "BitXor#",
    "Shl#",
    "Shr#",
    "BitNot#",
    "BitReverse#",
    "Popcount#",
    "LeadingZeros#",
    "TrailingZeros#",
    "RotateLeft#",
    "RotateRight#",
    "ByteSwap#",
    "MulHigh#",
    "UMulHigh#",
    "AddOverflow#",
    "SubOverflow#",
    "MulOverflow#",
    "AddWouldOverflow#",
    "SubWouldOverflow#",
    "MulWouldOverflow#",
    "ToIntSat#",
    "ToUIntSat#",
    "Copysign#",
    "RoundEven#",
    "Trunc#",
    "Round#",
    "IsNaN#",
    "IsInf#",
    "IsFinite#",
    "Ln#",
    "Log2#",
    "Exp2#",
    "Tanh#",
    "Atan2#",
    "MemMove#",
    "MemCmp#",
    "Not#",
    "Deref#",
    "Index#",
    "Ptr#",
    "PtrAdd#",
    "PtrSub#",
    "PtrDiff#",
    "PtrEq#",
    "PtrLt#",
    "Capacity#",
    "Resize#",
    "EnsureCap#",
    "TrimCap#",
    "Sqrt#",
    "Sin#",
    "Cos#",
    "Fabs#",
    "Ceil#",
    "Floor#",
    "Exp#",
    "Pow#",
    "Max#",
    "Min#",
    // 2026-10-01 (L1 primitive-coverage audit, primitive-coverage.md:
    // section 1): both names below predate their list entries — Fma#
    // (registered, emitted by both GPU lanes) and Environ# were missing
    // from this completion list.
    // 2026-10-12 (daily-driver quick wins): Argc#/Args# join their
    // Environ# sibling (captured-argv globals, cli.bv walkers).
    "Fma#",
    "Environ#",
    "Argc#",
    "Args#",
    // 2026-11-20 (wave-6 W6-3): CLOCK_MONOTONIC ns.
    "ClockMonotonicNs#",
    // 2026-10-01 (plan 2026-10-01-atomic-element-rmw.md): element-
    // addressed atomics (the kernel family).
    "AtomicAddAt#",
    "AtomicSubAt#",
    "AtomicXchgAt#",
    "AtomicCasAt#",
    "Print#",
    "Malloc#",
    "Alloc#",
    "Free#",
    "Load#",
    "Store#",
    "VolatileLoad#",
    "VolatileStore#",
    "Copy#",
    "Fill#",
    "CharCount#",
    "StringData#",
    "Length#",
    "ToInt#",
    "ToFloat#",
    "ToString#",
    "Get#",
    "Insert#",
    "Count#",
    "At#",
    "Slice#",
    "InsertAt#",
    "ExtractFrom#",
    "CopyFrom#",
    "GetGlobalId#",
    "GetGlobalSize#",
    "GetLocalId#",
    "WorkgroupSize#",
    "GetGroupId#",
    "GetNumGroups#",
    "Dims#",
    "SubgroupFAdd#",
    "SubgroupFMax#",
    "SubgroupFMin#",
    "ShuffleDown#",
    "ShuffleXor#",
    "SubgroupBallot#",
    "SubgroupBroadcast#",
    "Barrier#",
    "Spawn#",
    "SpawnWithOutput#",
    "SetEnv#",
    "GetCwd#",
    "ChDir#",
    "AddressOf#",
    "CallPtr#",
    "TaskCall#",
    "Asm#",
    "ReadPhysReg#",
    "WritePhysReg#",
    "CancelRequested#",
    "ClearCancel#",
    "SysCall#",
    "SysConf#",
    "AtomicLoad#",
    "AtomicStore#",
    "AtomicCas#",
    "AtomicXchg#",
    "AtomicAdd#",
    "AtomicSub#",
    "AtomicOr#",
    "AtomicAnd#",
    "AtomicXor#",
    "AtomicLoadN#",
    "AtomicStoreN#",
    "SimdAdd#",
    "SimdSub#",
    "SimdMul#",
    "SimdFma#",
    "Fence#",
    "DlOpen#",
    "DlSym#",
    "DlClose#",
    "StrSplit#",
    "EnvGet#",
    "SysQuery#",
    "TimeNow#",
    "HttpFetch#",
    "ShellCmd#",
    "Backtrace#",
    "Pick#",
    "Span#",
];

/// Maximum declared width of a raw integer memory access, in bytes.
pub(crate) const RAW_ACCESS_MAX_BYTES: i64 = 8;

/// Position of the optional byte width in a raw memory intrinsic.
pub(crate) fn raw_access_width_arg(name: &str) -> Option<usize> {
    match name {
        "Load#" => Some(1),
        "Store#" => Some(2),
        _ => None,
    }
}

/// Declared MINIMUM arity for intrinsics the registry declares with no
/// parameters (`parameters: vec![]` = "type-inferred", which also skips the
/// arity check). The LLVM emitters index `args[i]` directly, so a call with
/// fewer arguments PANICKED the backend (BUGS.md, the 34-name
/// registry-arity panic class, found by the Phase 0.3 audit probes).
///
/// 2026-10-05 (three-surfaces plan Phase 0.6): minimum arities read from
/// the LLVM emit arms — the evidence standard is the emitter's own `args`
/// indexing, never a guess. Optional trailing arguments (byte widths,
/// memory orderings, the SIMD element count) sit ABOVE the minimum and are
/// not listed. When an intrinsic's `parameters` gain real types (the
/// ongoing registry completion), the typechecker's exact-type check makes
/// the row redundant — delete the row then, not before.
///
/// Rule: an intrinsic joins this table together with its emitter arm, and
/// the arity must equal what the emitter indexes. Undo: remove the row;
/// the backend panic class returns with it.
pub fn declared_min_arity(name: &str) -> Option<usize> {
    let arity = match name {
        // Pointer arithmetic / comparison — (ptr, offset | ptr).
        "PtrAdd#" | "PtrSub#" | "PtrDiff#" | "PtrEq#" | "PtrLt#" => 2,
        // 2026-12-05 (W1): rotate is (value, count); byteswap swaps the
        // operand's own width and takes only the value.
        "RotateLeft#" | "RotateRight#" => 2,
        "ByteSwap#" => 1,
        // 2026-12-06 (B5a): (register) to read, (register, value) to write.
        "ReadPhysReg#" => 1,
        "WritePhysReg#" => 2,
        // 2026-12-05 (W2): widening multiply, overflow-checked arithmetic,
        // saturating float→int.
        "MulHigh#" | "UMulHigh#" => 2,
        "AddOverflow#" | "SubOverflow#" | "MulOverflow#" => 2,
        "AddWouldOverflow#" | "SubWouldOverflow#" | "MulWouldOverflow#" => 2,
        "ToIntSat#" | "ToUIntSat#" => 1,
        // 2026-12-05 (W3): float semantics. Sign transfer and the two-argument
        // arc tangent take two operands; the rest are unary.
        "Copysign#" | "Atan2#" => 2,
        "RoundEven#" | "Trunc#" | "Round#" | "IsNaN#" | "IsInf#" | "IsFinite#" | "Ln#"
        | "Log2#" | "Exp2#" | "Tanh#" => 1,
        // Collection block handles — (handle[, n]).
        "Capacity#" | "TrimCap#" | "Load#" | "AtomicLoad#" | "Len#" | "Length#"
        | "GetGlobalId#" | "DlClose#" | "Print#" => 1,
        // (handle, n) / (addr, value[, ordering | width]).
        "EnsureCap#" | "Resize#" | "Store#" | "AtomicStore#" | "AtomicXchg#" | "AtomicAdd#"
        | "AtomicSub#" | "AtomicOr#" | "AtomicAnd#" | "AtomicXor#" | "AtomicLoadN#" | "DlOpen#"
        | "DlSym#" => 2,
        // (buffer, index, value[, ordering]) — element-addressed RMW family.
        "AtomicAddAt#" | "AtomicSubAt#" | "AtomicXchgAt#" => 3,
        // (dst, src, len) / (addr, expected, desired[, ord]) / (dst, a, b[, count]).
        "Copy#" | "Fill#" | "MemMove#" | "MemCmp#" | "AtomicCas#" | "AtomicStoreN#"
        | "SimdAdd#" | "SimdSub#" | "SimdMul#" => 3,
        // (buffer, index, expected, value[, success[, failure]]).
        "AtomicCasAt#" => 4,
        // (dst, a, b, c[, count]).
        "SimdFma#" => 4,
        _ => return None,
    };
    Some(arity)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_intrinsics_have_signatures() {
        let intrinsics = [
            "Add#",
            "Sub#",
            "Mul#",
            "Div#",
            "Rem#",
            "Neg#",
            "Abs#",
            "BitReverse#",
            "Popcount#",
            "LeadingZeros#",
            "TrailingZeros#",
            "Eq#",
            "Neq#",
            "Lt#",
            "Gt#",
            "Le#",
            "Ge#",
            "Sqrt#",
            "Sin#",
            "Cos#",
            "Fabs#",
            "Ceil#",
            "Floor#",
            "Exp#",
            "Pow#",
            "Max#",
            "Min#",
            "Fma#",
            "Malloc#",
            "Alloc#",
            "Free#",
            "Load#",
            "Store#",
            "Copy#",
            "Fill#",
            "VolatileLoad#",
            "VolatileStore#",
            // 2026-10-05: Concat# left the registry — string concatenation
            // is the `++` operator; the intrinsic had no lowering on any
            // lane (BUGS.md, undefined-symbol class).
            "Length#",
            "ToInt#",
            "ToFloat#",
            "ToString#",
            "CharCount#",
            "Get#",
            "Insert#",
            // 2026-08-14 (UOL §6b): the collection-op intrinsic forms.
            "Count#",
            "At#",
            "Slice#",
            "InsertAt#",
            "ExtractFrom#",
            "CopyFrom#",
            // 2026-09-01 (plan 2026-09-01-cooperative-row-kernels): the
            // SPIR-V backend lowers this to OpGroupNonUniformFAdd (subgroup
            // scope) — bit-exact fixed-tree reduction, no atomics.
            "SubgroupFAdd#",
            "SubgroupFMax#",
            "SubgroupFMin#",
            "ShuffleDown#",
            "ShuffleXor#",
            "SubgroupBallot#",
            "SubgroupBroadcast#",
            "GetGlobalId#",
            "GetGlobalSize#",
            "GetLocalId#",
            "WorkgroupSize#",
            "GetGroupId#",
            "GetNumGroups#",
            "Dims#",
            "AddressOf#",
            "SysCall#",
            "SysConf#",
            "AtomicLoad#",
            "AtomicStore#",
            "AtomicCas#",
            "AtomicXchg#",
            "AtomicAdd#",
            "Fence#",
            "DlOpen#",
            "DlSym#",
            "DlClose#",
            "Backtrace#",
            "StrSplit#",
            "EnvGet#",
            "SysQuery#",
            "TimeNow#",
            "HttpFetch#",
            "ShellCmd#",
        ];
        for name in &intrinsics {
            let sig = get_intrinsic_signature(name);
            assert!(sig.is_some(), "missing signature for {}", name);
        }
    }

    #[test]
    fn atomic_ordering_validation_covers_element_family_and_cas_arity() {
        let id = |name: &str| Expr::Identifier(name.into());
        let dec = |n: i64| Expr::Decimal(n);

        assert_eq!(atomic_ordering_start("AtomicAddAt#"), Some(3));
        assert_eq!(atomic_ordering_start("AtomicCasAt#"), Some(4));
        assert!(is_atomic_ordering_position("AtomicCasAt#", 5));

        // The six-argument element CAS is legal: (buf, i, cmp, v, success,
        // failure). A seventh argument must be rejected by the front end.
        let six = vec![id("cells"), dec(0), dec(1), dec(2), id("seq"), id("seq")];
        check_cas_ordering("AtomicCasAt#", &six).expect("six-argument CAS");
        let mut seven = six.clone();
        seven.push(id("relaxed"));
        assert!(check_cas_ordering("AtomicCasAt#", &seven).is_err());

        // Seed-to-width is compile-time; unsupported or dynamic widths must
        // not fall through to the emitter's default 8-byte access.
        assert!(validate_atomic_width("AtomicLoadN#", &[dec(0), dec(8)]).is_ok());
        assert!(validate_atomic_width("AtomicLoadN#", &[dec(0), dec(3)]).is_err());
        assert!(validate_atomic_width("AtomicStoreN#", &[dec(0), dec(0), id("width")]).is_err());
        assert!(validate_atomic_width("AtomicStoreN#", &[dec(0), dec(0), dec(4)]).is_ok());
    }

    #[test]
    fn test_unknown_intrinsic_returns_none() {
        assert!(get_intrinsic_signature("NonExistent#").is_none());
        assert!(get_intrinsic_signature("AddI64#").is_none());
        assert!(get_intrinsic_signature("").is_none());
        assert!(get_intrinsic_signature("user_function").is_none());
    }

    #[test]
    fn test_observable_intrinsics() {
        assert!(get_intrinsic_signature("Malloc#").unwrap().observable);
        assert!(get_intrinsic_signature("Free#").unwrap().observable);
        assert!(get_intrinsic_signature("Load#").unwrap().observable);
        assert!(get_intrinsic_signature("Copy#").unwrap().observable);
        assert!(get_intrinsic_signature("Insert#").unwrap().observable);
        assert!(!get_intrinsic_signature("Add#").unwrap().observable);
        assert!(!get_intrinsic_signature("Eq#").unwrap().observable);
        assert!(get_intrinsic_signature("AtomicStore#").unwrap().observable);
        assert!(get_intrinsic_signature("DlOpen#").unwrap().observable);
        assert!(get_intrinsic_signature("Backtrace#").unwrap().observable);
    }

    #[test]
    fn test_address_of_signature() {
        // 2026-10-05: Concat# left the surface — string concatenation is
        // the `++` operator; the intrinsic had no lowering on any lane.
        assert!(get_intrinsic_signature("Concat#").is_none());
        let sig = get_intrinsic_signature("AddressOf#").unwrap();
        assert_eq!(sig.name, "AddressOf#");
        assert_eq!(sig.parameters.len(), 1);
        assert_eq!(sig.parameters[0].0, "id");
        assert!(!sig.observable);
        assert!(matches!(sig.return_kind, ReturnKind::Exact(_)));
    }

    /// 2026-12-05 (C-intrinsic tier INV-1): the match arms in
    /// `get_intrinsic_signature` and the `REGISTERED_INTRINSICS` const must name
    /// the same set. They are two hand-maintained lists, and they HAD drifted:
    /// `Concat#` left the arms on 2026-10-05 (no lowering on any lane) but stayed
    /// in the const, so every consumer saw a name the registry rejects. The
    /// doc direction (const → syntax reference) is already pinned by
    /// `src/vocab.rs`; this pins arms ↔ const, the missing direction.
    #[test]
    fn registry_arms_match_registered_const() {
        let src = include_str!("intrinsic_signatures.rs");
        let start = src
            .find("pub fn get_intrinsic_signature")
            .expect("registry fn must exist");
        // Stop before the const: `declared_min_arity`'s multi-name arms
        // (`"PtrAdd#" | "PtrSub#" => 2`) would otherwise parse as arm names.
        let end = src[start..]
            .find("pub const REGISTERED_INTRINSICS")
            .map(|e| start + e)
            .expect("REGISTERED_INTRINSICS must follow the registry fn");
        let mut arms: Vec<String> = Vec::new();
        for line in src[start..end].lines() {
            let Some(rest) = line.trim_start().strip_prefix('"') else {
                continue;
            };
            let Some(close) = rest.find('"') else {
                continue;
            };
            let name = &rest[..close];
            if name.ends_with('#') && rest[close..].contains("=>") {
                arms.push(name.to_string());
            }
        }
        arms.sort();
        arms.dedup();
        let mut registered: Vec<String> = REGISTERED_INTRINSICS
            .iter()
            .map(|s| s.to_string())
            .collect();
        registered.sort();
        registered.dedup();
        // Positive floor: an empty scan must fail, never pass.
        assert!(arms.len() >= 130, "arm scan found only {} arms", arms.len());
        assert!(
            registered.len() >= 130,
            "const scan found only {} names",
            registered.len()
        );
        let arm_only: Vec<&String> = arms.iter().filter(|n| !registered.contains(n)).collect();
        let const_only: Vec<&String> = registered.iter().filter(|n| !arms.contains(n)).collect();
        assert!(
            arm_only.is_empty(),
            "registered as an arm but missing from REGISTERED_INTRINSICS: {arm_only:?}"
        );
        assert!(
            const_only.is_empty(),
            "in REGISTERED_INTRINSICS but has no signature arm (de-listed): {const_only:?}"
        );
    }

    /// 2026-12-05 (C-intrinsic tier INV-3, ratchet): every registered
    /// non-variadic intrinsic should either declare typed `parameters` or
    /// declare a minimum arity — without one, the typechecker performs no
    /// arity check and an emitter indexes `args[i]` blindly (the 2026-10-05
    /// panic class). 76 arms still lack the entry; this ratchet records that
    /// debt and forbids it growing. The C-intrinsic waves lower the number and
    /// `declared_min_arity` grows in the same commit.
    #[test]
    fn arity_coverage_does_not_regress() {
        const BASELINE_UNCOVERED: usize = 76;
        let uncovered: Vec<&str> = REGISTERED_INTRINSICS
            .iter()
            .copied()
            .filter(|n| {
                let Some(sig) = get_intrinsic_signature(n) else {
                    return false;
                };
                !sig.variadic && sig.parameters.is_empty() && declared_min_arity(n).is_none()
            })
            .collect();
        assert!(
            uncovered.len() <= BASELINE_UNCOVERED,
            "arity coverage regressed: {} uncovered (baseline {BASELINE_UNCOVERED}): {uncovered:?}",
            uncovered.len()
        );
    }
}
