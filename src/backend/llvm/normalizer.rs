// ── LLVM Normalizer — AST Annotation Pass ─────────────────────────────
//
// 2026-07-14: Walks the AST and attaches llvm_type to every type reference.
// Backend never reads config files or matches on primitive/bytes.
//
// 2026-07-20: Simplified for hashword protocol architecture.
// llvm_type is derived from structure only (fields + bytes), never from
// CTD, ALU, or TOML config. Types don't belong to categories — they
// interact with categories through hashword op signatures.

use crate::ast::*;
use crate::backend::normalizer;
use crate::backend::register_types::register_typedefs;
use crate::type_universe::TypeUniverse;
use std::collections::HashSet;

// 2026-07-30: Walks the AST and registers types in the TypeUniverse with
// their protocol membership and metadata. The casting graph resolves LLVM
// types from (protocol, metadata) at codegen time — no llvm_type needed.
// 2026-08-10: TypeDef registration + layout field attachment moved to the
// shared backend::register_types::register_typedefs (used by every backend).

/// Register type definitions in the universe and process meld declarations.
///
/// 2026-07-30: Protocol-driven type registration only. LLVM type resolution
/// is deferred to the casting graph's `resolve_llvm_type()`.
/// - Flexible types (Int, UInt, Bit) have no baked-in width — resolved per-target.
/// - Fixed-width types (Int32, Float) carry explicit width metadata
///   (`spec Bits: N;`, §8.2 — `attr bits: N;` writes the same key).
/// - Struct types derive LLVM type from field shapes at codegen time.
/// - Protocol (Cast.) properties are retained for graph-based membership checks.
/// - Explicit user `llvm <~` is validated against known LLVM type strings.
pub fn normalize(
    items: &mut Vec<TopLevel>,
    universe: &mut TypeUniverse,
    int_bits: u64,
) -> Result<(), String> {
    // ── Register all TopLevel::TypeDef items into the TypeUniverse ─────────
    // After registration, the casting graph resolves LLVM types from
    // (protocol, metadata) at codegen time — no llvm_type derivation needed.
    // 2026-07-31: Phase 3 (§8.6) — int_bits threaded through so a type with no
    // width metadata falls back to the TARGET default width, not a hardcoded 64.
    // 2026-08-10: shared backend::register_types::register_typedefs.
    register_typedefs(items, universe, int_bits)?;

    // 2026-08-09 (Phase 12, SPEC §19.6): the `meld` declaration pass is
    // removed — foreign shapes adapt through GLUE/Data Briev descriptors,
    // explicit protocol cast edges, ownership contracts, and effects.
    // (2026-07-16: P0+P6 — Process meld layout declarations in a single pass.)

    // Validate intrinsics against supported set
    let errors = normalizer::validate_intrinsics(items, &build_supported_ops());
    if !errors.is_empty() {
        return Err(format!("LLVM normalizer:\n  {}", errors.join("\n  ")));
    }

    // 2026-07-29: Validate that no TypeDef overrides non-overridable ops.
    // Bitwise operations (BitAnd, BitOr, BitXor, BitNot, Shl, Shr) are axioms
    // of the Bit protocol — they must never be semantically overloaded.
    // Parsing/lexing operations (Parse, Lex) are compile-time structural phases —
    // types inherit their parent protocol's parsing rules.
    let mut forbidden_names: HashSet<&str> = ["BitAnd", "BitOr", "BitXor", "BitNot", "Shl", "Shr"]
        .iter()
        .cloned()
        .collect();
    for item in items.iter() {
        if let TopLevel::TypeDef(td) = item {
            for op in &td.body.op_bindings {
                if forbidden_names.contains(op.name.as_str()) {
                    return Err(format!(
                        "{} '{}' cannot be overridden — it is an axiom of the Bit protocol",
                        op.name, td.name,
                    ));
                }
                if op.name == "Parse" || op.name == "Lex" {
                    return Err(format!(
                        "'{}' is a built-in compile-time operation and cannot be overridden (in type '{}')",
                        op.name, td.name,
                    ));
                }
            }
        }
    }

    // Strip metadata LLVM doesn't use
    // 2026-07-30: Keep Cast. properties for protocol membership,
    // plus width metadata (bits, maxbits, minbits) for resolve_llvm_type(),
    // and alignment for align_of().
    for rt in universe.types.values_mut() {
        rt.properties.retain(|k, _| {
            k.starts_with("Cast.")
                || k == "bits"
                || k == "maxbits"
                || k == "minbits"
                || k == "alignment"
        });
    }

    Ok(())
}

/// 2026-07-19: Validate that a user-provided LLVM type string is valid.
/// Returns Ok(()) if the type string is syntactically valid, Err with
/// a descriptive message otherwise.
fn validate_explicit_llvm(llvm_val: &str) -> Result<(), String> {
    match llvm_val {
        "half" | "bfloat" | "float" | "double" | "fp128" | "x86_fp80" | "ppc_fp128" => {
            return Ok(());
        }
        _ => {}
    }
    if llvm_val.starts_with('i') {
        let bits = &llvm_val[1..];
        if bits.parse::<u64>().is_ok() {
            return Ok(());
        }
    }
    if llvm_val == "ptr" || llvm_val == "void" {
        return Ok(());
    }
    if llvm_val.starts_with('{') && llvm_val.ends_with('}') {
        return Ok(());
    }
    if llvm_val.starts_with('<') && llvm_val.contains(" x ") && llvm_val.ends_with('>') {
        return Ok(());
    }
    Err(format!(
        "invalid LLVM type '{}': expected a known LLVM type (float, double, half, bfloat, iN, ptr, ...)",
        llvm_val
    ))
}

fn build_supported_ops() -> HashSet<String> {
    let mut set = HashSet::new();
    for op_name in STANDARD_OPS {
        set.insert(format!("{}#", op_name));
    }
    // 2026-10-05 (gate-membership<->arm rule): GetGlobalSize#,
    // GetLocalId#, GetGlobalId#, Concat#, and Backtrace# are DE-LISTED —
    // none had a WORKING lowering here (the first two plain-called
    // undefined symbols; GetGlobalId#'s arm emitted `@__get_global_id`,
    // undefined in the CPU runtime), so admitted programs reached
    // clang/link with undefined symbols (BUGS.md). Re-admit a name
    // together with a working arm + runtime symbol.
    for name in &[
        "GetEnv#",
        "GetEnvInt#",
        // 2026-11-20 (wave-6 W6-3): CLOCK_MONOTONIC ns via the rt helper.
        "ClockMonotonicNs#",
        // 2026-11-19: admitted with executable interpreter/native regressions;
        // both process arms now use the current String boundary ABI.
        "Spawn#",
        "SpawnWithOutput#",
        "ToInt#",
        "ToFloat#",
        "ToString#",
        "Length#",
        "AddressOf#",
        "SysCall#",
        "SysConf#",
        // 2026-09-23 (frgn-elimination round 2): Environ#() loads
        // the compiler-owned @__briev_environ global (env.bv
        // threads it to the pure-Briev environ walkers).
        "Environ#",
        // 2026-10-12 (daily-driver quick wins): Argc#/Args# load
        // the captured argc/argv globals (@__briev_argc /
        // @__briev_argv) — same shape as Environ#; cli.bv
        // composes them.
        "Argc#",
        "Args#",
        // 2026-10-12 (daily-driver quick wins): Alloc# has a working
        // lowering (emit_alloc, intrinsics.rs) and is used by the
        // prelude-injected cast_lanes.bv buffered stdout lane
        // (__stdout_byte) and the environ walkers — a bare `__print_str`
        // (or any defn whose body reaches those helpers) walked into this
        // gate and was rejected even though the arm exists. Malloc/Free
        // join via STANDARD_OPS; Alloc# is the pure-Briev heap sibling.
        "Alloc#",
        // 2026-08-03 (callbacks): CallPtr# calls a fn-value
        // operand — emit_call_ptr exists (intrinsics.rs); the
        // supported set must admit it (c_driver_callback).
        "CallPtr#",
        "Load#",
        "Store#",
        "Copy#",
        "Fill#",
        // 2026-08-27 (Slice C): typed volatile MMIO access.
        "VolatileLoad#",
        "VolatileStore#",
        "AtomicLoad#",
        "AtomicStore#",
        "AtomicCas#",
        "AtomicXchg#",
        "AtomicAdd#",
        "Fence#",
        // 2026-09-10 (Family F, Asm#): the two-mode asm escape
        // hatch — abstract ops lower through the lowering table,
        // raw mode is dialect-specific text. Both emit inline asm.
        "Asm#",
        // 2026-12-06 (typed-asm plan B5a): physical register access.
        "ReadPhysReg#",
        "WritePhysReg#",
        // 2026-09-06 (plan 2026-09-06-cpp-expressiveness.md):
        // RMW family completion + width-parameterized access
        // + pointer arithmetic.
        "AtomicSub#",
        "AtomicOr#",
        "AtomicAnd#",
        "AtomicXor#",
        "AtomicLoadN#",
        "AtomicStoreN#",
        "PtrAdd#",
        "PtrSub#",
        "PtrDiff#",
        "PtrEq#",
        "PtrLt#",
        // 2026-09-06 (plan 2026-09-06-cpp-expressiveness.md):
        // portable SIMD — memory-to-memory element-wise family.
        "SimdAdd#",
        "SimdSub#",
        "SimdMul#",
        "SimdFma#",
        "DlOpen#",
        "DlSym#",
        "DlClose#",
        "WorkgroupSize#",
        // 2026-08-12 (Iterable protocol): `CharCount#` is the
        // computed UTF8 char count intrinsic (SPEC §17.1) — the
        // stdlib's string.text functions call it from imported
        // modules. Whitelisted with the other computed intrinsics.
        "CharCount#",
        // 2026-08-01: The print/println macros expand to these
        // direct runtime calls. They were previously invisible to
        // this validator because the old PrintLn! always wrapped
        // them in an Expr::Block, which the validator does not
        // descend into; the bare println!() form exposes them.
        "Print#",
        // 2026-08-14 (UOL §6b): the generative collection-op
        // intrinsic forms (`OpName#` → op-member dispatch). The
        // normalizer must accept them so the generative codegen
        // path is reachable; the typechecker validates the op is
        // actually declared on the receiver.
        "At#",
        "Slice#",
        "InsertAt#",
        "ExtractFrom#",
        "CopyFrom#",
        "Append#",
        "Prepend#",
        "Count#",
        "Iter#",
        "Step#",
        "IsEnd#",
        "Current#",
        // 2026-08-15 (coll plan §3.6): the capacity intrinsics —
        // compiler-owned coll capacity control (`Capacity#`,
        // `Resize#`, `EnsureCap#`, `TrimCap#`).
        "Capacity#",
        "Resize#",
        "EnsureCap#",
        "TrimCap#",
        // 2026-11-02: host-cancellation pair. Both have working
        // LLVM arms (intrinsics.rs emit_cancel_requested / the
        // ClearCancel# arm) and runtime globals; they were missing
        // only from this gate, rejecting c_driver_cancel.
        "CancelRequested#",
        "ClearCancel#",
    ] {
        set.insert(name.to_string());
    }
    set
}

/// Standard generic operation names (without the # suffix).
const STANDARD_OPS: &[&str] = &[
    "Add",
    "Sub",
    "Mul",
    "Div",
    "Rem",
    "Eq",
    "Neq",
    "Lt",
    "Gt",
    "Le",
    "Ge",
    "Neg",
    "Abs",
    "BitAnd",
    "BitOr",
    "BitXor",
    "Shl",
    "Shr",
    "Sqrt",
    "Sin",
    "Cos",
    "Fabs",
    "Ceil",
    "Floor",
    "Exp",
    "Max",
    "Min",
    "Fma",
    "Pow",
    "Print",
    "Malloc",
    "Free",
    "RotateLeft",
    "RotateRight",
    "ByteSwap",
    "MulHigh",
    "UMulHigh",
    "AddOverflow",
    "SubOverflow",
    "MulOverflow",
    "AddWouldOverflow",
    "SubWouldOverflow",
    "MulWouldOverflow",
    "ToIntSat",
    "ToUIntSat",
    "Copysign",
    "RoundEven",
    "Trunc",
    "Round",
    "IsNaN",
    "IsInf",
    "IsFinite",
    "Ln",
    "Log2",
    "Exp2",
    "Tanh",
    "Atan2",
    "MemMove",
    "MemCmp",
];

#[cfg(test)]
mod tests {
    use super::*;

    /// 2026-10-05 (Phase 0.6, gate-membership<->arm rule): the de-listed
    /// names must be gate-rejected on this lane, not plain-called into
    /// undefined symbols (BUGS.md, undefined-symbol class). GetGlobalId#
    /// joined them — its arm emitted `@__get_global_id`, undefined in the
    /// CPU runtime.
    #[test]
    fn delisted_names_are_gate_rejected() {
        let supported = build_supported_ops();
        for name in [
            "Concat#",
            "GetGlobalSize#",
            "GetLocalId#",
            "Backtrace#",
            "GetGlobalId#",
        ] {
            let src = format!("node report [true][true] {{ let x: Int = {name}(); term; }};");
            let tokens = crate::lexer::tokenize(&src).unwrap();
            let mut p = crate::parser::Parser::new(tokens, &src);
            let items = p.parse_program().unwrap();
            let errs = crate::backend::normalizer::validate_intrinsics(&items, &supported);
            assert!(
                errs.iter().any(|e| e.contains(name)),
                "{name} must be gate-rejected on the LLVM lane, got: {errs:?}"
            );
        }
        // A REAL arm with runtime backing stays admitted (Length# lowers
        // through the collection protocol, no external symbol).
        let src = "node report [true][true] { let x: Int = Length#(5); term; };";
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let items = p.parse_program().unwrap();
        let errs = crate::backend::normalizer::validate_intrinsics(&items, &supported);
        assert!(
            errs.is_empty(),
            "Length# must stay admitted (real arm), got: {errs:?}"
        );
    }

    #[test]
    fn test_validate_explicit_llvm_float() {
        assert!(validate_explicit_llvm("float").is_ok());
    }

    #[test]
    fn test_validate_explicit_llvm_double() {
        assert!(validate_explicit_llvm("double").is_ok());
    }

    #[test]
    fn test_validate_explicit_llvm_invalid() {
        assert!(validate_explicit_llvm("not_a_type").is_err());
    }

    #[test]
    fn test_validate_explicit_llvm_i64() {
        assert!(validate_explicit_llvm("i64").is_ok());
    }

    #[test]
    fn test_validate_explicit_llvm_ptr() {
        assert!(validate_explicit_llvm("ptr").is_ok());
    }

    /// 2026-12-05 (C-intrinsic tier INV-10): every intrinsic added by this
    /// programme has an explicit disposition on the lanes that do not implement
    /// it — a per-name remedy, not a bare "not supported". The C-intrinsic
    /// additions are LLVM-lane operations; a `.abv` kernel that reaches for one
    /// gets the reason and the alternative.
    #[test]
    fn every_new_intrinsic_has_lane_disposition() {
        // The hint table lives in the SHARED gate (src/backend/normalizer.rs),
        // where every lane's rejection message is built.
        use crate::backend::normalizer::lane_hint;
        const NEW_INTRINSICS: &[&str] = &[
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
        ];
        // Positive floor: a truncated list must fail, not pass silently.
        assert_eq!(NEW_INTRINSICS.len(), 27, "the C-intrinsic tier is 27 names");
        let missing: Vec<&str> = NEW_INTRINSICS
            .iter()
            .copied()
            .filter(|n| lane_hint(n).is_none())
            .collect();
        assert!(
            missing.is_empty(),
            "these added intrinsics have no per-lane disposition: {missing:?}"
        );
        // The hints must say something useful, not just echo the name.
        for name in NEW_INTRINSICS {
            let hint = lane_hint(name).expect("disposition");
            assert!(
                hint.len() > 20 && !hint.contains("not supported"),
                "{name}'s hint must name a remedy: {hint}"
            );
        }
    }

    /// 2026-12-06 (typed-asm plan B5a): the physical-register tier needs the
    /// same disposition each lane names. It is a SECOND test rather than an
    /// addition to `NEW_INTRINSICS`, because that list is pinned at the
    /// C-intrinsic tier's 27 names — a pin worth keeping, so a new tier gets
    /// its own.
    #[test]
    fn physreg_intrinsics_have_a_lane_disposition() {
        use crate::backend::normalizer::lane_hint;
        for name in ["ReadPhysReg#", "WritePhysReg#"] {
            let hint = lane_hint(name)
                .unwrap_or_else(|| panic!("{name} has no per-lane disposition"));
            assert!(
                hint.len() > 20 && !hint.contains("not supported"),
                "{name}'s hint must name a remedy: {hint}"
            );
        }
    }

    /// 2026-12-05 (C-intrinsic tier INV-2): every name the LLVM gate ADMITS must
    /// be mentioned by the emitter — as a match arm, a float-lane list entry, or
    /// an operation identity. This is the tripwire for the `Pow#` defect: `Pow`
    /// was in `STANDARD_OPS` with no mention anywhere in `intrinsics.rs`, so it
    /// fell through `emit_intrinsic_call` to `emit_external_call` and emitted
    /// `call i64 @Pow(i64, i64)` — an undefined symbol with an integer ABI.
    ///
    /// A source-text check, deliberately: the alternative (generate a program per
    /// name) cannot reach GPU/device-only names in a unit test, so it would need
    /// an allowlist large enough to hide the defect again. This one is exact for
    /// the failure shape ("admitted, mentioned nowhere") and cheap. It is a
    /// tripwire, not a proof — a comment mentioning the name satisfies it, which
    /// is why the emitter's arms are the only place these names should appear.
    #[test]
    fn admitted_intrinsics_lower() {
        let emitter = include_str!("intrinsics.rs");
        let mut missing: Vec<&str> = Vec::new();
        for op in STANDARD_OPS {
            // The dispatcher matches on the `#`-suffixed name (`"Copy#" =>`),
            // the template/lane lists match on the stripped one (`"Shl"`), so a
            // lowered op is mentioned in exactly one of the two spellings.
            let with_hash = format!("\"{op}#\"");
            let bare = format!("\"{op}\"");
            if !emitter.contains(&with_hash) && !emitter.contains(&bare) {
                missing.push(op);
            }
        }
        // Positive floor: a shrunken gate must fail, not silently pass.
        assert!(
            STANDARD_OPS.len() >= 20,
            "STANDARD_OPS shrank to {} entries",
            STANDARD_OPS.len()
        );
        assert!(
            missing.is_empty(),
            "gate-admitted intrinsics with no emitter mention (the Pow# class): {missing:?}"
        );
    }
}
