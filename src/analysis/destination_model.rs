// ── Generalized destination model ──────────────────────────────────────
// 2026-10-30 (Phase D1, plan
// docs/plans/2026-10-30-generalized-value-destination-ownership.md): complete
// target-independent destination/ownership schema for all Briev value
// domains.
//
// This module defines the generalized schema and builds a conservative plan
// from the Phase R1 facts. No backend consumes it yet. Unknown shape,
// ownership, aliasing, or boundary information remains boxed/unknown.
//
// Undo: delete this module and the `generalized` field on
// `DestinationOwnershipPlan`; no other code depends on it.

use crate::analysis::destination_ownership::{
    CallableKind, DestinationClass as LegacyDestinationClass, DestinationOwnershipPlan, EscapeKind,
    ParamObligation, ResultDestination, ValueOrigin,
};
use crate::analysis::tail_carrier::build_recursive_carriers;
use crate::ast::{EnumVariant, TopLevel, Type};
use crate::casting::graph::CastingGraph;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Stable callable identity. The namespace keeps definition/transaction/member
/// owners distinguishable while Briev call resolution remains name-based.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CallableId {
    pub namespace: CallableNamespace,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CallableNamespace {
    Definition,
    Transaction,
    CompileTimeDefinition,
    CompileTimeTransaction,
    Member,
    Foreign,
    Unknown,
}

/// Stable identity of one destination/storage cell.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DestinationId {
    pub owner: String,
    pub path: String,
}

/// Stable identity of one semantic value.
///
/// This is intentionally independent of LLVM register numbering. `path` is
/// the canonical source path and `incarnation` distinguishes reinitialized
/// bindings in the same path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SemanticValueId {
    pub callable: CallableId,
    pub kind: SemanticValueKind,
    pub path: String,
    pub incarnation: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SemanticValueKind {
    Parameter,
    Local,
    Temporary,
    CallResult,
    MatchArm,
    LoopItem,
    StateCell,
    External,
    FieldProjection,
    CollectionElement,
    Constructor,
    Unknown,
}

/// Canonical program point. Source paths are stable; expression path is empty
/// for statement-only points.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ProgramPoint {
    pub owner: String,
    pub statement_path: Vec<usize>,
    pub expression_path: Vec<usize>,
}

impl ProgramPoint {
    pub fn key(&self) -> String {
        let statement = self
            .statement_path
            .iter()
            .map(|index| index.to_string())
            .collect::<Vec<_>>()
            .join("_");
        let expression = self
            .expression_path
            .iter()
            .map(|index| index.to_string())
            .collect::<Vec<_>>()
            .join("_");
        if expression.is_empty() {
            format!("{}/{}", self.owner, statement)
        } else {
            format!("{}/{}/e{}", self.owner, statement, expression)
        }
    }
}

/// One observed use of a semantic value.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct UseSite {
    pub point: ProgramPoint,
    pub kind: UseKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum UseKind {
    Read,
    Mutate,
    Project,
    Move,
    Borrow,
}

/// Target-independent physical shape. Unknown named/composite types remain
/// opaque until concrete layout facts are supplied.
#[derive(Debug, Clone, PartialEq)]
pub struct ValueShape {
    pub kind: ValueShapeKind,
    pub ty: Type,
    pub payload_words: Option<u64>,
    pub inline_words: Option<u64>,
    pub boxed_fallback: bool,
    pub recursive: bool,
    pub external_abi: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ValueShapeKind {
    Scalar,
    Enum,
    Object,
    Tuple,
    Collection,
    Slice,
    Closure,
    Task,
    Reference,
    Opaque,
    Unknown,
}

/// Generalized ownership class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum OwnershipClass {
    Owned,
    Borrowed,
    Consumed,
    Shared,
    Unknown,
}

impl OwnershipClass {
    pub fn as_str(self) -> &'static str {
        match self {
            OwnershipClass::Owned => "owned",
            OwnershipClass::Borrowed => "borrowed",
            OwnershipClass::Consumed => "consumed",
            OwnershipClass::Shared => "shared",
            OwnershipClass::Unknown => "unknown",
        }
    }
}

/// Generalized destination class. `ZeroCopyView` requires a lifetime proof
/// that dominates every use and proves no overlapping mutation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GeneralDestinationClass {
    ScalarValue,
    CallerDestination,
    ScalarReplacedObject,
    StableCarrier,
    PackedMemory,
    ZeroCopyView,
    Boxed,
    Unknown,
}

impl GeneralDestinationClass {
    pub fn as_str(self) -> &'static str {
        match self {
            GeneralDestinationClass::ScalarValue => "scalar-value",
            GeneralDestinationClass::CallerDestination => "caller-destination",
            GeneralDestinationClass::ScalarReplacedObject => "scalar-replaced-object",
            GeneralDestinationClass::StableCarrier => "stable-carrier",
            GeneralDestinationClass::PackedMemory => "packed-memory",
            GeneralDestinationClass::ZeroCopyView => "zero-copy-view",
            GeneralDestinationClass::Boxed => "boxed",
            GeneralDestinationClass::Unknown => "unknown",
        }
    }
}

/// Proof status for a plan decision.
#[derive(Debug, Clone, PartialEq)]
pub enum ProofStatus {
    Proven { reasons: BTreeSet<ProofReason> },
    Conservative { reason: FallbackReason },
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProofReason {
    NonEscaping,
    CallerOwnedDestination,
    NonOverlapping,
    StableCarrierLifetime,
    ConsumedAtLastUse,
    BoundaryOwned,
    LayoutAgreement,
}

impl ProofReason {
    pub fn as_str(self) -> &'static str {
        match self {
            ProofReason::NonEscaping => "non-escaping",
            ProofReason::CallerOwnedDestination => "caller-owned-destination",
            ProofReason::NonOverlapping => "non-overlapping",
            ProofReason::StableCarrierLifetime => "stable-carrier-lifetime",
            ProofReason::ConsumedAtLastUse => "consumed-at-last-use",
            ProofReason::BoundaryOwned => "boundary-owned",
            ProofReason::LayoutAgreement => "layout-agreement",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FallbackReason {
    UnknownOwnership,
    MayOverlap,
    Escapes,
    RecursiveOrCyclic,
    ExternalBoundary,
    UnsupportedShape,
    UnknownCallSummary,
}

impl FallbackReason {
    pub fn as_str(self) -> &'static str {
        match self {
            FallbackReason::UnknownOwnership => "unknown-ownership",
            FallbackReason::MayOverlap => "may-overlap",
            FallbackReason::Escapes => "escapes",
            FallbackReason::RecursiveOrCyclic => "recursive-or-cyclic",
            FallbackReason::ExternalBoundary => "external-boundary",
            FallbackReason::UnsupportedShape => "unsupported-shape",
            FallbackReason::UnknownCallSummary => "unknown-call-summary",
        }
    }
}

/// Generalized ownership obligation attached to a value at a program point.
#[derive(Debug, Clone, PartialEq)]
pub struct Obligation {
    pub point: ProgramPoint,
    pub obligation: OwnershipObligation,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum OwnershipObligation {
    CopyBeforeUse,
    MoveBeforeUse,
    MaterializeBeforeBoundary,
    BorrowOnly,
    KeepAlive,
}

impl OwnershipObligation {
    pub fn as_str(self) -> &'static str {
        match self {
            OwnershipObligation::CopyBeforeUse => "copy-before-use",
            OwnershipObligation::MoveBeforeUse => "move-before-use",
            OwnershipObligation::MaterializeBeforeBoundary => "materialize-before-boundary",
            OwnershipObligation::BorrowOnly => "borrow-only",
            OwnershipObligation::KeepAlive => "keep-alive",
        }
    }
}

/// Generalized parameter plan.
#[derive(Debug, Clone, PartialEq)]
pub struct ParameterPlan {
    pub value: SemanticValueId,
    pub ty: Option<Type>,
    pub obligation: ParamObligation,
    pub destination: Option<DestinationId>,
    pub requires_copy: bool,
}

/// Generalized result plan.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultPlan {
    pub value: Option<SemanticValueId>,
    pub ty: Option<Type>,
    pub destination: GeneralResultDestination,
    pub requires_materialization: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum GeneralResultDestination {
    Void,
    SsaValue,
    CallerDestination,
    Boxed,
    Unknown,
}

impl GeneralResultDestination {
    pub fn as_str(self) -> &'static str {
        match self {
            GeneralResultDestination::Void => "void",
            GeneralResultDestination::SsaValue => "ssa-value",
            GeneralResultDestination::CallerDestination => "caller-destination",
            GeneralResultDestination::Boxed => "boxed",
            GeneralResultDestination::Unknown => "unknown",
        }
    }
}

/// Hidden internal ABI parameters selected for a callable. Public ABI is not
/// part of this plan.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HiddenAbiPlan {
    pub state: bool,
    pub plain: bool,
    pub enum_result_destination: bool,
    pub tail_carriers: u64,
    pub object_result_destination: bool,
}

/// Generalized per-callable plan.
#[derive(Debug, Clone, PartialEq)]
pub struct CallablePlan {
    pub callable: CallableId,
    pub exported: bool,
    pub direct_recursive: bool,
    pub parameters: Vec<ParameterPlan>,
    pub result: ResultPlan,
    pub hidden_abi: HiddenAbiPlan,
    pub proof: ProofStatus,
}

/// Generalized argument plan.
#[derive(Debug, Clone, PartialEq)]
pub struct ArgumentPlan {
    pub value: SemanticValueId,
    pub obligation: ParamObligation,
    pub requires_copy: bool,
    pub may_overlap_callee_destination: bool,
}

/// Generalized result-use plan at a call site.
#[derive(Debug, Clone, PartialEq)]
pub struct ResultUsePlan {
    pub value: SemanticValueId,
    pub destination: Option<DestinationId>,
    pub class: GeneralDestinationClass,
    pub requires_copy: bool,
}

/// Generalized call-site plan.
#[derive(Debug, Clone, PartialEq)]
pub struct CallPlan {
    pub site: ProgramPoint,
    pub callee: CallableId,
    pub arguments: Vec<ArgumentPlan>,
    pub result: Option<ResultUsePlan>,
    pub may_overlap_inputs: bool,
    pub proof: ProofStatus,
}

/// One loop-carried value and its carrier obligation.
#[derive(Debug, Clone, PartialEq)]
pub struct LoopValuePlan {
    pub value: SemanticValueId,
    pub carrier: DestinationId,
    /// Source binding when R1 knows it. Foreach lowering consumes this to
    /// select the frame slot set without re-walking statement bodies.
    pub source_name: Option<String>,
    pub site: String,
    pub class: GeneralDestinationClass,
    pub requires_backedge_copy: bool,
    pub proof: ProofStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecursiveCarrierArgClass {
    InlineNested,
    ExistingCarrier,
    /// Present only as an internal invariant guard; approved carrier plans
    /// never contain an unsupported recursive arm.
    Unsupported,
}

/// One recursive-call parameter that must live in a stable carrier image.
#[derive(Debug, Clone, PartialEq)]
pub struct RecursiveCarrierValue {
    pub parameter: SemanticValueId,
    pub param_index: usize,
    pub param_name: String,
    pub result_local: String,
    pub sret_callee: String,
    pub arg_classes: Vec<RecursiveCarrierArgClass>,
    pub carrier: DestinationId,
    pub class: GeneralDestinationClass,
    pub requires_backedge_copy: bool,
    pub proof: ProofStatus,
}

/// Stable carriers for a direct self-tail-recursive callable.
#[derive(Debug, Clone, PartialEq)]
pub struct RecursiveCarrierPlan {
    pub callable: CallableId,
    pub carriers: Vec<RecursiveCarrierValue>,
    pub proof: ProofStatus,
}

/// Canonical loop storage. `Plain` and `Volatile` remain explicit names for
/// storage-inference, but the current shape pass emits only Local/Machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopStorage {
    Local,
    Plain,
    Machine,
    Volatile,
}

/// Loop-engine storage decision for one carried field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopFieldRepresentation {
    /// Loop-local SSA phi; no post-loop state commitment.
    Phi,
    /// Stable state carrier; committed at loop convergence.
    StateCarrier,
    /// Never written by the loop; hoist to a preheader value.
    LoopInvariant,
    /// Written but never read; no phi or backedge.
    Dead,
}

/// One carried field's loop-engine destination.
#[derive(Debug, Clone, PartialEq)]
pub struct LoopFieldPlan {
    pub field: String,
    pub storage: LoopStorage,
    pub representation: LoopFieldRepresentation,
    pub proof: ProofStatus,
}

/// Unified loop-engine destination plan for a bounded reactive node.
#[derive(Debug, Clone, PartialEq)]
pub struct LoopEnginePlan {
    pub node: String,
    pub counter: String,
    pub fields: BTreeMap<String, LoopFieldPlan>,
    pub proof: ProofStatus,
}

/// Generalized loop plan.
#[derive(Debug, Clone, PartialEq)]
pub struct LoopPlan {
    pub loop_id: DestinationId,
    pub carrier_values: Vec<LoopValuePlan>,
    pub iteration_local_values: Vec<SemanticValueId>,
    pub proof: ProofStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BoundaryDirection {
    Export,
    Import,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BoundaryRole {
    Parameter,
    Result,
}

/// One typed ABI value crossing. The plan records the class conversion; D7
/// lowering consumes it instead of inferring ownership at the call site.
#[derive(Debug, Clone, PartialEq)]
pub struct BoundaryValuePlan {
    pub role: BoundaryRole,
    pub name: String,
    pub ty: Option<Type>,
    pub internal_class: GeneralDestinationClass,
    pub external_class: GeneralDestinationClass,
    pub conversion: BoundaryConversion,
    pub ownership: OwnershipClass,
    pub proof: ProofStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BoundaryKind {
    Export,
    ForeignCall,
    RuntimeHelper,
    WebView,
    PersistedState,
    ForeignTask,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BoundaryConversion {
    None,
    BoxAtBoundary,
    UnboxAtBoundary,
    CopyAtBoundary,
    ZeroCopyWithLifetimeProof,
    WidthConvert,
}

impl BoundaryConversion {
    pub fn as_str(self) -> &'static str {
        match self {
            BoundaryConversion::None => "none",
            BoundaryConversion::BoxAtBoundary => "box-at-boundary",
            BoundaryConversion::UnboxAtBoundary => "unbox-at-boundary",
            BoundaryConversion::CopyAtBoundary => "copy-at-boundary",
            BoundaryConversion::ZeroCopyWithLifetimeProof => "zero-copy-with-lifetime-proof",
            BoundaryConversion::WidthConvert => "width-convert",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BoundaryPlan {
    pub boundary: DestinationId,
    pub kind: BoundaryKind,
    pub direction: BoundaryDirection,
    pub internal_class: GeneralDestinationClass,
    pub external_class: GeneralDestinationClass,
    pub conversion: BoundaryConversion,
    pub ownership: OwnershipClass,
    pub proof: ProofStatus,
    pub values: Vec<BoundaryValuePlan>,
}

/// One declared enum variant (constructor) in semantic form.
#[derive(Debug, Clone, PartialEq)]
pub struct EnumVariantPlan {
    pub name: String,
    /// `None` for a unit variant; `Some(Tuple)` for multi-field payloads.
    pub payload: Option<Type>,
}

/// Declared enum shape. Physical word counts remain the backend's
/// `EnumLayoutPlanner` responsibility; this record carries the semantic
/// constructor set and payload types without guessing layout.
#[derive(Debug, Clone, PartialEq)]
pub struct EnumDefinitionPlan {
    pub name: String,
    pub type_params: Vec<String>,
    pub variants: Vec<EnumVariantPlan>,
    /// Source declaration order used for deterministic constructor tag lookup.
    pub declaration_order: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnumResultRepresentation {
    InlineLocal,
    CallerDestination,
    Boxed,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConstructorAgreement {
    AllConstructors,
    ContainsNonConstructor,
    Unknown,
}

/// Per-callable enum result plan. The plan records agreement and destination;
/// D3 migration consumes it, while unmigrated callables stay on the current
/// emitter path.
#[derive(Debug, Clone, PartialEq)]
pub struct EnumCallablePlan {
    pub callable: CallableId,
    pub result_type: Option<Type>,
    pub representation: EnumResultRepresentation,
    pub agreement: ConstructorAgreement,
    pub hidden_destination: bool,
    pub proof: ProofStatus,
}

/// One declared object/struct field.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectFieldPlan {
    pub name: String,
    pub ty: Type,
}

/// Declared object/struct shape. Physical layout stays in the backend.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectDefinitionPlan {
    pub name: String,
    pub type_params: Vec<String>,
    pub fields: Vec<ObjectFieldPlan>,
}

/// One observed object construction and its escape state.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectValuePlan {
    pub value: SemanticValueId,
    pub ty: Type,
    pub object: String,
    pub class: GeneralDestinationClass,
    pub escapes: BTreeSet<EscapeKind>,
    pub requires_materialization: bool,
    pub proof: ProofStatus,
}

/// Sink categories covered by the D5 container/state lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DestinationSinkKind {
    State,
    Collection,
    ObjectField,
}

impl DestinationSinkKind {
    pub fn as_str(self) -> &'static str {
        match self {
            DestinationSinkKind::State => "state",
            DestinationSinkKind::Collection => "collection",
            DestinationSinkKind::ObjectField => "object-field",
        }
    }
}

/// One state/collection/object-field destination. Copy elimination is a later
/// D5 slice; every observed sink starts conservative.
#[derive(Debug, Clone, PartialEq)]
pub struct DestinationSinkPlan {
    pub destination: DestinationId,
    pub value: SemanticValueId,
    pub kind: DestinationSinkKind,
    pub class: GeneralDestinationClass,
    pub requires_copy: bool,
    pub proof: ProofStatus,
}

/// Proof-derived foreach slot obligation consumed by lowering.
#[derive(Debug, Clone, PartialEq)]
pub struct ForeachCarrierObligation {
    pub name: String,
    pub class: GeneralDestinationClass,
    pub requires_backedge_copy: bool,
    pub proof: ProofStatus,
}

/// A tuple construction destination. Tuple element types are not yet known by
/// R1, so `element_types` remains a typed-hole rather than guessing layout.
#[derive(Debug, Clone, PartialEq)]
pub struct TupleDestinationPlan {
    pub destination: DestinationId,
    pub value: SemanticValueId,
    pub element_count: usize,
    pub class: GeneralDestinationClass,
    pub requires_materialization: bool,
    pub proof: ProofStatus,
}

/// Generalized value fact.
#[derive(Debug, Clone, PartialEq)]
pub struct GeneralValueFact {
    pub id: SemanticValueId,
    pub ty: Option<Type>,
    pub shape: ValueShape,
    pub ownership: OwnershipClass,
    pub destination: GeneralDestinationClass,
    pub may_overlap: bool,
    pub proof: ProofStatus,
}

/// Generalized Phase D1 result.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GeneralizedDestinationOwnershipPlan {
    pub values: BTreeMap<SemanticValueId, GeneralValueFact>,
    pub callables: BTreeMap<CallableId, CallablePlan>,
    pub call_sites: BTreeMap<ProgramPoint, CallPlan>,
    pub loops: BTreeMap<DestinationId, LoopPlan>,
    pub boundaries: BTreeMap<DestinationId, BoundaryPlan>,
    pub enums: BTreeMap<String, EnumDefinitionPlan>,
    pub enum_callables: BTreeMap<CallableId, EnumCallablePlan>,
    pub objects: BTreeMap<String, ObjectDefinitionPlan>,
    pub object_values: BTreeMap<SemanticValueId, ObjectValuePlan>,
    /// 2026-11-23 (#158): owner → object types that MUST NOT be stack-placed
    /// because some value of that type escapes the owner. The aggregate over
    /// `object_values` alone is not enough: it only sees values the ownership
    /// walk classified `ScalarReplacedObject`, and a value bound to a
    /// REASSIGNED local keeps its escape facts on the binding's own fact,
    /// outside that class. The stack image then outlived the frame that owned
    /// it (`ret i64` of a dead slot).
    pub stack_object_vetoes: BTreeMap<String, BTreeSet<String>>,
    pub sinks: BTreeMap<DestinationId, DestinationSinkPlan>,
    pub tuples: BTreeMap<DestinationId, TupleDestinationPlan>,
    pub recursive_carriers: BTreeMap<CallableId, RecursiveCarrierPlan>,
    pub loop_engines: BTreeMap<String, LoopEnginePlan>,
}

impl GeneralizedDestinationOwnershipPlan {
    /// Deterministic debug snapshot. Derived `Debug` over ordered maps is
    /// stable for a given compiler version and is sufficient for D1 evidence.
    pub fn debug_snapshot(&self) -> String {
        format!("{self:#?}")
    }

    /// Object types that may be stack/scalar lowered in each callable: every
    /// observed object value of that type in the owner is proven non-escaping.
    /// A single escaping alias removes the type for that owner.
    /// Frozen foreign-import boundary for a symbol name.
    pub fn foreign_boundary(&self, name: &str) -> Option<&BoundaryPlan> {
        let boundary = DestinationId {
            owner: name.to_string(),
            path: "boundary/foreign".to_string(),
        };
        self.boundaries
            .get(&boundary)
            .filter(|plan| plan.kind == BoundaryKind::ForeignCall)
    }

    /// Frozen export boundary for a callable name.
    pub fn export_boundary(&self, name: &str) -> Option<&BoundaryPlan> {
        let boundary = DestinationId {
            owner: name.to_string(),
            path: "boundary/export".to_string(),
        };
        self.boundaries
            .get(&boundary)
            .filter(|plan| plan.kind == BoundaryKind::Export)
    }

    /// Stable recursive-carrier plan for a defn, if R1 approved one.
    pub fn recursive_carrier_plan(&self, name: &str) -> Option<&RecursiveCarrierPlan> {
        self.recursive_carriers
            .values()
            .find(|plan| plan.callable.name == name)
    }

    /// Proof-approved recursive carrier obligations. Unsupported argument
    /// arms and unproven lifetimes never become carrier slots.
    pub fn recursive_carrier_obligations(&self, name: &str) -> Vec<RecursiveCarrierValue> {
        self.recursive_carrier_plan(name)
            .map(|plan| {
                plan.carriers
                    .iter()
                    .filter(|carrier| {
                        !carrier
                            .arg_classes
                            .contains(&RecursiveCarrierArgClass::Unsupported)
                            && matches!(carrier.proof, ProofStatus::Proven { .. })
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Binding names carried by foreach loops in an owner. The backend uses
    /// the owner-wide set today; slot selection is conservative across sibling
    /// foreach loops but requires no statement rewalk.
    pub fn foreach_carrier_obligations(
        &self,
        owner: &str,
    ) -> BTreeMap<String, ForeachCarrierObligation> {
        self.loops
            .values()
            .filter(|loop_plan| loop_plan.loop_id.owner == owner)
            .flat_map(|loop_plan| loop_plan.carrier_values.iter())
            .filter_map(|value| {
                value.source_name.as_ref().map(|name| {
                    (
                        name.clone(),
                        ForeachCarrierObligation {
                            name: name.clone(),
                            class: value.class,
                            requires_backedge_copy: value.requires_backedge_copy,
                            proof: value.proof.clone(),
                        },
                    )
                })
            })
            .collect()
    }

    pub fn stack_object_types_by_owner(&self) -> BTreeMap<String, BTreeSet<String>> {
        let mut groups: BTreeMap<String, BTreeMap<String, bool>> = BTreeMap::new();
        for value in self.object_values.values() {
            let owner = value.value.callable.name.clone();
            groups
                .entry(owner)
                .or_default()
                .entry(value.object.clone())
                .and_modify(|safe| *safe &= !value.requires_materialization)
                .or_insert(!value.requires_materialization);
        }
        for (owner, vetoed) in &self.stack_object_vetoes {
            let Some(objects) = groups.get_mut(owner) else {
                continue;
            };
            for object in vetoed {
                objects.insert(object.clone(), false);
            }
        }
        groups
            .into_iter()
            .filter_map(|(owner, objects)| {
                let types: BTreeSet<String> = objects
                    .into_iter()
                    .filter_map(|(object, safe)| safe.then_some(object))
                    .collect();
                (!types.is_empty()).then_some((owner, types))
            })
            .collect()
    }

    /// Callables whose enum result uses the hidden caller destination. This
    /// is the plan-driven replacement for `sret_safe_defns`; only callables
    /// already proven safe/atomic by the enum representation analysis appear.
    pub fn enum_hidden_result_callables(&self) -> BTreeSet<String> {
        self.enum_callables
            .values()
            .filter(|plan| {
                plan.representation == EnumResultRepresentation::CallerDestination
                    && plan.hidden_destination
            })
            .map(|plan| plan.callable.name.clone())
            .collect()
    }

    /// Number of plan facts still conservative. This makes hidden fallback
    /// visible to reports without printing during normal compilation.
    pub fn conservative_count(&self) -> usize {
        self.values
            .values()
            .filter(|fact| {
                matches!(
                    fact.proof,
                    ProofStatus::Conservative { .. } | ProofStatus::Unknown
                )
            })
            .count()
            + self
                .callables
                .values()
                .filter(|plan| {
                    matches!(
                        plan.proof,
                        ProofStatus::Conservative { .. } | ProofStatus::Unknown
                    )
                })
                .count()
            + self
                .call_sites
                .values()
                .filter(|plan| {
                    matches!(
                        plan.proof,
                        ProofStatus::Conservative { .. } | ProofStatus::Unknown
                    )
                })
                .count()
            + self
                .loops
                .values()
                .filter(|plan| {
                    matches!(
                        plan.proof,
                        ProofStatus::Conservative { .. } | ProofStatus::Unknown
                    )
                })
                .count()
            + self
                .boundaries
                .values()
                .filter(|plan| {
                    matches!(
                        plan.proof,
                        ProofStatus::Conservative { .. } | ProofStatus::Unknown
                    )
                })
                .count()
    }
}

/// Build the generalized Phase D1 schema from the Phase R1 facts.
///
/// Construction is deliberately conservative: every generalized value is
/// `Unknown` ownership unless R1 proves a narrower fact, every non-primitive
/// shape is opaque, every loop/boundary set is empty until dedicated walkers
/// are added in later phases.
pub fn build(
    items: &[TopLevel],
    legacy: &DestinationOwnershipPlan,
) -> GeneralizedDestinationOwnershipPlan {
    let mut plan = GeneralizedDestinationOwnershipPlan::default();
    let shapes = callable_shapes(items, legacy);

    for (name, summary) in &legacy.callables {
        let (callable_plan, facts) = build_callable(name, summary, &shapes);
        plan.values
            .extend(facts.into_iter().map(|fact| (fact.id.clone(), fact)));
        plan.callables
            .insert(callable_plan.callable.clone(), callable_plan);
    }

    for (site_id, call) in &legacy.call_sites {
        let (call_plan, facts) = build_call(site_id, call);
        plan.values
            .extend(facts.into_iter().map(|fact| (fact.id.clone(), fact)));
        plan.call_sites.insert(call_plan.site.clone(), call_plan);
    }

    plan.loops = build_loops(legacy);
    plan.boundaries = build_boundaries(items, legacy, &shapes);
    let loop_facts: Vec<GeneralValueFact> = plan
        .loops
        .values()
        .flat_map(|loop_plan| loop_plan.carrier_values.iter())
        .map(|carrier| {
            general_fact(
                carrier.value.clone(),
                None,
                OwnershipClass::Unknown,
                GeneralDestinationClass::Boxed,
            )
        })
        .collect();
    plan.values
        .extend(loop_facts.into_iter().map(|fact| (fact.id.clone(), fact)));
    plan.enums = build_enum_definitions(items);
    plan.enum_callables = build_enum_callables(items, legacy, &plan.enums);
    mark_enum_value_shapes(&mut plan.values, &plan.enums);
    plan.objects = build_object_definitions(items);
    plan.object_values = build_object_values(legacy, &plan.objects);
    plan.stack_object_vetoes = build_stack_object_vetoes(legacy, &plan.objects);
    insert_object_facts(&mut plan.values, &plan.object_values);
    mark_object_value_shapes(&mut plan.values, &plan.objects);
    insert_legacy_value_facts(legacy, &mut plan.values);
    plan.sinks = build_sink_plans(legacy);
    plan.tuples = build_tuple_plans(legacy);
    plan.recursive_carriers = build_recursive_carriers(items);
    populate_hidden_tail_carriers(&mut plan.callables, &plan.recursive_carriers);
    plan
}

fn facts_for_summary<'a>(
    legacy: &'a DestinationOwnershipPlan,
    name: &str,
) -> Option<&'a crate::analysis::destination_ownership::CallableDestinationFacts> {
    let owners = [
        format!("defn:{name}"),
        format!("txn:{name}"),
        format!("ctxn:{name}"),
    ];
    legacy
        .callables_by_owner
        .values()
        .find(|facts| owners.iter().any(|owner| owner == &facts.owner))
}

fn populate_hidden_tail_carriers(
    callables: &mut BTreeMap<CallableId, CallablePlan>,
    carriers: &BTreeMap<CallableId, RecursiveCarrierPlan>,
) {
    for (callable, plan) in carriers {
        if let Some(callable_plan) = callables.get_mut(callable) {
            callable_plan.hidden_abi.tail_carriers = plan.carriers.len() as u64;
        }
    }
}

/// Attach loop-engine destination plans to the generalized plan.
///
/// `LoopShape.local_fields` is the canonical Local proof. A carried field not
/// in that proof is a stable state carrier. The former materialization map was
/// a duplicate derivation and is retired.
pub fn attach_loop_engine_plans(
    plan: &mut GeneralizedDestinationOwnershipPlan,
    shapes: &std::collections::HashMap<String, crate::analysis::loop_shape::LoopShape>,
) {
    plan.loop_engines = shapes
        .iter()
        .map(|(node, shape)| {
            let fields = shape
                .field_classes
                .iter()
                .map(|(field, class)| {
                    let storage = if shape.local_fields.contains(field) {
                        LoopStorage::Local
                    } else {
                        LoopStorage::Machine
                    };
                    let (representation, proof) = match class {
                        crate::analysis::loop_carried::FieldClass::LoopCarried => match storage {
                            LoopStorage::Local => (
                                LoopFieldRepresentation::Phi,
                                ProofStatus::Proven {
                                    reasons: BTreeSet::from([ProofReason::NonEscaping]),
                                },
                            ),
                            _ => (
                                LoopFieldRepresentation::StateCarrier,
                                ProofStatus::Proven {
                                    reasons: BTreeSet::from([ProofReason::StableCarrierLifetime]),
                                },
                            ),
                        },
                        crate::analysis::loop_carried::FieldClass::LoopInvariant => (
                            LoopFieldRepresentation::LoopInvariant,
                            ProofStatus::Proven {
                                reasons: BTreeSet::from([ProofReason::NonEscaping]),
                            },
                        ),
                        crate::analysis::loop_carried::FieldClass::Dead => (
                            LoopFieldRepresentation::Dead,
                            ProofStatus::Proven {
                                reasons: BTreeSet::from([ProofReason::NonEscaping]),
                            },
                        ),
                    };
                    (
                        field.clone(),
                        LoopFieldPlan {
                            field: field.clone(),
                            storage,
                            representation,
                            proof,
                        },
                    )
                })
                .collect();
            let engine = LoopEnginePlan {
                node: node.clone(),
                counter: shape.counter.clone(),
                fields,
                proof: ProofStatus::Proven {
                    reasons: BTreeSet::from([ProofReason::StableCarrierLifetime]),
                },
            };
            (node.clone(), engine)
        })
        .collect();
}

fn insert_legacy_value_facts(
    legacy: &DestinationOwnershipPlan,
    values: &mut BTreeMap<SemanticValueId, GeneralValueFact>,
) {
    let facts = legacy
        .callables_by_owner
        .values()
        .flat_map(|facts| facts.values.values())
        .filter_map(|fact| {
            let id = legacy_semantic_value(fact);
            values.contains_key(&id).then_some(()).map(|()| (id, fact))
        })
        .map(|(id, fact)| {
            general_fact(
                id,
                fact.ty.clone(),
                OwnershipClass::Unknown,
                general_legacy_class(fact.class),
            )
        })
        .collect::<Vec<_>>();
    values.extend(facts.into_iter().map(|fact| (fact.id.clone(), fact)));
}

fn general_legacy_class(class: LegacyDestinationClass) -> GeneralDestinationClass {
    match class {
        LegacyDestinationClass::ScalarValue => GeneralDestinationClass::ScalarValue,
        LegacyDestinationClass::CallerDestination => GeneralDestinationClass::CallerDestination,
        LegacyDestinationClass::ScalarReplacedObject => {
            GeneralDestinationClass::ScalarReplacedObject
        }
        LegacyDestinationClass::StableCarrier => GeneralDestinationClass::StableCarrier,
        LegacyDestinationClass::PackedMemory => GeneralDestinationClass::PackedMemory,
        LegacyDestinationClass::Boxed | LegacyDestinationClass::Unknown => {
            GeneralDestinationClass::Boxed
        }
        LegacyDestinationClass::Borrowed => GeneralDestinationClass::Unknown,
    }
}

fn legacy_semantic_value(
    fact: &crate::analysis::destination_ownership::ValueFact,
) -> SemanticValueId {
    semantic_value(
        &CallableId {
            namespace: CallableNamespace::Unknown,
            name: fact.id.owner.clone(),
        },
        SemanticValueKind::Local,
        &fact.id.path,
        0,
    )
}

fn build_sink_plans(
    legacy: &DestinationOwnershipPlan,
) -> BTreeMap<DestinationId, DestinationSinkPlan> {
    legacy
        .callables_by_owner
        .values()
        .flat_map(|facts| facts.values.values())
        .flat_map(fact_sink_plans)
        .collect()
}

fn fact_sink_plans(
    fact: &crate::analysis::destination_ownership::ValueFact,
) -> Vec<(DestinationId, DestinationSinkPlan)> {
    fact.sinks
        .iter()
        .filter_map(|(kind, sites)| destination_sink_kind(*kind).map(|kind| (kind, sites)))
        .flat_map(|(kind, sites)| {
            sites.iter().map(move |site| {
                let destination = DestinationId {
                    owner: fact.id.owner.clone(),
                    path: format!("{}/{}/{}", fact.id.path, kind.as_str(), site),
                };
                let plan = DestinationSinkPlan {
                    destination: destination.clone(),
                    value: legacy_semantic_value(fact),
                    kind,
                    class: GeneralDestinationClass::Boxed,
                    requires_copy: true,
                    proof: ProofStatus::Conservative {
                        reason: FallbackReason::UnknownOwnership,
                    },
                };
                (destination, plan)
            })
        })
        .collect()
}

fn destination_sink_kind(
    kind: crate::analysis::destination_ownership::SinkKind,
) -> Option<DestinationSinkKind> {
    match kind {
        crate::analysis::destination_ownership::SinkKind::StateStore => {
            Some(DestinationSinkKind::State)
        }
        crate::analysis::destination_ownership::SinkKind::CollectionInsert => {
            Some(DestinationSinkKind::Collection)
        }
        crate::analysis::destination_ownership::SinkKind::ObjectFieldStore => {
            Some(DestinationSinkKind::ObjectField)
        }
        _ => None,
    }
}

fn build_tuple_plans(
    legacy: &DestinationOwnershipPlan,
) -> BTreeMap<DestinationId, TupleDestinationPlan> {
    legacy
        .callables_by_owner
        .values()
        .flat_map(|facts| facts.values.values())
        .filter(|fact| fact.origins.contains(&ValueOrigin::Composite))
        .filter_map(|fact| {
            let element_count = fact.tuple_element_count?;
            let destination = DestinationId {
                owner: fact.id.owner.clone(),
                path: format!("{}/tuple", fact.id.path),
            };
            let class = general_legacy_class(fact.class);
            let plan = TupleDestinationPlan {
                destination: destination.clone(),
                value: legacy_semantic_value(fact),
                element_count,
                class,
                requires_materialization: matches!(
                    class,
                    GeneralDestinationClass::Boxed | GeneralDestinationClass::Unknown
                ),
                proof: ProofStatus::Conservative {
                    reason: FallbackReason::UnknownOwnership,
                },
            };
            Some((destination, plan))
        })
        .collect()
}

fn build_object_definitions(items: &[TopLevel]) -> BTreeMap<String, ObjectDefinitionPlan> {
    items
        .iter()
        .filter_map(object_definition)
        .map(|plan| (plan.name.clone(), plan))
        .collect()
}

fn object_definition(item: &TopLevel) -> Option<ObjectDefinitionPlan> {
    match item {
        TopLevel::TypeDef(td) => {
            if td.coll || td.parent.is_some() || td.protocol.is_some() {
                return None;
            }
            let fields: Vec<ObjectFieldPlan> = td
                .body
                .slots
                .iter()
                .filter(|slot| !slot.name.starts_with("__variant_"))
                .map(|slot| ObjectFieldPlan {
                    name: slot.name.clone(),
                    ty: slot.ty.clone(),
                })
                .collect();
            if fields.is_empty() {
                return None;
            }
            Some(ObjectDefinitionPlan {
                name: td.name.clone(),
                type_params: td.type_params.iter().map(|p| p.name.clone()).collect(),
                fields,
            })
        }
        TopLevel::StaticStruct(s) => Some(ObjectDefinitionPlan {
            name: s.name.clone(),
            type_params: s.type_params.iter().map(|p| p.name.clone()).collect(),
            fields: s
                .fields
                .iter()
                .map(|(name, ty)| ObjectFieldPlan {
                    name: name.clone(),
                    ty: ty.clone(),
                })
                .collect(),
        }),
        TopLevel::Export(export) => object_definition(export.inner.as_ref()),
        _ => None,
    }
}

/// 2026-11-23 (#158): object types that must not be stack-placed in an owner
/// because SOME value of the type escapes it.
///
/// The aggregate in `stack_object_types_by_owner` is only as truthful as the
/// set it aggregates, and `build_object_values` keeps only the values the
/// ownership walk classified `ScalarReplacedObject`. A local that is declared,
/// reassigned, and then returned (`let t: S = s; when c { t = S { .. }; };
/// term t;`) carries its `Returned` escape on the binding's own fact, which is
/// not in that class — so the type looked escape-free and the literal image was
/// stack-placed under a handle that outlived the frame (#158, #159).
///
/// Shared by the AST and HIR builders through `stack_object_vetoes` below: both
/// walk the same plan schema, so the projection supplies (owner, declared type,
/// escapes-non-empty) and this function decides the veto.
pub fn stack_object_vetoes<'a>(
    objects: &BTreeMap<String, ObjectDefinitionPlan>,
    facts: impl Iterator<Item = (&'a str, Option<&'a Type>, bool)>,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut vetoes: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (owner, ty, escapes) in facts {
        if !escapes {
            continue;
        }
        let Some(ty) = ty else { continue };
        let Some(object) = object_type_name(ty) else {
            continue;
        };
        if !objects.contains_key(object) {
            continue;
        }
        vetoes
            .entry(owner.to_string())
            .or_default()
            .insert(object.to_string());
    }
    vetoes
}

fn build_stack_object_vetoes(
    legacy: &DestinationOwnershipPlan,
    objects: &BTreeMap<String, ObjectDefinitionPlan>,
) -> BTreeMap<String, BTreeSet<String>> {
    stack_object_vetoes(
        objects,
        legacy.callables_by_owner.values().flat_map(|facts| {
            facts
                .values
                .values()
                .map(|fact| (fact.id.owner.as_str(), fact.ty.as_ref(), !fact.escapes.is_empty()))
        }),
    )
}

fn build_object_values(
    legacy: &DestinationOwnershipPlan,
    objects: &BTreeMap<String, ObjectDefinitionPlan>,
) -> BTreeMap<SemanticValueId, ObjectValuePlan> {
    legacy
        .callables_by_owner
        .values()
        .flat_map(|facts| facts.values.values())
        .filter_map(|fact| object_value(fact, objects))
        .map(|plan| (plan.value.clone(), plan))
        .collect()
}

fn object_value(
    fact: &crate::analysis::destination_ownership::ValueFact,
    objects: &BTreeMap<String, ObjectDefinitionPlan>,
) -> Option<ObjectValuePlan> {
    if fact.class != LegacyDestinationClass::ScalarReplacedObject {
        return None;
    }
    let ty = fact.ty.clone()?;
    let object = object_type_name(&ty)?.to_string();
    if !objects.contains_key(&object) {
        return None;
    }
    let requires_materialization = !fact.escapes.is_empty();
    let class = if requires_materialization {
        GeneralDestinationClass::Boxed
    } else {
        GeneralDestinationClass::ScalarReplacedObject
    };
    let proof = if requires_materialization {
        ProofStatus::Conservative {
            reason: FallbackReason::Escapes,
        }
    } else {
        ProofStatus::Proven {
            reasons: BTreeSet::from([ProofReason::NonEscaping]),
        }
    };
    Some(ObjectValuePlan {
        value: semantic_value(
            &CallableId {
                namespace: CallableNamespace::Unknown,
                name: fact.id.owner.clone(),
            },
            SemanticValueKind::Local,
            &fact.id.path,
            0,
        ),
        ty,
        object,
        class,
        escapes: fact.escapes.clone(),
        requires_materialization,
        proof,
    })
}

fn insert_object_facts(
    values: &mut BTreeMap<SemanticValueId, GeneralValueFact>,
    object_values: &BTreeMap<SemanticValueId, ObjectValuePlan>,
) {
    for object in object_values.values() {
        if values.contains_key(&object.value) {
            continue;
        }
        let fact = general_fact(
            object.value.clone(),
            Some(object.ty.clone()),
            OwnershipClass::Owned,
            object.class,
        );
        values.insert(object.value.clone(), fact);
    }
}

fn mark_object_value_shapes(
    values: &mut BTreeMap<SemanticValueId, GeneralValueFact>,
    objects: &BTreeMap<String, ObjectDefinitionPlan>,
) {
    for fact in values.values_mut() {
        if fact
            .ty
            .as_ref()
            .and_then(object_type_name)
            .is_some_and(|name| objects.contains_key(name))
        {
            fact.shape.kind = ValueShapeKind::Object;
        }
    }
}

fn object_type_name(ty: &Type) -> Option<&str> {
    match ty {
        Type::Custom(name) | Type::Applied(name, _) => Some(name.as_str()),
        _ => None,
    }
}

fn build_enum_definitions(items: &[TopLevel]) -> BTreeMap<String, EnumDefinitionPlan> {
    items
        .iter()
        .enumerate()
        .filter_map(|(order, item)| enum_definition(item, order))
        .map(|plan| (plan.name.clone(), plan))
        .collect()
}

fn enum_definition(item: &TopLevel, declaration_order: usize) -> Option<EnumDefinitionPlan> {
    match item {
        TopLevel::Enum(e) => Some(EnumDefinitionPlan {
            name: e.name.clone(),
            type_params: e.type_params.iter().map(|p| p.name.clone()).collect(),
            variants: e.variants.iter().map(enum_variant_plan).collect(),
            declaration_order,
        }),
        TopLevel::TypeDef(td) => {
            let variants: Vec<EnumVariantPlan> = td
                .body
                .slots
                .iter()
                .filter_map(|slot| {
                    let name = slot.name.strip_prefix("__variant_")?;
                    Some(EnumVariantPlan {
                        name: name.to_string(),
                        payload: (!matches!(slot.ty, Type::Void)).then(|| slot.ty.clone()),
                    })
                })
                .collect();
            if variants.is_empty() {
                return None;
            }
            Some(EnumDefinitionPlan {
                name: td.name.clone(),
                type_params: td.type_params.iter().map(|p| p.name.clone()).collect(),
                variants,
                declaration_order,
            })
        }
        TopLevel::Export(export) => enum_definition(export.inner.as_ref(), declaration_order),
        _ => None,
    }
}

fn enum_variant_plan(variant: &EnumVariant) -> EnumVariantPlan {
    match variant {
        EnumVariant::Unit(name) => EnumVariantPlan {
            name: name.clone(),
            payload: None,
        },
        EnumVariant::Tuple(name, types) => EnumVariantPlan {
            name: name.clone(),
            payload: enum_payload(types),
        },
        EnumVariant::Struct(name, fields) => {
            let types: Vec<Type> = fields.iter().map(|(_, ty)| ty.clone()).collect();
            EnumVariantPlan {
                name: name.clone(),
                payload: enum_payload(&types),
            }
        }
    }
}

fn enum_payload(types: &[Type]) -> Option<Type> {
    match types {
        [] => None,
        [single] => Some(single.clone()),
        _ => Some(Type::Tuple(types.to_vec())),
    }
}

fn build_enum_callables(
    items: &[TopLevel],
    legacy: &DestinationOwnershipPlan,
    enums: &BTreeMap<String, EnumDefinitionPlan>,
) -> BTreeMap<CallableId, EnumCallablePlan> {
    let representation = crate::analysis::enum_repr::build_enum_representation_plan(items);
    let sret_safe: BTreeSet<String> =
        crate::analysis::enum_repr::sret_safe_defns(items, &representation)
            .into_iter()
            .collect();
    let shapes = callable_shapes(items, legacy);
    legacy
        .callables
        .iter()
        .filter_map(|(name, summary)| {
            let callable = callable_id(name, summary.kind);
            let result_type = shapes.get(&callable)?.result.clone()?;
            if !is_enum_type(&result_type, enums) {
                return None;
            }
            let plan = enum_callable_plan(
                &callable,
                &result_type,
                summary,
                representation.defns.get(name).copied(),
                sret_safe.contains(name),
            );
            Some((callable, plan))
        })
        .collect()
}

fn enum_callable_plan(
    callable: &CallableId,
    result_type: &Type,
    summary: &crate::analysis::destination_ownership::CallableSummary,
    class: Option<crate::analysis::enum_repr::EnumRepresentation>,
    sret_safe: bool,
) -> EnumCallablePlan {
    if summary.exported {
        return EnumCallablePlan {
            callable: callable.clone(),
            result_type: Some(result_type.clone()),
            representation: EnumResultRepresentation::Boxed,
            agreement: ConstructorAgreement::Unknown,
            hidden_destination: false,
            proof: ProofStatus::Conservative {
                reason: FallbackReason::ExternalBoundary,
            },
        };
    }
    match class.unwrap_or(crate::analysis::enum_repr::EnumRepresentation::Boxed) {
        crate::analysis::enum_repr::EnumRepresentation::ReturnedSmallCandidate if sret_safe => {
            EnumCallablePlan {
                callable: callable.clone(),
                result_type: Some(result_type.clone()),
                representation: EnumResultRepresentation::CallerDestination,
                agreement: ConstructorAgreement::AllConstructors,
                hidden_destination: true,
                proof: ProofStatus::Proven {
                    reasons: BTreeSet::from([
                        ProofReason::CallerOwnedDestination,
                        ProofReason::LayoutAgreement,
                    ]),
                },
            }
        }
        crate::analysis::enum_repr::EnumRepresentation::ReturnedSmallCandidate => {
            EnumCallablePlan {
                callable: callable.clone(),
                result_type: Some(result_type.clone()),
                representation: EnumResultRepresentation::Boxed,
                agreement: ConstructorAgreement::AllConstructors,
                hidden_destination: false,
                proof: ProofStatus::Conservative {
                    reason: FallbackReason::RecursiveOrCyclic,
                },
            }
        }
        crate::analysis::enum_repr::EnumRepresentation::InlineLocalCandidate => EnumCallablePlan {
            callable: callable.clone(),
            result_type: Some(result_type.clone()),
            representation: EnumResultRepresentation::InlineLocal,
            agreement: ConstructorAgreement::Unknown,
            hidden_destination: false,
            proof: ProofStatus::Proven {
                reasons: BTreeSet::from([ProofReason::NonEscaping]),
            },
        },
        crate::analysis::enum_repr::EnumRepresentation::Boxed => EnumCallablePlan {
            callable: callable.clone(),
            result_type: Some(result_type.clone()),
            representation: EnumResultRepresentation::Boxed,
            agreement: ConstructorAgreement::Unknown,
            hidden_destination: false,
            proof: ProofStatus::Conservative {
                reason: FallbackReason::UnknownOwnership,
            },
        },
    }
}

fn mark_enum_value_shapes(
    values: &mut BTreeMap<SemanticValueId, GeneralValueFact>,
    enums: &BTreeMap<String, EnumDefinitionPlan>,
) {
    for fact in values.values_mut() {
        if fact.ty.as_ref().is_some_and(|ty| is_enum_type(ty, enums)) {
            fact.shape.kind = ValueShapeKind::Enum;
        }
    }
}

fn is_enum_type(ty: &Type, enums: &BTreeMap<String, EnumDefinitionPlan>) -> bool {
    match ty {
        Type::Custom(name) | Type::Applied(name, _) => enums.contains_key(name),
        Type::Union(_) => true,
        Type::Generic(_, args) => args.iter().any(|ty| is_enum_type(ty, enums)),
        Type::Constrained(inner, _) => is_enum_type(inner.as_ref(), enums),
        _ => false,
    }
}

fn build_callable(
    name: &str,
    summary: &crate::analysis::destination_ownership::CallableSummary,
    shapes: &BTreeMap<CallableId, CallableTypeShapes>,
) -> (CallablePlan, Vec<GeneralValueFact>) {
    let callable_plan = build_callable_plan(name, summary, shapes);
    let mut facts = Vec::new();
    if let Some(result_value) = callable_plan.result.value.clone() {
        facts.push(general_fact(
            result_value,
            callable_plan.result.ty.clone(),
            OwnershipClass::Unknown,
            GeneralDestinationClass::Unknown,
        ));
    }
    for parameter in &callable_plan.parameters {
        facts.push(general_fact(
            parameter.value.clone(),
            parameter.ty.clone(),
            ownership_for_obligation(parameter.obligation),
            GeneralDestinationClass::Unknown,
        ));
    }
    (callable_plan, facts)
}

fn build_callable_plan(
    name: &str,
    summary: &crate::analysis::destination_ownership::CallableSummary,
    shapes: &BTreeMap<CallableId, CallableTypeShapes>,
) -> CallablePlan {
    let callable = callable_id(name, summary.kind);
    let type_shapes = shapes.get(&callable);
    let parameters = summary
        .parameters
        .iter()
        .enumerate()
        .map(|(index, obligation)| build_parameter(&callable, index, *obligation, type_shapes))
        .collect();
    let result_type = type_shapes.and_then(|shapes| shapes.result.clone());
    let result_value = result_destination(summary.result)
        .ne(&GeneralResultDestination::Void)
        .then(|| semantic_value(&callable, SemanticValueKind::Temporary, "result", 0));
    let destination = result_destination(summary.result);
    CallablePlan {
        callable,
        exported: summary.exported,
        direct_recursive: summary.direct_recursive,
        parameters,
        result: ResultPlan {
            value: result_value,
            ty: result_type,
            destination,
            requires_materialization: destination == GeneralResultDestination::Boxed,
        },
        hidden_abi: HiddenAbiPlan::default(),
        proof: ProofStatus::Conservative {
            reason: FallbackReason::UnknownOwnership,
        },
    }
}

fn build_parameter(
    callable: &CallableId,
    index: usize,
    obligation: ParamObligation,
    shapes: Option<&CallableTypeShapes>,
) -> ParameterPlan {
    let source_path = format!("param/{index}/{index}");
    let value = semantic_value(callable, SemanticValueKind::Parameter, &source_path, 0);
    let ty = shapes
        .and_then(|shapes| shapes.parameters.get(index))
        .and_then(Option::clone);
    ParameterPlan {
        value,
        ty,
        obligation,
        destination: None,
        requires_copy: true,
    }
}

fn build_call(
    site_id: &crate::analysis::destination_ownership::CallSiteId,
    call: &crate::analysis::destination_ownership::CallSiteFact,
) -> (CallPlan, Vec<GeneralValueFact>) {
    let point = ProgramPoint {
        owner: site_id.owner.clone(),
        statement_path: statement_path_from_site(&site_id.site),
        expression_path: Vec::new(),
    };
    let callee = CallableId {
        namespace: namespace_for_kind(call.kind),
        name: call.callee.clone(),
    };
    let mut facts = Vec::new();
    let arguments = call
        .argument_values
        .iter()
        .map(|value| {
            let source_path = format!("arg/{}", value.path);
            let argument_value = semantic_value(
                &CallableId {
                    namespace: CallableNamespace::Unknown,
                    name: value.owner.clone(),
                },
                SemanticValueKind::Temporary,
                &source_path,
                0,
            );
            facts.push(general_fact(
                argument_value.clone(),
                None,
                OwnershipClass::Unknown,
                GeneralDestinationClass::Unknown,
            ));
            ArgumentPlan {
                value: argument_value,
                obligation: ParamObligation::Unknown,
                requires_copy: true,
                may_overlap_callee_destination: true,
            }
        })
        .collect();
    let result = (call.result != ResultDestination::Void).then(|| {
        let value = semantic_value(
            &CallableId {
                namespace: CallableNamespace::Unknown,
                name: site_id.owner.clone(),
            },
            SemanticValueKind::Temporary,
            &format!("{}/result", site_id.site),
            0,
        );
        facts.push(general_fact(
            value.clone(),
            None,
            OwnershipClass::Unknown,
            GeneralDestinationClass::Unknown,
        ));
        ResultUsePlan {
            value,
            destination: None,
            class: general_destination(call.result),
            requires_copy: true,
        }
    });
    let proof = if call.kind == CallableKind::Unknown {
        ProofStatus::Conservative {
            reason: FallbackReason::UnknownCallSummary,
        }
    } else {
        ProofStatus::Unknown
    };
    (
        CallPlan {
            site: point.clone(),
            callee,
            arguments,
            result,
            may_overlap_inputs: call.may_alias_args,
            proof,
        },
        facts,
    )
}

fn build_loops(legacy: &DestinationOwnershipPlan) -> BTreeMap<DestinationId, LoopPlan> {
    legacy
        .callables_by_owner
        .iter()
        .filter_map(|(_name, facts)| {
            let owner = facts.owner.as_str();
            let values = loop_values(owner, facts);
            if values.is_empty() {
                return None;
            }
            let loop_id = DestinationId {
                owner: owner.to_string(),
                path: "loop/0".to_string(),
            };
            let proof = loop_plan_proof(&values);
            Some((
                loop_id.clone(),
                LoopPlan {
                    loop_id,
                    carrier_values: values,
                    iteration_local_values: Vec::new(),
                    proof,
                },
            ))
        })
        .collect()
}

fn loop_values(
    owner: &str,
    facts: &crate::analysis::destination_ownership::CallableDestinationFacts,
) -> Vec<LoopValuePlan> {
    facts
        .values
        .values()
        .filter(|fact| {
            fact.escapes
                .contains(&crate::analysis::destination_ownership::EscapeKind::LoopLifetime)
        })
        // Loop-carried object temporaries are recorded for stack eligibility,
        // but only named bindings are carrier obligations. Unnamed temporaries
        // belong to the iteration, not the backedge state.
        .filter(|fact| fact.source_name.is_some())
        .map(|fact| LoopValuePlan {
            value: semantic_value(
                &CallableId {
                    namespace: CallableNamespace::Unknown,
                    name: owner.to_string(),
                },
                SemanticValueKind::Local,
                &fact.id.path,
                0,
            ),
            carrier: DestinationId {
                owner: owner.to_string(),
                path: format!("carrier/{}", fact.id.path),
            },
            source_name: fact.source_name.clone(),
            site: fact.id.path.clone(),
            class: carrier_class(fact),
            requires_backedge_copy: carrier_requires_backedge_copy(fact),
            proof: carrier_proof(fact),
        })
        .collect()
}

/// A foreach binding survives in its named frame slot. Scalars need no
/// separate image copy; aggregates and boxed handles do.
fn carrier_class(
    fact: &crate::analysis::destination_ownership::ValueFact,
) -> GeneralDestinationClass {
    match general_legacy_class(fact.class) {
        GeneralDestinationClass::ScalarReplacedObject => GeneralDestinationClass::Boxed,
        other => other,
    }
}

fn carrier_requires_backedge_copy(
    fact: &crate::analysis::destination_ownership::ValueFact,
) -> bool {
    !matches!(
        carrier_class(fact),
        GeneralDestinationClass::ScalarValue | GeneralDestinationClass::StableCarrier
    )
}

fn carrier_proof(fact: &crate::analysis::destination_ownership::ValueFact) -> ProofStatus {
    let known_binding = fact.source_name.is_some()
        && fact.class != crate::analysis::destination_ownership::DestinationClass::Unknown;
    if known_binding {
        ProofStatus::Proven {
            reasons: BTreeSet::from([ProofReason::StableCarrierLifetime]),
        }
    } else {
        ProofStatus::Conservative {
            reason: FallbackReason::UnknownOwnership,
        }
    }
}

fn loop_plan_proof(values: &[LoopValuePlan]) -> ProofStatus {
    if values
        .iter()
        .all(|value| matches!(value.proof, ProofStatus::Proven { .. }))
    {
        ProofStatus::Proven {
            reasons: BTreeSet::from([ProofReason::StableCarrierLifetime]),
        }
    } else {
        ProofStatus::Conservative {
            reason: FallbackReason::UnknownOwnership,
        }
    }
}

fn build_boundaries(
    items: &[TopLevel],
    legacy: &DestinationOwnershipPlan,
    shapes: &BTreeMap<CallableId, CallableTypeShapes>,
) -> BTreeMap<DestinationId, BoundaryPlan> {
    // 2026-11-15 (FFI zero-copy audit): declared boundary types resolve via
    // their protocol so the String category can be classified ZeroCopy /
    // Copy. Shared AST derivation (no universe needed at this stage); computed
    // once and shared by both the export and import boundary passes.
    let type_protocols = crate::casting::graph::derive_type_protocols(items);
    let exports = export_boundaries(legacy, shapes, &type_protocols);
    let imports = foreign_boundaries(items, &type_protocols);
    exports.into_iter().chain(imports).collect()
}

/// Classify the representation conversion at an FFI boundary for one typed
/// value (2026-11-15, FFI zero-copy audit). The declared boundary type's
/// protocol variant decides the delta the casting graph emits:
///   - `C_String` variant + Result role = `str_to_c` — a pointer offset
///     (`handle + 8`), i.e. zero-copy: the String's `[len][bytes][NUL]`
///     allocation invariant means the data region IS a C string.
///   - `C_String` variant + Parameter role = `cstr_to_briev` — an `Alloc#`
///     + `Copy#`, i.e. one mandatory copy (the C string has no length
///     prefix; the Briev String must own its buffer).
/// Returns `Some(conversion)` only for the String category with a declared
/// C-string variant; `None` means "no type-specific delta — keep the caller's
/// existing classification." Only the String category is classified; the
/// rest is left to the codegen coercion fallbacks.
///
/// Provenance: 2026-11-15, FFI zero-copy audit
/// (docs/plans/2026-11-15-llvm-predictability-and-ffi-zero-copy.md).
/// Undone by: delete this fn + the two call sites in export/foreign
/// boundaries (reverts the model to the blanket classification it had before).
fn boundary_conversion(
    ty: &Option<Type>,
    role: BoundaryRole,
    type_protocols: &HashMap<String, String>,
) -> Option<BoundaryConversion> {
    let Some(ty) = ty else { return None };
    let Some(name) = ty.universe_key() else {
        return None;
    };
    let Some((category, variant)) = type_protocols
        .get(name)
        .and_then(|p| CastingGraph::parse_protocol_base(p))
    else {
        return None;
    };
    match category.as_str() {
        // String-category: classify C_String vs UTF8/base variants.
        "String" => Some(classify_string_variant(&variant, role)),
        // List-category: the `coll obj` boxed handle maps to C (ptr, len).
        // Data pointer is offset +0, length is offset +16 — zero-copy for
        // the data buffer (the boxed handle itself is passed by value as
        // an Int, so no copy of the list contents is needed).
        "List" => Some(BoundaryConversion::CopyAtBoundary),
        _ => None,
    }
}

/// Classify a String-category boundary value by its variant + role.
///   - C_String variant + Result role   = `str_to_c` (String → C): zero-copy
///   - C_String variant + Parameter role = C-string arriving (→ cstr_to_briev): copy
///   - UTF8/base variant                 = passes as the String block: no delta
fn classify_string_variant(variant: &str, role: BoundaryRole) -> BoundaryConversion {
    if variant != "C_String" {
        return BoundaryConversion::None;
    }
    match role {
        // A C-string result is a Briev String handed out as a C pointer —
        // the zero-copy `str_to_c` delta.
        BoundaryRole::Result => BoundaryConversion::ZeroCopyWithLifetimeProof,
        // A C-string parameter is a C string arriving — the mandatory
        // `cstr_to_briev` copy (the C string has no length prefix).
        BoundaryRole::Parameter => BoundaryConversion::CopyAtBoundary,
    }
}

fn export_boundaries(
    legacy: &DestinationOwnershipPlan,
    shapes: &BTreeMap<CallableId, CallableTypeShapes>,
    type_protocols: &HashMap<String, String>,
) -> BTreeMap<DestinationId, BoundaryPlan> {
    legacy
        .callables
        .values()
        .filter(|summary| summary.exported)
        .filter_map(|summary| {
            let callable = callable_id(&summary.name, summary.kind);
            let shape = shapes.get(&callable)?;
            // The frozen export ABI passes every parameter as a scalar or
            // opaque handle, including borrowed object/collection handles.
            let parameter_classes: Vec<GeneralDestinationClass> = summary
                .parameters
                .iter()
                .map(|_| GeneralDestinationClass::ScalarValue)
                .collect();
            let result_class = match general_destination(summary.result) {
                GeneralDestinationClass::Unknown => GeneralDestinationClass::Unknown,
                _ => GeneralDestinationClass::ScalarValue,
            };
            let mut values = boundary_values(
                &shape.parameters,
                &parameter_classes,
                shape.result.as_ref(),
                result_class,
            );
            // 2026-11-15 (FFI zero-copy audit): classify the String-category
            // C-string delta (C_String result = zero-copy str_to_c;
            // C_String param = the mandatory cstr_to_briev copy). Non-String
            // values keep the blanket `None` the export ABI already assigned.
            for value in &mut values {
                value.external_class = GeneralDestinationClass::ScalarValue;
                value.conversion = BoundaryConversion::None;
                if let Some(conv) = boundary_conversion(&value.ty, value.role, type_protocols) {
                    value.conversion = conv;
                }
            }
            let boundary = DestinationId {
                owner: summary.name.clone(),
                path: "boundary/export".to_string(),
            };
            Some((
                boundary.clone(),
                BoundaryPlan {
                    boundary,
                    kind: BoundaryKind::Export,
                    direction: BoundaryDirection::Export,
                    internal_class: result_class,
                    external_class: GeneralDestinationClass::ScalarValue,
                    conversion: BoundaryConversion::None,
                    ownership: OwnershipClass::Unknown,
                    proof: ProofStatus::Conservative {
                        reason: FallbackReason::ExternalBoundary,
                    },
                    values,
                },
            ))
        })
        .collect()
}

fn foreign_boundaries(
    items: &[TopLevel],
    type_protocols: &HashMap<String, String>,
) -> BTreeMap<DestinationId, BoundaryPlan> {
    items
        .iter()
        .filter_map(|item| match item {
            TopLevel::ForeignBinding(binding) => Some(binding),
            _ => None,
        })
        .map(|binding| {
            let mut values: Vec<BoundaryValuePlan> = binding
                .inputs
                .iter()
                .enumerate()
                .map(|(index, (_, ty))| {
                    let mut value = boundary_value(
                        BoundaryRole::Parameter,
                        format!("p{index}"),
                        Some(ty.clone()),
                        OwnershipClass::Unknown,
                        GeneralDestinationClass::ScalarValue,
                    );
                    // 2026-11-15 (FFI zero-copy audit): the C-string param
                    // delta is `cstr_to_briev` (mandatory copy); other types
                    // keep the blanket `WidthConvert` from `boundary_value`.
                    if let Some(conv) = boundary_conversion(
                        &Some(ty.clone()),
                        BoundaryRole::Parameter,
                        &type_protocols,
                    ) {
                        value.conversion = conv;
                    }
                    value
                })
                .collect();
            values.extend(binding.success_output.iter().map(|(name, ty)| {
                let mut value = boundary_value(
                    BoundaryRole::Result,
                    name.clone(),
                    Some(ty.clone()),
                    OwnershipClass::Owned,
                    GeneralDestinationClass::ScalarValue,
                );
                // The declared FFI result type IS the ABI contract; no
                // implicit representation change happens at this boundary.
                value.conversion = BoundaryConversion::None;
                // 2026-11-15 (FFI zero-copy audit): the C-string result delta
                // is `str_to_c` (zero-copy); other result types keep `None`.
                if let Some(conv) =
                    boundary_conversion(&Some(ty.clone()), BoundaryRole::Result, &type_protocols)
                {
                    value.conversion = conv;
                }
                value
            }));
            let internal_class = values
                .iter()
                .find(|value| value.role == BoundaryRole::Result)
                .map(|value| value.internal_class)
                .unwrap_or(GeneralDestinationClass::Unknown);
            let boundary = DestinationId {
                owner: binding.foreign_name.clone(),
                path: "boundary/foreign".to_string(),
            };
            (
                boundary.clone(),
                BoundaryPlan {
                    boundary,
                    kind: BoundaryKind::ForeignCall,
                    direction: BoundaryDirection::Import,
                    internal_class,
                    external_class: GeneralDestinationClass::ScalarValue,
                    conversion: BoundaryConversion::None,
                    ownership: OwnershipClass::Unknown,
                    proof: ProofStatus::Conservative {
                        reason: FallbackReason::ExternalBoundary,
                    },
                    values,
                },
            )
        })
        .collect()
}

fn boundary_values(
    parameters: &[Option<Type>],
    parameter_classes: &[GeneralDestinationClass],
    result: Option<&Type>,
    result_class: GeneralDestinationClass,
) -> Vec<BoundaryValuePlan> {
    let mut values = parameters
        .iter()
        .enumerate()
        .map(|(index, ty)| {
            let class = parameter_classes
                .get(index)
                .copied()
                .unwrap_or(GeneralDestinationClass::Unknown);
            boundary_value(
                BoundaryRole::Parameter,
                format!("p{index}"),
                ty.clone(),
                OwnershipClass::Unknown,
                class,
            )
        })
        .collect::<Vec<_>>();
    if let Some(ty) = result {
        values.push(boundary_value(
            BoundaryRole::Result,
            "result".to_string(),
            Some(ty.clone()),
            OwnershipClass::Owned,
            result_class,
        ));
    } else if result_class != GeneralDestinationClass::Unknown {
        values.push(boundary_value(
            BoundaryRole::Result,
            "result".to_string(),
            None,
            OwnershipClass::Owned,
            result_class,
        ));
    }
    values
}

fn boundary_value(
    role: BoundaryRole,
    name: String,
    ty: Option<Type>,
    ownership: OwnershipClass,
    internal_class: GeneralDestinationClass,
) -> BoundaryValuePlan {
    let conversion = value_boundary_conversion(internal_class);
    BoundaryValuePlan {
        role,
        name,
        ty,
        internal_class,
        external_class: GeneralDestinationClass::Boxed,
        conversion,
        ownership,
        proof: ProofStatus::Conservative {
            reason: FallbackReason::ExternalBoundary,
        },
    }
}

fn value_boundary_conversion(internal: GeneralDestinationClass) -> BoundaryConversion {
    match internal {
        GeneralDestinationClass::ScalarValue => BoundaryConversion::WidthConvert,
        GeneralDestinationClass::Unknown => BoundaryConversion::CopyAtBoundary,
        _ => BoundaryConversion::BoxAtBoundary,
    }
}

fn general_destination(result: ResultDestination) -> GeneralDestinationClass {
    match result {
        ResultDestination::Void => GeneralDestinationClass::Unknown,
        ResultDestination::SsaValue => GeneralDestinationClass::ScalarValue,
        ResultDestination::CallerDestination => GeneralDestinationClass::CallerDestination,
        ResultDestination::Boxed | ResultDestination::Unknown => GeneralDestinationClass::Boxed,
    }
}

fn result_destination(result: ResultDestination) -> GeneralResultDestination {
    match result {
        ResultDestination::Void => GeneralResultDestination::Void,
        ResultDestination::SsaValue => GeneralResultDestination::SsaValue,
        ResultDestination::CallerDestination => GeneralResultDestination::CallerDestination,
        ResultDestination::Boxed | ResultDestination::Unknown => GeneralResultDestination::Boxed,
    }
}

fn ownership_for_obligation(obligation: ParamObligation) -> OwnershipClass {
    match obligation {
        ParamObligation::Value => OwnershipClass::Owned,
        ParamObligation::Borrow => OwnershipClass::Borrowed,
        _ => OwnershipClass::Unknown,
    }
}

fn general_fact(
    id: SemanticValueId,
    ty: Option<Type>,
    ownership: OwnershipClass,
    destination: GeneralDestinationClass,
) -> GeneralValueFact {
    let shape = shape_for_type(ty.as_ref());
    GeneralValueFact {
        id,
        ty,
        shape,
        ownership,
        destination,
        may_overlap: true,
        proof: ProofStatus::Conservative {
            reason: FallbackReason::UnknownOwnership,
        },
    }
}

#[derive(Debug, Clone, Default)]
struct CallableTypeShapes {
    parameters: Vec<Option<Type>>,
    result: Option<Type>,
}

fn callable_shapes(
    items: &[TopLevel],
    legacy: &DestinationOwnershipPlan,
) -> BTreeMap<CallableId, CallableTypeShapes> {
    let mut out = BTreeMap::new();
    for (name, summary) in &legacy.callables {
        let callable = callable_id(name, summary.kind);
        out.insert(callable, CallableTypeShapes::default());
    }
    for item in items {
        if let Some((callable, shapes)) = callable_type_shapes(item) {
            out.insert(callable, shapes);
        }
    }
    out
}

fn callable_type_shapes(item: &TopLevel) -> Option<(CallableId, CallableTypeShapes)> {
    match item {
        TopLevel::Definition(d) => Some((
            CallableId {
                namespace: CallableNamespace::Definition,
                name: d.name.clone(),
            },
            callable_type_shapes_from_parts(&d.parameters, d.output_type.as_ref()),
        )),
        TopLevel::TypeDefOperator(d) => Some((
            CallableId {
                namespace: CallableNamespace::Member,
                name: d.name.clone(),
            },
            callable_type_shapes_from_parts(&d.parameters, d.output_type.as_ref()),
        )),
        TopLevel::Transaction(t) => Some((
            CallableId {
                namespace: CallableNamespace::Transaction,
                name: t.name.clone(),
            },
            callable_type_shapes_from_parts(&t.parameters, t.output_type.as_ref()),
        )),
        TopLevel::CompileTimeDefn(d) => Some((
            CallableId {
                namespace: CallableNamespace::CompileTimeDefinition,
                name: d.name.clone(),
            },
            callable_type_shapes_from_parts(&d.parameters, d.output_type.as_ref()),
        )),
        TopLevel::CompileTimeTxn(t) => Some((
            CallableId {
                namespace: CallableNamespace::CompileTimeTransaction,
                name: t.name.clone(),
            },
            callable_type_shapes_from_parts(&t.parameters, t.output_type.as_ref()),
        )),
        TopLevel::Export(export) => callable_type_shapes(export.inner.as_ref()),
        _ => None,
    }
}

fn callable_type_shapes_from_parts(
    parameters: &[(String, Type)],
    output: Option<&crate::ast::OutputType>,
) -> CallableTypeShapes {
    CallableTypeShapes {
        parameters: parameters.iter().map(|(_, ty)| Some(ty.clone())).collect(),
        result: output.and_then(|output| match output {
            crate::ast::OutputType::Single(ty) => Some(ty.clone()),
            other => other.all_types().first().cloned(),
        }),
    }
}

fn callable_id(name: &str, kind: CallableKind) -> CallableId {
    CallableId {
        namespace: namespace_for_kind(kind),
        name: name.to_string(),
    }
}

fn namespace_for_kind(kind: CallableKind) -> CallableNamespace {
    match kind {
        CallableKind::InternalDefn => CallableNamespace::Definition,
        CallableKind::InternalTransaction => CallableNamespace::Transaction,
        CallableKind::Member => CallableNamespace::Member,
        CallableKind::Foreign => CallableNamespace::Foreign,
        CallableKind::Unknown => CallableNamespace::Unknown,
    }
}

fn semantic_value(
    callable: &CallableId,
    kind: SemanticValueKind,
    path: &str,
    incarnation: u32,
) -> SemanticValueId {
    SemanticValueId {
        callable: callable.clone(),
        kind,
        path: path.to_string(),
        incarnation,
    }
}

fn statement_path_from_site(site: &str) -> Vec<usize> {
    // R1 site paths use `/stmt/...`. Parse only the canonical numeric suffixes;
    // malformed paths simply produce an empty statement path.
    let marker = "/stmt/";
    let Some(path) = site.split_once(marker).map(|(_, tail)| tail) else {
        return Vec::new();
    };
    path.split('/')
        .filter_map(|part| part.parse::<usize>().ok())
        .collect()
}

fn shape_for_type(ty: Option<&Type>) -> ValueShape {
    let Some(ty) = ty else {
        return ValueShape {
            kind: ValueShapeKind::Unknown,
            ty: Type::Void,
            payload_words: None,
            inline_words: None,
            boxed_fallback: true,
            recursive: false,
            external_abi: false,
        };
    };
    let mut shape = ValueShape {
        kind: ValueShapeKind::Unknown,
        ty: ty.clone(),
        payload_words: None,
        inline_words: None,
        boxed_fallback: true,
        recursive: false,
        external_abi: false,
    };
    match ty {
        Type::Bits(_) | Type::Void | Type::IndexIn(_, _) => {
            shape.kind = ValueShapeKind::Scalar;
        }
        Type::Tuple(fields) => {
            shape.kind = ValueShapeKind::Tuple;
            shape.payload_words = Some(fields.len() as u64);
        }
        Type::Union(_) => shape.kind = ValueShapeKind::Enum,
        Type::Task(_) => shape.kind = ValueShapeKind::Task,
        Type::Ptr(_) | Type::PtrConst(_) | Type::LayoutPtr(_) => {
            shape.kind = ValueShapeKind::Reference;
        }
        Type::Function(_, _) => shape.kind = ValueShapeKind::Closure,
        Type::Vector(_, _) => shape.kind = ValueShapeKind::Collection,
        Type::Dyn(_) => shape.external_abi = true,
        // Named/composite shapes require declaration/layout facts. D1 does not
        // guess from source type names.
        Type::Custom(_)
        | Type::Generic(..)
        | Type::Applied(..)
        | Type::TypeVar(_)
        | Type::Constrained(..) => {
            shape.kind = ValueShapeKind::Opaque;
        }
        Type::Width(_) | Type::Number(_) => {
            shape.kind = ValueShapeKind::Scalar;
        }
    }
    shape
}

#[cfg(test)]
mod tests {
    use super::*;

    fn analyze_items(
        src: &str,
    ) -> (
        DestinationOwnershipPlan,
        GeneralizedDestinationOwnershipPlan,
    ) {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        let items = parser.parse_program().expect("parse");
        let legacy = crate::analysis::destination_ownership::analyze(&items);
        let generalized = build(&items, &legacy);
        (legacy, generalized)
    }

    #[test]
    fn generalized_schema_covers_callable_parameters_and_results() {
        let (legacy, plan) = analyze_items("defn identity(value: Int) -> Int { term value; };\n");
        let callable = plan.callables.values().next().expect("callable plan");
        assert_eq!(callable.parameters.len(), 1);
        assert_eq!(
            callable.result.destination,
            GeneralResultDestination::SsaValue
        );
        let parameter = &callable.parameters[0];
        assert_eq!(parameter.obligation, ParamObligation::Value);
        assert!(parameter.ty.is_some());
        assert!(plan.values.contains_key(&parameter.value));
        assert!(
            plan.values
                .contains_key(callable.result.value.as_ref().expect("result value"))
        );
    }

    #[test]
    fn unknown_calls_are_conservative() {
        let (_, plan) = analyze_items(
            r#"
defn call_unknown() -> Int {
    let value: Int = unknown_fn(1);
    term value;
};
"#,
        );
        assert_eq!(plan.conservative_count() > 0, true);
        let call = plan.call_sites.values().next().expect("call site");
        assert!(matches!(call.proof, ProofStatus::Conservative { .. }));
        assert!(call.result.is_some());
        let result = call.result.as_ref().expect("result use");
        assert!(plan.values.contains_key(&result.value));
        assert!(plan.values.contains_key(&call.arguments[0].value));
    }

    #[test]
    fn loop_carried_assignments_create_loop_plans() {
        let (legacy, plan) = analyze_items(
            r#"
defn total(n: Int) -> Int {
    let sum: Int = 0;
    foreach i in 0..n {
        sum = sum + i;
    };
    term sum;
};
"#,
        );
        assert!(
            legacy
                .callables_by_owner
                .values()
                .flat_map(|facts| facts.values.values())
                .any(|fact| fact
                    .sinks
                    .contains_key(&crate::analysis::destination_ownership::SinkKind::LoopCarrier))
        );
        assert!(!plan.loops.is_empty());
        let loop_plan = plan.loops.values().next().expect("loop plan");
        assert!(!loop_plan.carrier_values.is_empty());
        assert_eq!(loop_plan.carrier_values.len(), 1);
        let scalar = &loop_plan.carrier_values[0];
        assert_eq!(scalar.source_name.as_deref(), Some("sum"));
        assert_eq!(scalar.class, GeneralDestinationClass::ScalarValue);
        assert!(!scalar.requires_backedge_copy);
        assert!(matches!(scalar.proof, ProofStatus::Proven { .. }));
        assert!(matches!(loop_plan.proof, ProofStatus::Proven { .. }));
    }

    #[test]
    fn aggregate_loop_carriers_keep_explicit_backedge_copy() {
        let (_, plan) = analyze_items(
            r#"
obj P { x: Int; y: Int; };
defn run(n: Int) -> P {
    let acc: P = P { x: 0; y: 0 };
    foreach i in 0..n {
        acc = P { x: i; y: acc.x };
    };
    term acc.x;
};
"#,
        );
        let loop_plan = plan.loops.values().next().expect("aggregate carrier");
        assert!(
            loop_plan
                .carrier_values
                .iter()
                .all(|carrier| carrier.class == GeneralDestinationClass::Boxed
                    && carrier.requires_backedge_copy
                    && matches!(carrier.proof, ProofStatus::Proven { .. }))
        );
        let obligations = plan.foreach_carrier_obligations("defn:run");
        assert!(obligations.values().all(|obligation| {
            obligation.class == GeneralDestinationClass::Boxed
                && obligation.requires_backedge_copy
                && matches!(obligation.proof, ProofStatus::Proven { .. })
        }));
    }

    #[test]
    fn foreach_arrow_assignments_are_carriers() {
        let (legacy, plan) = analyze_items(
            r#"
defn drain(n: Int, q: List<Int>) -> Int {
    let sum: Int = 0;
    foreach i in 0..n {
        sum <- i;
    };
    term sum;
};
"#,
        );
        let obligations = plan.foreach_carrier_obligations("defn:drain");
        let obligation = obligations.get("sum").expect("scalar obligation");
        assert_eq!(obligation.class, GeneralDestinationClass::ScalarValue);
        assert!(!obligation.requires_backedge_copy);
        assert!(matches!(obligation.proof, ProofStatus::Proven { .. }));
    }

    #[test]
    fn exported_callables_create_boundary_plans() {
        let (_, plan) = analyze_items("export defn add(a: Int, b: Int) -> Int { term a + b; };\n");
        let boundary = plan.boundaries.values().next().expect("boundary plan");
        assert_eq!(boundary.kind, BoundaryKind::Export);
        assert_eq!(boundary.direction, BoundaryDirection::Export);
        assert_eq!(boundary.conversion, BoundaryConversion::None);
        assert_eq!(boundary.ownership, OwnershipClass::Unknown);
        assert_eq!(boundary.values.len(), 3);
        assert!(boundary.values.iter().all(|value| {
            value.internal_class == GeneralDestinationClass::ScalarValue
                && value.external_class == GeneralDestinationClass::ScalarValue
                && value.conversion == BoundaryConversion::None
        }));
        assert_eq!(
            boundary
                .values
                .iter()
                .filter(|value| value.role == BoundaryRole::Result)
                .count(),
            1
        );
    }

    #[test]
    fn every_foreign_binding_has_a_lookupable_boundary() {
        let (_, plan) = analyze_items(
            r#"
frgn one(x: Int) -> Int from "libc";
frgn two(s: String) from "libc";
"#,
        );
        let foreign: Vec<_> = plan
            .boundaries
            .values()
            .filter(|boundary| boundary.kind == BoundaryKind::ForeignCall)
            .collect();
        assert_eq!(foreign.len(), 2);
        for boundary in &foreign {
            assert!(
                plan.foreign_boundary(&boundary.boundary.owner).is_some(),
                "missing foreign boundary lookup for {}",
                boundary.boundary.owner
            );
        }
    }

    #[test]
    fn foreign_binding_creates_import_boundary_values() {
        let (_, plan) = analyze_items(r#"frgn strlen(s: String) -> Int from "libc";"#);
        let boundary = plan
            .boundaries
            .values()
            .find(|boundary| boundary.kind == BoundaryKind::ForeignCall)
            .expect("foreign boundary");
        assert_eq!(boundary.direction, BoundaryDirection::Import);
        assert_eq!(boundary.values.len(), 2);
        assert_eq!(boundary.values[0].role, BoundaryRole::Parameter);
        assert_eq!(boundary.values[1].role, BoundaryRole::Result);
        assert_eq!(boundary.values[1].ownership, OwnershipClass::Owned);
        assert_eq!(
            boundary.values[1].internal_class,
            GeneralDestinationClass::ScalarValue
        );
        assert_eq!(boundary.values[1].conversion, BoundaryConversion::None);
    }

    /// 2026-11-15 (FFI zero-copy audit): a `CStr`-typed FFI boundary classifies
    /// the String-category C-string delta — `CStr` result = zero-copy
    /// `str_to_c` (`ZeroCopyWithLifetimeProof`), `CStr` param = mandatory
    /// `cstr_to_briev` copy (`CopyAtBoundary`). Non-String types stay `None`.
    #[test]
    fn cstr_boundary_classifies_zero_copy_and_copy() {
        let (_, plan) = analyze_items(
            r#"type CStr: String<C_String> { };
frgn to_c(s: CStr) -> CStr from "libc";"#,
        );
        let boundary = plan
            .boundaries
            .values()
            .find(|b| b.kind == BoundaryKind::ForeignCall)
            .expect("foreign boundary");
        let param = &boundary.values[0];
        let result = &boundary.values[1];
        assert_eq!(param.role, BoundaryRole::Parameter);
        assert_eq!(result.role, BoundaryRole::Result);
        // C-string arriving: mandatory `cstr_to_briev` copy.
        assert_eq!(
            param.conversion,
            BoundaryConversion::CopyAtBoundary,
            "CStr param must classify CopyAtBoundary"
        );
        // C-string handed out: zero-copy `str_to_c` pointer offset.
        assert_eq!(
            result.conversion,
            BoundaryConversion::ZeroCopyWithLifetimeProof,
            "CStr result must classify ZeroCopyWithLifetimeProof"
        );
    }

    /// 2026-11-15 (FFI zero-copy audit): a bare `String` (UTF8 base, not a
    /// C-string variant) crossing an FFI boundary has no representation delta —
    /// the classification stays `None`, matching the blanket ABI contract.
    #[test]
    fn bare_string_boundary_has_no_conversion_delta() {
        let (_, plan) = analyze_items(r#"frgn strlen(s: String) -> Int from "libc";"#);
        let boundary = plan
            .boundaries
            .values()
            .find(|b| b.kind == BoundaryKind::ForeignCall)
            .expect("foreign boundary");
        let param = &boundary.values[0];
        let result = &boundary.values[1];
        // Bare `String` is the UTF8 base — no C-string delta.
        assert_eq!(param.conversion, BoundaryConversion::WidthConvert);
        assert_eq!(result.conversion, BoundaryConversion::None);
    }

    #[test]
    fn production_plan_equals_direct_rebuild() {
        let src = r#"
defn helper(v: Int) -> Int { term v; };
defn caller(v: Int) -> Int { term helper(v); };
"#;
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        let items = parser.parse_program().expect("parse");
        let legacy = crate::analysis::destination_ownership::analyze(&items);
        let direct = build(&items, &legacy);
        assert_eq!(legacy.generalized, direct);
        assert!(!legacy.generalized.call_sites.is_empty());
    }

    #[test]
    fn enum_constructor_return_selects_caller_destination() {
        let (_, plan) = analyze_items(
            r#"
enum R { Ok(Int), Err(String) };
defn make(x: Int) -> R { term Ok(x); };
"#,
        );
        let shape = plan.enums.get("R").expect("enum definition");
        assert_eq!(shape.variants.len(), 2);
        assert_eq!(shape.variants[0].name, "Ok");
        let callable = plan
            .enum_callables
            .values()
            .find(|callable| callable.callable.name == "make")
            .expect("enum callable");
        assert_eq!(
            callable.representation,
            EnumResultRepresentation::CallerDestination
        );
        assert_eq!(callable.agreement, ConstructorAgreement::AllConstructors);
        assert!(callable.hidden_destination);
        let result_value = plan
            .callables
            .values()
            .find(|plan| plan.callable.name == "make")
            .and_then(|plan| plan.result.value.clone())
            .expect("result value");
        assert_eq!(plan.values[&result_value].shape.kind, ValueShapeKind::Enum);
    }

    #[test]
    fn non_constructor_enum_return_stays_boxed() {
        let (_, plan) = analyze_items(
            r#"
enum R { Ok(Int), Err(Int) };
defn unsupported(x: Int) -> R { term x; };
"#,
        );
        let callable = plan
            .enum_callables
            .values()
            .find(|callable| callable.callable.name == "unsupported")
            .expect("enum callable");
        assert_eq!(callable.representation, EnumResultRepresentation::Boxed);
        assert_eq!(callable.agreement, ConstructorAgreement::Unknown);
        assert!(!callable.hidden_destination);
    }

    #[test]
    fn exported_enum_return_keeps_public_boxed_abi() {
        let (_, plan) = analyze_items(
            r#"
enum R { Ok(Int), Err(Int) };
export defn make(x: Int) -> R { term Ok(x); };
"#,
        );
        let callable = plan
            .enum_callables
            .values()
            .find(|callable| callable.callable.name == "make")
            .expect("enum callable");
        assert_eq!(callable.representation, EnumResultRepresentation::Boxed);
        assert!(!callable.hidden_destination);
    }

    #[test]
    fn enum_hidden_destinations_match_sret_safety() {
        let src = r#"
enum R { A(Int), B(Int) };
defn direct(x: Int) -> R { term A(x); };
defn passthrough(x: Int) -> R { let r: R = direct(x); term r; };
defn other(x: Int) -> R { term B(x); };
"#;
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        let items = parser.parse_program().expect("parse");
        let legacy = crate::analysis::destination_ownership::analyze(&items);
        let representation = crate::analysis::enum_repr::build_enum_representation_plan(&items);
        let expected: BTreeSet<String> =
            crate::analysis::enum_repr::sret_safe_defns(&items, &representation)
                .into_iter()
                .collect();
        assert_eq!(legacy.generalized.enum_hidden_result_callables(), expected);
    }

    #[test]
    fn object_definition_and_escape_are_recorded() {
        let (_, plan) = analyze_items(
            r#"
obj P { x: Int; y: Int; };
defn make(x: Int) -> P { term P { x: x; y: 0 }; };
"#,
        );
        let object = plan.objects.get("P").expect("object definition");
        assert_eq!(object.fields.len(), 2);
        let value = plan
            .object_values
            .values()
            .find(|value| value.object == "P")
            .expect("object value");
        assert!(value.requires_materialization);
        assert!(value.escapes.contains(&EscapeKind::Returned));
        assert_eq!(value.class, GeneralDestinationClass::Boxed);
    }

    #[test]
    fn local_object_has_non_escaping_proof() {
        let (_, plan) = analyze_items(
            r#"
obj P { x: Int; y: Int; };
defn read(x: Int) -> Int {
    let p: P = P { x: x; y: 0 };
    term p.x;
};
"#,
        );
        let value = plan
            .object_values
            .values()
            .find(|value| value.object == "P")
            .expect("object value");
        assert!(!value.requires_materialization);
        assert_eq!(value.class, GeneralDestinationClass::ScalarReplacedObject);
        assert_eq!(
            value.proof,
            ProofStatus::Proven {
                reasons: BTreeSet::from([ProofReason::NonEscaping]),
            }
        );
    }

    #[test]
    fn borrowed_object_argument_is_conservatively_escaping() {
        let (_, plan) = analyze_items(
            r#"
obj P { x: Int; y: Int; };
defn consume(p: P) -> Int { term p.x; };
defn caller(x: Int) -> Int {
    let p: P = P { x: x; y: 0 };
    term consume(p);
};
"#,
        );
        let escaped = plan
            .object_values
            .values()
            .find(|value| value.object == "P" && value.requires_materialization)
            .expect("escaping object value");
        assert!(escaped.escapes.contains(&EscapeKind::UnknownCallLifetime));
    }

    /// 2026-12-01 (#190): a struct returned through a `match` result
    /// escapes, so its image must be heap-placed. The escape analysis used to
    /// treat the match result as a value that did not alias its arms, so the
    /// arm literals stayed escape-free and the stack-placement proof placed
    /// them in the frame — the returned handle then dangled (silent at -O2).
    #[test]
    fn match_returned_object_is_not_stack_eligible() {
        let (_, plan) = analyze_items(
            r#"
obj P { x: Int; y: Int; };
defn pick(c: Int) -> P {
    let a: P = P { x: 0; y: 0 };
    let b: P = P { x: 1; y: 1 };
    term match c { 0 => a, _ => b };
};
"#,
        );
        let values: Vec<_> = plan
            .object_values
            .values()
            .filter(|value| value.object == "P")
            .collect();
        assert!(
            values.iter().any(|value| value.requires_materialization),
            "a match-returned object must require materialization"
        );
        assert!(
            values
                .iter()
                .any(|value| value.escapes.contains(&EscapeKind::Returned)),
            "the match arm values must carry the returned escape"
        );
        assert!(
            !plan
                .stack_object_types_by_owner()
                .get("defn:pick")
                .is_some_and(|types| types.contains("P")),
            "a match-returned object must not be stack-eligible"
        );
    }

    /// 2026-12-01 (#190 follow-up, F2): a struct returned through a `match`
    /// whose arm value is the BINDING (`q => q`) or a PROJECTION of an INLINE
    /// aggregate field (`q => q.first`, a plain-struct field) escapes the
    /// scrutinee image, so it must be heap-placed. The arm-scope resolution
    /// used to drop the binding, and the projection join did not exist, so the
    /// returned handle pointed into a dead frame (silent at -O3).
    #[test]
    fn match_binding_and_projection_arms_are_not_stack_eligible() {
        let (_, plan) = analyze_items(
            r#"
struct Inner { a: Int; b: Int; };
struct Outer { first: Inner; second: Inner; };
defn pick_bind(c: Int) -> Inner {
    let a: Inner = Inner { a: 0; b: 0 };
    term match a { q => q };
};
defn pick_proj(c: Int) -> Inner {
    let p: Outer = Outer { first: Inner { a: 1; b: 1 }, second: Inner { a: 2; b: 2 } };
    term match p { q => q.first };
};
"#,
        );
        for (owner, object) in [("defn:pick_bind", "Inner"), ("defn:pick_proj", "Outer")] {
            let values: Vec<_> = plan
                .object_values
                .values()
                .filter(|value| value.object == object)
                .collect();
            assert!(
                values
                    .iter()
                    .any(|value| value.escapes.contains(&EscapeKind::Returned)),
                "{owner}: the scrutinee image must carry the returned escape"
            );
            assert!(
                !plan
                    .stack_object_types_by_owner()
                    .get(owner)
                    .is_some_and(|types| types.contains(object)),
                "{owner}: the scrutinee image must not be stack-eligible"
            );
        }
    }

    #[test]
    fn tuple_element_aliases_tuple_lifetime() {
        let (_, plan) = analyze_items(
            r#"
obj P { x: Int; };
defn make(x: Int) -> (P, Int) {
    term (P { x: x }, x);
};
"#,
        );
        let child = plan
            .object_values
            .values()
            .find(|value| value.object == "P")
            .expect("tuple child object");
        assert!(child.requires_materialization);
        assert!(child.escapes.contains(&EscapeKind::TupleLifetime));
        assert!(
            !plan
                .stack_object_types_by_owner()
                .get("defn:make")
                .is_some_and(|types| types.contains("P"))
        );
    }

    #[test]
    fn collection_element_aliases_collection_lifetime() {
        let (_, plan) = analyze_items(
            r#"
obj P { x: Int; };
defn make(x: Int) -> List<P> {
    term [P { x: x }];
};
"#,
        );
        let child = plan
            .object_values
            .values()
            .find(|value| value.object == "P")
            .expect("collection child object");
        assert!(child.requires_materialization);
        assert!(child.escapes.contains(&EscapeKind::CollectionLifetime));
        assert!(
            !plan
                .stack_object_types_by_owner()
                .get("defn:make")
                .is_some_and(|types| types.contains("P"))
        );
    }

    #[test]
    fn object_address_escape_blocks_frame_image() {
        let (_, plan) = analyze_items(
            r#"
obj P { x: Int; };
defn address(x: Int) -> Int {
    let p: P = P { x: x };
    let raw: Int = &p;
    term raw;
};
"#,
        );
        let escaped = plan
            .object_values
            .values()
            .find(|value| {
                value.object == "P" && value.escapes.contains(&EscapeKind::AddressLifetime)
            })
            .expect("addressed object");
        assert!(escaped.requires_materialization);
        assert!(
            !plan
                .stack_object_types_by_owner()
                .get("defn:address")
                .is_some_and(|types| types.contains("P"))
        );
    }

    #[test]
    fn loop_assigned_parent_field_child_stays_heap_backed() {
        let (_, plan) = analyze_items(
            r#"
obj Child { x: Int; };
obj Parent { child: Child; };
defn make(n: Int) -> Parent {
    let p: Parent = Parent { child: Child { x: 0 } };
    foreach i in 0..n {
        p = Parent { child: Child { x: i } };
    };
    term p;
};
"#,
        );
        let child = plan
            .object_values
            .values()
            .find(|value| {
                value.object == "Child" && value.escapes.contains(&EscapeKind::ObjectLifetime)
            })
            .expect("loop-assigned field child");
        assert!(child.requires_materialization);
        assert!(
            !plan
                .stack_object_types_by_owner()
                .get("defn:make")
                .is_some_and(|types| types.contains("Child"))
        );
    }

    #[test]
    fn object_literal_field_aliases_parent_lifetime() {
        let (_, plan) = analyze_items(
            r#"
obj Child { x: Int; };
obj Parent { child: Child; };
defn make(x: Int) -> Parent {
    term Parent { child: Child { x: x } };
};
"#,
        );
        let child = plan
            .object_values
            .values()
            .find(|value| value.object == "Child")
            .expect("child object");
        assert!(child.requires_materialization);
        assert!(child.escapes.contains(&EscapeKind::ObjectLifetime));
        assert!(
            !plan
                .stack_object_types_by_owner()
                .get("defn:make")
                .is_some_and(|types| types.contains("Child"))
        );
    }

    #[test]
    fn nested_field_store_aliases_receiver_lifetime() {
        // 2026-11-07: assigning a constructed object into a field of a
        // parameter reached through MORE THAN ONE projection (`w.mid.inner`)
        // must record the same ObjectLifetime escape as the depth-1 form.
        // Before the fix only `x.field = …` (base = bare identifier) was
        // recognized, so the nested literal stayed a frame image and its
        // handle dangled after the defn returned.
        let (_, plan) = analyze_items(
            r#"
obj Inner { fd: Int; };
obj Mid { a: Int; inner: Inner; b: Int; };
obj Wrap { marker: Int; mid: Mid; };
defn assign(w: Wrap) -> Void {
    w.mid.inner = Inner { fd: 3 };
};
"#,
        );
        let inner = plan
            .object_values
            .values()
            .find(|value| value.object == "Inner")
            .expect("nested-store object");
        assert!(
            inner.requires_materialization,
            "a nested field store must own the constructed object"
        );
        assert!(inner.escapes.contains(&EscapeKind::ObjectLifetime));
        assert!(
            !plan
                .stack_object_types_by_owner()
                .get("defn:assign")
                .is_some_and(|types| types.contains("Inner"))
        );
    }

    #[test]
    fn stack_object_types_require_all_aliases_non_escaping() {
        let (_, local) = analyze_items(
            r#"
obj P { x: Int; y: Int; };
defn read(x: Int) -> Int {
    let p: P = P { x: x; y: 0 };
    term p.x;
};
"#,
        );
        assert!(
            local
                .stack_object_types_by_owner()
                .get("defn:read")
                .is_some_and(|types| types.contains("P"))
        );

        let (_, escaping) = analyze_items(
            r#"
obj P { x: Int; y: Int; };
defn consume(p: P) -> Int { term p.x; };
defn caller(x: Int) -> Int {
    let p: P = P { x: x; y: 0 };
    term consume(p);
};
"#,
        );
        assert!(
            !escaping
                .stack_object_types_by_owner()
                .get("defn:caller")
                .is_some_and(|types| types.contains("P"))
        );
    }

    #[test]
    fn container_state_and_tuple_destinations_are_recorded() {
        let (_, plan) = analyze_items(
            r#"
obj P { x: Int; y: Int; };
defn run(v: Int) -> Int {
    let p: P = P { x: 0; y: 0 };
    let pair: (Int, Int) = (v, 2);
    global_total = v;
    p.x = v;
    slot[0] <- v;
    term v;
};
"#,
        );
        assert!(
            plan.sinks
                .values()
                .any(|sink| sink.kind == DestinationSinkKind::State && sink.requires_copy)
        );
        assert!(
            plan.sinks
                .values()
                .any(|sink| sink.kind == DestinationSinkKind::ObjectField)
        );
        assert!(
            plan.sinks
                .values()
                .any(|sink| sink.kind == DestinationSinkKind::Collection)
        );
        let tuple = plan.tuples.values().next().expect("tuple construction");
        assert_eq!(tuple.element_count, 2);
        assert_eq!(tuple.class, GeneralDestinationClass::PackedMemory);
        assert!(!tuple.requires_materialization);
    }

    #[test]
    fn loop_constructed_objects_are_not_stack_eligible() {
        let (_, plan) = analyze_items(
            r#"
obj P { x: Int; y: Int; };
defn run(n: Int) -> Int {
    let sum: Int = 0;
    foreach i in 0..n {
        let p: P = P { x: i; y: 0 };
        sum = p.x;
    };
    term sum;
};
"#,
        );
        assert!(
            !plan
                .stack_object_types_by_owner()
                .get("defn:run")
                .is_some_and(|types| types.contains("P"))
        );
        assert!(
            plan.object_values
                .values()
                .any(|value| value.escapes.contains(&EscapeKind::LoopLifetime))
        );
    }

    #[test]
    fn recursive_carriers_unify_tail_carrier_facts() {
        let src = r#"
enum R { Ok(Int), Err(Int) };
enum S { A };
defn step(s: S) -> R { term Ok(1); };
defn loop(n: Int, state: S, sum: Int) -> Int {
    when n <= 0 { term sum; };
    let r: R = step(state);
    term match r {
        Ok(next) => loop(n - 1, next, sum + 1),
        Err(_) => loop(n - 1, state, sum),
    };
};
"#;
        let (_, plan) = analyze_items(src);
        let callable = plan
            .recursive_carriers
            .keys()
            .find(|callable| callable.name == "loop")
            .expect("recursive carrier");
        let recursive = &plan.recursive_carriers[callable];
        assert_eq!(recursive.carriers.len(), 1);
        assert_eq!(recursive.carriers[0].param_index, 1);
        assert_eq!(recursive.carriers[0].param_name, "state");
        assert_eq!(
            recursive.carriers[0].arg_classes,
            vec![
                RecursiveCarrierArgClass::InlineNested,
                RecursiveCarrierArgClass::ExistingCarrier,
            ]
        );
        assert_eq!(
            recursive.carriers[0].class,
            GeneralDestinationClass::StableCarrier
        );
        let callable_plan = &plan.callables[callable];
        assert_eq!(callable_plan.hidden_abi.tail_carriers, 1);
    }

    #[test]
    fn generalized_plan_is_deterministic() {
        let src = r#"
defn helper(v: Int) -> Int { term v; };
defn caller(v: Int) -> Int { term helper(v); };
"#;
        let (_, first) = analyze_items(src);
        let (_, second) = analyze_items(src);
        assert_eq!(first, second);
        assert_eq!(first.debug_snapshot(), second.debug_snapshot());
    }
}
