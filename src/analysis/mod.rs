pub mod accel;
pub mod address_space;
pub mod advisories;
pub mod allocation;
pub mod array_regions;
pub mod batch_shape;
pub mod boundary_marshalling;
pub mod boundary_ownership;
pub mod call_graph;
pub mod casing;
pub mod causality;
pub mod coalescing;
pub mod coll_length;
pub mod component_instances;
pub mod concurrency_gate;
pub mod cross_reference;
pub mod dataflow;
pub mod defn_liveness;
pub mod density;
pub mod dependency_graph;
pub mod destination_model;
pub mod destination_ownership;
pub mod desugar;
pub mod dfa;
pub mod dyn_concrete_sets;
pub mod electronics;
pub mod electronics_dc;
pub mod electronics_laws;
pub mod entry_point;
pub mod equality_saturation;
pub mod export_abi;
pub mod footprints;
pub mod frgn_dispatch;
pub mod frgn_guard;
pub mod gemm_shape;
pub mod generic_specialization;
pub mod global_lifetime;
pub mod gpu_cost;
pub mod gpu_schedule;
pub mod gpu_strategy;
pub mod gpu_write_proof;
pub mod hold_law;
pub mod image_storage;
pub mod inline_cost;
pub mod interruptibility;
pub mod kernel_plan;
pub mod layout_optimizer;
pub mod licm;
pub mod lifecycle;
pub mod loop_carried;
pub mod loop_shape;
pub mod modulo_partition;
pub mod narrow_slice;
pub mod needs_state_projection;
pub mod node_decompose;
pub mod parallel_loop;
pub mod pgo;
pub mod placement;
pub mod pointer_safety;
pub mod protocol;
pub mod protocol_graph;
pub mod provenance;
pub mod purity;
pub mod range;
pub mod reactor_proof;
pub mod reclamation;
pub mod region;
// 2026-11-16 (per-worker arena plan, Part C): interprocedural resource-effect
// summary consumed by the thread gate (observable sinks, transitive global
// writes, arena need) so concurrency decisions see callee effects.
pub mod obj_linear;
#[cfg(test)]
mod obj_linear_tests;
pub mod resource_effects;
pub mod roofline;
pub mod schema_validator;
pub mod slp_isomorphism;
pub mod soa_projection;
pub mod soa_reorder;
pub mod spawn_pool;
pub mod storage_class;
pub mod strand;
pub mod strict;
pub mod string_concat;
pub mod struct_generator;
pub mod swan_song;
pub mod task_linear;
pub mod task_segments;
pub mod termination;
// 2026-11-15 (thread-assignment plan): `on thread <N>` validation + per-worker
// assignment plan. Soundness half of the CPU-affinity ambiguity keyword.
pub mod thread_plan;
pub mod transition_graph;
pub mod variadic_specialize;
pub mod watchdog;
pub mod web_commits;
/// Determines how a state field behaves in the %State struct layout.
/// Used by the Adaptive Layout Engine (Phase 1) to eliminate unused fields
/// and allocate cache slots for meld-backed deferred projections.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FieldMode {
    /// Field is used and accessed directly — always present in %State.
    Always,
    /// Field has deferred projections (e.g. `strlen#` for CString .#Size)
    /// that are cached. Only used when both lenses are active in a hot loop.
    LazyCached {
        /// Index into the cache slot area appended after regular fields.
        cache_index: usize,
    },
    /// Field is never accessed through any lens — eliminated from %State.
    Never,
}

/// Expand top-level items into their effective transactions: a direct
/// `TopLevel::Transaction`, or the inner transaction of a `sync<group>` /
/// `export` wrapper. 2026-08-09 (Bug 2): sync-group-wrapped nodes were being
/// skipped by every pipeline that iterated `TopLevel::Transaction` directly —
/// the transition graph missed their fields (dead-field elimination dropped
/// them → undefined `@field` globals) and the reactor dispatch was empty
/// (nothing fired). Analyses/backends MUST iterate the effective transactions,
/// not the raw items.
pub fn effective_txns<'a>(items: &'a [crate::ast::TopLevel]) -> Vec<&'a crate::ast::Transaction> {
    let mut out = Vec::new();
    for item in items {
        match item {
            crate::ast::TopLevel::Transaction(t) => out.push(t),
            crate::ast::TopLevel::SyncGroup { item: inner, .. } => {
                if let crate::ast::TopLevel::Transaction(t) = inner.as_ref() {
                    out.push(t);
                }
            }
            crate::ast::TopLevel::Export(e) => {
                if let crate::ast::TopLevel::Transaction(t) = e.inner.as_ref() {
                    out.push(t);
                }
            }
            _ => {}
        }
    }
    out
}
pub mod coll_storage;
pub mod enum_layout;
pub mod enum_repr;
pub mod object_repr;
pub mod tail_carrier;
pub mod tail_recursion;
pub mod verify_bodies;
