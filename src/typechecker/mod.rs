// ── Type Checker ───────────────────────────────────────────────────────
// 2026-07-12: Phase 2.4 — Expression/statement type inference.
// The main type-checking pass: infers types for all expressions and
// validates that operations are well-typed.
//
// Key responsibilities:
// - Expr::Call with # suffix → look up get_intrinsic_signature()
// - BinaryOp/UnaryOp → resolve op via declared ops → protocol bindings
//   (2026-08-03: protocol-category resolution, never type-name matching)
// - Literals → validate formatting compatibility
// - Variables → look up in scope

mod call_literals;
mod elaboration_scope;
mod index_assignment;
mod output_inference;
mod range_patterns;
mod validate;
pub use validate::*;

use crate::analysis::provenance::Provenance;
use crate::ast::*;
use crate::errors::{SyntaxError, TypeError};
use crate::intrinsic_signatures::{ReturnKind, Signature, get_intrinsic_signature};
use crate::type_universe::{
    TypeUniverse, get_operator_intrinsic, protocol_binding, rune_to_op_name,
};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

/// Type-check context: variable bindings and type universe.
thread_local! {
    /// Proven-dead guards collected during inference, keyed by
    /// (function, preorder ordinal, required condition). A post-pass lowers
    /// them out of the AST so the backend emits no runtime branch.
    static PROVEN_GUARDS: std::cell::RefCell<
        std::collections::HashSet<(String, usize, String)>,
    > = std::cell::RefCell::new(std::collections::HashSet::new());
}

pub struct TypecheckContext<'a> {
    checked_calls: Option<&'a std::cell::RefCell<crate::hir::ids::CheckedCalls>>,
    pub bindings: HashMap<String, Type>,
    guard_bindings: crate::ast_helpers::GuardBindings<OuterLocal>,
    /// 2026-07-18: Names of state-level bindings (top-level let, state fields,
    /// txn parameters). Used by is_mutable_location to distinguish mutable
    /// state fields from immutable let-bindings for PtrConst inference.
    pub state_keys: std::collections::HashSet<String>,
    /// 2026-08-09 (init kind, Phase 2): runtime-seeded invariant names. Reads
    /// resolve via `bindings` (registered in make_typecheck_context); any
    /// write to one — `=` assign, `<-`/`~<-` arrow, `let` shadow, `~op`
    /// consume — is a compile error (the value is set once before
    /// `beginprogram`, immutable for the run). Distinct from `state_keys`
    /// (mutable state) and `consumed_locals` (revivable locals).
    pub init_names: std::collections::HashSet<String>,
    /// 2026-08-06 (diagnostics): every function/transaction name defined in the
    /// program (defns, txns, imported bodies). Used to validate a declared
    /// `op` binding's implementation target actually exists.
    pub defined_fns: std::collections::HashSet<String>,
    program_fns: Option<&'a std::collections::HashSet<String>>,
    /// 2026-10-26: enclosing defn/txn name for dev guard audits.
    pub current_fn_name: Option<String>,
    /// 2026-10-26: preorder ordinal of guarded statements in this function.
    pub guard_ordinal: usize,
    /// 2026-10-26: parameters of the current body and locals that shadow a
    /// global constant. Constant unfolding must skip these.
    pub param_names: std::collections::HashSet<String>,
    pub local_shadows: std::collections::HashSet<String>,
    /// 2026-08-01 (Phase 3): locals consumed by a `~op` (`a ~= b`, `dest ~<-
    /// src`, `~<- src;`). Reading a consumed local afterward is a use-after-move
    /// compile error; reassigning it (via `=` or `let`) clears the mark.
    pub consumed_locals: std::collections::HashSet<String>,
    /// 2026-08-17 (plan 2026-08-17-error-intrinsic-piggybank-hashmap-completion.md):
    /// the enclosing member name while a member body is typechecked (set by
    /// the member-body loop). An `Error#` in the body records its message in
    /// `self.universe.pending_member_errors` (shared with call-site ctxs).
    /// None for top-level defns/txns — a top-level `Error#` is a hard error.
    pub current_owner: Option<String>,
    /// 2026-08-17 (foreach break): lexical enclosing `foreach` nesting depth.
    /// `break` is valid only where this is > 0 (inside a foreach body).
    pub foreach_depth: usize,
    /// 2026-08-15 (coll plan §3.2): the `coll obj`/`coll struct` type names —
    /// they accept empty list literals (`[]`), and their op surface is
    /// scaffolded by the compiler.
    pub coll_types: std::collections::HashSet<String>,
    pub universe: &'a TypeUniverse,
    /// 2026-08-05 (Phase 5): the seeded protocol-casting graph, used to enforce
    /// the SPEC §8.7 rule that one written `as` traverses at most one
    /// cross-protocol edge.
    pub casting_graph: crate::casting::graph::CastingGraph,
    /// 2026-07-20: Parse ops per type, for literal construction resolution.
    /// Populated from AST TypeDef bodies in check_program.
    /// Key: type_name → Vec of Parse OperatorDefs.
    parse_ops: Cow<'a, HashMap<String, Vec<crate::ast::top::OperatorDef>>>,
    /// 2026-07-27: Type parent relationships for hierarchy walking.
    /// Populated from TypeDef.parent fields in check_program.
    /// type_parents[child] == parent_name.
    type_parents: Cow<'a, HashMap<String, String>>,
    /// 2026-07-25: Function return types for user-defined functions.
    /// Populated by check_program before type-checking bodies.
    fn_return_types: Cow<'a, HashMap<String, Type>>,
    /// 2026-08-14 (generic `defn f<T>` dispatch): a defn's declared type
    /// params (e.g. `["T"]` for `defn first<T>`), so call sites can infer and
    /// substitute concrete args. Populated alongside fn_return_types.
    fn_type_params: Cow<'a, HashMap<String, Vec<String>>>,
    /// 2026-10-13 (static trait-constrained generics, SPEC §8.6): per-defn
    /// type-param BOUNDS. defn name → list of (param name, Some(trait name) if
    /// `<T: Counter>`, else None for an unbounded `<T>`). `fn_type_params`
    /// records only the names; this records what each name REQUIRES, so that
    /// inside the body a trait method called on a bound param (`bump(this,_)`
    /// with `this: T`, `T: Counter`) resolves against the trait's declared
    /// functions instead of falling through to the `Int` fallback.
    fn_type_param_bounds: Cow<'a, HashMap<String, Vec<(String, Option<String>)>>>,
    /// 2026-10-13: the ACTIVE type-param bounds while checking one defn body —
    /// param name → bound trait name (only bounded params appear). Set when a
    /// generic defn body check begins (from the defn's own `type_params`),
    /// cleared after (transient, like `current_output_type`). The
    /// trait-method resolution for a call on a bound param reads this.
    active_type_param_bounds: HashMap<String, String>,
    /// 2026-08-14 (generic `defn f<T>` dispatch): the expected type of the
    /// enclosing `let` initializer, consulted when a nullary generic
    /// (`new_stack<T>()` with no type-constraining args) needs its param bound
    /// from the annotation. Transient — set by the Let binding, cleared after.
    expected_call_type: Option<Type>,
    /// 2026-08-09 (Phase 12, SPEC §19.3): names of `optional frgn` bindings.
    /// `feature::Available` (a compile-time descriptor read) is a Bool
    /// only for these — non-optional frgns are always available.
    optional_frgns: Cow<'a, std::collections::HashSet<String>>,
    /// 2026-07-31: Regular operator declarations from TypeDef bodies
    /// (`op Add(Float): func(#Lh,#Rh);` / `op Add(Float): ...;`), keyed by type
    /// name. Used to ALLOW mixed-type arithmetic ONLY when a cross-type /
    /// cross-protocol overload is explicitly declared — otherwise
    /// `Int * Float` is a type error (no implicit numeric coercion).
    /// Both `td.body.operators` (ProtocolDef-style OperatorDefs) and
    /// `td.body.op_bindings` (type-body `op Name(#Proto): fn(#Lh,#Rh);`) are
    /// collected; the operand type lives in OperatorDef.params or
    /// OperatorBinding.protocol_variant.
    regular_ops: Cow<'a, HashMap<String, Vec<crate::ast::top::OperatorDef>>>,
    /// 2026-07-31: Struct/obj field slots, keyed by type name. Used to
    /// typecheck `Expr::Field` (`p.name`) and to resolve the receiver type
    /// for `Expr::MethodCall`.
    type_slots: Cow<'a, HashMap<String, Vec<crate::ast::top::TypeDefSlot>>>,
    /// 2026-09-11 (Part C, Electronics Briev): first-class component pins,
    /// keyed by type name. Consulted by `resolve_field_type` so `r1.a`
    /// resolves to the prelude `Pin` type — but NOT by struct-literal
    /// checking: pins are type-level, never instance-construction fields.
    type_pins: Cow<'a, HashMap<String, Vec<crate::ast::top::PinDecl>>>,
    /// 2026-07-31: obj member declarations (txn/defn), keyed by type name.
    /// Populated from obj bodies in check_program; used by MethodCall
    /// resolution (self-parameterized member dispatch).
    type_members: Cow<'a, HashMap<String, Vec<crate::ast::top::TopLevel>>>,
    /// 2026-07-31: obj declared type-parameter names, keyed by type name
    /// (e.g. `Stack` → ["T", "N"]). Used to substitute the receiver's concrete
    /// type args into generic member signatures at call sites.
    type_params: Cow<'a, HashMap<String, Vec<String>>>,
    /// 2026-07-31: User function/txn parameter types, keyed by name. Used to
    /// validate call arguments (Phase 2 — re-establish type validation).
    fn_param_types: Cow<'a, HashMap<String, Vec<Type>>>,
    /// 2026-10-19 (contract tiers, Option 1): callee preconditions (name →
    /// param names + precondition) for the call-site proof gate.
    fn_contracts: std::borrow::Cow<'a, HashMap<String, crate::proof_engine::callgate::FnContract>>,
    /// Compile-time constants (`const`/`export const`) with literal bodies.
    /// Call goals fold them before proving, so `syscall(SYS_OPEN, ..)` sees
    /// `2` rather than an opaque identifier.
    constant_defs: Cow<'a, HashMap<String, crate::ast::Expr>>,
    /// 2026-10-19 (contract tiers): facts known at the current program
    /// point — guard conditions, `check` statements, and the enclosing
    /// defn's own precondition. Pushed/popped by infer_statement; killed
    /// (conservatively) when a variable is reassigned or shadowed.
    known_facts: Vec<crate::ast::Expr>,
    /// 2026-10-20 (bucket 2): true while checking a DEFN body. Only a defn's
    /// `term` is an unconditional return (a txn/node `term` is P-gated), so
    /// guard fall-through facts are recorded only here.
    in_defn: bool,
    /// 2026-07-31: The declared output type of the defn/txn currently being
    /// checked. Used to validate `term`/`term!` values.
    current_output_type: Option<Type>,
    /// 2026-07-31: Declared protocol hashwords, keyed by type name
    /// (`type MyNum : Int` → "MyNum" → "Int"). Used to grant numeric-protocol
    /// members literal construction.
    type_protocols: Cow<'a, HashMap<String, String>>,
    /// 2026-09-02 (plan fundamental-parent-membership): width metadata
    /// (`spec Bits`/`MaxBits`, normalized to lowercase keys by the parser)
    /// for typedefs NOT in the fresh typecheck universe. The
    /// float-literal width-admission reads it when the universe has no
    /// entry (`let acc: Float16 = 0.0;` — exact values only; the
    /// precision contract narrows explicitly, never silently).
    type_max_bits: Cow<'a, HashMap<String, u64>>,
    regular_bindings: Cow<'a, HashMap<String, Vec<crate::ast::top::OperatorBinding>>>,
    /// 2026-08-03 (P1.4): cross-variant op overrides from `proto` declarations
    /// (`proto C_String: String { op Concat(String) = cstring_concat(#Lh,#Rh) }`).
    /// Variant name → op name (e.g. "Add"/"Concat") → binding fn name. An op on
    /// a sub-protocol value prefers its variant's own op (zero cast) — "adopt
    /// whatever operations are most convenient."
    variant_cross_ops: Cow<'a, HashMap<String, HashMap<String, String>>>,
    /// 2026-08-22 (Phase 5, SPEC §8.6): explicit trait assertions — concrete
    /// type name → asserted trait names. The conformance proof for a
    /// concrete → `dyn Trait` coercion (check_trait_assertion already
    /// verified the type PROVIDES everything at declaration time).
    trait_assertions: Cow<'a, HashMap<String, Vec<String>>>,
    /// 2026-08-22 (Phase 5): declared traits by name — dyn member resolution
    /// reads the requirement signatures from here.
    trait_defs: Cow<'a, HashMap<String, crate::ast::top::TraitDef>>,
    /// 2026-08-23 (enum-construction plan): variant_name → enum_name, built
    /// from every TypeDef carrying __variant_* slots. A Call to a variant
    /// CONSTRUCTS an enum value. Keys: bare names AND qualified
    /// `Enum::Variant` paths.
    variant_defs: Cow<'a, HashMap<String, String>>,
    /// 2026-08-26 (qualified enum paths): bare names declared by 2+ enums —
    /// unqualified calls error naming the qualification fix.
    ambiguous_variants: Cow<'a, std::collections::HashSet<String>>,
    /// 2026-08-27 (Slice B): @-addressed trigger names — MMIO INPUT pins,
    /// readable but never assignable (hardware drives them).
    trigger_pins: Cow<'a, std::collections::HashSet<String>>,
    /// 2026-08-22 (Phase 7a, SPEC §9.6): cell name → its PORT surface.
    /// Sealing: external field access on a cell resolves ONLY through these;
    /// anything else names the ports-only rule.
    cell_ports: Cow<'a, HashMap<String, Vec<(String, crate::ast::Type)>>>,
    /// 2026-10-05 (Phase 0.6, surface-capability gate): COMPONENT pins
    /// (TypeDef `pin` declarations) — split from `type_pins`, which now
    /// holds only CELL pins (core). Component pins resolve as fields only
    /// on the electronics surface; elsewhere the access names the surface
    /// boundary (the LLVM lane has no layout for a pin type — it used to
    /// panic at codegen, BUGS.md).
    component_pins: Cow<'a, HashMap<String, Vec<crate::ast::top::PinDecl>>>,
    /// Whether the checking unit is on the electronics surface (`.ebv`) —
    /// the only surface whose pipeline materializes component-pin layout.
    surface_electronics: bool,
    /// 2026-12-09 (W1, plan 2026-12-09-hardware-closure-and-allocation.md):
    /// Device register files — `device name @ 0xADDR { field: Type rw/ro/wo; … };`
    /// Each device is a name → its fields (with declared access).
    devices: Cow<'a, HashMap<String, crate::ast::top::DeviceDecl>>,
}

impl<'a> TypecheckContext<'a> {
    fn bind_mutable_parameters(&mut self, params: &[(String, Type)]) {
        for (name, ty) in params {
            self.state_keys.insert(name.clone());
            self.bindings.insert(name.clone(), ty.clone());
        }
    }

    fn has_function(&self, name: &str) -> bool {
        self.defined_fns.contains(name)
            || self.program_fns.is_some_and(|names| names.contains(name))
    }

    pub fn new(universe: &'a TypeUniverse) -> Self {
        Self::from_environment(universe, None)
    }

    /// 2026-12-30: construct the requested tables directly. Avoid building
    /// empty owned maps just to replace them with borrowed declarations.
    /// Keep standalone contexts independent of the program environment.
    fn from_environment(universe: &'a TypeUniverse, env: Option<&CheckEnv<'a>>) -> Self {
        fn table<'a, T: Clone + Default>(
            env: Option<&CheckEnv<'a>>,
            select: impl FnOnce(&CheckEnv<'a>) -> &'a T,
        ) -> Cow<'a, T> {
            env.map(|e| Cow::Borrowed(select(e))).unwrap_or_default()
        }

        let GlobalBindings {
            bindings,
            state_keys,
            init_names,
        } = env.map(|e| e.globals.clone()).unwrap_or_default();
        TypecheckContext {
            checked_calls: None,
            bindings,
            state_keys,
            init_names,
            defined_fns: std::collections::HashSet::new(),
            program_fns: env.map(|e| e.defined_fns),
            guard_bindings: Default::default(),
            consumed_locals: std::collections::HashSet::new(),
            current_owner: None,
            // 2026-08-15 (coll plan): coll types accept `[]` and have a scaffolded
            // op surface.
            coll_types: env.map(|e| e.all_coll_types.clone()).unwrap_or_default(),
            foreach_depth: 0,
            universe,
            casting_graph: crate::casting::graph::CastingGraph::new(),
            // 2026-07-27: Inject pre-collected parse bindings and type parents.
            parse_ops: table(env, |e| e.parse_ops),
            type_parents: table(env, |e| e.all_type_parents),
            // 2026-07-25: Inject function return types for call inference.
            fn_return_types: table(env, |e| e.fn_return_types),
            fn_type_params: table(env, |e| e.fn_type_params),
            fn_type_param_bounds: table(env, |e| e.fn_type_param_bounds),
            active_type_param_bounds: HashMap::new(),
            expected_call_type: None,
            optional_frgns: table(env, |e| e.optional_frgns),
            // 2026-07-31: Inject regular operator declarations for cross-type overloads.
            regular_ops: table(env, |e| e.all_regular_ops),
            regular_bindings: table(env, |e| e.all_regular_bindings),
            // 2026-07-31: Inject struct/obj slots and members for field/method access.
            type_slots: table(env, |e| e.all_type_slots),
            type_pins: table(env, |e| e.all_type_pins),
            type_members: table(env, |e| e.all_type_members),
            type_params: table(env, |e| e.all_type_params),
            fn_param_types: table(env, |e| e.fn_param_types),
            fn_contracts: table(env, |e| e.fn_contracts),
            constant_defs: table(env, |e| e.constant_defs),
            known_facts: Vec::new(),
            current_fn_name: None,
            guard_ordinal: 0,
            param_names: std::collections::HashSet::new(),
            local_shadows: std::collections::HashSet::new(),
            in_defn: false,
            current_output_type: None,
            type_protocols: table(env, |e| e.all_type_protocols),
            // 2026-09-02: width metadata for the float-literal admission gate.
            type_max_bits: table(env, |e| e.all_type_max_bits),
            variant_cross_ops: table(env, |e| e.all_cross_ops),
            // 2026-08-22 (Phase 5): trait assertions power dyn coercions.
            trait_assertions: table(env, |e| e.all_trait_assertions),
            trait_defs: table(env, |e| e.all_trait_defs),
            // 2026-08-22 (Phase 7a): sealing surface + resolvable cell outputs.
            cell_ports: table(env, |e| e.all_cell_ports),
            variant_defs: table(env, |e| e.all_variant_defs),
            ambiguous_variants: table(env, |e| e.ambiguous_bare_variants),
            trigger_pins: table(env, |e| e.trigger_pins),
            component_pins: table(env, |e| e.all_component_pins),
            surface_electronics: env.is_some_and(|e| e.surface_electronics),
            devices: table(env, |e| e.all_devices),
        }
    }

    /// 2026-07-31: Does a cross-type / cross-protocol operator overload exist
    /// for `rune` between `lhs` and `rhs`? A type declaring `op Add(Float)` or
    /// `op Add(Float)` on its body authorizes `T + Float` without an explicit
    /// cast. The builtin primordials (Int, Float, …) declare NO cross-type ops,
    /// so `Int * Float` stays a type error (the type-safety guarantee).
    fn has_cross_type_overload(&self, rune: &str, lhs: &Type, rhs: &Type) -> bool {
        let Some(op_name) = crate::type_universe::operators::rune_to_op_name(rune) else {
            return false;
        };
        self.type_declares_op(lhs, op_name, rhs) || self.type_declares_op(rhs, op_name, lhs)
    }

    /// Does `ty` declare `op <op_name>` whose declared operand covers `operand`?
    /// 2026-08-03 (operator-resolution fix): walks the `type_parents` chain, so
    /// an op declared on a parent type is inherited by its subtype (mirroring
    /// the Parse-op parent walk).
    fn type_declares_op(&self, ty: &Type, op_name: &str, operand: &Type) -> bool {
        let Some(current) = (match ty {
            Type::Custom(n) => Some(n.as_str()),
            Type::Applied(n, _) => Some(n.as_str()),
            _ => None,
        }) else {
            return false;
        };
        let mut current = current;
        // 2026-09-11 (A6): cycle guard — a degenerate self-parent
        // (`type Int: Int`, possible whenever source redeclares a
        // fundamental) must terminate the walk, not hang the checker.
        let mut visited: Vec<String> = Vec::new();
        loop {
            if visited.iter().any(|v| v == current) {
                return false;
            }
            visited.push(current.to_string());
            if let Some(ops) = self.regular_ops.get(current) {
                if ops.iter().any(|op| {
                    op.op == op_name
                        && op
                            .params
                            .first()
                            .map_or(false, |p| self.param_covers(p, operand))
                }) {
                    return true;
                }
            }
            if let Some(bindings) = self.regular_bindings.get(current) {
                if bindings.iter().any(|b| {
                    b.name == op_name
                        && b.protocol_variant
                            .as_ref()
                            .map_or(false, |v| self.variant_covers(v, operand))
                }) {
                    return true;
                }
            }
            match self.type_parents.get(current) {
                Some(parent) => current = parent.as_str(),
                None => return false,
            }
        }
    }

    /// Resolve the protocol CATEGORY a custom type declares or derives —
    /// the bare name ("Float", "Int", …), never the hashword spelling.
    /// 2026-09-02 (plan fundamental-parent-membership): the walk consults
    /// the universe at EVERY hop, so a parent chain reaching a fundamental
    /// derives its category — `type Float16 : Float` is a Float member
    /// with no `Float` restatement (fundamentals are seeded in the fresh
    /// typecheck universe; user typedefs continue the walk via
    /// `type_parents`). Explicit `type_protocols` declarations keep
    /// precedence, and a declared `<Variant>` is stripped here — callers
    /// wanting the variant re-read `type_protocols` directly. Undo: drop
    /// the universe check per hop and restore `declared_protocol_of`.
    fn declared_category_of(&self, type_name: &str) -> Option<String> {
        let mut current = type_name;
        let mut visited: Vec<String> = Vec::new();
        loop {
            if let Some(p) = self.type_protocols.get(current) {
                let cat = Self::protocol_category_of(p);
                // 2026-11-09 (float-formats plan): a recorded protocol that is
                // itself a NAMED type (`Float16: Half;` records "Half") is a
                // parent, not a category. Consult the universe at that hop and
                // keep walking; only fundamentals terminate the walk.
                if crate::type_universe::FUNDAMENTAL_TYPES.contains(&cat) {
                    return Some(cat.to_string());
                }
                if let Some(rt) = self.universe.get(cat) {
                    for (prop, cat2) in crate::type_universe::CAST_CATEGORY_PROPS {
                        if rt.properties.contains_key(*prop) {
                            return Some(cat2.to_string());
                        }
                    }
                    if rt.base == *cat {
                        return Some(cat.to_string());
                    }
                }
                if !visited.iter().any(|v| v == cat) {
                    visited.push(current.to_string());
                    current = cat;
                    continue;
                }
            }
            // Fundamental ancestor? Its universe entry carries the category
            // (Cast.Float on the `Float` primordial, Cast.Int on `Int`, …).
            if let Some(rt) = self.universe.get(current) {
                for (prop, cat) in crate::type_universe::CAST_CATEGORY_PROPS {
                    if rt.properties.contains_key(*prop) {
                        return Some(cat.to_string());
                    }
                }
                // 2026-09-11 (fundamentals doctrine, B1): a SELF-based
                // universe entry is a parentless declared type — its own
                // category root (`type Volt { }` resolves to Volt).
                if rt.base == current {
                    return Some(current.to_string());
                }
            }
            if visited.iter().any(|v| v == current) {
                return None;
            }
            visited.push(current.to_string());
            match self.type_parents.get(current) {
                Some(parent) => current = parent.as_str(),
                None => return None,
            }
        }
    }

    /// The RAW protocol string a type (or a parent) declares —
    /// `String<C_String>` stays spelled out. 2026-09-02: exists ONLY for
    /// the variant cross-op lookup in `protocol_binding_for`; category
    /// resolution goes through `declared_category_of` (which derives from
    /// fundamental ancestors too). Undo: inline back into its sole caller.
    fn declared_protocol_raw(&self, type_name: &str) -> Option<&str> {
        let mut current = type_name;
        loop {
            if let Some(p) = self.type_protocols.get(current) {
                return Some(p.as_str());
            }
            match self.type_parents.get(current) {
                Some(parent) => current = parent.as_str(),
                None => return None,
            }
        }
    }

    /// 2026-08-06 (Phase 5): does `ty` declare `op <op_name>` covering
    /// `operand`, and what function implements it? Like `type_declares_op`
    /// but returns the implementation fn name (from the binding's
    /// `Call(fn, ...)` expr or the operator's `impl_args`) instead of a bool.
    /// Walks `type_parents` so a subtype inherits its parent's op.
    fn type_declares_op_binding(&self, ty: &Type, op_name: &str, operand: &Type) -> Option<String> {
        let mut current = match ty {
            Type::Custom(n) => n.as_str(),
            Type::Applied(n, _) => n.as_str(),
            _ => return None,
        };
        // 2026-09-11 (A6): same cycle guard as type_declares_op — a degenerate
        // self-parent must terminate the walk.
        let mut visited: Vec<String> = Vec::new();
        loop {
            if visited.iter().any(|v| v == current) {
                return None;
            }
            visited.push(current.to_string());
            if let Some(bindings) = self.regular_bindings.get(current) {
                for b in bindings {
                    if b.name != op_name {
                        continue;
                    }
                    // Coverage mirrors `type_declares_op`: only a declared
                    // protocol VARIANT (`op Add(Float)`) covers the operand.
                    // A colon-form binding (`op Add: add(#Lh, #Rh)`) has no
                    // variant — it is documentation/authorization; the
                    // category's protocol binding governs its dispatch.
                    let covers = b
                        .protocol_variant
                        .as_ref()
                        .map_or(false, |v| self.variant_covers(v, operand));
                    if covers {
                        if let Expr::Call(fn_name, _, _) = &b.expr {
                            return Some(fn_name.clone());
                        }
                    }
                }
            }
            if let Some(ops) = self.regular_ops.get(current) {
                for op in ops {
                    if op.op != op_name {
                        continue;
                    }
                    let covers = op
                        .params
                        .first()
                        .map_or(false, |p| self.param_covers(p, operand));
                    if covers {
                        if let Some(name) = cross_op_fn_name(&op.impl_args) {
                            return Some(name);
                        }
                    }
                }
            }
            match self.type_parents.get(current) {
                Some(parent) => current = parent.as_str(),
                None => return None,
            }
        }
    }

    /// 2026-08-06 (Phase 5): resolve a binary op to its semantic OpBinding —
    /// the chain `arithmetic_result_ty` used, returning the binding instead of
    /// dropping it. Declared ops (type-body `op Name: fn(...)`) resolve to
    /// `Function(fn)`; protocol bindings to the intrinsic. This is the single
    /// resolution chain for both typechecking and op elaboration.
    /// 2026-10-06 (BUGS.md "List<T> + List<T> silently miscompiles"): the
    /// `List<T> + List<T>` concatenation binding (SPEC §8.10). Both sides must
    /// be `Applied("List", _)` with EQUAL element types; the result is the LHS
    /// type (concatenation preserves the element type).
    ///
    /// This used to return `OpBinding::Intrinsic("list_concat")` — a name with
    /// NO lowering in either engine. `elaborate_ops` rewrites only
    /// `OpBinding::Function`, so the BinaryOp survived into codegen and lowered
    /// as integer `add` over two list handles: `check` and `build` both
    /// succeeded and the program printed garbage (count 1, element
    /// 188769584955600). Binding to the stdlib `iter_chain` (which already
    /// carries the exact postcondition `term.Count#() == a + b`) routes the op
    /// through the declared-Function path, so a missing/renamed stdlib fn
    /// becomes the existing `defined_fns` typecheck error instead of a wrong
    /// answer. Mismatched element types fall through to the normal
    /// `InvalidOperation` error rather than an unchecked rewrite.
    ///
    /// KNOWN RULE-15 DEBT: this still matches the type NAME "List". The
    /// principled retirement is a declared concat op on the coll scaffold (like
    /// `op InsertAt`), after which this helper is deleted. To undo: restore the
    /// Intrinsic form and re-open the BUGS entry.
    fn list_concat_binding(kind: &BinaryOpKind, lhs: &Type, rhs: &Type) -> Option<OpBinding> {
        if *kind != BinaryOpKind::Add {
            return None;
        }
        let (Type::Applied(ln, le), Type::Applied(rn, re)) = (lhs, rhs) else {
            return None;
        };
        if ln == "List" && rn == "List" && le == re {
            return Some(OpBinding::Function("iter_chain".to_string()));
        }
        None
    }

    fn resolve_binary_op_binding(
        &self,
        kind: &BinaryOpKind,
        lhs: &Type,
        rhs: &Type,
    ) -> Option<OpBinding> {
        if let Some(binding) = Self::list_concat_binding(kind, lhs, rhs) {
            return Some(binding);
        }
        // A width constraint inherits the receiver's base operators. This is
        // independent of the other operand: Int<8> + 1 remains valid, while
        // Bool<1> cannot acquire Int.Add from the literal.
        if let Type::Constrained(base, _) = lhs {
            return self.resolve_binary_op_binding(kind, base, rhs);
        }
        // 2026-12-06 (typed-asm plan C4): the same rule from the right — a
        // bounded operand never changes which operator applies (`x << n`).
        if let Type::Constrained(base, _) = rhs {
            return self.resolve_binary_op_binding(kind, lhs, base);
        }
        // 2026-11-20 (wave-6 W6-2, index types): an index value acts as its
        // unsigned carrier in arithmetic (Goose §15: index types are the
        // bounds proof, arithmetic widens to Int — `xs[i - 1]` is the
        // canonical last-element read). Result is the plain carrier type:
        // arithmetic on an index does not produce a new bounded index.
        if let Type::IndexIn(_, carrier) = lhs {
            return self.resolve_binary_op_binding(kind, carrier, rhs);
        }
        if let Type::IndexIn(_, carrier) = rhs {
            return self.resolve_binary_op_binding(kind, lhs, carrier);
        }
        let rune = format!("{}", kind);
        let op_name = crate::type_universe::operators::rune_to_op_name(&rune)?;
        if let Some(fn_name) = self.type_declares_op_binding(lhs, &op_name, rhs) {
            return Some(OpBinding::Function(fn_name));
        }
        if let Some(binding) = self.protocol_binding_for(&rune, lhs) {
            return Some(binding);
        }
        if let Some(binding) =
            crate::type_universe::operators::get_operator_intrinsic(self.universe, &rune, lhs)
        {
            return Some(binding);
        }
        // The result type belongs to the left receiver. A right-hand literal
        // can fit that domain, but cannot supply an operator the receiver lacks
        // (Bool + 1 previously borrowed Int.Add and emitted an i64 as i8).
        // Declared cross-type functions above remain the authorization path.
        None
    }

    /// 2026-08-03 (P1.4): the variant of a declared protocol string —
    /// `String<C_String>` → `Some("C_String")`, `String` → `None`.
    fn protocol_variant_of(proto: &str) -> Option<&str> {
        let b = proto.trim_start_matches('#');
        let lt = b.find('<')?;
        let variant = b[lt + 1..].trim_end_matches('>');
        if variant.is_empty() {
            None
        } else {
            Some(variant)
        }
    }

    /// The bare category of a declared protocol string —
    /// `String<C_String>` → `"String"`, `String` → `"String"`.
    fn protocol_category_of(proto: &str) -> &str {
        let b = proto.trim_start_matches('#');
        match b.find('<') {
            Some(lt) => &b[..lt],
            None => b,
        }
    }

    /// Protocol binding for a custom type via its declared protocol (own +
    /// parents). `MyNum : Int` inherits `Int`'s Add → `AddI64#`. Returns
    /// None for primordials (handled by `get_operator_intrinsic`) and
    /// protocol-less types. 2026-08-03: keyed by the bare protocol CATEGORY —
    /// never by type name.
    fn protocol_binding_for(&self, rune: &str, ty: &Type) -> Option<OpBinding> {
        let op_name = rune_to_op_name(rune)?;
        let name = match ty {
            Type::Custom(n) => n.as_str(),
            Type::Applied(n, _) => n.as_str(),
            _ => return None,
        };
        // 2026-09-02 (plan fundamental-parent-membership): the category
        // derives from the declaration OR the parent chain reaching a
        // fundamental — `type Float16 : Float` binds the Float category's
        // ops with no `Float` restatement. The raw declaration is still
        // consulted for the VARIANT cross-op path (`CStr :
        // String<C_String>` prefers its variant's own Concat).
        let category = self.declared_category_of(name)?;
        let raw_proto = self.declared_protocol_raw(name);
        // 2026-08-03: `+` is string concat for String/Blob operands — resolve
        // the Concat binding (and the variant's Concat cross-op) for "+".
        let effective_op = if op_name == "Add" && (category == "String" || category == "Blob") {
            "Concat"
        } else {
            op_name
        };
        // 2026-08-03 (P1.4): a sub-protocol value (e.g. CStr: String<C_String>)
        // prefers its VARIANT's own cross-op override (zero cast) over the base
        // binding. This is "adopt whatever operations are most convenient."
        if let Some(variant) = raw_proto.and_then(Self::protocol_variant_of) {
            if let Some(fn_name) = self
                .variant_cross_ops
                .get(variant)
                .and_then(|ops| ops.get(effective_op))
            {
                return Some(OpBinding::Function(fn_name.clone()));
            }
        }
        // 2026-08-03: strip a `<variant>` suffix so a String<C_String> type
        // resolves the base String protocol binding (Concat, Extract, ...).
        protocol_binding(&category, effective_op)
    }

    /// Does a declared operator parameter cover the operand type?
    /// 2026-09-11 (fundamentals doctrine, Phase A3): the fundamental name is
    /// BOTH the base type and the protocol — a bare `Float` param covers any
    /// Float-protocol member (exact `Float` still matches by the equality
    /// arm above; a concrete-only op declares the concrete name, e.g.
    /// `Float32`). A `Float` hashword param is the legacy spelling of the
    /// same coverage.
    fn param_covers(&self, param: &Type, operand: &Type) -> bool {
        if param == operand {
            return true;
        }
        let category = match param {
            Type::Custom(name)
                if crate::type_universe::FUNDAMENTAL_TYPES.contains(&name.as_str()) =>
            {
                name.as_str()
            }
            _ => return false,
        };
        if category == "Bit" {
            // Universal — every type is a member of Bit via Cast.Bit.
            return operand.universe_key().is_some();
        }
        self.operand_implements_protocol(operand, category)
    }

    /// Does a type-body op's declared variant (`Float` or `Float`) cover the
    /// operand type?
    fn variant_covers(&self, variant: &str, operand: &Type) -> bool {
        if variant.starts_with('#') {
            self.operand_implements_protocol(operand, variant)
        } else {
            // Concrete type name.
            match operand {
                Type::Custom(n) => n == variant,
                Type::Applied(n, _) => n == variant,
                _ => false,
            }
        }
    }

    fn canonical_alias(&self, ty: &Type) -> Type {
        self.universe.canonical_alias(ty)
    }

    /// Does `operand` implement protocol `hw` (e.g. `Int`)? Checks the
    /// universe's `Cast.` properties (primordials) AND the typechecker's own
    /// `type_protocols`/`type_parents` records (custom types — `MyNum : Int`
    /// is not in the typechecker's fresh universe). 2026-08-03: protocol
    /// membership, never type-name matching.
    fn operand_implements_protocol(&self, operand: &Type, hw: &str) -> bool {
        if let Type::Constrained(base, _) = operand {
            return self.operand_implements_protocol(base, hw);
        }
        // Universe membership (registered primordials + registered types).
        // 2026-08-15 (fundamentals): property keys are `Cast.<Cat>` — strip a
        // `#` from the hashword so `Int` matches `Cast.Int`.
        let prop = format!("Cast.{}", hw.trim_start_matches('#'));
        if operand
            .universe_key()
            .and_then(|k| self.universe.get(k))
            .map_or(false, |rt| rt.properties.contains_key(&prop))
        {
            return true;
        }
        // Typechecker record: the type (or a parent) declares the protocol,
        // or derives it from a fundamental ancestor. 2026-09-02 (plan
        // fundamental-parent-membership): `declared_category_of` consults
        // the universe at every hop, so `Float16 : Float` implements Float
        // with no `Float` restatement.
        let name = match operand {
            Type::Custom(n) => n.as_str(),
            Type::Applied(n, _) => n.as_str(),
            _ => return false,
        };
        self.declared_category_of(name).as_deref() == Some(hw.trim_start_matches('#'))
    }

    /// 2026-07-31 (A6): For `&collection <- value`, find the collection's
    /// InsertAt op binding's member first-parameter type (the element type).
    pub fn push_element_type(&self, collection: &Expr) -> Option<Type> {
        // 2026-08-11 (housekeeping 1b fix): the documented push form is
        // `&list <- value` — the target is `AddrOf(Identifier)`. Unwrap the
        // address-of so the InsertAt op binding resolves (the old `<-` was a
        // plain assignment, which silently never pushed).
        let inner = match collection {
            Expr::AddrOf(e) => e.as_ref(),
            other => other,
        };
        let Expr::Identifier(name) = inner else {
            return None;
        };
        let (type_name, args) = match self.bindings.get(name)? {
            Type::Custom(n) => (n.clone(), Vec::new()),
            Type::Applied(n, a) => (n.clone(), a.clone()),
            _ => return None,
        };
        let members = self.type_members.get(&type_name)?;
        // 2026-08-12 (Iterable protocol, op-as-member): the operator IS the
        // member — its first parameter is the element type, no binding
        // indirection (`op InsertAt(v: T) { … }`).
        if let Some(op_member) = operator_member(members, "InsertAt") {
            let elem = op_member.parameters.first().map(|(_, ty)| ty.clone())?;
            let params = self
                .type_params
                .get(&type_name)
                .cloned()
                .unwrap_or_default();
            return Some(substitute_type_params(&elem, &params, &args));
        }
        let bindings = self.regular_bindings.get(&type_name)?;
        let binding = bindings.iter().find(|b| b.name == "InsertAt")?;
        let fn_name = match &binding.expr {
            Expr::Call(name, _, _) => name.clone(),
            _ => return None,
        };
        let member = members.iter().find(|m| member_name(m) == fn_name)?;
        let elem = member_params(member).into_iter().next()?;
        // 2026-08-01 (Phase 3): substitute the collection's concrete type args
        // into the generic member param (`List<Int>` InsertAt's `T` → `Int`),
        // so `queue <- count` on a List<Int> checks Int, not the bare `T`.
        let params = self
            .type_params
            .get(&type_name)
            .cloned()
            .unwrap_or_default();
        Some(substitute_type_params(&elem, &params, &args))
    }

    /// 2026-08-01 (Phase 3): the arrow READ/EXTRACT dispatch — a `dest <- src`
    /// where `src` is a collection with an `ExtractFrom`/`CopyFrom` op binding.
    /// Returns the member's RETURN type (what reading/extracting from the
    /// collection produces), mirroring `push_element_type` (InsertAt → param).
    /// 2026-08-18 (Phase D, PiggyBank): the arrow's CONSUME flag picks the op —
    /// `dest <- src` (read/copy) prefers `CopyFrom`, `dest ~<- src`
    /// (destructive) prefers `ExtractFrom`; the other is the fallback. A
    /// PiggyBank's `x <- piggy` therefore resolves the sealed `CopyFrom` error
    /// member while `all ~<- piggy` resolves `ExtractFrom` (smash).
    pub fn extract_element_type(&self, collection: &Expr, consume: bool) -> Option<Type> {
        let (first, second) = extract_op_order(consume);
        // 2026-08-11 (housekeeping 1b fix): unwrap AddrOf (`&queue <- dest`)
        // like push_element_type.
        let inner = match collection {
            Expr::AddrOf(e) => e.as_ref(),
            other => other,
        };
        let Expr::Identifier(name) = inner else {
            return None;
        };
        let (type_name, args) = match self.bindings.get(name)? {
            Type::Custom(n) => (n.clone(), Vec::new()),
            Type::Applied(n, a) => (n.clone(), a.clone()),
            _ => return None,
        };
        let members = self.type_members.get(&type_name)?;
        // 2026-08-12 (Iterable protocol, op-as-member): the operator IS the
        // member — its return type is the extracted element type.
        // 2026-08-18 (Phase D): the arrow supplies NO arguments, so only a
        // ZERO-PARAM read/extract member is a valid target. The coll scaffold's
        // CopyFrom (`get(i)`) takes an index — it can never be an arrow read,
        // so a parameterized preferred op falls through to the other one (and a
        // `b <- q` on a coll pops again, the pre-Phase-D behavior).
        if let Some(op_member) = operator_member(members, first)
            .filter(|m| m.parameters.is_empty())
            .or_else(|| operator_member(members, second).filter(|m| m.parameters.is_empty()))
        {
            let out = op_member
                .output_type
                .as_ref()
                .and_then(|o| o.all_types().into_iter().next())?;
            let params = self
                .type_params
                .get(&type_name)
                .cloned()
                .unwrap_or_default();
            return Some(substitute_type_params(&out, &params, &args));
        }
        let bindings = self.regular_bindings.get(&type_name)?;
        let binding = bindings
            .iter()
            .find(|b| b.name == first)
            .or_else(|| bindings.iter().find(|b| b.name == second))?;
        let fn_name = match &binding.expr {
            Expr::Call(name, _, _) => name.clone(),
            _ => return None,
        };
        let member = members.iter().find(|m| member_name(m) == fn_name)?;
        if !member_params(member).is_empty() {
            return None;
        }
        let out = member_output(member)?;
        // 2026-08-01 (Phase 3): substitute concrete args into the generic
        // return (`Stack<Int>` pop → `T` → `Int`).
        let params = self
            .type_params
            .get(&type_name)
            .cloned()
            .unwrap_or_default();
        Some(substitute_type_params(&out, &params, &args))
    }

    /// 2026-08-17 (Error# usage-gate): the ExtractFrom/CopyFrom MEMBER NAME on a
    /// collection value's type — mirrors extract_element_type's op-member
    /// resolution (operator member first, then the binding's impl fn).
    /// 2026-08-18 (Phase D): returns the `{type}.{member}` key (the pending-
    /// error store is keyed that way — a bare member name collides across
    /// types).
    fn arrow_extract_member_name(&self, collection: &Expr, consume: bool) -> Option<String> {
        let (first, second) = extract_op_order(consume);
        let inner = match collection {
            Expr::AddrOf(e) => e.as_ref(),
            other => other,
        };
        let Expr::Identifier(name) = inner else {
            return None;
        };
        let type_name = match self.bindings.get(name)? {
            Type::Custom(n) => n.clone(),
            Type::Applied(n, _) => n.clone(),
            _ => return None,
        };
        let members = self.type_members.get(&type_name)?;
        if let Some(op_member) = operator_member(members, first)
            .filter(|m| m.parameters.is_empty())
            .or_else(|| operator_member(members, second).filter(|m| m.parameters.is_empty()))
        {
            return Some(format!("{}.{}", type_name, op_member.name));
        }
        let bindings = self.regular_bindings.get(&type_name)?;
        let binding = bindings
            .iter()
            .find(|b| b.name == first)
            .or_else(|| bindings.iter().find(|b| b.name == second))?;
        let fn_name = match &binding.expr {
            Expr::Call(fn_name, _, _) => fn_name.clone(),
            _ => return None,
        };
        let member = members.iter().find(|m| member_name(m) == fn_name)?;
        if !member_params(member).is_empty() {
            return None;
        }
        Some(format!("{}.{}", type_name, fn_name))
    }

    /// 2026-07-20: Find a Parse op on a type that could accept a literal form.
    /// form: "Decimal", "Quoted", "Bare", or a hashword category like "Int".
    /// discriminator: optional prefix/suffix hint ("0x", "h", "bf", etc.)
    /// Returns the OperatorDef if a matching Parse op exists.
    /// Qualified ops (with pre:/suf:) win over unqualified ops.
    /// 2026-07-27: Walks the type hierarchy (type → parent → grandparent).
    pub fn find_parse_op(
        &self,
        type_name: &str,
        form: &str,
        discriminator: Option<&str>,
    ) -> Option<&crate::ast::top::OperatorDef> {
        let mut current = Some(type_name.to_string());
        while let Some(tn) = current {
            if let Some(defs) = self.parse_ops.get(&tn) {
                // 1. Exact discriminator match (pre or suf matches discriminator)
                if let Some(d) = discriminator {
                    if let Some(def) = defs.iter().find(|op| {
                        matches_form(&op.params, form)
                            && (op.pre.as_deref() == Some(d) || op.suf.as_deref() == Some(d))
                    }) {
                        return Some(def);
                    }
                }
                // 2. Qualified match (has pre: or suf:, no discriminator given)
                if discriminator.is_none() {
                    if let Some(def) = defs.iter().find(|op| {
                        matches_form(&op.params, form) && (op.pre.is_some() || op.suf.is_some())
                    }) {
                        return Some(def);
                    }
                }
                // 3. Unqualified match (no pre:/suf:)
                if let Some(def) = defs
                    .iter()
                    .find(|d| matches_form(&d.params, form) && d.pre.is_none() && d.suf.is_none())
                {
                    return Some(def);
                }
                // 4. Hashword identity (e.g., Parse(Int) for Decimal)
                if let Some(def) = defs
                    .iter()
                    .find(|d| matches_parse_identity(&d.params, form))
                {
                    return Some(def);
                }
            }
            // Move to parent type
            current = self.type_parents.get(&tn).cloned();
        }
        None
    }

    /// 2026-07-20: Register Parse ops from a type's definitions.
    pub fn register_parse_ops(&mut self, type_name: &str, ops: Vec<crate::ast::top::OperatorDef>) {
        let parse_ops: Vec<_> = ops.into_iter().filter(|d| d.op == "Parse").collect();
        if !parse_ops.is_empty() {
            self.parse_ops
                .to_mut()
                .insert(type_name.to_string(), parse_ops);
        }
    }

    /// 2026-07-27: Register Parse bindings from a type's OperatorBinding entries.
    /// Converts OperatorBinding to OperatorDef and stores in parse_ops.
    /// Also records parent type relationship for hierarchy walking.
    pub fn register_parse_bindings(
        &mut self,
        type_name: &str,
        bindings: Vec<OperatorBinding>,
        parent: Option<&Expr>,
    ) {
        let defs = Self::parse_definitions(&bindings);
        if !defs.is_empty() {
            self.parse_ops.to_mut().insert(type_name.to_string(), defs);
        }
        if let Some(Expr::Identifier(pname)) = parent {
            self.type_parents
                .to_mut()
                .insert(type_name.to_string(), pname.clone());
        }
    }

    fn parse_definitions(bindings: &[OperatorBinding]) -> Vec<crate::ast::top::OperatorDef> {
        bindings
            .iter()
            .filter(|b| b.name == "Parse")
            .map(|b| crate::ast::top::OperatorDef {
                op: "Parse".to_string(),
                params: match &b.protocol_variant {
                    Some(pv) => vec![Type::Custom(pv.clone())],
                    None => vec![],
                },
                pre: b.pre.clone(),
                suf: b.suf.clone(),
                impl_args: None,
                impl_name: b.name.clone(),
                trusted_axiom: false,
                span: b.span.clone(),
            })
            .collect()
    }

    /// 2026-07-18: Check if a variable name refers to a mutable state location.
    /// Used by AddrOf to decide Ptr<T> (mutable) vs Ptr<const T> (immutable).
    pub fn is_mutable_location(&self, name: &str) -> bool {
        // 2026-08-22 (Phase 8, SPEC §12.2): a LOCAL TASK HANDLE is linear —
        // consuming it (free/keep/await) is its whole purpose. Mutability in
        // the storage-field sense doesn't apply; the binding's declared type
        // decides.
        if let Some(Type::Task(_)) = self.bindings.get(name) {
            return true;
        }
        self.state_keys.contains(name)
    }
}

/// Check if an op's params match a literal form (Decimal, Quoted, Bare, Int, etc.)
/// Empty params = wildcard (matches all forms). Single param = exact match.
fn matches_form(params: &[Type], form: &str) -> bool {
    // 2026-07-27: Empty params means wildcard (matches any form).
    // This handles op Parse: parse_string(#Lh); (no protocol variant).
    if params.is_empty() {
        return true;
    }
    if params.len() != 1 {
        return false;
    }
    match &params[0] {
        Type::Custom(n) => n == form,
        _ => false,
    }
}

/// Check if a hashword identity op matches a literal form.
/// op Parse(Int) matches Decimal literal (Int is the protocol for numbers).
/// op Parse(String) matches Quoted literal (String is the protocol for text).
fn matches_parse_identity(params: &[Type], form: &str) -> bool {
    if params.len() != 1 {
        return false;
    }
    // 2026-09-11 (Phase A3): bare fundamentals and legacy # spellings both
    // name the category.
    let hashword_category = match &params[0] {
        Type::Custom(n) if crate::type_universe::FUNDAMENTAL_TYPES.contains(&n.as_str()) => {
            n.as_str()
        }
        _ => return false,
    };
    match (hashword_category, form) {
        ("Int", "Decimal") => true,
        ("Float", "Decimal") => true,
        ("String", "Quoted") => true,
        ("Bool", "Bare") => true,
        _ => false,
    }
}

/// Infer the type of an expression in the given context.
/// Infer the type of an expression. Returns both the type and provenance.
/// 2026-07-18: Phase 2 — Thread Provenance through type inference for
/// pointer tracking and dangling-borrow detection.
/// 2026-08-05 (Phase 5): enforce that one written `as` traverses at most one
/// cross-protocol edge (SPEC §8.7). Intra-protocol refinement is free; crossing
/// more than one protocol category requires chained casts (`value as A as B`).
fn validate_cast_protocol_crossing(
    ctx: &TypecheckContext,
    src_ty: &Type,
    target_ty: &Type,
) -> Result<(), TypeError> {
    // 2026-08-15 (fundamentals): `x as Bit<N>` / `Bit<N> as T` are WIDTH
    // ASSERTIONS, not category crossings — the value truncates/extends to
    // exactly N bits within its own category (SPEC §8.2, the cast-width
    // rule). Codegen's `emit_cast_path` already short-circuits on
    // `bits_width`, so the typechecker must not treat the Data-hub path as a
    // 2-category crossing. The Applied("Bits", [n]) alias (pre-2026-08-15
    // spelling) is covered too.
    if matches!(target_ty, Type::Bits(_)) || matches!(src_ty, Type::Bits(_)) {
        return Ok(());
    }
    let graph = &ctx.casting_graph;
    let (src_cat, src_var) = graph.type_to_protocol(ctx.universe, src_ty);
    let (dst_cat, dst_var) = graph.type_to_protocol(ctx.universe, target_ty);
    let Some(path) = graph.find_path(&src_cat, &src_var, &dst_cat, &dst_var) else {
        return Ok(());
    };
    // 2026-11-22 (issues #153/#154/#155): a single `as` crosses a category
    // when it performs a REPR transform that is not the identity on
    // storage. The Data root is the universal storage view: every
    // category's bytes ARE a Data value, and reading them back (Data →
    // Int, Data → String) is the SAME storage, not a new representation.
    // The rule's purpose is to stop one `as` doing REPR work in two
    // DIFFERENT content domains (parse a String, then format an Int) —
    // no single lane performs both. So the crossing count is the number of
    // distinct NON-Data categories the path departs from. `Float64 →
    // Data → Int` departs only Float (Data is the hub) → one crossing.
    // `String → Data → Int` departs only String → one crossing (the
    // existing behavior, which the corpus relies on). A path like
    // `String → Data → Int → Data` would depart String AND Int → two.
    let mut departed: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for step in path.iter() {
        if step.src_category == step.dst_category || step.src_category == "Data" {
            continue;
        }
        departed.insert(step.src_category.as_str());
    }
    if departed.len() > 1 {
        return Err(TypeError::InvalidOperation {
            operation: format!(
                "a single cast crosses {} protocol categories ({} → {}); \
                 chain the casts (value as A as B)",
                departed.len(),
                src_ty,
                target_ty
            ),
            type_name: src_ty.to_string(),
        });
    }
    Ok(())
}

pub fn infer_expression(
    expr: &Expr,
    ctx: &mut TypecheckContext,
) -> Result<(Type, Provenance), TypeError> {
    match expr {
        // ── Literals ────────────────────────────────────────────
        Expr::Decimal(_) | Expr::TaggedLiteral(_, _) => Ok((Type::int(), Provenance::Unknown)),
        Expr::Char(_) => Ok((Type::Custom("Char".to_string()), Provenance::Unknown)),
        Expr::Float(_) => Ok((Type::float(), Provenance::Unknown)),
        Expr::Bool(_) => Ok((Type::bool_(), Provenance::Unknown)),
        Expr::BeginProgram => Ok((Type::bool_(), Provenance::Unknown)),
        Expr::Quoted(_) => Ok((Type::string(), Provenance::Unknown)),
        // 2026-09-28 (E3): the `[*]` selector is a leaf — it only appears in
        // electronics preconditions (eagerly expanded there); give it a
        // permissive scalar type so the general typechecker accepts it.
        Expr::Wildcard => Ok((Type::int(), Provenance::Unknown)),
        // 2026-08-06 (Phase 7): `#b"..."` (TaggedQuotedLiteral prefix "b") is a
        // Data byte literal; other prefix-tagged literals are Strings.
        Expr::TaggedQuotedLiteral(_, prefix) => {
            Ok((quoted_literal_type(prefix), Provenance::Unknown))
        }

        // ── References ──────────────────────────────────────────
        Expr::Identifier(name) => {
            // 2026-08-01 (Phase 4): a stream symbol is a compiler-known value
            // (e.g. `#StdIn` as a stream handle); it is never a user variable.
            if let Some(stream_ty) = stream_symbol_type(name) {
                return Ok((stream_ty, Provenance::Unknown));
            }
            // 2026-08-01 (Phase 3): use-after-move — a local consumed by a
            // `~op` is dead until reassigned.
            if ctx.consumed_locals.contains(name) {
                return Err(TypeError::InvalidOperation {
                    operation: "read of a consumed value".into(),
                    type_name: name.clone(),
                });
            }
            let ty = ctx
                .bindings
                .get(name)
                .cloned()
                .or_else(|| {
                    // 2026-08-23 (SPEC §9.2): a NAMED FUNCTION used as a
                    // value — `apply_function("hi", my_printer)` — types
                    // as its own signature, so it flows into callable-
                    // typed parameters. fn_param_types/fn_return_types
                    // carry the declared shapes.
                    ctx.fn_return_types.get(name).map(|ret| {
                        Type::Function(
                            ctx.fn_param_types.get(name).cloned().unwrap_or_default(),
                            Box::new(ret.clone()),
                        )
                    })
                })
                .ok_or_else(|| TypeError::UndefinedVariable {
                    name: name.clone(),
                    available: ctx.bindings.keys().cloned().collect(),
                })?;
            Ok((ty, Provenance::Known(name.clone())))
        }

        // ── Calls ───────────────────────────────────────────────
        Expr::Call(name, args, _) => {
            let ty = infer_call(name, args, ctx)?;
            if let Some(calls) = ctx.checked_calls
                && let Some(Type::Function(params, _)) = ctx.bindings.get(name)
            {
                calls
                    .borrow_mut()
                    .record(expr, crate::hir::ids::Dispatch::Indirect(params.clone()));
            }
            Ok((ty, Provenance::Unknown))
        }

        // ── Binary operators ─────────────────────────────────────
        Expr::BinaryOp(kind, lhs, rhs) => {
            infer_binary_op(kind, lhs, rhs, ctx).map(|ty| (ty, Provenance::Unknown))
        }

        // ── Unary operators ──────────────────────────────────────
        Expr::UnaryOp(kind, expr) => {
            infer_unary_op(kind, expr, ctx).map(|ty| (ty, Provenance::Unknown))
        }

        // ── Other expressions ────────────────────────────────────
        Expr::Block(stmts) => with_expression_scope(ctx, |ctx| {
            for stmt in stmts {
                infer_statement(stmt, ctx)?;
            }
            // 2026-09-22 (unified-metaprogramming plan, C2): a block ending
            // in a trailing value expression types as that value — matching
            // the interpreter's eval_block (last statement's result) and the
            // backend's Expr::Block (last register). A value-returning
            // composite expands to such a block; an ordinary statement block
            // ends in a non-value statement and stays void.
            match stmts.last() {
                Some(Statement::Expression(e)) => {
                    infer_type_only(e, ctx).map(|t| (t, Provenance::Unknown))
                }
                _ => Ok((Type::void(), Provenance::Unknown)),
            }
        }),
        Expr::If(cond, then, else_) => {
            infer_if(cond, then, else_, ctx).map(|ty| (ty, Provenance::Unknown))
        }
        Expr::Tuple(elems) => {
            let types: Result<Vec<Type>, _> = elems
                .iter()
                .map(|e| infer_expression(e, ctx).map(|(t, _)| t))
                .collect();
            Ok((Type::Tuple(types?), Provenance::Unknown))
        }
        Expr::List(elems) => {
            if let Some(first) = elems.first() {
                let (elem_ty, _) = infer_expression(first, ctx)?;
                Ok((
                    Type::Applied("List".into(), vec![elem_ty]),
                    Provenance::Unknown,
                ))
            } else {
                // 2026-08-14 (generic `defn f<T>`): an EMPTY list in a generic
                // body adopts the declared return's element type when it is a
                // free type param — `defn empty_list<T>() -> List<T> { term
                // []; }` must be `List<T>`, not the `List<Int>` default.
                // 2026-08-14 (stdlib-cleanup): the element may be ANY shape the
                // declared return references — `List<(Int, T)>` for
                // `iter_enumerate`'s empty accumulator must be `List<(Int, T)>`,
                // not the `List<Int>` default.
                let declared = ctx.current_output_type.clone();
                if let Some(Type::Applied(base, args)) = declared {
                    if base == "List" {
                        if let Some(elem) = args.first() {
                            return Ok((
                                Type::Applied("List".into(), vec![elem.clone()]),
                                Provenance::Unknown,
                            ));
                        }
                    }
                }
                Ok((
                    Type::Applied("List".into(), vec![Type::int()]),
                    Provenance::Unknown,
                ))
            }
        }
        Expr::Lambda(params, body) => {
            for param in params {
                ctx.bindings.insert(param.clone(), Type::int());
            }
            let (ret_ty, _) = infer_expression(body, ctx)?;
            Ok((
                Type::Function(
                    params.iter().map(|_| Type::int()).collect(),
                    Box::new(ret_ty),
                ),
                Provenance::Unknown,
            ))
        }
        // 2026-07-31: Field access: p.name → the receiver's struct slot type.
        Expr::Field(obj, name) => {
            let (obj_ty, obj_prov) = infer_expression(obj, ctx)?;
            // 2026-12-18 (#274): Slice is a structural fat pointer, not a
            // nominal struct: `.len` reads its element count and `.data` its
            // typed base pointer. Keep this ahead of the universe-tables path
            // so user definitions cannot shadow the compiler-owned layout.
            if let Type::Slice { element, .. } = &obj_ty {
                return match name.as_str() {
                    "len" => Ok((Type::int(), obj_prov)),
                    "data" => Ok((Type::ptr((**element).clone()), obj_prov)),
                    other => Err(TypeError::InvalidOperation {
                        operation: format!("field access '.{}' on a Slice", other),
                        type_name: "Slice exposes only '.data' and '.len'; index it for elements"
                            .into(),
                    }),
                };
            }
            // 2026-10-05 (surface-capability gate): a COMPONENT pin access
            // off the electronics surface is a boundary error with the fix,
            // not a generic missing-member (and never the old codegen
            // panic — the LLVM lane has no layout for a pin type, BUGS.md).
            if let Some(err) = component_pin_boundary_error(&obj_ty, name, ctx) {
                return Err(err);
            }
            // 2026-12-09 (W1, plan 2026-12-09-hardware-closure-and-allocation.md):
            // Device field access — `uart.data` resolves to the field's declared
            // type. The receiver is an Identifier whose name matches a device
            // declaration; the field is looked up in the device's field list.
            if let Type::Custom(ref dev_name) = obj_ty {
                if let Some(dev) = ctx.devices.get(dev_name.as_str()) {
                    if let Some(field) = dev.fields.iter().find(|f| f.name == *name) {
                        return Ok((field.ty.clone(), obj_prov));
                    }
                    return Err(TypeError::InvalidOperation {
                        operation: format!("field access '.{}' on device '{}'", name, dev_name),
                        type_name: format!("{}", obj_ty),
                    });
                }
            }
            let field_ty = resolve_field_type(&obj_ty, name, ctx).ok_or_else(|| {
                // 2026-08-22 (Phase 7a, SPEC §9.6): a miss on a CELL receiver
                // is a sealing violation, not a generic missing-member.
                let sealed = match &obj_ty {
                    Type::Custom(n) => ctx.cell_ports.contains_key(n.as_str()),
                    _ => false,
                };
                if sealed {
                    TypeError::InvalidOperation {
                        operation: format!(
                            "field access '.{}' on a cell — cells communicate only through their declared output ports",
                            name
                        ),
                        type_name: format!("{}", obj_ty),
                    }
                } else {
                    TypeError::InvalidOperation {
                        operation: format!("field access '.{}'", name),
                        type_name: format!("{}", obj_ty),
                    }
                }
            })?;
            Ok((
                field_ty,
                Provenance::FieldAccess {
                    base: Box::new(obj_prov),
                    field: name.clone(),
                },
            ))
        }
        Expr::Index(obj, index) => {
            // 2026-07-31 (A4): indexing a Vector resolves the element type
            // (`f[0]` where f: Float[16] is Float, not Int).
            let (obj_ty, obj_prov) = infer_expression(obj, ctx)?;
            // 2026-12-18 (#274): a fixed `&T[N]` slice has a compile-time
            // bound. A literal outside 0..N is a refutation, not something to
            // defer to a runtime check; dynamic indices remain contract/guard
            // obligations just like pointer arithmetic.
            if let Type::Slice { len: Some(len), .. } = &obj_ty {
                if let Some(index) = decimal_value(index) {
                    if index < 0 || index as usize >= *len {
                        return Err(TypeError::InvalidOperation {
                            operation: format!(
                                "index {} is outside the fixed slice bound {} ({})",
                                index, len, obj_ty
                            ),
                            type_name: format!(
                                "use an index in 0..{} that a guard or contract proves, or pass a runtime Slice<T>",
                                len
                            ),
                        });
                    }
                }
            }
            let (idx_ty, idx_prov) = infer_expression(index, ctx)?;
            // 2026-08-07 (Phase 7): a Bool-vector index is a MASK —
            // `data[mask]` selects the bytes at the true positions, so the
            // result is the byte-buffer container kind (Data), not the scalar
            // element type. Categories resolve via the universe (rule 18).
            // A mask is a Bool vector (`Bool[N]`) or a Bool list literal
            // (`[true, false, …]`, typed Applied("List", [Bool])).
            let idx_is_bool_vector = {
                let elem = match &idx_ty {
                    Type::Vector(inner, _) => Some(inner.as_ref()),
                    Type::Applied(_, args) => args.first(),
                    _ => None,
                };
                elem.map_or(false, |e| {
                    crate::type_universe::operators::protocol_category(ctx.universe, e).as_deref()
                        == Some("Bool")
                })
            };
            if idx_is_bool_vector {
                let obj_is_byte_buffer = matches!(obj_ty, Type::Bits(_))
                    || crate::type_universe::operators::protocol_category(ctx.universe, &obj_ty)
                        .as_deref()
                        == Some("Blob")
                    || crate::type_universe::operators::protocol_category(ctx.universe, &obj_ty)
                        .as_deref()
                        == Some("String");
                if obj_is_byte_buffer {
                    return Ok((
                        Type::blob(),
                        Provenance::Index {
                            base: Box::new(obj_prov),
                            index: Box::new(idx_prov),
                        },
                    ));
                }
                // A typed vector field (Int/Bool — i64-slot %State arrays;
                // Float — native `[N x float]`) or a heap List masks into a
                // heap List of its element type.
                let i64_slot_elem = match &obj_ty {
                    Type::Vector(inner, _) => Some(inner.as_ref()),
                    Type::Applied(n, args) if n == "List" => args.first(),
                    _ => None,
                };
                if let Some(elem) = i64_slot_elem {
                    let cat =
                        crate::type_universe::operators::protocol_category(ctx.universe, elem);
                    if cat.as_deref() == Some("Int")
                        || cat.as_deref() == Some("Bool")
                        || cat.as_deref() == Some("Float")
                    {
                        return Ok((
                            Type::Applied("List".into(), vec![elem.clone()]),
                            Provenance::Index {
                                base: Box::new(obj_prov),
                                index: Box::new(idx_prov),
                            },
                        ));
                    }
                }
                // A Boolean mask selects elements — only byte-buffer or
                // i64-slot vector containers accept it. Anything else is a
                // hard type error (not a silent element-type fallback).
                return Err(TypeError::InvalidOperation {
                    operation: "mask index with a Boolean vector".into(),
                    type_name: format!("{}", obj_ty),
                });
            }
            let elem_ty = match &obj_ty {
                // 2026-08-07 (Phase 7): a multi-dim vector indexed once yields
                // a ROW (the remaining dims) — `data[row]` is Vector(T, [N]);
                // only the LAST index yields the element type.
                Type::Vector(inner, dims) if dims.len() > 1 => {
                    Type::Vector(Box::new((**inner).clone()), dims[1..].to_vec())
                }
                Type::Vector(inner, _) => (**inner).clone(),
                Type::Ptr(inner) | Type::PtrConst(inner) => (**inner).clone(),
                Type::Slice { element, .. } => (**element).clone(),
                Type::Custom(n) if n == "String" => Type::int(),
                // 2026-08-04 (compiler-in-Briev): indexing a generic returns
                // its element type param — `List<String>[i]` is String, not
                // Int. General (any generic's first type param is its
                // element), so no type-name matching.
                Type::Applied(_, args) if !args.is_empty() => args[0].clone(),
                // 2026-09-23 (E11 companion): indexing the pin marker yields
                // a pin — `u2.gpio[0]` (base field resolves to Pin, Index
                // selects the element). Same compiler-known marker the Part
                // C field resolution produces (`r1.a` → Pin).
                Type::Custom(n) if n == "Pin" => Type::Custom("Pin".to_string()),
                _ => Type::int(),
            };
            // 2026-08-18 (Phase D): indexing an OBJ consults its `op At`
            // member (tier 2) — promote a sealed error so `piggy[0]` fails at
            // compile time (never the generic-first-arg fallback for a sealed
            // jar).
            promote_op_member_error(ctx, &obj_ty, "At")?;
            Ok((
                elem_ty,
                Provenance::Index {
                    base: Box::new(obj_prov),
                    index: Box::new(idx_prov),
                },
            ))
        }
        Expr::Cast(expr, target_ty) => {
            let (src_ty, prov) = infer_expression(expr, ctx)?;
            // 2026-08-05 (Phase 5): one written `as` traverses at most one
            // cross-protocol edge (SPEC §8.7).
            validate_cast_protocol_crossing(ctx, &src_ty, target_ty)?;
            // 2026-07-26: Vector-to-Vector view cast validation.
            if let (Type::Vector(src_inner, src_dims), Type::Vector(tgt_inner, tgt_dims)) =
                (&src_ty, target_ty)
            {
                if src_inner != tgt_inner || src_dims != tgt_dims {
                    let src_bytes = type_byte_size(&src_ty);
                    let tgt_bytes = type_byte_size(target_ty);
                    if src_bytes != tgt_bytes {
                        return Err(TypeError::TypeMismatch {
                            expected: format!("array of {} bytes", tgt_bytes),
                            found: format!("{} ({} bytes)", src_ty, src_bytes),
                            context: "view cast: source and target byte sizes must match"
                                .to_string(),
                        });
                    }
                }
            }
            Ok((target_ty.clone(), prov))
        }
        Expr::IsType(expr, _ty) => {
            let (_, prov) = infer_expression(expr, ctx)?;
            Ok((Type::bool_(), prov))
        }
        Expr::Within(expr, scope) => {
            let (_, _) = infer_expression(scope, ctx)?;
            infer_expression(expr, ctx)
        }
        // 2026-07-31: Struct literal — `TypeName { field: e, ... }` resolves
        // to the struct type and validates the fields against its slots.
        Expr::StructLiteral {
            type_name,
            fields,
            specs: _,
        } => {
            // 2026-08-01 (D3): a struct literal for a GENERIC type infers as
            // the Applied form with the type params as placeholders
            // (`HashMapEntry { key, val }` in a HashMap<K, V> member →
            // `HashMapEntry<K, V>`), so it matches a member's param type.
            let ty = match ctx.type_params.get(type_name) {
                Some(params) if !params.is_empty() => Type::Applied(
                    type_name.clone(),
                    params.iter().map(|p| Type::Custom(p.clone())).collect(),
                ),
                _ => Type::Custom(type_name.clone()),
            };
            let slots = ctx.type_slots.get(type_name).cloned().unwrap_or_default();
            // 2026-08-01 (D3): a generic struct literal (`ListBuffer<Int> { ... }`)
            // — the slot types reference type params (data: Ptr<T>). The strict
            // field check is deferred to the let-level declared-type coercion
            // (the concrete T→Int substitution); here we only validate the
            // field names exist. Collect the struct's type-param names.
            let type_param_names: Vec<String> =
                ctx.type_params.get(type_name).cloned().unwrap_or_default();
            let contains_type_param = |t: &Type| {
                fn walk(t: &Type, params: &[String]) -> bool {
                    match t {
                        Type::Custom(n) => params.iter().any(|p| p == n),
                        Type::Ptr(i) | Type::PtrConst(i) => walk(i, params),
                        Type::Slice { element, .. } => walk(element, params),
                        Type::Vector(i, _) => walk(i, params),
                        Type::Applied(_, args) => args.iter().any(|a| walk(a, params)),
                        Type::Tuple(elems) => elems.iter().any(|e| walk(e, params)),
                        _ => false,
                    }
                }
                walk(t, &type_param_names)
            };
            let mut resolved = Vec::new();
            for (fname, fval) in fields {
                let fty = slots
                    .iter()
                    .find(|s| s.name == *fname)
                    .map(|s| s.ty.clone());
                let vty = infer_type_only(fval, ctx)?;
                if let Some(ft) = &fty {
                    if vty != *ft && !contains_type_param(ft) {
                        let coercible = try_coerce_via_parse(fval, &vty, ft, ctx);
                        if !coercible {
                            return Err(TypeError::TypeMismatch {
                                expected: format!("{}", ft),
                                found: format!("{}", vty),
                                context: format!(
                                    "field '{}' of struct literal '{}'",
                                    fname, type_name
                                ),
                            });
                        }
                    }
                }
                resolved.push(());
            }
            let _ = resolved;
            Ok((ty, Provenance::Unknown))
        }
        Expr::DerivationBlock(_) => Ok((Type::void(), Provenance::Unknown)),
        // 2026-07-17: Address-of: &expr returns a Ptr to the inner type.
        // Provenance carries through so the backend can distinguish
        // mutable state borrows from immutable local borrows.
        // 2026-07-18: Const inference — &local_var returns Ptr<const T>
        // (read-only), while &state_field returns Ptr<T> (mutable).
        Expr::AddrOf(inner) => {
            let (inner_ty, inner_prov) = infer_expression(inner, ctx)?;
            if !is_addressable_place(inner, ctx) {
                return Err(TypeError::InvalidOperation {
                    operation: "cannot take the address of a temporary value".into(),
                    type_name: format!(
                        "{} is not an addressable place; bind it to a local/state field first, or index an array, slice, or pointer",
                        inner_ty
                    ),
                });
            }
            // Reborrow `&*p` keeps p's constness: `Ptr<T>` stays mutable and
            // `Ptr<const T>` stays read-only. Without this, an address-of a
            // const deref would manufacture a mutable pointer.
            if let Expr::Deref(ptr) = inner.as_ref() {
                let ptr_ty = infer_type_only(ptr, ctx)?;
                let reborrow = match ptr_ty {
                    Type::PtrConst(_) => Type::ptr_const(inner_ty.clone()),
                    Type::Ptr(_) => Type::ptr(inner_ty.clone()),
                    _ => Type::ptr(inner_ty.clone()),
                };
                return Ok((reborrow, inner_prov));
            }
            // 2026-12-18 (#274): address-of an ARRAY yields a length-bearing
            // Slice<T> (the structural `{ ptr, i64 }` value); an element
            // address `&arr[i]` yields Ptr<T>. Scalar address-of keeps the
            // existing Ptr<T>/Ptr<const T> mutability inference.
            if let Type::Vector(element, dims) = &inner_ty {
                if !dims.is_empty() && !matches!(inner.as_ref(), Expr::Index(_, _)) {
                    let len = dims.first().and_then(|d| d.known_extent());
                    let elem = if dims.len() > 1 {
                        Type::Vector(element.clone(), dims[1..].to_vec())
                    } else {
                        (**element).clone()
                    };
                    return Ok((
                        Type::Slice {
                            element: Box::new(elem),
                            len,
                        },
                        inner_prov,
                    ));
                }
            }
            let ptr_ty = if matches!(inner.as_ref(), Expr::Index(_, _)) {
                if addr_of_index_is_const(inner, ctx) {
                    Type::ptr_const(inner_ty)
                } else {
                    Type::ptr(inner_ty)
                }
            } else if let Expr::Identifier(name) = inner.as_ref() {
                if ctx.is_mutable_location(name) {
                    Type::ptr(inner_ty)
                } else {
                    Type::ptr_const(inner_ty)
                }
            } else {
                // 2026-07-18: Compound expressions (Field, Index) on state
                // are still mutable — fall back to Ptr<T>.
                Type::ptr(inner_ty)
            };
            Ok((ptr_ty, inner_prov))
        }
        // 2026-08-01 (Phase 3): a consumed operand is read-then-destroyed.
        // Only a mutable lvalue (a variable, state field, or collection) can
        // be consumed — a literal/constant is a compile error — and consuming
        // marks the local dead (use-after-move is caught by the Identifier arm).
        Expr::Consume(inner) => {
            match inner.as_ref() {
                Expr::Decimal(_)
                | Expr::TaggedLiteral(_, _)
                | Expr::Float(_)
                | Expr::Bool(_)
                | Expr::Char(_)
                | Expr::Quoted(_)
                | Expr::TaggedQuotedLiteral(_, _) => {
                    return Err(TypeError::InvalidOperation {
                        operation: "cannot consume a constant".into(),
                        type_name: format!("{}", inner),
                    });
                }
                Expr::Identifier(name) => {
                    if !ctx.is_mutable_location(name) {
                        return Err(TypeError::InvalidOperation {
                            operation: "cannot consume a constant".into(),
                            type_name: name.clone(),
                        });
                    }
                    if ctx.consumed_locals.contains(name) {
                        return Err(TypeError::InvalidOperation {
                            operation: "consume of an already-consumed value".into(),
                            type_name: name.clone(),
                        });
                    }
                    // Infer the inner value FIRST (it must not already be
                    // consumed), then mark the local dead.
                    let ty = infer_expression(inner, ctx)?;
                    ctx.consumed_locals.insert(name.clone());
                    return Ok(ty);
                }
                _ => {}
            }
            infer_expression(inner, ctx)
        }
        // 2026-07-15: Dereference: *ptr returns the pointee type (strip outer Ptr).
        Expr::Deref(inner) => {
            let (inner_ty, inner_prov) = infer_expression(inner, ctx)?;
            match inner_ty {
                Type::Ptr(pointee) | Type::PtrConst(pointee) => {
                    Ok(((*pointee).clone(), Provenance::Deref(Box::new(inner_prov))))
                }
                _ => Err(TypeError::InvalidOperation {
                    operation: format!("cannot dereference non-pointer type '{}'", inner_ty),
                    type_name: inner_ty.to_string(),
                }),
            }
        }
        // 2026-08-09 (Phase 10): `await task` — the handle's type IS the
        // task's result type (a task spawn's handle carries the defn's return
        // type, SPEC §12.2); await reads it. The handle's consumption (a later
        // use errors) is enforced by the ownership analysis.
        Expr::Await(inner) => {
            let (ty, prov) = infer_expression(inner, ctx)?;
            // 2026-08-22 (Phase 8): await consumes a task handle — only a
            // Task<R> admits it, and it yields R.
            match ty {
                Type::Task(ret) => Ok((*ret, prov)),
                other => Err(TypeError::InvalidOperation {
                    operation: "await".into(),
                    type_name: format!(
                        "await consumes a `spawn fn()` handle (Task<…>), found {}",
                        other
                    ),
                }),
            }
        }
        // 2026-07-31: the frame accessor — x::Length / x::Size (see resolve_reflect).
        Expr::Reflect(recv, target, kind) => {
            // 2026-08-09 (Phase 12, SPEC §19.3): `feature::Available` — a
            // compile-time descriptor Bool for an `optional frgn`. Only an
            // optional frgn name admits it (non-optional frgns are always
            // available; the reflect on a non-frgn value is an error).
            if target == "Available" {
                let is_optional_frgn = match recv.as_ref() {
                    Expr::Identifier(n) => ctx.optional_frgns.contains(n),
                    _ => false,
                };
                if !is_optional_frgn {
                    return Err(TypeError::InvalidOperation {
                        operation: "frame property '::Available'".into(),
                        type_name: format!(
                            "`::Available` is valid only on an `optional frgn` name"
                        ),
                    });
                }
                return Ok((Type::bool_(), Provenance::Unknown));
            }
            // 2026-08-14 (boundary plan): `value::Element` — the ELEMENT type
            // of an iterable receiver as a frozen descriptor (SPEC §17.2:1430-1433).
            // Compile-time only, single-source proof form: the element type IS
            // the read op's return (`op At` Tier 2 / `op Current` Tier 1) or the
            // frozen `String` → `Char` protocol fact — never a second derivation
            // that could drift. The expression type is Int (the folded category
            // code, exactly like `::Type`); the VALUE is folded at codegen.
            if target == "Element" {
                let (recv_ty, recv_prov) = infer_expression(recv, ctx)?;
                if resolve_element_type(ctx, &recv_ty).is_none() {
                    return Err(TypeError::InvalidOperation {
                        operation: "frame property '::Element'".into(),
                        type_name: format!(
                            "`::Element` is valid only on an iterable receiver (a Tier-2/1 \
                             collection or a String operand); `{recv_ty}` has no element type"
                        ),
                    });
                }
                return Ok((Type::int(), recv_prov));
            }
            let (recv_ty, recv_prov) = infer_expression(recv, ctx)?;
            let result_ty = resolve_reflect(&recv_ty, target, *kind, ctx)?;
            // 2026-11-22 (wave-10): a stored header read is NON-NEGATIVE by
            // construction (SPEC §17.1 — the [len] prefix, the element count).
            // Recording it as a fact lets `(text::Length) / 4 >= 0` discharge
            // without an assertion at every call site, the same way
            // `initializer_fact` lets a `let` carry its sign. Length/Ptr/Ready
            // only — the folded type facts (Size/Bytes/Type/Element) are
            // compile-time and never become runtime facts here.
            if matches!(target.as_str(), "Length" | "Ptr" | "Ready") {
                if let Expr::Identifier(v) = recv.as_ref() {
                    ctx.known_facts.push(Expr::BinaryOp(
                        crate::ast::BinaryOpKind::Ge,
                        Box::new(Expr::Reflect(
                            Box::new(Expr::Identifier(v.clone())),
                            target.clone(),
                            *kind,
                        )),
                        Box::new(Expr::Decimal(0)),
                    ));
                }
            }
            Ok((result_ty, recv_prov))
        }
        // 2026-07-31: Method call: a.m(args) — resolves the member on the
        // receiver's obj type, binds the receiver as the implicit `self`, and
        // validates the args against the member's (type-arg-substituted)
        // parameter list.
        Expr::MethodCall(recv, name, args, _) => {
            let (recv_ty, _) = infer_expression(recv, ctx)?;
            let result_ty = resolve_method_call(expr, (recv, &recv_ty), name, args, ctx)?;
            Ok((result_ty, Provenance::Unknown))
        }
        Expr::FormattingAnnotation(_) => Ok((Type::void(), Provenance::Unknown)),
        Expr::Match(expr, arms) => infer_match(expr, arms, ctx).map(|ty| (ty, Provenance::Unknown)),
        // 2026-07-19: Plugin-intercept calls are resolved by Front or Mid
        // stage plugins. `brievc check` does not run plugins, so known
        // env-variable intercepts are typed here (they desugar to stdlib
        // `get_env`/`get_env_int` calls in the build path).
        // 2026-08-01: Phase 1 of the plugin-macro rework — only lowercase
        // macro names are recognized. PascalCase legacy names (`PrintLn!`,
        // `GetEnvInt!`, ...) are rejected with a rename hint.
        Expr::PluginIntercept {
            name,
            args,
            receiver,
            ..
        } => {
            // 2026-09-16 (Bug A): a chained plugin call's receiver is a real
            // expression — infer it so an undefined receiver is caught (it is
            // passed to the plugin as the first argument at runtime).
            if let Some(recv) = receiver {
                infer_type_only(recv, ctx)?;
            }
            for a in args {
                infer_type_only(a, ctx)?;
            }
            match name.as_str() {
                "get_env_int" => Ok((Type::int(), Provenance::Unknown)),
                "get_env" | "get_env_or_default" => Ok((Type::string(), Provenance::Unknown)),
                "print" | "println" => Ok((Type::void(), Provenance::Unknown)),
                "PrintLn" | "Print" => Err(TypeError::InvalidOperation {
                    operation: format!("plugin-intercept '{}!'", name),
                    type_name: "the lowercase macros 'println!' and 'print!' replaced 'PrintLn!' and 'Print!' — rename the call site".into(),
                }),
                "GetEnvInt" | "GetEnv" | "GetEnvOrDefault" => Err(TypeError::InvalidOperation {
                    operation: format!("plugin-intercept '{}!'", name),
                    type_name: "the lowercase macros 'get_env_int!', 'get_env!', and 'get_env_or_default!' replaced the PascalCase names — rename the call site".into(),
                }),
                _ => Err(TypeError::InvalidOperation {
                    operation: format!("plugin-intercept '{}!'", name),
                    type_name: format!(
                        "'{}' is not a compile-time macro/composite — either the \
                         expansion pass missed this call position (expression \
                         position or a runtime `defn` body), or '{}' is an \
                         ordinary function — call it as `{}(...)` without the `!`",
                        name, name, name
                    ),
                }),
            }
        }
        Expr::Exists(name) => Err(TypeError::InvalidOperation {
            operation: format!("compile-time existence check '{}'", name),
            type_name: "Existence checks resolve during macro evaluation, not type inference"
                .into(),
        }),
        Expr::Slice {
            array,
            start,
            end,
            stride,
        } => {
            let elem_ty = infer_type_only(array, ctx)?;
            if let Some(e) = start.as_deref() {
                infer_type_only(e, ctx)?;
            }
            if let Some(e) = end.as_deref() {
                infer_type_only(e, ctx)?;
            }
            if let Some(e) = stride.as_deref() {
                infer_type_only(e, ctx)?;
            }
            // 2026-08-22 (Phase 6b): a slice of a VECTOR lowers to a heap
            // List of the elements (range gather + tier box) — the old
            // same-shape-array claim made `let c: Int[8] = data[...]`
            // typecheck and then store an i64 handle into an [8 x i64]
            // column (invalid IR). Slices are Lists; whole fixed-size
            // array values stay a future feature.
            if let Type::Vector(inner, _) = elem_ty {
                return Ok((
                    Type::Applied("List".into(), vec![(*inner).clone()]),
                    Provenance::Unknown,
                ));
            }
            Ok((elem_ty, Provenance::Unknown))
        }
        // 2026-08-07 (Phase 7): an iterable integer range — `start..end`
        // / `start..=end`. Consumed by `foreach` (SPEC §11.4).
        Expr::Range {
            start,
            end,
            inclusive: _,
        } => {
            infer_type_only(start, ctx)?;
            infer_type_only(end, ctx)?;
            Ok((
                Type::Applied("Range".into(), vec![Type::int()]),
                Provenance::Unknown,
            ))
        }
        // 2026-08-07 (object instance pools): `spawn Obj(args)` creates an
        // obj instance + returns a handle of the instance type. The type
        // args come from a `let h: Obj<...> = spawn ...` annotation.
        Expr::Spawn {
            type_name, args, ..
        } => {
            for a in args {
                infer_type_only(a, ctx)?;
            }
            // 2026-08-09 (Phase 10): `spawn defn(args)` is a TASK spawn —
            // its handle carries the defn's return type (SPEC §12.2); an
            // obj spawn keeps the obj's Custom type.
            if let Some(ty) = ctx.fn_return_types.get(type_name) {
                // 2026-08-22 (Phase 8, SPEC §12.2): a callable spawn yields
                // a LINEAR handle Task<R> — await unwraps R; the handle
                // must be consumed exactly once (task_linear pass).
                Ok((Type::Task(Box::new(ty.clone())), Provenance::Unknown))
            } else {
                Ok((Type::Custom(type_name.clone()), Provenance::Unknown))
            }
        }
        Expr::UnitLiteral { .. } => Ok((Type::float(), Provenance::Unknown)),
    }
}

/// 2026-08-16 (hashmap redesign): does a type declare the collection op
/// surface — `op Count`/`op Iter`/`op Init`/`op InitEmpty`/`op InsertAt` as
/// operator members? A hand-written `obj HashMap<K,V>` declares them, making
/// it a collection VALUE (literal construction opt-in) without the `coll`
/// keyword. Op-driven; never name-based.
fn declares_collection_ops(ctx: &TypecheckContext, type_name: &str) -> bool {
    ctx.type_members.get(type_name).map_or(false, |members| {
        members.iter().any(|m| match m {
            crate::ast::top::TopLevel::TypeDefOperator(d) => {
                matches!(
                    d.name.as_str(),
                    "Count" | "Iter" | "Init" | "InitEmpty" | "InsertAt"
                )
            }
            _ => false,
        })
    })
}

/// 2026-08-16 (hashmap redesign): is a `[...]` list literal accepted for the
/// TARGET type? `List` and any `coll` type always; a hand-written obj
/// declaring the collection op surface opts in. A FIXED `coll struct` (`T[N]`)
/// bounds the literal — an over-length literal is rejected.
/// 2026-08-25 (Plan 3.6): a fixed single-dimension vector target admits a
/// list literal when the count EXACTLY matches the declared dimension and
/// every element checks against the element type. Resolved named/formula
/// extents are concrete and admit; unresolved generic placeholders do not.
fn check_vector_literal(
    inner: &Type,
    dims: &[Dimension],
    elems: &[Expr],
    ctx: &mut TypecheckContext,
) -> Result<bool, TypeError> {
    let Some(dim) = dims.first() else {
        return Ok(false);
    };
    if dims.len() != 1 {
        return Ok(false);
    }
    let n = match dim {
        // `Int[4]` is Anonymous(4); a resolved named/formula extent is
        // concrete, while a generic placeholder is not.
        Dimension::Anonymous(c) => *c as i64,
        other => match other.known_extent() {
            Some(c) => c as i64,
            None => return Ok(false),
        },
    };
    if elems.len() as i64 != n {
        return Ok(false);
    }
    for e in elems {
        let t = infer_type_only(e, ctx)?;
        if !types_compatible(inner, &t, ctx) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn list_literal_accepted_by(target_ty: &Type, elems: &[Expr], ctx: &TypecheckContext) -> bool {
    let target_base = match target_ty {
        Type::Custom(n) => Some(n.as_str()),
        Type::Applied(n, _) => Some(n.as_str()),
        _ => None,
    };
    let Some(n) = target_base else {
        return false;
    };
    if !(n == "List" || ctx.coll_types.contains(n) || declares_collection_ops(ctx, n)) {
        return false;
    }
    if n == "List" {
        return true;
    }
    // A FIXED `coll struct` (`T[N]` sequence member) bounds the literal —
    // `[1,2,3]` for `Int[2]` must be rejected. A GENERIC `coll struct
    // Fixed<T, N>` substitutes the const-generic dimension from the APPLIED
    // args (the generic base's `T[N]` holds `Named("N",0)`).
    let args: &[Type] = match target_ty {
        Type::Applied(_, a) => a,
        _ => &[],
    };
    let fixed_n = ctx.type_slots.get(n).and_then(|slots| {
        slots.iter().find_map(|s| match &s.ty {
            Type::Vector(_, dims) => dims.first().and_then(|d| match d {
                crate::ast::Dimension::Anonymous(c) => Some(*c as i64),
                crate::ast::Dimension::Named(_, c) | crate::ast::Dimension::Expression(_, c)
                    if *c > 0 =>
                {
                    Some(*c as i64)
                }
                crate::ast::Dimension::Named(nm, _) => {
                    let params = ctx.type_params.get(n).cloned().unwrap_or_default();
                    params
                        .iter()
                        .position(|p| p == nm)
                        .and_then(|i| args.get(i))
                        .and_then(|a| match a {
                            Type::Number(sz) => Some(*sz),
                            _ => None,
                        })
                }
                _ => None,
            }),
            _ => None,
        })
    });
    if let Some(n_max) = fixed_n {
        if (elems.len() as i64) > n_max {
            return false;
        }
    }
    true
}

/// 2026-07-20: Try to coerce a value from its inferred type to a target type
/// via Parse ops. Returns true if the value can be accepted via Parse.
/// Only works for literal expressions (Decimal, Quoted, Identifier).
/// 2026-07-27: Handles TaggedLiteral (suffix/prefix discriminators) and
/// TaggedQuotedLiteral (prefix-tagged strings like sql"...").
fn try_coerce_via_parse(
    expr: &Expr,
    arg_ty: &Type,
    target_ty: &Type,
    ctx: &TypecheckContext,
) -> bool {
    // 2026-08-11 (housekeeping 1b fix): an EMPTY list literal `[]` carries no
    // element to infer — the typechecker defaults it to List<Int>. On
    // assignment to a `List<T>` target it must coerce: an empty list is valid
    // for every element type. (The Parse-op machinery below has no form for a
    // bare `[]`.)
    if let Expr::List(elems) = expr {
        // 2026-08-15 (coll plan): any `coll` type accepts a list literal
        // (`[]` or `[1,2,3]`) — the compiler scaffolds `op InitEmpty`/
        // `op Init`+`op InsertAt`, so the literal constructs through the
        // collection's own ops. `List` stays a built-in accepted target for
        // compatibility. Matches both the Custom (`MyQueue`) and Applied
        // (`List<Int>`) target forms. 2026-08-16 (hashmap redesign): a
        // hand-written obj declaring the collection op surface accepts too
        // (opt-in literal construction).
        if list_literal_accepted_by(target_ty, elems, ctx) {
            return true;
        }
        if elems.is_empty() {
            return false;
        }
    }
    let target_name = match target_ty {
        Type::Custom(n) => n.as_str(),
        // 2026-07-31 (Phase 2): Applied types use their base name for op
        // lookup (`RingBuffer<Int>` → `RingBuffer`).
        Type::Applied(n, _) => n.as_str(),
        _ => return false,
    };
    let (form, discriminator) = match expr {
        Expr::Decimal(_) => ("Decimal", None),
        Expr::Float(_) => ("Decimal", None),
        Expr::TaggedLiteral(_, tag) => ("Decimal", Some(tag.as_str())),
        Expr::Quoted(_) => ("Quoted", None),
        Expr::TaggedQuotedLiteral(_, prefix) => ("Quoted", Some(prefix.as_str())),
        Expr::Identifier(_) => ("Bare", None),
        // 2026-08-01: `-3.25` is `Neg(Float)` — a negative numeric literal, so
        // it is a "Decimal" form and can coerce (e.g. to Float64) like a
        // positive literal. Without this, `let d: Float64 = -3.25` errored.
        Expr::UnaryOp(crate::ast::UnaryOpKind::Neg, inner) => match inner.as_ref() {
            Expr::Float(_) | Expr::Decimal(_) | Expr::TaggedLiteral(_, _) => ("Decimal", None),
            _ => return false,
        },
        Expr::UnitLiteral { value, .. } => {
            return try_coerce_via_parse(&Expr::Float(*value), target_ty, arg_ty, ctx);
        }
        // 2026-08-17: a COMPUTED numeric seed — `let m: HashMap<Int,Int> =
        // 2 * N` — is a legitimate `op Init` construction value (the seed is
        // the Init param, not a literal). A binary/other operator is
        // non-literal, so it can only coerce for a type whose construction
        // surface takes a numeric seed; handled below via the numeric check.
        _ => {
            // A non-literal, non-list expression: only accepted when the
            // target's construction surface is numeric-seeded (checked below).
            return construction_accepts_numeric(target_ty, arg_ty, ctx);
        }
    };
    // 2026-07-31 (Phase 2): `op Init: init(#Lh, #Rh)` / a registered Parse op
    // authorizes `let t: T = v` construction (the collection stdlib pattern).
    if ctx
        .find_parse_op(target_name, form, discriminator)
        .is_some()
    {
        return true;
    }
    if type_has_init_op(target_name, ctx) {
        return true;
    }
    // 2026-07-31 (Phase 2): Numeric-protocol members construct from numeric
    // literals even without an explicit Parse op (`let v: MyNum = 0` where
    // `type MyNum : Int`). A type is numeric if it carries Cast.Int,
    // Cast.UInt, or Cast.Float.
    if matches!(form, "Decimal") {
        // 2026-09-02 (plan fundamental-parent-membership): a FLOAT literal
        // constructing a FLOAT-category target narrows by width — admit
        // only when the value round-trips through the target width exactly
        // (`let acc: Float16 = 0.0;` yes, `3.14159` no). This is the LIVE
        // admission path for typedef literals (no Parse/Init op declared):
        // without the gate the precision contract was unenforced — every
        // f32 literal slipped through. Int literals keep the existing
        // behavior (Int8-style sizing gates at the Constrained arm).
        if !float_literal_admissible(target_ty, expr, ctx) {
            return false;
        }
        if construction_accepts_numeric(target_ty, arg_ty, ctx) {
            return true;
        }
    }
    false
}

/// The float-literal width gate for numeric construction — true when the
/// expression may construct the target. Non-float literals pass untouched;
/// a FLOAT literal constructs a FLOAT-category target only when it
/// round-trips through the target width exactly. 2026-09-02 (plan
/// fundamental-parent-membership); extracted from try_coerce_via_parse to
/// keep its complexity at the house bound.
fn float_literal_admissible(target_ty: &Type, expr: &Expr, ctx: &TypecheckContext) -> bool {
    let Some(f) = float_literal_expr(expr) else {
        return true;
    };
    if !ctx.operand_implements_protocol(target_ty, "Float") {
        return true;
    }
    float_literal_fits(target_ty, f, ctx.universe, &ctx.type_max_bits)
}

/// 2026-11-22 (issue #153): a Float-CATEGORY value admitted where a
/// Float-category type is declared. The variants (`Float`, `Float64`,
/// `Float16`, ...) are representations of one numeric domain — the casting
/// graph converts between them with a width lane — so a defn declared
/// `-> Float64` must accept a value the operator rules typed at the category
/// base. Refusing here forced every wide carrier to round itself at the
/// source, which is how a binary64 parse ended up returning binary32 digits.
/// A float LITERAL still passes the precision gate: a narrow declared width
/// demands exact round-tripping, exactly as at a construction site.
fn float_variant_admissible(
    declared: &Type,
    value: &Type,
    expr: &Expr,
    ctx: &TypecheckContext,
) -> bool {
    if !ctx.operand_implements_protocol(declared, "Float")
        || !ctx.operand_implements_protocol(value, "Float")
    {
        return false;
    }
    float_literal_admissible(declared, expr, ctx)
}

/// The float literal carried by a numeric literal expression — `Expr::Float`
/// directly, or the negated inner of `-3.25` (sign does not affect width
/// exactness; the magnitude decides). 2026-09-02 (plan
/// fundamental-parent-membership): lets the construction-path width gate
/// see the value it is admitting.
fn float_literal_expr(e: &Expr) -> Option<&Expr> {
    match e {
        Expr::Float(_) => Some(e),
        Expr::UnaryOp(crate::ast::UnaryOpKind::Neg, inner) => match inner.as_ref() {
            Expr::Float(_) => Some(inner.as_ref()),
            _ => None,
        },
        _ => None,
    }
}

/// 2026-08-17: does the target type's construction surface accept a NUMERIC
/// seed (type is numeric / has a Decimal Parse op / has `op Init`) AND is the
/// inferred seed type itself numeric (Int/Float/etc.)? True ⇒ an expression
/// like `2 * N` (a computed capacity seed) can construct the type.
fn construction_accepts_numeric(target_ty: &Type, arg_ty: &Type, ctx: &TypecheckContext) -> bool {
    if *arg_ty != Type::int() && *arg_ty != Type::float() {
        // A non-numeric inferred seed cannot be a numeric-capacity seed.
        return false;
    }
    // 2026-08-17: numeric-ness via the canonical canonical protocol-membership
    // helper (`operand_implements_protocol`) — FUNDAMENTALS first (the `Cast.*`
    // universe property, e.g. `Int` → `Cast.Int`), then the `declared_protocol_of`
    // fallback for a custom `type MyNum : Int`. Never hand-match the hashword
    // string directly (hashwords were replaced by the casting graph / fundamentals).
    if ctx.operand_implements_protocol(target_ty, "Int")
        || ctx.operand_implements_protocol(target_ty, "UInt")
        || ctx.operand_implements_protocol(target_ty, "Float")
    {
        return true;
    }
    match target_ty {
        Type::Custom(n) | Type::Applied(n, _) => {
            // A Decimal Parse op or `op Init` is a numeric-seeded construction.
            if ctx.find_parse_op(n, "Decimal", None).is_some() {
                return true;
            }
            type_has_init_op(n, ctx)
        }
        _ => false,
    }
}

/// 2026-08-17: does the type (by its base name) declare an `op Init`?
/// `op Init: init(#Lh, #Rh)` is the construction surface that authorizes
/// `let t: T = v` (the collection stdlib pattern). Shared by
/// `try_coerce_via_parse` and `construction_accepts_numeric` (DRY).
fn type_has_init_op(target_name: &str, ctx: &TypecheckContext) -> bool {
    ctx.regular_bindings
        .get(target_name)
        .map_or(false, |b| b.iter().any(|op| op.name == "Init"))
}

/// 2026-07-18: Convenience wrapper — infer type without provenance.
pub fn infer_type_only(expr: &Expr, ctx: &mut TypecheckContext) -> Result<Type, TypeError> {
    infer_expression(expr, ctx).map(|(ty, _)| ty)
}

/// Read-only provenance of `&base[i]`: a const pointer or an immutable init
/// propagates through indexing. A local array is mutable storage, so its
/// element address is a mutable `Ptr<T>` (and the alias checker owns
/// exclusivity). This is deliberately structural and not type-name based.
fn addr_of_index_is_const(inner: &Expr, ctx: &TypecheckContext<'_>) -> bool {
    let mut cur = inner;
    loop {
        match cur {
            Expr::Index(base, _) | Expr::Field(base, _) => cur = base.as_ref(),
            Expr::Identifier(name) => {
                if ctx.init_names.contains(name) {
                    return true;
                }
                return matches!(ctx.bindings.get(name), Some(Type::PtrConst(_)));
            }
            _ => return false,
        }
    }
}

/// Whether `&expr` has storage whose lifetime the surrounding place owns.
/// Literals, arithmetic, and calls returning a value are temporaries. A
/// pointer/slice-returning call may be indexed or dereferenced, because the
/// resulting element lives in the returned storage rather than in the call
/// frame.
fn is_addressable_place(expr: &Expr, ctx: &mut TypecheckContext<'_>) -> bool {
    match expr {
        Expr::Identifier(_) | Expr::Deref(_) => true,
        Expr::Index(base, _) => {
            is_addressable_place(base, ctx)
                || matches!(
                    infer_type_only(base, ctx),
                    Ok(Type::Ptr(_) | Type::PtrConst(_) | Type::Slice { .. })
                )
        }
        Expr::Field(base, name) => {
            if matches!(name.as_str(), "data" | "len")
                && matches!(infer_type_only(base, ctx), Ok(Type::Slice { .. }))
            {
                return false;
            }
            is_addressable_place(base, ctx)
                || matches!(
                    infer_type_only(base, ctx),
                    Ok(Type::Ptr(_) | Type::PtrConst(_))
                )
        }
        _ => false,
    }
}

/// Infer an argument, letting a declared parameter type steer the inference.
///
/// Enum-variant construction is the case that needs it: `Ok(7)` alone has a free
/// error type, so comparing it to `Result<Int, String>` fails unless the expected
/// type is handed in. Every other expression is inferred as before.
fn infer_argument(
    arg: &Expr,
    expected: Option<&Type>,
    ctx: &mut TypecheckContext,
) -> Result<Type, TypeError> {
    if let (Expr::Call(name, args, _), Some(expected)) = (arg, expected) {
        if let Some(enum_name) = ctx.variant_defs.get(name).cloned() {
            if !ctx.has_function(name) {
                let bare = name.rsplit("::").next().unwrap_or(name).to_string();
                return infer_variant_construction(&enum_name, &bare, args, Some(expected), ctx);
            }
        }
    }
    infer_type_only(arg, ctx)
}

/// Infer the type of a function/intrinsic call.
fn infer_call(name: &str, args: &[Expr], ctx: &mut TypecheckContext) -> Result<Type, TypeError> {
    // 2026-08-23 (enum-construction plan): a call naming a declared ENUM
    // VARIANT constructs an enum value. Payload types bind the enum's
    // leading type params positionally; the rest unify against the
    // contextual expected type (nearly all sites return a fully-known
    // Result/Option). User functions shadow variants — this check runs
    // AFTER defined-fn resolution in the caller.
    if let Some(enum_name) = ctx.variant_defs.get(name).cloned() {
        if !ctx.has_function(name) {
            // Bare name shared by multiple enums: refuse the guess.
            if !name.contains("::") && ctx.ambiguous_variants.contains(name) {
                let mut enums: Vec<String> = ctx
                    .variant_defs
                    .iter()
                    .filter(|(k, _)| {
                        k.contains("::") && k.ends_with(&name) && k.len() > name.len() + 2
                    })
                    .map(|(_, v)| v.clone())
                    .collect();
                enums.sort();
                enums.dedup();
                return Err(TypeError::InvalidOperation {
                    operation: format!(
                        "constructing '{}' — the name is declared by {}                          enums ({}); qualify it",
                        name,
                        enums.len(),
                        enums.join(", ")
                    ),
                    type_name: enum_name,
                });
            }
            let bare = name.rsplit("::").next().unwrap_or(name).to_string();
            return infer_variant_construction(&enum_name, &bare, args, None, ctx);
        }
    }
    // Intrinsic call (ends with #): look up signature
    if name.ends_with('#') {
        let op_name = name.trim_end_matches('#');
        // 2026-08-14 (UOL §6b.2): generative op-identity dispatch — an
        // `OpName#` that names a disclosed OPERATION dispatches to the type's
        // declared op member on arg[0]. For the element-bearing collection ops
        // (`At#`/`Slice#`/`ExtractFrom#`/`CopyFrom#`) the return IS the op
        // member's output — NOT the generic "first-arg type" rule (`At#` on
        // `List<Int>` must be `Int`, the `op At` return, not `List<Int>`), so
        // this path runs FIRST for them. Arithmetic/bitwise ops (`Add#`,
        // `Eq#`, …) keep their exact signatures + template dispatch — their
        // receivers are scalars with no op members, and the generative path
        // would wrongly error. `Count#`/`InsertAt#` ride the signature path
        // (Native Int / Exact Void are already correct); `Count#` on a
        // `String` is handled inside infer_generative_op_call via the
        // signature-free fallthrough below.
        let op_inferred = matches!(
            op_name,
            "At" | "Slice"
                | "ExtractFrom"
                | "CopyFrom"
                | "Count"
                | "Iter"
                | "Step"
                | "IsEnd"
                | "Current"
        );
        if op_inferred && is_operation_identity(op_name) {
            if let Some(ty) = infer_generative_op_call(op_name, args, ctx)? {
                return Ok(ty);
            }
        }
        let sig = get_intrinsic_signature(name).ok_or_else(|| {
            // 2026-08-06 (diagnostics): the PascalCase intrinsic forms of the
            // env macros were renamed to lowercase macros — direct the user
            // instead of reporting an "unknown intrinsic".
            if matches!(name, "GetEnvInt#" | "GetEnv#" | "GetEnvOrDefault#") {
                let macro_name = match name {
                    "GetEnvInt#" => "get_env_int!",
                    "GetEnvOrDefault#" => "get_env_or_default!",
                    _ => "get_env!",
                };
                return TypeError::InvalidOperation {
                    operation: format!("call to '{}'", name),
                    type_name: format!(
                        "the lowercase macro '{}' replaced this PascalCase name — rename the call site",
                        macro_name
                    ),
                };
            }
            let found: Vec<String> = args
                .iter()
                .filter_map(|a| infer_type_only(a, ctx).ok())
                .map(|t| format!("{}", t))
                .collect();
            TypeError::InvalidOperation {
                operation: format!("call to unknown intrinsic '{}'({})", name, found.join(", ")),
                type_name: "intrinsic".into(),
            }
        })?;
        return infer_intrinsic_call(&sig, args, ctx);
    }

    // 2026-08-14 (stdlib-cleanup): a call to a BOUND FUNCTION value — a defn/
    // txn parameter or local whose type is `Type::Function` (e.g. `f: T -> U`
    // in a generic adapter). `infer_call` never looked at `ctx.bindings`, so
    // `f(x)` in a generic body returned the `Type::int()` fallback. Validate
    // each arg against the function's param types and return its return type.
    // The params may be free generic refs (`Custom("T")`) inside a generic
    // defn body — equality with the arg's identical free ref holds.
    if let Some(Type::Function(f_params, f_ret)) = ctx.bindings.get(name).cloned() {
        if args.len() != f_params.len() {
            return Err(TypeError::InvalidOperation {
                operation: format!(
                    "call to function value '{name}' with {} arguments",
                    args.len()
                ),
                type_name: format!(
                    "the declared signature requires {} arguments",
                    f_params.len()
                ),
            });
        }
        for (i, arg) in args.iter().enumerate() {
            let arg_ty = infer_type_only(arg, ctx)?;
            if let Some(param_ty) = f_params.get(i) {
                if arg_ty != *param_ty && !try_coerce_via_parse(arg, &arg_ty, param_ty, ctx) {
                    return Err(TypeError::TypeMismatch {
                        expected: format!("{}", param_ty),
                        found: format!("{}", arg_ty),
                        context: format!(
                            "argument {} of function value '{}' (declared {})",
                            i,
                            name,
                            ctx.bindings
                                .get(name)
                                .map(|t| format!("{}", t))
                                .unwrap_or_default()
                        ),
                    });
                }
            }
        }
        return Ok(*f_ret);
    }

    // 2026-10-19 (contract tiers, Option 1 ruling — plan
    // 2026-10-19-contract-tiers-and-regularity.md): the CALL-SITE CONTRACT
    // GATE. Every call to a contracted defn must PROVE the callee's
    // precondition from the facts known at this program point (guard
    // conditions, check statements, this body's own contract, with the
    // actual arguments substituted in). Refuted → compile error with the
    // counterexample; unproven → compile error with the fix (establish the
    // guard, or make the dynamic boundary explicit with Result/Option —
    // the ws_decode idiom). There is no runtime fallback: contracts are
    // pure static proofs.
    if let Some(contract) = ctx.fn_contracts.get(name) {
        let goal =
            crate::proof_engine::callgate::substitute_params(&contract.pre, &contract.params, args);
        // Fold constants in the goal and facts together; see fold_constants.
        let verdict = prove_with_constants(&goal, ctx);
        if verdict == crate::proof_engine::callgate::Verdict::Proven {
            crate::proof_engine::ledger::record("contract", "typecheck-only");
        }
        if verdict != crate::proof_engine::callgate::Verdict::Proven {
            // Rollout stage (config/contracts.dbvl `policy:` row): `allow`
            // (migration) rejects nothing, `warn` announces, `deny` is the
            // Option-1 end state. See config_tuning::ContractGatePolicy.
            let policy = crate::config_tuning::contract_gate_policy();
            let message = match verdict {
                crate::proof_engine::callgate::Verdict::Refuted => format!(
                    "call to '{}' — the contract is REFUTED at this call: '{}'. The \
                     arguments contradict the precondition; fix the argument, add \
                     the establishing guard, or remove the impossible call",
                    name, goal
                ),
                _ => format!(
                    "call to '{}' — the precondition '{}' is not provable at this \
                     call site. Establish it before the call (a 'when' guard or \
                     'check' naming the constraint over the actual arguments), or \
                     make the dynamic boundary explicit: return a Result instead \
                     of demanding a proof the caller cannot supply",
                    name, goal
                ),
            };
            match policy {
                crate::config_tuning::ContractGatePolicy::Deny => {
                    return Err(TypeError::InvalidOperation {
                        operation: message,
                        type_name: "contract".into(),
                    });
                }
                crate::config_tuning::ContractGatePolicy::Warn => {
                    eprintln!("warning: {message}");
                }
                crate::config_tuning::ContractGatePolicy::Allow => {}
            }
        }
    }

    // User function call — validate args against param types, then return type.    // 2026-07-31 (Phase 2): call arguments must match the callee's parameter
    // types — no implicit coercion (literal Parse-ops excepted).
    // 2026-08-14 (generic `defn f<T>` dispatch): a generic defn's params are
    // inferred at the call site and validated against the SUBSTITUTED types.
    if let Some(params) = ctx.fn_type_params.get(name).cloned() {
        if !params.is_empty() {
            if let Some(args_conc) = infer_defn_type_args(name, &params, args, ctx)? {
                // 2026-10-13 (static trait-constrained generics, SPEC §8.6, S4):
                // a type param with a trait bound (`<T: Counter>`) binds here to
                // a concrete type. Verify that type actually PROVIDES the trait's
                // required operations — otherwise the generic would silently
                // return a bogus type and the missing op would only surface at
                // codegen (or never). The bound → concrete pairing is read from
                // the per-defn bounds registry (S1).
                check_type_param_bounds(name, &params, &args_conc, ctx)?;
                for (i, arg) in args.iter().enumerate() {
                    let declared = ctx.fn_param_types.get(name).and_then(|p| p.get(i)).cloned();
                    let arg_ty = infer_argument(arg, declared.as_ref(), ctx)?;
                    if let Some(param_ty) = declared.as_ref() {
                        let subst_ty = substitute_type_params(param_ty, &params, &args_conc);
                        if arg_ty != subst_ty && !try_coerce_via_parse(arg, &arg_ty, &subst_ty, ctx)
                        {
                            return Err(TypeError::TypeMismatch {
                                expected: format!("{}", subst_ty),
                                found: format!("{}", arg_ty),
                                context: format!("argument {} of '{}'", i, name),
                            });
                        }
                    }
                }
                if let Some(ret) = ctx.fn_return_types.get(name).cloned() {
                    return Ok(substitute_type_params(&ret, &params, &args_conc));
                }
            }
        }
    }
    let param_types = ctx.fn_param_types.get(name).cloned().unwrap_or_default();
    for (i, arg) in args.iter().enumerate() {
        // The declared parameter type steers the inference: a variant
        // construction passed here (`classify(Ok(A(7)))`) must learn its
        // unbound type params from the parameter, or it compares as a free
        // `Result<J, E>` against `Result<J, String>` (issue #133 follow-up).
        let arg_ty = infer_argument(arg, param_types.get(i), ctx)?;
        // 2026-12-02 (#202 re-disposition): a function-typed argument (a defn
        // name like `inc` at a fn-typed param) is ADMISSION-legal — the
        // backend lowers the defn to the closure env-block representation
        // (`emit_defn_as_closure_value` in emit_expr.rs) and the callee calls
        // it through `emit_closure_indirect_call`. The earlier rejection was
        // a stopgap for the missing lowering.
        if let Some(param_ty) = param_types.get(i) {
            // 2026-08-09 (Phase 12, SPEC §18.2): the meld admission is removed —
            // only an explicit coercion path admits the pair.
            // 2026-08-22 (Phase 3): a structural-sum parameter admits its members.
            // 2026-11-22 (issues #153/#154/#155): one Float domain — the
            // declared variant width wins and the width lane lands it.
            if !types_compatible(param_ty, &arg_ty, ctx)
                && !float_variant_admissible(param_ty, &arg_ty, arg, ctx)
            {
                let coercible = try_coerce_via_parse(arg, &arg_ty, param_ty, ctx);
                if !coercible {
                    return Err(TypeError::TypeMismatch {
                        expected: format!("{}", param_ty),
                        found: format!("{}", arg_ty),
                        context: format!("argument {} of '{}'", i, name),
                    });
                }
            }
        }
    }
    // 2026-07-31 (Phase 2): Struct/obj constructor call — Person(args) → Person.
    // Validates the args against the type's slots (positional order).
    if ctx.type_slots.contains_key(name) {
        let slots = ctx.type_slots.get(name).cloned().unwrap_or_default();
        for (i, arg) in args.iter().enumerate() {
            let arg_ty = infer_type_only(arg, ctx)?;
            if let Some(slot) = slots.get(i) {
                if arg_ty != slot.ty {
                    let coercible = try_coerce_via_parse(arg, &arg_ty, &slot.ty, ctx);
                    if !coercible {
                        return Err(TypeError::TypeMismatch {
                            expected: format!("{}", slot.ty),
                            found: format!("{}", arg_ty),
                            context: format!("field {} of constructor '{}'", i, name),
                        });
                    }
                }
            }
        }
        return Ok(Type::Custom(name.to_string()));
    }
    // 2026-07-25: Look up user-defined function return types.
    if let Some(ty) = ctx.fn_return_types.get(name) {
        return Ok(ty.clone());
    }
    // 2026-10-13 (static trait-constrained generics, SPEC §8.6): the free-call
    // form of a trait method inside a generic body — `bump(this, amount)` where
    // `this: T` and `T: Counter`. `bump` is NOT a user defn (it is a trait
    // requirement), so every lookup above missed and the call would fall to the
    // `Int` fallback. If an argument's type is a bound type param whose trait
    // declares `name`, resolve against the trait with `Self -> T`.
    if let Some(resolved) = resolve_bound_param_call(name, args, ctx)? {
        return Ok(resolved);
    }
    // 2026-10-13 (static trait-constrained generics, SPEC §8.6, S3): the
    // free-call form of a trait method — including a trait DEFAULT — on a
    // CONCRETE conforming value: `bump_twice(tally, 5)`. `Tally` provides
    // `Counter`'s required `bump`, so it inherits the default `bump_twice`.
    // The first argument is the `Self` receiver; the rest match the trait
    // function's remaining parameters.
    if let Some((receiver, rest)) = args.split_first() {
        let receiver_ty = infer_type_only(receiver, ctx)?;
        if let Some(resolved) = resolve_conforming_trait_call(name, &receiver_ty, rest, ctx)? {
            return Ok(resolved);
        }
    }
    // 2026-07-25: Fallback — bind all destructured names to Int.
    // 2026-11-16 (undefined-name typecheck gap, corpus-hygiene RC(2c)):
    // the old fallback accepted ANY unknown name and typed it Int, so calls
    // to names defined in no unit (e.g. `close` in a program that never
    // imported `posix/io.bv`, or `socket` defined nowhere) silently
    // typechecked and reached the backend as dangling `call @name` IR
    // references — the corpus ERR bucket's "missing callee declarations"
    // class. Now: a name that is (a) not an intrinsic (`#` suffix, handled
    // above), (b) not a variant ctor, (c) not a bound function value, (d) not
    // a contracted/generic user fn, (e) not a struct/obj constructor, and
    // (f) not in `defined_fns` (defns, txns, frgn externs — all units
    // including imports) is a genuine unknown name: report it with the fix,
    // don't guess Int.
    if !ctx.has_function(name) {
        return Err(TypeError::InvalidOperation {
            operation: match &ctx.current_fn_name {
                Some(caller) => format!("call to '{name}' in '{caller}'"),
                None => format!("call to '{name}'"),
            },
            type_name: format!(
                "'{}' is not defined in this program — import the module that defines it \
                 (e.g. `import \"std/…\"`), declare it as a foreign function \
                 (`frgn {}(...) from #System;`) if it is one the stdlib does not wrap, \
                 or remove the call",
                name, name
            ),
        });
    }
    Ok(Type::int())
}

/// 2026-10-13 (static trait-constrained generics, SPEC §8.6): resolve a call
/// `name(args)` whose first bound-type-param argument supplies the trait. If an
/// argument's type is a type param `T` that `active_type_param_bounds` binds to
/// a trait declaring a function `name`, this validates the call against that
/// requirement (with `Self` substituted by `T`) and returns its result type
/// (`Self` → `T`). Returns `Ok(None)` when no argument is a bound param whose
/// trait provides `name` — the caller then keeps its existing behavior.
///
/// Models the `Type::Dyn` branch of `resolve_method_call`: the trait's declared
/// signature is the shape the call must satisfy. Here the receiver is a static
/// type param rather than a `dyn` value, so monomorphization (the concrete `T`)
/// happens at the call site that instantiates the generic — this is only the
/// in-body static check that the trait provides the operation.
fn resolve_bound_param_call(
    name: &str,
    args: &[Expr],
    ctx: &mut TypecheckContext,
) -> Result<Option<Type>, TypeError> {
    if ctx.active_type_param_bounds.is_empty() {
        return Ok(None);
    }
    // Infer the argument types once; find the first that is a bound type param.
    let arg_tys: Vec<Type> = args
        .iter()
        .map(|arg| infer_type_only(arg, ctx))
        .collect::<Result<_, _>>()?;
    let Some((param_name, trait_name)) = arg_tys.iter().find_map(|ty| match ty {
        Type::Custom(candidate) => ctx
            .active_type_param_bounds
            .get(candidate)
            .map(|trait_name| (candidate.clone(), trait_name.clone())),
        _ => None,
    }) else {
        return Ok(None);
    };
    // The bound trait must declare `name`; otherwise this is not a trait call
    // (leave it to the caller's fallback — a genuinely unknown free call).
    let Some(trait_def) = ctx.trait_defs.get(&trait_name).cloned() else {
        return Ok(None);
    };
    let Some(requirement) = trait_def
        .functions
        .iter()
        .find(|fn_def| fn_def.name == name)
    else {
        return Ok(None);
    };
    // `Self` in the requirement signature is this concrete type param.
    let self_subst = [Type::Custom(param_name.clone())];
    let self_key = ["Self".to_string()];
    let expected_tys: Vec<Type> = requirement
        .parameters
        .iter()
        .map(|(_, ty)| substitute_type_params(ty, &self_key, &self_subst))
        .collect();
    if expected_tys.len() != arg_tys.len() {
        return Err(TypeError::TypeMismatch {
            expected: format!("{} argument(s)", expected_tys.len()),
            found: format!("{} argument(s)", arg_tys.len()),
            context: format!(
                "call to trait '{}' method '{}' on bound type param '{}'",
                trait_name, name, param_name
            ),
        });
    }
    for (index, (expected, actual)) in expected_tys.iter().zip(arg_tys.iter()).enumerate() {
        if expected == actual {
            continue;
        }
        if types_compatible(expected, actual, ctx) {
            continue;
        }
        return Err(TypeError::TypeMismatch {
            expected: format!("{}", expected),
            found: format!("{}", actual),
            context: format!(
                "argument {} of trait '{}' method '{}' on bound type param '{}'",
                index, trait_name, name, param_name
            ),
        });
    }
    let result = requirement
        .output_type
        .as_ref()
        .and_then(|ot| ot.all_types().into_iter().next())
        .map(|ret| substitute_type_params(&ret, &self_key, &self_subst))
        .unwrap_or_else(Type::void);
    Ok(Some(result))
}

/// 2026-10-13 (static trait-constrained generics, SPEC §8.6): does the concrete
/// type `type_name` STRUCTURALLY conform to `trait_name`? Conformance here means
/// the type provides a member for every REQUIRED (empty-body) function of the
/// trait — defaults are supplied by the trait itself, so they are not required
/// of the type. This is the structural reading of SPEC §8.6: a type conforms by
/// providing the operations, with no explicit `: Trait` assertion needed.
/// Member provision is read from `ctx.type_members` (an obj/struct's own defn
/// members), the same source method resolution uses.
/// 2026-10-14 (tier2 phase 1, coll-element-size ADDENDUM 3 hole 1): pushing
/// a CONCRETE into a `List<dyn Trait>` — the dyn coercion at the push
/// boundary. The concrete must structurally PROVIDE the trait (the same
/// conformance rule as a bounded generic call site); the backend boxes it
/// (tag + fat pointer) at the store. Extracted as a helper — the arrow
/// check sits deep in `check_program_with_target` (nesting gate).
fn dyn_push_admitted(ctx: &TypecheckContext, elem_ty: &Type, value_ty: &Type) -> bool {
    let Type::Dyn(trait_ty) = elem_ty else {
        return false;
    };
    let Type::Custom(trait_name) = trait_ty.as_ref() else {
        return false;
    };
    type_conforms_to_trait(ctx, &value_ty.to_string(), trait_name)
}

fn type_conforms_to_trait(ctx: &TypecheckContext, type_name: &str, trait_name: &str) -> bool {
    let Some(trait_def) = ctx.trait_defs.get(trait_name) else {
        return false;
    };
    let members = ctx.type_members.get(type_name).cloned().unwrap_or_default();
    trait_def.functions.iter().all(|requirement| {
        if !requirement.body.is_empty() {
            return true; // a default is provided by the trait, not required
        }
        members
            .iter()
            .any(|member| member_name(member) == requirement.name)
    })
}

/// 2026-10-13 (static trait-constrained generics, SPEC §8.6, S4): the trait
/// requirements a concrete type is MISSING — the required (empty-body) trait
/// functions whose names the type does not provide. Empty ⇒ it conforms.
fn missing_trait_requirements(
    ctx: &TypecheckContext,
    type_name: &str,
    trait_name: &str,
) -> Vec<String> {
    let Some(trait_def) = ctx.trait_defs.get(trait_name) else {
        return Vec::new();
    };
    let members = ctx.type_members.get(type_name).cloned().unwrap_or_default();
    trait_def
        .functions
        .iter()
        .filter(|requirement| requirement.body.is_empty())
        .filter(|requirement| {
            !members
                .iter()
                .any(|member| member_name(member) == requirement.name)
        })
        .map(|requirement| requirement.name.clone())
        .collect()
}

/// 2026-10-13 (static trait-constrained generics, SPEC §8.6, S4): at a call to a
/// trait-bounded generic (`bump_twice<T: Counter>(…)`), verify every bounded
/// type param's inferred concrete type conforms to its bound. `params` and
/// `concrete` are aligned by declared order; each param's bound is read from the
/// per-defn registry. A non-conforming binding is a hard error naming the type,
/// the trait, the missing operation(s), and the fix — not a silent fallthrough.
fn check_type_param_bounds(
    name: &str,
    params: &[String],
    concrete: &[Type],
    ctx: &mut TypecheckContext,
) -> Result<(), TypeError> {
    let Some(bounds) = ctx.fn_type_param_bounds.get(name).cloned() else {
        return Ok(());
    };
    for (param, concrete_ty) in params.iter().zip(concrete.iter()) {
        let Some(trait_name) = bounds
            .iter()
            .find(|(bound_param, _)| bound_param == param)
            .and_then(|(_, bound)| bound.clone())
        else {
            continue; // unbounded param — nothing to require
        };
        // Only a nominal concrete type can structurally conform. A non-nominal
        // binding (e.g. a tuple) cannot satisfy a trait of named methods.
        let Type::Custom(type_name) = concrete_ty else {
            return Err(TypeError::InvalidOperation {
                operation: format!(
                    "'{}' requires {}: {}, but {} is not a type that can provide trait methods",
                    name, param, trait_name, concrete_ty
                ),
                type_name: format!("{}", concrete_ty),
            });
        };
        let missing = missing_trait_requirements(ctx, type_name, &trait_name);
        if missing.is_empty() {
            continue;
        }
        return Err(TypeError::InvalidOperation {
            operation: format!(
                "'{}' requires {}: {}, but '{}' does not provide {}. \
                 Add {} to '{}', or pass a type that conforms to {}",
                name,
                param,
                trait_name,
                type_name,
                missing.join(", "),
                missing.join(", "),
                type_name,
                trait_name
            ),
            type_name: type_name.clone(),
        });
    }
    Ok(())
}

/// 2026-10-13 (static trait-constrained generics, SPEC §8.6): resolve a call
/// `name(args)` where the receiver is a CONCRETE type that conforms to a trait
/// declaring `name` — e.g. `bump_twice(tally, 5)` / `tally.bump_twice(5)` where
/// `Tally` provides `Counter`'s `bump`, so it inherits the default `bump_twice`.
/// `receiver_ty` is the already-inferred type of the receiver argument; `args`
/// are the remaining (non-receiver) argument expressions, matched against the
/// trait function's parameters AFTER the leading `Self`. Returns `Ok(None)` when
/// the receiver is not a concrete conforming type whose trait declares `name`.
///
/// Mirrors `resolve_bound_param_call`, but the receiver is a concrete type (so
/// `Self -> Tally`) found via structural conformance rather than a type-param
/// bound. Covers both the free-call and method-call surfaces through one path.
fn resolve_conforming_trait_call(
    name: &str,
    receiver_ty: &Type,
    args: &[Expr],
    ctx: &mut TypecheckContext,
) -> Result<Option<Type>, TypeError> {
    let Type::Custom(type_name) = receiver_ty else {
        return Ok(None);
    };
    // Find a trait this concrete type conforms to that declares `name`. The
    // trait set is small; a deterministic scan over the sorted names keeps the
    // choice stable (HashMap iteration order is seed-randomized).
    let mut trait_names: Vec<String> = ctx.trait_defs.keys().cloned().collect();
    trait_names.sort();
    let resolved = trait_names.iter().find_map(|trait_name| {
        let trait_def = ctx.trait_defs.get(trait_name)?;
        let requirement = trait_def
            .functions
            .iter()
            .find(|fn_def| fn_def.name == name)?;
        if !type_conforms_to_trait(ctx, type_name, trait_name) {
            return None;
        }
        Some(requirement.clone())
    });
    let Some(requirement) = resolved else {
        return Ok(None);
    };
    // `Self` in the requirement is this concrete type. The first parameter is
    // the `Self` receiver (supplied by `receiver_ty`); the written `args` match
    // the parameters after it.
    let self_subst = [receiver_ty.clone()];
    let self_key = ["Self".to_string()];
    let value_params: Vec<Type> = requirement
        .parameters
        .iter()
        .skip(1)
        .map(|(_, ty)| substitute_type_params(ty, &self_key, &self_subst))
        .collect();
    if value_params.len() != args.len() {
        return Err(TypeError::TypeMismatch {
            expected: format!("{} argument(s) after the receiver", value_params.len()),
            found: format!("{} argument(s)", args.len()),
            context: format!("call to trait method '{}' on '{}'", name, type_name),
        });
    }
    for (index, (expected, arg)) in value_params.iter().zip(args.iter()).enumerate() {
        let actual = infer_type_only(arg, ctx)?;
        if &actual == expected || types_compatible(expected, &actual, ctx) {
            continue;
        }
        return Err(TypeError::TypeMismatch {
            expected: format!("{}", expected),
            found: format!("{}", actual),
            context: format!(
                "argument {} of trait method '{}' on '{}'",
                index, name, type_name
            ),
        });
    }
    let result = requirement
        .output_type
        .as_ref()
        .and_then(|ot| ot.all_types().into_iter().next())
        .map(|ret| substitute_type_params(&ret, &self_key, &self_subst))
        .unwrap_or_else(Type::void);
    Ok(Some(result))
}

/// 2026-12-14 (#252): raw accesses use 1–8 bytes. Dynamic widths are
/// checked at runtime. Reject invalid literals and non-integer widths here.
fn check_raw_access_width(name: &str, args: &[Expr]) -> Result<(), TypeError> {
    use crate::intrinsic_signatures::{RAW_ACCESS_MAX_BYTES, raw_access_width_arg};
    let Some(index) = raw_access_width_arg(name) else {
        return Ok(());
    };
    if args.len() > index + 1 {
        return Err(TypeError::TypeMismatch {
            expected: format!("{index} required arguments and one optional byte width"),
            found: format!("{} arguments", args.len()),
            context: format!("call to '{name}'"),
        });
    }
    let Some(width) = args.get(index) else {
        return Ok(());
    };
    let Some(bytes) = decimal_value(width) else {
        return Ok(());
    };
    if (1..=RAW_ACCESS_MAX_BYTES).contains(&bytes) {
        return Ok(());
    }
    Err(TypeError::TypeMismatch {
        expected: format!("Int byte width from 1 to {RAW_ACCESS_MAX_BYTES}"),
        found: bytes.to_string(),
        context: format!("width of '{name}'"),
    })
}

/// 2026-12-18 (#310): the smart `Load#` result type. One typed-pointer
/// argument returns its pointee; raw `Int`, raw-rooted `PtrAdd#`, and every
/// explicit-width call stay on the unsigned-integer byte-load result.
fn load_intrinsic_result_type(
    args: &[Expr],
    ctx: &mut TypecheckContext,
) -> Result<Type, TypeError> {
    if args.len() != 1 {
        return Ok(Type::int());
    }
    let first_ty = infer_type_only(&args[0], ctx)?;
    Ok(match &first_ty {
        Type::Ptr(inner) | Type::PtrConst(inner) => (**inner).clone(),
        _ => Type::int(),
    })
}

/// Address-operand positions for the raw memory tier. These intrinsics use
/// the integer-address convention: an address is a scalar integer or typed
/// pointer, never an inline value whose storage layout is not canonical.
fn raw_memory_address_arg_positions(name: &str) -> &'static [usize] {
    match name {
        "Load#" | "Store#" | "Fill#" => &[0],
        "Copy#" | "MemMove#" | "MemCmp#" => &[0, 1],
        _ => &[],
    }
}

/// Is `ty` a scalar address representation accepted by a raw memory
/// intrinsic? Typed pointers and protocol-derived integers are address
/// carriers; aggregates (arrays, slices, tuples, structs) and value
/// categories such as Float/Bool/String are not.
fn is_raw_memory_address_type(ctx: &TypecheckContext, ty: &Type) -> bool {
    if matches!(ty, Type::Ptr(_) | Type::PtrConst(_) | Type::LayoutPtr(_)) {
        return true;
    }
    if let Type::Constrained(inner, _) = ty {
        return is_raw_memory_address_type(ctx, inner);
    }
    ctx.operand_implements_protocol(ty, "Int") || ctx.operand_implements_protocol(ty, "UInt")
}

/// 2026-12-20 (#328): reject an array/slice/non-address value at a raw
/// memory-intrinsic address position before the backend can `inttoptr` an
/// aggregate. The fix is explicit (`&arr[0]` or `(&arr).data`), matching the
/// integer-address convention and the no-canonical-layout rule: a value has
/// no implicit memory address merely because it is named.
fn check_raw_memory_address_args(
    name: &str,
    args: &[Expr],
    ctx: &mut TypecheckContext,
) -> Result<(), TypeError> {
    for &index in raw_memory_address_arg_positions(name) {
        let Some(arg) = args.get(index) else {
            continue;
        };
        let ty = infer_type_only(arg, ctx)?;
        if is_raw_memory_address_type(ctx, &ty) {
            continue;
        }
        let expected = match &ty {
            Type::Vector(_, _) => {
                "an integer address or typed pointer (Ptr<T>); this array is a value, \
                 not an address — take one explicitly with `&arr[0]` or `(&arr).data`"
            }
            Type::Slice { .. } => {
                "an integer address or typed pointer (Ptr<T>); a Slice is a `{ ptr, len }` \
                 view, not an integer address — use its `.data` pointer (`(&arr).data`) \
                 or take `&arr[0]`"
            }
            _ => {
                "an integer address or typed pointer (Ptr<T>); convert the value explicitly \
                 with `as Int` or `as Ptr<T>`"
            }
        };
        return Err(TypeError::TypeMismatch {
            expected: expected.into(),
            found: format!("{}", ty),
            context: format!("address argument {} of '{}'", index + 1, name),
        });
    }
    Ok(())
}

/// Type-check an intrinsic call against its signature.
fn infer_intrinsic_call(
    sig: &Signature,
    args: &[Expr],
    ctx: &mut TypecheckContext,
) -> Result<Type, TypeError> {
    // 2026-07-14: Empty parameters means type-inferred — skip count check.
    // 2026-07-26: Variadic intrinsics (e.g., SysCall#) accept 1+ args.
    if !sig.variadic && !sig.parameters.is_empty() && args.len() != sig.parameters.len() {
        return Err(TypeError::TypeMismatch {
            expected: format!("{} parameters", sig.parameters.len()),
            found: format!("{} arguments", args.len()),
            context: format!("call to '{}'", sig.name),
        });
    }
    // 2026-10-05 (Phase 0.6, registry-arity panic class): empty parameters
    // ALSO skips the count check, and the emitters index `args[i]` directly
    // — a too-few-arguments call panicked the backend (BUGS.md). The
    // declared minimum arity closes the hole; it runs before any argument
    // inference so the diagnostic names the shape, never a downstream
    // crash.
    if !sig.variadic {
        if let Some(min) = crate::intrinsic_signatures::declared_min_arity(sig.name) {
            if args.len() < min {
                return Err(TypeError::TypeMismatch {
                    expected: format!("at least {min} arguments"),
                    found: format!("{} arguments", args.len()),
                    context: format!("call to '{}'", sig.name),
                });
            }
        }
    }
    check_raw_access_width(sig.name, args)?;
    crate::intrinsic_signatures::validate_atomic_width(sig.name, args)?;
    crate::intrinsic_signatures::validate_atomic_orderings(sig.name, args)?;
    crate::intrinsic_signatures::check_cas_ordering(sig.name, args)?;
    let raw_width = crate::intrinsic_signatures::raw_access_width_arg(sig.name);
    let int = Type::int();
    // 2026-11-18 (issue #133): iterate the ARGUMENTS, not the signature.
    // A type-inferred intrinsic declares no parameters (`void Print#()`,
    // `SysCall#`), so the old `for … in sig.parameters` loop inferred nothing
    // and a nested call inside `Print#(len("abc"))` reached codegen without
    // ever being typechecked — the checker never saw `len`, the backend bound
    // it by name to the StringBuilder overload, and the emitted call passed a
    // String where a builder handle was declared (SIGSEGV at run time). An
    // argument that is never inferred is an argument that is never checked.
    for (i, arg) in args.iter().enumerate() {
        let expected = if raw_width == Some(i) {
            Some(&int)
        } else {
            sig.parameters.get(i).map(|(_, ty)| ty)
        };
        // A bare identifier in an UNTYPED position is a token, not a value:
        // `Alloc#(want, Malloc)` names its allocation source that way. Those
        // cannot emit a call, so skipping them loses no check. Everything else
        // — a nested call above all — is inferred, because an argument that is
        // never inferred is an argument that is never typechecked.
        if expected.is_none() && matches!(arg, Expr::Identifier(_)) {
            continue;
        }
        let arg_ty = infer_argument(arg, expected, ctx)?;
        let Some(param_ty) = expected else {
            continue; // type-inferred / variadic tail: inferred, nothing to compare
        };
        let arg_str = format!("{}", arg_ty);
        let param_str = format!("{}", param_ty);
        // 2026-12-08 (G2 debt): SysCall# param 0 accepts Int (raw number) or
        // String (op name, resolved through the per-triple table). The
        // interpreter and backend already handle both forms; the typechecker
        // must admit both.
        if sig.name == "SysCall#" && i == 0 && (arg_str == "Int" || arg_str == "String") {
            continue;
        }
        if arg_str != param_str {
            // 2026-07-20: Check for Parse op coercion before reporting error
            if !try_coerce_via_parse(arg, &arg_ty, param_ty, ctx) {
                return Err(TypeError::TypeMismatch {
                    expected: param_str,
                    found: arg_str,
                    context: format!("parameter {} of '{}'", i, sig.name),
                });
            }
        }
    }
    check_raw_memory_address_args(sig.name, args, ctx)?;
    // 2026-08-27 (plan 2026-08-27-cbv-foreign-hardware-and-mmio.md Slice C):
    // VolatileLoad#/VolatileStore# demand a TYPED pointer as the address —
    // raw i64 addresses belong to Load#/Store#. Enforced HERE (compile time)
    // so emitters never face a shape they can't lower honestly.
    if matches!(sig.name, "VolatileLoad#" | "VolatileStore#") {
        // 2026-10-05: the registry declares no parameters for these two,
        // so the arity loop above never rejects a call with ZERO arguments
        // and `args[0]` below panicked (BUGS.md, volatile-arity panic).
        // A missing address is a diagnostic, never a crash.
        let Some(addr) = args.first() else {
            return Err(TypeError::TypeMismatch {
                expected:
                    "1 argument of type Ptr<T> — cast the address first, e.g. 'addr as Ptr<Byte>'"
                        .into(),
                found: "0 arguments".into(),
                context: format!("address argument of '{}'", sig.name),
            });
        };
        let first = infer_type_only(addr, ctx)?;
        let is_const = matches!(first, crate::ast::Type::PtrConst(_));
        let is_ptr = matches!(
            first,
            crate::ast::Type::Ptr(_) | crate::ast::Type::PtrConst(_)
        );
        if !is_ptr {
            return Err(TypeError::TypeMismatch {
                expected: "Ptr<T> — cast the address first, e.g. 'addr as Ptr<Byte>'".into(),
                found: format!("{}", first),
                context: format!("address argument of '{}'", sig.name),
            });
        }
        if sig.name == "VolatileStore#" && is_const {
            return Err(TypeError::InvalidOperation {
                operation: "volatile write through a read-only pointer".into(),
                type_name: format!("{}", first),
            });
        }
    }
    // 2026-09-06 (plan 2026-09-06-cpp-expressiveness.md): the portable SIMD
    // family operates element-wise over pointers — every pointer argument
    // must be Ptr<scalar> (a type whose universe entry has no fields —
    // int/float/bit shapes); a struct pointee has no element-wise
    // arithmetic. Enforced here so emitters never face a shape they can't
    // lower honestly.
    if matches!(sig.name, "SimdAdd#" | "SimdSub#" | "SimdMul#" | "SimdFma#") {
        let ptr_count = if sig.name == "SimdFma#" { 4 } else { 3 };
        for (i, arg) in args.iter().take(ptr_count).enumerate() {
            let ty = infer_type_only(arg, ctx)?;
            let is_scalar_ptr = match &ty {
                crate::ast::Type::Ptr(inner) => match &**inner {
                    crate::ast::Type::Bits(_) => true,
                    crate::ast::Type::Custom(name) => ctx
                        .universe
                        .get(name)
                        .map(|rt| rt.fields.is_empty())
                        .unwrap_or(false),
                    _ => false,
                },
                _ => false,
            };
            if !is_scalar_ptr {
                return Err(TypeError::TypeMismatch {
                    expected:
                        "Ptr<scalar> — Int/UInt/Bit<N>/Float pointee (element-wise arithmetic)"
                            .into(),
                    found: format!("{}", ty),
                    context: format!("pointer argument {} of '{}'", i, sig.name),
                });
            }
        }
    }
    // 2026-12-07 (BUGS #3, typed-asm wave): the target-independent half of
    // the physreg/asm argument checks — a typo or a malformed clobber list
    // is a diagnostic with a span, never an emitter abort. The target
    // half (a register name valid on another family) stays in the
    // emitter, which is the only place that knows the triple.
    if matches!(sig.name, "ReadPhysReg#" | "WritePhysReg#") {
        check_physreg_name_arg(args, sig.name)?;
    }
    if sig.name == "Asm#" {
        check_asm_clobber_arg(args)?;
    }
    // 2026-12-18 (#310): smart typed-pointer result; helper owns raw fallback.
    if sig.name == "Load#" {
        return load_intrinsic_result_type(args, ctx);
    }
    // 2026-07-15: ReturnKind replaces return_type: Option<Type>
    Ok(match &sig.return_kind {
        ReturnKind::Native("Int") => Type::int(),
        ReturnKind::Native("Float") => Type::float(),
        ReturnKind::Native("Bool") => Type::bool_(),
        ReturnKind::FirstArgument | ReturnKind::Inferred => {
            // Infer from first argument's type
            // 2026-08-03: CallPtr#(cb, args...) returns the cb's fn RETURN
            // type (e.g. fn(Int) -> Int → Int), not the fn value itself.
            if sig.name == "CallPtr#" {
                if let Some(Ok(Type::Function(_, ret))) =
                    args.first().map(|a| infer_type_only(a, ctx))
                {
                    return Ok(*ret);
                }
                return Ok(Type::int());
            }
            // 2026-08-27 (Slice C): VolatileLoad# returns the POINTEE type,
            // not the pointer itself.
            if sig.name == "VolatileLoad#" {
                if let Some(Ok(ty)) = args.first().map(|a| infer_type_only(a, ctx)) {
                    if let crate::ast::Type::Ptr(inner) | crate::ast::Type::PtrConst(inner) = &ty {
                        return Ok((**inner).clone());
                    }
                }
                return Ok(Type::int());
            }
            args.first()
                .map(|a| infer_type_only(a, ctx))
                .unwrap_or(Ok(Type::int()))?
        }
        ReturnKind::Exact(t) => t.clone(),
        ReturnKind::Never => {
            // 2026-08-17 (Error# usage-gate): a compile-time-failing intrinsic.
            // In a MEMBER body, record the message and defer to call-site
            // promotion (declaring a sealed collection's error-ops must not
            // fail). In live top-level code, it is a hard error immediately —
            // a reachable Error# means the program does not compile.
            let msg = match args.first() {
                Some(Expr::Quoted(bytes)) => String::from_utf8_lossy(bytes).into_owned(),
                _ => "Error# requires a string message".to_string(),
            };
            match &ctx.current_owner {
                Some(owner) => {
                    ctx.universe
                        .pending_member_errors
                        .lock()
                        .unwrap()
                        .entry(owner.clone())
                        .or_default()
                        .push(msg);
                }
                None => {
                    return Err(TypeError::InvalidOperation {
                        operation: "call to 'Error#'".to_string(),
                        type_name: msg,
                    });
                }
            }
            Type::void()
        }
        _ => Type::int(), // fallback for unknown Native kinds
    })
}

/// 2026-12-07 (BUGS #3): `ReadPhysReg#("sp")` / `WritePhysReg#("sp", base)`
/// take a STRING-LITERAL register name known on at least one supported
/// target family. A non-literal cannot be resolved at compile time, and a
/// name unknown on every family would abort the emitter — both are
/// diagnosed here, with a span, instead.
fn check_physreg_name_arg(args: &[Expr], name: &str) -> Result<(), TypeError> {
    let Some(Expr::Quoted(bytes)) = args.first() else {
        return Err(TypeError::InvalidOperation {
            operation: format!("call to '{name}'"),
            type_name: "the register name must be a string literal (e.g. `ReadPhysReg#(\"sp\")`) - a non-literal cannot be resolved at compile time".into(),
        });
    };
    let reg = String::from_utf8_lossy(bytes).to_string();
    #[cfg(not(target_arch = "wasm32"))]
    let known = crate::backend::bad::registry::BadRegisters::shared_table().any_family_knows(&reg);
    #[cfg(target_arch = "wasm32")]
    let known = false;
    if known {
        return Ok(());
    }
    Err(TypeError::InvalidOperation {
        operation: format!("call to '{name}'"),
        type_name: format!(
            "`{reg}` is not a register on any supported target - write the target's own spelling (`rax`, `x0`, `a0`) or a portable one (`r0`, `sp`); the register set is config/bad-registers.dbvl"
        ),
    })
}

/// 2026-12-07 (BUGS #3): raw-mode `Asm#` may carry a clobber list as the
/// third literal (`Asm#("raw", template, "clobbers:rax,rcx", …)`). The
/// list grammar is target-independent, so it is diagnosed here instead of
/// panicking in the emitter: non-empty, ASCII-alphanumeric tokens, no
/// `%` or braces.
fn check_asm_clobber_arg(args: &[Expr]) -> Result<(), TypeError> {
    let is_raw = matches!(
        args.first(),
        Some(Expr::Quoted(bytes)) if String::from_utf8_lossy(bytes) == "raw"
    );
    if !is_raw {
        return Ok(());
    }
    let Some(Expr::Quoted(bytes)) = args.get(2) else {
        return Ok(());
    };
    let text = String::from_utf8_lossy(bytes).to_string();
    let Some(list) = text.strip_prefix("clobbers:") else {
        return Ok(());
    };
    #[cfg(not(target_arch = "wasm32"))]
    if let Err(why) = crate::backend::bad::registry::BadRegisters::parse_clobber_list(list) {
        return Err(TypeError::InvalidOperation {
            operation: "call to 'Asm#'".into(),
            type_name: format!("`{text}`: {why}"),
        });
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = list;
        return Err(TypeError::InvalidOperation {
            operation: "call to 'Asm#'".into(),
            type_name: "inline assembly is unavailable in the playground kernel".into(),
        });
    }
    Ok(())
}

/// Resolve the result type for an arithmetic/bitwise binary op. Returns the
/// LHS type when the op resolves (declared → protocol bindings), else an
/// InvalidOperation error. 2026-08-03: extracted from infer_binary_op so the
/// resolution chain stays flat (Praetor complexity gate).
/// 2026-08-06 (Phase 7): the type of a prefix-tagged literal — `#b` (prefix
/// "b") is a Data byte literal; other tags are Strings.
fn quoted_literal_type(prefix: &str) -> Type {
    if prefix == "b" {
        Type::Custom("Blob".into())
    } else {
        Type::string()
    }
}

// ── 2026-08-22 (spec-conformance plan Phase 3, SPEC §8.4): assignability ──

/// Is `value` acceptable where `declared` is annotated? A structural sum
/// (`Int | String`) accepts exactly its members. Single home for the rule so
/// call arguments, let annotations, and returns stay consistent (DRY). The
/// Bit<N>↔Bits width fact keeps its dedicated let-site logic.
pub(crate) fn types_compatible(declared: &Type, value: &Type, ctx: &TypecheckContext) -> bool {
    if declared == value {
        return true;
    }
    if let Some(compatible) = pointer_or_slice_compatible(declared, value) {
        return compatible;
    }
    // 2026-11-09 (float-formats plan): one format, two spellings.
    let declared_c = ctx.canonical_alias(declared);
    let value_c = ctx.canonical_alias(value);
    if &declared_c == &value_c {
        return true;
    }
    if let Type::Union(members) = declared {
        return members.iter().any(|m| m == value);
    }
    // 2026-11-20 (wave-6 W6-2, index types): `u32 in xs` accepts a plain
    // Int-carrying value ONLY at a construction site — Goose §15's trick:
    // the bounds fact is the type, so an Int INTO an index type must be
    // checked by the construction rule (Count# of the SAME collection),
    // not by a blanket numeric compat. types_compatible is context-free,
    // so this stays false here; the Let/Assign sites call
    // index_type_construction_ok for the narrow allowed case.
    if matches!(declared, Type::IndexIn(_, _)) {
        return false;
    }
    // 2026-08-22 (Phase 5, SPEC §8.6): concrete → `dyn Trait` — ONLY into an
    // explicit dyn annotation (this fn is only consulted for annotated
    // positions), and only when the concrete type ASSERTS the trait. The
    // assertion is the conformance proof; check_trait_assertion already
    // verified the type provides every requirement at declaration time.
    if let Type::Dyn(trait_ty) = declared {
        if let (Type::Custom(trait_name), Type::Custom(concrete)) = (trait_ty.as_ref(), value) {
            if let Some(asserted) = ctx.trait_assertions.get(concrete.as_str()) {
                return asserted.iter().any(|t| t == trait_name);
            }
        }
        return false;
    }
    false
}

/// Pointer-direction and slice assignability (§14.2, 2026-12-18 #274).
///
/// A runtime-length `Slice<T>` accepts any length; a fixed `&T[N]` requires a
/// statically equal length. A fixed slice also decays to a typed pointer for
/// existing buffer boundaries, keeping the array-view ABI. A mutable pointer
/// coerces to a read-only pointer; the reverse direction is deliberately
/// absent because const cannot be passed where mutation is permitted.
/// `None` lets the ordinary alias/union rules decide the pair.
fn pointer_or_slice_compatible(declared: &Type, value: &Type) -> Option<bool> {
    if let (Type::PtrConst(inner), Type::Ptr(source)) = (declared, value) {
        return Some(inner == source);
    }
    if let (
        Type::Slice {
            element: d_elem,
            len: d_len,
        },
        Type::Slice {
            element: v_elem,
            len: v_len,
        },
    ) = (declared, value)
    {
        if d_elem != v_elem {
            return Some(false);
        }
        return Some(match d_len {
            None => true,
            Some(n) => *v_len == Some(*n),
        });
    }
    let Type::Slice { element, len } = value else {
        return None;
    };
    let Type::Ptr(inner) = declared else {
        return None;
    };
    if inner.as_ref() == element.as_ref() {
        return Some(true);
    }
    let Type::Vector(ve, dims) = inner.as_ref() else {
        return None;
    };
    if dims.len() != 1 || ve.as_ref() != element.as_ref() {
        return None;
    }
    let n = dims[0].known_extent()?;
    Some(len == &Some(n))
}

/// 2026-08-23 (enum-construction plan): type a variant constructor call.
/// `Ok(x)` under `Result<T,E>`: payload x:T binds T; E comes from the
/// contextual output type or defaults Void-with-note.
/// Unify free type params of a declared payload type against an argument's
/// concrete type. `Ok(true)` = every difference was explained by a binding (or
/// the types already agree); `Ok(false)` = a structural mismatch a binding
/// cannot explain — report it.
///
/// `Packed(List<T>)` constructed with `[4, 5]`: declared `List<T>` against
/// `List<Int>` — same constructor, so unify the element lists and bind
/// `T := Int`. Substitutions already made bind first (`T` bound by an earlier
/// payload position must agree here too). No name matching: the walk is driven
/// by the types' own constructors (Rule 15).
fn unify_free_params(
    declared: &Type,
    actual: &Type,
    params: &[String],
    subst: &mut HashMap<String, Type>,
) -> bool {
    if let Type::Custom(pn) = declared {
        if params.contains(pn) {
            if let Some(bound) = subst.get(pn) {
                return bound == actual;
            }
            subst.insert(pn.clone(), actual.clone());
            return true;
        }
    }
    match (declared, actual) {
        (Type::Applied(dc, dt), Type::Applied(ac, at)) if dc == ac && dt.len() == at.len() => dt
            .iter()
            .zip(at)
            .all(|(d, a)| unify_free_params(d, a, params, subst)),
        (Type::Tuple(dt), Type::Tuple(at)) if dt.len() == at.len() => dt
            .iter()
            .zip(at)
            .all(|(d, a)| unify_free_params(d, a, params, subst)),
        (Type::Generic(dc, dt), Type::Generic(ac, at)) if dc == ac && dt.len() == at.len() => dt
            .iter()
            .zip(at)
            .all(|(d, a)| unify_free_params(d, a, params, subst)),
        _ => declared == actual,
    }
}

fn infer_variant_construction(
    enum_name: &str,
    variant: &str,
    args: &[Expr],
    expected: Option<&Type>,
    ctx: &mut TypecheckContext,
) -> Result<Type, TypeError> {
    // Payload arity from the __variant_ slot's tuple type.
    let payload_tys: Vec<Type> = ctx
        .type_slots
        .get(enum_name)
        .map(|slots| {
            slots
                .iter()
                .find(|s| s.name == format!("__variant_{variant}"))
                .map(|s| match &s.ty {
                    Type::Tuple(elems) => elems.clone(),
                    // 2026-08-23: Void = zero-payload variant → 0 args.
                    Type::Void => vec![],
                    one => vec![one.clone()],
                })
                .unwrap_or_default()
        })
        .unwrap_or_default();
    if args.len() != payload_tys.len() {
        return Err(TypeError::InvalidOperation {
            operation: format!(
                "constructing '{}' — {} argument(s), variant declares {}",
                variant,
                args.len(),
                payload_tys.len()
            ),
            type_name: format!("{}", enum_name),
        });
    }
    // Type params of the enum — a payload whose declared type IS a param
    // (e.g. T in Ok(T)) BINDS that param from the argument.
    let params: Vec<String> = ctx.type_params.get(enum_name).cloned().unwrap_or_default();
    let mut subst: std::collections::HashMap<String, Type> = HashMap::new();
    for (a, pty) in args.iter().zip(payload_tys.iter()) {
        let aty = infer_type_only(a, ctx)?;
        if let Type::Custom(pn) = pty {
            if params.contains(pn) {
                subst.insert(pn.clone(), aty.clone());
                continue;
            }
        }
        // 2026-11-19 (issue #135): a payload whose declared type CONTAINS a
        // param — `Packed(List<T>)` — must bind that param from the argument's
        // structure, not fail `List<T>` vs `List<Int>`. The param-ty branch
        // above only fires when the WHOLE payload type is the bare param, so
        // every collection-wrapped payload kept a free `T` and the comparison
        // below failed. Walk the declared type against the argument's type:
        // same-shape Applied/Generic constructors unify element-wise; a param
        // position binds. Unbound params afterwards fall through to the
        // contextual unification below.
        if unify_free_params(pty, &aty, params.as_slice(), &mut subst) {
            continue;
        }
        // 2026-11-22 (issues #153/#154/#155): a Float-category payload admits
        // its narrow spellings — `FloatVal(1.25)` declares a Float64 payload
        // but the literal types at the category base. The width lane lands
        // the declared width at emission (see prime_float_literal_width).
        if !types_compatible(pty, &aty, ctx)
            && aty != *pty
            && !float_variant_admissible(pty, &aty, a, ctx)
        {
            return Err(TypeError::TypeMismatch {
                expected: format!("{}", pty),
                found: format!("{}", aty),
                context: format!("payload of '{}'", variant),
            });
        }
    }
    let mut type_args: Vec<Type> = params
        .iter()
        .map(|pn| {
            subst
                .get(pn)
                .cloned()
                .unwrap_or_else(|| Type::Custom(pn.clone()))
        })
        .collect();
    // Unify the remaining (unbound) params against the contextual type: the
    // caller's parameter type when the construction is an ARGUMENT (`classify(
    // Ok(A(7)))` against `Result<J, String>`), otherwise the enclosing defn's
    // return type. Without the argument-side expectation, `Ok(..)` keeps a free
    // error type and every such call site is a spurious mismatch — which is what
    // surfaced when intrinsic arguments started being typechecked (issue #133).
    let contextual = expected.or(ctx.current_output_type.as_ref());
    if let Some(out) = contextual {
        if let Type::Applied(base, out_args) = out {
            if base == enum_name && out_args.len() == type_args.len() {
                for (i, ta) in type_args.iter_mut().enumerate() {
                    let pn = &params[i];
                    let still_generic = matches!(ta, Type::Custom(n) if n == pn);
                    if still_generic {
                        *ta = out_args[i].clone();
                    }
                }
            }
        }
    }
    if type_args.is_empty() {
        Ok(Type::Custom(enum_name.to_string()))
    } else {
        Ok(Type::Applied(enum_name.to_string(), type_args))
    }
}

fn arithmetic_result_ty(
    ctx: &TypecheckContext,
    kind: &BinaryOpKind,
    lhs_ty: &Type,
    rhs_ty: &Type,
    lhs_str: &str,
) -> Result<Type, TypeError> {
    let binding = ctx.resolve_binary_op_binding(kind, lhs_ty, rhs_ty);
    match binding {
        Some(_) => {
            // 2026-12-23: an unsuffixed Float literal is binary32, but when
            // it meets a wider Float operand (Double/Float64), the arithmetic
            // result is the wider variant. This mirrors the backend's
            // `adapt_float_width_operands` promotion and keeps source-order
            // from choosing the width.
            let lhs_bits = float_storage_bits(ctx, lhs_ty);
            let rhs_bits = float_storage_bits(ctx, rhs_ty);
            match (lhs_bits, rhs_bits) {
                (Some(l), Some(r)) if l != r => Ok(if l > r {
                    lhs_ty.clone()
                } else {
                    rhs_ty.clone()
                }),
                _ => Ok(lhs_ty.clone()),
            }
        }
        None => Err(TypeError::InvalidOperation {
            operation: format!("'{}'", kind),
            type_name: lhs_str.to_string(),
        }),
    }
}

/// 2026-12-23: storage width of a Float-category type (binary16/32/64/80/128),
/// used only to choose the wider operand in Float arithmetic. None for
/// non-float types or unknown widths.
fn float_storage_bits(ctx: &TypecheckContext, ty: &Type) -> Option<u64> {
    if !ctx.operand_implements_protocol(ty, "Float") {
        return None;
    }
    let key = ty.universe_key()?;
    ctx.universe
        .get(key)
        .and_then(|rt| {
            ctx.casting_graph
                .compute_bits(ctx.universe, ty)
                .or(Some(rt.max_bits))
        })
        .or_else(|| ctx.type_max_bits.get(key).copied())
}

/// 2026-12-05 (issue #213): type-check a contract's two expressions.
///
/// Contracts were only ELABORATED, never INFERRED, so an ill-typed contract
/// body reached codegen: `x::Length` on an `Int`-typed receiver passed the
/// typechecker and then hit the Len reflection catch-all `panic!` in the
/// backend. Inference also routes every `::Target` through `resolve_reflect`
/// — the single authority for what a frame property means for a receiver type
/// — so the author gets the diagnostic the issue asks for instead of a crash.
///
/// Contract scope is wider than body scope, in three ways:
/// - generic type/size parameters are in scope (`[i < N]` on a `Vector<T, N>`,
///   where `N` is an implicit size parameter named only in the parameter types);
/// - `term` names the item's result, written in EITHER bracket
///   (`[term == 0 || term != 0]` is a precondition in `std/os/rand.bv`);
/// - `result` is its long-standing alias (`[entry!("build")][result == 0]`).
///   For an ARROWLESS item both stay polymorphic — a comparison defines them
///   from the other operand (see `infer_binary_op`), which is why they are only
///   bound when the item declares an output type.
fn check_contract_expressions(
    contract: &Contract,
    type_params: &[crate::ast::TypeParam],
    parameters: &[(String, Type)],
    ctx: &mut TypecheckContext,
) -> Result<(), TypeError> {
    // 2026-12-30: Boolean literals name no bindings. Only skip the
    // expression scope. Validation and proof still see both conditions.
    if literal_conditions(contract) {
        return Ok(());
    }
    let mut saved: Vec<(String, Option<Type>)> = Vec::new();
    // A declared output type gives `term`/`result` their real shape, so a
    // comparison against a wrong type is caught. BARE `term` on a tuple-typed
    // result names COMPONENT 0 (the prover's documented semantics — pinned by
    // `verify_bodies::tuple_result_tests::bare_term_names_the_first_component`),
    // so it binds to the first component, which is why `[term >= 0]` and
    // `[term.3 >= 0]` can both appear in one contract. An arrowless item leaves
    // them unbound, and the comparison hook adopts the other operand's type.
    let declared = ctx
        .current_output_type
        .clone()
        .filter(|t| !matches!(t, Type::Void));
    if let Some(ret) = declared {
        for name in ["term", "result"] {
            saved.push((
                name.to_string(),
                ctx.bindings.insert(name.to_string(), ret.clone()),
            ));
        }
    }
    for name in generic_contract_names(type_params, parameters) {
        if ctx.bindings.contains_key(&name) {
            continue;
        }
        saved.push((name.clone(), None));
        ctx.bindings.insert(name, Type::int());
    }
    let result = infer_expression(&contract.pre_condition, ctx)
        .and_then(|_| infer_expression(&contract.post_condition, ctx).map(|_| ()));
    for (name, prev) in saved.into_iter().rev() {
        match prev {
            Some(t) => {
                ctx.bindings.insert(name, t);
            }
            None => {
                ctx.bindings.remove(&name);
            }
        }
    }
    result
}

/// Every generic name a contract may name.
///
/// The declared type parameters plus any IMPLICIT size parameter — `Vector<T, N>`
/// names `N` only in the parameter types. Structural throughout: collected from
/// the parameter types' dimensions, never matched by name.
fn generic_contract_names(
    type_params: &[crate::ast::TypeParam],
    parameters: &[(String, Type)],
) -> Vec<String> {
    let mut names: Vec<String> = type_params.iter().map(|p| p.name.clone()).collect();
    for (_, ty) in parameters {
        collect_generic_names(ty, &mut names);
    }
    names
}

fn literal_conditions(contract: &Contract) -> bool {
    matches!(contract.pre_condition, Expr::Bool(_))
        && matches!(contract.post_condition, Expr::Bool(_))
}

/// 2026-12-19 (#317): collect the identifiers of an arithmetic dimension
/// expression for contract scope, matching `T[N]`'s named-dimension rule.
fn collect_dimension_expression_names(expr: &Expr, out: &mut Vec<String>) {
    match expr {
        Expr::Identifier(name) => push_unique(out, name),
        Expr::BinaryOp(_, left, right) => {
            collect_dimension_expression_names(left, out);
            collect_dimension_expression_names(right, out);
        }
        Expr::UnaryOp(_, inner) => collect_dimension_expression_names(inner, out),
        Expr::Cast(inner, _) => collect_dimension_expression_names(inner, out),
        _ => {}
    }
}

/// Push `name` unless already present (insertion order is deterministic).
fn push_unique(out: &mut Vec<String>, name: &str) {
    if !out.iter().any(|n| n == name) {
        out.push(name.to_string());
    }
}

/// Walk one type, collecting the names that must be in contract scope.
fn collect_generic_names(ty: &Type, out: &mut Vec<String>) {
    match ty {
        // `T[N]`: a named dimension is a size parameter.
        Type::Vector(elem, dims) => {
            collect_generic_names(elem, out);
            for d in dims {
                match d {
                    crate::ast::Dimension::Named(n, _) => push_unique(out, n),
                    crate::ast::Dimension::Expression(expr, _) => {
                        collect_dimension_expression_names(expr, out);
                    }
                    crate::ast::Dimension::Anonymous(_) => {}
                }
            }
        }
        // A fixed-size sequence's SIZE arguments are integers named only here
        // (`Vector<T, N>`): the first argument is the element, the rest are
        // dimensions. `Vector` is a fundamental (the bootstrap exception), not a
        // user-defined generic being special-cased.
        Type::Applied(base, args) | Type::Generic(base, args) => {
            let sized = base == "Vector" || base == "Array";
            for (i, arg) in args.iter().enumerate() {
                match arg {
                    Type::Custom(n) if sized && i > 0 => push_unique(out, n),
                    _ => collect_generic_names(arg, out),
                }
            }
        }
        Type::Ptr(inner) | Type::Task(inner) | Type::Dyn(inner) => {
            collect_generic_names(inner, out);
        }
        Type::Slice { element, .. } => collect_generic_names(element, out),
        Type::Tuple(items) | Type::Union(items) => {
            for item in items {
                collect_generic_names(item, out);
            }
        }
        Type::Function(params, ret) => {
            for p in params {
                collect_generic_names(p, out);
            }
            collect_generic_names(ret, out);
        }
        _ => {}
    }
}

// ── Op elaboration (Phase 5) ───────

// ── Op elaboration (Phase 5) ─────────────────────────────────────────

/// 2026-08-06 (Phase 5): rewrite every `BinaryOp` whose resolved binding is a
/// declared Function into `Expr::Call(fn, [l, r])`, so lowering invokes the
/// declared implementation instead of re-dispatching by operand type. Protocol
/// intrinsics stay as BinaryOp (their category-dispatch lowering is already
/// correct and benchmark-stable). Runs after typechecking so types are known;
/// mutates `items` in place. A declared op whose implementation target is not
/// a defined function is an error (was a silent link-time undefined symbol).
// module-private: CheckEnv is module-private — visibility must not exceed
// the parameter type (private_interfaces lint); the sole caller is in this file.
fn elaborate_ops(
    items: &mut [TopLevel],
    universe: &TypeUniverse,
    env: &CheckEnv,
) -> Vec<TypeError> {
    let mut errors = Vec::new();
    for item in items.iter_mut() {
        let mut ctx = make_typecheck_context(env, universe);
        match item {
            TopLevel::Definition(d) => {
                // 2026-10-21: elaboration must infer empty collection literals
                // with the same declared-result context as check_top_level.
                // Otherwise tuple accumulators become List<Int> when a generic
                // call is revisited. Keep both passes' inference inputs aligned.
                ctx.current_output_type = d.output_type.as_ref().map(output_type_to_type);
                for (name, ty) in &d.parameters {
                    ctx.bindings.insert(name.clone(), ty.clone());
                }
                ctx.known_facts
                    .extend(crate::proof_engine::callgate::facts_of(
                        &d.contract.pre_condition,
                    ));
                ctx.in_defn = true;
                ctx.param_names = d.parameters.iter().map(|(n, _)| n.clone()).collect();
                ctx.local_shadows.clear();
                elaborate_stmts(&mut d.body, &mut ctx, &mut errors);
                ctx.in_defn = false;
                elaborate_contract(&mut d.contract, &mut ctx, &mut errors);
            }
            TopLevel::Transaction(t) => {
                ctx.current_output_type = t.output_type.as_ref().map(output_type_to_type);
                for (name, ty) in &t.parameters {
                    ctx.bindings.insert(name.clone(), ty.clone());
                }
                let fact_base = ctx.known_facts.len();
                ctx.known_facts
                    .extend(crate::proof_engine::callgate::facts_of(
                        &t.contract.pre_condition,
                    ));
                ctx.param_names = t.parameters.iter().map(|(n, _)| n.clone()).collect();
                ctx.local_shadows.clear();
                elaborate_stmts(&mut t.body, &mut ctx, &mut errors);
                ctx.known_facts.truncate(fact_base);
                elaborate_contract(&mut t.contract, &mut ctx, &mut errors);
            }
            TopLevel::Statement(stmt) => elaborate_stmt(stmt, &mut ctx, &mut errors),
            TopLevel::Constant(c) => elaborate_expr(&mut c.expr, &mut ctx, &mut errors),
            TopLevel::Init(init) => {
                // Register the name so later statements can reference it, then
                // elaborate the seeding expr/body (like a const, but runtime).
                ctx.bindings.insert(init.name.clone(), init.ty.clone());
                if let Some(value) = &mut init.value {
                    elaborate_expr(value, &mut ctx, &mut errors);
                }
                elaborate_stmts(&mut init.body, &mut ctx, &mut errors);
            }
            _ => {}
        }
    }
    errors
}

fn elaborate_contract(
    contract: &mut Contract,
    ctx: &mut TypecheckContext,
    errors: &mut Vec<TypeError>,
) {
    if literal_conditions(contract) {
        return;
    }
    elaborate_expr(&mut contract.pre_condition, ctx, errors);
    // 2026-08-14: bind the declared output during postcondition
    // elaboration so term.Count#() resolves against the actual result.
    let term_ty = ctx.current_output_type.clone().unwrap_or(Type::void());
    let saved = ctx.bindings.insert("term".to_string(), term_ty);
    elaborate_expr(&mut contract.post_condition, ctx, errors);
    if let Some(prev) = saved {
        ctx.bindings.insert("term".to_string(), prev);
    } else {
        ctx.bindings.remove("term");
    }
}

fn elaborate_stmts(
    stmts: &mut [Statement],
    ctx: &mut TypecheckContext,
    errors: &mut Vec<TypeError>,
) {
    for stmt in stmts.iter_mut() {
        elaborate_stmt(stmt, ctx, errors);
    }
}

fn elaborate_stmt(stmt: &mut Statement, ctx: &mut TypecheckContext, errors: &mut Vec<TypeError>) {
    match stmt {
        Statement::Let {
            name,
            names,
            ty,
            expr,
            ..
        } => {
            if let Some(e) = expr {
                elaborate_expr(e, ctx, errors);
            }
            // Track the binding so later statements resolve its type (mirrors
            // infer_statement). Declared type wins; else infer the initializer.
            let bound_ty = ty
                .clone()
                .or_else(|| expr.as_ref().and_then(|e| infer_type_only(e, ctx).ok()));
            // Synthesized single-name lets can store only the primary name.
            let bound_names = if names.is_empty() {
                std::slice::from_ref(&*name)
            } else {
                names.as_slice()
            };
            declare_locals(ctx, bound_names, expr.as_ref());
            if let Some(t) = bound_ty {
                ctx.bindings
                    .extend(bound_names.iter().map(|n| (n.clone(), t.clone())));
            }
        }
        Statement::Assign(l, r) => {
            elaborate_expr(l, ctx, errors);
            elaborate_expr(r, ctx, errors);
            invalidate_assignment_facts(l, ctx);
        }
        Statement::ArrowAssign { value, .. } => elaborate_expr(value, ctx, errors),
        Statement::Term(Some(e))
        | Statement::Tail(e)
        | Statement::EndProgram(Some(e))
        | Statement::Rollback(Some(e)) => elaborate_expr(e, ctx, errors),
        Statement::Expression(e) | Statement::Gate(e) | Statement::Wait(e) => {
            elaborate_expr(e, ctx, errors)
        }
        Statement::Check(cond) => {
            elaborate_expr(cond, ctx, errors);
            ctx.known_facts
                .extend(crate::proof_engine::callgate::facts_of(cond));
        }
        Statement::Guarded(cond, body) => {
            elaborate_expr(cond, ctx, errors);
            let skipped = begin_guard(cond, ctx);
            elaborate_stmts(body, ctx, errors);
            finish_guard(cond, body, skipped, ctx);
        }
        Statement::Block(body)
        | Statement::SyncBlock(body)
        | Statement::Defer(body)
        | Statement::Mutex(body) => elaborate_stmts(body, ctx, errors),
        Statement::Foreach {
            item, list, body, ..
        } => elaborate_foreach(item, list, body, ctx, errors),
        _ => {}
    }
}

// 2026-10-21: operator elaboration needs the same declared element binding as
// type checking. Otherwise `result += [item as String]` loses its concat op
// and reaches codegen as integer addition of collection handles. Restore the
// lexical environment after the loop, including shadowed names and facts.
fn elaborate_foreach(
    item: &str,
    list: &mut Expr,
    body: &mut [Statement],
    ctx: &mut TypecheckContext,
    errors: &mut Vec<TypeError>,
) {
    elaborate_expr(list, ctx, errors);
    let list_ty = match infer_type_only(list, ctx) {
        Ok(ty) => ty,
        Err(error) => {
            errors.push(error);
            return;
        }
    };
    if let Some(range) = counted_range(list, &list_ty) {
        *list = range;
    } else if let Err(error) = call_literals::preserve_inferred_list(list, &list_ty, ctx) {
        errors.push(error);
        return;
    }
    let element = foreach_item_type(ctx, &list_ty);
    let exit = enter_foreach(ctx, item, element, list, body);
    elaborate_stmts(body, ctx, errors);
    leave_foreach(ctx, exit);
}

// 2026-12-17 (integer-bound shorthand, SPEC §11.4): a bare Int operand
// desugars to the half-open range `0..N`. Only a bare `Identifier` or
// `Decimal` whose type is Int qualifies — a String/array/collection
// operand is not Int-typed and is left to normal iteration. The rewrite
// must precede `foreach_range_facts` so the synthesized Range yields the
// correct loop bounds and proof facts (same as the explicit `0..N`).
fn counted_range(list: &Expr, ty: &Type) -> Option<Expr> {
    if *ty != Type::int() || !matches!(list, Expr::Identifier(_) | Expr::Decimal(_)) {
        return None;
    }
    Some(Expr::Range {
        start: Box::new(Expr::Decimal(0)),
        end: Box::new(list.clone()),
        inclusive: false,
    })
}

// 2026-12-27: loops share lexical frames with guarded bodies. Evaluate the
// iterable before hiding the outer name and restore declarations on every
// exit. Retire when all walks consume resolved declaration identities.
fn enter_foreach(
    ctx: &mut TypecheckContext,
    item: &str,
    ty: Type,
    list: &Expr,
    body: &[Statement],
) -> Vec<Expr> {
    use crate::proof_engine::callgate::mentions;
    // 2026-12-27: entry equalities license induction once. A backedge
    // invalidates facts about written roots even before the first statement.
    let assigned = crate::ast_helpers::collect_assigned_identifiers(body);
    let stable = |expr: &Expr| !assigned.iter().any(|name| mentions(expr, name));
    let mut exit = ctx
        .known_facts
        .iter()
        .filter(|f| stable(f))
        .cloned()
        .collect::<Vec<_>>();

    ctx.guard_bindings.enter();
    let item = item.to_owned();
    declare_locals(ctx, std::slice::from_ref(&item), None);
    ctx.bindings.insert(item.clone(), ty);
    ctx.foreach_depth += 1;
    let bounds = foreach_range_facts(list, &item);
    let valid = matches!(list, Expr::Range { start, end, .. }
        if !bounds.is_empty() && stable(start) && stable(end)
        && !mentions(start, &item) && !mentions(end, &item));
    let (pre, post) = if valid {
        foreach_counter_facts(list, &item, body, ctx, &assigned)
    } else {
        (Vec::new(), Vec::new())
    };
    ctx.known_facts.retain(stable);
    if valid {
        ctx.known_facts.extend(bounds);
    }
    ctx.known_facts.extend(pre);
    exit.extend(post);
    exit
}

fn leave_foreach(ctx: &mut TypecheckContext, exit: Vec<Expr>) {
    ctx.foreach_depth -= 1;
    leave_guard_bindings(ctx);
    ctx.known_facts = exit;
}

fn elaborate_expr(expr: &mut Expr, ctx: &mut TypecheckContext, errors: &mut Vec<TypeError>) {
    elaborate_expr_children(expr, ctx, errors);
    call_literals::elaborate(expr, ctx, errors);
}

fn elaborate_expr_children(
    expr: &mut Expr,
    ctx: &mut TypecheckContext,
    errors: &mut Vec<TypeError>,
) {
    match expr {
        Expr::Identifier(_) => {
            // 2026-08-06 (fix): closures are real first-class values now (a
            // let-bound lambda is a heap env block address in codegen), so a
            // Function-typed binding used as a value is legal. The typechecker
            // (infer_expression) still rejects a Function value where a
            // non-Function is required.
        }
        Expr::BinaryOp(kind, l, r) => {
            let lt = infer_type_only(l, ctx).unwrap_or(Type::int());
            let rt = infer_type_only(r, ctx).unwrap_or(Type::int());
            if let Some(OpBinding::Function(fn_name)) =
                ctx.resolve_binary_op_binding(kind, &lt, &rt)
            {
                // 2026-08-06 (diagnostics): the declared op's implementation
                // target must be a defined function — a typo would otherwise
                // surface as a link-time undefined symbol.
                if !ctx.has_function(&fn_name) {
                    errors.push(TypeError::InvalidOperation {
                        operation: format!("'{}'", kind),
                        type_name: format!(
                            "op target '{}' is not a defined function — declare it or fix the op binding",
                            fn_name
                        ),
                    });
                    elaborate_expr(l, ctx, errors);
                    elaborate_expr(r, ctx, errors);
                    return;
                }
                // Rewrite children bottom-up, then fold the op into a call to
                // the declared implementation.
                elaborate_expr(l, ctx, errors);
                elaborate_expr(r, ctx, errors);
                *expr = Expr::Call(fn_name, vec![(**l).clone(), (**r).clone()], None);
                return;
            }
            elaborate_expr(l, ctx, errors);
            elaborate_expr(r, ctx, errors);
        }
        Expr::Block(stmts) => with_expression_scope(ctx, |ctx| elaborate_stmts(stmts, ctx, errors)),
        Expr::If(c, t, e) => {
            elaborate_expr(c, ctx, errors);
            elaborate_expr(t, ctx, errors);
            if let Some(e) = e {
                elaborate_expr(e, ctx, errors);
            }
        }
        Expr::Match(scrut, arms) => elaboration_scope::expression_match(scrut, arms, ctx, errors),
        Expr::Call(_, args, _) => {
            for a in args.iter_mut() {
                elaborate_expr(a, ctx, errors);
            }
        }
        Expr::List(es) | Expr::Tuple(es) => {
            for e in es.iter_mut() {
                elaborate_expr(e, ctx, errors);
            }
        }
        Expr::StructLiteral { fields, .. } => {
            for (_, f) in fields.iter_mut() {
                elaborate_expr(f, ctx, errors);
            }
        }
        Expr::Index(o, i) => {
            elaborate_expr(o, ctx, errors);
            elaborate_expr(i, ctx, errors);
        }
        Expr::Slice {
            array,
            start,
            end,
            stride,
        } => {
            elaborate_expr(array, ctx, errors);
            for bound in [start, end, stride].into_iter().flatten() {
                elaborate_expr(bound, ctx, errors);
            }
        }
        Expr::Lambda(_, b) => elaborate_expr(b, ctx, errors),
        Expr::Cast(e, _)
        | Expr::IsType(e, _)
        | Expr::Consume(e)
        | Expr::Deref(e)
        | Expr::AddrOf(e)
        | Expr::Reflect(e, _, _)
        | Expr::Within(e, _) => elaborate_expr(e, ctx, errors),
        Expr::MethodCall(recv, _, args, _) => {
            elaborate_expr(recv, ctx, errors);
            for a in args.iter_mut() {
                elaborate_expr(a, ctx, errors);
            }
        }
        Expr::PluginIntercept { args, .. } => {
            for a in args.iter_mut() {
                elaborate_expr(a, ctx, errors);
            }
        }
        Expr::UnitLiteral { .. } => {}
        _ => {}
    }
}

/// 2026-08-25 (sized scalars): a DECIMAL literal inside the declared
/// width's value domain is admitted against a width-specialized operand —
/// the width makes the domain explicit, so this is not coercion: the
/// literal IS in range. `Bool<1>` admits true/false.
/// 2026-09-26 (E15 slice 1): a numeral literal is admitted against a
/// quantity fundamental — a declared type with an EXACT width (`spec
/// Bits: N` registering min==max, e.g. Volt/Amp/Ohm in the electronics
/// stdlib) — wherever the comparison appears. Same doctrine as
/// `literal_fits_sized`, one level up: the fundamental is Custom-typed,
/// not Constrained. A type with only the primordial fallback width
/// (min=0) admits nothing — an exact declared width is the contract.
fn numeral_admits_quantity(ty: &Type, expr: &Expr, universe: &TypeUniverse) -> bool {
    let Type::Custom(_) = ty else {
        return false;
    };
    let Some(k) = ty.universe_key() else {
        return false;
    };
    let Some(rt) = universe.get(k) else {
        return false;
    };
    if rt.min_bits == 0 || rt.min_bits != rt.max_bits {
        return false;
    }
    // Integer literals admit through the width domain; float literals are
    // f32-domain and admit against widths that hold one (>= 32) — a
    // narrower exact-width fundamental rejects them (the precision
    // contract, mirroring float_literal_fits).
    match decimal_value(expr) {
        Some(v) => {
            let unsigned = rt.properties.contains_key("Cast.UInt");
            value_fits_width(v, rt.max_bits as usize, unsigned)
        }
        None => rt.max_bits >= 32 && expr_literal_f32(expr).is_some(),
    }
}

fn literal_fits_sized(ty: &Type, expr: &Expr, universe: &TypeUniverse) -> bool {
    let Type::Constrained(inner, range) = ty else {
        return false;
    };
    if matches!(expr, Expr::Bool(_)) && matches!(inner.as_ref(), Type::Custom(b) if b == "Bool") {
        return true;
    }
    let Some(v) = decimal_value(expr) else {
        return false;
    };
    // 2026-12-06 (typed-asm plan C1): a numeric range admits a literal inside
    // its half-open bound — `let n: Int in 0..64 = 5` needs no guard proof
    // because the literal IS the proof.
    if let BitRange::Range(lo, hi) = range {
        return (*lo as i64) <= v && v < (*hi as i64);
    }
    let BitRange::Single(w) = range else {
        return false;
    };
    let unsigned = inner
        .universe_key()
        .and_then(|k| universe.get(k))
        .map(|rt| rt.properties.contains_key("Cast.UInt"))
        .unwrap_or(false);
    value_fits_width(v, *w, unsigned)
}

/// 2026-09-01 (plan float16-float-join-and-purge): does a Float literal
/// construct this narrow FLOAT-category type? True when the target's
/// category is Float AND the literal round-trips through the target width
/// exactly (f32→f16→f32 for 16-bit). The float twin of the int
/// width-admission: the precision contract narrows explicitly.
fn float_literal_fits(
    ty: &Type,
    expr: &Expr,
    universe: &crate::type_universe::TypeUniverse,
    type_max_bits: &HashMap<String, u64>,
) -> bool {
    // Bit-rooted flexible form is not a float target.
    if matches!(ty, Type::Bits(_)) {
        return false;
    }
    let Some(v) = expr_literal_f32(expr) else {
        return false;
    };
    // Target width from the type's OWN bits metadata (the MaxBits ladder —
    // the same key the casting graph's FloatWidth resolver reads).
    // 2026-09-02 (plan fundamental-parent-membership): typedefs absent from
    // the fresh typecheck universe fall back to the typechecker's collected
    // `spec Bits`/`MaxBits` map — the gate must not silently admit every
    // literal just because the universe cannot see the type.
    // 2026-11-09 (float-formats plan): width facts inherit through the base
    // chain (`type Float16: Half;` has no own bits but resolves 16).
    let own = ty.universe_key().and_then(|k| universe.get(k));
    let bits = own
        .and_then(|rt| {
            rt.properties
                .iter()
                .find_map(|(k, pv)| match (k.as_str(), pv) {
                    ("bits", crate::ast::PropertyValue::Int(n))
                    | ("maxbits", crate::ast::PropertyValue::Int(n)) => Some(*n as u32),
                    _ => None,
                })
        })
        .or_else(|| {
            // Walk bases: `Float16 -> Half -> (bits 16)`.
            let mut current = own;
            for _ in 0..64 {
                let rt = current?;
                let base = rt.base.trim_start_matches('#');
                let key = crate::casting::graph::CastingGraph::parse_protocol_base(base)?.0;
                if key == rt.name {
                    return None;
                }
                current = universe.get(&key);
                if let Some(rt) = current {
                    if let Some(n) =
                        rt.properties
                            .iter()
                            .find_map(|(k, pv)| match (k.as_str(), pv) {
                                ("bits", crate::ast::PropertyValue::Int(n))
                                | ("maxbits", crate::ast::PropertyValue::Int(n)) => Some(*n as u32),
                                _ => None,
                            })
                    {
                        return Some(n);
                    }
                }
            }
            None
        })
        .or_else(|| {
            ty.universe_key()
                .and_then(|k| type_max_bits.get(k))
                .map(|b| *b as u32)
        });
    match bits {
        // 16-bit target: f32→f16→f32 round-trip must be exact.
        Some(16) => f32_fits_f16(v),
        // 32/64-bit float targets admit every f32 literal; unknown → the
        // primordial f32 default admits it too.
        _ => true,
    }
}

/// The literal's f32 value (Float literals are stored as f64; the kernel
/// surface and SSBO storage are f32 — the admission gate checks the f32
/// form, which is what actually reaches the buffer).
fn expr_literal_f32(e: &Expr) -> Option<f32> {
    match e {
        Expr::Float(v) => Some(*v as f32),
        // 2026-11-09 (float-formats plan): integer literals are admissible
        // when exactly representable at the target's width (the zero/identity
        // initializer for an f16 accumulator is the motivating case).
        Expr::Decimal(n) => Some(*n as f32),
        Expr::UnitLiteral { value, unit } => {
            Some(crate::parser::quantity::literal_si(*value, unit) as f32)
        }
        _ => None,
    }
}

/// f32 → f16 → f32 round-trip exactness via IEEE-754 binary16 encoding
/// (round-to-nearest-even), no NaN/Inf subtleties for literals: NaN/Inf
/// literals pass through losslessly too.
fn f32_fits_f16(v: f32) -> bool {
    let bits = v.to_bits();
    let sign = (bits >> 16) & 0x8000;
    let exp = ((bits >> 23) & 0xff) as i32;
    let mant = bits & 0x007f_ffff;
    // NaN: exponent all ones (255), mantissa nonzero — representable.
    if exp == 255 {
        return mant != 0;
    }
    // ±Inf: representable.
    if exp == 255 {
        return true;
    }
    let unbiased = exp - 127;
    if unbiased > 15 {
        return false; // overflow → Inf in f16
    }
    if unbiased >= -14 {
        // Normal range: f16 mantissa is 10 bits; f32 mantissa is 23.
        // Exact iff the low 13 bits are zero (or the value is a f16
        // mantissa pattern).
        return mant & 0x0000_1fff == 0;
    }
    // Subnormal f16 range: -24 <= unbiased <= -15 (2^-24 smallest subnormal).
    if unbiased < -24 {
        return v == 0.0; // underflows to zero — only exact for ±0
    }
    // Subnormal: the implicit leading bit shifts the mantissa right.
    let shift = -unbiased - 10; // bits lost from the f32 mantissa
    // The value is exact iff the dropped bits are all zero.
    if shift >= 23 {
        return v == 0.0;
    }
    let lost = mant & ((1u32 << shift) - 1);
    lost == 0 // the sign bit always survives the round trip
}

/// Parsed decimal payload shared with the emitters. Its Rust storage width
/// is independent of the target word and of any explicit destination width.
pub(crate) type DecimalValue = i64;

fn decimal_value(e: &Expr) -> Option<DecimalValue> {
    match e {
        Expr::Decimal(n) => Some(*n),
        Expr::UnaryOp(UnaryOpKind::Neg, inner) => {
            decimal_value(inner).and_then(DecimalValue::checked_neg)
        }
        _ => None,
    }
}

/// Value domain of a w-bit integer: [0, 2^w) unsigned, [-2^(w-1), 2^(w-1))
/// signed.
pub(crate) fn value_fits_width(v: DecimalValue, w: usize, unsigned: bool) -> bool {
    if w == 0 || w > 64 {
        return false;
    }
    if unsigned {
        return v >= 0 && (w >= 63 || v < (1i64 << w));
    }
    if w >= 64 {
        return true;
    }
    let half = 1i64 << (w - 1);
    v >= -half && v < half
}

/// Does `bounded` carry the same type as `other` once its bound is erased?
///
/// 2026-12-06 (typed-asm plan C4): the operand-compatibility check compares
/// types by spelling, so a range-typed operand (`Int in 0..64`) would look
/// foreign next to a plain `Int`. Erasing the bound here keeps the rule "the
/// bound is a fact, never a representation" true at the one place that
/// compares spellings.
fn carrier_matches(bounded: &Type, other: &Type) -> bool {
    match bounded {
        // ONLY a range bound erases. `Int<8>` is a narrower representation,
        // so mixing it with a full-width Int stays an explicit cast (the
        // sized-scalar admission rule); `Range` is a fact about a value of
        // the carrier's own type, so it never changes the operator.
        Type::Constrained(carrier, BitRange::Range(_, _)) => carrier.as_ref() == other,
        _ => false,
    }
}

/// A POLYMORPHIC contract operand (issue #213 follow-up): a name that takes its
/// type from the value it is compared against, because it names no declared
/// symbol of its own.
///
/// Two cases, both structural rather than a name whitelist for its own sake:
/// - `null` — the null-value literal;
/// - `term` / `result` on an ARROWLESS item — the result has no declared type,
///   so `[term == greeting]` and `[result == 0]` define it from the other side.
///
/// A name that IS bound (a real parameter, an arrowed item's result) never
/// reaches here, so the typed case keeps its full check. Recognized solely by
/// `infer_binary_op`.
fn is_polymorphic_contract_operand(e: &Expr, ctx: &TypecheckContext) -> bool {
    match e {
        Expr::Identifier(n) if n == "null" => true,
        Expr::Identifier(n) if n == "term" || n == "result" => {
            match ctx.bindings.get(n) {
                // Unbound: an arrowless item's result, defined by the comparison.
                None => true,
                // Bound to a TUPLE: a BARE `term` names COMPONENT 0 (the
                // prover's documented semantics — pinned by
                // verify_bodies::tuple_result_tests::bare_term_names_the_first_component).
                // `term.N` is a projection and is not affected by this arm.
                Some(Type::Tuple(_)) => true,
                Some(_) => false,
            }
        }
        _ => false,
    }
}

/// The width a shift's LEFT operand occupies, in bits.
///
/// 2026-12-06 (typed-asm plan C4): derived from the type universe (or an
/// explicit `Int<N>` bound), never from a type name (Rule 19). An unknown
/// width falls back to the 64-bit word the ABI boxed every scalar at.
fn shift_operand_width(ty: &Type, ctx: &TypecheckContext) -> u64 {
    if let Type::Constrained(_, BitRange::Single(w)) = ty {
        return *w as u64;
    }
    ty.universe_key()
        .and_then(|k| ctx.universe.get(k))
        .map(|rt| rt.max_bits)
        .filter(|bits| *bits > 0)
        .unwrap_or(64)
}

/// Reject a shift count that is provably outside the operand width.
///
/// 2026-12-06 (typed-asm plan C4): two admissions, both proofs — a declared
/// range whose ceiling fits (`Int in 0..64`) and a literal inside the width.
/// Anything else is a runtime value the lowering must handle, so it passes
/// here and becomes total there.
fn check_shift_count(
    kind: &BinaryOpKind,
    lhs_ty: &Type,
    rhs_ty: &Type,
    rhs: &Expr,
    ctx: &TypecheckContext,
) -> Result<(), TypeError> {
    let width = shift_operand_width(lhs_ty, ctx);
    if width == 0 {
        return Ok(());
    }
    if let Type::Constrained(_, BitRange::Range(_, hi)) = rhs_ty {
        if *hi as u64 <= width {
            return Ok(());
        }
        return Err(shift_count_error(kind, width, &format!("{rhs_ty}")));
    }
    let Some(n) = decimal_value(rhs) else {
        return Ok(());
    };
    if n < 0 || (n as u64) >= width {
        return Err(shift_count_error(kind, width, &n.to_string()));
    }
    Ok(())
}

/// The diagnostic for an out-of-range shift count: what, why, and both fixes.
fn shift_count_error(kind: &BinaryOpKind, width: u64, count: &str) -> TypeError {
    TypeError::InvalidOperation {
        operation: format!("{kind}"),
        type_name: format!(
            "a shift count of {count} does not fit this {width}-bit operand — \
             valid counts are 0..{width}, and every target's shift \
             instruction is undefined at {width} or beyond. Use a smaller \
             count, or type the count `Int in 0..{width}` (or prove it with a \
             guard) so the bound is established once, where the value is made"
        ),
    }
}

/// SPEC §2.4 (2026-12-23): integer `/` and `%` require a nonzero divisor
/// proven on every path where the operation executes. A mixed numeric
/// operation with a Float operand lowers as float division and keeps IEEE
/// semantics. The proof uses the same dominating facts, constants and guards
/// as every other frontend obligation.
fn require_proven_nonzero_integer_divisor(
    kind: &BinaryOpKind,
    rhs: &Expr,
    lhs_ty: &Type,
    rhs_ty: &Type,
    ctx: &TypecheckContext,
) -> Result<(), TypeError> {
    if !matches!(kind, BinaryOpKind::Div | BinaryOpKind::Mod) {
        return Ok(());
    }
    // Mixed numeric operations with a Float operand lower as float division.
    // A declared user `op` has its own semantics and is elaborated to a call;
    // only the protocol integer operator takes this proof obligation.
    if ctx.operand_implements_protocol(lhs_ty, "Float")
        || ctx.operand_implements_protocol(rhs_ty, "Float")
    {
        return Ok(());
    }
    if !matches!(
        ctx.resolve_binary_op_binding(kind, lhs_ty, rhs_ty),
        Some(crate::ast::OpBinding::Intrinsic(_))
    ) {
        return Ok(());
    }
    let nonzero = Expr::BinaryOp(
        BinaryOpKind::Neq,
        Box::new(rhs.clone()),
        Box::new(Expr::Decimal(0)),
    );
    if prove_with_constants(&nonzero, ctx) == crate::proof_engine::callgate::Verdict::Proven {
        return Ok(());
    }
    Err(TypeError::UnprovenIntegerDivision {
        operation: format!("{}", kind),
        divisor: format!("{}", rhs),
        literal_zero: matches!(rhs, Expr::Decimal(0)),
    })
}

/// Infer the type of a binary operation.
fn infer_binary_op(
    kind: &BinaryOpKind,
    lhs: &Expr,
    rhs: &Expr,
    ctx: &mut TypecheckContext,
) -> Result<Type, TypeError> {
    // 2026-12-05 (issue #213 follow-up): `null` is the null-value literal and
    // is POLYMORPHIC — it takes the shape of whatever it is compared against,
    // as a null constant does in any typed language. A contract that tests a
    // closure parameter (`[f != null]`) names no declared symbol, so without
    // this the comparison could only be reported as an undefined variable.
    // Handled here, where the other operand's type is known, so a bare `null`
    // in any other position still reports an undefined variable.
    if matches!(
        kind,
        BinaryOpKind::Eq
            | BinaryOpKind::Neq
            | BinaryOpKind::Lt
            | BinaryOpKind::Gt
            | BinaryOpKind::Le
            | BinaryOpKind::Ge
    ) {
        if is_polymorphic_contract_operand(lhs, ctx) {
            infer_type_only(rhs, ctx)?;
            return Ok(Type::bool_());
        }
        if is_polymorphic_contract_operand(rhs, ctx) {
            infer_type_only(lhs, ctx)?;
            return Ok(Type::bool_());
        }
    }
    let lhs_ty = infer_type_only(lhs, ctx)?;
    // 2026-12-23 (SPEC §2.4 proof obligation): `&&` and `||` short-circuit, so
    // the right operand can use facts established by the left one. This is
    // what lets `when e != 0 && n / e > 0` and `e == 0 || n / e > 0` prove
    // their divisor without changing the runtime lowering.
    let rhs_ty = if matches!(kind, BinaryOpKind::And | BinaryOpKind::Or) {
        let base = ctx.known_facts.len();
        let extra = if matches!(kind, BinaryOpKind::And) {
            crate::proof_engine::callgate::facts_of(lhs)
        } else {
            crate::proof_engine::callgate::fallthrough_facts(lhs)
        };
        ctx.known_facts.extend(extra);
        let inferred = infer_type_only(rhs, ctx);
        ctx.known_facts.truncate(base);
        inferred?
    } else {
        infer_type_only(rhs, ctx)?
    };
    // 2026-11-09: aliases compare as their canonical format (Float16 == Half).
    let lhs_ty = ctx.canonical_alias(&lhs_ty);
    let rhs_ty = ctx.canonical_alias(&rhs_ty);

    // 2026-12-06 (typed-asm plan C4): a shift count is the one operand whose
    // domain is the OTHER operand's width — and the backend shift instruction
    // is undefined at or beyond it. A count the compiler can read is judged
    // here; a dynamic count is made total by the lowering (zero fill for
    // `<<`, sign fill for `>>`), so no program is ever UB.
    if matches!(kind, BinaryOpKind::Shl | BinaryOpKind::Shr) {
        check_shift_count(kind, &lhs_ty, &rhs_ty, rhs, ctx)?;
    }

    // Check type compatibility
    let lhs_str = format!("{}", lhs_ty);
    let rhs_str = format!("{}", rhs_ty);

    // Determine result type
    let result_ty = match kind {
        BinaryOpKind::Eq
        | BinaryOpKind::Neq
        | BinaryOpKind::Lt
        | BinaryOpKind::Gt
        | BinaryOpKind::Le
        | BinaryOpKind::Ge => Type::bool_(),
        BinaryOpKind::And | BinaryOpKind::Or => Type::bool_(),
        _ => {
            // Arithmetic/bitwise: return LHS type
            // Check via operator resolution
            // 2026-08-03 (operator-resolution fix): resolution order is
            //   declared (own + parents) → protocol bindings.
            // A type declaring `op Add(Float)`/`op Add(Float)` authorizes
            // mixed arithmetic; a custom `MyNum : Int` with no declared op
            // inherits Int's protocol binding (Add → AddI64#). Only the
            // protocol bindings are hardcoded — keyed by category, never by
            // type name. Same-type custom ops now resolve here too.
            arithmetic_result_ty(ctx, kind, &lhs_ty, &rhs_ty, &lhs_str)?
        }
    };

    let literal_admitted = binary_admission((lhs, &lhs_ty), (rhs, &rhs_ty), ctx);

    if kind.is_comparison() || kind.is_logical() {
        if lhs_str != rhs_str && !literal_admitted {
            return Err(TypeError::TypeMismatch {
                expected: lhs_str,
                found: rhs_str,
                context: format!("binary op '{}'", kind),
            });
        }
    } else if lhs_str != rhs_str && !literal_admitted {
        // 2026-07-31: No implicit numeric coercion — `Int * Float` is a TYPE
        // ERROR unless the LHS (or RHS) type declares a cross-type / cross-
        // protocol operator overload (`op Mul(Float)` / `op Mul(Float)`). The
        // old behavior silently bitcast the Int to Float, producing garbage
        // (accumulator_flush `(count % 101) * 0.5` summed ~0). Add an explicit
        // `as Float` / `as Int` cast, or declare the overload. AGENTS.md:
        // "All type reinterpretations must be explicit via `as` casts."
        if !ctx.has_cross_type_overload(&format!("{}", kind), &lhs_ty, &rhs_ty) {
            return Err(TypeError::TypeMismatch {
                expected: lhs_str,
                found: rhs_str,
                context: format!(
                    "binary op '{}' — no implicit Int/Float coercion and no \
                     cross-type `op` overload; add an explicit `as` cast",
                    kind
                ),
            });
        }
    }

    // SPEC 2.4 (2026-12-23): a well-typed integer `/` or `%` carries a
    // nonzero-divisor proof obligation. Float operations keep IEEE semantics.
    require_proven_nonzero_integer_divisor(kind, rhs, &lhs_ty, &rhs_ty, ctx)?;

    Ok(result_ty)
}

// 2027-01-01: share literal and carrier admission with range patterns.
// Re-inferring the subject for every comparison could repeat flow changes.
// Keep this shared until typed HIR owns comparison admission.
fn binary_admission(
    (lhs, lhs_ty): (&Expr, &Type),
    (rhs, rhs_ty): (&Expr, &Type),
    ctx: &TypecheckContext,
) -> bool {
    // 2026-08-25 (sized scalars): a fitting literal is IN the specialized
    // domain — `n + 1`, `[n < 15]` on Int8 — no coercion, no overload needed.
    // 2026-09-26 (E15): the same admission over quantity fundamentals
    // (`spec Bits`-rooted declared types — Volt/Amp/Ohm) in EVERY
    // comparison position: a node body obligation is the same surface as a
    // postcondition (2026-09-11 fundamentals doctrine, Phase B2).
    literal_fits_sized(lhs_ty, rhs, ctx.universe)
        || literal_fits_sized(rhs_ty, lhs, ctx.universe)
        || numeral_admits_quantity(lhs_ty, rhs, ctx.universe)
        || numeral_admits_quantity(rhs_ty, lhs, ctx.universe)
        // 2026-11-20 (wave-6 W6-2, index types): an index-typed operand
        // admits a plain-Int literal on the other side — the arithmetic
        // result is the plain carrier type (the index does not stay
        // bounded through arithmetic), so `xs[i - 1]` is the canonical
        // last-element read. Without this the UInt-vs-Int spelling check
        // would reject it.
        || matches!(lhs_ty, Type::IndexIn(_, _))
        || matches!(rhs_ty, Type::IndexIn(_, _))
        // 2026-12-06 (typed-asm plan C4): a bounded value acts as its CARRIER
        // in arithmetic from either side — the bound is a fact about the
        // value, not a second representation, so `x << n` with
        // `n: Int in 0..64` is the plain-Int operator. The result type is the
        // carrier (a sum of bounded values is not bounded).
        || carrier_matches(lhs_ty, rhs_ty)
        || carrier_matches(rhs_ty, lhs_ty)
}

/// Infer the type of a unary operation.
fn infer_unary_op(
    kind: &UnaryOpKind,
    expr: &Expr,
    ctx: &mut TypecheckContext,
) -> Result<Type, TypeError> {
    let ty = infer_type_only(expr, ctx)?;
    match kind {
        UnaryOpKind::Neg => {
            let type_str = format!("{}", ty);
            if ctx.operand_implements_protocol(&ty, "Int")
                || ctx.operand_implements_protocol(&ty, "Float")
            {
                Ok(ty)
            } else {
                Err(TypeError::InvalidOperation {
                    operation: "negate".into(),
                    type_name: type_str,
                })
            }
        }
        UnaryOpKind::Not | UnaryOpKind::BitNot => {
            Ok(ty) // Simplified
        }
    }
}

/// Infer the type of an if expression.
fn infer_if(
    cond: &Expr,
    then: &Expr,
    else_: &Option<Box<Expr>>,
    ctx: &mut TypecheckContext,
) -> Result<Type, TypeError> {
    let cond_ty = infer_type_only(cond, ctx)?;
    let cond_str = format!("{}", cond_ty);
    if cond_str != "Bool" {
        return Err(TypeError::TypeMismatch {
            expected: "Bool".into(),
            found: cond_str,
            context: "if condition".into(),
        });
    }
    let then_ty = infer_type_only(then, ctx)?;
    if let Some(else_) = else_ {
        let else_ty = infer_type_only(else_, ctx)?;
        // Both branches should return the same type
        let then_str = format!("{}", then_ty);
        let else_str = format!("{}", else_ty);
        if then_str != else_str {
            return Err(TypeError::TypeMismatch {
                expected: then_str,
                found: else_str,
                context: "if/else branches".into(),
            });
        }
        Ok(then_ty)
    } else {
        Ok(then_ty)
    }
}

/// Infer the type of a match expression.
fn infer_match(
    expr: &Expr,
    arms: &[MatchArm],
    ctx: &mut TypecheckContext,
) -> Result<Type, TypeError> {
    let matched_ty = infer_type_only(expr, ctx)?;
    // ── 2026-08-22 (spec-conformance plan Phase 4, SPEC §11.3) ──────────
    // Match semantics engine: exhaustiveness over closed domains,
    // unreachable-arm rejection, arm-result compatibility. Replaces the
    // first-arm-type stub (and the Phase 3 interim binding-only pass).

    // 1. The coverage domain. Closed = every value is accounted for by
    //    naming its member: structural sums (their members) and nominal
    //    enums (their `__variant_*` slots). Everything else is open and
    //    requires an unguarded fallback unless interval coverage is proven.
    let domain: MatchDomain = match_domain_of(&matched_ty, ctx);

    let mut covered: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut saw_catchall = range_patterns::covers(expr, arms, ctx);
    let mut result_ty: Option<Type> = None;

    let entry_facts = ctx.known_facts.clone();
    for arm in arms {
        // 2026-10-26: arm-local facts must not leak into sibling arms. A
        // terminating guard in one arm (e.g. `when discard { term ... }`)
        // otherwise refutes the opposite guard in the next arm.
        let mut binds: Vec<(String, Type)> = Vec::new();

        range_patterns::check(&arm.pattern, expr, &matched_ty, ctx)?;
        // 2a. Pattern-level checks + coverage contribution.
        match &arm.pattern {
            crate::ast::Pattern::Wildcard | crate::ast::Pattern::Binding(_) => {
                // A guard makes the catch-all conditional; only an unguarded
                // wildcard/binding closes exhaustiveness.
                if arm.guard.is_none() {
                    saw_catchall = true;
                }
            }
            crate::ast::Pattern::TypedBinding(name, member) => {
                if !is_sum_member(&matched_ty, member) {
                    return Err(TypeError::InvalidOperation {
                        operation: format!(
                            "match arm binds '{name}: {}' — not a member of {}",
                            member, matched_ty
                        ),
                        type_name: format!("{}", matched_ty),
                    });
                }
                let id = format!("{}", member);
                if covered.contains(&id) {
                    return Err(unreachable_arm(&id, matched_ty.clone()));
                }
                if arm.guard.is_none() {
                    covered.insert(id);
                }
            }
            crate::ast::Pattern::EnumVariant(name, subpats) => {
                // 2026-08-26 (qualified enum paths): the domain lists BARE
                // variant names; a qualified pattern normalizes to its last
                // segment for the declaration/uniqueness checks.
                let bare_name = name.rsplit("::").next().unwrap_or(name).to_string();
                if let MatchDomain::Enum(variants) = &domain {
                    if !variants.contains(&bare_name) {
                        return Err(TypeError::InvalidOperation {
                            operation: format!(
                                "match arm names variant '{}' which '{}' does not declare \
                                 (declared: {})",
                                name,
                                matched_ty,
                                variants.join(", ")
                            ),
                            type_name: format!("{}", matched_ty),
                        });
                    }
                }
                if covered.contains(&bare_name) {
                    return Err(unreachable_arm(&bare_name, matched_ty.clone()));
                }
                if arm.guard.is_none() {
                    covered.insert(bare_name);
                }
                // 2026-08-23 (enum construction): Binding sub-patterns bind
                // the variant's PAYLOAD members, typed from the __variant_
                // slot's tuple (generic params stay raw — bodies that merely
                // return them are fine; deeper uses go through inference).
                let base_name = match &matched_ty {
                    Type::Applied(n, _) | Type::Custom(n) => n.clone(),
                    other => format!("{}", other),
                };
                let params_of: Vec<String> =
                    ctx.type_params.get(&base_name).cloned().unwrap_or_default();
                if let Some(slots) = ctx.type_slots.get(&base_name) {
                    // 2026-08-26 (qualified enum paths): pattern names may be
                    // qualified (`Res::Ok`) — the SLOT is keyed bare.
                    let bare_name = name.rsplit("::").next().unwrap_or(name);
                    if let Some(slot) = slots
                        .iter()
                        .find(|s| s.name == format!("__variant_{bare_name}"))
                    {
                        let payload: Vec<Type> = match &slot.ty {
                            Type::Tuple(elems) => elems.clone(),
                            one => vec![one.clone()],
                        };
                        // Substitute the enum's type params with the
                        // scrutinee's concrete args (Result<Int,_> ⇒ T=Int).
                        let mut subst: std::collections::HashMap<String, Type> =
                            std::collections::HashMap::new();
                        if let Type::Applied(_, args) = &matched_ty {
                            for (pn, at) in params_of.iter().zip(args.iter()) {
                                subst.insert(pn.clone(), at.clone());
                            }
                        }
                        for (sp, pty) in subpats.iter().zip(payload.iter()) {
                            if let crate::ast::Pattern::Binding(bn) = sp {
                                let resolved = substitute_type(pty, &subst);
                                binds.push((bn.clone(), resolved));
                            }
                        }
                    }
                }
            }
            crate::ast::Pattern::Literal(lit) => {
                // Bool literals close their half of the two-member domain;
                // other literals contribute nothing to exhaustiveness.
                if let Expr::Bool(b) = lit {
                    covered.insert(b.to_string());
                }
            }
            _ => {}
        }

        // 2b. Bind pattern names for the arm body, then infer it.
        match &arm.pattern {
            crate::ast::Pattern::TypedBinding(name, member) => {
                binds.push((name.clone(), (**member).clone()));
            }
            crate::ast::Pattern::Binding(name) => {
                binds.push((name.clone(), matched_ty.clone()));
            }
            _ => {}
        }
        let (guard_ty, ty) = infer_arm_values(arm, &binds, ctx);
        retain_entry_facts(&mut ctx.known_facts, &entry_facts);
        if let Some(guard_ty) = guard_ty {
            let guard_ty = guard_ty?;
            if !types_compatible(&Type::bool_(), &guard_ty, ctx) {
                return Err(TypeError::TypeMismatch {
                    expected: "Bool".into(),
                    found: format!("{}", guard_ty),
                    context: "match arm guard condition".into(),
                });
            }
        }
        let ty = ty?;

        // 3. Arm-result compatibility (SPEC §11.3): all arm bodies must have
        //    compatible types; the first non-() type is authoritative.
        //    2026-08-22 (Phase 3b): arms yielding DIFFERENT members are
        //    compatible when the contextual expected type is the union that
        //    contains them (`term match b { true => 7, false => "s" }` inside
        //    `-> Int | String`).
        match &result_ty {
            None => result_ty = Some(ty),
            Some(prev) => {
                if *prev != ty && ty != Type::void() && *prev != Type::void() {
                    let union_ctx = ctx
                        .current_output_type
                        .as_ref()
                        .map(|out| {
                            types_compatible(out, prev, ctx) && types_compatible(out, &ty, ctx)
                        })
                        .unwrap_or(false);
                    if !union_ctx {
                        return Err(TypeError::TypeMismatch {
                            expected: format!("{}", prev),
                            found: format!("{}", ty),
                            context: "match arm results must be compatible".into(),
                        });
                    }
                }
                if *prev == Type::void() && ty != Type::void() {
                    result_ty = Some(ty);
                }
            }
        }
    }

    // 4. Exhaustiveness (SPEC §11.3): a CLOSED scrutinee must cover every
    //    member or end with `_`. An OPEN scrutinee needs proof or a fallback —
    //    literal arms alone can never account for the whole domain. A
    //    guarded arm never closes coverage (its condition is unknown), so
    //    only unguarded contributions count toward exhaustiveness.
    match &domain {
        MatchDomain::Closed(items) => {
            if !saw_catchall {
                let missing: Vec<String> = items
                    .iter()
                    .filter(|i| !covered.contains(*i))
                    .map(|i| i.clone())
                    .collect();
                if !missing.is_empty() {
                    return Err(TypeError::InvalidOperation {
                        operation: format!(
                            "non-exhaustive match on {} — no arm covers: {}",
                            matched_ty,
                            missing.join(", ")
                        ),
                        type_name: format!("add those arms or a trailing `_ =>` fallback"),
                    });
                }
            }
        }
        MatchDomain::Enum(items) => {
            // 2026-08-23: enums are CLOSED over their declared variants —
            // coverage works exactly like structural sums.
            if !saw_catchall {
                let missing: Vec<String> = items
                    .iter()
                    .filter(|i| !covered.contains(*i))
                    .map(|i| i.clone())
                    .collect();
                if !missing.is_empty() {
                    return Err(TypeError::InvalidOperation {
                        operation: format!(
                            "non-exhaustive match on {} — no arm covers: {}",
                            matched_ty,
                            missing.join(", ")
                        ),
                        type_name: "add those arms or a trailing `_ =>` fallback".into(),
                    });
                }
            }
        }
        MatchDomain::Open => {
            if !saw_catchall {
                return Err(TypeError::InvalidOperation {
                    operation: format!(
                        "non-exhaustive match on {} — an open scrutinee requires a \
                         trailing `_ =>` fallback",
                        matched_ty
                    ),
                    type_name: "match".into(),
                });
            }
        }
    }

    Ok(result_ty.unwrap_or_else(Type::void))
}

// A bound or guard may have killed an earlier fact. A length-only
// rollback would then let its replacement escape to the next arm.
// Restore by identity until facts are versioned in HIR (2027-01-01).
fn retain_entry_facts(current: &mut Vec<Expr>, entry: &[Expr]) {
    if current.starts_with(entry) {
        current.truncate(entry.len());
    } else {
        current.retain(|fact| entry.contains(fact));
    }
}

// 2027-01-01: an arm binder may hide a parameter with the same type.
// Its entry inequalities belong to the outer binding. Retire the mask
// when callgate facts carry HIR binding IDs.
fn infer_arm_values(
    arm: &MatchArm,
    binds: &[(String, Type)],
    ctx: &mut TypecheckContext,
) -> (Option<Result<Type, TypeError>>, Result<Type, TypeError>) {
    let mut saved = Vec::new();
    let mut hidden = Vec::new();
    for (n, t) in binds {
        ctx.known_facts.retain(|f| {
            if !crate::proof_engine::callgate::mentions(f, n) {
                return true;
            }
            hidden.push(f.clone());
            false
        });
        saved.push((
            n.clone(),
            ctx.bindings.insert(n.clone(), t.clone()),
            ctx.local_shadows.insert(n.clone()),
        ));
    }
    let guard_ty = arm.guard.as_ref().map(|guard| infer_type_only(guard, ctx));
    let ty = infer_type_only(&arm.body, ctx);
    for (n, prev, fresh) in saved.into_iter().rev() {
        ctx.known_facts
            .retain(|f| !crate::proof_engine::callgate::mentions(f, &n));
        if fresh {
            ctx.local_shadows.remove(&n);
        }
        crate::ast_helpers::restore_binding(&mut ctx.bindings, &n, prev);
    }
    ctx.known_facts.extend(hidden);
    (guard_ty, ty)
}

/// The coverage domain of a match scrutinee (SPEC §11.3).
enum MatchDomain {
    /// Every value names exactly one of these members.
    Closed(Vec<String>),
    /// Enum: closed over declared variants (`__variant_*` slots).
    Enum(Vec<String>),
    /// No closed domain — `_` required for exhaustiveness.
    Open,
}

fn match_domain_of(ty: &Type, ctx: &TypecheckContext) -> MatchDomain {
    match ty {
        Type::Union(members) => {
            MatchDomain::Closed(members.iter().map(|m| format!("{}", m)).collect())
        }
        // 2026-08-22 (Phase 4): Bool is a two-member closed domain.
        Type::Custom(n) if n == "Bool" => {
            MatchDomain::Closed(vec!["true".to_string(), "false".to_string()])
        }
        Type::Custom(name) => {
            enum_variants(ctx, name).map_or(MatchDomain::Open, |v| MatchDomain::Enum(v))
        }
        Type::Applied(base, _) => {
            enum_variants(ctx, base).map_or(MatchDomain::Open, |v| MatchDomain::Enum(v))
        }
        _ => MatchDomain::Open,
    }
}

fn enum_variants(ctx: &TypecheckContext, name: &str) -> Option<Vec<String>> {
    let slots = ctx.type_slots.get(name)?;
    let variants: Vec<String> = slots
        .iter()
        .filter_map(|s| s.name.strip_prefix("__variant_").map(|v| v.to_string()))
        .collect();
    (!variants.is_empty()).then_some(variants)
}

/// Is `member` acceptable inside a sum-typed scrutinee? Unions list their
/// members structurally; enums admit their own name (variant dispatch goes
/// through EnumVariant patterns, but `r: Result` bindings stay legal).
fn is_sum_member(scrutinee: &Type, member: &Type) -> bool {
    match scrutinee {
        Type::Union(members) => members.iter().any(|m| m == member),
        other => other == member,
    }
}

fn unreachable_arm(what: &str, scrutinee: Type) -> TypeError {
    TypeError::InvalidOperation {
        operation: format!("unreachable match arm: '{what}' is already covered by an earlier arm"),
        type_name: format!("{}", scrutinee),
    }
}

/// Record the facts a call result establishes. Only `let r = f(args)` can
/// name the result; the callee postcondition is substituted with the actual
/// arguments and `term := r`. Kept shared by inference and op elaboration so
/// the two walkers see the same fact state.
/// Contract and full argument list for a call-shaped expression. A method
/// call resolves `Type::method` first (the receiver's concrete member) and
/// falls back to the bare method name; the receiver is parameter 0.
fn call_site(
    expr: &Expr,
    ctx: &mut TypecheckContext,
) -> Option<(crate::proof_engine::callgate::FnContract, Vec<Expr>)> {
    match expr {
        Expr::Call(callee, args, _) => {
            let contract = ctx.fn_contracts.get(callee)?;
            Some((contract.clone(), args.clone()))
        }
        Expr::MethodCall(receiver, name, args, _) => {
            let mut full = vec![(**receiver).clone()];
            full.extend(args.iter().cloned());
            let typed = infer_type_only(receiver, ctx)
                .ok()
                .map(|ty| format!("{}::{}", ty, name));
            let contract = typed
                .and_then(|key| ctx.fn_contracts.get(&key))
                .or_else(|| ctx.fn_contracts.get(name))?;
            Some((contract.clone(), full))
        }
        _ => None,
    }
}

struct OuterLocal {
    ty: Option<Type>,
    consumed: bool,
    shadows_constant: bool,
}

struct SkippedGuard {
    facts: Vec<Expr>,
    consumed: std::collections::HashSet<String>,
}

// 2026-12-27: evaluate the initializer against the old declaration. A
// rebinding revives only the new local. A name-only proof cannot express
// equality between two versions of x in let x = x + 1.
fn declare_locals(ctx: &mut TypecheckContext, names: &[String], init: Option<&Expr>) {
    use crate::proof_engine::callgate::{initializer_equality, initializer_fact, mentions};
    for name in names {
        ctx.guard_bindings.declare(name, || OuterLocal {
            ty: ctx.bindings.get(name).cloned(),
            consumed: ctx.consumed_locals.contains(name),
            shadows_constant: ctx.local_shadows.contains(name),
        });
        ctx.consumed_locals.remove(name);
        if ctx.constant_defs.contains_key(name) {
            ctx.local_shadows.insert(name.clone());
        }
        // 2026-10-19 (contract tiers): kill facts mentioning rebound names
        // before deriving any facts about the new bindings.
        ctx.known_facts.retain(|f| !mentions(f, name));
    }
    let Some(init) = init else { return };
    if names.iter().any(|name| mentions(init, name)) {
        return;
    }
    if let [name] = names {
        ctx.known_facts.extend(initializer_fact(name, init));
        ctx.known_facts.extend(initializer_equality(name, init));
    }
    record_call_post_facts(Some(init), names, ctx);
}

// 2026-12-28: an expression block may end in a value that uses its
// last local. Restore the outer declarations after computing that value,
// including on an inference error. Share this until HIR owns these scopes.
fn with_expression_scope<T>(
    ctx: &mut TypecheckContext,
    visit: impl FnOnce(&mut TypecheckContext) -> T,
) -> T {
    ctx.guard_bindings.enter();
    let result = visit(ctx);
    leave_guard_bindings(ctx);
    result
}

fn leave_guard_bindings(ctx: &mut TypecheckContext) {
    use crate::ast_helpers::{restore_binding, restore_membership};
    for (name, outer) in ctx.guard_bindings.leave() {
        restore_binding(&mut ctx.bindings, &name, outer.ty);
        restore_membership(&mut ctx.local_shadows, &name, outer.shadows_constant);
        restore_membership(&mut ctx.consumed_locals, &name, outer.consumed);
        ctx.known_facts
            .retain(|fact| !crate::proof_engine::callgate::mentions(fact, &name));
    }
}

/// Facts available if a guard is skipped. Keep the two paths separate until
/// the join because statements in the taken path can kill earlier facts.
fn begin_guard(cond: &Expr, ctx: &mut TypecheckContext) -> SkippedGuard {
    ctx.guard_bindings.enter();
    let mut skipped = ctx.known_facts.clone();
    skipped.extend(crate::proof_engine::callgate::fallthrough_facts(cond));
    ctx.known_facts
        .extend(crate::proof_engine::callgate::facts_of(cond));
    SkippedGuard {
        facts: skipped,
        consumed: ctx.consumed_locals.clone(),
    }
}

fn finish_guard(cond: &Expr, body: &[Statement], edge: SkippedGuard, ctx: &mut TypecheckContext) {
    leave_guard_bindings(ctx);
    let skipped = edge.facts;
    use crate::proof_engine::callgate::{Verdict, prove_precondition};

    // 2026-11-22: endprogram, trap and halt exit in all callable kinds.
    // Defn term follows its postcondition rules. A txn or node term may
    // converge and resume, so it cannot establish the skipped guard.
    let defn = ctx.in_defn;
    let bare_term_exits = defn && current_defn_post_is_vacuous(ctx);
    let exits = body
        .iter()
        .any(|stmt| exits_guard(stmt, defn, bare_term_exits));
    if exits || matches!(cond, Expr::Bool(false)) {
        ctx.consumed_locals = edge.consumed;
        ctx.known_facts = skipped;
        return;
    }
    if matches!(cond, Expr::Bool(true)) {
        return;
    }

    // A read requires availability on both continuing paths.
    ctx.consumed_locals.extend(edge.consumed);

    // 2026-12-26: a prefix length can retain a taken-path fact after an
    // assignment kills an incoming fact. Join by entailment across paths.
    // Include candidates from both paths so a common weaker bound survives.
    let taken = std::mem::take(&mut ctx.known_facts);
    let common = |fact: &Expr, other: &[Expr]| {
        other.contains(fact) || prove_precondition(fact, other) == Verdict::Proven
    };
    ctx.known_facts
        .extend(skipped.iter().filter(|fact| common(fact, &taken)).cloned());
    for fact in taken {
        if !ctx.known_facts.contains(&fact) && common(&fact, &skipped) {
            ctx.known_facts.push(fact);
        }
    }
}

// A guard's final expression can be discarded. Callable output totality also
// admits implicit value tails, so it is too broad for this fall-through check.
fn exits_guard(stmt: &Statement, defn: bool, bare_term_exits: bool) -> bool {
    match stmt {
        Statement::EndProgram(_) | Statement::Trap | Statement::Halt => true,
        Statement::Term(Some(_)) | Statement::Tail(_) => defn,
        Statement::Term(None) => bare_term_exits,
        Statement::Block(body) => body
            .iter()
            .any(|stmt| exits_guard(stmt, defn, bare_term_exits)),
        _ => false,
    }
}

fn invalidate_assignment_facts(lhs: &Expr, ctx: &mut TypecheckContext) {
    let mut root = lhs;
    while let Expr::Field(base, _) | Expr::Index(base, _) = root {
        root = base;
    }
    if let Expr::Identifier(name) = root {
        ctx.known_facts
            .retain(|fact| !crate::proof_engine::callgate::mentions(fact, name));
    }
}

fn record_call_post_facts(expr: Option<&Expr>, names: &[String], ctx: &mut TypecheckContext) {
    let Some((contract, args)) = expr.and_then(|e| call_site(e, ctx)) else {
        return;
    };
    let facts = match names {
        [] => return,
        [name] if name == "_" => return,
        [name] => crate::proof_engine::callgate::post_facts(&contract, &args, name),
        components => {
            crate::proof_engine::callgate::post_facts_components(&contract, &args, components)
        }
    };
    ctx.known_facts.extend(facts);
}

/// 2026-10-26: collect identifier assignments in a loop body. Nested foreach
/// assignments are recorded separately so counter induction can reject them.
fn collect_loop_assignments(
    stmts: &[Statement],
    nested: bool,
    out: &mut Vec<(String, Expr, bool)>,
) {
    for st in stmts {
        match st {
            Statement::Assign(Expr::Identifier(name), rhs) => {
                out.push((name.clone(), rhs.clone(), nested));
            }
            Statement::ArrowAssign {
                target: Some(t), ..
            } => {
                if let Expr::Identifier(name) = t.as_ref() {
                    out.push((name.clone(), Expr::Bool(false), nested));
                }
            }
            Statement::Block(body) | Statement::Guarded(_, body) => {
                collect_loop_assignments(body, nested, out);
            }
            Statement::Foreach { body, .. } => {
                collect_loop_assignments(body, true, out);
            }
            _ => {}
        }
    }
}

// 2026-12-27: recover a positive lower bound across a bounded number
// of backedges. Use checked arithmetic within the narrowest supported
// Int ABI (32 bits), never a wrapping host result. Replace with typed
// HIR range evidence once available during checking.
fn positive_recurrence(
    ctx: &TypecheckContext,
    name: &str,
    rhs: &Expr,
    start: &Expr,
    end: &Expr,
) -> Option<Expr> {
    let (Expr::Decimal(first), Expr::Decimal(limit)) = (start, end) else {
        return None;
    };
    let visits = i32::try_from(*limit)
        .ok()?
        .checked_sub(i32::try_from(*first).ok()?)?;
    let Expr::BinaryOp(op, left, right) = rhs else {
        return None;
    };
    let ty = ctx.bindings.get(name)?;
    if ty != &Type::int()
        || visits <= 0
        || !matches!(
            ctx.resolve_binary_op_binding(op, ty, ty),
            Some(crate::ast::OpBinding::Intrinsic(_))
        )
    {
        return None;
    }
    let factor = match (left.as_ref(), right.as_ref()) {
        (Expr::Identifier(n), Expr::Decimal(k)) if n == name => i32::try_from(*k).ok()?,
        (Expr::Decimal(k), Expr::Identifier(n)) if n == name && *op != BinaryOpKind::Sub => {
            i32::try_from(*k).ok()?
        }
        _ => return None,
    };
    let initial = ctx.known_facts.iter().find_map(|fact| match fact {
        Expr::BinaryOp(BinaryOpKind::Eq, l, r) if matches!(l.as_ref(), Expr::Identifier(n) if n == name) => match r.as_ref() {
            Expr::Decimal(v) => i32::try_from(*v).ok(),
            _ => None,
        },
        _ => None,
    })?;
    let steps = visits - 1;
    let last = match op {
        BinaryOpKind::Mul if factor > 0 => {
            initial.checked_mul(factor.checked_pow(steps as u32)?)?
        }
        BinaryOpKind::Add => initial.checked_add(factor.checked_mul(steps)?)?,
        BinaryOpKind::Sub => initial.checked_sub(factor.checked_mul(steps)?)?,
        _ => return None,
    };
    (initial > 0 && last > 0).then(|| {
        Expr::BinaryOp(
            BinaryOpKind::Gt,
            Box::new(Expr::Identifier(name.to_owned())),
            Box::new(Expr::Decimal(0)),
        )
    })
}

// The full visitor also sees writes inside sync, defer and match.
// Only a unique, non-nested update can license induction. Preserve
// deterministic name order without scanning the body once per name.
fn single_loop_updates(
    body: &[Statement],
    assigned: &[String],
    item: &str,
) -> std::collections::BTreeMap<String, Expr> {
    let mut writes = std::collections::HashMap::new();
    for name in assigned {
        *writes.entry(name.as_str()).or_insert(0usize) += 1;
    }
    let mut assigns = Vec::new();
    collect_loop_assignments(body, false, &mut assigns);
    assigns
        .into_iter()
        .filter(|(name, _, nested)| {
            !nested && name != item && writes.get(name.as_str()) == Some(&1)
        })
        .map(|(name, rhs, _)| (name, rhs))
        .collect()
}

/// `count = count + 1` induction for `foreach i in start..end`: at the body
/// head `count <= i - start`; after the loop `count <= end - start` when the
/// range is non-empty. Only variables initialized to zero and assigned by
/// exactly one non-nested increment qualify.
fn foreach_counter_facts(
    list: &Expr,
    item: &str,
    body: &[Statement],
    ctx: &TypecheckContext,
    assigned: &[String],
) -> (Vec<Expr>, Vec<Expr>) {
    // Inclusive iteration can include one extra increment. Do not
    // manufacture an exclusive trip count or an overflowing successor.
    let Expr::Range {
        start,
        end,
        inclusive: false,
    } = list
    else {
        return (Vec::new(), Vec::new());
    };
    let mut pre = Vec::new();
    let mut post = Vec::new();
    for (name, rhs) in &single_loop_updates(body, assigned, item) {
        pre.extend(positive_recurrence(ctx, name, rhs, start, end));
        let increment = matches!(
            rhs,
            Expr::BinaryOp(BinaryOpKind::Add, l, r)
                if matches!(l.as_ref(), Expr::Identifier(n) if n == name)
                    && matches!(r.as_ref(), Expr::Decimal(1))
        );
        if !increment {
            continue;
        }
        let zero = Expr::BinaryOp(
            BinaryOpKind::Eq,
            Box::new(Expr::Identifier(name.clone())),
            Box::new(Expr::Decimal(0)),
        );
        if prove_with_constants(&zero, ctx) != crate::proof_engine::callgate::Verdict::Proven {
            continue;
        }
        pre.push(Expr::BinaryOp(
            BinaryOpKind::Ge,
            Box::new(Expr::Identifier(name.clone())),
            Box::new(Expr::Decimal(0)),
        ));
        pre.push(Expr::BinaryOp(
            BinaryOpKind::Le,
            Box::new(Expr::Identifier(name.clone())),
            Box::new(Expr::BinaryOp(
                BinaryOpKind::Sub,
                Box::new(Expr::Identifier(item.to_string())),
                start.clone(),
            )),
        ));
        let ordered = Expr::BinaryOp(BinaryOpKind::Le, start.clone(), end.clone());
        if prove_with_constants(&ordered, ctx) == crate::proof_engine::callgate::Verdict::Proven {
            post.push(Expr::BinaryOp(
                BinaryOpKind::Ge,
                Box::new(Expr::Identifier(name.clone())),
                Box::new(Expr::Decimal(0)),
            ));
            post.push(Expr::BinaryOp(
                BinaryOpKind::Le,
                Box::new(Expr::Identifier(name.clone())),
                Box::new(Expr::BinaryOp(
                    BinaryOpKind::Sub,
                    end.clone(),
                    start.clone(),
                )),
            ));
        }
    }
    (pre, post)
}

/// Range facts established inside `foreach i in a..b` (or `a..=b`): the loop
/// item is bounded by the range endpoints. Only simple endpoints are used —
/// an endpoint expression with effects could change while the fact is live.
/// This is what lets a proven callee precondition (`i < payload_len`) discharge
/// without a redundant per-iteration guard in the hot loop.
fn foreach_range_facts(list: &Expr, item: &str) -> Vec<Expr> {
    let Expr::Range {
        start,
        end,
        inclusive,
    } = list
    else {
        return Vec::new();
    };
    fn simple(e: &Expr) -> bool {
        match e {
            Expr::Identifier(_) | Expr::Decimal(_) => true,
            Expr::Field(base, _) => simple(base),
            Expr::Cast(inner, _) => simple(inner),
            // 2026-10-26: arithmetic endpoints are stable when their leaves
            // are simple: `(a + 1)..n`, `(idx + 1)..len`. These are ubiqui-
            // tous in index loops and previously produced no loop facts.
            Expr::UnaryOp(_, inner) => simple(inner),
            Expr::BinaryOp(_, l, r) => simple(l) && simple(r),
            _ => false,
        }
    }
    if !simple(start) || !simple(end) {
        return Vec::new();
    }
    let lhs = Expr::Identifier(item.to_string());
    let mut facts = vec![Expr::BinaryOp(
        BinaryOpKind::Ge,
        Box::new(lhs.clone()),
        start.clone(),
    )];
    facts.push(Expr::BinaryOp(
        if *inclusive {
            BinaryOpKind::Le
        } else {
            BinaryOpKind::Lt
        },
        Box::new(lhs),
        end.clone(),
    ));
    facts
}

/// 2026-10-26: unfold top-level constants in an expression, skipping names
/// that the current body shadows. Constants are immutable; this is pure
/// substitution. Used symmetrically on goals AND facts so symbolic facts such
/// as `size - WORKER_FRAME_HEADER >= 0` still match a folded goal.
fn fold_constants(expr: &Expr, ctx: &TypecheckContext) -> Expr {
    if ctx.constant_defs.is_empty() {
        return expr.clone();
    }
    let visible = |name: &str| {
        let value = ctx.constant_defs.get(name)?;
        if ctx.param_names.contains(name) || ctx.local_shadows.contains(name) {
            return None;
        }
        Some(value)
    };
    let mut out = expr.clone();
    for _ in 0..8 {
        if !crate::proof_engine::callgate::substitute_identifiers(&mut out, &visible) {
            break;
        }
    }
    out
}

fn prove_with_constants(
    goal: &Expr,
    ctx: &TypecheckContext,
) -> crate::proof_engine::callgate::Verdict {
    let goal = fold_constants(goal, ctx);
    let mut facts: Vec<Expr> = ctx
        .known_facts
        .iter()
        .map(|f| fold_constants(f, ctx))
        .collect();
    // Contracts are declarations (this project's source of truth), so a callee's
    // postcondition may stand as a fact about the call term itself. Without
    // this, `ascii_lower(byte_at(s, k))` cannot establish `b >= 0` even though
    // `byte_at` declares `[term >= 0 && term <= 255]`.
    facts.extend(inline_call_post_facts(&goal, ctx));
    crate::proof_engine::callgate::prove_precondition(&goal, &facts)
}

/// Collect postcondition facts for calls used **inline** in `goal`.
///
/// Only contracted, non-self calls contribute, and a postcondition that folds
/// to literal `false` is skipped: an inconsistent declaration must not poison
/// every obligation that happens to mention the call.
fn inline_call_post_facts(goal: &Expr, ctx: &TypecheckContext) -> Vec<Expr> {
    let mut out = Vec::new();
    collect_inline_call_post_facts(goal, ctx, &mut out);
    out
}

/// Walk one expression, emitting postcondition facts for each inline call.
fn collect_inline_call_post_facts(expr: &Expr, ctx: &TypecheckContext, out: &mut Vec<Expr>) {
    match expr {
        Expr::Call(callee, args, _) => {
            let self_call = ctx.current_fn_name.as_deref() == Some(callee.as_str());
            if let (false, Some(contract)) = (self_call, ctx.fn_contracts.get(callee)) {
                if !matches!(contract.post, Expr::Bool(false)) {
                    out.extend(crate::proof_engine::callgate::post_facts_for_term(
                        contract, args, expr,
                    ));
                }
            }
            // 2026-11-18 (issue #133 follow-up): an intrinsic's range is compiler
            // knowledge, not a declared contract, so it has to be supplied here.
            // A `Load#(ptr, W)` reads W bytes as an integer — the result is in
            // [0, 2^(8W) - 1] whatever the memory holds. The interval prover has
            // no arithmetic for that mask (`x & 255`), so without this fact every
            // `[b >= 0]` precondition fed by a byte load is unprovable — which is
            // exactly what `Store#(dst + j, fold_lower_byte(Load#(src + j, 1)), 1)`
            // in std/string.bv ran into once call arguments started being
            // typechecked. Same bound the body verifier already uses
            // (`load_range_value` in briev-verify).
            out.extend(intrinsic_load_bounds(callee, args, expr));
            for arg in args {
                collect_inline_call_post_facts(arg, ctx, out);
            }
        }
        Expr::BinaryOp(_, l, r) => {
            collect_inline_call_post_facts(l, ctx, out);
            collect_inline_call_post_facts(r, ctx, out);
        }
        Expr::UnaryOp(_, inner)
        | Expr::Field(inner, _)
        | Expr::Cast(inner, _)
        | Expr::Consume(inner) => collect_inline_call_post_facts(inner, ctx, out),
        Expr::MethodCall(recv, _, args, _) => {
            collect_inline_call_post_facts(recv, ctx, out);
            for arg in args {
                collect_inline_call_post_facts(arg, ctx, out);
            }
        }
        Expr::Index(base, idx) => {
            collect_inline_call_post_facts(base, ctx, out);
            collect_inline_call_post_facts(idx, ctx, out);
        }
        _ => {}
    }
}

/// The range of an intrinsic memory load, as facts about the call expression.
///
/// `Load#(p, W)` yields an unsigned W-byte integer, so `0 <= Load#(p, W) <=
/// 2^(8W) - 1`. Only a literal width is used: a computed width has no static
/// range worth stating. Returns no fact for any other intrinsic.
fn intrinsic_load_bounds(callee: &str, args: &[Expr], call: &Expr) -> Vec<Expr> {
    if callee != "Load#" {
        return Vec::new();
    }
    let Some(Expr::Decimal(width)) = args.get(1) else {
        return Vec::new();
    };
    let Ok(bytes) = u32::try_from(*width) else {
        return Vec::new();
    };
    if bytes == 0 || bytes > 8 {
        return Vec::new();
    }
    let mask = (1_i64 << (8 * bytes)) - 1;
    let upper = Expr::Decimal(mask.into());
    let zero = Expr::Decimal(0.into());
    vec![
        Expr::BinaryOp(
            BinaryOpKind::Ge,
            Box::new(call.clone()),
            Box::new(zero.clone()),
        ),
        Expr::BinaryOp(BinaryOpKind::Le, Box::new(call.clone()), Box::new(upper)),
    ]
}

/// 2026-10-26: dev-only guard audit. For `when !(cond) { trap; }`, ask the
/// prover whether `cond` already follows from the facts live before the guard.
/// `BRIEV_AUDIT_GUARDS=1` prints one line per guard; it never changes checking.
fn audit_guard_condition(cond: &Expr, ctx: &TypecheckContext) {
    if std::env::var_os("BRIEV_AUDIT_GUARDS").is_none() {
        return;
    }
    let Expr::UnaryOp(crate::ast::UnaryOpKind::Not, inner) = cond else {
        return;
    };
    let verdict = prove_with_constants(inner, ctx);
    let label = match verdict {
        crate::proof_engine::callgate::Verdict::Proven => "redundant",
        crate::proof_engine::callgate::Verdict::Refuted => "dead",
        crate::proof_engine::callgate::Verdict::Unproven => "unproven",
    };
    let name = ctx.current_fn_name.as_deref().unwrap_or("<top>");
    eprintln!("AUDIT {label} [{name}]: {inner}");
}

/// Infer the type of a statement.
pub fn infer_statement(stmt: &Statement, ctx: &mut TypecheckContext) -> Result<(), TypeError> {
    match stmt {
        // 2026-08-22 (Phase 8): yield; types as void and terminates nothing.
        Statement::Yield => Ok(()),
        // 2026-08-23 (SPEC §10.x): check — condition must be Bool.
        // Compile-time proof/rejection is a future arc; for now, the
        // typechecker verifies the expression is Bool.
        Statement::Check(cond) => {
            let ty = infer_type_only(cond, ctx)?;
            if !matches!(ty, crate::ast::Type::Custom(ref n) if n == "Bool") {
                return Err(TypeError::TypeMismatch {
                    expected: "Bool".to_string(),
                    found: format!("{}", ty),
                    context: format!("liveness check '{}'", cond),
                });
            }
            // 2026-10-20 (ruling ii — plan 2026-10-19-contract-tiers-and-
            // regularity.md): a check is a PROOF DIALOGUE, static-only. The
            // programmer asks the compiler "X holds here, correct?"; the
            // compiler answers proven (facts recorded, nothing emitted — the
            // statement is fully consumed at compile time), refuted (error
            // with the trivial proof), or cannot-tell (error: establish it
            // with a guard, or the condition is genuinely dynamic →
            // Result/when is the idiom, not an assertion). There is no
            // runtime check to emit — the backend no-op is correct by this
            // ruling and the interpreter's runtime enforcement retires.
            let verdict = prove_with_constants(cond, ctx);
            if verdict == crate::proof_engine::callgate::Verdict::Proven {
                crate::proof_engine::ledger::record("check", "typecheck-only");
            }
            if verdict != crate::proof_engine::callgate::Verdict::Proven {
                // Same rollout stage as the call gate
                // (config/contracts.dbvl `policy:`; ContractGatePolicy).
                let policy = crate::config_tuning::contract_gate_policy();
                let message = match verdict {
                    crate::proof_engine::callgate::Verdict::Refuted => format!(
                        "check '{}' is REFUTED at this point — the established facts \
                         contradict it (the trivial proof: evaluate the constraint \
                         against what the guards and initializers already fixed). \
                         Remove the check or fix the code that makes it false",
                        cond
                    ),
                    _ => format!(
                        "check '{}' cannot be proven from the facts established at \
                         this point. Establish it first (a 'when' guard or an \
                         initializer that makes the constraint true), or the \
                         condition is genuinely dynamic — handle it with an \
                         explicit Result/when boundary instead of an assertion",
                        cond
                    ),
                };
                match policy {
                    crate::config_tuning::ContractGatePolicy::Deny => {
                        return Err(TypeError::InvalidOperation {
                            operation: message,
                            type_name: "contract".into(),
                        });
                    }
                    crate::config_tuning::ContractGatePolicy::Warn => {
                        eprintln!("warning: {message}");
                    }
                    crate::config_tuning::ContractGatePolicy::Allow => {}
                }
            }
            // A check RECORDS its condition as fact for downstream calls and
            // checks (SPEC §10.x) — the proven case's whole point. Under the
            // migration stage (allow/warn) unproven checks also record: the
            // author asserted it; the deny stage refuses such facts outright.
            let established = crate::proof_engine::callgate::facts_of(cond);
            ctx.known_facts.extend(established);
            Ok(())
        }
        Statement::Let {
            name,
            names,
            ty,
            expr,
            ..
        } => {
            // 2026-08-09 (init kind, Phase 2): a `let` declaring an `init`
            // name would shadow the seeded invariant — reject the shadow.
            if names.iter().any(|n| ctx.init_names.contains(n)) {
                return Err(TypeError::InvalidOperation {
                    operation: format!(
                        "`let {}` shadows an `init` — the init is seeded once and \
                         immutable for the run; choose another name",
                        names.iter().find(|n| ctx.init_names.contains(*n)).unwrap()
                    ),
                    type_name: "init".into(),
                });
            }
            // 2026-07-25: Tuple destructuring or single let.
            if names.len() > 1 {
                return check_let_destructure(names, expr, ty.as_ref(), ctx);
            }
            if names.len() == 1 && names[0] == "_" {
                // 2026-07-25: Discard binding — evaluate expr but don't bind.
                if let Some(e) = expr {
                    infer_type_only(e, ctx)?;
                }
                return Ok(());
            }
            // 2026-07-25: Single-name let: bind name or handle discard (_).
            let inferred = match expr {
                Some(e) => {
                    // 2026-08-14 (generic `defn f<T>`): a nullary generic
                    // (`new_stack<T>()`) with no type-constraining args binds
                    // its param from the let annotation (`let s: Stack<Int> =
                    // new_stack()`). Seed the expected type transiently.
                    let saved = ctx.expected_call_type.take();
                    ctx.expected_call_type = ty.clone();
                    let r = infer_type_only(e, ctx);
                    ctx.expected_call_type = saved;
                    r?
                }
                None => ty.clone().unwrap_or(Type::int()),
            };
            // 2026-08-14 (Iterable protocol, slice 5, SPEC §16.3): a list
            // literal in a BINDING must carry a collection type annotation —
            // `let xs: List<Int> = [1, 2, 3]` (the type-directed literal →
            // `op Init`/`op InsertAt`). An unconstrained `let xs = [1, 2, 3]`
            // has no ops to construct through (the compiler holds no List
            // layout); it is a compile error, never a silent fallback.
            if ty.is_none() && matches!(expr, Some(Expr::List(_))) {
                return Err(TypeError::InvalidOperation {
                    operation: "list literal in a `let` binding".into(),
                    type_name: format!(
                        "unconstrained list literal requires a collection type annotation \
                         (e.g. `let xs: List<Int> = [...]`) so it can construct through the \
                         collection's own ops"
                    ),
                });
            }
            // 2026-07-31 (Phase 2): A declared type must match the inferred
            // initializer type — no implicit coercion. Literal Parse-ops
            // (`let f: Float = 5`) remain the one sanctioned path.
            if let Some(declared) = ty {
                // 2026-08-25 (Plan 3.6): a FIXED single-dimension vector
                // (`Int[4]`) admits an EXACT-length list literal whose
                // elements check against the element type — bounded state
                // arrays construct through the surface they declare with.
                // To undo: drop the vector_literal arm (literal → List<Int>
                // mismatch error returns).
                let vector_literal = match (declared, expr.as_ref()) {
                    (Type::Vector(inner, dims), Some(Expr::List(elems))) => {
                        check_vector_literal(inner, dims, elems, ctx)?
                    }
                    _ => false,
                };
                // 2026-08-25 (sized scalars): `let x: Int8 = 7` — a literal
                // inside the width domain constructs the specialized type.
                let sized_literal = match (declared, expr.as_ref()) {
                    (t @ Type::Constrained(..), Some(e)) => literal_fits_sized(t, e, ctx.universe),
                    _ => false,
                };
                // 2026-09-01 (plan float16-float-join-and-purge): a Float
                // literal coerces into a FLOAT-category narrow type when it
                // round-trips through the target width exactly (`let acc:
                // Float16 = 0.0;`) — the float twin of the int width
                // admission. Broader literals are rejected: the precision
                // contract narrows explicitly, never silently.
                let float_literal = match (declared, expr.as_ref()) {
                    (t, Some(e @ (Expr::Float(_) | Expr::Decimal(_)))) => {
                        // Category gate first: only FLOAT-category targets
                        // admit float literals (a hypothetical `FakeInt16`
                        // must not). 2026-09-02: membership derives through
                        // the parent chain (fundamental-parent-membership
                        // plan) — the old universe-only type_to_protocol
                        // lookup returned "Data" for typedefs absent from
                        // the fresh universe, so the gate could not fire.
                        ctx.operand_implements_protocol(t, "Float")
                            && float_literal_fits(t, e, ctx.universe, &ctx.type_max_bits)
                    }
                    _ => false,
                };
                // 2026-08-22 (Phase 3): structural sums admit their members
                // (`let v: Int | String = 5`) via types_compatible.
                // 2026-11-20 (wave-6 W6-2, index types): `let i: u32 in xs =
                // xs.Count#();` — the construction rule. The annotation binds
                // the index to a collection; the initializer must be THAT
                // collection's Count#() (or another value already of the same
                // index type). This is the proof-bearing construction Goose
                // §15 uses; a blanket Int compat would defeat it.
                let index_construction = match (declared, expr.as_ref()) {
                    (Type::IndexIn(coll, _), Some(Expr::MethodCall(recv, op, _, _)))
                        if op == "Count#" =>
                    {
                        matches!(recv.as_ref(), Expr::Identifier(n) if n == coll)
                    }
                    (Type::IndexIn(coll, _), Some(Expr::Identifier(other))) => {
                        // 2026-11-20 (wave-6 W6-2): rebinding from another
                        // value of the same index type — the type carries
                        // the collection, so the identity check is exact.
                        ctx.bindings
                            .get(other.as_str())
                            .map(|t| matches!(t, Type::IndexIn(c2, _) if c2 == coll))
                            .unwrap_or(false)
                    }
                    _ => false,
                };
                // 2026-12-06 (typed-asm plan C3): `let n: Int in 0..W = raw;`
                // — the refinement's construction rule. A literal inside the
                // bound is its own proof (`sized_literal` above); a runtime
                // value needs the bound STATED as a dominating guard, which
                // the proof engine discharges from the guards in scope. The
                // type then carries the fact (C2), so the guard is stated
                // once, where the value is made — not at every use.
                let range_construction = match (declared, expr.as_ref()) {
                    (Type::Constrained(_, BitRange::Range(lo, hi)), Some(e)) => {
                        let goal = Expr::BinaryOp(
                            BinaryOpKind::And,
                            Box::new(Expr::BinaryOp(
                                BinaryOpKind::Ge,
                                Box::new(e.clone()),
                                Box::new(Expr::Decimal(*lo as i64)),
                            )),
                            Box::new(Expr::BinaryOp(
                                BinaryOpKind::Lt,
                                Box::new(e.clone()),
                                Box::new(Expr::Decimal(*hi as i64)),
                            )),
                        );
                        matches!(
                            crate::proof_engine::callgate::prove_precondition(
                                &goal,
                                &ctx.known_facts
                            ),
                            crate::proof_engine::callgate::Verdict::Proven
                        )
                    }
                    _ => false,
                };
                let compatible = if vector_literal
                    || sized_literal
                    || float_literal
                    || index_construction
                    || range_construction
                {
                    true
                } else if types_compatible(declared, &inferred, ctx) {
                    true
                } else if expr.as_ref().is_some_and(|value_expr| {
                    // 2026-11-22 (issues #153/#154/#155): a Float-typed
                    // value (a call result, an arithmetic chain) bound to
                    // a wider Float variant — the width lane lands the
                    // declaration. Kept INSIDE the chain (not an `else
                    // if let`) so the generic-constructor fallback below
                    // still runs for every value-bearing let.
                    float_variant_admissible(declared, &inferred, value_expr, ctx)
                }) {
                    true
                } else {
                    // 2026-07-31: `let lb: ListBuffer<Int> = ListBuffer {...}`
                    // — a generic-struct constructor infers the bare type; the
                    // declared type application pins the type params.
                    match (declared, &inferred) {
                        (Type::Applied(dn, _), Type::Custom(inm)) => dn == inm,
                        // 2026-08-01 (D3): a generic struct literal now infers
                        // as the Applied form with type-param placeholders
                        // (`HashMapEntry<K, V>`, `ListBuffer<T>`) — same base
                        // accepts; the declared type's concrete args are pinned
                        // by the mono instantiation.
                        (Type::Applied(dn, _), Type::Applied(inm, _)) => dn == inm,
                        // 2026-08-16 (Phase 3e, SPEC §17.1): `Bit<N>` ↔ `Bits`
                        // unification — `Bits` (bare, no width) is the FLEXIBLE
                        // bit type (Type::Bits(0)), and it accepts a value of
                        // any `Bit<N>`. A declared `Bit<N>` accepts an inferred
                        // `Bits(0)` (the flexible value's width is pinned by the
                        // declaration). Equal widths stay compatible. This is
                        // the "Bit<N>↔Bits unified" hierarchy fact: there is no
                        // separate `Bits` type, only the width-0 flexible form.
                        (Type::Bits(a), Type::Bits(b)) => *a == 0 || *b == 0 || a == b,
                        _ => false,
                    }
                };
                if !compatible {
                    let coercible = expr
                        .as_ref()
                        .map_or(false, |e| try_coerce_via_parse(e, &inferred, declared, ctx));
                    if !coercible {
                        // 2026-12-06 (typed-asm plan C3): a refinement's
                        // failure is a MISSING PROOF, not a type clash — name
                        // the guard that discharges it, not "add a cast" (a
                        // cast would erase precisely the fact asked for).
                        if let Type::Constrained(_, BitRange::Range(lo, hi)) = declared {
                            return Err(TypeError::InvalidOperation {
                                operation: format!("let '{}'", name),
                                type_name: format!(
                                    "`{inferred}` is a runtime value and `{declared}` needs \
                                     proof that it lies in {lo}..{hi}; no guard in scope \
                                     establishes it. Initialize with a literal in that range, \
                                     or bind under a guard (`when <value> >= {lo} {{ when \
                                     <value> < {hi} {{ ... }} }}`) — the type then carries the \
                                     bound, so the guard is written once"
                                ),
                            });
                        }
                        return Err(TypeError::TypeMismatch {
                            expected: format!("{}", declared),
                            found: format!("{}", inferred),
                            context: format!("let '{}'", name),
                        });
                    }
                }
            }
            let resolved = ty.clone().unwrap_or(inferred);
            declare_locals(ctx, std::slice::from_ref(name), expr.as_ref());
            ctx.bindings.insert(name.clone(), resolved);
            Ok(())
        }
        Statement::Assign(lhs, rhs) => {
            index_assignment::validate(lhs, rhs, ctx)?;
            // 2026-10-19: a write invalidates facts about the prior value.
            {
                invalidate_assignment_facts(lhs, ctx);
                // v2 re-derivation: `v = v + e` (or mirrored) keeps `v >= 0`
                // when the pre-assignment facts knew `v >= 0` and every atom
                // of `e` is known non-negative — accumulators and counters
                // carry their sign through ordinary code.
                if let Expr::Identifier(v) = lhs {
                    if let Some(f) =
                        crate::proof_engine::callgate::rederives_nonneg(v, rhs, &ctx.known_facts)
                    {
                        ctx.known_facts.push(f);
                    }
                    // 2026-11-22 (wave-10, the fact-join fix): `v = f(...)` must
                    // carry f's POSTCONDITION onto `v` — the same projection
                    // `let v = f(...)` has always done. Without it, a variable
                    // assigned a contracted call result inside a guard body
                    // loses every fact at the join: the killer removed the old
                    // value's facts and nothing re-established the new one, so
                    // the code after the guard could not prove anything about
                    // it (BUGS.md 2026-11-21, the kiosk's 41 refutations).
                    record_call_post_facts(Some(rhs), std::slice::from_ref(v), ctx);
                }
            }
            // 2026-08-09 (init kind, Phase 2): an `init` is seeded exactly once
            // (its declaration) and is immutable for the run — any later write
            // to it is a compile error, not a runtime rebind.
            if let Expr::Identifier(target_name) = lhs {
                if ctx.init_names.contains(target_name) {
                    // 2026-08-27 (Slice B): an @-addressed trigger is an MMIO
                    // INPUT pin — hardware drives it, programs observe it.
                    if ctx.trigger_pins.contains(target_name.as_str()) {
                        return Err(TypeError::InvalidOperation {
                            operation: format!(
                                "assignment to `{}` — an @-addressed trigger is \
                                 an input pin driven by hardware; observe it or \
                                 declare a separate output field",
                                target_name
                            ),
                            type_name: "mmio input pin".into(),
                        });
                    }
                    return Err(TypeError::InvalidOperation {
                        operation: format!(
                            "assignment to `{}` — an `init` is seeded once before \
                             beginprogram and is immutable for the run; declare a \
                             `let` for mutable state",
                            target_name
                        ),
                        type_name: "init".into(),
                    });
                }
            }
            // 2026-08-01 (Phase 3): the rhs reads the OLD value (a
            // use-after-free/use-after-move is caught here), then the target
            // is REVIVED so the lhs (a reassignment) is legal — `b = 5` makes
            // a later `b` usable, while `b = b + 1` after a consume of b is an
            // error (the rhs reads a dead local).
            let rhs_ty = infer_type_only(rhs, ctx)?;
            if let Expr::Identifier(target_name) = lhs {
                ctx.consumed_locals.remove(target_name);
            }
            // 2026-07-18: Write-through guard — reject *p = val when p is Ptr<const T>.
            if let Expr::Deref(ptr) = lhs {
                if let Ok((ptr_ty, _)) = infer_expression(ptr, ctx) {
                    if matches!(ptr_ty, Type::PtrConst(_)) {
                        return Err(TypeError::InvalidOperation {
                            operation: "write through const pointer (*p = val)".into(),
                            type_name: format!("{}", ptr_ty),
                        });
                    }
                }
            }
            infer_type_only(lhs, ctx)?;
            let lhs_ty = infer_expression(lhs, ctx).map(|(t, _)| t)?;
            // 2026-07-31 (A6): `&collection <- value` — the `<-` PUSH. The
            // LHS is an AddrOf of a collection with an InsertAt op binding;
            // the RHS must match the member's first parameter type (not the
            // Ptr<Collection> type a plain assignment would demand).
            if let Expr::AddrOf(inner) = lhs {
                if let Some(elem_ty) = ctx.push_element_type(inner) {
                    if rhs_ty != elem_ty {
                        let coercible = try_coerce_via_parse(rhs, &rhs_ty, &elem_ty, ctx);
                        if !coercible {
                            return Err(TypeError::TypeMismatch {
                                expected: format!("{}", elem_ty),
                                found: format!("{}", rhs_ty),
                                context: "push '<- value' into collection".into(),
                            });
                        }
                    }
                    return Ok(());
                }
            }
            // 2026-07-31 (A2): assignment must preserve the LHS type — no
            // 2026-08-09 (Phase 12, SPEC §18.2): the meld admission is removed —
            // only an explicit coercion path admits the pair.
            // 2026-08-22 (Phase 3b): a structural-sum target admits members.
            // 2026-09-23 (E14a): electronics drive intents are DECLARATIVE
            // facts — `inst = true;` (instance) and `inst.pin = true;`
            // (pin, lhs resolves to the compiler-known Pin marker) assign
            // Bool to a non-Bool target by design; the netlist analysis
            // consumes them, nothing executes them.
            let intent_fact = rhs_ty == Type::bool_()
                && (lhs_ty == Type::Custom("Pin".to_string())
                    || match &lhs_ty {
                        // The fact form covers cell AND component instances
                        // (component pins moved to their own table with the
                        // surface-capability gate).
                        Type::Custom(n) => declares_pins(n, ctx),
                        _ => false,
                    });
            // 2026-12-06 (typed-asm plan C3, assignment half): a range-typed
            // binding keeps its bound for life, so REASSIGNING it needs the
            // same proof a `let` needs — the guards in scope. Without this the
            // language would accept the guard once and then refuse the natural
            // follow-up (`n = k;` inside the same guard), which is the kind of
            // asymmetry that pushes authors to cast the fact away.
            let range_reassign = match &lhs_ty {
                Type::Constrained(_, BitRange::Range(lo, hi)) => {
                    let goal = Expr::BinaryOp(
                        BinaryOpKind::And,
                        Box::new(Expr::BinaryOp(
                            BinaryOpKind::Ge,
                            Box::new(rhs.clone()),
                            Box::new(Expr::Decimal(*lo as i64)),
                        )),
                        Box::new(Expr::BinaryOp(
                            BinaryOpKind::Lt,
                            Box::new(rhs.clone()),
                            Box::new(Expr::Decimal(*hi as i64)),
                        )),
                    );
                    matches!(
                        crate::proof_engine::callgate::prove_precondition(&goal, &ctx.known_facts),
                        crate::proof_engine::callgate::Verdict::Proven
                    )
                }
                _ => false,
            };
            if !types_compatible(&lhs_ty, &rhs_ty, ctx) && !intent_fact && !range_reassign {
                let coercible = try_coerce_via_parse(rhs, &rhs_ty, &lhs_ty, ctx);
                if !coercible {
                    if let Type::Constrained(_, BitRange::Range(lo, hi)) = &lhs_ty {
                        return Err(TypeError::InvalidOperation {
                            operation: "assignment".into(),
                            type_name: format!(
                                "this binding is `{lhs_ty}` and keeps its bound for life — \
                                 `{rhs_ty}` is not known to lie in {lo}..{hi}. Reassign under \
                                 a guard (`when <value> >= {lo} {{ when <value> < {hi} {{ ... }} }}`), \
                                 or bind the new value as its own range-typed `let`"
                            ),
                        });
                    }
                    return Err(TypeError::TypeMismatch {
                        expected: format!("{}", lhs_ty),
                        found: format!("{}", rhs_ty),
                        context: "assignment".into(),
                    });
                }
            }
            Ok(())
        }
        Statement::ArrowAssign {
            target,
            value,
            consume,
            ..
        } => {
            // 2026-08-01 (Phase 3): the arrow — `target <- value` (copy into
            // lhs) / `target ~<- value` (destructive). The dispatch finds the
            // collection by the op binding on each side:
            //   - the TARGET has an InsertAt binding → INSERT (push): the value
            //     must match the element type;
            //   - the VALUE has an ExtractFrom/CopyFrom binding → READ/EXTRACT
            //     (pop): the target must match the member's return type;
            //   - the TARGET is a stream symbol (`#StdOut`/`#StdErr`) → a write;
            //   - otherwise a plain assignment (no implicit coercion).
            let value_ty = infer_type_only(value, ctx)?;
            if let Some(t) = target {
                // 2026-08-01 (Phase 4): a stream write — the target is a
                // compiler-known stream symbol. `#StdOut` accepts any value
                // (lowered to Print#); `#StdErr` accepts a String (lowered to
                // the stderr string printer).
                if let Expr::Identifier(name) = t.as_ref() {
                    if is_stream_symbol(name) {
                        if name == "#StdErr" && value_ty != Type::string() {
                            return Err(TypeError::TypeMismatch {
                                expected: "String".into(),
                                found: format!("{}", value_ty),
                                context: "stderr stream write ('#StdErr <- value')".into(),
                            });
                        }
                        return Ok(());
                    }
                }
                // A write to the target revives a consumed name.
                if let Expr::Identifier(target_name) = t.as_ref() {
                    ctx.consumed_locals.remove(target_name);
                }
                // INSERT: the value matches the InsertAt element type (or a
                // Parse coerce). When push_element_type is unresolved (a bare
                // generic like `T`), or the value doesn't match, fall through
                // to the extract/plain checks — matching the pre-arrow behavior
                // (the old `<-` was typechecked as a plain assignment, which
                // passed RingBuffer/List via their Parse ops).
                let mut arrow_ok = false;
                if let Some(elem_ty) = ctx.push_element_type(t) {
                    if value_ty == elem_ty || try_coerce_via_parse(value, &value_ty, &elem_ty, ctx)
                    {
                        arrow_ok = true;
                    } else if dyn_push_admitted(ctx, &elem_ty, &value_ty) {
                        arrow_ok = true;
                    }
                }
                if !arrow_ok {
                    // 2026-08-18 (Phase D): `consume` selects the value-side
                    // op — CopyFrom for the read `<-`, ExtractFrom for the
                    // destructive `~<-` (see extract_op_order).
                    if let Some(elem_ty) = ctx.extract_element_type(value, *consume) {
                        // READ/EXTRACT: `dest <- queue` / `dest ~<- queue`.
                        // The value IS the collection (value_ty = Stack<T>); the
                        // target must accept the ExtractFrom/CopyFrom return type.
                        // 2026-08-17 (Error# usage-gate): `~<- piggy` /
                        // `x <- piggy` invoke the ExtractFrom/CopyFrom member —
                        // promote its pending compile error.
                        if let Some(extract_member) = ctx.arrow_extract_member_name(value, *consume)
                        {
                            promote_member_error(ctx, &extract_member)?;
                        }
                        let target_ty = infer_type_only(t, ctx)?;
                        if target_ty != elem_ty {
                            let coercible = try_coerce_via_parse(value, &value_ty, &target_ty, ctx);
                            if !coercible {
                                return Err(TypeError::TypeMismatch {
                                    expected: format!("{}", target_ty),
                                    found: format!("{}", elem_ty),
                                    context: "arrow '<-' read into target".into(),
                                });
                            }
                        }
                    } else {
                        // Plain assignment — no implicit coercion.
                        // 2026-08-09 (init kind, Phase 2): `init <- v` would
                        // rebind an immutable seeded value — reject it like `=`.
                        if let Expr::Identifier(target_name) = t.as_ref() {
                            if ctx.init_names.contains(target_name) {
                                return Err(TypeError::InvalidOperation {
                                    operation: format!(
                                        "arrow write to `{}` — an `init` is seeded once \
                                         before beginprogram and is immutable for the run",
                                        target_name
                                    ),
                                    type_name: "init".into(),
                                });
                            }
                        }
                        let lhs_ty = infer_type_only(t, ctx)?;
                        // 2026-08-22 (Phase 7b, SPEC §9.5): FIRING an event
                        // port — `died <- health;` where died: Event<Int> —
                        // admits the PAYLOAD type, not the Event wrapper.
                        let (lhs_ty, value_ty) = if let Type::Applied(base, args) = &lhs_ty {
                            if base == "Event" {
                                let payload = args.first().cloned().unwrap_or_else(Type::void);
                                (payload, value_ty)
                            } else {
                                (lhs_ty, value_ty)
                            }
                        } else {
                            (lhs_ty, value_ty)
                        };
                        if lhs_ty != value_ty {
                            let coercible = try_coerce_via_parse(value, &value_ty, &lhs_ty, ctx);
                            if !coercible {
                                return Err(TypeError::TypeMismatch {
                                    expected: format!("{}", lhs_ty),
                                    found: format!("{}", value_ty),
                                    context: "arrow assignment".into(),
                                });
                            }
                        }
                    }
                }
            }
            Ok(())
        }
        Statement::FreeHint(name) => {
            // 2026-08-01 (Phase 5): `free x;` — the backing of `x` is freed
            // here (a VERIFIED contract). The local must exist, must be
            // mutable (a constant cannot be freed), and must not already be
            // dead; afterward a read of `x` is a use-after-free compile error.
            let _ty =
                ctx.bindings
                    .get(name)
                    .cloned()
                    .ok_or_else(|| TypeError::UndefinedVariable {
                        name: name.clone(),
                        available: ctx.bindings.keys().cloned().collect(),
                    })?;
            if !ctx.is_mutable_location(name) {
                return Err(TypeError::InvalidOperation {
                    operation: "cannot free a constant".into(),
                    type_name: name.clone(),
                });
            }
            if ctx.consumed_locals.contains(name) {
                return Err(TypeError::InvalidOperation {
                    operation: "free of an already-freed value".into(),
                    type_name: name.clone(),
                });
            }
            ctx.consumed_locals.insert(name.clone());
            Ok(())
        }
        Statement::KeepHint(name) => {
            // 2026-08-01 (Phase 5): `keep x;` — suppress the scheduler's
            // auto-free. No type-level effect; the field must exist.
            if !ctx.bindings.contains_key(name) {
                return Err(TypeError::UndefinedVariable {
                    name: name.clone(),
                    available: ctx.bindings.keys().cloned().collect(),
                });
            }
            Ok(())
        }
        // 2026-08-13 (layout-keywords plan Phase 4): `trap;` is a never-type —
        // it aborts, so it needs no value and unifies with any expected type
        // (SPEC §8.8).
        Statement::Trap => Ok(()),
        // 2026-09-06 (halt slice): the bare-metal stop — never-type, the
        // control flow past it is dead (same as trap).
        Statement::Halt => Ok(()),
        Statement::Term(val) | Statement::EndProgram(val) => {
            if let Some(val) = val {
                let vty = infer_type_only(val, ctx)?;
                // 2026-07-31 (Phase 2): a declared return type must match the
                // term value — no implicit coercion. A declared meld
                // (2026-08-03, P3) admits the pair instead.
                if let Some(out) = &ctx.current_output_type {
                    // 2026-08-22 (Phase 3b): a structural-sum return admits
                    // its members (`term 7` inside `-> Int | String`).
                    if !types_compatible(out, &vty, ctx)
                        && !float_variant_admissible(out, &vty, val, ctx)
                    {
                        return Err(TypeError::TypeMismatch {
                            expected: format!("{}", out),
                            found: format!("{}", vty),
                            context: "term value vs declared return type".into(),
                        });
                    }
                }
            }
            Ok(())
        }
        // 2026-10-16 (tails plan §2): a defn-body tail — value checked
        // against the declared output exactly like `term <value>`.
        Statement::Tail(val) => {
            let vty = infer_type_only(val, ctx)?;
            if let Some(out) = &ctx.current_output_type {
                if !types_compatible(out, &vty, ctx)
                    && !float_variant_admissible(out, &vty, val, ctx)
                {
                    return Err(TypeError::TypeMismatch {
                        expected: format!("{}", out),
                        found: format!("{}", vty),
                        context: "tail value vs declared return type".into(),
                    });
                }
            }
            Ok(())
        }
        Statement::Expect(expr) => {
            // 2026-11-10 (SPEC §8.11): `expect <bool>;` inside a test block.
            let ty = infer_type_only(expr, ctx)?;
            if !types_compatible(&Type::Custom("Bool".to_string()), &ty, ctx) {
                return Err(crate::errors::TypeError::TypeMismatch {
                    expected: "Bool".to_string(),
                    found: format!("{ty}"),
                    context: "expect assertion".to_string(),
                });
            }
            Ok(())
        }
        Statement::Expression(expr) => {
            // 2026-09-23 (E14b slice 1): a declarative voltage obligation —
            // `inst.pin.voltage >= 3.3V;` in a node body is a physics fact
            // the pull-up forcing consumes; it never executes (like the
            // drive intents above).
            if is_voltage_obligation(expr, ctx) {
                return Ok(());
            }
            infer_type_only(expr, ctx)?;
            Ok(())
        }
        Statement::Guarded(cond, body) => {
            infer_type_only(cond, ctx)?;
            let ordinal = ctx.guard_ordinal;
            ctx.guard_ordinal += 1;
            let is_assertion_guard = body.iter().any(|s| matches!(s, Statement::Trap));
            if is_assertion_guard {
                if let Expr::UnaryOp(crate::ast::UnaryOpKind::Not, inner) = cond {
                    if prove_with_constants(inner, ctx)
                        == crate::proof_engine::callgate::Verdict::Proven
                    {
                        if let Some(name) = ctx.current_fn_name.clone() {
                            PROVEN_GUARDS.with(|set| {
                                set.borrow_mut().insert((name, ordinal, inner.to_string()));
                            });
                        }
                    }
                }
            }
            if ctx.in_defn && is_assertion_guard {
                audit_guard_condition(cond, ctx);
            }
            let skipped = begin_guard(cond, ctx);
            let result = body.iter().try_for_each(|stmt| infer_statement(stmt, ctx));
            finish_guard(cond, body, skipped, ctx);
            result
        }
        Statement::Gate(cond) => {
            if is_voltage_obligation(cond, ctx) {
                return Ok(());
            }
            infer_type_only(cond, ctx)?;
            Ok(())
        }
        // 2026-12-09 (W6): `wait <e>;` — a timing gate.
        Statement::Wait(cond) => {
            infer_type_only(cond, ctx)?;
            Ok(())
        }
        Statement::Block(stmts) => {
            for stmt in stmts {
                infer_statement(stmt, ctx)?;
            }
            Ok(())
        }
        Statement::Rollback(_) => Ok(()),
        Statement::Foreach {
            item, list, body, ..
        } => {
            let list_ty = infer_type_only(list, ctx)?;
            // 2026-08-18 (Phase D): `foreach x in piggy` consults the type's
            // iteration ops (At for tier 2, Iter for tier 1) — promote their
            // sealed errors so a PiggyBank's foreach fails at compile time.
            promote_op_member_error(ctx, &list_ty, "At")?;
            promote_op_member_error(ctx, &list_ty, "Iter")?;
            // 2026-08-12 (Iterable protocol, Tier 2, SPEC §11.4): the item
            // type is the collection's ELEMENT type — the `op At` op-as-member
            // return, substituted with the concrete generic args. Never a
            // hardcoded Int.
            let element_ty = foreach_item_type(ctx, &list_ty);
            let range = counted_range(list, &list_ty);
            let exit = enter_foreach(ctx, item, element_ty, range.as_ref().unwrap_or(list), body);
            let result = body.iter().try_for_each(|stmt| infer_statement(stmt, ctx));
            leave_foreach(ctx, exit);
            result?;
            Ok(())
        }
        // 2026-08-17 (foreach break): `break;` is valid only lexically inside
        // a `foreach` body — it exits the innermost one.
        Statement::Break => {
            if ctx.foreach_depth == 0 {
                return Err(crate::errors::TypeError::BreakOutsideLoop {
                    span: crate::errors::Span::dummy(),
                });
            }
            Ok(())
        }
        Statement::TrgBinding { instance, .. } => {
            infer_type_only(instance, ctx)?;
            Ok(())
        }
        Statement::InlineAsm { .. } | Statement::InlineDefn(_) | Statement::Match { .. } => Ok(()),
        // 2026-09-22 (D16 p3b): `open` — the netlist analysis consumes it; the
        // typechecker verifies its expressions type-check.
        Statement::Open(lhs, rhs) => {
            infer_type_only(lhs, ctx)?;
            infer_type_only(rhs, ctx)?;
            Ok(())
        }
        Statement::SyncBlock(body) => {
            for stmt in body {
                infer_statement(stmt, ctx)?;
            }
            Ok(())
        }
        Statement::Defer(body) | Statement::Mutex(body) => {
            for stmt in body {
                infer_statement(stmt, ctx)?;
            }
            Ok(())
        }
        Statement::MetadataAssignment(_, _) => Ok(()),
    }
}

/// 2026-07-25: Type-check tuple destructuring: let (a, b) = expr;
/// Extracts each element type from the tuple and binds the names.
fn check_let_destructure(
    names: &[String],
    expr: &Option<Expr>,
    declared: Option<&Type>,
    ctx: &mut TypecheckContext,
) -> Result<(), TypeError> {
    // 2026-10-26: never swallow an inference error into Int fallbacks — that
    // hid the real component types and produced mismatches far from the
    // binding. A tuple annotation still types the no-initializer form.
    let declared_elems = match declared {
        Some(Type::Tuple(types)) => Some(types.clone()),
        _ => None,
    };
    let elem_types = match expr {
        Some(e) => match infer_type_only(e, ctx)? {
            Type::Tuple(types) => types,
            found => {
                return Err(TypeError::TypeMismatch {
                    expected: "tuple".to_string(),
                    found: format!("{}", found),
                    context: format!("destructuring let ({})", names.join(", ")),
                });
            }
        },
        None => declared_elems.unwrap_or_else(|| vec![Type::int(); names.len()]),
    };
    declare_locals(ctx, names, expr.as_ref());
    let count = elem_types.len().min(names.len());
    for i in 0..count {
        ctx.bindings.insert(names[i].clone(), elem_types[i].clone());
    }
    Ok(())
}

/// 2026-07-25: Convert OutputType variants to Type.
fn output_type_to_type(ot: &OutputType) -> Type {
    match ot {
        OutputType::Single(ty) => ty.clone(),
        OutputType::Tuple(types) => Type::Tuple(types.iter().map(output_type_to_type).collect()),
        OutputType::Union(types) => Type::Union(types.iter().map(output_type_to_type).collect()),
        _ => Type::int(),
    }
}

/// Type-check a complete program.
/// 2026-08-05 (Phase 6): whether a declaration's contract is required.
/// `node`/`txn`/`asm` require a present, non-trivial contract; `defn` is
/// optional; `cell` is not checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContractKind {
    Optional,
    Required,
}

/// 2026-08-05 (Phase 6): collect `(kind, declaration-name, contract)` for every
/// contract-carrying declaration, including member transactions nested inside
/// `obj`/`cell`/`type` bodies.
fn collect_contract_checks<'a>(
    item: &'a TopLevel,
    out: &mut Vec<(ContractKind, &'a str, &'a Contract)>,
) {
    match item {
        TopLevel::Definition(d) => out.push((ContractKind::Optional, &d.name, &d.contract)),
        TopLevel::Transaction(t) => {
            // 2026-09-14 (machine-entry plan): a bootstrap node's single
            // bracket group is the HANDOFF postcondition — optional (a
            // bootstrap may declare no obligation), but when written it must
            // not be the trivial [true].
            let kind = if crate::analysis::lifecycle::is_monitor(t)
                || t.modifiers.iter().any(|m| m.name == "bootstrap")
            {
                ContractKind::Optional
            } else {
                ContractKind::Required
            };
            out.push((kind, &t.name, &t.contract))
        }
        TopLevel::AsmFn(a) => out.push((ContractKind::Required, &a.name, &a.contract)),
        // 2026-09-06 (ISR plan): ISR bodies run at interrupt priority — the
        // obligations are the proof surface, same discipline as asm.
        TopLevel::IsrHandler(h) => out.push((ContractKind::Required, &h.name, &h.contract)),
        TopLevel::Export(e) => collect_contract_checks(&e.inner, out),
        TopLevel::TypeDef(t) => {
            for m in &t.body.members {
                collect_contract_checks(m, out);
            }
        }
        TopLevel::Obj(o) => {
            for t in &o.transactions {
                out.push((ContractKind::Required, &t.name, &t.contract));
            }
        }
        TopLevel::Cell(c) => {
            for t in &c.transactions {
                out.push((ContractKind::Required, &t.name, &t.contract));
            }
        }
        TopLevel::Fuzzed { item, .. } => collect_contract_checks(item, out),
        TopLevel::SyncGroup { item, .. } => collect_contract_checks(item, out),
        _ => {}
    }
}

/// 2026-08-05 (Phase 6): validate contract obligations. `node`/`txn`/`asm`
/// require a present, non-trivial contract; `defn` contracts are optional but
/// an explicit `[true][true]` is rejected everywhere.
///
/// 2026-11-20 (wave-5 W5-3, SPEC §7.2): duplicate top-level constant
/// declarations are a namespace conflict — an error regardless of whether
/// the values are byte-identical (a second declaration is forbidden by the
/// one-name rule; the program's meaning must not depend on declaration
/// order). syscall.bv's table was deduped to unique names in the same
/// commit, so no existing source trips this. Exported constants unwrap to
/// their inner Constant, mirroring collect_constants.
/// 2026-11-20 (wave-6 §7.14, guard-based discharge): `checkfree` — every
/// subscript in a defn body must be statically in-bounds. Opt-in (only defns
/// carrying the modifier) and intra-procedural (a call is not walked into).
///
/// The obligation is discharged from the facts that DOMINATE the subscript,
/// built with `callgate::facts_of` — the same function the typechecker pushes
/// into `ctx.known_facts` while checking a guard body (see the `Guarded` arm
/// of `infer_statement`). Reusing it, rather than re-deriving guard semantics,
/// is what makes this a consumer of the proof engine instead of a second
/// opinion about it.
///
/// Two halves, both required:
///
/// * **F1 — upper bound.** A dominating fact `<idx> < <count(coll)>` (or
///   `<idx> <= <count(coll)> - 1`, and the mirrored `>`/`>=` spellings),
///   matched STRUCTURALLY on the index expression as written.
/// * **F2 — lower bound.** A dominating fact `<idx> >= 0` (or `0 <= <idx>`),
///   or `<idx>` declaring type `IndexIn(coll)` for the SAME collection — its
///   §15.4a construction rule gives `0 ..= count`, supplying the lower half
///   only. That is the correction: a bound is not a subscript licence.
///
/// A literal index into a fixed `Vector<_, N>` is the other discharge: the
/// length is static, so `< N` is a proof and not a guess. A literal into a
/// DYNAMIC collection is rejected — its length is not statically known, so a
/// small number proves nothing.
///
/// Rejection is the default. Anything the matcher cannot prove is an error
/// naming the collection, the failing half, and the guard to write.
fn check_checkfree_defns(items: &[TopLevel], errors: &mut Vec<TypeError>) {
    for defn in checkfree_defns(items) {
        errors.extend(checkfree_defn_obligation(defn));
    }
}

/// 2026-12-06 (typed-asm plan B5b / D3): the stack-pointer obligation.
///
/// `WritePhysReg#("sp", …)` moves the stack under the caller, so it is legal
/// only inside a `frame defn` — the modifier that promises the definition puts
/// the pointer back. Inside one, the restore is CHECKED rather than trusted:
/// the defn must capture the entry value (`let base: Int = ReadPhysReg#("sp")`)
/// and its last stack-pointer write must be that capture, so balance holds by
/// construction. Deliberately narrow: this proves restoration, not that every
/// intermediate offset is a multiple of the alignment — the latter is the
/// target's business.
fn check_frame_defns(items: &[TopLevel], errors: &mut Vec<TypeError>) {
    for defn in all_definitions(items) {
        let mut captures: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut writes: Vec<Expr> = Vec::new();
        collect_stack_pointer_uses(&defn.body, &mut captures, &mut writes);
        let is_frame = defn.modifiers.iter().any(|m| m.name == "frame");
        errors.extend(frame_defn_verdict(defn, is_frame, &captures, &writes));
    }
}

/// The verdict for one definition's stack-pointer usage (what/why/fix text in
/// each case). Kept separate from the walk so the rule reads as three cases.
fn frame_defn_verdict(
    defn: &Definition,
    is_frame: bool,
    captures: &std::collections::HashSet<String>,
    writes: &[Expr],
) -> Option<TypeError> {
    if writes.is_empty() {
        return is_frame.then(|| {
            frame_error(
                defn,
                "declares the stack-pointer obligation but never writes `sp` - drop `frame`, \
                 or restore `sp` from the value captured at entry",
            )
        });
    }
    if !is_frame {
        return Some(frame_error(
            defn,
            "writes the stack pointer; that is legal only in a `frame defn`, which promises \
             to put `sp` back - add the modifier and restore from the captured entry value",
        ));
    }
    if captures.is_empty() {
        return Some(frame_error(
            defn,
            "writes the stack pointer without capturing it - start with \
             `let base: Int = ReadPhysReg#(\"sp\")` so the restore can be checked",
        ));
    }
    let restored = writes
        .last()
        .is_some_and(|last| matches!(last, Expr::Identifier(n) if captures.contains(n)));
    if !restored {
        return Some(frame_error(
            defn,
            "does not end by restoring the captured stack pointer - the last write must be \
             `WritePhysReg#(\"sp\", base)` with the name bound to `ReadPhysReg#(\"sp\")` at entry",
        ));
    }
    None
}

fn frame_error(defn: &Definition, what: &str) -> TypeError {
    TypeError::InvalidOperation {
        operation: format!("`frame defn` '{}'", defn.name),
        type_name: what.to_string(),
    }
}

/// Every definition, in declaration order (top level or re-exported).
fn all_definitions(items: &[TopLevel]) -> Vec<&Definition> {
    items
        .iter()
        .filter_map(|item| match item {
            TopLevel::Definition(d) => Some(d),
            TopLevel::Export(e) => match e.inner.as_ref() {
                TopLevel::Definition(d) => Some(d),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

/// Collect the stack-pointer captures (`let n = ReadPhysReg#("sp")`) and the
/// arguments of every `WritePhysReg#("sp", …)` in program order.
fn collect_stack_pointer_uses(
    stmts: &[Statement],
    captures: &mut std::collections::HashSet<String>,
    writes: &mut Vec<Expr>,
) {
    for stmt in stmts {
        if let Statement::Let {
            name,
            expr: Some(e),
            ..
        } = stmt
        {
            if is_stack_pointer_capture(e) {
                captures.insert(name.clone());
            }
            note_stack_pointer_write(e, writes);
        }
        // Nested bodies recurse; every statement's expressions are visited with
        // the exhaustive visitor, so a new expression form cannot hide a write.
        match stmt {
            Statement::Guarded(_, inner)
            | Statement::Block(inner)
            | Statement::Defer(inner)
            | Statement::Mutex(inner)
            | Statement::SyncBlock(inner) => collect_stack_pointer_uses(inner, captures, writes),
            Statement::Foreach { body, .. } => collect_stack_pointer_uses(body, captures, writes),
            Statement::Match { arms, .. } => {
                for arm in arms {
                    collect_stack_pointer_uses(&arm.body, captures, writes);
                }
            }
            _ => {}
        }
        crate::ast::visit::walk_stmts(std::slice::from_ref(stmt), &mut |e: &Expr| {
            note_stack_pointer_write(e, writes)
        });
    }
}

fn is_stack_pointer_capture(e: &Expr) -> bool {
    matches!(e, Expr::Call(name, args, _) if name == "ReadPhysReg#" && quoted_is_sp(args.first()))
}

fn note_stack_pointer_write(e: &Expr, writes: &mut Vec<Expr>) {
    let Expr::Call(name, args, _) = e else {
        return;
    };
    if name != "WritePhysReg#" || !quoted_is_sp(args.first()) {
        return;
    }
    if let Some(value) = args.get(1) {
        writes.push(value.clone());
    }
}

fn quoted_is_sp(arg: Option<&Expr>) -> bool {
    matches!(arg, Some(Expr::Quoted(bytes)) if bytes == b"sp")
}

/// The definitions carrying the modifier — top-level or re-exported. The
/// export wrapper is unwrapped because `export defn` is the same promise.
fn checkfree_defns(items: &[TopLevel]) -> Vec<&Definition> {
    items
        .iter()
        .filter_map(|item| match item {
            TopLevel::Definition(d) => Some(d),
            TopLevel::Export(e) => match e.inner.as_ref() {
                TopLevel::Definition(d) => Some(d),
                _ => None,
            },
            _ => None,
        })
        .filter(|d| d.modifiers.iter().any(|m| m.name == "checkfree"))
        .collect()
}

/// One defn's obligation: collect the subscripts no fact discharges, each
/// WITH the facts that dominated it. The walk's fact stack is popped as it
/// unwinds, so a diagnostic built after the walk would describe the wrong
/// program point — the snapshot is the only correct input.
fn checkfree_defn_obligation(defn: &Definition) -> Vec<TypeError> {
    let types = declared_types_of(defn);
    // The defn's own precondition dominates the whole body: it is the
    // caller's obligation, discharged at every call site.
    let mut facts = crate::proof_engine::callgate::facts_of(&defn.contract.pre_condition);
    let mut sites: Vec<(Expr, Vec<Expr>)> = Vec::new();
    {
        let mut sink = |e: &Expr, facts: &[Expr]| {
            if subscript_undischarged(e, facts, &types) {
                sites.push((e.clone(), facts.to_vec()));
            }
        };
        walk_scoped_stmts(&defn.body, &mut facts, post_is_vacuous(defn), &mut sink);
    }
    sites
        .into_iter()
        .map(|(site, at_facts)| checkfree_error(&defn.name, &site, &at_facts, &types))
        .collect()
}

/// The declared type of every name in scope: parameters plus annotated
/// `let`s. Best-effort on purpose — a miss makes the check STRICTER, never
/// unsound, which is the only direction that is safe to be lazy.
fn declared_types_of(defn: &Definition) -> HashMap<String, Type> {
    let mut types: HashMap<String, Type> = defn
        .parameters
        .iter()
        .map(|(name, ty)| (name.clone(), ty.clone()))
        .collect();
    collect_annotated_lets(&defn.body, &mut types);
    types
}

/// Walk statements carrying the dominating fact stack. `Guarded` pushes its
/// condition's facts for the body and pops them on exit (mirroring the
/// typechecker's scoping), then keeps the fall-through facts when the body
/// always terminates — so `when bad { term … }; use_…` sees the negation.
///
/// The statement match is exhaustive (no `_` arm): a new `Statement` variant
/// fails to compile here rather than silently escaping the obligation, and
/// expression positions inside an ordinary statement go through
/// `ast::visit::walk_stmts` — the one exhaustive expression visitor.
fn walk_scoped_stmts(
    stmts: &[Statement],
    facts: &mut Vec<Expr>,
    post_vacuous: bool,
    sink: &mut impl FnMut(&Expr, &[Expr]),
) {
    for stmt in stmts {
        match stmt {
            Statement::Guarded(cond, body) => {
                let base = facts.len();
                facts.extend(crate::proof_engine::callgate::facts_of(cond));
                walk_scoped_stmts(body, facts, post_vacuous, sink);
                facts.truncate(base);
                if crate::analysis::termination::stmts_end_defn(body, post_vacuous) {
                    let negated = crate::proof_engine::callgate::fallthrough_facts(cond);
                    facts.extend(negated);
                }
            }
            Statement::Block(inner)
            | Statement::SyncBlock(inner)
            | Statement::Defer(inner)
            | Statement::Mutex(inner) => walk_scoped_stmts(inner, facts, post_vacuous, sink),
            Statement::Foreach { body, .. } => walk_scoped_stmts(body, facts, post_vacuous, sink),
            Statement::InlineDefn(inner) => {
                walk_scoped_stmts(&inner.body, facts, post_vacuous, sink)
            }
            // `Match` arms carry their own bindings; their patterns establish
            // no facts here, so subscripts inside an arm are checked against
            // the OUTER facts only. Conservative in the safe direction (fewer
            // facts ⇒ more rejections), and the arm bodies are still visited.
            Statement::Match { .. }
            | Statement::Let { .. }
            | Statement::Assign(..)
            | Statement::ArrowAssign { .. }
            | Statement::Term(_)
            | Statement::Tail(_)
            | Statement::Break
            | Statement::Trap
            | Statement::Halt
            | Statement::Yield
            | Statement::Check(_)
            | Statement::EndProgram(_)
            | Statement::Gate(_)
            | Statement::Wait(_)
            | Statement::Expression(_)
            | Statement::Expect(_)
            | Statement::MetadataAssignment(..)
            | Statement::Rollback(_)
            | Statement::FreeHint(_)
            | Statement::KeepHint(_)
            | Statement::TrgBinding { .. }
            | Statement::InlineAsm { .. }
            | Statement::Open(..) => {
                let snapshot = facts.clone();
                crate::ast::visit::walk_stmts(std::slice::from_ref(stmt), &mut |e| {
                    sink(e, &snapshot)
                });
            }
        }
    }
}

/// Record annotated `let` types reachable in the body. Best-effort on
/// purpose: an unrecorded binding fails F2, which is the safe direction.
fn collect_annotated_lets(stmts: &[Statement], types: &mut HashMap<String, Type>) {
    for stmt in stmts {
        match stmt {
            Statement::Let {
                name, ty: Some(t), ..
            } => {
                types.insert(name.clone(), t.clone());
            }
            Statement::Block(body)
            | Statement::SyncBlock(body)
            | Statement::Defer(body)
            | Statement::Mutex(body) => collect_annotated_lets(body, types),
            Statement::Guarded(_, body) => collect_annotated_lets(body, types),
            Statement::Foreach { body, .. } => collect_annotated_lets(body, types),
            Statement::InlineDefn(d) => collect_annotated_lets(&d.body, types),
            _ => {}
        }
    }
}

/// True when this expression is a subscript the facts do not discharge.
fn subscript_undischarged(expr: &Expr, facts: &[Expr], types: &HashMap<String, Type>) -> bool {
    let Expr::Index(receiver, index) = expr else {
        return false;
    };
    !subscript_proven(receiver, index, facts, types)
}

/// The two-half verdict for one subscript.
fn subscript_proven(
    receiver: &Expr,
    index: &Expr,
    facts: &[Expr],
    types: &HashMap<String, Type>,
) -> bool {
    if let Some(n) = fixed_vector_len(receiver, types) {
        if let Expr::Decimal(k) = index {
            return *k >= 0 && (*k as usize) < n;
        }
    }
    upper_bounded(receiver, index, facts) && lower_bounded(receiver, index, facts, types)
}

/// Is this defn's postcondition vacuous, in the sense `stmts_end_defn` means?
///
/// Shared by the two call sites that have a `Definition` in hand and by the
/// context-based one that has only `ctx`; the rule must not drift between them.
fn post_is_vacuous(defn: &Definition) -> bool {
    !defn.contract.explicit
        || defn.contract.post_authority
        || matches!(defn.contract.post_condition, Expr::Bool(true))
}

/// Is the postcondition of the defn currently being checked vacuous?
///
/// 2026-11-21 (wave-8): a defn's bare `term;` exits only when the gate is met.
/// `lower_bare_terms` folds a `true` post into an unconditional return
/// (`interpreter/eval.rs:2485`), so a vacuous post is exactly the case where the
/// term always exits — and therefore the only case where a guard body ending in
/// `term;` licenses its negation for the code after it. A non-vacuous post is
/// gated: whether it holds at that point is the verifier's business, not the
/// fact engine's.
fn current_defn_post_is_vacuous(ctx: &TypecheckContext) -> bool {
    let Some(name) = ctx.current_fn_name.as_deref() else {
        return true;
    };
    match ctx.fn_contracts.get(name) {
        Some(contract) => matches!(contract.post, Expr::Bool(true)),
        // No registered contract: the defn declared none, which is `[true][true]`.
        None => true,
    }
}

/// The same answer, from the item the obligation owns.

/// F1 — a dominating fact places `index` below the receiver's own count.
///
/// The goal goes to the SAME prover the contract gate trusts
/// (`callgate::prove_precondition`) instead of being matched structurally.
/// 2026-11-20 (wave-7 W7-2): the structural matcher only saw guards that
/// named the index expression verbatim, so `when i > 0 { when i <=
/// xs.Count#() { xs[i - 1] } }` was rejected even though the prover combines
/// those two facts into `i - 1 < n` without help. Delegating also means every
/// future improvement to the fact engine reaches `checkfree` for free — the
/// promise this obligation was supposed to make when it landed.
///
/// Structural equality still proves: the prover's first step is equality on
/// the conjunct, so an exactly-spelled guard is answered as before.
fn upper_bounded(receiver: &Expr, index: &Expr, facts: &[Expr]) -> bool {
    count_spellings(receiver)
        .iter()
        .map(|count| binary(BinaryOpKind::Lt, index.clone(), count.clone()))
        .any(|goal| subscript_proves(&goal, facts))
}

/// Every spelling of "the receiver's element count" the frontend produces.
///
/// `xs.Count#()` (dot surface) and `Count#(xs)` (call surface) are DISTINCT
/// symbols to the prover, so both must be offered as goals — a guard written
/// in one spelling has to discharge a subscript written in the other.
fn count_spellings(receiver: &Expr) -> [Expr; 2] {
    [
        Expr::MethodCall(
            Box::new(receiver.clone()),
            "Count#".to_string(),
            Vec::new(),
            None,
        ),
        Expr::Call("Count#".to_string(), vec![receiver.clone()], None),
    ]
}

/// Build `<lhs> <kind> <rhs>` as a goal expression.
fn binary(kind: BinaryOpKind, lhs: Expr, rhs: Expr) -> Expr {
    Expr::BinaryOp(kind, Box::new(lhs), Box::new(rhs))
}

/// Does the dominating fact set prove `goal`?
///
/// Only `Proven` counts: `Refuted` and `Unproven` both mean the obligation is
/// undischarged, and an obligation that accepts a refuted goal would certify
/// an out-of-bounds read.
fn subscript_proves(goal: &Expr, facts: &[Expr]) -> bool {
    matches!(
        crate::proof_engine::callgate::prove_precondition(goal, facts),
        crate::proof_engine::callgate::Verdict::Proven
    )
}

/// F2 — a dominating fact places `index` at or above zero, or the index is a
/// value of `IndexIn(<same collection>)` (construction gives `0 ..= count`).
fn lower_bounded(
    receiver: &Expr,
    index: &Expr,
    facts: &[Expr],
    types: &HashMap<String, Type>,
) -> bool {
    if lower_bound_proven(index, facts) {
        return true;
    }
    matches!(
        (coll_name(receiver), index_type_of(index, types)),
        (Some(coll), Some(bound_to)) if coll == bound_to
    )
}

/// F2's fact half — `index` is at or above zero.
///
/// As with F1, the goals go to the prover: `when i > 0` establishes
/// `i - 1 >= 0` for an offset subscript, which a structural `i >= 0` scan
/// cannot see.
fn lower_bound_proven(index: &Expr, facts: &[Expr]) -> bool {
    let zero = Expr::Decimal(0);
    [
        binary(BinaryOpKind::Ge, index.clone(), zero.clone()),
        binary(BinaryOpKind::Le, zero, index.clone()),
        binary(BinaryOpKind::Gt, index.clone(), Expr::Decimal(-1)),
    ]
    .iter()
    .any(|goal| subscript_proves(goal, facts))
}

/// The collection a subscript receiver names, if it is a plain identifier.
fn coll_name(receiver: &Expr) -> Option<&str> {
    match receiver {
        Expr::Identifier(n) => Some(n.as_str()),
        _ => None,
    }
}

/// The collection an index value is bound to, when it is a plain identifier
/// with an `IndexIn` declared type.
fn index_type_of<'a>(index: &Expr, types: &'a HashMap<String, Type>) -> Option<&'a str> {
    let Expr::Identifier(n) = index else {
        return None;
    };
    match types.get(n) {
        Some(Type::IndexIn(coll, _)) => Some(coll.as_str()),
        _ => None,
    }
}

/// The element count of a single-dimension fixed `Vector<_, [N]>`, when the
/// receiver is a name with that declared type.
fn fixed_vector_len(receiver: &Expr, types: &HashMap<String, Type>) -> Option<usize> {
    let name = coll_name(receiver)?;
    match types.get(name) {
        Some(Type::Vector(_, dims)) if dims.len() == 1 => dims[0].known_extent(),
        _ => None,
    }
}

/// Which half of the proof is missing, in the author's terms. Guard clauses,
/// not a chain: each condition owns exactly one explanation.
fn failing_half(
    receiver: &Expr,
    index: &Expr,
    coll: &str,
    facts: &[Expr],
    types: &HashMap<String, Type>,
) -> String {
    if coll_name(receiver).is_none() {
        return "the subscripted value is not a named binding, so no count is known".to_string();
    }
    if fixed_vector_len(receiver, types).is_some() {
        return format!("`{coll}` is a fixed Vector, but the index is not a literal inside it");
    }
    if !lower_bounded(receiver, index, facts, types) {
        return format!(
            "no dominating guard establishes `0 <= {index}`, and the index is not \
             declared `u32 in {coll}` — the lower half of the range is unproven"
        );
    }
    format!("no dominating guard establishes `{index} < {coll}.Count#()`")
}

/// The diagnostic: what failed, on which collection, and the guard to write.
fn checkfree_error(
    defn: &str,
    site: &Expr,
    facts: &[Expr],
    types: &HashMap<String, Type>,
) -> TypeError {
    let Expr::Index(receiver, index) = site else {
        return TypeError::FFIError {
            message: format!("checkfree `{defn}`: malformed subscript"),
        };
    };
    let coll = coll_name(receiver).unwrap_or("<expression>");
    let detail = failing_half(receiver, index, coll, facts, types);
    TypeError::FFIError {
        message: format!(
            "checkfree `{defn}`: the subscript on `{coll}` is not provably in-bounds — {detail}. \
             `checkfree` promises every subscript in this body is statically proven. Write the \
             guard it needs, e.g. `when 0 <= {index} {{ when {index} < {coll}.Count#() {{ … }}; }}`, \
             or drop the modifier if the bound is a runtime fact."
        ),
    }
}

fn check_duplicate_constants(items: &[TopLevel], errors: &mut Vec<TypeError>) {
    let mut seen: std::collections::HashMap<String, Option<String>> =
        std::collections::HashMap::new();
    for item in items {
        let constant = match item {
            TopLevel::Constant(c) => Some((c.name.as_str(), c.expr.to_string())),
            TopLevel::Export(e) => match e.inner.as_ref() {
                TopLevel::Constant(c) => Some((c.name.as_str(), c.expr.to_string())),
                _ => None,
            },
            _ => None,
        };
        let Some((name, expr_text)) = constant else {
            continue;
        };
        match seen.get(name) {
            Some(_) => {
                errors.push(TypeError::FFIError {
                    message: format!(
                        "duplicate constant `{name}` — a second declaration is a \n                         namespace conflict (SPEC §7.2: one declaration per name). \n                         Keep the first; rename the second if both are intended."
                    ),
                });
            }
            None => {
                seen.insert(name.to_string(), Some(expr_text));
            }
        }
    }
}

fn check_contract_obligations(items: &[TopLevel], errors: &mut Vec<TypeError>) {
    let mut contract_checks = Vec::new();
    for item in items {
        collect_contract_checks(item, &mut contract_checks);
    }
    for (kind, name, contract) in contract_checks {
        validate_contract(kind, name, contract, errors);
    }
}

/// 2026-08-05 (Phase 5): validate trait declarations and `impl` blocks.
/// - Every `impl X` must target a declared type (coherence).
/// - A type with an explicitly asserted trait must provide the trait's
///   required functions, logical fields, and op bindings (structural
///   conformance; defaults never satisfy a trait's own requirements).
fn check_trait_declarations(items: &[TopLevel], errors: &mut Vec<TypeError>) {
    let mut traits: std::collections::HashMap<&str, &TraitDef> = std::collections::HashMap::new();
    let mut declared: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut impls: std::collections::HashMap<&str, Vec<&ImplDef>> =
        std::collections::HashMap::new();
    let mut type_defs: Vec<&TypeDef> = Vec::new();
    for item in items {
        match item {
            TopLevel::Trait(t) => {
                traits.insert(&t.name, t);
            }
            TopLevel::Impl(i) => {
                impls.entry(i.target.as_str()).or_default().push(i);
            }
            TopLevel::TypeDef(t) => {
                declared.insert(&t.name);
                type_defs.push(t);
            }
            TopLevel::StaticStruct(s) => {
                declared.insert(&s.name);
            }
            TopLevel::Enum(e) => {
                declared.insert(&e.name);
            }
            TopLevel::Obj(o) => {
                declared.insert(&o.name);
            }
            TopLevel::Export(e) => match e.inner.as_ref() {
                TopLevel::TypeDef(t) => {
                    declared.insert(&t.name);
                    type_defs.push(t);
                }
                _ => {}
            },
            _ => {}
        }
    }
    // Impl coherence: every impl targets a declared type.
    for (target, _) in &impls {
        if !declared.contains(*target) {
            errors.push(TypeError::InvalidOperation {
                operation: format!("impl"),
                type_name: (*target).to_string(),
            });
        }
    }
    // Structural conformance for explicitly asserted traits.
    let assertions: Vec<(&&TypeDef, &str)> = type_defs
        .iter()
        .flat_map(|t| t.traits.iter().map(move |n| (t, n.as_str())))
        .collect();
    for (t, trait_name) in assertions {
        check_trait_assertion(t, trait_name, &traits, &impls, errors);
    }
}

/// 2026-08-05 (Phase 5): verify one explicitly asserted trait on a type. The
/// type must provide each of the trait's required functions and op bindings.
fn check_trait_assertion<'a>(
    t: &TypeDef,
    trait_name: &str,
    traits: &std::collections::HashMap<&'a str, &'a TraitDef>,
    impls: &std::collections::HashMap<&str, Vec<&ImplDef>>,
    errors: &mut Vec<TypeError>,
) {
    let Some(trait_def) = traits.get(trait_name) else {
        errors.push(TypeError::UndefinedVariable {
            name: trait_name.to_string(),
            available: Vec::new(),
        });
        return;
    };
    let type_impls = impls.get(t.name.as_str()).cloned().unwrap_or_default();
    let provided_fns = type_function_names(t, type_impls.clone());
    for f in &trait_def.functions {
        if f.body.is_empty() && !provided_fns.contains(f.name.as_str()) {
            errors.push(TypeError::InvalidOperation {
                operation: format!("trait '{}' requires '{}'", trait_name, f.name),
                type_name: t.name.clone(),
            });
        }
    }
    let provided_ops = type_op_names(t, type_impls);
    for op in &trait_def.op_bindings {
        if !provided_ops.contains(&op.name) {
            errors.push(TypeError::InvalidOperation {
                operation: format!("trait '{}' requires op '{}'", trait_name, op.name),
                type_name: t.name.clone(),
            });
        }
    }
}

/// 2026-08-05 (Phase 5): the function names a type provides — its own defn
/// members plus the functions attached through `impl` blocks.
fn type_function_names(t: &TypeDef, impls: Vec<&ImplDef>) -> std::collections::HashSet<String> {
    let mut names = std::collections::HashSet::new();
    for m in &t.body.members {
        if let TopLevel::Definition(d) = m {
            names.insert(d.name.clone());
        }
    }
    names.extend(
        impls
            .iter()
            .flat_map(|i| i.functions.iter().map(|f| f.name.clone())),
    );
    names
}

/// 2026-08-05 (Phase 5): the op binding names a type provides — its own
/// bindings plus those attached through `impl` blocks.
fn type_op_names(t: &TypeDef, impls: Vec<&ImplDef>) -> std::collections::HashSet<String> {
    let mut names: std::collections::HashSet<String> = t
        .body
        .op_bindings
        .iter()
        .map(|op| op.name.clone())
        .collect();
    names.extend(
        impls
            .iter()
            .flat_map(|i| i.op_bindings.iter().map(|op| op.name.clone())),
    );
    names
}

/// 2026-08-05 (Phase 6): a contract is a tautology when both pre and post are
/// the literal `true` expression — `true ⇒ true` holds trivially.
fn is_tautological(contract: &Contract) -> bool {
    matches!(contract.pre_condition, Expr::Bool(true))
        && matches!(contract.post_condition, Expr::Bool(true))
}

/// 2026-08-05 (Phase 6): validate one declaration's contract.
fn validate_contract(
    kind: ContractKind,
    name: &str,
    contract: &Contract,
    errors: &mut Vec<TypeError>,
) {
    if kind == ContractKind::Optional && contract.explicit && is_tautological(contract) {
        errors.push(TypeError::TautologicalContract);
        return;
    }
    if kind != ContractKind::Required {
        return;
    }
    if !contract.explicit {
        errors.push(TypeError::MissingContract {
            declaration: name.to_string(),
        });
    } else if is_tautological(contract) {
        errors.push(TypeError::TautologicalContract);
    }
}

/// Is `ty` a sequence member a `coll` type may scaffold from — a `Ptr<T>`, a
/// fixed `T[N]` array, or a nested buffer struct (`inner: ListBuffer<T>`
/// whose slots contain a `Ptr`/array)? Structural, never a name match
/// (rule 14/18). `slot_lookup` resolves a nested struct's slots (one level).
fn is_sequence_member_ty(
    ty: &Type,
    slot_lookup: &dyn Fn(&str) -> Option<Vec<(String, Type)>>,
) -> bool {
    match ty {
        Type::Ptr(_) => true,
        // T[N] — a Vector with one dimension whose element is not the array.
        Type::Vector(elem, dims) if dims.len() == 1 => elem.as_ref() != ty,
        // Nested buffer (`inner: ListBuffer<T>`) — resolve its slots.
        Type::Custom(n) | Type::Applied(n, _) => slot_lookup(n).map_or(false, |slots| {
            slots.iter().any(|(_, t)| {
                matches!(t, Type::Ptr(_)) || matches!(t, Type::Vector(_, dims) if dims.len() == 1)
            })
        }),
        _ => false,
    }
}

/// 2026-08-15 (coll plan §3.2): validate `coll obj`/`coll struct`
/// declarations. The compiler owns Length semantics from the type's ONE
/// sequence member:
/// - exactly one sequence member (`Ptr<T>` or `T[N]`) — zero or two is an
///   error, never a silent guess;
/// - `coll struct` is fixed `T[N]` only (a `Ptr<T>` member errors this slice);
/// - no slot named `len` or `cap` (both are compiler-owned);
/// - `op Grow`/`op Shrink` bindings take the handle only (`#Lh`) — a two-arg
///   form is an error.
fn check_coll_declarations(items: &[TopLevel], errors: &mut Vec<TypeError>) {
    // 2026-08-15 (coll plan §3.2, nested buffers): resolve a nested buffer
    // struct's slots (`ListBuffer<T>` → [data]) so `inner: ListBuffer<T>` is
    // recognized as a sequence member.
    let slot_map: std::collections::HashMap<String, Vec<(String, Type)>> = items
        .iter()
        .filter_map(|item| match item {
            TopLevel::TypeDef(t) if !t.body.slots.is_empty() => Some((
                t.name.clone(),
                t.body
                    .slots
                    .iter()
                    .map(|s| (s.name.clone(), s.ty.clone()))
                    .collect(),
            )),
            TopLevel::StaticStruct(s) if !s.fields.is_empty() => {
                Some((s.name.clone(), s.fields.clone()))
            }
            _ => None,
        })
        .collect();
    let slot_lookup = |n: &str| slot_map.get(n).cloned();
    for item in items {
        let (name, slots, is_coll, is_struct) = match item {
            TopLevel::TypeDef(t) if t.coll => (
                t.name.as_str(),
                t.body
                    .slots
                    .iter()
                    .map(|s| (s.name.as_str(), &s.ty))
                    .collect::<Vec<_>>(),
                true,
                false,
            ),
            TopLevel::StaticStruct(s) if s.coll => (
                s.name.as_str(),
                s.fields
                    .iter()
                    .map(|(n, t)| (n.as_str(), t))
                    .collect::<Vec<_>>(),
                true,
                true,
            ),
            _ => continue,
        };

        let seq_count = slots
            .iter()
            .filter(|(_, t)| is_sequence_member_ty(t, &slot_lookup))
            .count();
        if seq_count != 1 {
            errors.push(TypeError::InvalidOperation {
                operation: format!(
                    "a `coll` type must declare exactly one sequence member (`Ptr<T>` or `T[N]`); \
                     '{name}' declares {seq_count}"
                ),
                type_name: name.to_string(),
            });
            continue;
        }
        // `coll struct` — fixed T[N] only (ambiguity #1). A Ptr<T> member is
        // out of scope this slice (needs a length-prefix buffer convention).
        if is_struct {
            let ptr_member = slots.iter().find(|(_, t)| matches!(t, Type::Ptr(_)));
            if let Some((member, _)) = ptr_member {
                errors.push(TypeError::InvalidOperation {
                    operation: format!(
                        "a `coll struct` sequence member must be a fixed `T[N]` array; \
                         '{name}' member '{member}' is `Ptr` (deferred this slice)"
                    ),
                    type_name: name.to_string(),
                });
            }
        }
        // length/capacity are compiler-owned — never declared fields.
        for (slot_name, _) in &slots {
            if *slot_name == "len" {
                errors.push(TypeError::InvalidOperation {
                    operation: format!(
                        "the length of a `coll` type is compiler-owned; '{name}' must not declare a 'len' field"
                    ),
                    type_name: name.to_string(),
                });
            }
            if *slot_name == "cap" {
                errors.push(TypeError::InvalidOperation {
                    operation: format!(
                        "the capacity of a `coll` type is compiler-owned; '{name}' must not declare a 'cap' field \
                         (use the capacity intrinsics)"
                    ),
                    type_name: name.to_string(),
                });
            }
        }
        // Grow/Shrink are strategy bindings (`op Grow: grow(#Lh)`) — the
        // handle-only form (ambiguity #2): a two-arg binding is an error.
        if let TopLevel::TypeDef(t) = item {
            for b in &t.body.op_bindings {
                if matches!(b.name.as_str(), "Grow" | "Shrink") {
                    let arg_count = match &b.expr {
                        Expr::Call(_, args, _) => args.len(),
                        _ => 0,
                    };
                    if arg_count > 1 {
                        errors.push(TypeError::InvalidOperation {
                            operation: format!(
                                "`op {}` on a `coll` type takes the collection handle only (`#Lh`); \
                                 found {arg_count} args",
                                b.name
                            ),
                            type_name: name.to_string(),
                        });
                    }
                }
            }
        }
    }
}

/// Report every `hold` fact body in a reactive position (software surface).
fn scan_hold_bodies(items: &[TopLevel], errors: &mut Vec<TypeError>) {
    for item in items {
        scan_hold_item(item, errors);
    }
}

fn scan_hold_item(item: &TopLevel, errors: &mut Vec<TypeError>) {
    match item {
        TopLevel::Definition(d) | TopLevel::TypeDefOperator(d) => scan_hold_body(&d.body, errors),
        TopLevel::Transaction(t) => scan_hold_body(&t.body, errors),
        TopLevel::Init(i) => scan_hold_body(&i.body, errors),
        TopLevel::Cell(c) => {
            for t in &c.transactions {
                scan_hold_body(&t.body, errors);
            }
            for d in &c.definitions {
                scan_hold_body(&d.body, errors);
            }
        }
        TopLevel::Impl(i) => {
            for d in &i.functions {
                scan_hold_body(&d.body, errors);
            }
        }
        TopLevel::TypeDef(t) => scan_hold_bodies(&t.body.members, errors),
        TopLevel::Obj(o) => {
            for t in &o.transactions {
                scan_hold_body(&t.body, errors);
            }
        }
        _ => {}
    }
}

fn scan_hold_body(stmts: &[Statement], errors: &mut Vec<TypeError>) {
    for stmt in stmts {
        match stmt {
            Statement::Guarded(_, body) => {
                if body.iter().any(is_hold_marker) {
                    errors.push(TypeError::HoldOutsideLawContext);
                }
                scan_hold_body(body, errors);
            }
            Statement::Block(b)
            | Statement::SyncBlock(b)
            | Statement::Mutex(b)
            | Statement::Defer(b) => scan_hold_body(b, errors),
            Statement::Foreach { body, .. } => scan_hold_body(body, errors),
            Statement::Match { arms, .. } => {
                for arm in arms {
                    scan_hold_body(&arm.body, errors);
                }
            }
            _ => {}
        }
    }
}

fn is_hold_marker(stmt: &Statement) -> bool {
    matches!(
        stmt,
        Statement::MetadataAssignment(key, crate::ast::PropertyValue::Bool(true)) if key == "hold"
    )
}

pub fn check_program(
    items: &mut [TopLevel],
    universe: &TypeUniverse,
) -> Result<(), Vec<TypeError>> {
    check_program_with_target(items, universe, None, false)
}

/// 2026-09-06 (plan 2026-09-06-isr-handlers-and-sections.md): program
/// typecheck with the active target profile's ISR mechanism — the
/// configured default behind `isr handler @ vec: ...` when the declaration
/// names none explicitly. None = no profile (the compiler never invents a
/// vector table layout; mechanism-less ISR declarations error with the fix).
pub fn check_program_with_target(
    items: &mut [TopLevel],
    universe: &TypeUniverse,
    isr_mechanism: Option<&str>,
    surface_electronics: bool,
) -> Result<(), Vec<TypeError>> {
    check_before_guard_lowering(items, universe, isr_mechanism, surface_electronics)?
        .lower_guards(items);
    Ok(())
}

/// Guard proofs are indexed against the checked program. Consume them only
/// after the last edit or replace them with proofs from a fresh check.
pub(crate) struct CheckedGuards(std::collections::HashSet<(String, usize, String)>);

impl CheckedGuards {
    pub(crate) fn lower_guards(self, items: &mut [TopLevel]) {
        eliminate_proven_guards(items, &self.0);
        crate::proof_engine::ledger::dump();
    }
}

/// 2026-12-29: check the original member so dispatch survives projection
/// onto pre-guard HIR. Retire this bridge when checking runs on HIR.
enum MemberBody<'a> {
    Transaction(&'a Transaction),
    Definition(&'a Definition),
    TraitDefault(&'a Definition),
}

// A policy marker is bound to the declaration before import renaming.
// The scoped override is restored even on a failed or repeated check.
fn check_scoped<T>(modifiers: &[crate::ast::Annotation], check: impl FnOnce() -> T) -> T {
    if modifiers
        .iter()
        .any(|m| m.name == crate::parser::policies::CONTRACT_REQUIREMENT)
    {
        crate::config_tuning::with_strict_contract_gate(check)
    } else {
        check()
    }
}

fn check_member_body(
    mut ctx: TypecheckContext<'_>,
    member: MemberBody<'_>,
    errors: &mut Vec<TypeError>,
) {
    ctx.in_defn = matches!(member, MemberBody::Definition(_));
    let (params, output, body, modifiers) = match member {
        MemberBody::Transaction(t) => (&t.parameters, &t.output_type, &t.body, &t.modifiers),
        MemberBody::Definition(d) | MemberBody::TraitDefault(d) => {
            (&d.parameters, &d.output_type, &d.body, &d.modifiers)
        }
    };
    ctx.bindings.extend(params.iter().cloned());
    ctx.current_output_type = output.as_ref().map(output_type_to_type);
    check_scoped(modifiers, || {
        for stmt in body {
            if let Err(e) = infer_statement(stmt, &mut ctx) {
                errors.push(e);
            }
        }
    });
}

pub(crate) fn check_before_guard_lowering(
    items: &mut [TopLevel],
    universe: &TypeUniverse,
    isr_mechanism: Option<&str>,
    surface_electronics: bool,
) -> Result<CheckedGuards, Vec<TypeError>> {
    loop {
        if let Some(checked) = check_revision(items, universe, isr_mechanism, surface_electronics)?
        {
            return Ok(checked);
        }
    }
}

// 2026-08-22 (Phase 5, SPEC §8.5): the parser provisionally treats bare
// relationships as refinement parents. Once traits are known, move those
// names to explicit assertions and collapse duplicates on every revision.
fn classify_trait_parents(items: &mut [TopLevel]) {
    let traits: std::collections::HashSet<_> = items
        .iter()
        .filter_map(|item| match item {
            TopLevel::Trait(t) => Some(t.name.clone()),
            _ => None,
        })
        .collect();
    for item in items {
        let TopLevel::TypeDef(td) = item else {
            continue;
        };
        if let Some(Expr::Identifier(name)) = td.parent.as_deref()
            && traits.contains(name)
        {
            td.traits.push(name.clone());
            td.parent = None;
        }
        let mut seen = std::collections::HashSet::new();
        td.traits.retain(|name| seen.insert(name.clone()));
    }
}

// 2026-12-29: each retry removes at least one proven alias declaration.
// Drop the previous revision's evidence before checking the direct calls.
fn check_revision(
    items: &mut [TopLevel],
    universe: &TypeUniverse,
    isr_mechanism: Option<&str>,
    surface_electronics: bool,
) -> Result<Option<CheckedGuards>, Vec<TypeError>> {
    PROVEN_GUARDS.with(|set| set.borrow_mut().clear());
    crate::proof_engine::ledger::clear();
    classify_trait_parents(items);
    // 2026-10-16 (term-semantics plan step 6): arrowless output inference —
    // a defn/txn with NO `-> T` whose body's first value `term <e>;` or
    // tail resolves to type T records T on the item, so every downstream
    // consumer (the fn_return_types call table below, the Spawn Task<R>
    // registration in the state pre-collect, the body's own output check,
    // the backend's signature emission) sees one effective type. No value
    // site, or one the minimal inference context cannot resolve, leaves
    // the item arrowless = Void — the pre-existing behaviour, never an
    // error. Runs BEFORE the pre-collects; fixpoint over forward refs.
    output_inference::infer_arrowless_outputs(items, universe);
    // 2026-07-14: Pre-collect state variable bindings from top-level `let`
    // so they are visible to all transactions and definitions.
    let mut state_bindings: std::collections::HashMap<String, Type> = items
        .iter()
        .filter_map(|item| {
            match item {
                TopLevel::Statement(stmt) => {
                    if let Statement::Let { name, ty, expr, .. } = stmt.as_ref() {
                        if let Some(t) = ty {
                            return Some((name.clone(), t.clone()));
                        }
                        // 2026-08-22 (Phase 8): a TYPELESS top-level let whose
                        // initializer is a callable spawn still yields a
                        // Task<R> — register it so later top-level statements
                        // see the handle (`let a = await t;`).
                        if let Some(Expr::Spawn { type_name, .. }) = expr.as_ref() {
                            if let Some(ret) = items.iter().find_map(|i| match i {
                                TopLevel::Definition(d) if d.name == *type_name => {
                                    d.output_type.as_ref().and_then(|ot| match ot {
                                        OutputType::Single(t) => Some(t.clone()),
                                        _ => None,
                                    })
                                }
                                _ => None,
                            }) {
                                return Some((name.clone(), Type::Task(Box::new(ret))));
                            }
                        }
                    }
                }
                TopLevel::Constant(c) => {
                    return Some((c.name.clone(), c.ty.clone()));
                }
                // 2026-09-27 (E2): a data table binds its name at the
                // declared vector type so an indexed field (`value:
                // w[i][j]`) infers the cell type; resolution to a literal
                // cell is electronics analysis's job.
                TopLevel::Data(t) => {
                    return Some((t.name.clone(), t.ty.clone()));
                }
                // 2026-08-27 (cbv-HW plan Slice B): an @-addressed trigger is
                // an MMIO INPUT pin — its VALUE is a readable Int in txn/defn
                // bodies on every target (volatile load on embedded, pin wire
                // on circuits). Registered READ-ONLY (init_names): pins are
                // driven by hardware; programs only observe them.
                TopLevel::Trigger(trg) => {
                    return Some((trg.name.clone(), Type::int()));
                }
                // 2026-12-09 (W1, plan 2026-12-09-hardware-closure-and-allocation.md):
                // An MMIO register file. The device name is registered as a
                // custom type whose name IS the device name; field accesses
                // (`uart.data`) are resolved by the typechecker's field-access
                // logic (see `Expr::Field` arm).
                TopLevel::Device(dev) => {
                    return Some((dev.name.clone(), Type::Custom(dev.name.clone())));
                }
                // 2026-08-23: `export let` wraps a Constant OR a typed Let
                // statement — unwrap both so exported constants are visible
                // to the file's own bodies (posix/io.bv's FD_STDOUT was
                // invisible to its own defns).
                TopLevel::Export(e) => match e.inner.as_ref() {
                    TopLevel::Constant(c) => {
                        return Some((c.name.clone(), c.ty.clone()));
                    }
                    TopLevel::Statement(stmt) => {
                        if let Statement::Let {
                            name, ty: Some(t), ..
                        } = stmt.as_ref()
                        {
                            return Some((name.clone(), t.clone()));
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
            None
        })
        .collect();

    // 2026-09-23 (E1): instance-array elements ALSO register the base name
    // as a vector of the element type — `let r_pu[0]` binds `r_pu[0]` AND
    // `r_pu: Resistor[·]` so the base expression in `r_pu[0].a` typechecks
    // (Index unwraps one layer per bracket group; sizes are type-irrelevant
    // here — the element count lives in the expanded sibling bindings).
    let mut array_bases: std::collections::HashMap<String, Type> = std::collections::HashMap::new();
    for (name, ty) in &state_bindings {
        if let Some((base, dims)) = name.split_once('[') {
            if name.ends_with(']') && !base.is_empty() {
                let mut wrapped = ty.clone();
                for _ in 0..dims.matches('[').count() + 1 {
                    wrapped =
                        Type::Vector(Box::new(wrapped), vec![crate::ast::Dimension::Anonymous(1)]);
                }
                array_bases.entry(base.to_string()).or_insert(wrapped);
            }
        }
    }
    for (base, ty) in array_bases {
        state_bindings.entry(base).or_insert(ty);
    }

    // 2026-08-09 (init kind, Phase 2): init names → type, collected SEPARATELY
    // from state_bindings so init is read-only (not a mutable `state_key`) but
    // still visible to every txn/defn body that reads it.
    let init_bindings: std::collections::HashMap<String, Type> = items
        .iter()
        .filter_map(|item| match item {
            TopLevel::Init(i) => Some((i.name.clone(), i.ty.clone())),
            _ => None,
        })
        .collect();

    let mut errors = Vec::new();

    // 2026-11-09: a `hold` fact body is a static obligation. The software
    // pipeline enforces laws at top level and in obj/type bodies only; a
    // `hold` inside a reactive body is rejected rather than silently run as
    // a guard. (The electronics surface consumes `hold` fact regions.)
    if !surface_electronics {
        scan_hold_bodies(items, &mut errors);
    }

    // 2026-08-09 (init kind, Phase 2): set-once — an `init` name may be
    // declared exactly once (its seeding IS the one write). A duplicate
    // declaration is a compile error, as is re-seeding via a later `init`.
    {
        let mut seen: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
        for (i, item) in items.iter().enumerate() {
            if let TopLevel::Init(init) = item {
                match seen.entry(init.name.as_str()) {
                    std::collections::hash_map::Entry::Occupied(_) => {
                        errors.push(TypeError::InvalidOperation {
                            operation: format!(
                                "duplicate `init` declaration for '{}' — an init is seeded \
                                 exactly once before beginprogram",
                                init.name
                            ),
                            type_name: "init".into(),
                        });
                    }
                    std::collections::hash_map::Entry::Vacant(e) => {
                        e.insert(i);
                    }
                }
            }
        }
    }

    // 2026-08-09 (init kind, Phase 2): ordering — seeding runs before
    // beginprogram, so every `init` declaration must precede the program's
    // entry loop. An init after a beginprogram marker would seed too late.
    {
        let mut begin_seen = false;
        for item in items.iter() {
            if contains_beginprogram_in_item(item) {
                begin_seen = true;
            } else if let TopLevel::Init(init) = item {
                if begin_seen {
                    errors.push(TypeError::InvalidOperation {
                        operation: format!(
                            "`init {}` appears after a beginprogram entry — seeding must \
                             happen before beginprogram",
                            init.name
                        ),
                        type_name: "init".into(),
                    });
                }
            }
        }
    }

    // 2026-08-05 (Phase 6): contract obligations.
    // - `defn`: contract optional; an explicit [true][true] is rejected.
    // - `node`/`txn`/`asm`: contract required (present and non-trivial).
    // - `cell`: not required.
    check_contract_obligations(items, &mut errors);
    // 2026-11-20 (wave-5 W5-3, SPEC §7.2): the unqualified namespace holds
    // ONE declaration per name — duplicate top-level constants are a
    // conflict. Before this check the compiler silently accepted
    // redeclarations with last-write-wins (verified: `const X = 5; const
    // X = 7;` compiled and read 7), so a merge editing one copy of a
    // duplicated constant silently flipped its meaning. Conflicting values
    // are errors; byte-identical values warn (the SPEC forbids the second
    // declaration, but existing tables like the pre-dedupe syscall.bv
    // carried identical duplicates — those get the warning until their
    // owners dedupe).
    check_duplicate_constants(items, &mut errors);
    // 2026-11-20 (wave-6 §7.14): the `checkfree` subscript-bounds obligation.
    // Opt-in per defn; consumes the same guard facts the call-site contract
    // gate trusts (SPEC §15.4a).
    check_checkfree_defns(items, &mut errors);
    check_frame_defns(items, &mut errors);
    // 2026-08-05 (Phase 5): trait declarations, impl coherence, and explicit
    // trait conformance.
    check_trait_declarations(items, &mut errors);
    // 2026-08-15 (coll plan §3.2): coll declarations — sequence-member
    // derivation, coll-struct fixed-T[N], compiler-owned len/cap, handle-only
    // Grow/Shrink bindings.
    check_coll_declarations(items, &mut errors);

    // 2026-07-25: Pre-collect function return types for call inference.
    let fn_return_types: HashMap<String, Type> = items
        .iter()
        .filter_map(|item| {
            // 2026-07-25: Extract return type from a Definition or exported Definition.
            fn defn_return_type(d: &Definition) -> Option<Type> {
                d.output_type.as_ref().and_then(|ot| match ot {
                    OutputType::Single(Type::Tuple(_)) => {
                        Some(ot.all_types().into_iter().next().unwrap_or(Type::int()))
                    }
                    OutputType::Single(ty) => Some(ty.clone()),
                    OutputType::Tuple(types) => Some(Type::Tuple(
                        types.iter().map(|t| output_type_to_type(t)).collect(),
                    )),
                    _ => None,
                })
            }
            match item {
                TopLevel::Definition(d) => defn_return_type(d).map(|ty| (d.name.clone(), ty)),
                TopLevel::Export(e) => match &*e.inner {
                    TopLevel::Definition(d) => defn_return_type(d).map(|ty| (d.name.clone(), ty)),
                    _ => None,
                },
                // 2026-08-03 (node bridge): transaction return types — `term
                // store_text(name)` on a CStr-returning txn must see CStr, not the
                // Int fallback (which only happened to work for Int-returning txns).
                TopLevel::Transaction(t) => t.output_type.as_ref().and_then(|ot| match ot {
                    OutputType::Single(ty) => Some((t.name.clone(), ty.clone())),
                    _ => None,
                }),
                // 2026-07-31 (Phase 2): frgn return types — `term frgn_foo(x)`
                // must see the declared foreign return type, not the Int fallback.
                TopLevel::ForeignBinding(fb) => {
                    let briev_name = fb
                        .briev_name
                        .clone()
                        .unwrap_or_else(|| fb.foreign_name.clone());
                    fb.success_output
                        .first()
                        .map(|(_, ty)| (briev_name, ty.clone()))
                }
                _ => None,
            }
        })
        .collect();

    let optional_frgns: std::collections::HashSet<String> = items
        .iter()
        .filter_map(|item| match item {
            TopLevel::ForeignBinding(fb) if fb.is_optional => Some(
                fb.briev_name
                    .clone()
                    .unwrap_or_else(|| fb.foreign_name.clone()),
            ),
            _ => None,
        })
        .collect();

    // 2026-07-31: Pre-collect user function/txn parameter types for call-arg
    // validation (Phase 2 — re-establish type validation).
    let fn_param_types: HashMap<String, Vec<Type>> = items
        .iter()
        .filter_map(|item| {
            let (name, params) = match item {
                TopLevel::Definition(d) => (
                    d.name.clone(),
                    d.parameters
                        .iter()
                        .map(|(_, t)| t.clone())
                        .collect::<Vec<_>>(),
                ),
                TopLevel::Transaction(t) => (
                    t.name.clone(),
                    t.parameters
                        .iter()
                        .map(|(_, t)| t.clone())
                        .collect::<Vec<_>>(),
                ),
                TopLevel::Export(e) => match &*e.inner {
                    TopLevel::Definition(d) => (
                        d.name.clone(),
                        d.parameters
                            .iter()
                            .map(|(_, t)| t.clone())
                            .collect::<Vec<_>>(),
                    ),
                    _ => return None,
                },
                _ => return None,
            };
            Some((name, params))
        })
        .collect();

    // 2026-10-19 (contract tiers, Option 1 ruling — plan
    // 2026-10-19-contract-tiers-and-regularity.md): per-DEFN contracts for
    // call-site discharge. A transaction's precondition is a reactive wake
    // condition (scheduling obligation), NOT a call obligation — txn call
    // sites are out of the gate's scope by design.
    //
    // 2026-10-20 (bucket 2): carry the POSTCONDITION too. A `let r = f(...)`
    // turns the callee's post into facts about `r`; registration therefore
    // happens when EITHER side is nontrivial (many lanes have `[true]` pre
    // and a useful post).
    fn defn_contract(
        name: String,
        d: &Definition,
    ) -> Option<(String, crate::proof_engine::callgate::FnContract)> {
        let pre_true = matches!(d.contract.pre_condition, crate::ast::Expr::Bool(true));
        let post_true = matches!(d.contract.post_condition, crate::ast::Expr::Bool(true));
        if pre_true && post_true {
            return None;
        }
        Some((
            name,
            crate::proof_engine::callgate::FnContract {
                params: d.parameters.iter().map(|(p, _)| p.clone()).collect(),
                pre: d.contract.pre_condition.clone(),
                post: d.contract.post_condition.clone(),
            },
        ))
    }
    // Methods count too: a chained `buf.put_u8(..).put_bytes(..)` establishes
    // `.len`/`.cap` post facts only if the receiver's member contract is in
    // the registry (the receiver becomes parameter 0).
    let fn_contracts: HashMap<String, crate::proof_engine::callgate::FnContract> = items
        .iter()
        .flat_map(
            |item| -> Vec<(String, crate::proof_engine::callgate::FnContract)> {
                match item {
                    TopLevel::Definition(d) => {
                        defn_contract(d.name.clone(), d).into_iter().collect()
                    }
                    TopLevel::Export(e) => match &*e.inner {
                        TopLevel::Definition(d) => {
                            defn_contract(d.name.clone(), d).into_iter().collect()
                        }
                        _ => Vec::new(),
                    },
                    TopLevel::TypeDef(t) => t
                        .body
                        .members
                        .iter()
                        .filter_map(|m| match m {
                            TopLevel::Definition(d) => {
                                defn_contract(format!("{}::{}", t.name, d.name), d)
                            }
                            _ => None,
                        })
                        .collect(),
                    _ => Vec::new(),
                }
            },
        )
        .collect();
    // 2026-08-14 (generic `defn f<T>` dispatch): a defn's declared type params
    // (e.g. `["T"]` for `defn first<T>`), for call-site inference + substitution.
    let fn_type_params: HashMap<String, Vec<String>> = items
        .iter()
        .filter_map(|item| {
            let name = match item {
                TopLevel::Definition(d) => &d.name,
                TopLevel::Transaction(t) => &t.name,
                TopLevel::Export(e) => match &*e.inner {
                    TopLevel::Definition(d) => &d.name,
                    _ => return None,
                },
                _ => return None,
            };
            let params: Vec<String> = match item {
                TopLevel::Definition(d) => d.type_params.iter().map(|p| p.name.clone()).collect(),
                TopLevel::Transaction(t) => t.type_params.iter().map(|p| p.name.clone()).collect(),
                TopLevel::Export(e) => match &*e.inner {
                    TopLevel::Definition(d) => {
                        d.type_params.iter().map(|p| p.name.clone()).collect()
                    }
                    _ => vec![],
                },
                _ => vec![],
            };
            if params.is_empty() {
                None
            } else {
                Some((name.clone(), params))
            }
        })
        .collect();

    // 2026-10-13 (static trait-constrained generics, SPEC §8.6): the BOUND of
    // each type param, parallel to `fn_type_params`. `<T: Counter>` records
    // `("T", Some("Counter"))`; a plain `<T>` records `("T", None)`. The trait
    // name is read from a `Type::Custom` bound (the only bound form a single
    // trait constraint takes). Built for every defn WITH type params, so the
    // body check can learn what each param requires.
    let fn_type_param_bounds: HashMap<String, Vec<(String, Option<String>)>> = items
        .iter()
        .filter_map(|item| {
            let (name, type_params) = match item {
                TopLevel::Definition(d) => (&d.name, &d.type_params),
                TopLevel::Transaction(t) => (&t.name, &t.type_params),
                TopLevel::Export(e) => match &*e.inner {
                    TopLevel::Definition(d) => (&d.name, &d.type_params),
                    _ => return None,
                },
                _ => return None,
            };
            if type_params.is_empty() {
                return None;
            }
            Some((name.clone(), type_param_bounds(type_params)))
        })
        .collect();

    // 2026-08-09 (Phase 12, SPEC §18.2): the meld declaration collection is
    // removed — foreign shapes adapt through EXPLICIT protocol cast edges,
    // not an implicit meld admission; `meld_coercible` was removed.

    // 2026-07-27: Pre-collect Parse bindings and type parents from ALL TypeDef items.
    let mut all_parse_bindings: HashMap<String, Vec<OperatorBinding>> = HashMap::new();
    let mut all_type_parents: HashMap<String, String> = HashMap::new();
    for item in items.iter() {
        if let TopLevel::TypeDef(td) = item {
            if !td.body.op_bindings.is_empty() {
                all_parse_bindings.insert(td.name.clone(), td.body.op_bindings.clone());
            }
            if let Some(parent) = &td.parent {
                if let Expr::Identifier(pname) = parent.as_ref() {
                    all_type_parents.insert(td.name.clone(), pname.clone());
                }
            }
        }
    }

    // 2026-07-31: Pre-collect regular operator declarations (cross-type /
    // cross-protocol overloads) from TypeDef bodies: ProtocolDef-style
    // `operators` and type-body `op_bindings`.
    let mut all_regular_ops: HashMap<String, Vec<crate::ast::top::OperatorDef>> = HashMap::new();
    let mut all_regular_bindings: HashMap<String, Vec<crate::ast::top::OperatorBinding>> =
        HashMap::new();
    // 2026-07-31: Pre-collect struct/obj field slots and obj member
    // declarations for Expr::Field / Expr::MethodCall resolution.
    let mut all_type_slots: HashMap<String, Vec<crate::ast::top::TypeDefSlot>> = HashMap::new();
    // 2026-09-11 (Part C): first-class component pins by type name.
    let mut all_type_pins: HashMap<String, Vec<crate::ast::top::PinDecl>> = HashMap::new();
    // 2026-10-05 (surface-capability gate): COMPONENT (TypeDef) pins —
    // split from the cell-pin table; see the context field.
    let mut all_component_pins: HashMap<String, Vec<crate::ast::top::PinDecl>> = HashMap::new();
    // 2026-12-09 (W1, plan 2026-12-09-hardware-closure-and-allocation.md):
    // Device register files — `device name @ 0xADDR { field: Type rw/ro/wo; … };`
    let mut all_devices: HashMap<String, crate::ast::top::DeviceDecl> = HashMap::new();
    for item in items.iter() {
        if let TopLevel::Device(dev) = item {
            all_devices.insert(dev.name.clone(), dev.clone());
        }
    }
    // 2026-08-22 (Phase 5): explicit trait assertions per concrete type
    // (`type Meter: Int, Comparable<Meter>, Printable { … }` → traits list).
    let mut all_trait_assertions: HashMap<String, Vec<String>> = HashMap::new();
    let mut all_trait_defs: HashMap<String, crate::ast::top::TraitDef> = HashMap::new();
    // 2026-08-22 (Phase 7a): cells register their PORT surface only — the
    // slots stay unregistered so internal fields cannot resolve externally.
    let mut all_cell_ports: HashMap<String, Vec<(String, crate::ast::Type)>> = HashMap::new();
    // 2026-08-27 (Slice B): @-addressed triggers become read-only MMIO pins.
    let trigger_pins: std::collections::HashSet<String> = items
        .iter()
        .filter_map(|i| match i {
            TopLevel::Trigger(t) => Some(t.name.clone()),
            _ => None,
        })
        .collect();

    // 2026-08-23 (enum construction): variants from enum TypeDefs.
    // 2026-08-26 (qualified enum paths): BOTH bare ("Ok") and qualified
    // ("Res::Ok") keys register; a bare name shared by two enums becomes
    // AMBIGUOUS — unqualified use errors naming the qualification fix.
    let mut all_variant_defs: HashMap<String, String> = HashMap::new();
    let mut ambiguous_bare_variants: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    for item in items.iter() {
        if let TopLevel::Cell(c) = item {
            all_cell_ports.insert(c.name.clone(), c.ports_out.clone());
            // 2026-09-11 (fundamentals doctrine, B3): cell pins resolve as
            // fields on instances (`mc.uart.tx.voltage`) — same rule as
            // type/obj pins. Registered into the same type_pins table.
            if !c.pins.is_empty() {
                all_type_pins.insert(c.name.clone(), c.pins.clone());
            }
        }
        if let TopLevel::TypeDef(td) = item {
            for slot in &td.body.slots {
                if let Some(vname) = slot.name.strip_prefix("__variant_") {
                    match all_variant_defs.get(vname) {
                        Some(prev) if prev != &td.name => {
                            ambiguous_bare_variants.insert(vname.to_string());
                        }
                        _ => {
                            all_variant_defs.insert(vname.to_string(), td.name.clone());
                        }
                    }
                    all_variant_defs.insert(format!("{}::{}", td.name, vname), td.name.clone());
                }
            }
        }
    }
    for item in items.iter() {
        if let TopLevel::Trait(t) = item {
            all_trait_defs.insert(t.name.clone(), t.clone());
        }
    }
    let mut all_type_members: HashMap<String, Vec<TopLevel>> = HashMap::new();
    // 2026-10-14 (tier2 phase 1; closes the PR-15 known limitation):
    // impl-block members participate in STRUCTURAL CONFORMANCE —
    // `impl Dog { defn greet(...) }` is how a type-decl proves its trait,
    // and `type_conforms_to_trait` (bounded generics, dyn push) reads
    // type_members only. Collect the impl functions per target here and
    // merge them into the type's members below. To undo: delete this map +
    // the merge at the TypeDef insertion.
    let mut impl_fn_members: HashMap<String, Vec<TopLevel>> = HashMap::new();
    for item in items.iter() {
        if let TopLevel::Impl(i) = item {
            let entry = impl_fn_members.entry(i.target.clone()).or_default();
            for f in &i.functions {
                entry.push(TopLevel::Definition(f.clone()));
            }
        }
    }
    let mut all_type_params: HashMap<String, Vec<String>> = HashMap::new();
    // 2026-08-15 (coll plan): `coll obj`/`coll struct` type names — they
    // accept empty list literals and have a compiler-scaffolded op surface.
    let mut all_coll_types: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut all_type_protocols: HashMap<String, String> = HashMap::new();
    // 2026-09-02 (plan fundamental-parent-membership): `spec Bits`/`MaxBits`
    // width metadata for typedefs absent from the fresh universe — the
    // float-literal width-admission reads it (the parser normalizes the
    // spec keys to lowercase; see parser/definitions.rs spec_key).
    let mut all_type_max_bits: HashMap<String, u64> = HashMap::new();
    // 2026-08-03 (P1.4): cross-variant op overrides from proto declarations —
    // variant name → op name → binding fn (e.g. C_String → Concat →
    // cstring_concat). An op on a sub-protocol value prefers its own variant's
    // op (zero cast), falling back to the base binding via a delta cast.
    let mut all_cross_ops: HashMap<String, HashMap<String, String>> = HashMap::new();
    for item in items.iter() {
        if let TopLevel::ProtocolDef(pd) = item {
            for op in &pd.cross_ops {
                let Some(fn_name) = cross_op_fn_name(&op.impl_args) else {
                    continue;
                };
                all_cross_ops
                    .entry(pd.name.clone())
                    .or_default()
                    .insert(op.op.clone(), fn_name);
            }
        }
        if let TopLevel::TypeDef(td) = item {
            if td.coll {
                all_coll_types.insert(td.name.clone());
            }
            if !td.body.operators.is_empty() {
                all_regular_ops.insert(td.name.clone(), td.body.operators.clone());
            }
            if !td.body.op_bindings.is_empty() {
                all_regular_bindings.insert(td.name.clone(), td.body.op_bindings.clone());
            }
            // 2026-08-26 (async Phase B): a ports-only obj (empty slot list)
            // must still register — its OUT ports ARE its instance surface.
            if !td.body.slots.is_empty() || !td.ports_out.is_empty() {
                // 2026-08-15 (coll plan §3.3): a `coll obj` appends two hidden
                // trailing slots (`cap`, `len`) — the typechecker must see them
                // so member bodies and field access referencing them typecheck.
                let mut slots = td.body.slots.clone();
                if td.coll {
                    slots.push(crate::ast::top::TypeDefSlot {
                        name: "cap".to_string(),
                        ty: crate::ast::Type::int(),
                        bit_range: None,
                    });
                    slots.push(crate::ast::top::TypeDefSlot {
                        name: "len".to_string(),
                        ty: crate::ast::Type::int(),
                        bit_range: None,
                    });
                }
                // 2026-08-26 (async Phase B): obj OUT ports resolve as fields
                // of the instance (`bus.evt` yields the shared EventQ handle)
                // — same rule cells got at Phase 7a. Inputs do NOT: they are
                // supplied at construction (SPEC §9.5 sealing). The
                // interpreter's Instance-field arm already served handles for
                // every declared port; this closes the typechecker gap.
                for (oname, oty) in &td.ports_out {
                    slots.push(crate::ast::top::TypeDefSlot {
                        name: oname.clone(),
                        ty: oty.clone(),
                        bit_range: None,
                    });
                }
                all_type_slots.insert(td.name.clone(), slots);
            }
            // 2026-09-11 (Part C): register component pins — field
            // resolution only (`r1.a` → Pin); never literal construction.
            // UNCONDITIONAL (2026-09-23): a component type declares pins
            // and NO slots/ports — nesting this under the slots condition
            // left every pins-only type (Ldo, Mcu, Connector, …) without a
            // pin registration, so `inst.pin` field access failed in bodies.
            // 2026-10-05 (surface-capability gate): COMPONENT pins register
            // into their own table — cell pins stay in `all_type_pins`
            // (cells are core and materialize everywhere); component pins
            // resolve only on the electronics surface (see the
            // `surface_electronics` field).
            if !td.body.pins.is_empty() {
                all_component_pins.insert(td.name.clone(), td.body.pins.clone());
            }
            // Trait assertions are type-level too — same unconditional rule.
            if !td.traits.is_empty() {
                all_trait_assertions.insert(td.name.clone(), td.traits.clone());
            }
            if td.coll {
                // 2026-08-15 (coll plan §3.4): the typechecker must see the
                // scaffolded op surface too (push_element_type, foreach, and
                // the op-members all consult type_members). Synthesize the
                // same members the backend scaffolds, so the two never
                // disagree about which ops exist.
                let slot_map: std::collections::HashMap<String, Vec<(String, crate::ast::Type)>> =
                    all_type_slots
                        .iter()
                        .map(|(k, v)| {
                            (
                                k.clone(),
                                v.iter().map(|s| (s.name.clone(), s.ty.clone())).collect(),
                            )
                        })
                        .collect();
                let synth = crate::backend::llvm::coll_scaffold::synthesize_members_for_check(
                    td, &slot_map,
                );
                let mut merged = td.body.members.clone();
                for m in synth {
                    let m_name = crate::ast_helpers::member_briev_name(&m);
                    let dup = merged
                        .iter()
                        .any(|ex| crate::ast_helpers::member_briev_name(ex) == m_name);
                    if !dup {
                        merged.push(m);
                    }
                }
                all_type_members.insert(td.name.clone(), merged);
            } else {
                let mut merged = td.body.members.clone();
                if let Some(imembers) = impl_fn_members.get(&td.name) {
                    for m in imembers {
                        let m_name = crate::ast_helpers::member_briev_name(m);
                        let dup = merged
                            .iter()
                            .any(|ex| crate::ast_helpers::member_briev_name(ex) == m_name);
                        if !dup {
                            merged.push(m.clone());
                        }
                    }
                }
                // A fields-only type-decl (`type Dog: Greeter { base: Int; }`)
                // has NO body members — its trait proof lives entirely in the
                // impl block. Insert whenever ANYTHING merged.
                if !merged.is_empty() {
                    all_type_members.insert(td.name.clone(), merged);
                }
            }
            if !td.type_params.is_empty() {
                all_type_params.insert(
                    td.name.clone(),
                    td.type_params.iter().map(|p| p.name.clone()).collect(),
                );
            }
            if let Some(proto) = &td.protocol {
                all_type_protocols.insert(td.name.clone(), proto.clone());
            }
            // 2026-09-02: record width metadata (`spec Bits` exact, else
            // `spec MaxBits` ceiling) so float-literal admission can enforce
            // the precision contract without a universe entry.
            let iv = |key: &str| -> Option<u64> {
                td.body.metadata.get(key).and_then(|pv| {
                    if let crate::ast::PropertyValue::Int(n) = pv {
                        Some(*n as u64)
                    } else {
                        None
                    }
                })
            };
            if let Some(bits) = iv("bits").or_else(|| iv("maxbits")) {
                all_type_max_bits.insert(td.name.clone(), bits);
            }
        }
        // 2026-08-26 (Phase B2, plan 2026-08-26-async-phase-b2): cell
        // members join the method-dispatch registry — `instance.txn()`
        // resolves exactly like an obj member (`{Cell}::{name}`).
        if let TopLevel::Cell(c) = item {
            let members: Vec<TopLevel> = c
                .transactions
                .iter()
                .map(|t| TopLevel::Transaction(t.clone()))
                .chain(
                    c.definitions
                        .iter()
                        .map(|d| TopLevel::Definition(d.clone())),
                )
                .collect();
            if !members.is_empty() {
                all_type_members.insert(c.name.clone(), members);
            }
        }
        // 2026-08-01 (D3): a generic `struct ListBuffer<T>` (StaticStruct) has
        // slots too — `inner.data` on a ListBuffer<T> field must resolve. Its
        // fields become TypeDefSlots so field access + monomorphization work.
        if let TopLevel::StaticStruct(sd) = item {
            if sd.coll {
                all_coll_types.insert(sd.name.clone());
            }
            let slots: Vec<crate::ast::top::TypeDefSlot> = sd
                .fields
                .iter()
                .map(|(n, ty)| crate::ast::top::TypeDefSlot {
                    name: n.clone(),
                    ty: ty.clone(),
                    bit_range: None,
                })
                .collect();
            if !slots.is_empty() {
                all_type_slots.insert(sd.name.clone(), slots);
            }
            if !sd.type_params.is_empty() {
                all_type_params.insert(
                    sd.name.clone(),
                    sd.type_params.iter().map(|p| p.name.clone()).collect(),
                );
            }
            // 2026-08-16 (Phase 3a): a `coll struct` gets the SAME scaffolded
            // op surface in the typechecker as a `coll obj` — `op Count`/`op At`
            // (iteration), `op InsertAt` (foreach element type). The LITERAL
            // `let f: Fixed = [1,2,3,4]` is accepted (coll_types gate) and the
            // op members make `Count#`/`Capacity#`/foreach type-check. was
            // missing and `Count#` rejected a valid fixed coll.
            if sd.coll {
                let fake_slots: Vec<crate::ast::top::TypeDefSlot> = sd
                    .fields
                    .iter()
                    .map(|(n, ty)| crate::ast::top::TypeDefSlot {
                        name: n.clone(),
                        ty: ty.clone(),
                        bit_range: None,
                    })
                    .collect();
                let ftd = crate::ast::top::TypeDef {
                    name: sd.name.clone(),
                    type_params: sd.type_params.clone(),
                    parent: None,
                    protocol: None,
                    traits: vec![],
                    ports_in: vec![],
                    ports_out: vec![],
                    bit_range: None,
                    span: None,
                    coll: true,
                    seq: false,
                    body: crate::ast::top::TypeDefBody {
                        slots: fake_slots,
                        pins: vec![],
                        reference: None,
                        metadata: Default::default(),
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
                };
                let slot_map: std::collections::HashMap<String, Vec<(String, crate::ast::Type)>> =
                    all_type_slots
                        .iter()
                        .map(|(k, v)| {
                            (
                                k.clone(),
                                v.iter().map(|s| (s.name.clone(), s.ty.clone())).collect(),
                            )
                        })
                        .collect();
                let synth = crate::backend::llvm::coll_scaffold::synthesize_members_for_check(
                    &ftd, &slot_map,
                );
                let mut merged = Vec::new();
                for m in synth {
                    let m_name = crate::ast_helpers::member_briev_name(&m);
                    let dup = merged
                        .iter()
                        .any(|ex| crate::ast_helpers::member_briev_name(ex) == m_name);
                    if !dup {
                        merged.push(m);
                    }
                }
                all_type_members.insert(sd.name.clone(), merged);
            }
        }
    }

    let defined_fns: std::collections::HashSet<String> = items
        .iter()
        .filter_map(|item| match item {
            TopLevel::Definition(d) => Some(d.name.clone()),
            TopLevel::Transaction(t) => Some(t.name.clone()),
            // 2026-11-16 (undefined-name typecheck gap): frgn externs are
            // callable names the typechecker must admit at the `Int`
            // fallback — without them the new unknown-call error would
            // reject every frgn call.
            TopLevel::ForeignBinding(fb) => Some(
                fb.briev_name
                    .clone()
                    .unwrap_or_else(|| fb.foreign_name.clone()),
            ),
            _ => None,
        })
        .collect();

    fn collect_constants(items: &[TopLevel], out: &mut HashMap<String, crate::ast::Expr>) {
        for item in items {
            match item {
                TopLevel::Constant(c) => {
                    out.insert(c.name.clone(), c.expr.clone());
                }
                TopLevel::Export(e) => {
                    collect_constants(std::slice::from_ref(e.inner.as_ref()), out)
                }
                TopLevel::TypeDef(t) => collect_constants(&t.body.members, out),
                _ => {}
            }
        }
    }
    let mut constant_defs: HashMap<String, crate::ast::Expr> = HashMap::new();
    collect_constants(items, &mut constant_defs);

    let parse_ops = all_parse_bindings
        .iter()
        .filter_map(|(name, bindings)| {
            let ops = TypecheckContext::parse_definitions(bindings);
            (!ops.is_empty()).then(|| (name.clone(), ops))
        })
        .collect();
    // Public cell outputs are fields for outside callers. A member context
    // sees its original slots and binds port names separately.
    let mut visible_slots = Cow::Borrowed(&all_type_slots);
    for (name, ports) in &all_cell_ports {
        for (port, ty) in ports {
            visible_slots
                .to_mut()
                .entry(name.clone())
                .or_default()
                .push(crate::ast::top::TypeDefSlot {
                    name: port.clone(),
                    ty: ty.clone(),
                    bit_range: None,
                });
        }
    }

    let checked_calls = std::cell::RefCell::default();
    let globals = GlobalBindings::new(state_bindings, init_bindings, &trigger_pins);
    let env = CheckEnv {
        checked_calls: &checked_calls,
        globals: &globals,
        fn_return_types: &fn_return_types,
        optional_frgns: &optional_frgns,
        fn_param_types: &fn_param_types,
        fn_contracts: &fn_contracts,
        constant_defs: &constant_defs,
        fn_type_params: &fn_type_params,
        fn_type_param_bounds: &fn_type_param_bounds,
        parse_ops: &parse_ops,
        all_type_parents: &all_type_parents,
        all_regular_ops: &all_regular_ops,
        all_regular_bindings: &all_regular_bindings,
        all_type_slots: &visible_slots,
        all_type_pins: &all_type_pins,
        all_component_pins: &all_component_pins,
        all_devices: &all_devices,
        surface_electronics,
        all_type_members: &all_type_members,
        all_type_params: &all_type_params,
        all_type_protocols: &all_type_protocols,
        all_type_max_bits: &all_type_max_bits,
        all_cross_ops: &all_cross_ops,
        all_coll_types: &all_coll_types,
        defined_fns: &defined_fns,
        all_trait_assertions: &all_trait_assertions,
        all_trait_defs: &all_trait_defs,
        all_cell_ports: &all_cell_ports,
        all_variant_defs: &all_variant_defs,
        ambiguous_bare_variants: &ambiguous_bare_variants,
        trigger_pins: &trigger_pins,
        isr_mechanism,
    };

    // 2026-07-31 (A2): Typecheck obj member bodies with `self` + slot names
    // bound. Without this, `len = "hello"` inside a member passes silently.
    // 2026-08-26 (Phase B2): the context builder is SHARED by objs and cells
    // — one construction path, two callers (DRY; cells are objs plus sealing).
    let build_member_ctx = |type_name: &str,
                            self_ty: &Type,
                            ports_in: &[(String, crate::ast::Type)],
                            ports_out: &[(String, crate::ast::Type)],
                            slots: &[crate::ast::top::TypeDefSlot],
                            member_name: &str,
                            errors: &mut Vec<TypeError>|
     -> TypecheckContext<'_> {
        let mut mctx = TypecheckContext::new(universe);
        mctx.checked_calls = Some(&checked_calls);
        mctx.type_parents = Cow::Borrowed(&all_type_parents);
        mctx.regular_ops = Cow::Borrowed(&all_regular_ops);
        mctx.regular_bindings = Cow::Borrowed(&all_regular_bindings);
        mctx.type_slots = Cow::Borrowed(&all_type_slots);
        mctx.type_pins = Cow::Borrowed(&all_type_pins);
        mctx.component_pins = Cow::Borrowed(&all_component_pins);
        mctx.surface_electronics = surface_electronics;
        mctx.type_members = Cow::Borrowed(&all_type_members);
        mctx.type_params = Cow::Borrowed(&all_type_params);
        mctx.fn_param_types = Cow::Borrowed(&fn_param_types);
        mctx.fn_contracts = std::borrow::Cow::Borrowed(&fn_contracts);
        // 2026-11-17: a member body must see the same callable-name set as a
        // top-level body. Without this, `defined_fns` was empty in a member
        // context, so any call that is not resolved through a return type —
        // notably a **void** imported `frgn` such as `navigate(url)` — failed
        // the unknown-name gate with "is not defined in this program", which
        // was simply false: the name is defined by an import.
        mctx.program_fns = Some(&defined_fns);
        mctx.type_protocols = Cow::Borrowed(&all_type_protocols);
        mctx.type_max_bits = Cow::Borrowed(&all_type_max_bits);
        mctx.fn_return_types = Cow::Borrowed(&fn_return_types);
        mctx.optional_frgns = Cow::Borrowed(&optional_frgns);
        globals.install(&mut mctx);
        mctx.trigger_pins = Cow::Borrowed(&trigger_pins);
        mctx.bindings.insert("self".into(), self_ty.clone());
        // 2026-08-22 (Phase 7a, SPEC §9.5): PORTS bind as members'
        // own names — `damage.Ready` / `died <- v` resolve through
        // the ordinary binding paths. Duplicate names vs slots are
        // a declaration error.
        for (pname, pty) in ports_in.iter().chain(ports_out.iter()) {
            if mctx.bindings.contains_key(pname) {
                errors.push(TypeError::InvalidOperation {
                    operation: format!("port '{}' duplicates a slot name", pname),
                    type_name: type_name.to_string(),
                });
            }
            mctx.bindings.insert(pname.clone(), pty.clone());
        }
        for slot in slots {
            mctx.bindings.insert(slot.name.clone(), slot.ty.clone());
            mctx.state_keys.insert(slot.name.clone());
        }
        // 2026-08-17 (Error# usage-gate): while a member body is
        // checked, record its name so an `Error#` inside is deferred to
        // call-site promotion instead of failing the whole type.
        // 2026-08-18 (Phase D, PiggyBank): key by `{type}.{member}` —
        // the bare member name COLLIDES across types (List.Count vs
        // PiggyBank.Count), so resolving List.Count promoted the jar's
        // sealed-Count error.
        mctx.current_owner = Some(format!("{type_name}.{member_name}"));
        mctx
    };
    for item in items.iter() {
        if let TopLevel::TypeDef(td) = item {
            if td.body.members.is_empty() {
                continue;
            }
            let self_ty = if td.type_params.is_empty() {
                Type::Custom(td.name.clone())
            } else {
                Type::Applied(
                    td.name.clone(),
                    td.type_params
                        .iter()
                        .map(|p| Type::Custom(p.name.clone()))
                        .collect(),
                )
            };
            for member in &td.body.members {
                // 2026-08-15 (coll plan §3.3): a `coll obj`'s hidden `cap`/
                // `len` slots are bound too — the synthesized member bodies
                // (`init_empty`/`init`/`push`) reference them as bare names.
                let mut member_slots = td.body.slots.clone();
                if td.coll {
                    member_slots.push(crate::ast::top::TypeDefSlot {
                        name: "cap".to_string(),
                        ty: crate::ast::Type::int(),
                        bit_range: None,
                    });
                    member_slots.push(crate::ast::top::TypeDefSlot {
                        name: "len".to_string(),
                        ty: crate::ast::Type::int(),
                        bit_range: None,
                    });
                }
                let mctx = build_member_ctx(
                    &td.name,
                    &self_ty,
                    &td.ports_in,
                    &td.ports_out,
                    &member_slots,
                    crate::ast_helpers::member_briev_name(member),
                    &mut errors,
                );
                match member {
                    TopLevel::Transaction(t) => {
                        check_member_body(mctx, MemberBody::Transaction(t), &mut errors)
                    }
                    // 2026-08-12 (Iterable protocol, op-as-member): an operator
                    // member typechecks exactly like a defn member — self +
                    // slots bound, params + output in scope.
                    TopLevel::Definition(d) | TopLevel::TypeDefOperator(d) => {
                        check_member_body(mctx, MemberBody::Definition(d), &mut errors)
                    }
                    _ => {}
                }
            }
        }
    }

    // 2026-08-26 (Phase B2, plan 2026-08-26-async-phase-b2): CELL member
    // bodies typecheck through the SAME shared context builder — before
    // this, a type error inside a `cell` txn/defn passed silently. Cells
    // bind their field slots and both port directions exactly like objs;
    // sealing is enforced at USE sites (cell_ports), not by hiding ports
    // from the cell's own members.
    for item in items.iter() {
        if let TopLevel::Cell(c) = item {
            let self_ty = if c.type_params.is_empty() {
                Type::Custom(c.name.clone())
            } else {
                Type::Applied(
                    c.name.clone(),
                    c.type_params
                        .iter()
                        .map(|p| Type::Custom(p.name.clone()))
                        .collect(),
                )
            };
            let cell_slots: Vec<crate::ast::top::TypeDefSlot> = c
                .fields
                .iter()
                .map(|(n, ty)| crate::ast::top::TypeDefSlot {
                    name: n.clone(),
                    ty: ty.clone(),
                    bit_range: None,
                })
                .collect();
            let cell_context = |name: &str, errors: &mut Vec<TypeError>| {
                build_member_ctx(
                    &c.name,
                    &self_ty,
                    &c.ports_in,
                    &c.ports_out,
                    &cell_slots,
                    name,
                    errors,
                )
            };
            for t in &c.transactions {
                check_member_body(
                    cell_context(&t.name, &mut errors),
                    MemberBody::Transaction(t),
                    &mut errors,
                );
            }
            for d in &c.definitions {
                check_member_body(
                    cell_context(&d.name, &mut errors),
                    MemberBody::Definition(d),
                    &mut errors,
                );
            }
        }
    }

    // 2026-10-13 (static trait-constrained generics, SPEC §8.6): type-check
    // trait DEFAULT bodies. A default (`defn bump_twice(this: Self, …) { … }`
    // with a body) must itself type-check once, generically over `Self`. Before
    // this, trait function bodies were never visited at all — a default calling
    // a required method would never be checked. We check it with `self`/`Self`
    // in scope and `active_type_param_bounds = {"Self": trait}`, so a call to a
    // sibling requirement inside the body (`bump(this, amount)`, `this: Self`)
    // resolves through the SAME bound-param path S2 built — `Self` is just the
    // bound param here, bound to its own trait. Required functions (empty body)
    // have nothing to check and are skipped.
    for item in items.iter() {
        let TopLevel::Trait(trait_def) = item else {
            continue;
        };
        let self_ty = Type::Custom("Self".to_string());
        for requirement in &trait_def.functions {
            if requirement.body.is_empty() {
                continue;
            }
            let mut mctx = build_member_ctx(
                &trait_def.name,
                &self_ty,
                &[],
                &[],
                &[],
                &requirement.name,
                &mut errors,
            );
            // `Self` is a bound type param of this trait while the default is
            // checked — this is what lets `bump(this, amount)` resolve. The
            // trait registry must be present too: `build_member_ctx` builds a
            // bare context without it, so a trait-method call in the body would
            // otherwise find no trait and fall through to the Int fallback.
            mctx.trait_defs = Cow::Borrowed(&all_trait_defs);
            mctx.active_type_param_bounds =
                std::collections::HashMap::from([("Self".to_string(), trait_def.name.clone())]);
            check_member_body(mctx, MemberBody::TraitDefault(requirement), &mut errors);
        }
    }

    for item in items.iter() {
        if let Err(e) = check_scoped_top_level(item, universe, &env) {
            errors.push(e);
        }
    }

    // 2026-12-29: consume call-only aliases only after their original
    // signatures check. Rebuild evidence before using the rewritten body.
    // 2026-12-18 (#274): pointer/slice lifetime and alias-exclusivity
    // obligations. Kept as a focused post-body pass so every callable's local
    // set and the interprocedural written-parameter summaries are available.
    let Some(pointer_errors) = crate::analysis::pointer_safety::check_selected(
        items,
        checked_calls.take(),
        errors.is_empty(),
    ) else {
        return Ok(None);
    };
    errors.extend(pointer_errors);

    // 2026-09-06 (Phase 8, plan 2026-09-06-cpp-expressiveness.md): the
    // section(".name") placement proofs. A sectioned defn runs where the
    // default heap may not exist yet (boot code in .init, RAM-copied
    // .ramfunc before relocation) — it and everything it reaches must not
    // allocate. The proof is transitive over the program's call graph.
    check_section_proofs(items, &mut errors);

    // 2026-08-06 (beginprogram plan): entry-loop validation — termination
    // (the goal must be provably reachable) and entry conflict (at most one
    // beginprogram node can be eligible at program start).
    // 2026-09-14 (machine-entry plan): declared initial values — the
    // initializer's literals are the pre-bootstrap state a handoff contract
    // may rely on for fields the body never touches.
    let mut values: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    for item in items.iter() {
        match item {
            TopLevel::Statement(stmt) => {
                if let Statement::Let {
                    name,
                    names,
                    expr: Some(e),
                    ..
                } = stmt.as_ref()
                {
                    let val = match e {
                        Expr::Decimal(n) => Some(*n),
                        Expr::Bool(true) => Some(1),
                        Expr::Bool(false) => Some(0),
                        _ => None,
                    };
                    if let Some(v) = val {
                        values.insert(name.clone(), v);
                        for n in names {
                            values.insert(n.clone(), v);
                        }
                    }
                }
            }
            // 2026-10-18 (fixture campaign): literal-valued constants join
            // the value table so a goal store `phase = PH_BUILD;` proves
            // `[phase == 1]` (body_stores_goal_value resolves the const).
            TopLevel::Constant(c) => {
                if let Expr::Decimal(n) = c.expr {
                    values.insert(c.name.clone(), n);
                }
            }
            TopLevel::Export(e) => {
                if let TopLevel::Constant(c) = e.inner.as_ref() {
                    if let Expr::Decimal(n) = c.expr {
                        values.insert(c.name.clone(), n);
                    }
                }
            }
            _ => {}
        }
    }

    let beginprogram_nodes: Vec<(&Transaction, Expr)> = items
        .iter()
        .filter_map(|item| match item {
            TopLevel::Transaction(t) => {
                beginprogram_entry(&t.contract.pre_condition).map(|entry| (t, entry))
            }
            _ => None,
        })
        .collect();
    check_beginprogram_program(&beginprogram_nodes, &values, &mut errors);

    // 2026-09-14 (machine-entry plan): a bootstrap node's handoff
    // postcondition is the state AFTER its body at reactor handoff — the
    // same provably-reachable proof entry loops use. (Handoff semantics
    // corrected in Addendum A: the base plan's [armed == false] sketch
    // described the pre-body state; the contract speaks of the post-body
    // state, so `[armed == true]` with a body that stores it is the proof.)
    // Shares the literal-value table built above (initializers + consts).
    for item in items.iter() {
        if let TopLevel::Transaction(t) = item {
            if t.modifiers.iter().any(|m| m.name == "bootstrap") {
                if let Err(msg) = check_goal_reachable(&t.body, &t.contract.post_condition, &values)
                {
                    errors.push(TypeError::InvalidOperation {
                        operation: format!("bootstrap node '{}': {}", t.name, msg),
                        type_name: "bootstrap".into(),
                    });
                }
            }
        }
    }

    // 2026-09-06 (ISR plan): resolve every ISR's vector binding and reject
    // duplicates. Named vectors resolve through the ACTIVE BOARD's
    // interrupts.dbvl (loaded by `import "target"` — the addresses.dbvl
    // pattern); a missing row is an error naming the board file and the fix.
    {
        let mut by_slot: Vec<(u64, &str)> = Vec::new();
        for item in items.iter() {
            let TopLevel::IsrHandler(isr) = item else {
                continue;
            };
            let slot = match &isr.vector {
                Expr::Decimal(n) => *n as u64,
                Expr::Identifier(name) => {
                    #[cfg(target_arch = "wasm32")]
                    {
                        let _ = name;
                        errors.push(TypeError::InvalidOperation {
                            operation: format!("isr declaration '{}'", isr.name),
                            type_name:
                                "named interrupt vectors are unavailable in the playground kernel"
                                    .into(),
                        });
                        continue;
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        let Some(v) = crate::address_resolver::resolve_isr_vector(name) else {
                            errors.push(TypeError::InvalidOperation {
                                operation: format!("isr declaration '{}'", isr.name),
                                type_name: format!(
                                    "vector name '{}' has no row in the active board's \
                                     interrupts.dbvl (lib/boards/<board>/). Add the row \
                                     ('{}: <slot>;') or bind a literal slot index.",
                                    name, name
                                ),
                            });
                            continue;
                        };
                        v
                    }
                }
                _ => continue, // shape already rejected per-item
            };
            if let Some((_, existing)) = by_slot.iter().find(|(s, _)| *s == slot) {
                errors.push(TypeError::InvalidOperation {
                    operation: format!("isr declaration '{}'", isr.name),
                    type_name: format!(
                        "vector slot {} is already bound by '{}' — one vector, \
                         one handler. Bind a different slot, or chain the \
                         handlers yourself.",
                        slot, existing
                    ),
                });
            } else {
                by_slot.push((slot, &isr.name));
            }
        }
    }

    if errors.is_empty() {
        // 2026-08-06 (Phase 5): with types known, elaborate declared ops into
        // calls to their implementations (mutates items in place). Any error
        // (e.g. an op target that is not a defined function) fails the check.
        errors.extend(elaborate_ops(items, universe, &env));
    }
    if errors.is_empty() {
        Ok(Some(CheckedGuards(PROVEN_GUARDS.with(|set| set.take()))))
    } else {
        Err(errors)
    }
}

/// The entry condition of a beginprogram node: the precondition with the
/// `beginprogram` marker removed (the marker takes no conditions; the node's
/// other precondition terms are the state-based entry gate). Returns None for
/// non-beginprogram nodes.
fn beginprogram_entry(pre: &Expr) -> Option<Expr> {
    match pre {
        Expr::BeginProgram => Some(Expr::Bool(true)),
        Expr::BinaryOp(BinaryOpKind::And, a, b) => {
            let a_begin = contains_beginprogram(a);
            let b_begin = contains_beginprogram(b);
            if a_begin || b_begin {
                let a_entry = if a_begin {
                    Expr::Bool(true)
                } else {
                    a.as_ref().clone()
                };
                let b_entry = if b_begin {
                    Expr::Bool(true)
                } else {
                    b.as_ref().clone()
                };
                Some(conjoin(a_entry, b_entry))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn contains_beginprogram(e: &Expr) -> bool {
    match e {
        Expr::BeginProgram => true,
        Expr::BinaryOp(BinaryOpKind::And, a, b) => {
            contains_beginprogram(a) || contains_beginprogram(b)
        }
        _ => false,
    }
}

/// 2026-08-09 (init kind, Phase 2): does a top-level item carry a
/// `beginprogram` entry marker? A transaction whose precondition contains
/// `beginprogram` is the program's entry loop — everything after it in source
/// order seeds too late for an `init`.
fn contains_beginprogram_in_item(item: &TopLevel) -> bool {
    match item {
        TopLevel::Transaction(t) => contains_beginprogram(&t.contract.pre_condition),
        TopLevel::Export(e) => contains_beginprogram_in_item(&e.inner),
        _ => false,
    }
}

fn conjoin(a: Expr, b: Expr) -> Expr {
    match (a, b) {
        (Expr::Bool(true), b) => b,
        (a, Expr::Bool(true)) => a,
        (a, b) => Expr::BinaryOp(BinaryOpKind::And, Box::new(a), Box::new(b)),
    }
}

/// Entry-loop validation: every beginprogram node's goal (postcondition) must
/// be provably reachable, and at most one beginprogram node may be eligible at
/// program start.
fn check_beginprogram_program(
    nodes: &[(&Transaction, Expr)],
    values: &std::collections::HashMap<String, i64>,
    errors: &mut Vec<TypeError>,
) {
    for (txn, _entry) in nodes {
        if let Err(msg) = check_goal_reachable(&txn.body, &txn.contract.post_condition, values) {
            errors.push(TypeError::InvalidOperation {
                operation: format!("beginprogram node '{}': {}", txn.name, msg),
                type_name: "beginprogram".into(),
            });
        }
    }
    for i in 0..nodes.len() {
        for j in (i + 1)..nodes.len() {
            if entries_may_both_hold(&nodes[i].1, &nodes[j].1) {
                errors.push(TypeError::InvalidOperation {
                    operation: format!(
                        "beginprogram nodes '{}' and '{}' have conflicting entry conditions — at most one may fire at program start",
                        nodes[i].0.name, nodes[j].0.name
                    ),
                    type_name: "beginprogram".into(),
                });
            }
        }
    }
}

/// The goal must be provably reachable: `[true]` runs exactly once; a
/// comparison over a counter (`[i == N]`, `[i >= N]`, `[i <= N]`, ...) whose
/// body advances the counter toward the goal terminates; anything else is
/// unprovable ⇒ compile error.
fn check_goal_reachable(
    body: &[Statement],
    goal: &Expr,
    values: &std::collections::HashMap<String, i64>,
) -> Result<(), String> {
    match goal {
        Expr::Bool(true) => Ok(()),
        Expr::Bool(false) => {
            Err("goal '[false]' is never reachable — the entry loop cannot halt".into())
        }
        // 2026-09-14 (machine-entry plan): a conjunction is reachable iff
        // both conjuncts are — the handoff contract of a bootstrap is often
        // `armed == true && ticks == 0` (each conjunct proven on its own).
        Expr::BinaryOp(BinaryOpKind::And, l, r) => {
            check_goal_reachable(body, l, values)?;
            check_goal_reachable(body, r, values)
        }
        // `[v == init]` where the body never touches `v`: the initializer's
        // value holds at handoff (bootstrap handoff — the machine entry runs
        // after the state initializer and does not write every field).
        Expr::BinaryOp(BinaryOpKind::Eq, l, r)
            if matches!(l.as_ref(), Expr::Identifier(_))
                && matches!(r.as_ref(), Expr::Decimal(_)) =>
        {
            if let (Expr::Identifier(v), Expr::Decimal(n)) = (l.as_ref(), r.as_ref()) {
                let untouched = !body_stores_flag(body, v, true)
                    && !body_stores_flag(body, v, false)
                    && !body_advances_counter(body, v, true)
                    && !body_advances_counter(body, v, false)
                    && !body_assigns_var(body, v);
                if untouched && values.get(v) == Some(n) {
                    return Ok(());
                }
                // 2026-10-18 (fixture campaign): a direct store of the goal's
                // value — `phase = PH_BUILD;` — proves `[phase == 1]`.
                if body_stores_goal_value(body, v, *n, values) {
                    return Ok(());
                }
            }
            counter_goal_reachable(body, &BinaryOpKind::Eq, l, r)
        }
        // `[flag == true]` / `[flag == false]` — a Bool flag the body stores.
        Expr::BinaryOp(BinaryOpKind::Eq, l, r)
            if matches!(l.as_ref(), Expr::Identifier(_)) && matches!(r.as_ref(), Expr::Bool(_)) =>
        {
            let want = matches!(r.as_ref(), Expr::Bool(true));
            if let Expr::Identifier(v) = l.as_ref() {
                if body_stores_flag(body, v, want) {
                    return Ok(());
                }
            }
            Err(unreachable_goal(goal))
        }
        Expr::BinaryOp(op, left, right) => counter_goal_reachable(body, op, left, right),
        _ => Err(unreachable_goal(goal)),
    }
}

/// Whether the body assigns the named variable at all (any right side) —
/// the initializer's value only holds for untouched variables. 2026-10-18:
/// nested stores count (same visitor as the causality harvester).
fn body_assigns_var(body: &[Statement], var: &str) -> bool {
    let mut found = false;
    crate::ast::visit::walk_assign_pairs(body, &mut |lhs, _| {
        if let Expr::Identifier(n) = lhs {
            if n == var {
                found = true;
            }
        }
    });
    found
}

/// 2026-09-23 (E14b slice 1): a declarative physics obligation — a
/// comparison `inst.pin.voltage OP <literal>` (any comparison op) in a
/// node body. One side is a `.voltage` access resolving through the pin
/// marker; the other is a voltage literal. The pull-up forcing pass
/// consumes it; it is never executed.
fn is_voltage_obligation(expr: &Expr, ctx: &mut TypecheckContext) -> bool {
    let Expr::BinaryOp(kind, l, r) = expr else {
        return false;
    };
    if !kind.is_comparison() {
        return false;
    }
    let literal = |e: &Expr| {
        matches!(
            e,
            Expr::UnitLiteral { .. } | Expr::Decimal(_) | Expr::Float(_)
        )
    };
    let mut voltage_access = |e: &Expr| -> bool {
        let Expr::Field(base, field) = e else {
            return false;
        };
        field == "voltage"
            && matches!(
                infer_type_only(base, ctx),
                Ok(Type::Custom(n)) if n == "Pin"
            )
    };
    (voltage_access(l) && literal(r)) || (voltage_access(r) && literal(l))
}

/// Whether the body stores a truthy literal into the named flag:
/// `armed = true` proves `[armed == true]`; `armed = 1` proves it too
/// (nonzero Ints are truthy) — one-shot entry bodies. 2026-10-18: rebuilt on
/// the exhaustive assign-pair visitor — a completion store inside a `when`
/// block counts (the causality harvester sees it; this gate must too).
fn body_stores_flag(body: &[Statement], var: &str, want: bool) -> bool {
    let mut found = false;
    crate::ast::visit::walk_assign_pairs(body, &mut |lhs, rhs| {
        if found {
            return;
        }
        if let Expr::Identifier(n) = lhs {
            let hit = match rhs {
                Expr::Bool(b) => n == var && *b == want,
                Expr::Decimal(d) => n == var && (*d != 0) == want,
                _ => false,
            };
            found = hit;
        }
    });
    found
}

/// 2026-10-18 (fixture campaign): a direct store of the goal's value proves
/// the goal — `phase = PH_BUILD;` proves `[phase == 1]` when PH_BUILD's
/// literal value is 1. The predecessor only accepted counter INCREMENTS
/// toward the goal, so a phase machine's completion write (the exact shape
/// the causality gate REQUIRES) was "not provably reachable" to this gate —
/// the two gates jointly refused compilable programs. Nested stores count
/// (same visitor as the causality harvester).
fn body_stores_goal_value(
    body: &[Statement],
    var: &str,
    n: i64,
    values: &std::collections::HashMap<String, i64>,
) -> bool {
    let mut found = false;
    crate::ast::visit::walk_assign_pairs(body, &mut |lhs, rhs| {
        if found {
            return;
        }
        if let Expr::Identifier(name) = lhs {
            if name != var {
                return;
            }
            let hit = match rhs {
                Expr::Decimal(d) => *d == n,
                // A constant identifier whose literal value is the goal.
                Expr::Identifier(c) => values.get(c) == Some(&n),
                _ => false,
            };
            found = hit;
        }
    });
    found
}

/// A comparison goal over a counter is reachable when the body advances the
/// counter toward the bound (increment for an increasing goal, decrement for
/// a decreasing one).
fn counter_goal_reachable(
    body: &[Statement],
    op: &BinaryOpKind,
    left: &Expr,
    right: &Expr,
) -> Result<(), String> {
    let goal = Expr::BinaryOp(*op, Box::new(left.clone()), Box::new(right.clone()));
    let var = match left {
        Expr::Identifier(v) => v,
        _ => return Err(unreachable_goal(&goal)),
    };
    if !right_side_terminal(right) {
        return Err(unreachable_goal(&goal));
    }
    let increasing = matches!(op, BinaryOpKind::Eq | BinaryOpKind::Ge | BinaryOpKind::Gt);
    let decreasing = matches!(op, BinaryOpKind::Eq | BinaryOpKind::Le | BinaryOpKind::Lt);
    if increasing && body_advances_counter(body, var, true) {
        return Ok(());
    }
    if decreasing && body_advances_counter(body, var, false) {
        return Ok(());
    }
    Err(unreachable_goal(&goal))
}

fn unreachable_goal(goal: &Expr) -> String {
    format!(
        "goal '{}' is not provably reachable — the body must advance a counter toward it (or use '[true]' for a single pass)",
        goal
    )
}

/// Whether the right side of a goal comparison is a literal/state reference
/// (a bound the counter advances toward).
fn right_side_terminal(e: &Expr) -> bool {
    matches!(e, Expr::Decimal(_) | Expr::Identifier(_) | Expr::Char(_))
}

/// Whether the body advances `var` toward a bound: `var = var + d` for an
/// increasing goal, `var = var - d` for a decreasing one.
fn body_advances_counter(body: &[Statement], var: &str, increasing: bool) -> bool {
    // 2026-10-18 (fixture campaign): nested stores count (assign-pair
    // visitor) — `total = total + w` inside a `foreach` builder loop is a
    // counter advance.
    let mut found = false;
    crate::ast::visit::walk_assign_pairs(body, &mut |lhs, rhs| {
        if found {
            return;
        }
        if let Expr::Identifier(n) = lhs {
            if n == var && counter_advance(rhs, var, increasing) {
                found = true;
            }
        }
    });
    found
}

/// `var = var ± d` with a positive literal delta in the goal's direction.
fn counter_advance(rhs: &Expr, var: &str, increasing: bool) -> bool {
    match rhs {
        Expr::BinaryOp(BinaryOpKind::Add, a, b) => {
            increasing
                && ((matches!(a.as_ref(), Expr::Identifier(v) if v == var) && literal_positive(b))
                    || (matches!(b.as_ref(), Expr::Identifier(v) if v == var)
                        && literal_positive(a)))
        }
        Expr::BinaryOp(BinaryOpKind::Sub, a, b) => {
            !increasing
                && matches!(a.as_ref(), Expr::Identifier(v) if v == var)
                && literal_positive(b)
        }
        _ => false,
    }
}

fn literal_positive(e: &Expr) -> bool {
    matches!(e, Expr::Decimal(n) if *n > 0)
}

/// Whether two beginprogram entry conditions may both hold at program start.
/// Conservative: unconditional (both `true`) or syntactically identical
/// conditions conflict; distinct conditions are assumed mutually exclusive
/// (a full satisfiability proof is a follow-up).
fn entries_may_both_hold(a: &Expr, b: &Expr) -> bool {
    match (a, b) {
        (Expr::Bool(true), _) | (_, Expr::Bool(true)) => true,
        _ => a == b,
    }
}

/// Type-check a top-level item.
/// 2026-08-03 (P1.4): extract the binding function name from a cross-op's
/// `impl_args` (`= cstring_concat(#Lh, #Rh)` → "cstring_concat"). Accepts a bare
/// identifier or a call list whose first element is the function name; other
/// shapes yield None (the cross-op is skipped, the base binding is used).
fn cross_op_fn_name(impl_args: &Option<PropertyValue>) -> Option<String> {
    match impl_args {
        Some(PropertyValue::Identifier(n)) => Some(n.clone()),
        Some(PropertyValue::List(items)) => match items.first() {
            Some(PropertyValue::Identifier(n)) => Some(n.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// 2026-12-30: classify globals once per checked revision. Both members
/// and top-level bodies need the same read-only rules. Keep independent
/// copies until local scopes can overlay immutable resolved bindings.
#[derive(Clone, Default)]
struct GlobalBindings {
    bindings: HashMap<String, Type>,
    state_keys: HashSet<String>,
    init_names: HashSet<String>,
}

impl GlobalBindings {
    fn new(
        mut bindings: HashMap<String, Type>,
        init: HashMap<String, Type>,
        pins: &HashSet<String>,
    ) -> Self {
        // 2026-08-27 (Slice B): trigger names are read-only MMIO inputs.
        // 2026-08-09 (init kind, Phase 2): init names are readable everywhere
        // but only writable during seeding. Keep both out of state_keys
        // so taking their address yields Ptr<const T>.
        let init_names: HashSet<_> = pins.iter().chain(init.keys()).cloned().collect();
        let state_keys = bindings
            .keys()
            .filter(|n| !init_names.contains(*n))
            .cloned()
            .collect();
        bindings.extend(init);
        Self {
            bindings,
            state_keys,
            init_names,
        }
    }

    fn install(&self, ctx: &mut TypecheckContext<'_>) {
        // 2026-07-14: transactions and definitions start with global state.
        let Self {
            bindings,
            state_keys,
            init_names,
        } = self.clone();
        ctx.bindings = bindings;
        ctx.state_keys = state_keys;
        ctx.init_names = init_names;
    }
}

/// 2026-08-06 (Phase 5): the pre-collected typecheck maps, bundled so
/// `check_top_level` and `elaborate_ops` share one signature (Praetor rule 4).
struct CheckEnv<'a> {
    checked_calls: &'a std::cell::RefCell<crate::hir::ids::CheckedCalls>,
    globals: &'a GlobalBindings,
    fn_return_types: &'a HashMap<String, Type>,
    optional_frgns: &'a std::collections::HashSet<String>,
    fn_param_types: &'a HashMap<String, Vec<Type>>,
    /// 2026-10-19 (contract tiers, Option 1): callee preconditions for
    /// call-site discharge. Definitions only (txn pres are wake conditions).
    fn_contracts: &'a HashMap<String, crate::proof_engine::callgate::FnContract>,
    constant_defs: &'a HashMap<String, crate::ast::Expr>,
    /// 2026-08-14 (generic `defn f<T>`): declared type params per defn.
    fn_type_params: &'a HashMap<String, Vec<String>>,
    /// 2026-10-13 (static trait-constrained generics): per-defn type-param
    /// bounds (param → optional trait name). See the context field.
    fn_type_param_bounds: &'a HashMap<String, Vec<(String, Option<String>)>>,
    parse_ops: &'a HashMap<String, Vec<crate::ast::top::OperatorDef>>,
    all_type_parents: &'a HashMap<String, String>,
    all_regular_ops: &'a HashMap<String, Vec<crate::ast::top::OperatorDef>>,
    all_regular_bindings: &'a HashMap<String, Vec<crate::ast::top::OperatorBinding>>,
    all_type_slots: &'a HashMap<String, Vec<crate::ast::top::TypeDefSlot>>,
    /// 2026-09-11 (Part C): CELL pins by type name (field-resolution only).
    all_type_pins: &'a HashMap<String, Vec<crate::ast::top::PinDecl>>,
    /// 2026-10-05 (surface-capability gate): COMPONENT (TypeDef) pins —
    /// resolve only on the electronics surface; see the context field.
    all_component_pins: &'a HashMap<String, Vec<crate::ast::top::PinDecl>>,
    /// 2026-12-09 (W1, plan 2026-12-09-hardware-closure-and-allocation.md):
    /// Device register files — `device name @ 0xADDR { field: Type rw/ro/wo; … };`
    /// Each device is a name → its fields (with declared access).
    all_devices: &'a HashMap<String, crate::ast::top::DeviceDecl>,
    /// Whether the checking unit is on the electronics surface (`.ebv`).
    surface_electronics: bool,
    all_type_members: &'a HashMap<String, Vec<TopLevel>>,
    all_type_params: &'a HashMap<String, Vec<String>>,
    all_type_protocols: &'a HashMap<String, String>,
    all_type_max_bits: &'a HashMap<String, u64>,
    all_cross_ops: &'a HashMap<String, HashMap<String, String>>,
    /// 2026-08-15 (coll plan): `coll obj`/`coll struct` type names.
    all_coll_types: &'a std::collections::HashSet<String>,
    /// 2026-08-06 (diagnostics): every defined function/transaction name.
    defined_fns: &'a std::collections::HashSet<String>,
    /// 2026-08-22 (Phase 5, SPEC §8.6): concrete type → asserted trait names.
    /// The conformance proof behind a concrete → `dyn Trait` coercion.
    all_trait_assertions: &'a HashMap<String, Vec<String>>,
    /// 2026-08-22 (Phase 5): declared traits by name.
    all_trait_defs: &'a HashMap<String, crate::ast::top::TraitDef>,
    /// 2026-08-22 (Phase 7a): cell port surfaces for sealing.
    all_cell_ports: &'a HashMap<String, Vec<(String, crate::ast::Type)>>,
    /// 2026-08-23 (enum construction): variant registry.
    all_variant_defs: &'a HashMap<String, String>,
    /// Bare variant names declared by MORE THAN ONE enum — unqualified use
    /// is an error naming the qualification fix.
    ambiguous_bare_variants: &'a std::collections::HashSet<String>,
    /// 2026-08-27 (Slice B): @-addressed trigger names — read-only pins.
    trigger_pins: &'a std::collections::HashSet<String>,
    /// 2026-09-06 (ISR plan): the active target profile's ISR mechanism —
    /// the configured default for mechanism-less `isr` declarations.
    isr_mechanism: Option<&'a str>,
}

/// Build a typecheck context from the pre-collected maps. Shared by
/// `check_top_level` (typechecking) and `elaborate_ops` (Phase 5 op lowering).
fn make_typecheck_context<'a>(
    env: &CheckEnv<'a>,
    universe: &'a TypeUniverse,
) -> TypecheckContext<'a> {
    TypecheckContext::from_environment(universe, Some(env))
}

/// 2026-10-26: compiler-owned guard elimination. A guard `when !(cond) ...`
/// whose `cond` is proven true is dead; remove it after all proofs have run.
/// Source guards stay in the program as intent/documentation.
fn eliminate_proven_guards(
    items: &mut [TopLevel],
    proven: &std::collections::HashSet<(String, usize, String)>,
) {
    let mut lowered: std::collections::HashSet<(String, usize, String)> =
        std::collections::HashSet::new();
    for item in items.iter_mut() {
        match item {
            TopLevel::Definition(d) => {
                let mut ord = 0;
                lower_guards(&mut d.body, &d.name, &mut ord, proven, &mut lowered);
            }
            TopLevel::Transaction(t) => {
                let mut ord = 0;
                lower_guards(&mut t.body, &t.name, &mut ord, proven, &mut lowered);
            }
            TopLevel::Export(e) => {
                let mut one = vec![(*e.inner).clone()];
                eliminate_proven_guards(&mut one, proven);
                if let Some(TopLevel::Definition(_) | TopLevel::Transaction(_)) = one.first() {
                    *e.inner = one.remove(0);
                }
            }
            _ => {}
        }
    }
    if std::env::var_os("BRIEV_PROOF_LEDGER").is_some() {
        eprintln!(
            "PROOF_LEDGER family=guard proven={} lowered={} unconsumed={}",
            proven.len(),
            lowered.len(),
            proven.difference(&lowered).count()
        );
        for (fn_name, ord, cond) in proven.difference(&lowered) {
            crate::proof_engine::ledger::record("guard", "UNCONSUMED");
            eprintln!(
                "PROOF_LEDGER UNCONSUMED family=guard fn={fn_name} ordinal={ord} cond={cond}"
            );
        }
    }
    // PE-0 census: a proven guard that was not eliminated is an unconsumed
    // proof (fact exists, no consumer). Record regardless of the ledger gate.
    #[cfg(not(target_arch = "wasm32"))]
    for (fn_name, ord, _cond) in proven.difference(&lowered) {
        crate::proof_census::record_proven_unconsumed(
            crate::proof_census::SiteKind::GuardBranch,
            "proven guard not eliminated",
            fn_name,
            &format!("guarded#{ord}"),
            "guard.proven",
        );
    }
}

fn lower_guards(
    stmts: &mut [Statement],
    fn_name: &str,
    ord: &mut usize,
    proven: &std::collections::HashSet<(String, usize, String)>,
    lowered: &mut std::collections::HashSet<(String, usize, String)>,
) {
    for stmt in stmts.iter_mut() {
        match stmt {
            Statement::Guarded(cond, body) => {
                let this = *ord;
                *ord += 1;
                let key_cond = match cond {
                    Expr::UnaryOp(crate::ast::UnaryOpKind::Not, inner) => inner.to_string(),
                    _ => cond.to_string(),
                };
                // Always descend so nested guard ordinals stay aligned, then
                // drop a proven-dead guard itself.
                lower_guards(body, fn_name, ord, proven, lowered);
                let key = (fn_name.to_string(), this, key_cond);
                if proven.contains(&key) {
                    lowered.insert(key);
                    *stmt = Statement::Block(Vec::new());
                    crate::proof_engine::ledger::record("guard", "guard-elimination");
                    #[cfg(not(target_arch = "wasm32"))]
                    crate::proof_census::record_consumed(
                        crate::proof_census::SiteKind::GuardBranch,
                        "proven guard",
                        fn_name,
                        &format!("guarded#{this}"),
                        "guard.proven",
                        "guard-elimination",
                    );
                }
            }
            Statement::Block(body)
            | Statement::SyncBlock(body)
            | Statement::Defer(body)
            | Statement::Mutex(body) => lower_guards(body, fn_name, ord, proven, lowered),
            Statement::Foreach { body, .. } => lower_guards(body, fn_name, ord, proven, lowered),
            _ => {}
        }
    }
}

/// 2026-11-10 (SPEC §8.11): tests are straight-line; no reactive or
/// terminating constructs.
fn validate_test_stmt(stmt: &Statement) -> Result<(), TypeError> {
    match stmt {
        Statement::Term(_) => Err(TypeError::MisplacedInTest {
            construct: "term".into(),
        }),
        Statement::Tail(_) => Err(TypeError::MisplacedInTest {
            construct: "tail".into(),
        }),
        Statement::EndProgram(_) => Err(TypeError::MisplacedInTest {
            construct: "endprogram".into(),
        }),
        Statement::Guarded(_, body)
        | Statement::Block(body)
        | Statement::SyncBlock(body)
        | Statement::Defer(body)
        | Statement::Mutex(body)
        | Statement::Foreach { body, .. } => {
            for s in body {
                validate_test_stmt(s)?;
            }
            Ok(())
        }
        Statement::Match { arms, .. } => {
            for arm in arms {
                for s in &arm.body {
                    validate_test_stmt(s)?;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn check_scoped_top_level<'a>(
    item: &TopLevel,
    universe: &'a TypeUniverse,
    env: &CheckEnv<'a>,
) -> Result<(), TypeError> {
    let modifiers = match item {
        TopLevel::Definition(d) => &d.modifiers,
        TopLevel::Transaction(t) => &t.modifiers,
        _ => return check_top_level(item, universe, env),
    };
    check_scoped(modifiers, || check_top_level(item, universe, env))
}

fn check_top_level<'a>(
    item: &TopLevel,
    universe: &'a TypeUniverse,
    env: &CheckEnv<'a>,
) -> Result<(), TypeError> {
    // 2026-12-30: construct only for arms checking a body or initializer.
    // Exports recurse into their own scope. Keep this lazy while checking
    // requires private mutable maps per body.
    let context = || {
        let mut ctx = make_typecheck_context(env, universe);
        ctx.checked_calls = Some(env.checked_calls);
        ctx
    };
    match item {
        TopLevel::Definition(defn) => {
            let mut ctx = context();
            // 2026-08-01 (Phase 3): reassignable parameters admit ~op consumption.
            ctx.bind_mutable_parameters(&defn.parameters);
            ctx.current_output_type = defn.output_type.as_ref().map(output_type_to_type);
            // 2026-10-13 (static trait-constrained generics, SPEC §8.6): make
            // this defn's type-param bounds (`<T: Counter>`) visible while the
            // body is checked, so a trait method called on a bound param
            // resolves against the trait. Derived directly from the defn's own
            // type_params (not the pre-collected map) — this is the one site
            // that knows WHICH defn is being checked.
            ctx.active_type_param_bounds = type_param_bounds(&defn.type_params)
                .into_iter()
                .filter_map(|(param, bound)| bound.map(|trait_name| (param, trait_name)))
                .collect();
            // 2026-10-19 (contract tiers, Option 1): a body MAY assume its own
            // precondition — facts compose through call chains (get_u16_be's
            // body proves get_u8 calls from get_u16_be's own contract).
            let own_pre = crate::proof_engine::callgate::facts_of(&defn.contract.pre_condition);
            let fact_base = ctx.known_facts.len();
            ctx.known_facts.extend(own_pre);
            ctx.in_defn = true;
            ctx.current_fn_name = Some(defn.name.clone());
            ctx.guard_ordinal = 0;
            ctx.param_names = defn.parameters.iter().map(|(n, _)| n.clone()).collect();
            ctx.local_shadows.clear();
            for stmt in &defn.body {
                infer_statement(stmt, &mut ctx)?;
            }
            // 2026-12-05 (issue #213): contracts are INFERRED as well as
            // elaborated. Without this an ill-typed contract body —
            // `x::Length` on an `Int`-typed receiver — passed the typechecker
            // and reached the Len reflection catch-all `panic!` in the
            // backend. The `::` spelling resolves through `resolve_reflect`,
            // the single authority for what a frame property means for a
            // receiver type, so the author gets a diagnostic instead of a
            // crash. Checked after the body so `ctx` carries every binding
            // the body introduced that a contract may legitimately name
            // (`null`, UFCS calls, obj fields).
            // 2026-12-05 (#213): the electronics surface (`.ebv`) binds
            // component pins (`.p1`, `.closed`, `.voltage`) through its own
            // analysis, so a contract there may name a pin the scalar
            // typechecker has no model for. That surface keeps its existing
            // validator; contract inference applies everywhere else.
            if !ctx.surface_electronics {
                check_contract_expressions(
                    &defn.contract,
                    &defn.type_params,
                    &defn.parameters,
                    &mut ctx,
                )?;
            }
            ctx.in_defn = false;
            ctx.known_facts.truncate(fact_base);
            ctx.active_type_param_bounds.clear();
            Ok(())
        }
        // 2026-07-25: Unwrap exports so exported defns are type-checked.
        TopLevel::Export(e) => check_scoped_top_level(&e.inner, universe, env),
        TopLevel::Transaction(txn) => {
            let mut ctx = context();
            // 2026-07-18: Txn parameters hold mutable state locations.
            ctx.bind_mutable_parameters(&txn.parameters);
            ctx.current_output_type = txn.output_type.as_ref().map(output_type_to_type);
            // A transaction body may assume its own precondition, exactly as a
            // defn body does; recursive txn calls then discharge from the
            // contract instead of from an unstated caller invariant.
            let own_pre = crate::proof_engine::callgate::facts_of(&txn.contract.pre_condition);
            ctx.known_facts.extend(own_pre);
            ctx.current_fn_name = Some(txn.name.clone());
            ctx.guard_ordinal = 0;
            ctx.param_names = txn.parameters.iter().map(|(n, _)| n.clone()).collect();
            ctx.local_shadows.clear();
            for stmt in &txn.body {
                infer_statement(stmt, &mut ctx)?;
            }
            // 2026-12-05 (issue #213): same contract inference as the defn arm,
            // with the same electronics-surface exclusion.
            if !ctx.surface_electronics {
                check_contract_expressions(
                    &txn.contract,
                    &txn.type_params,
                    &txn.parameters,
                    &mut ctx,
                )?;
            }
            Ok(())
        }
        // 2026-11-10 (SPEC §8.11): test bodies typecheck as straight-line
        // statements in the global scope; reactive/terminating forms are
        // rejected. Tests are never lowered or emitted.
        TopLevel::TestBlock(t) => {
            let mut ctx = context();
            ctx.current_output_type = None;
            ctx.in_defn = false;
            // 2026-12-26 (blood-adoption P4): a seeded block `(seed: Int)`
            // binds `tape` — the deterministic draw source. `tape.pick#(n)`
            // and `tape.span#(lo, hi)` resolve through their intrinsic
            // signatures (intrinsic_signatures.rs), so the receiver only
            // needs a binding; Int is the opaque-handle stand-in.
            let prev_tape = if t.seeded {
                ctx.bindings.insert("tape".to_string(), Type::int())
            } else {
                None
            };
            let mut outcome = Ok(());
            for stmt in &t.body {
                if let Err(err) =
                    validate_test_stmt(stmt).and_then(|()| infer_statement(stmt, &mut ctx))
                {
                    outcome = Err(err);
                    break;
                }
            }
            if t.seeded {
                match prev_tape {
                    Some(v) => {
                        ctx.bindings.insert("tape".to_string(), v);
                    }
                    None => {
                        ctx.bindings.remove("tape");
                    }
                }
            }
            outcome
        }
        // 2026-07-31: Top-level `let` initializers are typechecked too (Phase 2).
        TopLevel::Statement(stmt) => {
            if let Statement::Let { .. } = stmt.as_ref() {
                return infer_statement(stmt, &mut context());
            }
            Ok(())
        }
        // 2026-12-23: route `const` and `init` payloads through the same
        // checked-binding machinery as `let`. Without these arms their
        // initializers skipped inference entirely, so type errors and the
        // integer-divisor proof obligation could not reach them.
        TopLevel::Constant(c) => {
            let mut ctx = context();
            let binding = Statement::Let {
                name: c.name.clone(),
                names: vec![c.name.clone()],
                ty: Some(c.ty.clone()),
                expr: Some(c.expr.clone()),
                modifiers: Vec::new(),
            };
            infer_statement(&binding, &mut ctx)
        }
        TopLevel::Init(init) => {
            let mut ctx = context();
            if let Some(value) = &init.value {
                // The seeding expression is the one legal initialization of
                // this name; the generic `let` check would see the name in
                // `init_names` and reject it as a shadow. Lift only that
                // protection for the duration of the initializer check.
                let was_init = ctx.init_names.remove(&init.name);
                let binding = Statement::Let {
                    name: init.name.clone(),
                    names: vec![init.name.clone()],
                    ty: Some(init.ty.clone()),
                    expr: Some(value.clone()),
                    modifiers: Vec::new(),
                };
                let checked = infer_statement(&binding, &mut ctx);
                if was_init {
                    ctx.init_names.insert(init.name.clone());
                }
                checked?;
            }
            ctx.current_output_type = Some(init.ty.clone());
            for stmt in &init.body {
                infer_statement(stmt, &mut ctx)?;
            }
            Ok(())
        }
        // 2026-07-29: Validate AsmFn declaration
        TopLevel::AsmFn(asm_fn) => {
            if asm_fn.target.is_empty() {
                return Err(crate::errors::TypeError::InvalidOperation {
                    operation: "asm declaration".into(),
                    type_name: "empty target".into(),
                });
            }
            Ok(())
        }
        // 2026-09-06 (plan 2026-09-06-isr-handlers-and-sections.md): ISR
        // handler validation — mechanism resolution (the asm<target>
        // dead-data gap must not repeat: an unknown mechanism is a compile
        // error, never silent), body typecheck, body restrictions.
        TopLevel::IsrHandler(isr) => check_isr_handler(isr, &mut context(), env),
        _ => Ok(()),
    }
}

// ── ISR handler validation ─────────────────────────────────────────────
// 2026-09-06 (plan 2026-09-06-isr-handlers-and-sections.md).

/// Intrinsics banned in ISR bodies — allocation, dynamic linking, and
/// threading. An ISR runs at interrupt priority on the hardware stack:
/// heap operations can deadlock the allocator against the interrupted
/// context, and blocking primitives have no scheduler to return to.
const ISR_BANNED_INTRINSICS: &[&str] = &[
    "Malloc#",
    "Alloc#",
    "Free#",
    "Realloc#",
    "Spawn#",
    "Await#",
    "ThreadCreate#",
    "MutexLock#",
    "MutexUnlock#",
    "BarrierWait#",
    "DlOpen#",
    "DlSym#",
    "DlClose#",
];

/// Resolve the ISR's mechanism and validate the body.
fn check_isr_handler(
    isr: &crate::ast::top::IsrHandler,
    ctx: &mut TypecheckContext,
    env: &CheckEnv,
) -> Result<(), TypeError> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (ctx, env);
        return Err(TypeError::InvalidOperation {
            operation: format!("isr declaration '{}'", isr.name),
            type_name: "interrupt handlers are unavailable in the playground kernel".into(),
        });
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        // ── Mechanism resolution: explicit → configured → error ────────────
        let registry = crate::target::IsrMechanismConfig::load();
        let mechanism = match &isr.mechanism {
            Some(explicit) => {
                let Some(mech) = registry.get(explicit) else {
                    return Err(TypeError::InvalidOperation {
                        operation: format!("isr<{}> declaration '{}'", explicit, isr.name),
                        type_name: format!(
                            "'{}' is not a row of config/isr-targets.dbvl. \
                         Known mechanisms: {}",
                            explicit,
                            registry.names().join(", ")
                        ),
                    });
                };
                mech.clone()
            }
            None => match env.isr_mechanism {
                Some(configured) => {
                    let Some(mech) = registry.get(configured) else {
                        return Err(TypeError::InvalidOperation {
                            operation: format!("isr declaration '{}'", isr.name),
                            type_name: format!(
                                "the active target profile names ISR mechanism '{}' \
                             but config/isr-targets.dbvl has no such row. \
                             Fix the profile's isr_mechanism value, or name the \
                             mechanism explicitly: isr<{}> handler @ ...",
                                configured, configured
                            ),
                        });
                    };
                    mech.clone()
                }
                None => {
                    return Err(TypeError::InvalidOperation {
                        operation: format!("isr declaration '{}'", isr.name),
                        type_name: "no ISR mechanism is available — the compiler \
                         will not invent a vector table layout. Name the \
                         mechanism explicitly (isr<arm_cortex_m> handler @ ...), \
                         or set isr_mechanism in the active [target.<name>] \
                         profile of folio.toml"
                            .into(),
                    });
                }
            },
        };

        // ── Vector binding shape ────────────────────────────────────────────
        // The vector must be a literal slot index or a name resolvable through
        // the active board's interrupts.dbvl. Resolution (and duplicate
        // detection) completes in the program pass; here only the shape is
        // checked (a computed vector expression has no static slot).
        match &isr.vector {
            Expr::Decimal(_) | Expr::Identifier(_) => {}
            other => {
                return Err(TypeError::InvalidOperation {
                    operation: format!("isr declaration '{}'", isr.name),
                    type_name: format!(
                        "the vector must be a literal slot index (isr handler @ 28) \
                     or a board-file name (isr handler @ TIM2), got: {}",
                        other
                    ),
                });
            }
        }

        // ── Body typecheck (params bound, like a defn body) ─────────────────
        ctx.bind_mutable_parameters(&isr.params);
        for stmt in &isr.body {
            infer_statement(stmt, ctx)?;
        }

        // ── Body restrictions ───────────────────────────────────────────────
        for expr in isr_body_exprs(&isr.body) {
            if let Expr::Call(name, _, _) = expr {
                if ISR_BANNED_INTRINSICS.contains(&name.as_str()) {
                    return Err(TypeError::InvalidOperation {
                        operation: format!("'{}' in isr body '{}'", name, isr.name),
                        type_name: format!(
                            "an ISR runs at interrupt priority on the hardware stack \
                         — '{}' can block or deadlock against the interrupted \
                         context. Move the operation out of the handler.",
                            name
                        ),
                    });
                }
            }
            // Float usage vs the mechanism's fpu_context row.
            if mechanism.fpu_context == crate::target::IsrFpuContext::None {
                if let Ok(ty) = infer_type_only(expr, ctx) {
                    let cat = crate::type_universe::operators::protocol_category(ctx.universe, &ty);
                    if cat.as_deref() == Some("Float") {
                        return Err(TypeError::InvalidOperation {
                            operation: format!("float value in isr body '{}'", isr.name),
                            type_name: format!(
                                "mechanism '{}' stacks no FP context (config/\
                             isr-targets.dbvl fpu_context = none) — floating \
                             point in the handler corrupts the interrupted \
                             task's FP state. Move the math out, or pick a \
                             mechanism with fpu_context = lazy/eager.",
                                isr.mechanism.as_deref().unwrap_or("profile")
                            ),
                        });
                    }
                }
            }
        }
        Ok(())
    }
}

// ── section(".name") placement proofs ──────────────────────────────────
// 2026-09-06 (Phase 8, plan 2026-09-06-cpp-expressiveness.md).

/// Allocator/spawn intrinsics banned in section-placed code — a sectioned
/// defn runs where the default heap may not exist yet (boot code in .init,
/// RAM-copied handlers before relocation).
const SECTION_BANNED_INTRINSICS: &[&str] = &["Malloc#", "Alloc#", "Realloc#", "Spawn#"];

/// The transitive no-alloc proof for section(".name") defns. Any defn
/// whose reachable callees allocate is rejected with the offending path
/// and the fix.
fn check_section_proofs(items: &[TopLevel], errors: &mut Vec<TypeError>) {
    // Name → body for every callable (defn/txn/node/asm), exported defns
    // seen through the export wrapper.
    let mut bodies: std::collections::HashMap<&str, &[Statement]> =
        std::collections::HashMap::new();
    for item in items {
        match item {
            TopLevel::Definition(d) => {
                bodies.insert(d.name.as_str(), d.body.as_slice());
            }
            TopLevel::Transaction(t) => {
                bodies.insert(t.name.as_str(), t.body.as_slice());
            }
            TopLevel::Export(e) => {
                if let TopLevel::Definition(d) = e.inner.as_ref() {
                    bodies.insert(d.name.as_str(), d.body.as_slice());
                }
            }
            _ => {}
        }
    }

    // Walk reachable callees from each sectioned defn (BFS over direct
    // Expr::Call names); report the first offending path.
    for item in items {
        let (name, section, body) = match item {
            TopLevel::Definition(d) => {
                let Some(section) = defn_section_name(d) else {
                    continue;
                };
                (d.name.clone(), section, d.body.as_slice())
            }
            TopLevel::Export(e) => {
                if let TopLevel::Definition(d) = e.inner.as_ref() {
                    let Some(section) = defn_section_name(d) else {
                        continue;
                    };
                    (d.name.clone(), section, d.body.as_slice())
                } else {
                    continue;
                }
            }
            _ => continue,
        };
        let mut visited: std::collections::HashSet<&str> = std::collections::HashSet::new();
        let mut queue: Vec<(&str, Vec<String>)> = vec![(name.as_str(), vec![name.clone()])];
        while let Some((callee, path)) = queue.pop() {
            if !visited.insert(callee) {
                continue;
            }
            let Some(stmts) = bodies.get(callee) else {
                continue;
            };
            for expr in collect_body_exprs(stmts) {
                if let Expr::Call(callee_name, _, _) = expr {
                    if SECTION_BANNED_INTRINSICS.contains(&callee_name.as_str()) {
                        let mut full_path = path.clone();
                        full_path.push(callee_name.clone());
                        errors.push(TypeError::InvalidOperation {
                            operation: format!(
                                "section(\"{}\") defn '{}' reaches '{}'",
                                section, name, callee_name
                            ),
                            type_name: format!(
                                "section-placed code runs where the default heap may \
                                 not exist yet — '{}' (reachable via {}) must not \
                                 allocate. Remove the allocation from the reachable \
                                 path, or drop the section placement.",
                                callee_name,
                                full_path.join(" -> ")
                            ),
                        });
                    } else if bodies.contains_key(callee_name.as_str()) {
                        let mut next_path = path.clone();
                        next_path.push(callee_name.clone());
                        queue.push((callee_name.as_str(), next_path));
                    }
                }
            }
        }
    }
}

/// The section(".name") placement of a defn, from its modifiers (the
/// parser carries the prefix as an Annotation with a Quoted value).
pub(crate) fn defn_section_name(d: &crate::ast::top::Definition) -> Option<String> {
    d.modifiers.iter().find_map(|a| {
        if a.name != "section" {
            return None;
        }
        match &a.value {
            Some(crate::ast::Expr::Quoted(bytes)) => {
                Some(String::from_utf8_lossy(bytes).to_string())
            }
            _ => None,
        }
    })
}

/// Every expression reachable in a statement list (the same walk shape as
/// isr_body_exprs, shared here for the section proof).
fn collect_body_exprs(stmts: &[Statement]) -> Vec<&Expr> {
    fn walk<'a>(stmts: &'a [Statement], out: &mut Vec<&'a Expr>) {
        for stmt in stmts {
            match stmt {
                Statement::Assign(lhs, rhs) => {
                    out.push(lhs);
                    out.push(rhs);
                }
                Statement::Let { expr: Some(e), .. } => out.push(e),
                Statement::Expression(e) => out.push(e),
                Statement::Term(Some(e))
                | Statement::EndProgram(Some(e))
                | Statement::Tail(e)
                | Statement::Rollback(Some(e))
                | Statement::Check(e)
                | Statement::Gate(e)
                | Statement::Wait(e) => out.push(e),
                Statement::Guarded(g, body) => {
                    out.push(g);
                    walk(body, out);
                }
                Statement::Block(body)
                | Statement::Defer(body)
                | Statement::Mutex(body)
                | Statement::SyncBlock(body) => walk(body, out),
                Statement::Foreach { list, body, .. } => {
                    out.push(list);
                    walk(body, out);
                }
                Statement::TrgBinding { instance, .. } => out.push(instance),
                Statement::Match { expr, arms } => {
                    out.push(expr);
                    for arm in arms {
                        walk(&arm.body, out);
                    }
                }
                Statement::InlineDefn(d) => walk(&d.body, out),
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(stmts, &mut out);
    out
}

/// Collect every expression reachable in an ISR body (complete statement
/// walk — Let inits, Foreach lists, Defer/Mutex/Barrier bodies, match arms).
fn isr_body_exprs(stmts: &[Statement]) -> Vec<&Expr> {
    fn walk<'a>(stmts: &'a [Statement], out: &mut Vec<&'a Expr>) {
        for stmt in stmts {
            match stmt {
                Statement::Assign(lhs, rhs) => {
                    out.push(lhs);
                    out.push(rhs);
                }
                Statement::Let { expr: Some(e), .. } => out.push(e),
                Statement::Expression(e) => out.push(e),
                Statement::Term(Some(e))
                | Statement::EndProgram(Some(e))
                | Statement::Tail(e)
                | Statement::Rollback(Some(e))
                | Statement::Check(e)
                | Statement::Gate(e)
                | Statement::Wait(e) => out.push(e),
                Statement::Guarded(g, body) => {
                    out.push(g);
                    walk(body, out);
                }
                Statement::Block(body)
                | Statement::Defer(body)
                | Statement::Mutex(body)
                | Statement::SyncBlock(body) => walk(body, out),
                Statement::Foreach { list, body, .. } => {
                    out.push(list);
                    walk(body, out);
                }
                Statement::TrgBinding { instance, .. } => out.push(instance),
                Statement::Match { expr, arms } => {
                    out.push(expr);
                    for arm in arms {
                        walk(&arm.body, out);
                    }
                }
                Statement::InlineDefn(d) => walk(&d.body, out),
                // Yield / InlineAsm / break carry no expressions.
                _ => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(stmts, &mut out);
    out
}

/// 2026-07-31: Resolve `p.name` on a struct/obj/tuple receiver.
/// Numeric field names (`.0`, `.1`) are tuple-element indices.
/// Pin-field resolution for both pin tables.
///
/// COMPONENT pins (2026-10-05 surface-capability gate): TypeDef `pin`
/// declarations resolve as fields only on the electronics surface — the
/// only pipeline that materializes their layout; elsewhere the access
/// stays unresolved and the Expr::Field arm names the boundary with the
/// fix. CELL pins (2026-09-11 Part C): `mc.uart.tx.voltage` resolves to
/// the prelude `Pin` type so the chains typecheck — on every surface
/// (cells are core). Consulted ONLY for field access — struct-literal
/// checking uses `type_slots` alone, so pins are never construction
/// fields (they are type-level topology, not per-instance values). A pin
/// ARRAY expands to `gpio[0]…`; access on the BASE name (`u2.gpio`) still
/// resolves to Pin — the Index expr then selects the element (2026-09-23
/// E11 companion).
fn resolve_pin_field(type_name: &str, field: &str, ctx: &TypecheckContext) -> Option<Type> {
    if let Some(pins) = ctx.component_pins.get(type_name) {
        if pin_matches(pins, field) {
            return if ctx.surface_electronics {
                Some(Type::Custom("Pin".to_string()))
            } else {
                None
            };
        }
    }
    if let Some(pins) = ctx.type_pins.get(type_name) {
        if pin_matches(pins, field) {
            return Some(Type::Custom("Pin".to_string()));
        }
    }
    None
}

/// Does `field` name one of `pins` (a bare pin or a pin-array base)?
fn pin_matches(pins: &[crate::ast::top::PinDecl], field: &str) -> bool {
    pins.iter()
        .any(|p| p.name == field || p.name.starts_with(&format!("{}[", field)))
}

/// 2026-10-05 (surface-capability gate): the boundary diagnostic for a
/// COMPONENT pin access off the electronics surface. `None` = not a
/// component-pin access (or the surface resolves it).
fn component_pin_boundary_error(
    obj_ty: &Type,
    name: &str,
    ctx: &TypecheckContext,
) -> Option<TypeError> {
    if ctx.surface_electronics {
        return None;
    }
    let tname = match obj_ty {
        Type::Custom(n) | Type::Applied(n, _) => n.as_str(),
        _ => return None,
    };
    let pins = ctx.component_pins.get(tname)?;
    if !pin_matches(pins, name) {
        return None;
    }
    Some(TypeError::InvalidOperation {
        operation: format!(
            "component pin access '.{}' — component pins are electronics-surface state; build .ebv so the electronics analysis materializes them",
            name
        ),
        type_name: obj_ty.to_string(),
    })
}

/// 2026-10-05: does the named type declare pins in EITHER table (cell or
/// component)? The electronics intent-fact rule (`inst = true;`) consults
/// both.
fn declares_pins(n: &str, ctx: &TypecheckContext) -> bool {
    ctx.type_pins.get(n).map_or(false, |pins| !pins.is_empty())
        || ctx
            .component_pins
            .get(n)
            .map_or(false, |pins| !pins.is_empty())
}

fn resolve_field_type(receiver: &Type, field: &str, ctx: &TypecheckContext) -> Option<Type> {
    if let Type::Tuple(elems) = receiver {
        return field
            .parse::<usize>()
            .ok()
            .and_then(|i| elems.get(i).cloned());
    }
    // 2026-08-23 (SPEC sync): EVENT PORT payload projection — `damage.amount`
    // falls through to the payload type's fields. Readiness uses ::Ready
    // (reflection), not .Ready (field) — delimiter semantic consistency.
    if let Type::Applied(base, args) = receiver {
        if base == "Event" {
            if let Some(payload) = args.first() {
                return resolve_field_type(payload, field, ctx);
            }
            return None;
        }
    }
    let type_name = match receiver {
        Type::Custom(n) => n.as_str(),
        Type::Applied(n, _) => n.as_str(),
        _ => return None,
    };
    if let Some(pin_ty) = resolve_pin_field(type_name, field, ctx) {
        return Some(pin_ty);
    }
    // 2026-12-09 (W1, plan 2026-12-09-hardware-closure-and-allocation.md):
    // Device field access — `uart.data` resolves to the field's declared type.
    if let Some(dev) = ctx.devices.get(type_name) {
        return dev
            .fields
            .iter()
            .find(|f| f.name == field)
            .map(|f| f.ty.clone());
    }
    let slots = ctx.type_slots.get(type_name)?;
    let slot_ty = slots
        .iter()
        .find(|s| s.name == field)
        .map(|s| s.ty.clone())?;
    // 2026-08-07 (object instance pools): an Applied generic obj's member
    // keeps RAW const dims (`data: T[M]` → `Named("M", 0)`); substitute the
    // concrete args so `b.data[2]` resolves to Int (M → Number(5) → 5).
    if let Type::Applied(base, args) = receiver {
        let params = ctx.type_params.get(base).cloned().unwrap_or_default();
        let subst: std::collections::HashMap<String, Type> =
            params.into_iter().zip(args.iter().cloned()).collect();
        return Some(substitute_type(&slot_ty, &subst));
    }
    Some(slot_ty)
}

/// 2026-07-31: the frame-property table (D1). One spelling, one tag.
/// A target used with the wrong kind is an error; an unknown target is an
/// error. `Len`/`Ptr` are runtime reads; `Size`/`Bytes`/`Alignment`/`Type`/
/// `Element` are compile-time foldable descriptors. 2026-08-14 (Boxed Cat,
/// tri-partite rule): runtime size is DELETED — the element count of a
/// collection is an operation, so its home is the `Count#` intrinsic, not a
/// frame property (§6a/§6b of the 2026-08-14 plan). Compile-time `Size` keeps
/// the vector shape.
/// Resolve `x::Prop` — the frame accessor (retargeted 2026-11-23, wave-10).
///
/// The dividing line (owner, 2026-11-21): `#` is an OPERATION — owner-written
/// code, parameters, computed value. `::` is a FRAME PROPERTY — a stored header
/// slot or a type-derivable fact the compiler already owns. Never a computation.
/// Read-only: a property is a fact about the value's frame, so it is not
/// assignable (writes go through `Store#` or the owning type's own ops).
///
/// The set is CLOSED and compiler-owned: nine names, every one of them bearing on
/// a bootstrap primitive, which is the sole type-name exception Rule 15 grants.
/// An extensible declaration surface (`frame`/`repr` in a type body) was
/// considered and rejected in wave-10 — it would have no user. The trigger to
/// revisit is a user-defined type that owns an ABI with hidden header slots.
///
/// History, kept because it explains the shape: the pre-wave-9 `^.`/`.::` split
/// carried a runtime/compile-time distinction that had already lost its meaning
/// (runtime `Size` deleted 2026-08-14 §6a, and runtime `Length` on a Vector emits
/// the same type fold that compile-time `Size` does), so wave-9 unified it onto
/// one spelling. Wave-10 changed only the GLYPH — `^` is a dead key on German,
/// Nordic and French layouts, so `value::Length` cost four key presses — leaving
/// this table, the AST node and the emission path untouched. Every property still
/// carries the `CompileTime` tag; the emitter's per-property table decides
/// folding, keyed by the property row rather than the tag.
fn resolve_reflect(
    receiver: &Type,
    target: &str,
    _kind: ReflectKind,
    ctx: &TypecheckContext,
) -> Result<Type, TypeError> {
    // Every property is admitted through the single `::` spelling. The
    // stored-vs-computed line is enforced by WHICH properties exist, exactly as
    // before: computed counts (op Count, CharCount#) and computed truths (Abs#)
    // were never frame properties and still are not.
    match target {
        // Event port readiness — per-instance stored state (SPEC §9.5).
        "Ready" => match receiver {
            Type::Applied(base, _) if base == "Event" => Ok(Type::bool_()),
            _ => Err(TypeError::InvalidOperation {
                operation: format!("frame property '::{target}'"),
                type_name: format!("{receiver} does not support ::Ready"),
            }),
        },
        // STORED length — the String/Blob byte header, the Vector element
        // count, a `coll` type's hidden `len` slot. O(1) reads, never scans.
        "Length" => match receiver {
            Type::Custom(n) if n == "String" || n == "Blob" => Ok(Type::int()),
            Type::Vector(..) => Ok(Type::int()),
            Type::Custom(n) if ctx.coll_types.contains(n) => Ok(Type::int()),
            Type::Applied(n, _) if ctx.coll_types.contains(n) => Ok(Type::int()),
            Type::Applied(..) => Err(TypeError::InvalidOperation {
                operation: "frame property '::Length'".into(),
                type_name: format!(
                    "{receiver} has no INTRINSIC length — its count is member-managed; use `op Count`"
                ),
            }),
            Type::Custom(_) => Err(TypeError::InvalidOperation {
                operation: "frame property '::Length'".into(),
                type_name: format!(
                    "type {receiver} has no intrinsic (stored) length; a computed count is an intrinsic (`CharCount#`)"
                ),
            }),
            _ => Err(TypeError::InvalidOperation {
                operation: "frame property '::Length'".into(),
                type_name: format!("type {receiver} has no runtime length",),
            }),
        },
        "Ptr" => Ok(Type::ptr(receiver.clone())),
        // Type-derived facts — folded from the receiver's shape.
        "Size" => Ok(Type::int()),
        "Bytes" => Ok(Type::int()),
        "Alignment" => Ok(Type::int()),
        // Frozen descriptor — the protocol category code.
        "Type" => Ok(Type::int()),
        // 2026-12-10 (type-facts plan, SPEC §17.2): the frozen materialisation
        // class. Compile-time; may be NotMaterialized because a declared `coll`
        // need not exist (SPEC §8.10). Distinct from `Ownership`, which is a
        // declaration fact the release passes read.
        "StorageClass" => Ok(Type::int()),
        _ => {
            // The removed `Absolute` gets a targeted hint directing to `Abs#`.
            let hint = if target == "Absolute" {
                " — `Absolute` was removed; abs is a computed truth, use the `Abs#` intrinsic"
            } else {
                ""
            };
            Err(TypeError::InvalidOperation {
                operation: format!("frame property '::{target}'"),
                // 2026-11-23 (wave-10, I-6): name the FULL closed set. The set is
                // the thing a reader consults, and the previous message omitted
                // Element, Available and Ready — three of the nine.
                type_name: format!(
                    "unknown frame property — expected Length, Ptr, Size, Bytes, Alignment, Type, \
                     StorageClass, Element, Available, or Ready{hint}"
                ),
            })
        }
    }
}

fn declared_member<'a>(ctx: &'a TypecheckContext, owner: &str, name: &str) -> Option<&'a TopLevel> {
    let lookup = name.trim_end_matches('#');
    ctx.type_members
        .get(owner)?
        .iter()
        .find(|m| member_name(m) == lookup)
}

fn member_signature(
    ctx: &TypecheckContext,
    (receiver, type_name): (&Type, &str),
    name: &str,
    member: &TopLevel,
    supplied: usize,
) -> Result<(Vec<Type>, usize, HashMap<String, Type>), TypeError> {
    // Build the type-argument substitution: obj's declared type params → the
    // receiver's concrete type args.
    let subst = match receiver {
        Type::Applied(_, args) => {
            let obj_type_params = obj_type_params(ctx, type_name);
            obj_type_params
                .iter()
                .cloned()
                .zip(args.iter().cloned())
                .collect::<HashMap<_, _>>()
        }
        _ => HashMap::new(),
    };
    let params = member_params(member);
    // 2026-10-16 (net stack L2): skip an explicit receiver parameter and
    // check arity — the whole receiver-style disambiguation lives in the
    // helper (see `member_receiver_offset`).
    let param_offset = member_receiver_offset(&params, type_name, name, supplied)?;
    Ok((params, param_offset, subst))
}

// The shared signature check guarantees exact arity after the receiver.
fn check_member_arguments(
    ctx: &mut TypecheckContext,
    name: &str,
    args: &[Expr],
    params: &[Type],
    subst: &HashMap<String, Type>,
) -> Result<(), TypeError> {
    for (i, arg) in args.iter().enumerate() {
        let arg_ty = infer_type_only(arg, ctx)?;
        let param_ty = substitute_type(&params[i], subst);
        if call_literals::contextual_empty(arg, &arg_ty, &param_ty) {
            call_literals::validate_context(arg, &arg_ty, &param_ty, ctx)?;
            continue;
        }
        let pointer_arg_compatible = matches!(
            (&param_ty, &arg_ty),
            (
                Type::Slice { .. } | Type::Ptr(_) | Type::PtrConst(_),
                Type::Slice { .. } | Type::Ptr(_) | Type::PtrConst(_)
            )
        ) && types_compatible(&param_ty, &arg_ty, ctx);
        if arg_ty != param_ty && !pointer_arg_compatible {
            return Err(TypeError::TypeMismatch {
                expected: format!("{}", param_ty),
                found: format!("{}", arg_ty),
                context: format!("argument {} of '.{}()'", i, name),
            });
        }
    }
    Ok(())
}

/// 2026-07-31: Resolve `a.m(args)` — find the member on the receiver's obj
/// type, substitute the receiver's type arguments for the obj's type
/// parameters, validate each arg against the substituted parameter types, and
/// return the member's (substituted) result type.
/// 2026-08-14 (UOL §6b.2): UFCS priority — literal member wins, then a
/// generative op (`a.At#(i)` → `At#(a, i)`), then a plain top-level function
/// with the receiver prepended (`a.f(x)` → `f(a, x)`). A trailing `#` is
/// stripped for the member lookup.
fn resolve_method_call(
    site: &Expr,
    (recv, receiver): (&Expr, &Type),
    name: &str,
    args: &[Expr],
    ctx: &mut TypecheckContext,
) -> Result<Type, TypeError> {
    // 2026-08-22 (Phase 5, SPEC §8.6): a `dyn Trait` receiver resolves the
    // member against the TRAIT's declared requirements (static shape check —
    // the runtime thunk table is Phase 5b). Required fns carry no body in
    // the declaration; defaults do. Either way the signature is what the
    // call must match.
    if let Type::Dyn(trait_ty) = receiver {
        let trait_name = match trait_ty.as_ref() {
            Type::Custom(n) => n.as_str(),
            _ => "",
        };
        let lookup = name.trim_end_matches('#');
        let trait_fns = ctx
            .trait_defs
            .get(trait_name)
            .map(|td| td.functions.clone());
        if let Some(functions) = trait_fns {
            for d in &functions {
                if d.name == lookup {
                    // 2026-08-22 (Phase 5b): a FIRST parameter of type `Self`
                    // receives the object implicitly — the method syntax IS
                    // the receiver thread. Validate the remaining args.
                    let takes_self = d
                        .parameters
                        .first()
                        .map(|(_, ty)| matches!(ty, Type::Custom(n) if n == "Self"))
                        .unwrap_or(false);
                    let value_params: &[(String, Type)] = if takes_self {
                        &d.parameters[1..]
                    } else {
                        &d.parameters[..]
                    };
                    let total_args = args.len();
                    if total_args != value_params.len() {
                        return Err(TypeError::InvalidOperation {
                            operation: format!(
                                "method call '.{}()' on dyn {} — {} arg(s), trait declares {}",
                                name,
                                trait_name,
                                total_args,
                                value_params.len()
                            ),
                            type_name: format!("dyn {}", trait_name),
                        });
                    }
                    for (i, a) in args.iter().enumerate() {
                        let aty = infer_type_only(a, ctx)?;
                        let pty = &value_params[i].1;
                        if !types_compatible(pty, &aty, ctx)
                            && aty != *pty
                            && !float_variant_admissible(pty, &aty, a, ctx)
                        {
                            return Err(TypeError::TypeMismatch {
                                expected: format!("{}", pty),
                                found: format!("{}", aty),
                                context: format!(
                                    "argument of '.{}()' via dyn {}",
                                    name, trait_name
                                ),
                            });
                        }
                    }
                    return Ok(d
                        .output_type
                        .as_ref()
                        .and_then(|ot| ot.all_types().into_iter().next())
                        .unwrap_or(Type::void()));
                }
            }
        }
        return Err(TypeError::InvalidOperation {
            operation: format!("method call '.{}()' on dyn {}", name, trait_name),
            type_name: format!("trait '{}' declares no function '{}'", trait_name, lookup),
        });
    }
    let type_name = match receiver {
        Type::Custom(n) => n.as_str(),
        Type::Applied(n, _) => n.as_str(),
        _ => {
            return Err(TypeError::InvalidOperation {
                operation: format!("method call '.{}()'", name),
                type_name: format!("receiver type '{}' has no methods", receiver),
            });
        }
    };
    let member = match declared_member(ctx, type_name, name).cloned() {
        Some(m) => m,
        // 2026-08-14 (UOL §6b.2): UFCS fallback — `a.OpName#(b)` → `OpName#(a, b)`
        // (generative op or registered intrinsic), or `a.f(b)` → `f(a, b)` for a
        // plain top-level function.
        None => {
            let mut all = vec![(*recv).clone()];
            all.extend(args.iter().cloned());
            if name.ends_with('#') {
                // 2026-08-14 (UOL §6b): keep the `#` — `a.Add#(b)` resolves via
                // the intrinsic signature / generative op identity, never a
                // bare top-level function.
                return infer_call(name, &all, ctx);
            }
            if ctx.fn_return_types.contains_key(name) {
                return infer_call(name, &all, ctx);
            }
            // 2026-10-13 (static trait-constrained generics, SPEC §8.6, S3):
            // the method-call form of a trait method — including a trait
            // DEFAULT — on a concrete conforming receiver: `tally.bump_twice(5)`.
            // The receiver IS the `Self` argument; the written args are the
            // value parameters after it.
            if let Some(resolved) = resolve_conforming_trait_call(name, receiver, args, ctx)? {
                return Ok(resolved);
            }
            return Err(TypeError::InvalidOperation {
                operation: format!("method call '.{}()'", name),
                type_name: format!("type '{}' has no member '{}'", type_name, name),
            });
        }
    };
    let (params, param_offset, subst) =
        member_signature(ctx, (receiver, type_name), name, &member, args.len())?;
    let out = member_output(&member);
    check_member_arguments(ctx, name, args, &params[param_offset..], &subst)?;
    // 2026-08-17 (Error# usage-gate): invoking a member whose body reaches an
    // Error# fails the compile with the message.
    promote_member_error(ctx, &format!("{}.{}", type_name, member_name(&member)))?;
    if let Some(calls) = ctx.checked_calls
        && matches!(member, TopLevel::Definition(_) | TopLevel::Transaction(_))
    {
        calls.borrow_mut().record(
            site,
            crate::hir::ids::Dispatch::Member {
                owner: type_name.to_owned(),
                params,
                offset: param_offset,
            },
        );
    }
    Ok(out
        .map(|t| substitute_type(&t, &subst))
        .unwrap_or(Type::void()))
}

/// 2026-08-17 (Error# usage-gate): a member whose body reaches an `Error#`
/// PROMOTES its pending compile error to a hard error when the member is
/// actually invoked — a reachable Error# means the program does not compile.
/// A member never called keeps its pending error un-promoted (declaring a
/// sealed collection's error-ops compiles).
fn promote_member_error(ctx: &mut TypecheckContext, member_name: &str) -> Result<(), TypeError> {
    let mut store = ctx.universe.pending_member_errors.lock().unwrap();
    if let Some(msgs) = store.remove(member_name) {
        if let Some(msg) = msgs.first() {
            drop(store);
            return Err(TypeError::InvalidOperation {
                operation: format!("use of '{}'", member_name),
                type_name: msg.clone(),
            });
        }
    }
    Ok(())
}

fn member_name(m: &TopLevel) -> String {
    match m {
        TopLevel::Transaction(t) => t.name.clone(),
        TopLevel::Definition(d) => d.name.clone(),
        TopLevel::TypeDefOperator(d) => d.name.clone(),
        _ => String::new(),
    }
}

/// 2026-08-12 (Iterable protocol, op-as-member): find an operator member
/// (`op Name(...) { … }`) on a type by its operator name. The operator IS the
/// member — no binding RHS, no bare member-name indirection (SPEC §15.2).
/// 2026-08-14 (UOL §6b.1): the disclosed operation identities — the intrinsic
/// forms (`OpName#`) of every operation. Mirrors `operation_identities` in
/// `src/vocab.rs` and `is_operation_identity` in `src/backend/llvm/intrinsics.rs`;
/// kept in lockstep with both.
fn is_operation_identity(name: &str) -> bool {
    matches!(
        name,
        "Add"
            | "Sub"
            | "Mul"
            | "Div"
            | "Rem"
            | "Neg"
            | "Abs"
            | "Eq"
            | "Neq"
            | "Lt"
            | "Le"
            | "Gt"
            | "Ge"
            | "And"
            | "Or"
            | "Not"
            | "BitAnd"
            | "BitOr"
            | "BitXor"
            | "BitNot"
            | "Shl"
            | "Shr"
            | "At"
            | "Slice"
            | "InsertAt"
            | "ExtractFrom"
            | "CopyFrom"
            | "Append"
            | "Prepend"
            | "Count"
            | "Iter"
            | "Step"
            | "IsEnd"
            | "Current"
    )
}

/// 2026-08-14 (UOL §6b.2): a generative `OpName#(recv, args…)` call — the
/// receiver type must declare the op member (`op At`, `op Count`, …); the
/// return type is the op member's output substituted with the concrete
/// generic args. `Some(ty)` when the op is declared; `Ok(None)` when the
/// receiver is a `String` and the op is `Count` (its element count is the
/// `CharCount#` scan, `Native("Int")`); `Err` when the op is undeclared.
fn infer_generative_op_call(
    op_name: &str,
    args: &[Expr],
    ctx: &mut TypecheckContext,
) -> Result<Option<Type>, TypeError> {
    let recv = args.first();
    let Some(recv) = recv else {
        return Ok(None);
    };
    let recv_ty = infer_type_only(recv, ctx)?;
    // A `String` operand has no `op Count` — its element count is the char
    // scan (CharCount#), so `Count#` on it is Int.
    if op_name == "Count" && ctx.operand_implements_protocol(&recv_ty, "String") {
        return Ok(Some(Type::int()));
    }
    let base = match &recv_ty {
        Type::Custom(n) => n.clone(),
        Type::Applied(n, _) => n.clone(),
        _ => {
            return Err(TypeError::InvalidOperation {
                operation: format!("call to '{}#',", op_name),
                type_name: format!("receiver type '{}' has no operator members", recv_ty),
            });
        }
    };
    let members = ctx.type_members.get(&base).cloned().unwrap_or_default();
    let member = operator_member(&members, op_name).ok_or_else(|| TypeError::InvalidOperation {
        operation: format!("call to '{}#',", op_name),
        type_name: format!(
            "`{}#` requires the receiver type '{}' to declare `op {}`",
            op_name, recv_ty, op_name
        ),
    })?;
    // Infer the return from the op member's output, substituted with the
    // receiver's concrete generic args (same evidence as resolve_element_type).
    let args_of_recv = match &recv_ty {
        Type::Applied(_, a) => a.clone(),
        _ => Vec::new(),
    };
    let params = ctx.type_params.get(&base).cloned().unwrap_or_default();
    let subst: std::collections::HashMap<String, Type> =
        params.into_iter().zip(args_of_recv).collect();
    let ret = member
        .output_type
        .as_ref()
        .and_then(|o| o.all_types().into_iter().next())
        .map(|t| substitute_type(&t, &subst))
        .unwrap_or_else(Type::void);
    // 2026-08-17 (Error# usage-gate): `OpName#(recv, …)` invokes the op
    // member — promote its pending compile error (keyed `{type}.{member}`).
    promote_member_error(ctx, &format!("{}.{}", base, member.name))?;
    Ok(Some(ret))
}

fn operator_member<'a>(members: &'a [TopLevel], op: &str) -> Option<&'a Definition> {
    members.iter().find_map(|m| match m {
        TopLevel::TypeDefOperator(d) if d.name == op => Some(d),
        _ => None,
    })
}

/// 2026-08-18 (Phase D, PiggyBank): resolve `op {op}` on a value's type and
/// PROMOTE its pending compile error. Sealed ops (`op At` on a PiggyBank) that
/// are consulted through SYNTAX — indexing (`piggy[0]` → At), foreach
/// (`foreach x in piggy` → At/Iter) — must fail like an explicit `At#()` call.
fn promote_op_member_error(
    ctx: &mut TypecheckContext,
    ty: &Type,
    op: &str,
) -> Result<(), TypeError> {
    let base = match ty {
        Type::Custom(n) => n.clone(),
        Type::Applied(n, _) => n.clone(),
        _ => return Ok(()),
    };
    let members = ctx.type_members.get(&base).cloned().unwrap_or_default();
    if let Some(m) = operator_member(&members, op) {
        promote_member_error(ctx, &format!("{}.{}", base, m.name))?;
    }
    Ok(())
}

/// 2026-08-18 (Phase D, PiggyBank): the arrow's value-side op priority —
/// `dest <- src` (read/copy, non-destructive) prefers `CopyFrom`, `dest ~<- src`
/// (destructive) prefers `ExtractFrom`, with the other as the fallback.
fn extract_op_order(consume: bool) -> (&'static str, &'static str) {
    if consume {
        ("ExtractFrom", "CopyFrom")
    } else {
        ("CopyFrom", "ExtractFrom")
    }
}

/// 2026-08-14 (boundary plan, SPEC §17.2): the ELEMENT type of an iterable
/// receiver, single-source proof form. `Some(ty)` only for genuine iterables:
/// a `String` operand → `Char` (frozen protocol fact), a Tier-2/1 type → the
/// read op's return substituted with the concrete generic args, a vector → the
/// inner type. `None` for everything else — a non-iterable `::Element` is a
/// compile error, never a silent Int. This is the SAME evidence `foreach_item_type`
/// reads for the foreach binding, so `::Element` and `foreach` cannot drift.
fn resolve_element_type(ctx: &TypecheckContext, ty: &Type) -> Option<Type> {
    if ctx.operand_implements_protocol(ty, "String") {
        return Some(Type::Custom("Char".to_string()));
    }
    let (base, args) = match ty {
        Type::Custom(n) => (n.clone(), Vec::new()),
        Type::Applied(n, a) => (n.clone(), a.clone()),
        Type::Vector(inner, _) => return Some((**inner).clone()),
        _ => return None,
    };
    let members = ctx.type_members.get(&base).cloned().unwrap_or_default();
    let read = operator_member(&members, "At").or_else(|| operator_member(&members, "Current"));
    let read = read?;
    let raw = read.output_type.as_ref()?.all_types().into_iter().next()?;
    let params = ctx.type_params.get(&base).cloned().unwrap_or_default();
    let subst: std::collections::HashMap<String, Type> = params.into_iter().zip(args).collect();
    Some(substitute_type(&raw, &subst))
}

/// 2026-08-12 (Iterable protocol, Tier 2): the ELEMENT type of a `foreach`
/// iterable — the type's `op At` op-as-member return, substituted with the
/// concrete generic args (`List<String>` At → `T` → `String`). Falls back to
/// the inner type for vectors and Int for scalars/ranges — structural, never
/// a collection name. 2026-08-14 (String unification): a `String` protocol
/// operand is `Iterable<Char>` — Char is the observed element type (SPEC
/// §17.2), a frozen protocol fact, never a name match.
fn foreach_item_type(ctx: &TypecheckContext, list_ty: &Type) -> Type {
    let (base, args) = match list_ty {
        Type::Custom(n) => (n.clone(), Vec::new()),
        Type::Applied(n, a) => (n.clone(), a.clone()),
        Type::Vector(inner, _) => return (**inner).clone(),
        _ => return Type::int(),
    };
    if ctx.operand_implements_protocol(list_ty, "String") {
        return Type::Custom("Char".to_string());
    }
    let members = ctx.type_members.get(&base).cloned().unwrap_or_default();
    // Tier 2 first (op At), then Tier 1 (op Current) — the element type is the
    // read op's return with the concrete args substituted.
    let read = operator_member(&members, "At").or_else(|| operator_member(&members, "Current"));
    if let Some(read) = read {
        if let Some(raw) = read
            .output_type
            .as_ref()
            .and_then(|o| o.all_types().into_iter().next())
        {
            let params = ctx.type_params.get(&base).cloned().unwrap_or_default();
            let subst: std::collections::HashMap<String, Type> =
                params.into_iter().zip(args).collect();
            return substitute_type(&raw, &subst);
        }
    }
    Type::int()
}

fn member_params(m: &TopLevel) -> Vec<Type> {
    match m {
        TopLevel::Transaction(t) => t.parameters.iter().map(|(_, ty)| ty.clone()).collect(),
        TopLevel::Definition(d) => d.parameters.iter().map(|(_, ty)| ty.clone()).collect(),
        TopLevel::TypeDefOperator(d) => d.parameters.iter().map(|(_, ty)| ty.clone()).collect(),
        _ => Vec::new(),
    }
}

/// 2026-10-16 (net stack L2): does a member's first parameter name the
/// explicit receiver — i.e. is its type the same obj the method is being
/// called on? Explicit-receiver members (`defn put_u8(sink: ByteBuf, …)`)
/// write the receiver as parameter 0; implicit-receiver members
/// (`txn push(val)`) do not. The method-call (dot) form skips an explicit
/// receiver when lining written args up with parameters. Matches both the
/// bare obj name (`ByteBuf`) and an applied generic head (`Stack<T>` written
/// as `Stack`); the generic type args are checked separately by `subst`.
pub(crate) fn first_param_is_receiver(param_ty: &Type, type_name: &str) -> bool {
    match param_ty {
        Type::Custom(n) => n == type_name || n == "Self",
        Type::Applied(n, _) => n == type_name,
        _ => false,
    }
}

/// 2026-10-16 (net stack L2): decide how many leading parameters of a dot-called
/// obj member are the explicit receiver, and check the call's arity.
///
/// An obj member is written in EITHER receiver style, and `x.m(args)` must
/// dispatch to both:
///   - implicit receiver — `txn push(val: Int)`: the obj's fields are in scope,
///     there is NO receiver parameter, so the written args match from index 0;
///   - explicit receiver — `defn put_u8(sink: ByteBuf, val: Int)` (the
///     `ByteSink`/bytes.bv style): parameter 0 IS the receiver, so the written
///     args match from index 1.
/// Returns the offset (0 or 1) to skip before matching `supplied` args against
/// the parameters.
///
/// 2026-10-18 (review fix): the arity DISAMBIGUATES, it never gates. The two
/// readings ask for counts that differ by exactly one (`supplied ==
/// params.len()` fits the implicit reading; `supplied + 1 == params.len()`
/// fits the explicit reading), so at most one reading can ever fit the
/// written-argument count — the explicit-receiver skip is taken only when it
/// is the fitting reading. Forcing offset 1 whenever the first parameter
/// merely LOOKED like a receiver (the 2026-10-16 shape rule) made an implicit
/// member with a same-type first parameter (`defn merge(other: Buf, x: Int)`
/// called `b.merge(c, 5)`) uncallable via dot: the count fit the implicit
/// reading, the type shape forced the explicit one, and the arity gate
/// rejected a correct call. The count decides; the shape only marks which
/// reading is admissible.
///
/// Residual (honest, documented): a WRONG-arity call to an explicit-receiver
/// member whose extra args happen to be Int-typed falls to the implicit
/// reading and surfaces a per-argument type mismatch rather than a crisp
/// arity error (`b.put_u8(2, 3)` → "expected Buf, found Int at argument 0").
/// The message points at a real type error, just not the best one; refining
/// it needs a dual-reading diagnostic shared with the `Type::Dyn` branch and
/// is tracked as a typechecker-cleanup follow-up, not this fix.
///
/// Before 2026-10-16, `buf.put_u8(2)` matched `2:Int` against `params[0]`
/// (the `sink: ByteBuf` receiver) and reported a spurious "expected ByteBuf,
/// found Int".
pub(crate) fn member_receiver_offset(
    params: &[Type],
    type_name: &str,
    name: &str,
    supplied: usize,
) -> Result<usize, TypeError> {
    let has_receiver = params
        .first()
        .map(|p| first_param_is_receiver(p, type_name))
        .unwrap_or(false);
    let offset = if has_receiver && supplied + 1 == params.len() {
        1
    } else {
        0
    };
    let expected = params.len() - offset;
    if supplied != expected {
        return Err(TypeError::InvalidOperation {
            operation: format!(
                "method call '.{}()' on {} — {} arg(s), member takes {}",
                name, type_name, supplied, expected
            ),
            type_name: type_name.to_string(),
        });
    }
    Ok(offset)
}

fn member_output(m: &TopLevel) -> Option<Type> {
    match m {
        TopLevel::Transaction(t) => t
            .output_type
            .as_ref()
            .and_then(|o| o.all_types().into_iter().next()),
        TopLevel::Definition(d) => d
            .output_type
            .as_ref()
            .and_then(|o| o.all_types().into_iter().next()),
        TopLevel::TypeDefOperator(d) => d
            .output_type
            .as_ref()
            .and_then(|o| o.all_types().into_iter().next()),
        _ => None,
    }
}

/// 2026-08-01 (Phase 4): the compiler-known stream symbols. `#StdOut <- value`
/// and `#StdErr <- value` are stream WRITES (lowered to the print family);
/// `#StdIn` is a stream handle value (the trg read composition).
fn is_stream_symbol(name: &str) -> bool {
    matches!(name, "#StdOut" | "#StdErr" | "#StdIn")
}

/// 2026-08-14 (generic `defn f<T>` dispatch): infer the concrete type args of
/// a generic defn from its call-site arguments. Each parameter type is
/// unified against the corresponding argument type, binding the defn's type
/// params (`List<T>` vs `List<Int>` → `T = Int`). Returns the concrete types
/// in the defn's declared param order, or `Ok(None)` if inference is
/// inconclusive (defers to the raw-type fallback). A mismatch that is NOT a
/// type-param variance is a normal type error.
fn infer_defn_type_args(
    name: &str,
    params: &[String],
    args: &[Expr],
    ctx: &mut TypecheckContext,
) -> Result<Option<Vec<Type>>, TypeError> {
    let param_tys = ctx.fn_param_types.get(name).cloned().unwrap_or_default();
    if param_tys.len() != args.len() {
        return Ok(None);
    }
    let mut bindings: std::collections::HashMap<String, Option<Type>> =
        params.iter().map(|p| (p.clone(), None)).collect();
    for (i, arg) in args.iter().enumerate() {
        let arg_ty = infer_type_only(arg, ctx)?;
        let param_ty = &param_tys[i];
        if !unify_defn_type(param_ty, &arg_ty, &mut bindings) {
            return Err(TypeError::TypeMismatch {
                expected: format!("{}", param_ty),
                found: format!("{}", arg_ty),
                context: format!("argument {} of '{}'", i, name),
            });
        }
    }
    // The inferred concrete types in the defn's declared param order. If any
    // param went unbound (not constrained by the args), try the enclosing
    // `let` annotation's expected type — a nullary generic (`new_stack<T>()`)
    // binds its param from `let s: Stack<Int> = new_stack()`.
    let mut concrete: Vec<Type> = Vec::with_capacity(params.len());
    let mut all_bound = true;
    for p in params {
        match bindings.get(p).cloned().unwrap_or(None) {
            Some(t) => concrete.push(t),
            None => {
                if let Some(expected) = &ctx.expected_call_type {
                    if let Some(ret) = ctx.fn_return_types.get(name).cloned() {
                        // Seed the expected-type bindings with the defn's
                        // params so `K`/`V` are recognized as type params.
                        let mut eb: std::collections::HashMap<String, Option<Type>> =
                            params.iter().map(|p| (p.clone(), None)).collect();
                        if unify_defn_type(&ret, expected, &mut eb) {
                            if let Some(t) = eb.get(p).cloned().unwrap_or(None) {
                                concrete.push(t);
                                continue;
                            }
                        }
                    }
                }
                all_bound = false;
                concrete.push(Type::int());
            }
        }
    }
    if all_bound {
        Ok(Some(concrete))
    } else {
        Ok(None)
    }
}

/// Unify a defn parameter type against a concrete argument type, binding the
/// defn's type params. A param that IS a type param binds to the arg; a
/// structured param (`List<T>`) recurses; a concrete-vs-concrete equality is
/// fine; anything else is a mismatch (returns false).
fn unify_defn_type(
    param: &Type,
    arg: &Type,
    bindings: &mut std::collections::HashMap<String, Option<Type>>,
) -> bool {
    // A bare type param: `T` unifies with any concrete arg type.
    if let Type::Custom(name) = param {
        if bindings.contains_key(name) {
            let existing = bindings.get(name).cloned().unwrap_or(None);
            if existing.is_none() {
                bindings.insert(name.clone(), Some(arg.clone()));
            }
            return true;
        }
    }
    match (param, arg) {
        (Type::Custom(p), Type::Custom(a)) => p == a,
        (Type::Applied(pn, p_args), Type::Applied(an, a_args)) => {
            pn == an
                && p_args.len() == a_args.len()
                && p_args
                    .iter()
                    .zip(a_args)
                    .all(|(p, a)| unify_defn_type(p, a, bindings))
        }
        (Type::Ptr(p), Type::Ptr(a)) => unify_defn_type(p, a, bindings),
        (Type::PtrConst(p), Type::PtrConst(a)) => unify_defn_type(p, a, bindings),
        (Type::Slice { element: pe, .. }, Type::Slice { element: ae, .. }) => {
            unify_defn_type(pe, ae, bindings)
        }
        (Type::Vector(p, _), Type::Vector(a, _)) => unify_defn_type(p, a, bindings),
        (Type::Tuple(p), Type::Tuple(a)) => {
            p.len() == a.len()
                && p.iter()
                    .zip(a)
                    .all(|(p, a)| unify_defn_type(p, a, bindings))
        }
        // 2026-08-14 (closure-typed generics): a function-typed param (`f: T
        // -> U`) unifies against a closure's inferred `Type::Function` — the
        // param type(s) and return type each unify, binding the generic params
        // (`T -> U` vs `(Int) -> Int` → `T = Int`, `U = Int`).
        (Type::Function(pp, pr), Type::Function(ap, ar)) => {
            pp.len() == ap.len()
                && pp
                    .iter()
                    .zip(ap)
                    .all(|(p, a)| unify_defn_type(p, a, bindings))
                && unify_defn_type(pr, ar, bindings)
        }
        _ => param == arg,
    }
}

/// Resolve a stream symbol's type — a system pointer handle (`#StdIn`), or
/// void for the write-only streams (`#StdOut`/`#StdErr` are only valid as
/// arrow targets, never read as values).
fn stream_symbol_type(name: &str) -> Option<Type> {
    match name {
        "#StdIn" => Some(Type::ptr(Type::int())),
        "#StdOut" | "#StdErr" => None,
        _ => None,
    }
}

/// 2026-08-01 (Phase 3): substitute a generic application's concrete type args
/// into a member signature's type-param references (`List<Int>` push's `T` →
/// `Int`). Leaves non-param types untouched; unsubstituted params stay as-is
/// (a bare `T`), which the arrow typecheck treats leniently.
fn substitute_type_params(ty: &Type, params: &[String], args: &[Type]) -> Type {
    match ty {
        Type::Custom(n) => params
            .iter()
            .position(|p| p == n)
            .and_then(|i| args.get(i).cloned())
            .unwrap_or_else(|| ty.clone()),
        Type::Ptr(i) => Type::Ptr(Box::new(substitute_type_params(i, params, args))),
        Type::PtrConst(i) => Type::PtrConst(Box::new(substitute_type_params(i, params, args))),
        Type::Slice { element, len } => Type::Slice {
            element: Box::new(substitute_type_params(element, params, args)),
            len: *len,
        },
        Type::Vector(i, dims) => {
            let constants: HashMap<String, i64> = params
                .iter()
                .zip(args.iter())
                .filter_map(|(name, arg)| match arg {
                    Type::Number(n) => Some((name.clone(), *n)),
                    _ => None,
                })
                .collect();
            Type::Vector(
                Box::new(substitute_type_params(i, params, args)),
                dims.iter()
                    .map(|d| substitute_dimension(d, &constants))
                    .collect(),
            )
        }
        Type::Applied(n, inner) => Type::Applied(
            n.clone(),
            inner
                .iter()
                .map(|a| substitute_type_params(a, params, args))
                .collect(),
        ),
        Type::Tuple(elems) => Type::Tuple(
            elems
                .iter()
                .map(|e| substitute_type_params(e, params, args))
                .collect(),
        ),
        Type::Union(members) => Type::Union(
            members
                .iter()
                .map(|m| substitute_type_params(m, params, args))
                .collect(),
        ),
        // 2026-08-14 (closure-typed generics): a function-typed param (`f: T
        // -> U`) substitutes its param and return types — `(T) -> U` with
        // `T=Int, U=Int` becomes `(Int) -> Int`.
        Type::Function(p_params, ret) => Type::Function(
            p_params
                .iter()
                .map(|p| substitute_type_params(p, params, args))
                .collect(),
            Box::new(substitute_type_params(ret, params, args)),
        ),
        _ => ty.clone(),
    }
}

/// 2026-10-13 (static trait-constrained generics, SPEC §8.6): extract each
/// type param's bound trait name. `<T: Counter, U>` → `[("T", Some("Counter")),
/// ("U", None)]`. A bound is a single trait reference, carried as a
/// `Type::Custom(trait_name)` on the `TypeParam`; any other bound shape (none,
/// or a non-nominal type) records `None` (unbounded for resolution purposes).
fn type_param_bounds(type_params: &[crate::ast::top::TypeParam]) -> Vec<(String, Option<String>)> {
    type_params
        .iter()
        .map(|tp| {
            let bound = match &tp.bound {
                Some(Type::Custom(trait_name)) => Some(trait_name.clone()),
                _ => None,
            };
            (tp.name.clone(), bound)
        })
        .collect()
}

fn obj_type_params(ctx: &TypecheckContext, type_name: &str) -> Vec<String> {
    ctx.type_params.get(type_name).cloned().unwrap_or_default()
}

/// 2026-07-31: Substitute a type's generic parameters. `Type::Custom("T")`
/// names matching a substitution key become the mapped concrete type.
/// 2026-10-14 (PR-15 follow-up fix): substitute type-param bindings into the
/// INLINE type annotations of a generic defn body — `let` annotations, `as T`
/// casts, `is T` tests, and typed match bindings. The S6 specialization
/// (emit_specialized_definition) substituted the params and return type but
/// not the body, so `0 as T` kept the generic cast target: the match arms
/// were judged heterogeneous, every arm value was union-boxed, and
/// `unwrap: Result<Int, Int> -> Int` returned a box handle (fs_smoke
/// trunc printed a heap pointer). To undo: revert this fn + the call in
/// emit_specialized_definition.
pub(crate) fn substitute_stmt_types(stmt: &mut Statement, subst: &HashMap<String, Type>) {
    match stmt {
        Statement::Let { ty, expr, .. } => {
            if let Some(t) = ty {
                *t = substitute_type(t, subst);
            }
            if let Some(e) = expr {
                substitute_expr_types(e, subst);
            }
        }
        Statement::Assign(l, r) => {
            substitute_expr_types(l, subst);
            substitute_expr_types(r, subst);
        }
        Statement::ArrowAssign { target, value, .. } => {
            if let Some(t) = target {
                substitute_expr_types(t, subst);
            }
            substitute_expr_types(value, subst);
        }
        Statement::Term(e) | Statement::EndProgram(e) | Statement::Rollback(e) => {
            if let Some(e) = e {
                substitute_expr_types(e, subst);
            }
        }
        Statement::Tail(e) => substitute_expr_types(e, subst),
        Statement::Check(e)
        | Statement::Gate(e)
        | Statement::Wait(e)
        | Statement::Expression(e) => {
            substitute_expr_types(e, subst);
        }
        Statement::Guarded(c, body) => {
            substitute_expr_types(c, subst);
            for s in body.iter_mut() {
                substitute_stmt_types(s, subst);
            }
        }
        Statement::Block(body)
        | Statement::SyncBlock(body)
        | Statement::Defer(body)
        | Statement::Mutex(body) => {
            for s in body.iter_mut() {
                substitute_stmt_types(s, subst);
            }
        }
        Statement::Foreach { list, body, .. } => {
            substitute_expr_types(list, subst);
            for s in body.iter_mut() {
                substitute_stmt_types(s, subst);
            }
        }
        _ => {}
    }
}

pub(crate) fn substitute_expr_types(expr: &mut Expr, subst: &HashMap<String, Type>) {
    // The special forms — the only nodes carrying INLINE types. Everything
    // else is child recursion (split keeps both fns under the complexity
    // gate; same shape as the variadic walkers' form/children split).
    match expr {
        Expr::Cast(e, ty) | Expr::IsType(e, ty) => {
            substitute_expr_types(e, subst);
            *ty = substitute_type(ty, subst);
            return;
        }
        _ => {}
    }
    substitute_expr_types_children(expr, subst)
}

fn substitute_match_arm(arm: &mut crate::ast::MatchArm, subst: &HashMap<String, Type>) {
    range_patterns::for_bounds(&mut arm.pattern, &mut |e| substitute_expr_types(e, subst));
    if let crate::ast::Pattern::TypedBinding(_, ty) = &mut arm.pattern {
        *ty = Box::new(substitute_type(ty, subst));
    }
    if let Some(g) = &mut arm.guard {
        substitute_expr_types(g, subst);
    }
    substitute_expr_types(&mut arm.body, subst);
}

fn substitute_expr_types_children(expr: &mut Expr, subst: &HashMap<String, Type>) {
    match expr {
        Expr::Call(_, args, _) => {
            for a in args.iter_mut() {
                substitute_expr_types(a, subst);
            }
        }
        Expr::BinaryOp(_, l, r) => {
            substitute_expr_types(l, subst);
            substitute_expr_types(r, subst);
        }
        Expr::UnaryOp(_, e) => substitute_expr_types(e, subst),
        Expr::Field(e, _) => substitute_expr_types(e, subst),
        Expr::MethodCall(recv, _, args, _) => {
            substitute_expr_types(recv, subst);
            for a in args.iter_mut() {
                substitute_expr_types(a, subst);
            }
        }
        Expr::Reflect(e, _, _) => substitute_expr_types(e, subst),
        Expr::Index(l, r) => {
            substitute_expr_types(l, subst);
            substitute_expr_types(r, subst);
        }
        Expr::Slice {
            array,
            start,
            end,
            stride,
        } => {
            substitute_expr_types(array, subst);
            for part in [start, end, stride].into_iter().flatten() {
                substitute_expr_types(part, subst);
            }
        }
        Expr::Range { start, end, .. } => {
            substitute_expr_types(start, subst);
            substitute_expr_types(end, subst);
        }
        Expr::Block(body) => {
            for s in body.iter_mut() {
                substitute_stmt_types(s, subst);
            }
        }
        Expr::If(c, t, e) => {
            substitute_expr_types(c, subst);
            substitute_expr_types(t, subst);
            if let Some(e) = e {
                substitute_expr_types(e, subst);
            }
        }
        Expr::Match(scrut, arms) => {
            substitute_expr_types(scrut, subst);
            for arm in arms.iter_mut() {
                substitute_match_arm(arm, subst);
            }
        }
        Expr::Tuple(items) | Expr::List(items) => {
            for e in items.iter_mut() {
                substitute_expr_types(e, subst);
            }
        }
        Expr::StructLiteral { fields, specs, .. } => {
            for (_, v) in fields.iter_mut() {
                substitute_expr_types(v, subst);
            }
            for (_, v) in specs.iter_mut() {
                substitute_expr_types(v, subst);
            }
        }
        Expr::Lambda(_, body) => substitute_expr_types(body, subst),
        Expr::Spawn { args, .. } => {
            for a in args.iter_mut() {
                substitute_expr_types(a, subst);
            }
        }
        Expr::Within(l, r) => {
            substitute_expr_types(l, subst);
            substitute_expr_types(r, subst);
        }
        Expr::DerivationBlock(_) => {}
        Expr::Deref(e) | Expr::AddrOf(e) | Expr::Consume(e) | Expr::Await(e) => {
            substitute_expr_types(e, subst)
        }
        Expr::PluginIntercept { args, receiver, .. } => {
            if let Some(r) = receiver {
                substitute_expr_types(r, subst);
            }
            for a in args.iter_mut() {
                substitute_expr_types(a, subst);
            }
        }
        _ => {}
    }
}

/// 2026-12-19 (#317): numeric type-parameter bindings usable when
/// substituting a dimension expression.
fn numeric_subst_constants(subst: &HashMap<String, Type>) -> HashMap<String, i64> {
    subst
        .iter()
        .filter_map(|(name, ty)| match ty {
            Type::Number(sz) => Some((name.clone(), *sz)),
            _ => None,
        })
        .collect()
}

/// Substitute the numeric identifiers of one dimension. Unknown names stay as
/// written so an unbound generic placeholder remains unresolved until its
/// enclosing type is instantiated.
fn substitute_dimension(
    dim: &crate::ast::Dimension,
    constants: &HashMap<String, i64>,
) -> crate::ast::Dimension {
    match dim {
        crate::ast::Dimension::Named(name, _) => match constants.get(name) {
            Some(sz) if *sz >= 0 => crate::ast::Dimension::Anonymous(*sz as usize),
            _ => dim.clone(),
        },
        crate::ast::Dimension::Expression(expr, _) => {
            if !dimension_expr_mentions(expr, constants) {
                return dim.clone();
            }
            let folded = fold_dimension_expr(expr, constants);
            match crate::analysis::gemm_shape::lit(&folded, constants) {
                Some(value) if value >= 0 => crate::ast::Dimension::Anonymous(value as usize),
                _ => crate::ast::Dimension::Expression(Box::new(folded), 0),
            }
        }
        other => other.clone(),
    }
}

fn dimension_expr_mentions(expr: &Expr, constants: &HashMap<String, i64>) -> bool {
    match expr {
        Expr::Identifier(name) => constants.contains_key(name),
        Expr::BinaryOp(_, left, right) => {
            dimension_expr_mentions(left, constants) || dimension_expr_mentions(right, constants)
        }
        Expr::UnaryOp(_, inner) => dimension_expr_mentions(inner, constants),
        Expr::Cast(inner, _) => dimension_expr_mentions(inner, constants),
        _ => false,
    }
}

fn fold_dimension_expr(expr: &Expr, constants: &HashMap<String, i64>) -> Expr {
    match expr {
        Expr::Identifier(name) => match constants.get(name) {
            Some(value) => Expr::Decimal(*value),
            None => expr.clone(),
        },
        Expr::BinaryOp(kind, left, right) => Expr::BinaryOp(
            *kind,
            Box::new(fold_dimension_expr(left, constants)),
            Box::new(fold_dimension_expr(right, constants)),
        ),
        Expr::UnaryOp(kind, inner) => {
            Expr::UnaryOp(*kind, Box::new(fold_dimension_expr(inner, constants)))
        }
        Expr::Cast(inner, ty) => {
            Expr::Cast(Box::new(fold_dimension_expr(inner, constants)), ty.clone())
        }
        other => other.clone(),
    }
}

pub(crate) fn substitute_type(ty: &Type, subst: &HashMap<String, Type>) -> Type {
    match ty {
        Type::Custom(n) => subst.get(n).cloned().unwrap_or_else(|| ty.clone()),
        Type::Applied(n, args) => {
            let new_args = args.iter().map(|a| substitute_type(a, subst)).collect();
            Type::Applied(n.clone(), new_args)
        }
        Type::Vector(inner, dims) => {
            // 2026-07-31 (A8) / 2026-12-19 (#317): a Named or expression
            // dimension whose identifiers map to numeric substitutes becomes
            // a concrete Anonymous extent (`T[N]` with N=8 → `Int[8]`,
            // `T[N * 2]` with N=4 → `Int[8]`).
            let constants = numeric_subst_constants(subst);
            Type::Vector(
                Box::new(substitute_type(inner, subst)),
                dims.iter()
                    .map(|d| substitute_dimension(d, &constants))
                    .collect(),
            )
        }
        // 2026-08-12 (slice 4, wasm32 maze): Ptr must descend — `Ptr<T>` with
        // {T: Int} → `Ptr<Int>`. The mono substitution (ensure_mono) builds
        // `ListBuffer<Int>`'s struct fields; without this, `inner.data`
        // resolved to the generic `Ptr<T>` and the wasm32 element width
        // couldn't be derived (the load stayed i64 while the member returned
        // i32).
        Type::Ptr(inner) => Type::Ptr(Box::new(substitute_type(inner, subst))),
        Type::PtrConst(inner) => Type::PtrConst(Box::new(substitute_type(inner, subst))),
        Type::Slice { element, len } => Type::Slice {
            element: Box::new(substitute_type(element, subst)),
            len: *len,
        },
        Type::Tuple(elems) => {
            Type::Tuple(elems.iter().map(|e| substitute_type(e, subst)).collect())
        }
        _ => ty.clone(),
    }
}

/// 2026-07-26: Compute byte size of a type for view-cast validation.
fn type_byte_size(ty: &Type) -> u64 {
    match ty {
        Type::Vector(inner, dims) => {
            let elem_size = type_byte_size(inner);
            let count: u64 = dims
                .iter()
                .map(|d| match d.extent() {
                    0 => 1,
                    n => n as u64,
                })
                .product();
            elem_size * count
        }
        Type::Custom(s) if s == "Int" || s == "Int64" || s == "Ptr" => 8,
        Type::Custom(s) if s == "Int32" || s == "Float" => 4,
        Type::Custom(s) if s == "Int16" => 2,
        Type::Custom(s) if s == "Byte" || s == "Bool" || s == "Int8" => 1,
        Type::Custom(s) if s == "Float64" => 8,
        Type::Ptr(_) | Type::PtrConst(_) => 8,
        Type::Slice { .. } => 16, // pointer word + i64 element count
        _ => 8,                   // default for unknown types
    }
}

#[cfg(test)]
mod member_scope_tests {
    use super::*;

    /// A member body must resolve callables the file defines — including a
    /// **void** one, which has no return-type entry to fall back on.
    ///
    /// 2026-11-17: the shared member-context builder copied every table except
    /// `defined_fns`, so a member body saw an empty callable-name set. Any call
    /// not resolved through a return type then hit the unknown-name gate with
    /// "is not defined in this program" — false, because the name is defined.
    /// In practice this broke every `obj` member calling a void imported `frgn`
    /// (`navigate(url)` in the router fixture), which was the only failing test
    /// on `main` for several commits.
    #[test]
    fn member_body_resolves_a_void_top_level_callee() {
        let src = r#"
defn ping() { term; };
obj R {
    path: String;
    txn go(url: String) [path != url][path == url] { path = url; ping(); term; };
};
"#;
        crate::library::parse_and_check("member_void_call.bv", src)
            .expect("a member body must see top-level callees, void included");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proof_constants_preserve_rounds_and_visibility() {
        let universe = TypeUniverse::new();
        let mut ctx = TypecheckContext::new(&universe);
        let id = |n: usize| Expr::Identifier(format!("c{n}"));
        for i in 0..9 {
            ctx.constant_defs
                .to_mut()
                .insert(format!("c{i}"), id(i + 1));
        }
        ctx.constant_defs
            .to_mut()
            .insert("c9".into(), Expr::Decimal(42));
        assert_eq!(fold_constants(&id(0), &ctx), id(8));
        assert_eq!(fold_constants(&id(2), &ctx), Expr::Decimal(42));
        ctx.param_names.insert("c5".into());
        ctx.local_shadows.insert("c7".into());
        let input = Expr::Tuple(vec![id(1), id(6), id(9)]);
        assert_eq!(
            fold_constants(&input, &ctx),
            Expr::Tuple(vec![id(5), id(7), Expr::Decimal(42)])
        );
        ctx.param_names.clear();
        ctx.local_shadows.clear();
        ctx.constant_defs.to_mut().insert("c2".into(), id(0));
        assert_eq!(fold_constants(&id(0), &ctx), id(2));
        ctx.constant_defs.to_mut().insert("c2".into(), id(2));
        assert_eq!(fold_constants(&id(0), &ctx), id(2));
    }

    #[test]
    fn proof_constants_follow_current_facts_and_shadowing() {
        use crate::proof_engine::callgate::Verdict;
        let universe = TypeUniverse::new();
        let mut ctx = TypecheckContext::new(&universe);
        let bound = |rhs| {
            Expr::BinaryOp(
                BinaryOpKind::Ge,
                Box::new(Expr::Identifier("x".into())),
                Box::new(rhs),
            )
        };
        let symbolic = bound(Expr::Identifier("limit".into()));
        let literal = bound(Expr::Decimal(3));
        ctx.constant_defs
            .to_mut()
            .insert("limit".into(), Expr::Decimal(3));
        ctx.known_facts.push(symbolic.clone());
        assert_eq!(prove_with_constants(&literal, &ctx), Verdict::Proven);
        ctx.local_shadows.insert("limit".into());
        assert_eq!(prove_with_constants(&literal, &ctx), Verdict::Unproven);
        ctx.known_facts = vec![literal];
        ctx.local_shadows.clear();
        assert_eq!(prove_with_constants(&symbolic, &ctx), Verdict::Proven);
        ctx.known_facts.clear();
        assert_eq!(prove_with_constants(&symbolic, &ctx), Verdict::Unproven);
    }

    #[test]
    fn integer_literal_domain_boundaries() {
        let min = Box::new(Expr::Decimal(i64::MIN));
        assert_eq!(decimal_value(&Expr::UnaryOp(UnaryOpKind::Neg, min)), None);
        assert!(value_fits_width(i64::MAX, 63, true));
        assert!(!value_fits_width(-1, 63, true));
        assert!(!value_fits_width(i64::MAX, 63, false));
        assert!(value_fits_width(i64::MIN, 64, false));
    }

    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }
    // ─── Contract inference (issue #213) ───────────────────────────────────
    //
    // Contracts were only ELABORATED, never INFERRED. An ill-typed contract
    // body therefore passed the typechecker and reached codegen, where the Len
    // reflection catch-all `panic!`ed. These two tests pin the diagnostic that
    // replaces the panic, and the fact that valid contracts still pass.

    /// A contract's `::Target` is type-checked: `::Length` on an `Int`-typed
    /// receiver is a diagnostic, never a codegen panic (issue #213).
    #[test]
    fn reflect_target_in_contract_is_type_checked() {
        let err = check("defn g(x: Int) [x >= 0][x::Length >= 0] -> Int { term x; };")
            .expect_err("`::Length` on Int must be rejected in a postcondition");
        let rendered = format!("{err:?}");
        assert!(
            rendered.contains("Length"),
            "the diagnostic must name the offending target; got {rendered}"
        );
        assert!(
            rendered.contains("Int"),
            "the diagnostic must name the receiver type; got {rendered}"
        );
    }

    /// A contract that names an undeclared identifier is rejected (the same
    /// gap: nothing inferred contract expressions, so typos were silent).
    #[test]
    fn contract_undeclared_name_is_rejected() {
        let err = check("defn h(x: Int) [true][zzz >= 0] -> Int { term x; };")
            .expect_err("an undeclared contract name must be rejected");
        assert!(
            format!("{err:?}").contains("zzz"),
            "the diagnostic must name the undeclared identifier"
        );
    }

    #[test]
    fn contract_precondition_still_checked_with_literal_post() {
        let errors = check("defn h(x: Int) [missing >= 0][true] -> Int { term x; };")
            .expect_err("a literal postcondition cannot excuse an unresolved precondition");
        assert!(format!("{errors:?}").contains("missing"));
    }

    /// The contract-scope extensions the inference needs stay legal: `term` in
    /// either bracket, the `result` alias, and implicit size parameters.
    #[test]
    fn contract_scope_allows_term_result_and_size_params() {
        check("defn t1(x: Int) [term == 0 || term != 0][x >= 0] -> Int { term x; };")
            .expect("`term` is legal in the precondition");
        check("defn t2(x: Int) [x >= 0][result == x] -> Int { term x; };")
            .expect("`result` aliases the returned value");
        check("txn array_map2<T, U>(arr: Vector<T, N>, dst: Vector<U, N>, i: Int) [i < N][i == N] -> Vector<U, N> { term dst; };")
            .expect("implicit size parameter `N` is in contract scope");
    }

    // ─── checkfree: the subscript-bounds obligation (SPEC §15.4a) ──────────
    //
    // Guard-based discharge. Every subscript must be proven from the facts
    // that dominate it (F1 upper bound + F2 lower bound). Rejection is the
    // default — a test that ACCEPTS is only meaningful next to one that
    // REJECTS on the same shape, so the pairs below are deliberate.

    /// checkfree tests go through `library::parse_and_check`, NOT the local
    /// `check`: a `List<Int>` receiver needs the stdlib universe (`op Count`)
    /// registered, and a test that could not even name the type would fail for
    /// a reason unrelated to the obligation. `std/collections.bv` is imported
    /// explicitly so the test does not depend on ambient stdlib loading.
    fn checkfree_result(src: &str) -> Result<(), String> {
        let with_stdlib = format!("import \"std/collections.bv\";\n{src}");
        crate::library::parse_and_check("checkfree_test.bv", &with_stdlib).map(|_| ())
    }

    /// Panic with the ACTUAL diagnostics when a program must type-check.
    fn must_pass(src: &str) {
        if let Err(why) = checkfree_result(src) {
            panic!("expected this to type-check, got:\n{why}\n--- source ---\n{src}");
        }
    }

    fn checkfree_msg(src: &str) -> String {
        checkfree_result(src).expect_err("checkfree must reject this program")
    }

    #[test]
    fn checkfree_accepts_guarded_subscript() {
        let src = r#"
checkfree defn peek(xs: List<Int>, i: Int) -> Int {
    when 0 <= i {
        when i < xs.Count#() {
            term xs[i];
        };
    };
    term 0;
};
"#;
        must_pass(src);
    }

    #[test]
    fn checkfree_accepts_offset_index_guard() {
        // The reason the obligation delegates to the prover: `i > 0` plus
        // `i <= xs.Count#()` proves BOTH halves of `xs[i - 1]` (the prover
        // combines them into `i - 1 < n` and `i - 1 >= 0`). A structural
        // matcher on the index expression can never see this, because no fact
        // names `i - 1`.
        let src = r#"
checkfree defn peek(xs: List<Int>, i: Int) -> Int {
    when i > 0 {
        when i <= xs.Count#() {
            term xs[i - 1];
        };
    };
    term 0;
};
"#;
        must_pass(src);
    }

    #[test]
    fn checkfree_rejects_offset_mismatched_collection() {
        // The offset must not smuggle a collection mismatch past the prover:
        // the guard bounds `i` against ys, the subscript reads xs.
        let src = r#"
checkfree defn peek(xs: List<Int>, ys: List<Int>, i: Int) -> Int {
    when i > 0 {
        when i <= ys.Count#() {
            term xs[i - 1];
        };
    };
    term 0;
};
"#;
        let msg = checkfree_msg(src);
        assert!(
            msg.contains("xs.Count#()"),
            "a guard on ys says nothing about xs, offset or not: {msg}"
        );
    }

    #[test]
    fn checkfree_rejects_inclusive_upper_guard() {
        // THE off-by-one guard: `i <= xs.Count#()` permits `i == Count#()`,
        // which is one past the last element. The prover must NOT turn an
        // inclusive upper bound into an exclusive one — if it did, `checkfree`
        // would certify an out-of-bounds read, which is worse than no
        // obligation at all.
        let src = r#"
checkfree defn peek(xs: List<Int>, i: Int) -> Int {
    when 0 <= i {
        when i <= xs.Count#() {
            term xs[i];
        };
    };
    term 0;
};
"#;
        let msg = checkfree_msg(src);
        assert!(
            msg.contains("xs.Count#()"),
            "an inclusive upper bound is not an exclusive one: {msg}"
        );
    }

    #[test]
    fn checkfree_accepts_count_minus_one_spelling() {
        // `i <= Count#() - 1` and `Count#() > i` are the other two ways to say
        // the same upper bound. They used to be enumerated by hand; now the
        // prover derives them from the same goals.
        let last_index = r#"
checkfree defn peek(xs: List<Int>, i: Int) -> Int {
    when 0 <= i {
        when i <= xs.Count#() - 1 {
            term xs[i];
        };
    };
    term 0;
};
"#;
        must_pass(last_index);
        let mirrored = r#"
checkfree defn peek(xs: List<Int>, i: Int) -> Int {
    when 0 <= i {
        when xs.Count#() > i {
            term xs[i];
        };
    };
    term 0;
};
"#;
        must_pass(mirrored);
    }

    #[test]
    fn checkfree_accepts_call_spelling_of_count() {
        // `Count#(xs)` and `xs.Count#()` are DISTINCT symbols to the prover,
        // so a guard in one spelling must still discharge a subscript whose
        // count goal is built in the other.
        let src = r#"
checkfree defn peek(xs: List<Int>, i: Int) -> Int {
    when 0 <= i {
        when i < Count#(xs) {
            term xs[i];
        };
    };
    term 0;
};
"#;
        must_pass(src);
    }

    #[test]
    fn checkfree_rejects_unbounded_subscript() {
        let src = r#"
checkfree defn peek(xs: List<Int>, i: Int) -> Int {
    term xs[i];
};
"#;
        assert!(
            checkfree_result(src).is_err(),
            "an unguarded subscript carries no proof and must be rejected"
        );
    }

    #[test]
    fn checkfree_rejects_mismatched_collection_guard() {
        let src = r#"
checkfree defn peek(xs: List<Int>, ys: List<Int>, i: Int) -> Int {
    when 0 <= i {
        when i < ys.Count#() {
            term xs[i];
        };
    };
    term 0;
};
"#;
        let msg = checkfree_msg(src);
        assert!(
            msg.contains("xs.Count#()"),
            "the guard bounds i against ys, so it says nothing about xs: {msg}"
        );
    }

    #[test]
    fn checkfree_rejects_missing_lower_bound() {
        // F2 must do real work: an upper bound ALONE is not a proof, because a
        // negative index is still possible. Without this test the obligation
        // would silently degenerate into "check the upper end only".
        let src = r#"
checkfree defn peek(xs: List<Int>, i: Int) -> Int {
    when i < xs.Count#() {
        term xs[i];
    };
    term 0;
};
"#;
        let msg = checkfree_msg(src);
        assert!(
            msg.contains("0 <= i"),
            "an upper bound alone leaves the negative half unproven: {msg}"
        );
    }

    #[test]
    fn checkfree_rejects_lower_bound_only_guard() {
        let src = r#"
checkfree defn prev(xs: List<Int>, i: Int) -> Int {
    when i > 0 {
        term xs[i - 1];
    };
    term 0;
};
"#;
        let msg = checkfree_msg(src);
        assert!(
            msg.contains("i - 1") || msg.contains("(i - 1)"),
            "`i > 0` says nothing about the upper end of `i - 1`: {msg}"
        );
    }

    #[test]
    fn checkfree_rejects_guard_out_of_scope() {
        let src = r#"
checkfree defn peek(xs: List<Int>, i: Int) -> Int {
    when 0 <= i {
        when i < xs.Count#() {
            let n: Int = i;
        };
    };
    term xs[i];
};
"#;
        assert!(
            checkfree_result(src).is_err(),
            "a guard's facts must not leak past its block"
        );
    }

    #[test]
    fn checkfree_rejects_fact_from_nonterminating_guard() {
        // Scoping has a second half that is easy to get wrong in the SAFE
        // direction: a guard whose body does NOT always terminate establishes
        // nothing for the statements after it. Only the negation of a
        // TERMINATING guard survives the block.
        // The negation must be usable, so the trap is a guard whose NEGATION
        // would prove the missing half: `when !(0 <= i) { }` followed by a
        // subscript. Semantically, control reaches the subscript either
        // because the guard was false (0 <= i — a proof) OR because the guard
        // was true and the body simply finished (no proof at all). The second
        // possibility is why the fact must NOT be recorded, and why a plain
        // "guard does not leak" test cannot see the mistake: leaking it here
        // would silently satisfy F2.
        let src = r#"
checkfree defn pick(xs: List<Int>, i: Int) -> Int {
    when !(0 <= i) {
    };
    when i < xs.Count#() {
        term xs[i];
    };
    term -1;
};
"#;
        assert!(
            checkfree_result(src).is_err(),
            "a NON-terminating guard establishes no fact for its successor, even \
             when its negation would prove the missing half"
        );
    }

    #[test]
    fn checkfree_accepts_fallthrough_negation() {
        // The mirror of the test above: a guard whose body ALWAYS terminates
        // leaves its negation as a fact for the successor, so
        // `when !(i < n) { term }` really does establish `i < n`.
        let src = r#"
checkfree defn pick(xs: List<Int>, i: Int) -> Int {
    when 0 <= i {
        when !(i < xs.Count#()) {
            term -1;
        };
        term xs[i];
    };
    term -2;
};
"#;
        must_pass(src);
    }

    #[test]
    fn checkfree_index_type_supplies_lower_bound() {
        // An IndexIn index supplies F2 (0..=count) — but NOT F1, so the upper
        // guard is still owed. That is the §15.4a correction in one test.
        let missing_upper = r#"
checkfree defn take(xs: List<Int>) -> Int {
    let n: u32 in xs = xs.Count#();
    term xs[n];
};
"#;
        assert!(
            checkfree_result(missing_upper).is_err(),
            "an index type must not license a subscript on its own"
        );
        let with_upper = r#"
checkfree defn take(xs: List<Int>) -> Int {
    let n: u32 in xs = xs.Count#();
    when n < xs.Count#() {
        term xs[n];
    };
    term 0;
};
"#;
        must_pass(with_upper);
    }

    #[test]
    fn checkfree_rejects_literal_on_dynamic_coll() {
        let src = r#"
checkfree defn head(xs: List<Int>) -> Int {
    term xs[0];
};
"#;
        assert!(
            checkfree_result(src).is_err(),
            "a literal into a DYNAMIC collection proves nothing — its length \
             is not statically known"
        );
    }

    #[test]
    fn checkfree_accepts_vector_literal() {
        let src = r#"
checkfree defn lane(v: Int[4]) -> Int {
    term v[3];
};
"#;
        must_pass(src);
        let out_of_range = r#"
checkfree defn lane(v: Int[4]) -> Int {
    term v[4];
};
"#;
        assert!(
            checkfree_result(out_of_range).is_err(),
            "a literal at the fixed length is out of bounds"
        );
    }

    #[test]
    fn checkfree_sees_nested_subscripts() {
        // The subscript sits inside a call argument — a hand-rolled walker
        // that visited only statement roots would miss it and pass unsoundly.
        let src = r#"
defn id(x: Int) -> Int { term x; };

checkfree defn peek(xs: List<Int>, i: Int) -> Int {
    term id(xs[i]);
};
"#;
        assert!(
            checkfree_result(src).is_err(),
            "a subscript nested in a call argument must still be proven"
        );
    }

    #[test]
    fn checkfree_is_opt_in() {
        let src = r#"
defn peek(xs: List<Int>, i: Int) -> Int {
    term xs[i];
};
"#;
        must_pass(src);
    }

    #[test]
    fn duplicate_consts_are_rejected() {
        let result = check("const X: Int = 5;\nconst X: Int = 7;\n");
        assert!(result.is_err(), "conflicting duplicate consts must error");
    }

    #[test]
    fn identical_duplicate_consts_are_rejected_too() {
        let result = check("const X: Int = 5;\nconst X: Int = 5;\n");
        assert!(
            result.is_err(),
            "an identical redeclaration is still a second declaration (SPEC §7.2)"
        );
    }

    fn checked_items(src: &str) -> Vec<TopLevel> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe).expect("program checks");
        items
    }

    // ── 2026-10-16 (tails plan §2): tail typecheck ─────────────────────────

    // ── 2026-10-20 (contract tiers, ruling ii): check = static-only ───────

    /// Install the deny stage for one test via the THREAD-LOCAL override;
    /// cleared on drop. The global policy is process-wide and tests run in
    /// parallel — a global deny window leaked into the conformance sweep
    /// (2026-10-20). The thread-local seam keeps the window to this thread.
    struct DenyGate;
    impl DenyGate {
        fn install() -> Self {
            crate::config_tuning::install_thread_local_contract_gate_policy(Some(
                crate::config_tuning::ContractGatePolicy::Deny,
            ));
            DenyGate
        }
    }
    impl Drop for DenyGate {
        fn drop(&mut self) {
            crate::config_tuning::install_thread_local_contract_gate_policy(None);
        }
    }

    /// A proven check passes under `deny` and its fact discharges a
    /// downstream contracted call.
    #[test]
    fn check_proven_discharges_downstream() {
        let _deny = DenyGate::install();
        check(
            "defn pos(x: Int) -> Int [x > 0] { term x; };\n\
             defn f() -> Int { let n: Int = 7; check n > 0; term pos(n); };",
        )
        .expect("proven check discharges the downstream contract");
    }

    /// 2026-10-26: a terminating guard in one match arm must not leak its
    /// fall-through fact into a sibling arm. Before the fix, the first arm's
    /// `when b { term ... }` established `!b`, and the false arm's `check b`
    /// was reported REFUTED instead of simply unproven.
    #[test]
    fn match_arm_facts_do_not_leak_between_siblings() {
        let _deny = DenyGate::install();
        let errs = check(
            "defn f(b: Bool) -> Int {\n\
             match b {\n\
                 true => { when b { term 1; }; term 2; },\n\
                 false => { check b; term 3; },\n\
             }\n\
             };",
        )
        .expect_err("the false arm cannot prove b");
        assert!(
            errs.iter()
                .any(|e| format!("{e:?}").contains("cannot be proven")),
            "expected unproven, not a leaked refutation: {errs:#?}"
        );
        assert!(
            !errs.iter().any(|e| format!("{e:?}").contains("REFUTED")),
            "arm fact leaked: {errs:#?}"
        );
    }

    /// A refuted check is a compile error under `deny`.
    #[test]
    fn check_refuted_is_error() {
        let _deny = DenyGate::install();
        let errs = check("defn f() -> Int { let n: Int = 5; check n < 0; term n; };")
            .expect_err("a check the facts contradict must be rejected");
        assert!(
            errs.iter().any(|e| format!("{e:?}").contains("REFUTED")),
            "names the refutation: {errs:#?}"
        );
    }

    /// An unprovable check is a compile error under `deny`.
    #[test]
    fn check_unproven_is_error() {
        let _deny = DenyGate::install();
        let errs = check("defn f(x: Int) -> Int { check x > 0; term x; };")
            .expect_err("an unprovable check must be rejected under deny");
        assert!(
            errs.iter()
                .any(|e| format!("{e:?}").contains("cannot be proven")),
            "names the fix: {errs:#?}"
        );
    }

    /// Stage C (wave-10): `endprogram` is UNCONDITIONAL (owner, 2026-11-21 —
    /// "when it's encountered, the program stops"), so a guard body ending in
    /// `endprogram` licenses `!cond` for the code after the guard in ANY body
    /// kind — node included. Same for `trap;`. The wave-8 predicate
    /// (`stmts_end_defn`) already counts both as exits; what was missing is
    /// the node path using it. A bare `term;` in a node still licenses
    /// nothing: it is a convergence checkpoint that may continue (the
    /// boundary the term design draws stays intact).
    #[test]
    fn endprogram_guard_refines_node_fallthrough() {
        let _deny = DenyGate::install();
        check(
            "defn needs(x: Int) [x >= 1][term >= 0] -> Int { term x; }; \
             node n [beginprogram][true] { \
                 let y: Int = get_env_int!(\"N\"); \
                 when y < 1 { Print#(\"stall\"); endprogram Print#(\"\"); }; \
                 Print#(needs(y) as String); \
                 endprogram Print#(\"\"); \
             };",
        )
        .expect("endprogram is unconditional, so y >= 1 holds after the guard");
    }

    /// `trap;` cannot fall through either — same refinement.
    #[test]
    fn trap_guard_refines_node_fallthrough() {
        let _deny = DenyGate::install();
        check(
            "defn needs(x: Int) [x >= 1][term >= 0] -> Int { term x; }; \
             node n [beginprogram][true] { \
                 let y: Int = get_env_int!(\"N\"); \
                 when y < 1 { trap; }; \
                 Print#(needs(y) as String); \
                 endprogram Print#(\"\"); \
             };",
        )
        .expect("trap is unconditional, so y >= 1 holds after the guard");
    }

    /// A call inside a guard branch that ALWAYS exits cannot be observed on
    /// the fall-through path, so it must not clear obj-field facts
    /// established by earlier guards (issue #151, behaviour 3).
    #[test]
    fn diverging_branch_call_preserves_facts() {
        let _deny = DenyGate::install();
        check(
            "obj Sock { fd: Int }; \
             defn stall(x: Int) -> Int { term x; }; \
             defn fill(s: Sock, b: Sock) [s.fd >= -4096 && b.fd >= -4096][true] -> Int { \
                 term 0; \
             }; \
             defn use(a: Sock, b: Sock) -> Int { \
                 when a.fd < 0 { term stall(1); }; \
                 when b.fd < 0 { term stall(2); }; \
                 term fill(a, b); \
             };",
        )
        .expect("the second guard's call must not clear the first guard's fact");
    }

    /// A guard body ending in a bare `term;` licenses its negation when the
    /// defn's postcondition is vacuous: `lower_bare_terms` folds a `true` post
    /// into an unconditional return, so the term really does exit and the code
    /// after the guard sees `!cond`.
    ///
    /// This is the natural recursive base case written the way an author writes
    /// it — no restructuring, no duplicate guard.
    #[test]
    fn guard_negation_licensed_by_unconditional_term() {
        let _deny = DenyGate::install();
        check(
            "defn loop2(n: Int) [n >= 0] -> Void { \
                 when n < 1 { term; }; \
                 loop2(n - 1); \
             };",
        )
        .expect("the bare term exits, so n >= 1 after the guard proves n - 1 >= 0");
    }

    /// Issue #150 claimed a free defn's postcondition does not project onto
    /// its call result while the identical obj-method postcondition does.
    ///
    /// It does project. This test is the counterexample, kept as a regression:
    /// a free defn returning an `obj` by value binds its field facts on the
    /// caller's `let`, exactly like the method spelling. The five shapes tried
    /// while closing the issue (isolated, cross-module, member-called-as-free,
    /// method, and the branch's own form) all prove.
    #[test]
    fn free_defn_post_projects_fields() {
        let _deny = DenyGate::install();
        check(
            "obj Buf { len: Int; cap: Int; }; \
             defn claim(sink: Buf, count: Int) \
                 [count >= 0 && sink.len + count <= sink.cap] \
                 [term.len == sink.len + count && term.cap == sink.cap] -> Buf \
             { term Buf { len: sink.len + count, cap: sink.cap }; }; \
             defn serve(buf: Buf, got: Int) [got >= 0 && buf.len + got <= buf.cap] -> Int { \
                 let ext: Buf = claim(buf, got); \
                 check ext.len == buf.len + got; \
                 term ext.len; };",
        )
        .expect("a free defn's postcondition must project onto its call result");
    }

    /// A callee postcondition becomes a fact about the `let` binding: the
    /// second call re-establishes `y >= 1` without a guard.
    #[test]
    fn call_postcondition_binds_result_fact() {
        let _deny = DenyGate::install();
        check(
            "defn pos(x: Int) [x >= 1][term >= 1] -> Int { term x; }; \
             defn caller(x: Int) [x >= 1] -> Int { let y: Int = pos(x); term pos(y); };",
        )
        .expect("the callee post must prove the nested call precondition");
    }

    #[test]
    fn guarded_foreach_infers_chained_call_results() {
        let _deny = DenyGate::install();
        crate::pipeline::check_source(
            "guarded_foreach.bv",
            r#"
            defn home_dir() [true][term::Length > 0] -> String { term "abc"; };
            defn session_dir(home: String) [home::Length > 0][term::Length > home::Length]
                -> String { term home + "/sessions"; };
            defn names(dir: String) [true][term.Count#() == 1] -> List<String> {
                let xs: List<String> = [dir];
                term xs;
            };
            defn example(fresh: Bool) [true][term >= 0] -> Int {
                let home = home_dir();
                when !fresh {
                    let dir = session_dir(home);
                    let items = names(dir);
                    let pos = 0;
                    foreach i in 0..items.Count#() {
                        let item = items[i];
                        when session_dir(home) + item == "b" { pos = i + 1; };
                    };
                    term pos;
                };
                term 0;
            };
            "#,
        )
        .expect("elaboration must retain the call result facts used to infer the loop bound");
    }

    /// `let m = len - s.Length` expands to its defining expression, so the
    /// contract `s.Length <= len` proves `m >= 0`.
    #[test]
    fn let_equality_expands_in_contract_gate() {
        let _deny = DenyGate::install();
        check(
            "defn nonneg(x: Int) [x >= 0][term >= 0] -> Int { term x; }; \
             defn f(s: String, len: Int) [s::Length <= len][term >= 0] -> Int { \
                 let missing: Int = len - s::Length; \
                 term nonneg(missing); \
             };",
        )
        .expect("the let equality plus length fact proves missing >= 0");
    }

    /// The let equality makes a multiplied intermediate provable.
    #[test]
    fn let_equality_multiplied_intermediate() {
        let _deny = DenyGate::install();
        check(
            "defn need(x: Int) [x >= 1][term >= 0] -> Int { term x; }; \
             defn f(acc: Int) [acc >= 1][term >= 0] -> Int { \
                 let a2: Int = acc * 2; \
                 term need(a2); \
             };",
        )
        .expect("a2 = acc * 2 and acc >= 1 prove a2 >= 1");
    }

    /// Guard fall-through of a large upper bound proves the recursive
    /// transformed argument's positivity.
    #[test]
    fn guard_fallthrough_large_bound() {
        let _deny = DenyGate::install();
        check(
            "defn need(x: Int) [x >= 1][term >= 0] -> Int { term x; }; \
             defn f(acc: Int) [acc >= 1][term >= 0] -> Int { \
                 let a2: Int = acc * 2; \
                 when a2 < 1000000000000000000 { term 0; }; \
                 term need(a2); \
             };",
        )
        .expect("fall-through gives a2 >= 1e18");
    }

    /// Foreach over a range establishes the item bounds for call-site proofs.
    /// This is what lets a hot payload walk call a bounds-proven accessor
    /// without a redundant per-iteration guard.
    /// 2026-10-26: a destructuring let must not silently bind Int when the
    /// initializer is not a tuple. That fallback hid the real component types
    /// and produced mismatches far from the offending binding.
    #[test]
    fn destructuring_non_tuple_initializer_is_error() {
        let _deny = DenyGate::install();
        let err = check(
            "defn pair() -> Int { term 1; }; \
             defn f() -> Int { let (a, b): (Int, Int) = pair(); term a; };",
        )
        .expect_err("non-tuple initializer must be rejected");
        assert!(
            err.iter().any(|e| format!("{e}").contains("tuple")),
            "unexpected errors: {err:?}"
        );
    }

    #[test]
    fn foreach_range_proves_item_bounds() {
        let _deny = DenyGate::install();
        check(
            "defn need(i: Int, n: Int) [i >= 0 && i < n][term >= 0] -> Int { term i; }; \
             defn f(n: Int) [n >= 0][term >= 0] -> Int { \
                 foreach i in 0..n { let x: Int = need(i, n); }; \
                 term 0; \
             };",
        )
        .expect("the foreach range facts prove the item bounds");
    }

    // ── 2026-12-17 (integer-bound shorthand, SPEC §11.4) ─────────────────

    /// `foreach i in 4` (bare Int literal) desugars to the half-open range
    /// `0..4` at elaboration — the AST carries a `Range` with `start=0`.
    #[test]
    fn integer_bound_shorthand_literal_desugars_to_zero_range() {
        let items = checked_items(
            "defn f() -> Int { let x: Int = 0; foreach i in 4 { x = x + i; }; term x; };",
        );
        let crate::ast::TopLevel::Definition(d) = &items[0] else {
            panic!("expected a defn");
        };
        let crate::ast::Statement::Foreach { list, .. } = &d.body[1] else {
            panic!("expected a Foreach, got {:?}", d.body[1]);
        };
        let crate::ast::Expr::Range {
            start,
            end,
            inclusive,
        } = &**list
        else {
            panic!("the shorthand must desugar to a Range, got {:?}", list);
        };
        assert!(matches!(&**start, crate::ast::Expr::Decimal(0)));
        assert!(matches!(&**end, crate::ast::Expr::Decimal(4)));
        assert!(!inclusive, "the shorthand is half-open (0..4)");
    }

    /// `foreach i in n` (bare Int identifier, a parameter) desugars to `0..n`.
    #[test]
    fn integer_bound_shorthand_identifier_desugars_to_zero_range() {
        let items = checked_items(
            "defn f(n: Int) -> Int { let x: Int = 0; foreach i in n { x = x + i; }; term x; };",
        );
        let crate::ast::TopLevel::Definition(d) = &items[0] else {
            panic!("expected a defn");
        };
        let crate::ast::Statement::Foreach { list, .. } = &d.body[1] else {
            panic!("expected a Foreach, got {:?}", d.body[1]);
        };
        let crate::ast::Expr::Range { start, end, .. } = &**list else {
            panic!("the shorthand must desugar to a Range, got {:?}", list);
        };
        assert!(matches!(&**start, crate::ast::Expr::Decimal(0)));
        assert!(matches!(&**end, crate::ast::Expr::Identifier(n) if n == "n"));
    }

    /// `foreach c in s` on a String is NOT desugared (the operand is not
    /// Int-typed) — it stays a String iteration via the char decode lane.
    #[test]
    fn integer_bound_shorthand_does_not_touch_strings() {
        let items = checked_items(
            "defn f() -> Int { let s: String = \"he\"; let x: Int = 0; foreach c in s { x = x + 1; }; term x; };",
        );
        let crate::ast::TopLevel::Definition(d) = &items[0] else {
            panic!("expected a defn");
        };
        // The Foreach is the third statement (Let s, Let x, Foreach).
        let crate::ast::Statement::Foreach { list, .. } = &d.body[2] else {
            panic!("expected a Foreach, got {:?}", d.body[2]);
        };
        assert!(
            !matches!(&**list, crate::ast::Expr::Range { .. }),
            "a String foreach must not desugar to a Range, got {:?}",
            list
        );
        assert!(
            matches!(&**list, crate::ast::Expr::Identifier(n) if n == "s"),
            "the String operand must stay as the identifier `s`, got {:?}",
            list
        );
    }

    /// An explicit range `foreach i in 2..6` is left unchanged (no desugar).
    #[test]
    fn integer_bound_shorthand_leaves_explicit_ranges() {
        let items = checked_items(
            "defn f() -> Int { let x: Int = 0; foreach i in 2..6 { x = x + i; }; term x; };",
        );
        let crate::ast::TopLevel::Definition(d) = &items[0] else {
            panic!("expected a defn");
        };
        let crate::ast::Statement::Foreach { list, .. } = &d.body[1] else {
            panic!("expected a Foreach, got {:?}", d.body[1]);
        };
        let crate::ast::Expr::Range { start, end, .. } = &**list else {
            panic!("the explicit range must stay a Range, got {:?}", list);
        };
        assert!(matches!(&**start, crate::ast::Expr::Decimal(2)));
        assert!(matches!(&**end, crate::ast::Expr::Decimal(6)));
    }

    /// A zero-initialized counter incremented once per iteration is bounded
    /// by the iteration index; the compiler should prove `count < n` inside
    /// the loop and `count <= n` after it without a guard.
    #[test]
    fn foreach_counter_induction_proves_bounds() {
        let _deny = DenyGate::install();
        check(
            "defn need(c: Int, n: Int) [c >= 0 && c < n][term >= 0] -> Int { term c; }; \
             defn f(n: Int) [n >= 1][term >= 0] -> Int { \
                 let total: Int = n; \
                 let count: Int = 0; \
                 foreach idx in 0..n { let x: Int = need(count, total); count = count + 1; }; \
                 check count <= total; \
                 term count; \
             };",
        )
        .expect("counter induction proves the loop and post-loop bounds");
    }

    /// A proven-dead guard must be lowered out of the AST by the compiler,
    /// not deleted from the source. `i >= 0` follows from the foreach range.
    #[test]
    fn proven_guard_is_eliminated_in_ast() {
        let items = checked_items(
            "defn f(n: Int) [n >= 0] -> Int { \
                 foreach i in 0..n { when !(i >= 0) { trap; }; }; \
                 term 0; \
             };",
        );
        let body = items
            .iter()
            .find_map(|i| match i {
                TopLevel::Definition(d) if d.name == "f" => Some(&d.body),
                _ => None,
            })
            .expect("defn f");
        fn walk(stmts: &[Statement], lowered: &mut bool, still_present: &mut bool) {
            for s in stmts {
                match s {
                    Statement::Guarded(_, _) => *still_present = true,
                    Statement::Block(b) if b.is_empty() => *lowered = true,
                    Statement::Block(b)
                    | Statement::SyncBlock(b)
                    | Statement::Defer(b)
                    | Statement::Mutex(b) => walk(b, lowered, still_present),
                    Statement::Foreach { body, .. } => walk(body, lowered, still_present),
                    _ => {}
                }
            }
        }
        let mut lowered = false;
        let mut still_present = false;
        walk(body, &mut lowered, &mut still_present);
        assert!(lowered, "the proven guard should lower to an empty block");
        assert!(!still_present, "no guard statement should remain in f");
    }

    /// A loop-mutated local must not retain its pre-loop facts after the
    /// loop. `count` starts at 0 but is incremented; the post-loop check cannot
    /// be proven from `count == 0`.
    #[test]
    fn loop_mutations_invalidate_pre_loop_facts() {
        let _deny = DenyGate::install();
        let errs = check(
            "defn f(n: Int) [n >= 1] -> Int { \
                 let count: Int = 0; \
                 foreach idx in 0..n { count = count + 1; }; \
                 check count == 0; \
                 term count; \
             };",
        )
        .expect_err("the post-loop count is not known to be zero");
        assert!(
            errs.iter()
                .any(|e| format!("{e:?}").contains("cannot be proven")),
            "expected unproven, not a stale proof: {errs:#?}"
        );
    }

    #[test]
    fn foreach_positive_recurrences_respect_zero_and_overflow() {
        let _deny = DenyGate::install();
        for (start, trips, update, safe) in [
            (1, 4, "v * 2", true),
            (2, 3, "3 * v", true),
            (1, 8, "v + 3", true),
            (4, 4, "v - 1", true),
            (4, 5, "v - 1", false),
            (1, 65, "v * 2", false),
            (1, 2, "v * 0", false),
            (1, 2, "v / 2", false),
        ] {
            let code = format!(
                "defn f(x: Int) -> Int {{ let v: Int = {start}; foreach idx in {trips} {{ let a: Int = x / v; v = {update}; }}; term v; }};"
            );
            let result = check(&code);
            if safe {
                result.expect(&code);
            } else {
                assert!(
                    result
                        .expect_err(&code)
                        .iter()
                        .any(|e| e.to_string().contains("divisor")),
                    "{code}"
                );
            }
        }
    }

    #[test]
    fn foreach_rejects_stale_bounds_and_entry_only_facts() {
        let _deny = DenyGate::install();
        for body in [
            "foreach i in 2 { check count == 0; count = count + 1; };",
            "foreach i in 0..=1 { count = count + 1; }; check count <= 1;",
            "foreach i in 0..n { check i < n; n = 0; };",
            "foreach n in 0..n { check n < n; };",
        ] {
            let source = format!(
                "defn f() -> Int {{ let n: Int = 2; let count: Int = 0; {body} term count; }};"
            );
            let errors = check(&source).expect_err(body);
            assert!(
                errors.iter().any(|e| {
                    let text = e.to_string();
                    text.contains("cannot be proven") || text.contains("REFUTED")
                }),
                "{body}: {errors:?}"
            );
        }
    }

    /// Arithmetic range endpoints (`(a + 1)..n`) establish the item bound.
    #[test]
    fn foreach_arithmetic_range_proves_item_bounds() {
        let _deny = DenyGate::install();
        check(
            "defn need(i: Int, n: Int) [i >= 1 && i < n][term >= 0] -> Int { term i; }; \
             defn f(a: Int, n: Int) [a >= 0 && a + 1 < n][term >= 0] -> Int { \
                 foreach i in (a + 1)..n { let x: Int = need(i, n); }; \
                 term 0; \
             };",
        )
        .expect("arithmetic range endpoints prove the item bounds");
    }

    /// A post fact that a scale is positive proves a multiplied argument
    /// non-negative.
    /// A post fact that a scale is positive proves a multiplied argument
    /// non-negative.
    #[test]
    fn post_fact_positive_product() {
        let _deny = DenyGate::install();
        check(
            "defn scale(n: Int) [n >= 0 && n <= 18][term >= 1] -> Int { term n + 1; }; \
             defn nonneg(x: Int) [x >= 0][term >= 0] -> Int { term x; }; \
             defn f(acc: Int, shift: Int) [acc >= 1 && shift >= 0 && shift <= 18][term >= 0] -> Int { \
                 let up: Int = scale(shift); \
                 term nonneg(acc * up); \
             };",
        )
        .expect("up >= 1 and acc >= 1 prove acc * up >= 0");
    }

    /// Tuple component posts bind per slot: `term.0` names the first bound
    /// name and `term.1` the second, so both survive destructuring.
    #[test]
    fn tuple_component_posts_bind_both_names() {
        let _deny = DenyGate::install();
        check(
            "defn pair(n: Int) [n >= 1][term.0 >= 1 && term.1 >= 2] -> (Int, Int) { \
                 term (n, 2); \
             }; \
             defn nonneg(x: Int) [x >= 0][term >= 0] -> Int { term x; }; \
             defn f(n: Int) [n >= 1][term >= 0] -> Int { \
                 let (a, b): (Int, Int) = pair(n); \
                 term nonneg(a) + nonneg(b); \
             };",
        )
        .expect("term.0 -> a, term.1 -> b");
    }

    /// A guard whose body always returns establishes its negation on the
    /// fall-through path: the recursive base case proves `n - 1 >= 0`.
    #[test]
    fn guard_fallthrough_proves_recursive_precondition() {
        let _deny = DenyGate::install();
        check(
            "defn down(n: Int) [n >= 0 && n <= 2][term >= 0] -> Int { \
                 when n == 0 { term 0; }; \
                 term down(n - 1); \
             };",
        )
        .expect("fall-through of `n == 0` gives `n >= 1`");
    }

    /// The migration stage (allow, the default) rejects nothing.
    #[test]
    fn check_unproven_allowed_under_allow_stage() {
        crate::config_tuning::install_thread_local_contract_gate_policy(Some(
            crate::config_tuning::ContractGatePolicy::Allow,
        ));
        check("defn f(x: Int) -> Int { check x > 0; term x; };")
            .expect("the allow stage is the migration stage");
    }

    /// A tail matching the declared output type is fine.
    #[test]
    fn tail_matching_declared_type_ok() {
        check("defn f(x: Int) -> Int { x * 2 };").expect("tail typechecks");
    }

    /// A VALUE tail in a `-> Void` defn is an error (Rust `()` discipline).
    #[test]
    fn value_tail_in_void_defn_is_error() {
        let errs = check("defn f(x: Int) -> Void { x * 2 };")
            .expect_err("value tail in a Void body must be rejected");
        let text: Vec<String> = errs.iter().map(|e| format!("{e:?}")).collect();
        assert!(
            text.iter()
                .any(|t| t.contains("tail value vs declared return type")),
            "got: {text:?}"
        );
    }

    /// A tail of the wrong type is an error against the declared output.
    #[test]
    fn tail_type_mismatch_is_error() {
        let errs =
            check(r#"defn f() -> Int { "hi" };"#).expect_err("mismatched tail must be rejected");
        let text: Vec<String> = errs.iter().map(|e| format!("{e:?}")).collect();
        assert!(
            text.iter()
                .any(|t| t.contains("tail value vs declared return type")),
            "got: {text:?}"
        );
    }

    /// A Void call as a Void tail is legal (the call is the body value).
    #[test]
    fn void_call_as_void_tail_ok() {
        check("defn inner() -> Void { term; }\ndefn outer() -> Void { inner() };")
            .expect("void tail typechecks");
    }

    /// 2026-10-05 (three-surfaces plan Phase 0.3, intrinsic-coverage audit):
    /// a ZERO-argument VolatileLoad#/VolatileStore# must be a diagnostic —
    /// the registry declares no parameters for these two, so the arity loop
    /// never rejects the call and the address check indexed `args[0]`
    /// unguarded, panicking the compiler (BUGS.md, volatile-arity panic).
    #[test]
    fn volatile_arity_gap_is_a_diagnostic_not_a_panic() {
        for call in ["VolatileLoad#()", "VolatileStore#()"] {
            let src = format!("node report [true][true] {{ let x: Int = {call}; term; }};");
            let errs = check(&src).expect_err(&format!("zero-arg {call} must be rejected"));
            let text: Vec<String> = errs.iter().map(|e| format!("{e:?}")).collect();
            assert!(
                text.iter().any(|t| t.contains("address argument")),
                "{call} must report the missing-address diagnostic, got: {text:?}"
            );
        }
    }

    /// 2026-10-05: the real shape — a typed pointer — still typechecks, so
    /// the new guard closes only the arity hole, not the lane itself.
    #[test]
    fn volatile_typed_pointer_still_typechecks() {
        let src = r#"
let addr: Ptr<Byte> = 0 as Ptr<Byte>;
let n: Int = 1;
node report [n > 0][n > 0] {
    let x: Byte = VolatileLoad#(addr);
    term;
};
"#;
        check(src).expect("typed-pointer VolatileLoad# must typecheck");
    }

    /// 2026-10-05 (Phase 0.6, surface-capability gate): a COMPONENT pin
    /// access off the electronics surface is a boundary error naming the
    /// fix — never the old codegen panic (BUGS.md, electronics-under-.bv).
    #[test]
    fn component_pin_access_off_electronics_is_a_boundary_error() {
        let src = r#"
type UsbMicro { pin vbus: Power; pin gnd: Ground; reference "U"; };
let j1: UsbMicro;
node report [true][true] {
    let v: Int = j1.vbus;
    term;
};
"#;
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        let errs = check_program(&mut items, &universe).expect_err("must reject off-surface");
        let text: Vec<String> = errs.iter().map(|e| format!("{e}")).collect();
        assert!(
            text.iter().any(|t| t.contains("electronics-surface")),
            "must name the surface boundary, got: {text:?}"
        );
    }

    /// 2026-10-05: the SAME program on the electronics surface resolves the
    /// pin (the Part C rule is unchanged there) — the gate closes only the
    /// boundary, not the feature.
    #[test]
    fn component_pin_access_on_electronics_resolves() {
        let src = r#"
type UsbMicro { pin vbus: Power; pin gnd: Ground; reference "U"; };
let j1: UsbMicro;
let n: Int = 1;
node report [n > 0][n > 0] {
    let v: Pin = j1.vbus;
    term;
};
"#;
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        // The electronics surface flag: the pipeline derives it from `.ebv`.
        check_program_with_target(&mut items, &universe, None, true)
            .expect("component pin access must resolve on the electronics surface");
    }

    /// 2026-10-05 (Phase 0.6, registry-arity panic class): a call with fewer
    /// arguments than the emitter indexes must be a typecheck diagnostic —
    /// the registry declares no parameters for these, so only the declared
    /// minimum-arity table stands between the program and a backend panic
    /// (BUGS.md). One representative per arity class plus too-few shapes.
    #[test]
    fn intrinsic_min_arity_is_a_diagnostic_not_a_backend_panic() {
        let zero_arg: &[&str] = &[
            // arity 1
            "Capacity#",
            "TrimCap#",
            "Load#",
            "AtomicLoad#",
            "Length#",
            "GetGlobalId#",
            "DlClose#",
            "Print#",
            // arity 2
            "EnsureCap#",
            "Resize#",
            "Store#",
            "AtomicStore#",
            "AtomicXchg#",
            "AtomicAdd#",
            "AtomicLoadN#",
            "DlOpen#",
            "DlSym#",
            // arity 3
            "Copy#",
            "Fill#",
            "AtomicCas#",
            "AtomicStoreN#",
            "SimdAdd#",
            // arity 4
            "SimdFma#",
            // pointer family (arity 2)
            "PtrAdd#",
            "PtrEq#",
            "PtrLt#",
        ];
        for name in zero_arg {
            let src = format!("node report [true][true] {{ let x: Int = {name}(); term; }};");
            let errs = check(&src).expect_err(&format!("zero-arg {name} must be rejected"));
            let text: Vec<String> = errs.iter().map(|e| format!("{e:?}")).collect();
            assert!(
                text.iter().any(|t| t.contains("at least")),
                "{name} must report the arity diagnostic, got: {text:?}"
            );
        }
        // Too-few (but nonzero) shapes.
        let too_few: &[(&str, usize)] = &[
            ("AtomicCas#", 2),    // needs 3
            ("Copy#", 2),         // needs 3
            ("SimdFma#", 3),      // needs 4
            ("AtomicStoreN#", 2), // needs 3
        ];
        for (name, n) in too_few {
            let args = vec!["1"; *n].join(", ");
            let src = format!("node report [true][true] {{ let x: Int = {name}({args}); term; }};");
            let errs = check(&src).expect_err(&format!("{name} with {n} args must be rejected"));
            let text: Vec<String> = errs.iter().map(|e| format!("{e:?}")).collect();
            assert!(
                text.iter().any(|t| t.contains("at least")),
                "{name}({args}) must report the arity diagnostic, got: {text:?}"
            );
        }
    }

    /// 2026-10-05: calls at exactly the declared minimum arity still
    /// typecheck — the guard closes only the arity hole, not the lanes.
    #[test]
    fn intrinsic_calls_at_min_arity_still_typecheck() {
        let src = r#"
let addr: Int = 0;
let n: Int = 1;
node report [n > 0][n > 0] {
    let a: Int = Load#(addr);
    Store#(addr, a);
    let c: Int = Capacity#(addr);
    let d: Int = PtrAdd#(addr, 8);
    term;
};
"#;
        check(src).expect("min-arity intrinsic calls must typecheck");
    }

    /// 2026-08-12 (Iterable protocol, op-as-member): an obj with operator
    /// members typechecks — op bodies are self-parameterized (slots bound) and
    /// the `<-` arrow resolves the op-as-member element types.
    #[test]
    fn op_as_member_typechecks_and_dispatch() {
        let src = r#"
obj Counter {
    count: Int;
    op Count() -> Int { term count; };
    op At(i: Int) -> Int { term count; };
    op InsertAt(v: Int) { count = v; term; };
    op ExtractFrom() -> Int { term count; };
};
let c: Counter = Counter { count: 0 };
let v: Int = 3;
let x: Int = 0;
txn push [v == 3][c.count == 3] {
    &c <- v;
    x <- c;
};
"#;
        // A typecheck failure here means the op-as-member body was not
        // self-parameterized, or the arrow did not resolve the operator member.
        check(src).expect("op-as-member must typecheck");
    }

    /// 2026-08-18 (Phase D, PiggyBank): a SEALED collection — op members whose
    /// bodies are `Error#` — compiles when the sealed ops are never used, and
    /// each use promotes the error: indexing (op At), foreach (op At/Iter),
    /// `Count#()` (op Count), and a `<-` read (op CopyFrom). The destructive
    /// `~<-` (op ExtractFrom) is NOT sealed and must work.
    #[test]
    fn sealed_op_error_promotion() {
        let seal = r#"
obj Jar {
    items: Int;
    op InsertAt: push(#Lh, #Rh);
    op ExtractFrom: pop(#Lh);
    op CopyFrom: read_error(#Lh, #Rh);
    op At(i: Int) -> Int { Error#("a Jar is opaque"); };
    op Count() -> Int { Error#("a Jar is opaque"); };
    op Iter() -> Int { Error#("a Jar is opaque"); };
    defn push(v: Int) { items = v; term; }
    defn pop() -> Int { term items; }
    defn read_error() -> Int { Error#("a Jar is opaque"); }
};
let j: Jar = Jar { items: 0 };
"#;
        // Declaration alone (sealed ops never invoked) compiles.
        check(seal).expect("declaring a sealed collection must compile");

        // A `~<-` extract is the ONE way out — not sealed.
        let extract = format!(
            r#"{seal}
txn t [true][j.items >= 0] {{ let v: Int; v ~<- j; }};
"#
        );
        check(&extract).expect("the destructive ~<- extract must work");

        // Each sealed op USE must fail with the Error# promotion.
        let sealed_uses: &[&str] = &[
            // op At through indexing.
            "let v: Int = j[0];",
            // op At/Iter through foreach.
            "foreach x in j { let _ = x; }",
            // op Count through the Count# intrinsic.
            "let v: Int = j.Count#();",
            // op CopyFrom through a non-destructive read.
            "let v: Int; v <- j;",
        ];
        for use_src in sealed_uses {
            let full = format!(
                r#"{seal}
txn t [true][j.items >= 0] {{ {use_src} }};
"#
            );
            assert!(
                check(&full).is_err(),
                "sealed op use must fail at compile time: {use_src}"
            );
        }
    }

    /// 2026-08-14 (generic `defn f<T>` dispatch): a call to a generic defn
    /// infers the type param from the argument and substitutes it into the
    /// return type — `id(5)` returns Int, `id(1.5)` returns Float, not the
    /// free `T`. (Collection-op generics are verified end-to-end; the unit
    /// `check()` has no stdlib, so `List` isn't in type_members here.)
    #[test]
    fn generic_defn_call_infers_type_param() {
        let src = r#"
defn id<T>(x: T) -> T [true][x == x] {
    term x;
};
let gate: Int = 0;
node probe [gate == 0][gate == 1] {
    let a: Int = id(5);
    term;
};
"#;
        check(src).expect("generic defn call must infer the type param");
    }

    /// 2026-08-14 (generic `defn f<T>` dispatch): two type params infer from
    /// two distinct arguments.
    #[test]
    fn generic_defn_two_type_params() {
        let src = r#"
defn id<T>(x: T) -> T [true][x == x] {
    term x;
};
let gate: Int = 0;
node probe [gate == 0][gate == 1] {
    let a: Int = id(5);
    let b: Float = id(1.5);
    term;
};
"#;
        check(src).expect("two-param generic defn calls must infer");
    }

    /// 2026-08-14 (generic `defn f<T>` dispatch): an argument that does not
    /// match the generic param shape is a clean type error, not a fallback.
    #[test]
    fn generic_defn_call_mismatch_errors() {
        let src = r#"
defn only_int<T>(x: List<T>) -> T [true][x == x] {
    term At#(x, 0);
};
node probe [true][x == x] {
    let v: Int = only_int(5);
    term;
};
"#;
        let e = check(src);
        assert!(
            e.is_err(),
            "expected a type error for a non-List generic arg, got: {:?}",
            e
        );
    }

    /// 2026-08-14 (generic `defn f<T>` dispatch): an EMPTY list literal in a
    /// generic body adopts the declared return's element type param — `term
    /// []` in `defn empty<T>() -> List<T>` is `List<T>`, not `List<Int>`.
    #[test]
    fn generic_defn_empty_list_adopts_return_param() {
        let src = r#"
defn empty<T>() -> List<T> [true][term == []] {
    term [];
};
let a: List<Int> = [];
node probe [a == []][true] {
    term;
};
"#;
        check(src)
            .expect("an empty list in a generic body must adopt the declared return's type param");
    }

    /// 2026-08-14 (`term` canonical result placeholder): `term` in a defn's
    /// POST-condition is bound to the declared return type — `[term == true]`
    /// on a Bool-returning defn typechecks, and a type mismatch errors.
    #[test]
    fn term_result_placeholder_binds_to_return_type() {
        let src = r#"
defn is_odd(x: Int) -> Bool [true][term == true || term == false] {
    term x % 2 == 1;
};
let b: Bool = false;
node probe [b == false][b == true] {
    term;
};
"#;
        check(src).expect("`term` in a post-condition must bind to the declared return type");
    }

    /// 2026-08-14 (`term` canonical result placeholder): a post-condition that
    /// compares `term` against a mismatched type is now a REAL error (the old
    /// `elaborate_expr` swallowed it as an Int fallback).
    #[test]
    fn term_result_placeholder_type_mismatch_errors() {
        let src = r#"
defn bad(x: Int) -> Int [true][term == true] {
    term x;
};
node probe [true][true] {
    let a: Int = bad(1);
    term;
};
"#;
        let e = check(src);
        assert!(
            e.is_err(),
            "a post-condition comparing Int `term` to Bool must error, got: {:?}",
            e
        );
    }

    /// 2026-08-14 (generic `defn f<T>` dispatch): a generic defn with a
    /// closure-typed parameter — `f: T -> T` — parses and the call site
    /// infers `T` from the argument. (A generic body that RETURNS a free-`U`
    /// closure call is the documented body-with-free-T follow-up; here the
    /// body returns the `T` param, which is Int after call-site substitution.)
    #[test]
    fn generic_defn_closure_typed_param() {
        let src = r#"
defn apply<T>(x: T, f: T -> T) -> T [true][term == x] {
    term x;
};
let v: Int = 0;
node probe [v == 0][v == 1] {
    term;
};
"#;
        check(src).expect("a closure-typed generic param must parse and infer at the call site");
    }

    /// 2026-08-14 (generic `defn f<T>` dispatch): a generic TRANSACTION
    /// (`txn loop_t<T>`) parses and dispatches like a generic defn.
    #[test]
    fn generic_txn_type_params_parse() {
        let src = r#"
txn loop_t<T>(x: T, i: Int) [i < 10][i >= 10] -> Int {
    term i;
};
let v: Int = 0;
node probe [v == 0][v == 1] {
    term;
};
"#;
        check(src).expect("a generic txn must parse and dispatch");
    }

    /// 2026-08-14 (generic `defn f<T>` dispatch): a nullary two-param generic
    /// binds BOTH params from the `let` annotation's expected type. (List is
    /// used as the target — its `[]` literal works; HashMap's `{}` empty-literal
    /// construction is a separate stdlib gap.)
    #[test]
    fn generic_defn_nullary_two_params_bind_from_expected() {
        let src = r#"
defn pair_list<K, V>() -> List<K> [true][term == []] {
    term [];
};
let m: List<String> = pair_list();
let v: Int = 0;
node probe [v == 0][v == 1] {
    term;
};
"#;
        check(src).expect("a nullary two-param generic must bind both params from the annotation");
    }

    /// 2026-08-14 (stdlib-cleanup): a generic defn body may CALL a bound
    /// function-typed parameter — `defn apply<T,U>(x: T, f: T -> U) -> U {
    /// term f(x); }` must return the free `U` (the declared `U`), not the
    /// `Type::int()` fallback. The f-call resolves via `ctx.bindings`.
    #[test]
    fn generic_defn_body_calls_bound_function_param() {
        let src = r#"
defn apply<T, U>(x: T, f: T -> U) -> U [true][term == term] {
    term f(x);
};
let v: Int = 0;
node probe [v == 0][v == 1] {
    term;
};
"#;
        check(src)
            .expect("a generic body must return the bound function param's free-U return type");
    }

    /// 2026-08-14 (stdlib-cleanup): the empty-list element adoption widens
    /// beyond a bare `Custom` — `List<(Int, T)>` elements (iter_enumerate's
    /// accumulator) adopt the tuple shape, not the `List<Int>` default.
    #[test]
    fn generic_defn_empty_list_adopts_tuple_element() {
        let src = r#"
defn enumerate_of<T>(xs: List<T>) -> List<(Int, T)> [true][gate == 0] {
    term [];
};
let gate: Int = 0;
let xs: List<Int> = [1, 2];
let v: Int = 0;
node probe [v == 0][v == 1] {
    term;
};
"#;
        check(src).expect(
            "an empty list in a generic body must adopt a tuple element from the declared return",
        );
    }

    /// 2026-08-12 (Iterable protocol): a non-operator member body still fails
    /// when a slot is mis-typed (the A2 self+slots binding is intact for the
    /// new member kind).
    #[test]
    fn op_as_member_slot_mistype_errors() {
        let src = r#"
obj Counter {
    count: Int;
    op Count() -> Int { term "nope"; };
};
"#;
        let err = check(src).unwrap_err();
        assert!(!err.is_empty(), "mis-typed op body must error");
    }

    /// 2026-08-12 (Iterable protocol, Tier 2): a `foreach` item is typed by
    /// the collection's ELEMENT type (the `op At` return, substituted) — a
    /// String-list item is String, so an Int operation on it errors.
    #[test]
    fn foreach_item_is_element_typed() {
        let ok = r#"
import <std/collections>;
let items: List<Int> = [3, 5];
let sum: Int = 0;
node main [beginprogram][true] {
    foreach(x in items) { sum = sum + x; };
};
"#;
        check(ok).expect("Int-list foreach must typecheck");
        let bad = r#"
import <std/collections>;
let items: List<Int> = [3, 5];
let acc: String = "";
node main [beginprogram][true] {
    foreach(x in items) { acc = acc + x; };
};
"#;
        let err = check(bad).unwrap_err();
        assert!(!err.is_empty(), "Int item used as String must error");
    }

    /// 2026-08-12 (Iterable protocol): the PARENLESS foreach form
    /// (`foreach x in expr { }`) parses and typechecks — the `in` keyword is
    /// the binding; the parens were redundant.
    #[test]
    fn foreach_parenless_form_parses() {
        let ok = r#"
import <std/collections>;
let items: List<Int> = [3, 5];
let sum: Int = 0;
node main [beginprogram][true] {
    foreach x in items {
        sum = sum + x;
    };
};
"#;
        check(ok).expect("parenless foreach must parse and typecheck");
    }

    /// 2026-08-12 (Iterable protocol, Tier 1): a `foreach` over a cursor
    /// collection (op Iter/op Step/op IsEnd/op Current) typechecks with the
    /// element type from the Current op's return.
    #[test]
    fn foreach_tier1_cursor_collection() {
        let ok = r#"
obj CursorList {
    data: Int[4];
    n: Int;
    op Init: init(#Lh, #Rh);
    txn init(v: Int) [true][n == 1] { data[0] = v; n = 1; };
    op Iter() -> Int { term 0; };
    op Step(i: Int) -> Int { term i + 1; };
    op IsEnd(i: Int) -> Bool { term i >= n; };
    op Current(i: Int) -> Int { term data[i]; };
};
let c: CursorList = spawn CursorList(0);
let sum: Int = 0;
node main [beginprogram][true] {
    foreach v in c {
        sum = sum + v;
    };
};
"#;
        check(ok).expect("cursor foreach must typecheck");
        let bad = r#"
obj CursorList {
    data: Int[4];
    n: Int;
    op Init: init(#Lh, #Rh);
    txn init(v: Int) [true][n == 1] { data[0] = v; n = 1; };
    op Iter() -> Int { term 0; };
    op Step(i: Int) -> Int { term i + 1; };
    op IsEnd(i: Int) -> Bool { term i >= n; };
    op Current(i: Int) -> Int { term data[i]; };
};
let c: CursorList = spawn CursorList(0);
let acc: String = "";
node main [beginprogram][true] {
    foreach v in c { acc = acc + v; };
};
"#;
        let err = check(bad).unwrap_err();
        assert!(!err.is_empty(), "Int cursor item used as String must error");
    }

    /// `Int * Float` is a type error — no implicit numeric coercion.
    #[test]
    fn mixed_int_float_arithmetic_errors() {
        let src = r#"
let x: Float = 0.0;
let count: Int = 0;
node t [count < 5][count == 5] {
    x = x + (count * 0.5);
    count = count + 1;
    term;
};
"#;
        let err = check(src).unwrap_err();
        assert!(
            err.iter()
                .any(|e| format!("{}", e).contains("no implicit Int/Float coercion")),
            "expected an implicit-coercion error, got {:?}",
            err
        );
    }

    /// 2026-08-11 (housekeeping 1b): `items = []` on a `List<String>` target
    /// must coerce — an empty list literal carries no element to infer, so it
    /// defaults to List<Int>; assigning it to a List<T> is valid for every T.
    #[test]
    fn empty_list_assignment_coerces_to_target_element_type() {
        let src = r#"
let items: List<String> = ["A"];
txn t [items::Size > 0][items::Size == 0] {
    items = [];
    term;
};
"#;
        check(src).expect("empty [] assigned to List<String> must typecheck");
    }

    #[test]
    fn mask_index_on_blob_types_to_blob() {
        // 2026-08-07 (Phase 7): `data[mask]` on a Blob buffer types to Data
        // (the byte-buffer container kind), not the scalar element type.
        let src = r#"
let data: Blob = #b"\x01\x02\x03";
node t [true][false] {
    let masked: Blob = data[[true, false, true]];
    term;
};
"#;
        check(src).expect("Data mask index should typecheck");
    }

    #[test]
    fn mask_index_on_int_vector_types_to_list() {
        // 2026-08-07 (Phase 7): `Int[N][mask]` types to List<Int> — a heap
        // container of the selected elements, not the scalar element type.
        let src = r#"
let v: Int[4];
node t [true][false] {
    let m: List<Int> = v[[true, false, true, false]];
    term;
};
"#;
        check(src).expect("Int vector mask index should typecheck to List<Int>");
    }

    #[test]
    fn mask_index_on_float_vector_types_to_list() {
        // 2026-08-07 (Phase 7): Float vector fields are contiguous `[N x
        // float]` arrays — a Boolean mask over them types to List<Float>.
        let src = r#"
let v: Float[4];
node t [true][false] {
    let m: List<Float> = v[[true, false, true, false]];
    term;
};
"#;
        check(src).expect("Float vector mask index should typecheck to List<Float>");
    }

    #[test]
    fn mask_index_on_heap_list_types_to_list() {
        // 2026-08-07 (Phase 7): a Boolean mask over a heap `List<Int>` value
        // selects its elements into a new `List<Int>`.
        let src = r#"
node t [true][false] {
    let l: List<Int> = [10, 20, 30];
    let m: List<Int> = l[[true, false, true]];
    term;
};
"#;
        check(src).expect("heap List mask index should typecheck to List<Int>");
    }

    #[test]
    fn mask_index_on_float_list_types_to_list() {
        // A heap List<Float> stores its elements as i64 bit patterns in i64
        // slots — the typed gather preserves them, so a Boolean mask over a
        // List<Float> is List<Float> (2026-08-07, Phase 7).
        let src = r#"
node t [true][false] {
    let l: List<Float> = [1.0, 2.0];
    let m: List<Float> = l[[true, false]];
    term;
};
"#;
        check(src).expect("heap List<Float> mask index should typecheck to List<Float>");
    }

    #[test]
    fn unpacked_instance_member_dims_substitute() {
        // 2026-08-07 (object instance pools): `b.data[2]` on an unpacked
        // `Box<Int, 5>` resolves the member's const dims (M → 5) so the
        // element type is Int, not the raw generic param T.
        let src = r#"
obj Box<T, M> {
    data: T[M];
    total: Int;
    op Init: init(#Lh, #Rh);
    txn init(v: T) [true][total == 1] { data[0] = v; total = 1; };
};
let b: Box<Int, 5> = 0;
node t [true][false] {
    b.data[2] = 42;
    let x: Int = b.data[2];
    term;
};
"#;
        check(src).expect("unpacked member access should typecheck with substituted dims");
    }

    /// An explicit `as Float` cast resolves the mixed operation.
    #[test]
    fn explicit_cast_resolves_mixed_arithmetic() {
        let src = r#"
let x: Float = 0.0;
let count: Int = 0;
node t [count < 5][count == 5] {
    x = x + (count as Float) * 0.5;
    count = count + 1;
    term;
};
"#;
        assert!(check(src).is_ok(), "explicit cast must typecheck");
    }

    // ── beginprogram entry-loops ─────────────────────────────────

    #[test]
    fn beginprogram_counter_goal_typechecks() {
        // 2026-08-06 (beginprogram plan): an entry-loop whose goal is a counter
        // bound with the body advancing the counter is provably reachable.
        let src = r#"
let i: Int = 0;
node init [beginprogram && i < 4][i == 4] {
    i = i + 1;
    term;
};
"#;
        check(src).expect("counter goal must typecheck");
    }

    #[test]
    fn beginprogram_true_goal_typechecks() {
        // A `[true]` goal runs exactly once — immediately satisfied.
        let src = r#"
let i: Int = 0;
node init [beginprogram][true] {
    i = i + 1;
    term;
};
"#;
        check(src).expect("[true] goal must typecheck");
    }

    #[test]
    fn beginprogram_unreachable_goal_errors() {
        // 2026-08-06 (beginprogram plan): a goal the body does not advance
        // toward is unprovably reachable ⇒ compile error.
        let src = r#"
let i: Int = 0;
node init [beginprogram][i == 4] {
    i = 0;
    term;
};
"#;
        let err = check(src).unwrap_err();
        assert!(
            err.iter()
                .any(|e| format!("{}", e).contains("not provably reachable")),
            "expected an unreachable-goal error, got {:?}",
            err
        );
    }

    #[test]
    fn beginprogram_conflicting_entries_error() {
        // 2026-08-06 (beginprogram plan): two unconditional beginprogram nodes
        // conflict — at most one may fire at program start.
        let src = r#"
let a: Int = 0;
node one [beginprogram][a == 1] {
    a = 1;
    term;
};
node two [beginprogram][a == 2] {
    a = 2;
    term;
};
"#;
        let err = check(src).unwrap_err();
        assert!(
            err.iter()
                .any(|e| format!("{}", e).contains("conflicting entry conditions")),
            "expected a conflict error, got {:?}",
            err
        );
    }

    /// A custom type declaring `op Mul(Int)` authorizes `Int * MyType`
    /// without a cast (a cross-protocol overload).
    #[test]
    fn cross_type_overload_allows_mixed_arithmetic() {
        let src = r#"
type MyNum : Int {
    op Mul(Int): func(#Lh, #Rh);
};
let count: Int = 0;
let v: MyNum = 0;
node t [count < 5][count == 5] {
    count = count * v;
    term;
};
"#;
        assert!(
            check(src).is_ok(),
            "cross-type op overload must authorize Int * MyNum"
        );
    }

    /// 2026-09-11 (fundamentals doctrine, Phase B2): electrical quantity
    /// fundamentals are PARENTLESS declared types (B1 self-rooting) — and
    /// numeral literals are admitted against them via their declared width,
    /// same-type comparisons typecheck, all with no Float inheritance.
    #[test]
    fn electrical_quantities_are_standalone_bases() {
        let src = r#"
type Volt { spec Bits: 32; };
type Amp { spec Bits: 32; };
struct Pin { voltage: Volt; current: Amp; };
struct Led { a: Pin; k: Pin; };
let d1: Led = Led { a: Pin { voltage: 0 as Volt, current: 0 as Amp },
                    k: Pin { voltage: 0 as Volt, current: 0 as Amp } };
txn t
    [d1.a.voltage == d1.k.voltage]
    [d1.a.voltage == 3.3 && d1.a.current <= 0.02]
{ }
"#;
        // 2026-12-05 (#213): quantity admission needs the declared-quantity
        // universe. This contract carries the quantity comparisons the test is
        // about, so it runs through the stdlib-backed checker rather than the
        // empty-universe `check()` (which rejects the same comparisons inside a
        // body too).
        let err = crate::library::parse_and_check("quantity_bases.bv", src).map(|_| ());
        assert!(
            err.is_ok(),
            "quantity fundamentals must stand alone: {:?}",
            err
        );
    }

    /// 2026-09-11 (fundamentals doctrine, Phase A3): the BARE fundamental in
    /// an op param is the protocol — `op Mul(Int)` covers a Int-member
    /// operand that is NOT literally `Int` (here: MyNum itself), which the
    /// old HashWord-only shape-match rejected. This is the exact coverage
    /// `op Mul(Int)` always had.
    #[test]
    fn bare_fundamental_op_param_covers_protocol_members() {
        let src = r#"
type MyNum : Int {
    op Mul(Int): func(#Lh, #Rh);
};
let a: MyNum = 0;
let b: MyNum = 0;
node t [a == b][a != b] {
    let p: MyNum = a * b;
    term;
};
"#;
        assert!(
            check(src).is_ok(),
            "bare-fundamental op param must cover its protocol members: {:?}",
            check(src).err()
        );
    }

    /// 2026-08-06 (Phase 5): a declared variant op (`op Add(Int): my_add`)
    /// ELABORATES into a call to its implementation — the BinaryOp becomes
    /// `Expr::Call("my_add", [l, r])` after check_program.
    #[test]
    fn declared_variant_op_elaborates_to_call() {
        let src = r#"
defn my_add(a: Int, b: Int) -> Int { term (a * 3) + b; };
type MyNum : Int {
    op Add(Int): my_add(#Lh, #Rh);
};
node start [true][false] {
    let x: MyNum = 4;
    let y: Int = 2;
    let z: MyNum = x + y;
    term;
};
"#;
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe).unwrap();
        let node = items
            .iter()
            .find_map(|i| match i {
                TopLevel::Transaction(t) if t.name == "start" => Some(t),
                _ => None,
            })
            .expect("node 'start'");
        let z_expr = node
            .body
            .iter()
            .find_map(|s| match s {
                Statement::Let { name, expr, .. } if name == "z" => expr.as_ref(),
                _ => None,
            })
            .expect("let z");
        match z_expr {
            Expr::Call(fn_name, args, _) => {
                assert_eq!(fn_name, "my_add", "declared op must lower to its function");
                assert_eq!(args.len(), 2);
            }
            other => panic!("expected Call(my_add, ...), got {other:?}"),
        }
    }

    /// 2026-08-06 (Phase 5): the bootstrap colon-form `op Add: add(#Lh, #Rh)`
    /// is documentation — `Int + Int` stays a BinaryOp (protocol intrinsic
    /// lowering), never rewritten to the undefined `add` symbol.
    #[test]
    fn colon_form_doc_binding_is_not_elaborated() {
        let src = r#"
type IntDoc : Int {
    op Add: add(#Lh, #Rh);
};
node start [true][false] {
    let a: Int = 1;
    let b: Int = 2;
    let c: Int = a + b;
    term;
};
"#;
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe).unwrap();
        let node = items
            .iter()
            .find_map(|i| match i {
                TopLevel::Transaction(t) if t.name == "start" => Some(t),
                _ => None,
            })
            .expect("node 'start'");
        let c_expr = node
            .body
            .iter()
            .find_map(|s| match s {
                Statement::Let { name, expr, .. } if name == "c" => expr.as_ref(),
                _ => None,
            })
            .expect("let c");
        assert!(
            matches!(c_expr, Expr::BinaryOp(BinaryOpKind::Add, _, _)),
            "Int + Int must stay a BinaryOp (protocol lowering), got {c_expr:?}"
        );
    }

    // ── Diagnostics sweep (2026-08-06) ─────────────────────────────

    /// A declared op whose implementation target is not a defined function
    /// must be a typecheck error (was a silent link-time undefined symbol).
    #[test]
    fn undefined_op_target_is_an_error() {
        let src = r#"
type MyNum : Int {
    op Add(Int): nonexistent(#Lh, #Rh);
};
node start [true][false] {
    let x: MyNum = 1;
    let y: Int = 2;
    let z: MyNum = x + y;
    term;
};
"#;
        let err = check(src).unwrap_err();
        assert!(
            err.iter()
                .any(|e| format!("{}", e).contains("not a defined function")),
            "expected an undefined-op-target error, got {err:?}"
        );
    }

    /// A closure used as a value (not a call) must be an error — codegen
    /// would otherwise silently read the placeholder register 0.
    #[test]
    fn closure_used_as_value_is_legal() {
        // 2026-08-06 (fix): a closure is a real first-class value (env block
        // address in codegen) — assigning one to a Function-typed binding is
        // legal now.
        let src = r#"
node start [true][false] {
    let f = x -> x + 1;
    let g = f;
    term;
};
"#;
        assert!(
            check(src).is_ok(),
            "closure-as-value must typecheck; the closure is a first-class value"
        );
    }

    /// The PascalCase intrinsic forms of the env macros must direct the user
    /// to the lowercase macros, not report an "unknown intrinsic".
    #[test]
    fn get_env_int_hash_guides_to_lowercase_macro() {
        let src = r#"
node start [true][false] {
    let n: Int = GetEnvInt#("BOUND");
    term Print#(n);
};
"#;
        let err = check(src).unwrap_err();
        assert!(
            err.iter()
                .any(|e| format!("{}", e).contains("get_env_int!")),
            "expected a rename-guidance error, got {err:?}"
        );
    }

    /// Without the cross-type overload, `Int * MyNum` errors.
    #[test]
    fn missing_cross_type_overload_errors() {
        let src = r#"
type MyNum : Int {
    op Sub(Int): func(#Lh, #Rh);
};
let count: Int = 0;
let v: MyNum = 0;
node t [count < 5][count == 5] {
    count = count * v;
    term;
};
"#;
        let err = check(src).unwrap_err();
        assert!(
            err.iter()
                .any(|e| format!("{}", e).contains("no implicit Int/Float coercion")),
            "expected an implicit-coercion error, got {:?}",
            err
        );
    }

    /// A custom `MyNum : Int` with NO declared op still supports SAME-TYPE
    /// arithmetic — it inherits Int's protocol binding (Add → AddI64#).
    /// 2026-08-03 (operator-resolution fix): the old name-keyed table only
    /// knew "Int", so `MyNum + MyNum` errored. Resolution is by protocol
    /// category now.
    #[test]
    fn same_type_custom_op_inherits_protocol_binding() {
        let src = r#"
type MyNum : Int { };
let a: MyNum = 0;
let b: MyNum = 0;
node t [a == b][a == b] {
    let s: MyNum = a + b;
    term;
};
"#;
        assert!(
            check(src).is_ok(),
            "MyNum + MyNum must inherit Int's Add binding"
        );
    }

    /// A custom type with a declared `op Add(Int)` wins for same-type use.
    #[test]
    fn same_type_custom_op_declared_binding_wins() {
        let src = r#"
type MyNum : Int {
    op Add(Int): func(#Lh, #Rh);
};
let a: MyNum = 0;
let b: MyNum = 0;
node t [a == b][a == b] {
    let s: MyNum = a + b;
    term;
};
"#;
        assert!(
            check(src).is_ok(),
            "declared op Add(Int) must authorize MyNum + MyNum"
        );
    }

    /// A custom type with NO protocol and NO declared op still errors on
    /// same-type arithmetic (no implicit blanket arithmetic).
    #[test]
    fn same_type_custom_op_no_protocol_errors() {
        let src = r#"
type MyNum { };
let a: MyNum = 0;
let b: MyNum = 0;
node t [a == b][a == b] {
    let s: MyNum = a + b;
    term;
};
"#;
        let err = check(src).unwrap_err();
        assert!(
            err.iter()
                .any(|e| format!("{}", e).contains("invalid operation")),
            "expected an invalid-operation error, got {:?}",
            err
        );
    }
    /// A subtype inherits an arithmetic op declared on its PARENT type
    /// (parent walk in type_declares_op).
    #[test]
    fn subtype_inherits_parent_declared_op() {
        let src = r#"
type Base : Int {
    op Add(Int): func(#Lh, #Rh);
};
type MyNum : Base, Int { };
let a: MyNum = 0;
let b: MyNum = 0;
node t [a == b][a == b] {
    let s: MyNum = a + b;
    term;
};
"#;
        let err = check(src);
        assert!(
            err.is_ok(),
            "subtype must inherit the parent's declared op: {:?}",
            err
        );
    }

    #[test]
    fn field_access_on_non_struct_errors() {
        let src = r#"
let x: Int = 5;
node probe [true][true] {
    let n: Int = x.age;
    term;
};
"#;
        let e = check(src);
        assert!(e.is_err(), "expected field-access error, got: {:?}", e);
    }

    #[test]
    fn field_access_on_obj_resolves() {
        let src = r#"
obj Person { name: String; age: Int; }
let p: Person = Person("Alice", 30);
node probe [p.name != ""][true] {
    let n: String = p.name;
    let a: Int = p.age;
    term;
};
"#;
        let e = check(src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);
    }

    #[test]
    fn node_without_contract_is_rejected() {
        // 2026-08-05 (Phase 6): node/txn must declare a contract.
        let src = "let count: Int = 0;\nnode tick { count = count + 1; term; };\n";
        let e = check(src);
        assert!(
            matches!(e, Err(ref errs) if errs.iter().any(|er| matches!(er, TypeError::MissingContract { .. }))),
            "expected MissingContract, got: {:?}",
            e
        );
    }

    #[test]
    fn defn_without_contract_is_allowed() {
        // 2026-08-05 (Phase 6): defn contracts are optional.
        let src = "defn add(a: Int, b: Int) -> Int { term a + b; };\n";
        let e = check(src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);
    }

    #[test]
    fn explicit_tautology_contract_is_rejected() {
        // 2026-08-05 (Phase 6): explicit [true][true] asserts nothing.
        let src = "let done: Bool = false;\nnode tick [true][true] { done = true; term; };\n";
        let e = check(src);
        assert!(
            matches!(e, Err(ref errs) if errs.iter().any(|er| matches!(er, TypeError::TautologicalContract))),
            "expected TautologicalContract, got: {:?}",
            e
        );
    }

    // ── ISR handler validation (2026-09-06, ISR plan) ──────────────────

    #[test]
    fn isr_unknown_mechanism_is_rejected() {
        // The asm<target> dead-data gap must not repeat: an unknown
        // mechanism is a compile error naming the registry and the fix.
        let src = "isr<arm_cortexm> handler @ 1: tick() [true][done == true] { done = true; };\n\
                   let done: Bool = false;\n";
        let e = check(src);
        assert!(e.is_err(), "unknown mechanism must error");
        let msg = format!("{:?}", e);
        assert!(
            msg.contains("isr-targets.dbvl"),
            "error must name the registry, got: {msg}"
        );
        assert!(
            msg.contains("arm_cortex_m"),
            "error must list known mechanisms, got: {msg}"
        );
    }

    #[test]
    fn isr_without_mechanism_errors_with_fix() {
        // Signed-off posture: no explicit mechanism + no profile = compile
        // error; the compiler never invents a vector table layout.
        let src = "isr handler @ 1: tick() [true][done == true] { done = true; };\n\
                   let done: Bool = false;\n";
        let e = check(src);
        assert!(e.is_err(), "mechanism-less isr must error");
        let msg = format!("{:?}", e);
        assert!(
            msg.contains("will not invent a vector table layout"),
            "got: {msg}"
        );
        assert!(
            msg.contains("isr_mechanism"),
            "fix must name the profile key, got: {msg}"
        );
    }

    #[test]
    fn isr_valid_mechanism_and_body_typechecks() {
        let src = "isr<arm_cortex_m> handler @ 1: tick() [true][done == true] { done = true; };\n\
                   let done: Bool = false;\n";
        let e = check(src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);
    }

    #[test]
    fn isr_banned_intrinsic_is_rejected() {
        // An ISR runs at interrupt priority — allocation can deadlock the
        // allocator against the interrupted context.
        let src = "isr<arm_cortex_m> handler @ 1: tick() [true][done == true] {\n\
                   let p = Malloc#(8);\n\
                   done = true;\n\
                   };\n\
                   let done: Bool = false;\n";
        let e = check(src);
        assert!(e.is_err(), "Malloc# in an ISR body must error");
        let msg = format!("{:?}", e);
        assert!(msg.contains("interrupt priority"), "got: {msg}");
    }

    #[test]
    fn isr_float_rejected_on_none_fpu_mechanism() {
        // arm_cortex_m0 stacks no FP context — float in the handler
        // corrupts the interrupted task's FP state.
        let src = "isr<arm_cortex_m0> handler @ 1: tick() [true][done == true] {\n\
                   let x = 1.5;\n\
                   done = true;\n\
                   };\n\
                   let done: Bool = false;\n";
        let e = check(src);
        assert!(e.is_err(), "float in a none-fpu ISR must error");
        let msg = format!("{:?}", e);
        assert!(msg.contains("fpu_context"), "got: {msg}");
    }

    #[test]
    fn isr_duplicate_vector_is_rejected() {
        // One vector, one handler.
        let src = "isr<arm_cortex_m> handler @ 3: a() [true][done == true] { done = true; };\n\
                   isr<arm_cortex_m> handler @ 3: b() [true][done == true] { done = true; };\n\
                   let done: Bool = false;\n";
        let e = check(src);
        assert!(e.is_err(), "duplicate vector slot must error");
        let msg = format!("{:?}", e);
        assert!(msg.contains("already bound by 'a'"), "got: {msg}");
    }

    #[test]
    fn isr_computed_vector_shape_is_rejected() {
        // The vector must be a literal or a board name — a computed
        // expression has no static slot.
        let src = "isr<arm_cortex_m> handler @ 1 + 2: tick() [true][done == true] { done = true; };\n\
                   let done: Bool = false;\n";
        let e = check(src);
        assert!(e.is_err(), "computed vector must error");
        let msg = format!("{:?}", e);
        assert!(msg.contains("literal slot index"), "got: {msg}");
    }

    #[test]
    fn type_asserting_trait_must_provide_requirements() {
        // 2026-08-05 (Phase 5): structural conformance for explicit traits.
        // `Comparable` requires `compare`; `Tagged` provides it via `impl`.
        let ok_src = r#"
trait Comparable<T> { defn compare(left: Self, right: T) -> Int; };
type Tagged: Comparable<Int> { tag: Int; };
impl Tagged { defn compare(left: Tagged, right: Int) -> Int { term 0; }; };
let done: Bool = false;
node probe [done == false][done == true] { done = true; term; };
"#;
        let e = check(ok_src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);

        // Missing requirement: `Unrelated` does not provide `compare`.
        let bad_src = r#"
trait Comparable<T> { defn compare(left: Self, right: T) -> Int; };
type Unrelated: Comparable<Int> { x: Int; };
let done: Bool = false;
node probe [done == false][done == true] { done = true; term; };
"#;
        let e = check(bad_src);
        assert!(
            matches!(e, Err(ref errs) if errs.iter().any(|er| matches!(er, TypeError::InvalidOperation { .. }))),
            "expected conformance error, got: {:?}",
            e
        );
    }

    #[test]
    fn impl_must_target_declared_type() {
        // 2026-08-05 (Phase 5): impl coherence.
        let src = "impl Ghost { defn haunt() -> Int { term 0; }; };\n";
        let e = check(src);
        assert!(
            matches!(e, Err(ref errs) if errs.iter().any(|er| matches!(er, TypeError::InvalidOperation { .. }))),
            "expected invalid impl target, got: {:?}",
            e
        );
    }

    #[test]
    fn single_cast_may_cross_one_protocol() {
        // 2026-08-05 (Phase 5): Int → Float is one cross-protocol edge (ok);
        // a path that must cross two categories in one `as` is rejected.
        let ok_src = "defn to_f(x: Int) -> Float { term x as Float; };\n";
        let e = check(ok_src);
        assert!(
            e.is_ok(),
            "single cross-protocol cast should be allowed, got: {:?}",
            e
        );
    }

    #[test]
    fn reflect_kind_mismatch_errors() {
        // `Bytes` and `Size` are compile-time-only — runtime `::Bytes`/`::Size`
        // are kind errors (2026-08-14 §6a: `::Size` runtime deleted — element
        // count is the `Count#` intrinsic).
        let src = r#"
let x: Int = 5;
node probe [true][true] {
    let s: Int = x::Bytes;
    let n: Int = x::Size;
    term;
};
"#;
        let e = check(src);
        assert!(
            e.is_err(),
            "expected reflection kind-mismatch error, got: {:?}",
            e
        );
    }

    #[test]
    fn reflect_compile_time_resolves() {
        let src = r#"
let items: Int[8];
node probe [items::Size > 0][true] {
    let sz: Int = items::Size;
    term;
};
"#;
        let e = check(src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);
    }

    #[test]
    fn reflect_element_on_iterable_resolves() {
        // 2026-08-14 (boundary plan): `::Element` is a compile-time frozen
        // descriptor on an iterable receiver — resolves to Int (the folded
        // category code), never an error. The iterable is declared inline
        // (stdlib `List` isn't in the test universe).
        let src = r#"
obj Items {
    data: Int[4];
    op Count() -> Int { term 4; };
    op At(i: Int) -> Int { term data[i]; };
};
let xs: Items;
let s: String = "hi";
node probe [xs::Element == 0][true] {
    let a: Int = xs::Element;
    let b: Int = s::Element;
    term;
};
"#;
        let e = check(src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);
    }

    #[test]
    fn reflect_element_on_non_iterable_errors() {
        // A scalar has no element type — `::Element` is a compile error,
        // never a silent Int.
        let src = r#"
let x: Int = 5;
node probe [true][true] {
    let e: Int = x::Element;
    term;
};
"#;
        let e = check(src);
        assert!(
            e.is_err(),
            "expected non-iterable `::Element` to error, got: {:?}",
            e
        );
    }

    /// 2026-11-23 (wave-10, I-6): the closed set is the thing a reader
    /// consults, so the unknown-property error must name ALL NINE. The message
    /// it replaced omitted Element, Available and Ready — three of the nine.
    #[test]
    fn unknown_frame_property_names_the_full_set() {
        let src = r#"
let s: String = "abc";
node probe [true][true] {
    let n: Int = s::Lenght;
    term;
};
"#;
        let msg = format!("{:?}", check(src));
        for expected in [
            "Length",
            "Ptr",
            "Size",
            "Bytes",
            "Alignment",
            "Type",
            "StorageClass",
            "Element",
            "Available",
            "Ready",
        ] {
            assert!(
                msg.contains(expected),
                "the unknown-property error must name `{expected}`; got: {msg}"
            );
        }
        assert!(
            msg.contains("unknown frame property"),
            "the error must use the frame-accessor vocabulary; got: {msg}"
        );
    }

    /// 2026-11-23 (wave-10, I-7): every user-facing diagnostic names the
    /// current spelling. A message that teaches a retired form is a bug: the
    /// reader has no way to know it is historical.
    #[test]
    fn no_diagnostic_names_the_retired_spelling() {
        let retired = format!("{}{}", '^', '^');
        // A table of programs that each trip a different frame-property
        // diagnostic: unknown name, wrong receiver, non-iterable Element.
        let programs = [
            "let s: String = \"abc\";\nnode p [true][true] { let n: Int = s::Lenght; term; };",
            "let n: Int = 3;\nnode p [true][true] { let x: Int = n::Length; term; };",
            "let n: Int = 3;\nnode p [true][true] { let x: Int = n::Element; term; };",
        ];
        for src in programs {
            let msg = format!("{:?}", check(src));
            assert!(
                !msg.contains(&retired),
                "a diagnostic still names the retired spelling: {msg}"
            );
        }
    }

    #[test]
    fn absolute_reflection_removed_directs_to_abs_intrinsic() {
        // 2026-08-14 (boundary plan, SPEC §17.3): `::Absolute` was removed —
        // abs is a computed truth, so the `Abs#` intrinsic is its home. The
        // error must direct the user to `Abs#`.
        let src = r#"
let a: Int = -7;
node probe [a < 0][true] {
    let b: Int = a::Absolute;
    term;
};
"#;
        let e = check(src);
        match e {
            Err(errs) => {
                let msg = format!("{:?}", errs);
                assert!(
                    msg.contains("Abs#"),
                    "the removed `::Absolute` must direct to Abs#; got: {}",
                    msg
                );
            }
            Ok(()) => panic!("expected `::Absolute` to be rejected"),
        }
    }

    #[test]
    fn unconstrained_list_literal_requires_annotation() {
        // 2026-08-14 (Iterable protocol, slice 5, SPEC §16.3): an
        // unconstrained `let xs = [1, 2, 3]` cannot construct through ops
        // (the compiler holds no List layout) — a compile error directing to
        // the type-directed literal form.
        let src = r#"
node probe [true][true] {
    let xs = [1, 2, 3];
    term;
};
"#;
        let e = check(src);
        assert!(
            e.is_err(),
            "expected unconstrained list literal to error, got: {:?}",
            e
        );
    }

    #[test]
    fn annotated_list_literal_accepts() {
        // The type-directed literal form stays valid.
        let src = r#"
let xs: List<Int> = [1, 2, 3];
let gate: Int = 0;
node probe [gate == 0][gate == 1] {
    let ys: List<Int> = [4, 5];
    term;
};
"#;
        let e = check(src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);
    }
    #[test]
    fn sized_scalar_admits_fitting_literal_arithmetic() {
        // 2026-08-25 (sized scalars): `n + 1` on Int<8> — the literal is IN
        // the width domain; no coercion, no overload needed.
        let src = r#"
let n: Int<8> = 7;
node probe [n < 100][true] {
    let m: Int<8> = n + 1;
    term;
};
"#
        .to_string();
        let e = check(&src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);
    }
    #[test]
    fn sized_scalar_rejects_out_of_domain_literal() {
        // 300 does not fit Int<8>'s signed domain (-128..=127).
        let src = r#"
let n: Int<8> = 7;
node probe [n < 100][true] {
    let m: Int<8> = n + 300;
    term;
};
"#;
        let e = check(src);
        assert!(e.is_err(), "expected out-of-domain literal to error");
    }
    #[test]
    fn sized_scalar_let_admits_fitting_init() {
        let src = r#"
let small: Int8 = 42;
node probe [small < 100][true] {
    term;
};
"#
        .to_string();
        let e = check(&src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);
    }
    #[test]
    fn fixed_vector_admits_exact_length_literal() {
        // 2026-08-25 (Plan 3.6): `Int[4]` admits an exact-length list
        // literal with element-compatible items — bounded state arrays
        // construct through the surface they declare with.
        let src = r#"
let buf: Int[4] = [1, 2, 3, 4];
node probe [buf::Element == 4][true] {
    term;
};
"#
        .to_string();
        let e = check(&src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);
    }
    #[test]
    fn fixed_vector_rejects_wrong_length_literal() {
        // 3 elements for Int[4] — no admission, stays a type error.
        let src = r#"
let buf: Int[4] = [1, 2, 3];
node probe [true][true] {
    term;
};
"#;
        let e = check(src);
        assert!(e.is_err(), "expected length mismatch to error");
    }
    #[test]
    fn fixed_vector_rejects_incompatible_element_type() {
        // Bool element against Int[4] element type — no admission.
        let src = r#"
let buf: Int[2] = [1, true];
node probe [true][true] {
    term;
};
"#;
        let e = check(src);
        assert!(e.is_err(), "expected element mismatch to error");
    }
    #[test]
    fn method_call_arg_mismatch_errors() {
        let src = r#"
obj Stack {
    data: Int[8];
    len: Int;
    txn push(val: Int) [len < 8][len <= 8] {
        data[len] = val;
        len = len + 1;
        term;
    };
}
let st: Stack = Stack();
node probe [true][true] {
    st.push("hello");
    term;
};
"#;
        let e = check(src);
        assert!(
            e.is_err(),
            "expected method-arg mismatch error, got: {:?}",
            e
        );
    }

    #[test]
    fn method_call_unknown_member_errors() {
        let src = r#"
obj Stack { len: Int; }
let st: Stack = Stack();
node probe [true][true] {
    st.pop();
    term;
};
"#;
        let e = check(src);
        assert!(e.is_err(), "expected unknown-method error, got: {:?}", e);
    }

    #[test]
    fn method_call_on_obj_resolves() {
        let src = r#"
obj Stack {
    data: Int[8];
    len: Int;
    txn push(val: Int) [len < 8][len <= 8] {
        data[len] = val;
        len = len + 1;
        term;
    };
    defn size() -> Int { term len; };
}
 let st: Stack = Stack();
node probe [st.len <= 8][true] {
    st.push(5);
    let n: Int = st.size();
    term;
};
"#;
        let e = check(src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);
    }
    #[test]
    fn method_call_explicit_receiver_member_resolves() {
        // 2026-10-16 (net stack L2): the dot form must dispatch to an
        // EXPLICIT-receiver obj member (`defn put_u8(sink: Buf, val: Int)`)
        // — the `ByteSink`/bytes.bv style — skipping the receiver parameter
        // when matching the written arg. Before the fix, `b.put_u8(2)`
        // matched `2:Int` against the `sink: Buf` receiver and reported a
        // spurious "expected Buf, found Int".
        let src = r#"
obj Buf {
    len: Int;
    defn put_u8(sink: Buf, val: Int) -> Buf {
        term Buf { len: sink.len + 1 };
    };
};
defn mk() -> Buf { term Buf { len: 0 }; };
node probe [1 < 2][true] {
    let b: Buf = mk();
    let c: Buf = b.put_u8(2);
    term;
};
"#;
        let e = check(src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);
    }
    #[test]
    fn method_call_explicit_receiver_arity_mismatch_errors() {
        // 2026-10-16: too few args to an explicit-receiver member is a clear
        // arity error (the receiver-skip never silently absorbs a missing arg).
        let src = r#"
obj Buf {
    len: Int;
    defn put2(sink: Buf, a: Int, b: Int) -> Buf {
        term Buf { len: sink.len + a + b };
    };
};
defn mk() -> Buf { term Buf { len: 0 }; };
node probe [1 < 2][true] {
    let b: Buf = mk();
    let c: Buf = b.put2(2);
    term;
};
"#;
        let e = check(src);
        assert!(e.is_err(), "expected arity mismatch error, got: {:?}", e);
    }
    #[test]
    fn method_call_implicit_member_same_type_first_param_resolves() {
        // 2026-10-18 (review fix): an IMPLICIT-receiver member whose first
        // parameter happens to be the obj's own type must stay callable via
        // dot. The 2026-10-16 shape rule alone (first param same-typed ⇒
        // skip it) misread `b.merge(c, 5)` as a 1-arg explicit-receiver call
        // and arity-rejected it; the written-argument COUNT decides which
        // reading fits (supplied == params.len() ⇒ implicit, no skip).
        let src = r#"
obj Buf {
    len: Int;
    defn merge(other: Buf, x: Int) -> Int {
        term other.len + x;
    };
};
defn mk() -> Buf { term Buf { len: 0 }; };
node probe [1 < 2][true] {
    let b: Buf = mk();
    let c: Buf = mk();
    let n: Int = b.merge(c, 5);
    term;
};
"#;
        let e = check(src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);
    }
    #[test]
    fn method_call_explicit_receiver_zero_value_args_resolves() {
        // 2026-10-18: explicit-receiver member with NO value parameters —
        // `b.clear()` supplies 0 written args; the count fits the explicit
        // reading (0 + 1 == params.len()), so the receiver is skipped and the
        // call resolves.
        let src = r#"
obj Buf {
    len: Int;
    defn clear(sink: Buf) -> Buf {
        term Buf { len: 0 };
    };
};
defn mk() -> Buf { term Buf { len: 1 }; };
node probe [1 < 2][true] {
    let b: Buf = mk();
    let c: Buf = b.clear();
    term;
};
"#;
        let e = check(src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);
    }
    #[test]
    fn let_declared_type_mismatch_errors() {
        let src = r#"
node probe [true][true] {
    let n: Int = "hello";
    term;
};
"#;
        let e = check(src);
        assert!(e.is_err(), "expected let type-mismatch error, got: {:?}", e);
    }

    #[test]
    fn top_level_let_initializer_checked() {
        let src = r#"
let s: Int = "hello";
node probe [true][true] { term; };
"#;
        let e = check(src);
        assert!(
            e.is_err(),
            "expected top-level let type-mismatch error, got: {:?}",
            e
        );
    }

    #[test]
    fn term_must_match_declared_return() {
        let src = r#"
defn f() -> Int { term "hello"; };
"#;
        let e = check(src);
        assert!(
            e.is_err(),
            "expected term/return type-mismatch error, got: {:?}",
            e
        );
    }

    #[test]
    fn call_arg_must_match_param() {
        let src = r#"
defn takes_int(x: Int) -> Int { term x; };
node probe [true][true] {
    let r: Int = takes_int("hello");
    term;
};
"#;
        let e = check(src);
        assert!(
            e.is_err(),
            "expected call-arg type-mismatch error, got: {:?}",
            e
        );
    }

    #[test]
    fn numeric_literal_coerces_to_float() {
        // `let f: Float = 5` remains legal via numeric literal construction.
        let src = r#"
let f: Float = 5;
node probe [f >= 0.0][true] { term; };
"#;
        let e = check(src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);
    }
    #[test]
    fn generic_struct_and_constructor() {
        let src = r#"
struct ListBuffer<T> {
    data: Ptr<T>;
    cap: Int;
};
let lb: ListBuffer<Int> = ListBuffer { data: 0 as Ptr<Int>, cap: 8 };
node probe [lb.cap >= 0][true] { term; };
"#;
        let e = check(src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);
    }

    #[test]
    fn generic_enum_parses() {
        // Enum DECLARATION with type params parses (variant construction /
        // pattern-matching is part of the collections rewrite, A9).
        let src = r#"
enum Option<T> {
    Some(T),
    None
};
let o: Int = 0;
node probe [o >= 0][true] { term; };
"#;
        let e = check(src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);
    }

    #[test]
    fn struct_literal_bare_shorthand() {
        let src = r#"
struct Arena { base: Ptr<Int>; offset: Int; }
let base: Ptr<Int> = 0 as Ptr<Int>;
let offset: Int = 0;
defn mk() -> Arena { term Arena { base, offset }; };
node probe [offset >= 0][true] { term; };
"#;
        let e = check(src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);
    }

    #[test]
    fn member_body_type_error_caught() {
        let src = r#"
obj Stack { len: Int; txn push(val: Int) [len < 8][len <= 8] { len = "hello"; term; }; }
let st: Stack = Stack();
node probe [true][true] { st.push(5); term; };
"#;
        let e = check(src);
        assert!(e.is_err(), "expected member-body type error, got: {:?}", e);
    }

    #[test]
    fn member_body_with_self_slots_resolves() {
        let src = r#"
obj Stack {
    data: Int[8];
    len: Int;
    txn push(val: Int) [len < 8][len <= 8] {
        data[len] = val;
        len = len + 1;
        term;
    };
}
let st: Stack = Stack();
node probe [st.len <= 8][true] { st.push(5); term; };
"#;
        let e = check(src);
        assert!(e.is_ok(), "expected OK, got: {:?}", e);
    }

    // ── init kind semantics (2026-08-09, Phase 2) ─────────────────────

    #[test]
    fn state_seed_is_private_to_each_body() {
        let universe = TypeUniverse::new();
        let globals = GlobalBindings::new(
            HashMap::from([("counter".into(), Type::int()), ("pin".into(), Type::int())]),
            HashMap::from([("limit".into(), Type::int())]),
            &HashSet::from(["pin".into()]),
        );
        let mut first = TypecheckContext::new(&universe);
        globals.install(&mut first);
        assert!(first.init_names.remove("limit"));
        first.bind_mutable_parameters(&[("local".into(), Type::int())]);
        first.bindings.remove("counter");
        let mut second = TypecheckContext::new(&universe);
        globals.install(&mut second);
        assert_eq!(second.bindings.get("counter"), Some(&Type::int()));
        assert!(second.is_mutable_location("counter"));
        assert!(!second.bindings.contains_key("local"));
        assert!(!second.is_mutable_location("local"));
        for name in ["limit", "pin"] {
            assert!(second.init_names.contains(name));
            assert!(!second.is_mutable_location(name));
        }
    }

    #[test]
    fn member_state_seed_respects_input_pins() {
        let source = |body: &str| {
            format!(
                "trg sensor @ 0x1000;
             obj Counter {{
                 value: Int;
                 txn tick [value == 0][true] {{ {body} term; }}
             }}"
            )
        };
        check(&source("value = sensor;")).expect("member can read an input pin");
        let errors = check(&source("sensor = value;")).expect_err("member cannot drive a pin");
        assert!(
            errors.iter().any(|e| e.to_string().contains("input pin")),
            "{errors:?}"
        );
    }

    #[test]
    fn member_state_seed_respects_init_bindings() {
        let source = |body: &str| {
            format!(
                "init limit: Int = 3;
             obj Counter {{
                 value: Int;
                 txn tick [value == 0][true] {{ {body} term; }}
             }}"
            )
        };
        check(&source("value = limit;")).expect("member can read an init");
        let errors = check(&source("limit = value;")).expect_err("member cannot reseed an init");
        assert!(
            errors.iter().any(|e| e.to_string().contains("immutable")),
            "{errors:?}"
        );
    }

    #[test]
    fn init_read_is_legal_but_assign_is_an_error() {
        // An init seeds once and is immutable — reading it anywhere is fine,
        // writing to it is a compile error.
        let src = r#"
init BufSize: Int = 64;
let fired: Int = 0;
node go [fired == 0][fired == 1] {
    let x: Int = BufSize;
    fired = fired + 1;
    term;
};
"#;
        assert!(check(src).is_ok(), "reads of an init must typecheck");
        let src = r#"
init BufSize: Int = 64;
let fired: Int = 0;
node go [fired == 0][fired == 1] {
    BufSize = 128;
    fired = fired + 1;
    term;
};
"#;
        let err = check(src).unwrap_err();
        assert!(
            err.iter()
                .any(|e| format!("{}", e).contains("immutable for the run")),
            "expected init-reassign error, got {:?}",
            err
        );
    }

    #[test]
    fn init_arrow_write_is_an_error() {
        let src = r#"
init BufSize: Int = 64;
let fired: Int = 0;
node go [fired == 0][fired == 1] {
    BufSize <- 128;
    fired = fired + 1;
    term;
};
"#;
        let err = check(src).unwrap_err();
        assert!(
            err.iter()
                .any(|e| format!("{}", e).contains("immutable for the run")),
            "expected init-arrow error, got {:?}",
            err
        );
    }

    #[test]
    fn init_shadowed_by_let_is_an_error() {
        let src = r#"
init BufSize: Int = 64;
let fired: Int = 0;
node go [fired == 0][fired == 1] {
    let BufSize: Int = 8;
    fired = fired + 1;
    term;
};
"#;
        let err = check(src).unwrap_err();
        assert!(
            err.iter()
                .any(|e| format!("{}", e).contains("shadows an `init`")),
            "expected init-shadow error, got {:?}",
            err
        );
    }

    #[test]
    fn duplicate_init_declaration_is_an_error() {
        let src = r#"
init BufSize: Int = 64;
init BufSize: Int = 128;
let fired: Int = 0;
node go [fired == 0][fired == 1] { fired = fired + 1; term; };
"#;
        let err = check(src).unwrap_err();
        assert!(
            err.iter()
                .any(|e| format!("{}", e).contains("duplicate `init`")),
            "expected duplicate-init error, got {:?}",
            err
        );
    }

    #[test]
    fn init_after_beginprogram_is_an_error() {
        let src = r#"
node entry [beginprogram][i == 4] {
    let i: Int = 0;
    i = i + 1;
    term;
};
init BufSize: Int = 64;
"#;
        let err = check(src).unwrap_err();
        assert!(
            err.iter()
                .any(|e| format!("{}", e).contains("after a beginprogram")),
            "expected late-init error, got {:?}",
            err
        );
    }

    #[test]
    fn init_and_beginprogram_coexist_when_ordered() {
        let src = r#"
init BufSize: Int = 64;
node entry [beginprogram][i == 4] {
    let i: Int = 0;
    i = i + 1;
    let x: Int = BufSize;
    term;
};
"#;
        assert!(
            check(src).is_ok(),
            "init before beginprogram must typecheck"
        );
    }

    #[test]
    fn init_consume_is_an_error() {
        // An init is not a mutable location — `~` consume of it is rejected.
        let src = r#"
init BufSize: Int = 64;
let fired: Int = 0;
node go [fired == 0][fired == 1] {
    let x: Int = 0;
    x ~= BufSize;
    fired = fired + 1;
    term;
};
"#;
        let err = check(src).unwrap_err();
        assert!(
            err.iter()
                .any(|e| format!("{}", e).contains("cannot consume a constant")),
            "expected init-consume error, got {:?}",
            err
        );
    }

    // ── 2026-08-09 (Phase 12, SPEC §19.3): optional-frgn::Available ──

    #[test]
    fn optional_frgn_available_is_bool() {
        // `feature::Available` on an `optional frgn` is a Bool descriptor.
        let src = r#"
optional frgn feature(x: Int) -> Int from #System;
let fired: Int = 0;
node go [fired == 0][fired == 1] {
    let avail: Bool = feature::Available;
    fired = fired + 1;
    term;
};
"#;
        assert!(
            check(src).is_ok(),
            "an optional-frgn `::Available` reflect must typecheck as Bool"
        );
    }

    #[test]
    fn available_on_non_optional_frgn_is_an_error() {
        // `::Available` is valid only on an `optional frgn` (a non-optional
        // frgn is always available).
        let src = r#"
frgn feature(x: Int) -> Int from #System;
let fired: Int = 0;
node go [fired == 0][fired == 1] {
    let avail: Bool = feature::Available;
    fired = fired + 1;
    term;
};
"#;
        let err = check(src).unwrap_err();
        assert!(
            err.iter()
                .any(|e| format!("{}", e).contains("only on an `optional frgn`")),
            "non-optional::Available must error, got {:?}",
            err
        );
    }

    /// 2026-10-06 (BUGS.md "List<T> + List<T> silently miscompiles"): `+` on
    /// two lists must resolve to the stdlib `iter_chain` as a DECLARED Function
    /// so `elaborate_ops` rewrites the operator into a call. The old binding was
    /// `OpBinding::Intrinsic("list_concat")` — a name with no lowering in either
    /// engine — so `elaborate_ops` (Function-only) left the `BinaryOp` in place,
    /// codegen emitted integer `add` over two list handles, and `check` AND
    /// `build` both succeeded on a program that printed count=1 and element
    /// 188769584955600. Both halves are asserted here: the call appears AND no
    /// `+` survives over the list operands.
    #[test]
    fn list_plus_list_elaborates_to_stdlib_iter_chain() {
        let src = r#"
import "std/collections.bv";
import "std/iterator.bv";
defn concat_demo() -> List<Int> {
    let a: List<Int> = [1, 2];
    let b: List<Int> = [3];
    term a + b;
};
"#;
        let (items, _universe) = crate::library::parse_and_check("list_concat_elab.bv", src)
            .expect("List + List must typecheck and elaborate");
        let mut calls: Vec<String> = Vec::new();
        let mut add_ops: usize = 0;
        for item in &items {
            let TopLevel::Definition(d) = item else {
                continue;
            };
            if d.name != "concat_demo" {
                continue;
            }
            crate::ast::visit::walk_stmts(&d.body, &mut |e| match e {
                Expr::Call(name, _, _) => calls.push(name.clone()),
                Expr::BinaryOp(crate::ast::BinaryOpKind::Add, _, _) => add_ops += 1,
                _ => {}
            });
        }
        assert!(
            calls.iter().any(|c| c == "iter_chain"),
            "`+` must elaborate into a call to the stdlib iter_chain, got calls: {calls:?}"
        );
        assert_eq!(add_ops, 0, "no `+` may survive over list operands");
    }

    #[test]
    fn foreach_element_binding_survives_operator_elaboration() {
        let source = r#"
import "std/collections.bv";
import "std/iterator.bv";
defn collect_strings() -> List<String> {
    let result: List<String> = [];
    foreach index in 0..3 { result += [index as String]; };
    term result;
};
"#;
        let (items, _) = crate::library::parse_and_check("foreach_concat.bv", source).unwrap();
        let mut concatenates = 0;
        for item in &items {
            let TopLevel::Definition(defn) = item else {
                continue;
            };
            if defn.name != "collect_strings" {
                continue;
            }
            crate::ast::visit::walk_stmts(&defn.body, &mut |expr| {
                if matches!(expr, Expr::Call(name, _, _) if name == "iter_chain") {
                    concatenates += 1;
                }
            });
        }
        assert_eq!(
            concatenates, 1,
            "loop elements must resolve declared collection operations"
        );
    }

    #[test]
    fn match_payload_binding_survives_nested_foreach_elaboration() {
        let source = r#"
import "std/collections.bv";
import "std/iterator.bv";
enum Batch { Values(List<Int>), Empty };
defn render(batch: Batch) -> List<String> {
    match batch {
        Values(values) => {
            let result: List<String> = [];
            foreach value in values { result += [value as String]; };
            term result;
        },
        Empty => { let result: List<String> = []; term result; }
    };
};
"#;
        let (items, _) = crate::library::parse_and_check("payload_foreach.bv", source).unwrap();
        let mut found = false;
        for item in &items {
            let TopLevel::Definition(defn) = item else {
                continue;
            };
            if defn.name != "render" {
                continue;
            }
            crate::ast::visit::walk_stmts(&defn.body, &mut |expr| {
                if matches!(expr, Expr::Call(name, _, _) if name == "iter_chain") {
                    found = true;
                }
            });
        }
        assert!(
            found,
            "enum payload element types must reach declared collection operators"
        );
    }

    /// 2026-10-06: the gate the rewrite must NOT open — mismatched element
    /// types fall through to the ordinary `InvalidOperation` diagnostic instead
    /// of reaching an unchecked call rewrite.
    #[test]
    fn list_plus_list_element_mismatch_is_an_error() {
        let src = r#"
import "std/collections.bv";
import "std/iterator.bv";
defn bad_concat() -> List<Int> {
    let a: List<Int> = [1];
    let b: List<String> = ["x"];
    term a + b;
};
"#;
        let err = crate::library::parse_and_check("list_concat_mismatch.bv", src)
            .expect_err("element-type mismatch must be rejected");
        assert!(
            err.contains("invalid operation"),
            "must report the operator error, got: {err}"
        );
    }
}

#[cfg(test)]
mod phase3_tests {
    use super::*;

    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }

    fn err_is(src: &str, needle: &str) -> bool {
        match check(src) {
            Err(errs) => errs.iter().any(|e| format!("{}", e).contains(needle)),
            Ok(()) => false,
        }
    }

    // 2026-08-01 (Phase 3): the move pass — reading a consumed local is a
    // use-after-move compile error.

    #[test]
    fn use_after_move_is_an_error() {
        let src = r#"
            defn f(a: Int, b: Int) -> Int {
                a ~= b;
                term a + b;
            };
        "#;
        assert!(err_is(src, "consumed"), "reading b after a ~= b must error");
    }

    #[test]
    fn reassignment_revives_a_consumed_local() {
        let src = r#"
            defn f(a: Int, b: Int) -> Int {
                a ~= b;
                b = 7;
                term a + b;
            };
        "#;
        assert!(check(src).is_ok(), "reassigning b revives it");
    }

    #[test]
    fn cannot_consume_a_constant() {
        let src = r#"
            defn f(a: Int) -> Int {
                term a ~+ 5;
            };
        "#;
        assert!(err_is(src, "cannot consume a constant"));
    }

    #[test]
    fn cannot_consume_a_literal_lvalue() {
        let src = r#"
            defn f() -> Int {
                let x: Int = 5;
                term x ~= 3;
            };
        "#;
        // `x ~= 3` consumes the literal 3 — a compile error.
        assert!(err_is(src, "cannot consume a constant"));
    }

    #[test]
    fn arrow_insert_typechecks() {
        // A plain-copy arrow on scalars typechecks like an assignment.
        let src = r#"
            defn f(a: Int, b: Int) -> Int {
                a <- b;
                term a;
            };
        "#;
        assert!(check(src).is_ok());
    }

    #[test]
    fn arrow_discard_typechecks() {
        let src = r#"
            defn f(a: Int) -> Int {
                <- a;
                term a;
            };
        "#;
        assert!(check(src).is_ok());
    }
}

#[cfg(test)]
mod phase4_tests {
    use super::*;

    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }

    // 2026-08-01 (Phase 4): the stream symbols — `#StdOut` accepts any value,
    // `#StdErr` requires a String.

    #[test]
    fn stdout_stream_accepts_any_value() {
        let src = r#"
            defn f(a: Int) -> Int {
                #StdOut <- a;
                term a;
            };
        "#;
        assert!(check(src).is_ok());
    }

    #[test]
    fn stderr_stream_requires_string() {
        let src = r#"
            defn f(a: Int) -> Int {
                #StdErr <- a;
                term a;
            };
        "#;
        assert!(
            check(src).is_err(),
            "#StdErr <- Int must be rejected (String only)"
        );
    }

    #[test]
    fn std_in_is_a_stream_handle_value() {
        let src = r#"
            defn f() -> Int {
                let h: Ptr<Int> = #StdIn;
                term 0;
            };
        "#;
        assert!(check(src).is_ok());
    }
}

#[cfg(test)]
mod phase5_tests {
    use super::*;

    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }

    fn err_is(src: &str, needle: &str) -> bool {
        match check(src) {
            Err(errs) => errs.iter().any(|e| format!("{}", e).contains(needle)),
            Ok(()) => false,
        }
    }

    // 2026-08-01 (Phase 5): `free x;` is a verified contract — a later read
    // is a use-after-free error; reassignment revives x.

    #[test]
    fn free_then_read_is_an_error() {
        let src = r#"
            defn f(a: Int) -> Int {
                free a;
                term a;
            };
        "#;
        assert!(err_is(src, "consumed"), "reading a after free a must error");
    }

    #[test]
    fn free_then_reassign_revives() {
        let src = r#"
            defn f(a: Int) -> Int {
                free a;
                a = 7;
                term a;
            };
        "#;
        assert!(check(src).is_ok());
    }

    #[test]
    fn cannot_free_an_immutable_local() {
        let src = r#"
            defn f() -> Int {
                let x: Int = 5;
                free x;
                term 0;
            };
        "#;
        // `free x` on an immutable defn-local — not a mutable location.
        assert!(err_is(src, "cannot free a constant"));
    }

    #[test]
    fn keep_on_unknown_name_errors() {
        let src = r#"
            defn f() -> Int {
                keep nope;
                term 0;
            };
        "#;
        assert!(check(src).is_err(), "keep of an unknown name must error");
    }

    /// 2026-08-06 (Phase 7): `#b"..."` is a Data byte literal; `#r"..."` a String.
    #[test]
    fn byte_literal_is_blob_raw_string_is_string() {
        let ok = r#"
node start [true][false] {
    let b: Blob = #b"\x89PNG";
    let r: String = #r"a\tb";
    term;
};
"#;
        assert!(check(ok).is_ok(), "a #b literal must type as Data");
        let bad = r#"
node start [true][false] {
    let s: String = #b"\x89";
    term;
};
"#;
        assert!(
            check(bad).is_err(),
            "#b must NOT type as String (it is a raw Data literal)"
        );
    }

    /// 2026-08-15 (coll plan §3.2): `coll` declarations validate their sequence
    /// member and compiler-owned length/capacity.
    #[test]
    fn coll_requires_one_sequence_member() {
        let ok = r#"
coll struct Fixed { data: Int[4]; };
coll obj MyQueue { data: Ptr<Int>; };
node start [true][false] { term; };
"#;
        assert!(check(ok).is_ok(), "coll with one sequence member must type");
        let bad = r#"
coll obj TwoSeq { a: Ptr<Int>; b: Ptr<Int>; };
node start [true][false] { term; };
"#;
        assert!(
            check(bad).is_err(),
            "coll with two sequence members must error"
        );
    }

    /// 2026-08-15 (coll plan §3.2): `coll struct` is fixed `T[N]` only; a
    /// `Ptr<T>` member errors this slice. Length/capacity are compiler-owned.
    #[test]
    fn coll_struct_fixed_array_only_and_len_is_compiler_owned() {
        let ptr_backed = r#"
coll struct P { data: Ptr<Int>; };
node start [true][false] { term; };
"#;
        assert!(
            check(ptr_backed).is_err(),
            "coll struct Ptr<T> member must error (fixed T[N] only)"
        );
        let has_len = r#"
coll obj L { data: Ptr<Int>; len: Int; };
node start [true][false] { term; };
"#;
        assert!(
            check(has_len).is_err(),
            "coll declaring a len field must error (compiler-owned)"
        );
        let has_cap = r#"
coll obj C { data: Ptr<Int>; cap: Int; };
node start [true][false] { term; };
"#;
        assert!(
            check(has_cap).is_err(),
            "coll declaring a cap field must error (compiler-owned)"
        );
    }

    /// 2026-08-15 (coll plan §3.4): a `coll obj` accepts empty AND non-empty list
    /// literals, `<-` push, indexing, and `foreach` — the scaffolded op surface.
    #[test]
    fn coll_obj_lifecycle_typechecks() {
        let ok = r#"
coll obj MyQueue { data: Ptr<Int>; };
let done: Int = 0;
node go [done == 0][done == 1] {
    let q: MyQueue = [];
    q <- 10;
    q <- 20;
    let n: Int = q.Count#();
    let f: Int = q[0];
    term;
};
"#;
        assert!(
            check(ok).is_ok(),
            "coll obj empty-init + push + Count# + index must type"
        );
        let lit = r#"
coll obj MyQueue { data: Ptr<Int>; };
let done: Int = 0;
node go [done == 0][done == 1] {
    let q: MyQueue = [5, 6];
    let sum: Int = 0;
    foreach x in q { sum = sum + x; }
    term;
};
"#;
        assert!(
            check(lit).is_ok(),
            "coll obj literal-init + foreach must type"
        );
    }

    /// 2026-08-15 (coll plan §3.7): a coll obj with a NESTED buffer sequence
    /// member (`inner: ListBuffer<T>`) — the List shape. The element type is
    /// derived through the buffer's Ptr slot; `<-` push and foreach work.
    #[test]
    fn coll_obj_nested_buffer_lifecycle_typechecks() {
        let ok = r#"
struct Buf<T> { data: Ptr<T>; };
coll obj MyList<T> { inner: Buf<T>; };
let done: Int = 0;
node go [done == 0][done == 1] {
    let xs: MyList<Int> = [10, 20, 30];
    xs <- 40;
    let n: Int = xs.Count#();
    let first: Int = xs[0];
    let sum: Int = 0;
    foreach x in xs { sum = sum + x; }
    term;
};
"#;
        assert!(
            check(ok).is_ok(),
            "nested-buffer coll obj must type (List shape: literal + push + Count + index + foreach)"
        );
    }

    /// 2026-08-16 (Phase 3a): a fixed `coll struct` literal construction typechecks
    /// when the element count fits `T[N]`, iterates, and `::Length`/`Count#`/
    /// `Capacity#` all report N. An OVER-length literal is rejected (the fixed
    /// array cannot hold it — the heap-seq fallback must never fire for a coll
    /// struct).
    #[test]
    fn coll_struct_literal_lifecycle_typechecks() {
        let ok = r#"
coll struct Fixed { data: Int[4]; };
let done: Int = 0;
let total: Int = 0;
node go [done == 0][done == 1] {
    let f: Fixed = [1, 2, 3, 4];
    let len: Int = f::Length;
    let n: Int = f.Count#();
    let cap: Int = Capacity#(f);
    let one: Int = f.data[1];
    let sum: Int = 0;
    foreach v in f { sum = sum + v; }
    total = len + n + cap + one + sum;
    done = 1;
    term;
};
"#;
        let errs = check(ok);
        assert!(
            errs.is_ok(),
            "fixed coll struct literal + Length + Count# + Capacity# + field read + foreach must type; got: {:?}",
            errs
        );
        let empty_ok = r#"
coll struct Fixed { data: Int[4]; };
let done: Int = 0;
node go [done == 0][done == 1] {
    let f: Fixed = [];
    term;
};
"#;
        assert!(
            check(empty_ok).is_ok(),
            "an empty literal for a fixed coll struct must type (length == capacity == N)"
        );
        let oversize = r#"
coll struct Fixed { data: Int[2]; };
let done: Int = 0;
node go [done == 0][done == 1] {
    let f: Fixed = [1, 2, 3];
    term;
};
"#;
        assert!(
            check(oversize).is_err(),
            "an over-length literal for a fixed coll struct must be a type error"
        );
    }

    /// 2026-08-16 (Phase 3b): a GENERIC `coll struct Fixed<T, N> { data: T[N] }`
    /// with a concrete application `Fixed<Int, 4>` typechecks the literal, the op
    /// surface (Count#/Capacity#/foreach), and field access — the const generic
    /// N resolves to the fixed capacity. An over-length literal on the generic is
    /// still rejected.
    #[test]
    fn coll_struct_generic_const_dimension_typechecks() {
        let ok = r#"
coll struct Fixed<T, N> { data: T[N]; };
let done: Int = 0;
let total: Int = 0;
node go [done == 0][done == 1] {
    let f: Fixed<Int, 4> = [1, 2, 3, 4];
    let n: Int = f.Count#();
    let cap: Int = Capacity#(f);
    let one: Int = f.data[1];
    let sum: Int = 0;
    foreach v in f { sum = sum + v; }
    total = n + cap + one + sum;
    done = 1;
    term;
};
"#;
        assert!(
            check(ok).is_ok(),
            "generic coll struct literal + Count# + Capacity# + field + foreach must type"
        );
        let oversize = r#"
coll struct Fixed<T, N> { data: T[N]; };
let done: Int = 0;
node go [done == 0][done == 1] {
    let f: Fixed<Int, 2> = [1, 2, 3];
    term;
};
"#;
        assert!(
            check(oversize).is_err(),
            "an over-length literal for a generic fixed coll must be a type error"
        );
    }

    /// 2026-08-15 (coll plan §3.4.6): `::Length` on a `coll` type is stored-length
    /// reflection (the hidden `len` slot) — it types as Int, like `Count#`.
    #[test]
    fn coll_length_reflection_typechecks() {
        let ok = r#"
struct Buf<T> { data: Ptr<T>; };
coll obj MyList<T> { inner: Buf<T>; };
let done: Int = 0;
node go [done == 0][done == 1] {
    let xs: MyList<Int> = [5, 6, 7];
    let len: Int = xs::Length;
    let n: Int = xs.Count#();
    term;
};
"#;
        assert!(
            check(ok).is_ok(),
            "coll::Length must type as Int (stored hidden len slot)"
        );
        let non_coll = r#"
obj Plain { data: Ptr<Int>; };
let done: Int = 0;
node go [done == 0][done == 1] {
    let p: Plain = Plain { data: Malloc#(64) as Ptr<Int> };
    let len: Int = p::Length;
    term;
};
"#;
        assert!(
            check(non_coll).is_err(),
            "non-coll obj::Length must error (no compiler-owned length)"
        );
    }

    /// 2026-08-16 (Phase 3e, SPEC §17.1): `Bit<N>` ↔ `Bits` unification — the bare
    /// `Bits` is the FLEXIBLE bit type (Type::Bits(0)), and it accepts a value of
    /// any `Bit<N>`; a declared `Bit<N>` pins an inferred flexible width. This is
    /// the "Bit<N> unified, no separate Bits" hierarchy fact.
    #[test]
    fn bit_n_and_bits_unify() {
        let ok = r#"
let done: Int = 0;
node go [done == 0][done == 1] {
    let b: Bit<8> = 0xFF as Bit<8>;
    let bs: Bits = b;
    let b2: Bit<16> = 0xFFFF as Bit<16>;
    let bs2: Bits = b2;
    done = 1;
    term;
};
"#;
        assert!(
            check(ok).is_ok(),
            "Bits must accept any Bit<N> value (flexible-width unification)"
        );
        let pinned = r#"
let done: Int = 0;
node go [done == 0][done == 1] {
    let b: Bit<8> = 0xFF as Bit<8>;
    let bs: Bits = b;
    let p: Bit<8> = bs;
    done = 1;
    term;
};
"#;
        assert!(
            check(pinned).is_ok(),
            "a declared Bit<N> must pin an inferred flexible Bits value"
        );
    }

    /// 2026-08-16 (Phase 3e, SPEC §17.1): the Data reflective floor — a value
    /// observes as raw storage via compile-time descriptor reflection
    /// (`::Type`/`::Bytes`/`::Alignment`). A `coll struct` value and a Blob
    /// both reflect; `Blob::Length` is the byte header.
    #[test]
    fn data_reflective_floor_typechecks() {
        let ok = r#"
coll struct Fixed { data: Int[4]; };
let done: Int = 0;
node go [done == 0][done == 1] {
    let f: Fixed = [1, 2, 3, 4];
    let t: Int = f::Type;
    let sz: Int = f::Bytes;
    let al: Int = f::Alignment;
    let blob: Blob = "abc" as Blob;
    let len: Int = blob::Length;
    done = t + sz + al + len;
    term;
};
"#;
        assert!(
            check(ok).is_ok(),
            "Data-floor reflection must type (descriptor reflection + Blob stored length)"
        );
    }

    /// 2026-08-16 (hashmap redesign, plan 2026-08-16-hashmap-redesign.md): a
    /// hand-written `obj` (no `coll` keyword) gets the collection op surface via
    /// declared ops — `op Count` makes `Count#` type, `op Init` makes the seed
    /// construction (`let m: MiniMap = 0`) type, and member methods type. LITERAL
    /// construction is opt-in: an obj declaring the construction ops accepts
    /// `[...]`.
    #[test]
    fn hashmap_op_surface_and_literal_construction_typechecks() {
        let ok = r#"
struct Pair { key: Int; val: Int; };
obj MiniMap {
    keys: Ptr<Int>;
    vals: Ptr<Int>;
    occupied: Ptr<Int>;
    count: Int;
    cap: Int;
    op InsertAt: insert(#Lh, #Rh);
    op ExtractFrom: remove(#Rh);
    op CopyFrom: get(#Rh);
    op Init: init(#Lh, #Rh);
    op Count() -> Int { term count; };
    txn init(v: Int) [v >= 0][v >= 0] {
        keys = Malloc#(256 * 8) as Ptr<Int>;
        vals = Malloc#(256 * 8) as Ptr<Int>;
        occupied = Malloc#(256 * 8) as Ptr<Int>;
        cap = 256;
        count = 0;
    };
    txn insert(p: Pair) [count < cap][count <= cap] {
        when cap <= 0 { trap; };
        let h: Int = (p.key as Int) % cap;
        keys[h] = p.key;
        vals[h] = p.val;
        occupied[h] = 1;
        count = count + 1;
    };
    defn get(key: Int) -> Int [count > 0][count >= 0] {
        when cap <= 0 { trap; };
        let h: Int = (key as Int) % cap;
        term vals[h];
    };
    defn contains(key: Int) -> Bool {
        when cap <= 0 { trap; };
        let h: Int = (key as Int) % cap;
        term occupied[h] == 1;
    };
};
let done: Int = 0;
let total: Int = 0;
node go [done == 0][done == 1] {
    let m: MiniMap = 0;
    let p: Pair = Pair { key: 1, val: 10 };
    m.insert(p);
    let g: Int = m.get(1);
    let c: Bool = m.contains(1);
    let n: Int = m.Count#();
    total = g + (c as Int) + n;
    done = 1;
    term;
};
"#;
        assert!(
            check(ok).is_ok(),
            "obj seed init + op Count + member methods must type (op-driven surface)"
        );
        let lit = r#"
struct Pair { key: Int; val: Int; };
obj MiniMap {
    keys: Ptr<Int>;
    vals: Ptr<Int>;
    occupied: Ptr<Int>;
    count: Int;
    cap: Int;
    op InsertAt: insert(#Lh, #Rh);
    op Init: init(#Lh, #Rh);
    op Count() -> Int { term count; };
    txn init(v: Int) [v >= 0][v >= 0] {
        keys = Malloc#(256 * 8) as Ptr<Int>;
        vals = Malloc#(256 * 8) as Ptr<Int>;
        occupied = Malloc#(256 * 8) as Ptr<Int>;
        cap = 256;
        count = 0;
    };
    txn insert(p: Pair) [count < cap][count <= cap] {
        when cap <= 0 { trap; };
        let h: Int = (p.key as Int) % cap;
        keys[h] = p.key;
        vals[h] = p.val;
        occupied[h] = 1;
        count = count + 1;
    };
};
let done: Int = 0;
node go [done == 0][done == 1] {
    let m: MiniMap = [Pair { key: 1, val: 10 }];
    done = 1;
    term;
};
"#;
        assert!(
            check(lit).is_ok(),
            "an obj declaring construction ops must accept a list literal (opt-in)"
        );
    }

    /// 2026-08-15 (coll plan §3.2, ambiguity #2): `op Grow`/`op Shrink` bindings
    /// take the collection handle only (`#Lh`); a two-arg form is an error.
    #[test]
    fn coll_grow_binding_is_handle_only() {
        let ok = r#"
coll obj MyQueue {
    data: Ptr<Int>;
    op Grow: grow(#Lh);
};
node start [true][false] { term; };
"#;
        assert!(check(ok).is_ok(), "handle-only op Grow must type");
        let bad = r#"
coll obj MyQueue {
    data: Ptr<Int>;
    op Grow: grow(#Lh, #Rh);
};
node start [true][false] { term; };
"#;
        assert!(
            check(bad).is_err(),
            "two-arg op Grow must error (handle-only)"
        );
    }

    /// 2026-08-17 (tuple correctness): tuple destructure and numeric field access
    /// typecheck; a tuple value flows through a defn param/return.
    #[test]
    fn tuple_destructure_and_field_access_typechecks() {
        let ok = r#"
defn add(p: (Int, Int)) -> Int { term p.0 + p.1; };
let done: Int = 0;
node go [done == 0][done == 1] {
    let t: (Int, Int) = (1, 2);
    let (a, b) = t;
    let s: Int = a + b + t.0 + t.1 + add(t);
    done = s;
    term;
};
"#;
        assert!(
            check(ok).is_ok(),
            "tuple destructure + numeric field access + tuple param must type"
        );
    }

    /// 2026-08-17 (hashmap tuple core): the HashMap op surface — seed init,
    /// tuple insert, get/contains/remove by key, Count# — typechecks. The map is
    /// declared INLINE (the typechecker test harness has no stdlib).
    #[test]
    fn hashmap_tuple_core_typechecks() {
        let ok = r#"
obj MiniMap<K, V> {
    keys: Ptr<K>;
    vals: Ptr<V>;
    occupied: Ptr<Int>;
    count: Int;
    cap: Int;
    op InsertAt: insert(#Lh, #Rh);
    op ExtractFrom: remove(#Rh);
    op CopyFrom: get(#Rh);
    op Init: init(#Lh, #Rh);
    op Count() -> Int { term count; };
    txn init(v: K) [true][count == 0] {
        keys = Malloc#(256 * 8) as Ptr<K>;
        vals = Malloc#(256 * 8) as Ptr<V>;
        occupied = Malloc#(256 * 8) as Ptr<Int>;
        cap = 256;
        count = 0;
    };
    txn insert(e: (K, V)) [count < cap][count <= cap] {
        when cap <= 0 { trap; };
        let (k, v) = e;
        let h: Int = (k as Int) % cap;
        keys[h] = k;
        vals[h] = v;
        occupied[h] = 1;
        count = count + 1;
    };
    defn get(key: K) -> V [count > 0][count >= 0] {
        when cap <= 0 { trap; };
        let h: Int = (key as Int) % cap;
        term vals[h];
    };
    defn contains(key: K) -> Bool {
        when cap <= 0 { trap; };
        let h: Int = (key as Int) % cap;
        term occupied[h] == 1;
    };
};
let done: Int = 0;
node go [done == 0][done == 1] {
    let m: MiniMap<Int, Int> = 0;
    m.insert((1, 10));
    let g: Int = m.get(1);
    let c: Bool = m.contains(1);
    let n: Int = m.Count#();
    done = g + (c as Int) + n;
    term;
};
"#;
        assert!(
            check(ok).is_ok(),
            "HashMap tuple insert + get/contains/Count# must type"
        );
    }

    // ── 2026-08-22 (spec-conformance plan Phase 4): match semantics ──────────

    #[test]
    fn exhaustive_sum_match_without_wildcard_typechecks() {
        let src = r#"
defn pick(v: Int | String) -> Int {
    term match v {
        n: Int => n,
        s: String => 7,
    };
};
"#;
        check(src).expect("closed sum covered member-for-member must typecheck");
    }

    #[test]
    fn match_guard_must_typecheck_as_bool() {
        let src = r#"
defn f(x: Int) -> Int {
    term match x {
        _ when x => 1,
        _ => 0,
    };
};
"#;
        let errs = check(src).expect_err("an Int guard must not be treated as truthiness");
        let text = format!("{:?}", errs);
        assert!(
            text.contains("guard condition") && text.contains("Bool"),
            "expected a Bool guard diagnostic, got: {text}"
        );
    }

    #[test]
    fn guarded_wildcard_does_not_close_match_coverage() {
        let src = r#"
defn f(x: Int) -> Int {
    term match x {
        _ when x > 0 => 1,
    };
};
"#;
        let errs = check(src).expect_err("guarded wildcard cannot be an exhaustive fallback");
        let text = format!("{:?}", errs);
        assert!(
            text.contains("non-exhaustive") && text.contains("trailing `_ =>`"),
            "expected non-exhaustive diagnostic, got: {text}"
        );
    }

    #[test]
    fn non_exhaustive_sum_match_lists_missing_member() {
        let src = r#"
defn pick(v: Int | String) -> Int {
    term match v {
        n: Int => n,
    };
};
"#;
        let errs = check(src).expect_err("missing String arm must fail");
        let text = format!("{:?}", errs);
        assert!(
            text.contains("String"),
            "must name the uncovered member: {}",
            text
        );
    }

    #[test]
    fn duplicate_typed_binding_is_unreachable() {
        let src = r#"
defn pick(v: Int | String) -> Int {
    term match v {
        n: Int => n,
        m: Int => m,
        _ => 0,
    };
};
"#;
        let errs = check(src).expect_err("second Int binding is dead");
        let text = format!("{:?}", errs);
        assert!(text.contains("unreachable"), "{}", text);
    }

    #[test]
    fn typed_binding_of_non_member_rejected() {
        let src = r#"
defn pick(v: Int | String) -> Int {
    term match v {
        f: Float => 1,
        _ => 0,
    };
};
"#;
        let errs = check(src).expect_err("Float is not a member of Int | String");
        let text = format!("{:?}", errs);
        assert!(text.contains("not a member"), "{}", text);
    }

    #[test]
    fn open_scrutinee_requires_fallback() {
        let src = r#"
defn pick(v: Int) -> Int {
    term match v {
        0 => 10,
        1 => 11,
    };
};
"#;
        let errs = check(src).expect_err("int domain is open; `_` required");
        let text = format!("{:?}", errs);
        assert!(text.contains("`_ =>`"), "{}", text);
    }

    #[test]
    fn arm_result_types_must_be_compatible() {
        let src = r#"
defn pick(v: Bool) -> Int {
    term match v {
        true => 1,
        _ => "one",
    };
};
"#;
        let errs = check(src).expect_err("Int vs String arm results");
        let text = format!("{:?}", errs);
        assert!(text.contains("compatible"), "{}", text);
    }

    // ── 2026-08-22 (spec-conformance plan Phase 5): dyn trait objects ─────────

    #[test]
    fn dyn_coercion_requires_asserted_trait() {
        let src = r#"
trait Greeter {
    defn greet(self_name: Int) -> Int;
};
type Dog: Greeter { sound: Int; };
impl Dog { defn greet(self_name: Int) -> Int { term self_name; } };
let d: Dog = Dog { sound: 1 };
let g: dyn Greeter = d;
"#;
        check(src).expect("Dog asserts Greeter; explicit dyn coercion must typecheck");
    }

    #[test]
    fn dyn_coercion_without_asserted_trait_rejected() {
        let src = r#"
trait Greeter {
    defn greet(x: Int) -> Int;
};
type Cat { sound: Int; };
let c: Cat = Cat { sound: 1 };
let g: dyn Greeter = c;
"#;
        let errs = check(src).expect_err("Cat does not assert Greeter");
        let text = format!("{:?}", errs);
        assert!(text.contains("dyn") || text.contains("Greeter"), "{}", text);
    }

    #[test]
    fn implicit_dyn_coercion_never_happens() {
        let src = r#"
trait Greeter { defn greet(x: Int) -> Int; };
type Dog: Greeter { sound: Int; };
defn take(g: Greeter) -> Int { term 0; };
let d: Dog = Dog { sound: 1 };
let r: Int = take(d);
"#;
        let errs = check(src).expect_err("bare trait name is not a type; dyn required");
        let _ = errs;
    }
}

// ── 2026-08-26 (Phase B2): cell member bodies typecheck ────────────────

#[cfg(test)]
mod cell_b2_tests {
    use super::*;

    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }

    #[test]
    fn cell_member_body_type_errors_are_caught() {
        // Before Phase B2 a type error inside a cell txn passed silently —
        // TopLevel::Cell was contract-collected and port-registered only.
        let bad = r#"
cell Meter(period: Int) -> reading: Event<Int> {
    total: Int;
    defn bump(by: Int) -> Bool {
        total = "hello";
        term true;
    };
};
"#;
        let errs = check(bad).unwrap_err();
        assert!(
            errs.iter().any(|e| format!("{e}").contains("type")),
            "string into Int slot must be caught: {errs:?}"
        );

        let good = r#"
cell Meter(period: Int) -> reading: Event<Int> {
    total: Int;
    defn bump(by: Int) -> Bool {
        total = total + by;
        reading <- total;
        term true;
    };
};
defn poke(m: Meter) -> Bool { term m.bump(3); };
"#;
        check(good).expect("well-formed cell + method call must pass");
    }

    /// 2026-08-27 (Slice B): assigning to an @-addressed trigger is an
    /// input-pin violation with the house what/fix diagnostic.
    #[test]
    fn test_mmio_pin_assignment_is_input_pin_error() {
        let err = check(
            "trg sensor @ 0x1000;\n\
                         txn tick [sensor < 9][sensor <= 9] {\n\
                             sensor = 1;\n\
                         }\n",
        )
        .expect_err("pin write must fail");
        let msg = format!("{}", err.first().unwrap());
        assert!(msg.contains("input pin"), "{msg}");
        assert!(msg.contains("observe it"), "{msg}");
    }
}

#[cfg(test)]
mod float16_join_tests {
    //! Float16 ↔ Float category join (plan float16-float-join-and-purge):
    //! literal admission gates + the f16 round-trip exactness function.

    #[test]
    fn f16_round_trip_exactness_table() {
        use super::f32_fits_f16;
        // Exact in f16: zero, small halves/quarters, powers of two.
        assert!(f32_fits_f16(0.0));
        assert!(f32_fits_f16(-0.0));
        assert!(f32_fits_f16(1.5));
        assert!(f32_fits_f16(0.25));
        assert!(f32_fits_f16(2048.0));
        assert!(f32_fits_f16(-65504.0)); // f16 max finite
        // 1e-4: normal-range exponent but 21 mantissa bits — NOT exact.
        assert!(!f32_fits_f16(1.0e-4));
        // Overflow: f16 max is 65504.
        assert!(!f32_fits_f16(65536.0));
        // Mantissa loss: pi's f32 mantissa does not fit 10 bits.
        assert!(!f32_fits_f16(std::f32::consts::PI));
        // Underflow below the smallest f16 subnormal (2^-24).
        assert!(!f32_fits_f16(1.0e-8));
        // The smallest f16 subnormal IS exact.
        assert!(f32_fits_f16(2.0f32.powi(-24)));
    }
}

#[cfg(test)]
mod fundamental_parent_membership_tests {
    use super::*;

    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }

    /// 2026-09-02 (plan fundamental-parent-membership): a bare fundamental
    /// parent confers its category — `MyInt : Int` binds the Int category's
    /// protocol ops (`+` → AddI64#) with no `Int` restatement. The
    /// typechecker derives the category by walking `type_parents` into the
    /// fresh universe's seeded primordials. Undo: revert
    /// `declared_category_of` to the protocols-only walk.
    #[test]
    fn bare_fundamental_parent_confers_protocol_ops() {
        check(
            r#"
type MyInt : Int { };
defn f(a: MyInt, b: MyInt) -> MyInt { term a + b; };
"#,
        )
        .expect("derived Int membership must authorize +");
    }

    /// The walk continues through user typedefs until it reaches the
    /// fundamental — multi-level chains derive too.
    #[test]
    fn multi_level_chain_reaches_the_fundamental() {
        check(
            r#"
type MyInt : Int { };
type MyDerived : MyInt { };
defn f(a: MyDerived, b: MyDerived) -> MyDerived { term a + b; };
"#,
        )
        .expect("chain MyDerived:MyInt:Int must derive Int");
    }

    /// Explicit declarations keep precedence and still work — no regression
    /// for the existing hashword spelling.
    #[test]
    fn explicit_hashword_declaration_still_binds() {
        check(
            r#"
type MyNum : Int { };
defn f(a: MyNum, b: MyNum) -> MyNum { term a + b; };
"#,
        )
        .expect("explicit Int declaration must keep binding");
    }

    /// No membership creep: a Bits-parented type derives no numeric
    /// category, so undeclared arithmetic stays an error.
    #[test]
    fn bits_parent_gains_no_numeric_membership() {
        let err = check(
            r#"
type V4 : Bits { spec MaxBits: 128; };
defn f(a: V4, b: V4) -> V4 { term a + b; };
"#,
        )
        .expect_err("Bits parent must not derive Float/Int membership");
        let msg = format!("{}", err.first().unwrap());
        assert!(
            msg.contains("'+'") || msg.contains("invalid operation"),
            "{msg}"
        );
    }

    /// A Float literal within the target width constructs the type — the
    /// float twin of the int width admission, now firing for typedefs the
    /// fresh universe cannot see (width from the collected `spec MaxBits`).
    #[test]
    fn float_literal_admission_derived_membership() {
        check(
            r#"
type MyHalf : Float { spec MaxBits: 16; };
let x: MyHalf = 0.0;
"#,
        )
        .expect("exact f16 literal must construct");
        check(
            r#"
type MyHalf : Float { spec MaxBits: 16; };
let x: MyHalf = -2048.0;
"#,
        )
        .expect("negated exact literal must construct");
    }

    /// The precision contract: a literal that loses mantissa bits in the
    /// target width is rejected. Regression guard — before the gate fix the
    /// construction path admitted EVERY f32 literal silently.
    #[test]
    fn float_literal_precision_violation_rejected() {
        let err = check(
            r#"
type MyHalf : Float { spec MaxBits: 16; };
let x: MyHalf = 3.14159265;
"#,
        )
        .expect_err("mantissa-loss literal must be rejected");
        let msg = format!("{}", err.first().unwrap());
        assert!(msg.contains("MyHalf"), "{msg}");

        let err = check(
            r#"
type MyHalf : Float { spec MaxBits: 16; };
let x: MyHalf = 65536.0;
"#,
        )
        .expect_err("overflow literal must be rejected");
        assert!(
            format!("{}", err.first().unwrap()).contains("MyHalf"),
            "{err:?}"
        );

        let err = check(
            r#"
type MyHalf : Float { spec MaxBits: 16; };
let x: MyHalf = 0.0001;
"#,
        )
        .expect_err("mantissa-loss literal must be rejected");
        assert!(
            format!("{}", err.first().unwrap()).contains("MyHalf"),
            "{err:?}"
        );

        // 2026-09-02 (plan exponent-notation): the subnormal boundary —
        // unwritable before exponent literals — is now exercised. f16
        // subnormals start at 2^-24: 6.0e-8 underflows (rejected);
        // 2^-24 = 5.9604644775390625e-8 is the smallest EXACT f16 value
        // (admitted).
        let err = check(
            r#"
type MyHalf : Float { spec MaxBits: 16; };
let x: MyHalf = 6.0e-8;
"#,
        )
        .expect_err("subnormal-underflow literal must be rejected");
        assert!(
            format!("{}", err.first().unwrap()).contains("MyHalf"),
            "{err:?}"
        );

        check(
            r#"
type MyHalf : Float { spec MaxBits: 16; };
let x: MyHalf = 5.9604644775390625e-8;
"#,
        )
        .expect("the smallest exact f16 subnormal (2^-24) must be admitted");
    }
}

#[cfg(test)]
mod section_proof_tests {
    use super::*;

    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }

    #[test]
    fn section_defn_direct_alloc_rejected() {
        // section-placed code runs where the default heap may not exist —
        // a direct Malloc# in the body is rejected with the reachable path.
        let src = "section(\".init\") defn startup() -> Int {\n\
                   let p = Malloc#(8);\n\
                   term 42;\n\
                   };\n\
                   node tick [true][n == 42] { n = startup(); term; };\n\
                   let n: Int = 0;\n";
        let e = check(src);
        assert!(e.is_err(), "direct alloc in a sectioned defn must error");
        let msg = format!("{:?}", e);
        assert!(
            msg.contains("startup -> Malloc#"),
            "path in error, got: {msg}"
        );
        assert!(
            msg.contains("must not allocate"),
            "fix in error, got: {msg}"
        );
    }

    #[test]
    fn section_defn_transitive_alloc_rejected() {
        // The proof is transitive: startup -> mid -> helper -> Malloc#.
        let src = "defn helper() -> Int {\n\
                   let p = Malloc#(8);\n\
                   term 1;\n\
                   };\n\
                   defn mid() -> Int {\n\
                   term helper();\n\
                   };\n\
                   section(\".init\") defn startup() -> Int {\n\
                   term mid();\n\
                   };\n\
                   node tick [true][n == 42] { n = startup(); term; };\n\
                   let n: Int = 0;\n";
        let e = check(src);
        assert!(e.is_err(), "transitive alloc must error");
        let msg = format!("{:?}", e);
        assert!(
            msg.contains("startup -> mid -> helper -> Malloc#"),
            "full reachable path in error, got: {msg}"
        );
    }

    #[test]
    fn section_defn_alloc_free_caller_typechecks() {
        // A sectioned defn may CALL an allocating function's NON-reachable
        // siblings freely; and a sectioned defn with no allocation typechecks.
        let src = "section(\".init\") defn startup() -> Int {\n\
                   term 42;\n\
                   };\n\
                   defn elsewhere() -> Int {\n\
                   let p = Malloc#(8);\n\
                   term 1;\n\
                   };\n\
                   node tick [true][n == 42] { n = startup(); term; };\n\
                   let n: Int = 0;\n";
        let e = check(src);
        assert!(e.is_ok(), "unreachable allocators are fine: {:?}", e);
    }
}

#[test]
fn bootstrap_without_contract_is_allowed() {
    // 2026-09-14 (machine-entry plan): a bootstrap node's single bracket
    // group is an OPTIONAL handoff postcondition — absence declares no
    // obligation.
    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }
    let src = "let armed: Bool = false;\n\
                   bootstrap node reset { armed = true; };\n";
    let e = check(src);
    assert!(
        e.is_ok(),
        "bracket-less bootstrap must be allowed, got: {:?}",
        e
    );
}

#[test]
fn bootstrap_written_true_handoff_is_rejected() {
    // A written `[true]` handoff asserts nothing — tautology rules apply
    // even though the bracket-less form is fine.
    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }
    let src = "let armed: Bool = false;\n\
                   bootstrap node reset [true] { armed = true; };\n";
    let e = check(src);
    assert!(
        matches!(e, Err(ref errs) if errs.iter().any(|er| matches!(er, TypeError::TautologicalContract))),
        "expected TautologicalContract, got: {:?}",
        e
    );
}

#[test]
fn bootstrap_handoff_must_be_provable_from_body() {
    // The handoff postcondition is the state AFTER the body — the
    // convergence proof must hold (body never touches `armed`).
    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }
    let src = "let armed: Bool = false;\n\
                   bootstrap node reset [armed == true] { };\n";
    let e = check(src);
    assert!(e.is_err(), "unprovable handoff must error, got: {:?}", e);
}

#[test]
fn chained_plugin_undefined_receiver_errors() {
    // 2026-09-16 (Bug A): a chained plugin call's receiver is a real
    // expression — an undefined receiver is caught at typecheck time.
    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }
    let src = r#"
let base: Int = 0;
txn go [base == 0][base == 0] {
    bogus.print!(1);
};
"#;
    let e = check(src);
    assert!(
        e.is_err(),
        "an undefined chained-plugin receiver must error"
    );
}

#[test]
fn chained_plugin_defined_receiver_typechecks() {
    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }
    let src = r#"
let base: Int = 0;
txn go [base == 0][base == 0] {
    base.print!(1);
};
"#;
    check(src).expect("a valid chained plugin receiver must typecheck");
}

#[cfg(test)]
mod trait_generics_tests {
    use super::*;

    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut parser = crate::parser::Parser::new(tokens, src);
        let mut items = parser.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }

    // ── Static trait-constrained generics (SPEC §8.6) ───────────────────
    // 2026-10-13: the behavioral gates for the trait-generics feature. These
    // test the CONTRACT (a trait method on a bound/conforming type resolves to
    // the member's result type, not the Int fallback; a non-conformer is
    // rejected), not the implementation — they must survive refactoring.

    /// A trait-constrained generic resolves the trait method on its bound type
    /// param: `bump_twice<T: Counter>` returns `T`, so binding its result to a
    /// `Tally` typechecks (pre-fix it fell to Int and the `let` was rejected).
    #[test]
    fn trait_bounded_generic_resolves_trait_method() {
        let src = r#"
trait Counter {
    defn bump(this: Self, amount: Int) -> Self;
};
obj Tally {
    total: Int;
    defn bump(this: Tally, amount: Int) -> Tally {
        term Tally { total: this.total + amount };
    };
};
defn bump_twice<T: Counter>(this: T, amount: Int) -> T {
    term bump(bump(this, amount), amount);
};
node entry [beginprogram][true] {
    let t: Tally = Tally { total: 0 };
    let t2: Tally = bump_twice(t, 5);
    endprogram Print#(t2.total);
};
"#;
        check(src).expect("a trait-bounded generic must resolve its trait method to T");
    }

    /// A trait DEFAULT (body-carrying trait function) resolves on a concrete
    /// type that structurally conforms, in BOTH the method form (`t.m()`) and
    /// the free form (`m(t)`). `Tally` provides `bump`, so it inherits the
    /// default `bump_twice` without an explicit assertion.
    #[test]
    fn trait_default_resolves_on_conforming_type_both_forms() {
        let method_form = r#"
trait Counter {
    defn bump(this: Self, amount: Int) -> Self;
    defn bump_twice(this: Self, amount: Int) -> Self {
        term bump(bump(this, amount), amount);
    };
};
obj Tally {
    total: Int;
    defn bump(this: Tally, amount: Int) -> Tally {
        term Tally { total: this.total + amount };
    };
};
node entry [beginprogram][true] {
    let t: Tally = Tally { total: 0 };
    let t2: Tally = t.bump_twice(5);
    endprogram Print#(t2.total);
};
"#;
        check(method_form)
            .expect("a trait default must resolve on a conforming type (method form)");

        let free_form = method_form.replace("t.bump_twice(5)", "bump_twice(t, 5)");
        check(&free_form).expect("a trait default must resolve on a conforming type (free form)");
    }

    /// A non-conforming concrete type passed to a `<T: Counter>` generic is
    /// REJECTED at the call site — not silently accepted and left to dangle at
    /// codegen. The diagnostic names the generic, the bound, the type, the
    /// missing operation, and the fix.
    #[test]
    fn non_conforming_type_at_bound_call_is_rejected() {
        let src = r#"
trait Counter {
    defn bump(this: Self, amount: Int) -> Self;
};
obj Widget {
    size: Int;
};
defn bump_twice<T: Counter>(this: T, amount: Int) -> T {
    term bump(bump(this, amount), amount);
};
node entry [beginprogram][true] {
    let w: Widget = Widget { size: 0 };
    let w2: Widget = bump_twice(w, 5);
    endprogram Print#(w2.size);
};
"#;
        let e = check(src);
        assert!(
            e.is_err(),
            "a non-conforming type at a T: Counter call must be rejected, got: {:?}",
            e
        );
        let msg = e
            .err()
            .map(|errs| {
                errs.iter()
                    .map(|e| format!("{e}"))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        assert!(
            msg.contains("Counter") && msg.contains("Widget") && msg.contains("bump"),
            "the diagnostic must name the trait, the type, and the missing op, got: {msg}"
        );
    }
}

#[cfg(test)]
mod operator_receiver_tests {
    #[test]
    fn a_right_integer_cannot_supply_a_boolean_arithmetic_operator() {
        for (ty, operator) in [
            ("Bool", "+"),
            ("Bool", "-"),
            ("Bool", "*"),
            ("Bool", "/"),
            ("Bool", "%"),
            ("Flag", "+"),
            ("Flag", "-"),
            ("Flag", "*"),
            ("Flag", "/"),
            ("Flag", "%"),
        ] {
            let source =
                format!("type Flag: Bool; defn f(b: {ty}) -> {ty} {{ term b {operator} 1; }};");
            assert!(
                crate::library::parse_and_check("<operator-receiver>", &source).is_err(),
                "accepted {source}"
            );
        }
    }

    #[test]
    fn unsigned_receivers_own_their_modular_operators() {
        for operator in ["+", "-", "*"] {
            let source = format!("defn f(x: UInt<8>) -> UInt<8> {{ term x {operator} 1; }};");
            let result = crate::library::parse_and_check("<unsigned-receiver>", &source);
            assert!(result.is_ok(), "{source}: {result:?}");
        }
    }

    #[test]
    fn a_declared_cross_type_operator_still_authorizes_the_operation() {
        let source = "type Flag: Bool { op Add(Int): add_flag(#Lh, #Rh); }; defn add_flag(b: Flag, delta: Int) -> Flag { term b; }; defn f(b: Flag) -> Flag { term b + 1; };";
        let result = crate::library::parse_and_check("<declared-operator>", source);
        assert!(result.is_ok(), "{result:?}");
    }
}

#[cfg(test)]
mod member_free_call_tests {
    use super::*;

    /// Parse + typecheck a snippet.
    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }

    /// 2026-11-17: a FREE call inside an obj member txn must resolve exactly as
    /// it does in a top-level txn. The member context is built fresh
    /// (`build_member_ctx`), so it must carry `defined_fns` — without it every
    /// frgn/defn call in a member body was refused as "not defined in this
    /// program" while the identical top-level body typechecked.
    #[test]
    fn member_txn_can_call_a_frgn() {
        let src = "frgn navigate(url: String) from \"glue/web/web.js\";\n\
                   obj R {\n\
                       path: String;\n\
                       txn go(url: String) [path != url][path == url] {\n\
                           path = url; navigate(url); term;\n\
                       };\n\
                   };\n\
                   let r: R = R { path: \"\" };\n";
        check(src).expect("a member txn must be able to call a frgn");
    }

    /// The same call at top level (the shape that always worked) — kept as the
    /// against-which control so a future member-context change cannot pass by
    /// accidentally widening both.
    #[test]
    fn top_level_txn_can_call_a_frgn() {
        let src = "frgn navigate(url: String) from \"glue/web/web.js\";\n\
                   let path: String = \"\";\n\
                   txn go(url: String) [path != url][path == url] {\n\
                       path = url; navigate(url); term;\n\
                   };\n";
        check(src).expect("a top-level txn must be able to call a frgn");
    }

    /// A member txn calling a plain user defn must also resolve. This is the
    /// half of `defined_fns` that frgns are not: the bug hid both.
    #[test]
    fn member_txn_can_call_a_defn() {
        let src = "defn helper(x: Int) -> Int { term x + 1; };\n\
                   obj C {\n\
                       n: Int;\n\
                       txn bump() [n < 10][n == 10] { n = helper(n); term; };\n\
                   };\n\
                   let c: C = C { n: 0 };\n";
        check(src).expect("a member txn must be able to call a defn");
    }

    /// The undefined-name gate must still fire inside a member body: the fix
    /// populates the set, it does not disable the check.
    #[test]
    fn member_txn_still_rejects_an_unknown_call() {
        let src = "obj C {\n\
                       n: Int;\n\
                       txn bump() [n < 10][n == 10] { n = not_defined_anywhere(n); term; };\n\
                   };\n\
                   let c: C = C { n: 0 };\n";
        let errs = check(src).expect_err("an unknown call must still be refused in a member body");
        let text = format!("{errs:?}");
        assert!(
            text.contains("not defined in this program"),
            "expected the undefined-name diagnostic, got: {text}"
        );
    }

    // 2026-12-02 (#202 re-disposition): a function-typed argument (a defn
    // name at a fn-typed param) is ADMITTED — the backend lowers it to the
    // closure env-block representation (emit_defn_as_closure_value) and the
    // callee calls it via emit_closure_indirect_call.
    #[test]
    fn fn_typed_argument_is_accepted() {
        let src = r#"
defn inc(x: Int) -> Int { term x + 1; };
defn apply1(f: Int -> Int, x: Int) -> Int { term f(x); };
let r: Int = apply1(inc, 5);
"#;
        check(src).expect("a defn name at a function-typed param must be admitted");
    }
}

#[cfg(test)]
mod numeric_range_tests {
    use super::*;

    /// Parse + typecheck a snippet.
    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }

    fn program(value: i64) -> String {
        format!(
            "let n: Int in 0..64 = {value};\n\
             txn go() [n < 64][n < 64] {{ term; }};\n"
        )
    }

    /// 2026-12-06 (typed-asm plan C1 / INV-16): a literal inside the range is
    /// its own proof — no guard, no runtime check, no widening complaint.
    #[test]
    fn range_literal_inside_bound_constructs() {
        check(&program(5)).expect("5 is inside 0..64");
    }

    /// The bound is half-open: the upper bound value itself does NOT fit, so
    /// a shift count of exactly the width can never be spelled as a literal
    /// of the count type.
    #[test]
    fn range_literal_at_upper_bound_is_rejected() {
        assert!(check(&program(64)).is_err(), "64 is outside 0..64");
    }

    /// 2026-12-06 (typed-asm plan C3 / INV-16): a runtime value constructs a
    /// range type ONLY under a guard that establishes both halves of the
    /// bound. The guard is written once, where the value is made; the type
    /// carries it from there (C2), so no use site re-checks.
    ///
    /// The count is a PARAMETER on purpose: a `let x: Int = 70;` derives
    /// `x >= 0` from its literal, which would prove the lower half without
    /// the guard and hide whether the guard rule works at all.
    #[test]
    fn range_construction_under_a_guard_is_accepted() {
        let src = "txn go(raw: Int) [raw >= 0][raw < 2000] {\n\
                       when raw < 64 {\n\
                           let n: Int in 0..64 = raw;\n\
                           term;\n\
                       };\n\
                   };\n";
        check(src).expect("precondition has the floor, guard the ceiling");
    }

    /// Half a guard is not a proof: the upper bound alone leaves a negative
    /// count admissible, so the construction must be refused.
    #[test]
    fn range_construction_with_half_a_guard_is_rejected() {
        let src = "txn go(raw: Int) [raw < 1000][raw < 2000] {\n\
                       when raw < 64 {\n\
                           let n: Int in 0..64 = raw;\n\
                           term;\n\
                       };\n\
                   };\n";
        assert!(check(src).is_err(), "an unproven lower bound must not type");
    }

    /// A bare runtime value is refused with the guard form in the message —
    /// not with "add a cast", which would erase the fact being requested.
    #[test]
    fn range_construction_without_a_guard_names_the_fix() {
        let src = "txn go(raw: Int) [raw >= 0][raw < 2000] {\n\
                       let n: Int in 0..64 = raw;\n\
                       term;\n\
                   };\n";
        let err = check(src).expect_err("unguarded construction must fail");
        let msg = format!("{}", err[0]);
        assert!(
            msg.contains("when") && msg.contains("0..64"),
            "the diagnostic must show the guard form: {msg}"
        );
    }

    /// A lower-bounded range (a field offset, a loop start) rejects values
    /// below its floor — the same admission, both sides.
    #[test]
    fn range_literal_below_lower_bound_is_rejected() {
        let src = "let n: Int in 4..8 = 3;\n\
                   txn go() [n < 8][n < 8] { term; };\n";
        assert!(check(src).is_err(), "3 is outside 4..8");
    }
}

#[cfg(test)]
mod shift_count_tests {
    use super::*;

    /// Parse + typecheck a snippet.
    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }

    fn shifting(rhs: &str, extra: &str) -> String {
        format!(
            "let x: Int = 3;\n{extra}let y: Int = x << {rhs};\n\
             txn go() [y >= 0][y >= 0] {{ term; }};\n"
        )
    }

    /// 2026-12-06 (typed-asm plan C4 / INV-18): shifting by exactly the
    /// operand width is undefined on every target — the one count the
    /// compiler can see must be refused, not emitted as poison.
    #[test]
    fn literal_shift_at_the_width_is_rejected() {
        assert!(
            check(&shifting("64", "")).is_err(),
            "x << 64 must not compile"
        );
    }

    /// The last legal count stays legal: the bound is half-open, not `< 63`.
    #[test]
    fn literal_shift_inside_the_width_is_accepted() {
        check(&shifting("63", "")).expect("x << 63 is defined");
    }

    /// A count whose own type carries the bound needs no further proof — this
    /// is the form the lowering can compile without a guard.
    #[test]
    fn range_typed_count_is_accepted() {
        let src = shifting("n", "let n: Int in 0..64 = 5;\n");
        check(&src).expect("a `0..64` count is in range by construction");
    }

    /// A dynamic count with no declared bound is accepted: the lowering makes
    /// it total (zero fill / sign fill), so the program is defined — it is
    /// not an error just because the compiler cannot see the value.
    #[test]
    fn untyped_dynamic_count_is_accepted() {
        let src = shifting("n", "let n: Int = 5;\n");
        check(&src).expect("a dynamic count is handled by the lowering");
    }
}

#[cfg(test)]
mod frame_defn_tests {
    use super::*;

    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }

    fn message(src: &str) -> String {
        let errs = check(src).expect_err("expected a diagnostic");
        format!("{}", errs[0])
    }

    /// 2026-12-06 (plan B5b / INV-20): the shape the modifier exists for — the
    /// frame is opened, adjusted, and restored from the captured entry value.
    #[test]
    fn balanced_frame_defn_is_accepted() {
        let src = "frame defn f() -> Int {\n\
                       let base: Int = ReadPhysReg#(\"sp\");\n\
                       WritePhysReg#(\"sp\", base - 16);\n\
                       WritePhysReg#(\"sp\", base);\n\
                       term 0;\n\
                   };\n";
        check(src).expect("a captured, restored stack pointer is balanced");
    }

    /// Writing the stack pointer without the modifier is the one-way trap:
    /// nothing promises the caller's stack is still there.
    #[test]
    fn stack_pointer_write_without_the_modifier_is_rejected() {
        let src = "defn f() -> Int {\n\
                       let base: Int = ReadPhysReg#(\"sp\");\n\
                       WritePhysReg#(\"sp\", base);\n\
                       term 0;\n\
                   };\n";
        assert!(message(src).contains("frame defn"), "{}", message(src));
    }

    /// Within a frame defn, the LAST write must be the capture — otherwise the
    /// epilogue returns to a moved stack.
    #[test]
    fn frame_defn_must_end_with_the_captured_value() {
        let src = "frame defn f() -> Int {\n\
                       let base: Int = ReadPhysReg#(\"sp\");\n\
                       WritePhysReg#(\"sp\", base - 16);\n\
                       term 0;\n\
                   };\n";
        let msg = message(src);
        assert!(msg.contains("restoring"), "{msg}");
    }

    /// The modifier is a promise; a defn that never touches `sp` makes it a
    /// false claim, so it is rejected rather than ignored.
    #[test]
    fn frame_defn_that_never_writes_the_stack_pointer_is_rejected() {
        let src = "frame defn f() -> Int { term 0; };\n";
        let msg = message(src);
        assert!(msg.contains("never writes"), "{msg}");
    }
}

#[cfg(test)]
mod asm_arg_diagnostics_tests {
    use super::*;

    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }

    fn message(src: &str) -> String {
        let errs = check(src).expect_err("expected a diagnostic");
        format!("{}", errs[0])
    }

    /// 2026-12-07 (BUGS #3): a register name unknown on every target family
    /// is a type error with a span, not an emitter abort.
    #[test]
    fn unknown_physreg_name_is_a_type_error() {
        let src = "defn f() -> Int { let v: Int = ReadPhysReg#(\"bogus\"); term v; };\n";
        let msg = message(src);
        assert!(
            msg.contains("not a register"),
            "the diagnostic must name the failure: {msg}"
        );
    }

    /// 2026-12-07 (BUGS #3): a known register name still typechecks — the
    /// target-specific half stays in the emitter, and the typechecker must
    /// not false-reject a valid name.
    #[test]
    fn known_physreg_name_still_typechecks() {
        let src = "defn f() -> Int { let v: Int = ReadPhysReg#(\"sp\"); term v; };\n";
        check(src).expect("`sp` is a portable register on the supported families");
    }

    /// 2026-12-07 (BUGS #3): a non-literal register name cannot be resolved
    /// at compile time — a diagnostic, not a panic.
    #[test]
    fn non_literal_physreg_name_is_a_type_error() {
        let src = "defn f(n: Int) -> Int { let v: Int = ReadPhysReg#(n); term v; };\n";
        let msg = message(src);
        assert!(
            msg.contains("string literal"),
            "the diagnostic must say the name must be a literal: {msg}"
        );
    }

    /// 2026-12-07 (BUGS #3, the BUGS.md example): `clobbers:%rax` is
    /// rejected by the target-independent grammar with a span — no abort.
    #[test]
    fn asm_clobber_percent_token_is_a_type_error() {
        let src = "defn f() -> Int { Asm#(\"raw\", \"nop\", \"clobbers:%rax\"); term 0; };\n";
        let msg = message(src);
        assert!(
            msg.contains("not a register name"),
            "the diagnostic must name the bad token: {msg}"
        );
    }

    /// 2026-12-07 (BUGS #3): an empty clobber list declares nothing.
    #[test]
    fn asm_empty_clobber_list_is_a_type_error() {
        let src = "defn f() -> Int { Asm#(\"raw\", \"nop\", \"clobbers:\"); term 0; };\n";
        let msg = message(src);
        assert!(
            msg.contains("declares nothing"),
            "the diagnostic must explain the empty list: {msg}"
        );
    }

    /// 2026-12-07 (BUGS #3): a well-formed clobber list still typechecks.
    #[test]
    fn asm_valid_clobber_list_still_typechecks() {
        let src = "defn f() -> Int { Asm#(\"raw\", \"nop\", \"clobbers:rax,rcx\"); term 0; };\n";
        check(src).expect("a clean clobber list is the common case");
    }
}

#[cfg(test)]
mod range_assignment_tests {
    use super::*;

    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }

    /// 2026-12-06 (C3, assignment half): reassigning a range-typed binding under
    /// a guard that establishes the bound is legal — the bound is stated once,
    /// and the second value inherits it from the same proof.
    #[test]
    fn guarded_reassignment_is_accepted() {
        let src = "txn go(raw: Int) [raw >= 0][raw < 2000] {\n\
                       let n: Int in 0..64 = 5;\n\
                       when raw < 64 {\n\
                           n = raw;\n\
                       };\n\
                       term n;\n\
                   };\n";
        check(src).expect("the guard proves the reassignment");
    }

    /// An unguarded reassignment is refused, and the diagnostic names the
    /// proof obligation rather than the generic type clash.
    #[test]
    fn unguarded_reassignment_names_the_obligation() {
        let src = "txn go() [true][n >= 0] {\n\
                       let n: Int in 0..64 = 5;\n\
                       n = 100;\n\
                       term n;\n\
                   };\n";
        let errs = check(src).expect_err("100 is outside the bound");
        let msg = format!("{}", errs[0]);
        assert!(
            msg.contains("keeps its bound for life") && msg.contains("0..64"),
            "the diagnostic must name the obligation: {msg}"
        );
    }
}

#[cfg(test)]
mod wait_condition_tests {
    use super::{collect_body_exprs, isr_body_exprs, substitute_stmt_types};
    use crate::ast::{Expr, Statement, Type};
    use std::collections::HashMap;

    /// Invariant 4 (`plans/2026-12-10-w6-wait-gate-and-statement-equality.md`):
    /// the `wait` condition participates in expression collection and in type
    /// substitution.
    ///
    /// Three collectors grouped `Check(e) | Gate(e)` and omitted `Wait(e)`
    /// (2026-12-10), so the condition was invisible to expression collection and
    /// generic substitution left `wait (x as T)` with the unresolved `T`. The
    /// omissions were silent: the arms are grouped, so no exhaustiveness error.
    #[test]
    fn wait_condition_is_collected_and_substituted() {
        let stmt = Statement::Wait(Expr::Identifier("clk".to_string()));

        let ids = collect_body_exprs(std::slice::from_ref(&stmt));
        assert!(
            ids.iter()
                .any(|e| matches!(e, Expr::Identifier(n) if n == "clk")),
            "collect_body_exprs must yield the wait condition, got {ids:?}"
        );

        let isr = isr_body_exprs(std::slice::from_ref(&stmt));
        assert!(
            isr.iter()
                .any(|e| matches!(e, Expr::Identifier(n) if n == "clk")),
            "isr_body_exprs must yield the wait condition, got {isr:?}"
        );

        // A cast target is the only inline type a statement body carries, so it
        // is the observable probe for substitution descending into `wait`.
        let mut generic = Statement::Wait(Expr::Cast(
            Box::new(Expr::Identifier("x".to_string())),
            Type::Custom("T".to_string()),
        ));
        let mut subst = HashMap::new();
        subst.insert("T".to_string(), Type::int());
        substitute_stmt_types(&mut generic, &subst);
        match generic {
            Statement::Wait(Expr::Cast(_, ty)) => assert_eq!(
                ty,
                Type::int(),
                "substitution must rewrite the wait condition's inline type"
            ),
            other => panic!("wait must stay a wait after substitution, got {other:?}"),
        }
    }
}

#[cfg(test)]
mod smart_load_typecheck_tests {
    use super::*;

    fn check(src: &str) -> Result<(), Vec<TypeError>> {
        let tokens = crate::lexer::tokenize(src).unwrap();
        let mut p = crate::parser::Parser::new(tokens, src);
        let mut items = p.parse_program().unwrap();
        let universe = crate::type_universe::TypeUniverse::new();
        check_program(&mut items, &universe)
    }

    /// 2026-12-18 (#310): one-argument `Load#` over a typed pointer returns
    /// the pointee; raw Int addresses, raw-rooted PtrAdd#, and explicit-width
    /// calls keep the unsigned-integer `Int` result.
    #[test]
    fn load_is_smart_for_typed_pointers_and_raw_for_int_and_width() {
        let src = r#"
defn a(p: Ptr<Float>) -> Float { term Load#(p); };
defn b(p: Ptr<const Float>) -> Float { term Load#(p); };
defn c(p: Ptr<Float>) -> Float { term Load#(PtrAdd#(p, 1)); };
defn d(p: Ptr<Float>) -> Int { term Load#(p, 8); };
defn e(addr: Int) -> Int { term Load#(addr); };
defn f(addr: Int) -> Int { term Load#(PtrAdd#(addr, 8)); };
"#;
        check(src).expect("typed/raw Load# shapes must typecheck");
    }

    /// Negative controls: the smart typed result really is the pointee type,
    /// and explicit width really returns Int (neither silently coincides with
    /// the other declaration).
    #[test]
    fn load_result_type_must_match_the_declared_use() {
        let typed_as_int = r#"
defn bad(p: Ptr<Float>) -> Int { term Load#(p); };
"#;
        let error = check(typed_as_int).expect_err("typed Load# returns Float");
        let text = error
            .iter()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            text.contains("Int") && text.contains("Float"),
            "expected an Int/Float term mismatch, got {text}"
        );

        let width_as_float = r#"
defn bad(p: Ptr<Float>) -> Float { term Load#(p, 8); };
"#;
        let error = check(width_as_float).expect_err("explicit-width Load# stays Int");
        let text = error
            .iter()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            text.contains("Int") && text.contains("Float"),
            "expected an Int/Float term mismatch, got {text}"
        );
    }
}
