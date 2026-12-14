// ── SPIR-V Normalizer — AST Annotation Pass ──────────────────────────
// 2026-07-15: Resolves types via TypeUniverse, flags kernels, validates
// against SPIR-V supported ops.
//
// 2026-07-20: Simplified for hashword protocol. ALU metadata removed.
// Op validation uses hardcoded standard ops instead of TOML config.
// 2026-08-10: user TypeDefs registered via the shared
// backend::register_types::register_typedefs before validation.

use crate::ast::*;
use crate::backend::normalizer;
use crate::backend::register_types::register_typedefs;
use crate::type_universe::TypeUniverse;
use std::collections::HashSet;

/// 2026-07-15: Normalize AST for SPIR-V backend emission.
/// 2026-07-20: No TOML config — hashword protocol replaces op dispatch.
pub fn normalize(
    items: &mut Vec<TopLevel>,
    universe: &mut TypeUniverse,
    int_bits: u64,
) -> Result<(), String> {
    prepare(items, universe, int_bits)?;
    validate_selected(items, items)
}

/// Validate the same projection as the device capability gate. Host-only
/// helpers are not device operations; calls from selected kernels still count.
pub fn validate_selected(items: &[TopLevel], roots: &[TopLevel]) -> Result<(), String> {
    // 2026-07-15: Validate operators against standard op set
    let supported = build_supported_ops();
    let errors = normalizer::validate_intrinsics_from(items, roots, &supported);
    if !errors.is_empty() {
        return Err(format!("SPIR-V normalizer:\n  {}", errors.join("\n  ")));
    }

    Ok(())
}

/// 2026-12-14 (#240): register types before acceleration analysis. Defer
/// validation until selection unless the caller supplies an entire kernel unit.
pub fn prepare(
    items: &mut [TopLevel],
    universe: &mut TypeUniverse,
    int_bits: u64,
) -> Result<(), String> {
    // 2026-08-10: shared type registration — uniform universe population.
    register_typedefs(items, universe, int_bits)?;

    // 2026-07-15: Flag kernel transactions ([idx < N] pattern)
    for item in items.iter_mut() {
        if let TopLevel::Transaction(txn) = item {
            if is_kernel_txn(txn) {
                txn.metadata
                    .insert("is_kernel".into(), PropertyValue::Bool(true));
            }
        }
    }

    // 2026-08-31 (plan abv-gpu-by-default): the universe-property STRIP that
    // lived here (keep-set {is_kernel, disamb, op.*}) is REMOVED — it deleted
    // the `bits`/protocol-category keys the accel eligibility proof
    // (protocol_category) and the casting graph's resolve_spirv_shape read,
    // so every real-pipeline .abv failed flatness with "not a flat scalar
    // type" while fresh-universe unit tests passed. Universe properties are
    // shared frontend state, not backend-local metadata.
    Ok(())
}

fn is_kernel_txn(txn: &crate::ast::top::Transaction) -> bool {
    // 2026-07-15: Kernel if contract has an index-sized precondition
    let pre = &txn.contract.pre_condition;
    let s = format!("{}", pre);
    s.contains("idx") || s.contains("Index")
}

/// Build the set of supported intrinsic names.
///
/// THE declared SPIR-V-lane intrinsic surface. 2026-10-05 (three-surfaces
/// plan Phase 0.3, two-lane audit): synced from 28 to 37 names — the gate
/// was STALE relative to `lower.rs`'s dispatch arms, and only stayed green
/// because the old harvest missed `Statement::Let` initializers and every
/// NESTED expression, so real programs (atomic_inc's
/// `let old = AtomicAddAt#(...)`, workid's `a[i] + (GetGlobalId#(0) ...)`)
/// bypassed the gate entirely. Now that `backend::normalizer` harvests
/// exhaustively (`ast::visit`), the list must equal the emitter's real
/// arm set or working fixtures fail closed.
///
/// Rule: an intrinsic joins this set together with its `lower.rs` arm (+
/// a fixture that exercises it on device) — never one without the other.
/// Undo: remove a name here AND its arm to retire an intrinsic from the
/// lane; adding a name alone never enables lowering.
fn build_supported_ops() -> HashSet<String> {
    [
        // ALU / comparison / bitwise (lower.rs elementwise).
        "Add#",
        "Sub#",
        "Mul#",
        "Div#",
        "Eq#",
        "Lt#",
        "Gt#",
        "BitAnd#",
        "BitOr#",
        "BitXor#",
        "Shl#",
        "Shr#",
        // Scalar math + FMA.
        "Exp#",
        "Sqrt#",
        "Fabs#",
        "Fma#",
        "Max#",
        "Min#",
        // Memory / observability.
        "Malloc#",
        "Free#",
        "Load#",
        "Store#",
        "Print#",
        // Element-addressed atomics (plan 2026-10-01-atomic-element-rmw
        // A4/A5 — atomic_inc.abv pins the lane).
        "AtomicAddAt#",
        "AtomicSubAt#",
        "AtomicXchgAt#",
        "AtomicCasAt#",
        // Lane coordination (2026-09-01 cooperative-row-kernels +
        // warp-slice work): shuffles, ballot, broadcast, subgroup
        // reductions — OpGroupNonUniform*/subgroup ops.
        "ShuffleDown#",
        "ShuffleXor#",
        "SubgroupBallot#",
        "SubgroupBroadcast#",
        "SubgroupFAdd#",
        "SubgroupFMax#",
        "SubgroupFMin#",
        // Kernel builtins + launch geometry.
        "GetGlobalId#",
        "GetLocalId#",
        "WorkgroupSize#",
    ]
    .iter()
    .map(|n| n.to_string())
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::top::{TypeDef, TypeDefBody, TypeDefSlot};
    use std::collections::HashMap;

    fn make_type_def(name: &str, slots: Vec<(&str, Type)>) -> TopLevel {
        TopLevel::TypeDef(Box::new(TypeDef {
            name: name.to_string(),
            type_params: vec![],
            parent: None,
            protocol: Some("Bit".to_string()),
            traits: vec![],
            bit_range: None,
            coll: false,
            ports_in: Vec::new(),
            ports_out: Vec::new(),
            seq: false,
            body: TypeDefBody {
                pins: Vec::new(),
                reference: None,
                slots: slots
                    .into_iter()
                    .map(|(n, ty)| TypeDefSlot {
                        name: n.to_string(),
                        ty,
                        bit_range: None,
                    })
                    .collect(),
                metadata: HashMap::new(),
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
            span: None,
        }))
    }

    #[test]
    fn test_spirv_register_typedefs() {
        let mut u = TypeUniverse::new();
        let items = vec![make_type_def(
            "Point",
            vec![("x", Type::int()), ("y", Type::int())],
        )];
        normalize(&mut items.clone(), &mut u, 32).unwrap();
        let rt = u.get("Point").expect("typedef registered");
        assert_eq!(rt.bytes, 16);
    }
}
