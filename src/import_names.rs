//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Module-local identities for transitively imported private declarations.
//!
//! 2026-12-18 (#307): the resolver flattens imported modules into one program
//! namespace, which made two modules' private helpers with the same name
//! collide even when neither helper was imported publicly (`import { useA }`).
//! Public selected imports keep their names (and keep the existing conflict
//! diagnostic). A dependency that is kept only to satisfy a selected item's
//! closure receives a deterministic identity keyed by its origin module and
//! original name, and references inside every kept item are alpha-renamed to
//! match.
//!
//! The rewrite is lexical-scope aware: parameters, local `let` bindings,
//! lambda/loop binders, match-pattern bindings and type parameters shadow a
//! module-level name and are not rewritten. Function calls, expressions,
//! types, patterns, contracts, bodies and nested declarations are traversed by
//! the same exhaustive walker. Undo: delete this module and restore the
//! flat-name-only filter in `import_resolver`.

use crate::ast::top::{
    CellDef, CfgGuard, Contract, Definition, HoldLawDecl, OperatorBinding, OutputType, Statement,
    StmtMatchArm, TopLevel, Transaction, TypeDef, TypeDefBody,
};
use crate::ast::{ChainSegment, DerivationBlock, MatchArm, Pattern};
use crate::ast::{Dimension, Expr, Type};
use std::collections::{HashMap, HashSet};

/// The deterministic identity for a private dependency from module `origin`.
/// The origin is the resolver's stable module id; the sanitized original name
/// keeps the generated symbol debuggable while guaranteeing a valid identifier.
pub(crate) fn private_symbol_name(origin: u32, original: &str) -> String {
    // Preserve the declaration's casing family so lowering does not emit a
    // spurious casing advisory for compiler-generated identities. Functions
    // and state keep snake_case (`_` is allowed); types/traits/cells keep
    // PascalCase.
    let mut sanitized = String::new();
    for ch in original.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            sanitized.push(ch);
        } else {
            sanitized.push_str(&format!("_{:x}_", ch as u32));
        }
    }
    let hex: String = original.bytes().map(|b| format!("{b:02x}")).collect();
    let prefix = if original
        .chars()
        .next()
        .map_or(false, |ch| ch.is_ascii_uppercase())
    {
        "BrievPrivateM"
    } else {
        "__briev_private_m"
    };
    format!("{prefix}{origin}_{}_{sanitized}__{hex}", sanitized.len())
}

/// True when `name` already has the compiler-private shape. Nested imports
/// preserve such identities verbatim instead of remangling them.
pub(crate) fn is_private_symbol(name: &str) -> bool {
    name.starts_with("__briev_private_m") || name.starts_with("BrievPrivateM")
}

/// Recover `(origin module id, original declared name)` from a generated
/// private identity. The name carries the sanitized spelling for readability
/// and a length-prefixed hex copy for unambiguous recovery (so a public import
/// of the same origin/name can coalesce with an identical private copy).
pub(crate) fn private_identity(name: &str) -> Option<(u32, String)> {
    let rest = name
        .strip_prefix("__briev_private_m")
        .or_else(|| name.strip_prefix("BrievPrivateM"))?;
    let (origin_text, rest) = rest.split_once('_')?;
    let origin = origin_text.parse::<u32>().ok()?;
    let (len_text, rest) = rest.split_once('_')?;
    let sanitized_len = len_text.parse::<usize>().ok()?;
    if rest.len() < sanitized_len + 2 {
        return None;
    }
    let (sanitized, hex) = rest.split_at(sanitized_len);
    if !sanitized.is_ascii() || !hex.starts_with("__") {
        return None;
    }
    let hex = &hex[2..];
    if hex.len() % 2 != 0 {
        return None;
    }
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    for pair in hex.as_bytes().chunks(2) {
        let text = std::str::from_utf8(pair).ok()?;
        bytes.push(u8::from_str_radix(text, 16).ok()?);
    }
    String::from_utf8(bytes)
        .ok()
        .map(|original| (origin, original))
}

/// Rewrite every module-level reference in one kept top-level item according
/// to `renames` (original name -> local/internal name). The declaration name
/// itself is handled by the resolver; this walk only rewrites references.
pub(crate) fn rewrite_item_references(item: &mut TopLevel, renames: &HashMap<String, String>) {
    let mut rw = Rewriter::new(renames);
    rw.toplevel(item);
}

/// Refresh the extent of named arrays after imports and AST edits. Retain the
/// name so a later compile-time edit can re-evaluate the dimension.
pub(crate) fn resolve_named_array_dimensions(
    items: &mut [TopLevel],
    constants: &HashMap<String, i64>,
) {
    let renames = HashMap::new();
    let mut rewriter = Rewriter::new(&renames);
    rewriter.dimension_constants = Some(constants);
    for item in items {
        rewriter.toplevel(item);
    }
}

/// 2026-12-19 (#317): report every array dimension that did not resolve to a
/// positive compile-time extent and is not a generic type-parameter formula.
/// Run after constant resolution so unknown names, runtime values, cycles and
/// non-positive formulas all become one clear diagnostic instead of a
/// silent zero/one-element layout.
pub(crate) fn unresolved_array_dimensions(items: &mut [TopLevel]) -> Vec<String> {
    let renames = HashMap::new();
    let mut rewriter = Rewriter::new(&renames);
    rewriter.validate_dimensions = true;
    for item in items {
        rewriter.toplevel(item);
    }
    rewriter.unresolved_dimensions
}

/// Collect free module-level references (types, calls, state/constants) from
/// one item, excluding binders, parameters, fields and type parameters that
/// shadow an outer name. The import resolver uses this for the *importer's own*
/// source only, so a local variable named `len` cannot force an unrelated
/// `len` helper public.
pub(crate) fn collect_reference_names(item: &TopLevel) -> HashSet<String> {
    let empty = HashMap::new();
    let mut rewriter = Rewriter::collector(&empty);
    let mut cloned = item.clone();
    rewriter.toplevel(&mut cloned);
    rewriter.collected
}

struct Rewriter<'a> {
    renames: &'a HashMap<String, String>,
    dimension_constants: Option<&'a HashMap<String, i64>>,
    validate_dimensions: bool,
    unresolved_dimensions: Vec<String>,
    values: Vec<HashSet<String>>,
    types: Vec<HashSet<String>>,
    collecting: bool,
    collected: HashSet<String>,
}

impl<'a> Rewriter<'a> {
    fn new(renames: &'a HashMap<String, String>) -> Self {
        Self {
            renames,
            dimension_constants: None,
            validate_dimensions: false,
            unresolved_dimensions: Vec::new(),
            values: vec![HashSet::new()],
            types: vec![HashSet::new()],
            collecting: false,
            collected: HashSet::new(),
        }
    }

    fn collector(renames: &'a HashMap<String, String>) -> Self {
        let mut rewriter = Self::new(renames);
        rewriter.collecting = true;
        rewriter
    }

    fn map_value(&mut self, name: &str) -> String {
        if self.values.iter().any(|scope| scope.contains(name)) {
            return name.to_string();
        }
        if self.collecting {
            self.collected.insert(name.to_string());
        }
        if let Some((head, tail)) = name.split_once("::") {
            if let Some(replacement) = self.renames.get(head) {
                return format!("{replacement}::{tail}");
            }
            return name.to_string();
        }
        self.renames
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_string())
    }

    fn map_type(&mut self, name: &str) -> String {
        if self.types.iter().any(|scope| scope.contains(name)) {
            return name.to_string();
        }
        if self.collecting {
            self.collected.insert(name.to_string());
        }
        if let Some((head, tail)) = name.split_once("::") {
            if let Some(replacement) = self.renames.get(head) {
                return format!("{replacement}::{tail}");
            }
            return name.to_string();
        }
        self.renames
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_string())
    }

    fn push_values(&mut self, names: impl IntoIterator<Item = String>) {
        self.values.push(names.into_iter().collect());
    }

    fn pop_values(&mut self) {
        self.values.pop();
    }

    fn bind_value(&mut self, name: &str) {
        if let Some(scope) = self.values.last_mut() {
            scope.insert(name.to_string());
        }
    }

    fn push_types(&mut self, names: impl IntoIterator<Item = String>) {
        self.types.push(names.into_iter().collect());
    }

    fn pop_types(&mut self) {
        self.types.pop();
    }

    fn toplevel(&mut self, item: &mut TopLevel) {
        if self.toplevel_declarations(item) || self.toplevel_values(item) {
            return;
        }
        self.toplevel_platform(item);
    }

    fn toplevel_declarations(&mut self, item: &mut TopLevel) -> bool {
        match item {
            TopLevel::Definition(d) | TopLevel::CompileTimeDefn(d) => self.definition(d, false),
            TopLevel::TypeDefOperator(d) => self.definition(d, true),
            TopLevel::Transaction(t) | TopLevel::CompileTimeTxn(t) => self.transaction(t, false),
            TopLevel::TypeDef(td) => self.type_def(td),
            TopLevel::Obj(sd) => self.struct_definition(sd),
            TopLevel::Cell(cd) => self.cell(cd),
            TopLevel::Trait(tr) => self.trait_def(tr),
            TopLevel::Impl(im) => self.impl_def(im),
            TopLevel::Enum(e) => self.enum_def(e),
            TopLevel::StaticStruct(s) => self.static_struct(s),
            _ => return false,
        }
        true
    }

    fn toplevel_values(&mut self, item: &mut TopLevel) -> bool {
        match item {
            TopLevel::TestBlock(t) => {
                self.push_values(Vec::new());
                self.stmts(&mut t.body);
                self.pop_values();
            }
            TopLevel::Constant(c) => {
                self.ty(&mut c.ty);
                self.expr(&mut c.expr);
            }
            TopLevel::ForeignBinding(fb) => self.foreign_binding(fb),
            TopLevel::StateDecl(s) => self.ty(&mut s.ty),
            TopLevel::Signature(s) => self.signature(s),
            TopLevel::ResourceDecl(r) => self.ty(&mut r.ty),
            TopLevel::Trigger(trg) => self.expr(&mut trg.instance),
            TopLevel::TriggerBinding { ty, instance, .. } => {
                if let Some(t) = ty {
                    self.ty(t);
                }
                self.expr(instance);
            }
            TopLevel::Device(d) => self.device(d),
            TopLevel::Assertion { pre, chain } => self.assertion(pre, chain),
            TopLevel::Fuzzed { item, cases } => self.fuzzed(item, cases),
            TopLevel::Statement(s) => {
                self.push_values(Vec::new());
                self.stmt(s);
                self.pop_values();
            }
            TopLevel::StageBlock(b) => {
                self.push_values(Vec::new());
                self.stmts(&mut b.body);
                self.pop_values();
            }
            TopLevel::CompileTimeLet(_, e) | TopLevel::CompileTimeConst(_, e) => self.expr(e),
            _ => return false,
        }
        true
    }

    fn toplevel_platform(&mut self, item: &mut TopLevel) {
        match item {
            TopLevel::IsrHandler(h) => self.isr_handler(h),
            TopLevel::ProtocolDef(p) => self.protocol_def(p),
            TopLevel::Export(e) => self.toplevel(&mut e.inner),
            TopLevel::SyncGroup { item, .. } => self.toplevel(item),
            TopLevel::Cfg(cfg) => self.cfg(cfg),
            TopLevel::Codec(codec) => self.codec(codec),
            TopLevel::Init(init) => self.init(init),
            TopLevel::Data(data) => self.ty(&mut data.ty),
            TopLevel::HoldLaw(law) => self.hold_law(law),
            TopLevel::Budget(b) => self.expr(&mut b.contract),
            TopLevel::Unpop(p) | TopLevel::ShortCircuit(p) => {
                if let Some(t) = &mut p.ty {
                    self.ty(t);
                }
            }
            _ => {}
        }
    }

    fn signature(&mut self, s: &mut crate::ast::top::Signature) {
        for (_, ty) in &mut s.params {
            self.ty(ty);
        }
        for ty in &mut s.outputs {
            self.ty(ty);
        }
    }

    fn device(&mut self, d: &mut crate::ast::top::DeviceDecl) {
        for field in &mut d.fields {
            self.ty(&mut field.ty);
        }
    }

    fn assertion(&mut self, pre: &mut Expr, chain: &mut [String]) {
        self.expr(pre);
        for name in chain {
            *name = self.map_value(name);
        }
    }

    fn fuzzed(&mut self, item: &mut TopLevel, cases: &mut [crate::ast::top::FuzzCase]) {
        self.toplevel(item);
        for case in cases {
            self.fuzz_case(case);
        }
    }

    fn fuzz_case(&mut self, case: &mut crate::ast::top::FuzzCase) {
        for (_, expr) in &mut case.bindings {
            self.expr(expr);
        }
        self.expr(&mut case.expected);
    }

    fn isr_handler(&mut self, h: &mut crate::ast::top::IsrHandler) {
        self.expr(&mut h.vector);
        for (_, ty) in &mut h.params {
            self.ty(ty);
        }
        self.push_values(h.params.iter().map(|(n, _)| n.clone()));
        self.contract(&mut h.contract);
        self.stmts(&mut h.body);
        self.pop_values();
    }

    fn protocol_def(&mut self, p: &mut crate::ast::top::ProtocolDef) {
        if let Some(c) = &mut p.contract {
            self.contract(c);
        }
        for edge in &mut p.cast_edges {
            if let Some(binding) = &mut edge.binding {
                binding.fn_name = self.map_value(&binding.fn_name);
            }
        }
    }

    fn codec(&mut self, codec: &mut crate::ast::top::CodecDeclaration) {
        for constraint in &mut codec.constraints {
            self.expr(constraint);
        }
        if let Some(handler) = &mut codec.parse_handler {
            *handler = self.map_value(handler);
        }
        if let Some(handler) = &mut codec.format_handler {
            *handler = self.map_value(handler);
        }
    }

    fn init(&mut self, init: &mut crate::ast::top::InitDecl) {
        self.ty(&mut init.ty);
        if let Some(value) = &mut init.value {
            self.expr(value);
        }
        self.push_values(Vec::new());
        self.stmts(&mut init.body);
        self.pop_values();
    }

    fn cfg(&mut self, cfg: &mut CfgGuard) {
        for item in &mut cfg.items {
            self.toplevel(item);
        }
    }

    fn definition(&mut self, d: &mut Definition, bind_own_name: bool) {
        let own = (bind_own_name.then(|| d.name.clone())).into_iter();
        self.push_types(d.type_params.iter().map(|p| p.name.clone()));
        for tp in &mut d.type_params {
            if let Some(bound) = &mut tp.bound {
                self.ty(bound);
            }
        }
        for (_, ty) in &mut d.parameters {
            self.ty(ty);
        }
        self.output_type(&mut d.output_type);
        for ty in &mut d.outputs {
            self.ty(ty);
        }
        if let Some(v) = &mut d.variadic_param {
            self.ty(&mut v.element_type);
        }
        let params = d.parameters.iter().map(|(n, _)| n.clone());
        self.push_values(own.chain(params));
        self.contract(&mut d.contract);
        if let Some(block) = &mut d.derivation {
            self.derivation(block);
        }
        self.stmts(&mut d.body);
        self.pop_values();
        self.pop_types();
    }

    fn transaction(&mut self, t: &mut Transaction, bind_own_name: bool) {
        let own = (bind_own_name.then(|| t.name.clone())).into_iter();
        self.push_types(t.type_params.iter().map(|p| p.name.clone()));
        for tp in &mut t.type_params {
            if let Some(bound) = &mut tp.bound {
                self.ty(bound);
            }
        }
        for (_, ty) in &mut t.parameters {
            self.ty(ty);
        }
        self.output_type(&mut t.output_type);
        for ty in &mut t.outputs {
            self.ty(ty);
        }
        if let Some(v) = &mut t.variadic_param {
            self.ty(&mut v.element_type);
        }
        let params = t.parameters.iter().map(|(n, _)| n.clone());
        self.push_values(own.chain(params));
        self.contract(&mut t.contract);
        if let Some(block) = &mut t.derivation {
            self.derivation(block);
        }
        self.stmts(&mut t.body);
        self.pop_values();
        self.pop_types();
    }

    fn type_def(&mut self, td: &mut TypeDef) {
        self.push_types(td.type_params.iter().map(|p| p.name.clone()));
        for tp in &mut td.type_params {
            if let Some(bound) = &mut tp.bound {
                self.ty(bound);
            }
        }
        if let Some(parent) = &mut td.parent {
            self.expr(parent);
        }
        if let Some(protocol) = &mut td.protocol {
            *protocol = self.map_type(protocol);
        }
        for tr in &mut td.traits {
            *tr = self.map_type(tr);
        }
        for (_, ty) in &mut td.ports_in {
            self.ty(ty);
        }
        for (_, ty) in &mut td.ports_out {
            self.ty(ty);
        }
        let fields = td
            .body
            .slots
            .iter()
            .map(|slot| slot.name.clone())
            .collect::<Vec<_>>();
        self.push_values(fields);
        self.type_body(&mut td.body);
        self.pop_values();
        self.pop_types();
    }

    fn type_body(&mut self, body: &mut TypeDefBody) {
        for slot in &mut body.slots {
            self.ty(&mut slot.ty);
        }
        for binding in &mut body.bindings {
            self.ty(&mut binding.ty);
        }
        for op in &mut body.operators {
            self.operator_type(op);
        }
        for binding in &mut body.op_bindings {
            self.expr(&mut binding.expr);
        }
        for projection in &mut body.projections {
            self.expr(&mut projection.expr);
        }
        for constraint in &mut body.constraints {
            self.expr(constraint);
        }
        for member in &mut body.members {
            match member {
                TopLevel::Definition(definition) => self.definition(definition, true),
                TopLevel::Transaction(transaction) => self.transaction(transaction, true),
                TopLevel::TypeDefOperator(definition) => self.definition(definition, true),
                _ => self.toplevel(member),
            }
        }
        for law in &mut body.hold_laws {
            self.hold_law(law);
        }
    }

    fn operator_type(&mut self, op: &mut crate::ast::top::OperatorDef) {
        for ty in &mut op.params {
            self.ty(ty);
        }
        if let Some(impl_args) = &mut op.impl_args {
            self.property_value(impl_args);
        }
        if !op.impl_name.is_empty() {
            op.impl_name = self.map_value(&op.impl_name);
        }
    }

    fn struct_definition(&mut self, sd: &mut crate::ast::top::StructDefinition) {
        self.push_types(sd.type_params.clone());
        if let Some(parent) = &mut sd.parent {
            self.ty(parent);
        }
        self.struct_fields(&mut sd.fields);
        let field_names = sd
            .fields
            .iter()
            .map(|field| field.name.clone())
            .collect::<Vec<_>>();
        self.push_values(field_names);
        for txn in &mut sd.transactions {
            self.transaction(txn, true);
        }
        for variant in &mut sd.variants {
            if let Some(c) = &mut variant.contract {
                self.contract(c);
            }
            self.struct_fields(&mut variant.fields);
            self.struct_fields(&mut variant.additions);
        }
        self.pop_values();
        self.pop_types();
    }

    fn struct_fields(&mut self, fields: &mut [crate::ast::top::StructField]) {
        for field in fields {
            self.ty(&mut field.ty);
            if let Some(default) = &mut field.default {
                self.expr(default);
            }
        }
    }

    fn cell(&mut self, cd: &mut CellDef) {
        self.push_types(cd.type_params.iter().map(|p| p.name.clone()));
        for field in &mut cd.fields {
            self.ty(&mut field.1);
        }
        for (_, ty) in &mut cd.parameters {
            self.ty(ty);
        }
        self.output_type(&mut cd.output_type);
        self.push_values(cd.parameters.iter().map(|(n, _)| n.clone()));
        let fields = cd
            .fields
            .iter()
            .map(|(name, _)| name.clone())
            .collect::<Vec<_>>();
        self.push_values(fields);
        for txn in &mut cd.transactions {
            self.transaction(txn, true);
        }
        for defn in &mut cd.definitions {
            self.definition(defn, true);
        }
        for trig in &mut cd.internal_triggers {
            self.expr(&mut trig.instance);
        }
        self.pop_values();
        self.pop_values();
        self.pop_types();
    }

    fn static_struct(&mut self, sd: &mut crate::ast::top::StructDef) {
        self.push_types(sd.type_params.iter().map(|p| p.name.clone()));
        for tp in &mut sd.type_params {
            if let Some(bound) = &mut tp.bound {
                self.ty(bound);
            }
        }
        for (_, ty) in &mut sd.fields {
            self.ty(ty);
        }
        self.pop_types();
    }

    fn enum_def(&mut self, e: &mut crate::ast::top::EnumDefinition) {
        self.push_types(e.type_params.iter().map(|p| p.name.clone()));
        for tp in &mut e.type_params {
            if let Some(bound) = &mut tp.bound {
                self.ty(bound);
            }
        }
        for variant in &mut e.variants {
            self.enum_variant(variant);
        }
        self.pop_types();
    }

    fn enum_variant(&mut self, variant: &mut crate::ast::top::EnumVariant) {
        match variant {
            crate::ast::top::EnumVariant::Unit(_) => {}
            crate::ast::top::EnumVariant::Tuple(_, tys) => {
                for ty in tys {
                    self.ty(ty);
                }
            }
            crate::ast::top::EnumVariant::Struct(_, fields) => {
                for (_, ty) in fields {
                    self.ty(ty);
                }
            }
        }
    }

    fn foreign_binding(&mut self, fb: &mut crate::ast::top::ForeignBinding) {
        for (_, ty) in &mut fb.inputs {
            self.ty(ty);
        }
        for (_, ty) in &mut fb.success_output {
            self.ty(ty);
        }
        for (_, ty) in &mut fb.error_fields {
            self.ty(ty);
        }
        if let Some((_, _, _, cond)) = &mut fb.default_watchdog {
            self.expr(cond);
        }
    }

    fn trait_def(&mut self, tr: &mut crate::ast::top::TraitDef) {
        self.push_types(tr.type_params.iter().map(|p| p.name.clone()));
        for tp in &mut tr.type_params {
            if let Some(bound) = &mut tp.bound {
                self.ty(bound);
            }
        }
        for (_, ty) in &mut tr.fields {
            self.ty(ty);
        }
        for f in &mut tr.functions {
            self.definition(f, true);
        }
        for b in &mut tr.op_bindings {
            self.expr(&mut b.expr);
        }
        self.pop_types();
    }

    fn impl_def(&mut self, im: &mut crate::ast::top::ImplDef) {
        self.push_types(im.type_params.iter().map(|p| p.name.clone()));
        for tp in &mut im.type_params {
            if let Some(bound) = &mut tp.bound {
                self.ty(bound);
            }
        }
        for f in &mut im.functions {
            self.definition(f, true);
        }
        for b in &mut im.op_bindings {
            self.expr(&mut b.expr);
        }
        self.pop_types();
    }

    fn hold_law(&mut self, law: &mut HoldLawDecl) {
        self.expr(&mut law.guard);
        self.push_values(Vec::new());
        self.stmts(&mut law.facts);
        self.pop_values();
    }

    fn contract(&mut self, c: &mut Contract) {
        self.expr(&mut c.pre_condition);
        self.expr(&mut c.post_condition);
        if let Some(w) = &mut c.watchdog {
            self.expr(&mut w.condition);
            if let Some(fallback) = &mut w.fallback {
                self.expr(fallback);
            }
        }
    }

    fn output_type(&mut self, out: &mut Option<OutputType>) {
        if let Some(out) = out {
            self.output_type_inner(out);
        }
    }

    fn output_type_inner(&mut self, out: &mut OutputType) {
        match out {
            OutputType::Single(ty) => self.ty(ty),
            OutputType::Union(ts) | OutputType::Tuple(ts) => {
                for t in ts {
                    self.output_type_inner(t);
                }
            }
            OutputType::Array(inner) => self.output_type_inner(inner),
            OutputType::Named(_, inner) => self.output_type_inner(inner),
        }
    }

    fn property_value(&mut self, value: &mut crate::ast::PropertyValue) {
        use crate::ast::PropertyValue;
        match value {
            PropertyValue::Identifier(name) => *name = self.map_value(name),
            PropertyValue::List(items) => {
                for item in items {
                    self.property_value(item);
                }
            }
            PropertyValue::Int(_)
            | PropertyValue::Float(_)
            | PropertyValue::Bool(_)
            | PropertyValue::String(_)
            | PropertyValue::Quantity { .. }
            | PropertyValue::HashL
            | PropertyValue::HashR
            | PropertyValue::HashT => {}
        }
    }

    fn ty(&mut self, ty: &mut Type) {
        match ty {
            Type::Custom(name) | Type::Applied(name, _) | Type::Generic(name, _) => {
                *name = self.map_type(name);
                if let Type::Applied(_, args) | Type::Generic(_, args) = ty {
                    for arg in args {
                        self.ty(arg);
                    }
                }
            }
            Type::Union(items) | Type::Tuple(items) => {
                for item in items {
                    self.ty(item);
                }
            }
            Type::Dyn(inner) | Type::Task(inner) | Type::Ptr(inner) | Type::PtrConst(inner) => {
                self.ty(inner);
            }
            Type::Slice { element, .. } => self.ty(element),
            Type::Function(params, ret) => {
                for param in params {
                    self.ty(param);
                }
                self.ty(ret);
            }
            Type::Vector(element, dims) => {
                self.ty(element);
                for dim in dims {
                    self.dimension(dim);
                }
            }
            Type::Constrained(inner, _) => self.ty(inner),
            Type::IndexIn(carrier, element) => {
                *carrier = self.map_value(carrier);
                self.ty(element);
            }
            Type::Bits(_)
            | Type::Void
            | Type::TypeVar(_)
            | Type::Width(_)
            | Type::Number(_)
            | Type::LayoutPtr(_) => {}
        }
    }

    fn dimension(&mut self, dim: &mut Dimension) {
        if self.validate_dimensions {
            self.check_dimension_validity(dim);
            return;
        }
        match dim {
            Dimension::Anonymous(_) => {}
            Dimension::Named(name, extent) => {
                if self.name_in_type_scope(name) {
                    *extent = 0;
                    return;
                }
                if let Some(constants) = self.dimension_constants {
                    *extent = positive_extent(constants.get(name).copied());
                } else {
                    // Dimension names refer to compile-time declarations,
                    // independently of same-named local value bindings in
                    // executable expressions.
                    *name = self.map_type(name);
                }
            }
            Dimension::Expression(expr, extent) => {
                if let Some(constants) = self.dimension_constants {
                    *extent = positive_extent(self.dimension_expression_value(expr, constants));
                } else {
                    // Import renames apply to the compile-time constants named
                    // inside a formula; type parameters stay untouched.
                    self.rename_dimension_expression(expr);
                }
            }
        }
    }

    fn name_in_type_scope(&self, name: &str) -> bool {
        self.types.iter().any(|scope| scope.contains(name))
    }

    fn dimension_expression_value(
        &self,
        expr: &Expr,
        constants: &HashMap<String, i64>,
    ) -> Option<i64> {
        if self.types.iter().all(|scope| scope.is_empty()) {
            return crate::analysis::gemm_shape::lit(expr, constants);
        }
        // A generic type parameter shadows a same-named module constant.
        let mut visible = constants.clone();
        for scope in &self.types {
            for name in scope {
                visible.remove(name);
            }
        }
        crate::analysis::gemm_shape::lit(expr, &visible)
    }

    fn rename_dimension_expression(&mut self, expr: &mut Expr) {
        match expr {
            Expr::Identifier(name) => *name = self.map_type(name),
            Expr::BinaryOp(_, left, right) => {
                self.rename_dimension_expression(left);
                self.rename_dimension_expression(right);
            }
            Expr::UnaryOp(_, inner) => self.rename_dimension_expression(inner),
            Expr::Cast(inner, ty) => {
                self.rename_dimension_expression(inner);
                self.ty(ty);
            }
            _ => {}
        }
    }

    fn check_dimension_validity(&mut self, dim: &Dimension) {
        match dim {
            Dimension::Anonymous(_) => {}
            Dimension::Named(name, extent) => {
                if *extent == 0 && !self.name_in_type_scope(name) {
                    self.unresolved_dimensions.push(format!(
                        "array dimension '{name}' does not resolve to a positive compile-time integer constant — declare `const {name}: Int = <positive expression>;` (a missing declaration, cycle, runtime value or non-positive result does not count) or use a literal extent"
                    ));
                }
            }
            Dimension::Expression(expr, extent) => {
                if *extent > 0 {
                    return;
                }
                let class = dimension_expression_class(expr, &|name| self.name_in_type_scope(name));
                if class == DimensionExpressionClass::DependsOnTypeParam {
                    return;
                }
                self.unresolved_dimensions.push(format!(
                    "array dimension expression `{expr}` does not resolve to a positive compile-time integer constant — use literals, `const` declarations and integer arithmetic; runtime variables, calls, cycles and non-positive results are not valid extents"
                ));
            }
        }
    }

    fn derivation(&mut self, block: &mut DerivationBlock) {
        for example in &mut block.examples {
            self.derivation_example(example);
        }
        if let Some(e) = &mut block.synthesized {
            self.expr(e);
        }
        if let Some(e) = &mut block.postcondition {
            self.expr(e);
        }
        if let Some(e) = &mut block.precondition {
            self.expr(e);
        }
        if let Some(name) = &mut block.ref_name {
            *name = self.map_value(name);
        }
        for segment in &mut block.chain {
            match segment {
                ChainSegment::Ref(name) => *name = self.map_value(name),
                ChainSegment::Derivation(inner) => self.derivation(inner),
            }
        }
    }

    fn derivation_example(&mut self, example: &mut crate::ast::DerivationExample) {
        for input in &mut example.inputs {
            self.expr(input);
        }
        self.expr(&mut example.output);
    }

    fn expr(&mut self, expr: &mut Expr) {
        match expr {
            Expr::Identifier(name) | Expr::Exists(name) => *name = self.map_value(name),
            Expr::Call(name, args, _) => self.call_expr(name, args),
            Expr::MethodCall(recv, _, args, _) => self.method_call_expr(recv, args),
            Expr::BinaryOp(_, a, b) | Expr::Within(a, b) | Expr::Index(a, b) => {
                self.expr_pair(a, b)
            }
            Expr::UnaryOp(_, inner)
            | Expr::Field(inner, _)
            | Expr::Reflect(inner, _, _)
            | Expr::Deref(inner)
            | Expr::AddrOf(inner)
            | Expr::Consume(inner)
            | Expr::Await(inner) => self.expr(inner),
            Expr::Slice {
                array,
                start,
                end,
                stride,
            } => self.slice_expr(array, start, end, stride),
            Expr::Range { start, end, .. } => self.expr_pair(start, end),
            Expr::Spawn {
                type_name, args, ..
            } => self.spawn_expr(type_name, args),
            Expr::Block(stmts) => self.block_expr(stmts),
            Expr::If(cond, then_e, else_e) => self.if_expr(cond, then_e, else_e),
            Expr::Match(scrutinee, arms) => self.match_expr(scrutinee, arms),
            Expr::Tuple(items) | Expr::List(items) => self.expr_list(items),
            Expr::StructLiteral {
                type_name,
                fields,
                specs,
            } => self.struct_literal_expr(type_name, fields, specs),
            Expr::Lambda(params, body) => self.lambda_expr(params, body),
            Expr::Cast(inner, ty) | Expr::IsType(inner, ty) => self.cast_expr(inner, ty),
            Expr::DerivationBlock(block) => self.derivation(block),
            Expr::PluginIntercept {
                args,
                type_args,
                receiver,
                ..
            } => self.plugin_expr(args, type_args, receiver.as_deref_mut()),
            Expr::Quoted(_)
            | Expr::Decimal(_)
            | Expr::Char(_)
            | Expr::TaggedLiteral(_, _)
            | Expr::TaggedQuotedLiteral(_, _)
            | Expr::Bool(_)
            | Expr::Float(_)
            | Expr::BeginProgram
            | Expr::Wildcard
            | Expr::FormattingAnnotation(_)
            | Expr::UnitLiteral { .. } => {}
        }
    }

    fn call_expr(&mut self, name: &mut String, args: &mut [Expr]) {
        *name = self.map_value(name);
        self.expr_list(args);
    }

    fn method_call_expr(&mut self, recv: &mut Expr, args: &mut [Expr]) {
        self.expr(recv);
        self.expr_list(args);
    }

    fn expr_pair(&mut self, a: &mut Expr, b: &mut Expr) {
        self.expr(a);
        self.expr(b);
    }

    fn expr_list(&mut self, items: &mut [Expr]) {
        for item in items {
            self.expr(item);
        }
    }

    fn slice_expr(
        &mut self,
        array: &mut Expr,
        start: &mut Option<Box<Expr>>,
        end: &mut Option<Box<Expr>>,
        stride: &mut Option<Box<Expr>>,
    ) {
        self.expr(array);
        for part in [start, end, stride].into_iter().flatten() {
            self.expr(part);
        }
    }

    fn spawn_expr(&mut self, type_name: &mut String, args: &mut [Expr]) {
        *type_name = self.map_type(type_name);
        self.expr_list(args);
    }

    fn block_expr(&mut self, stmts: &mut [Statement]) {
        self.push_values(Vec::new());
        self.stmts(stmts);
        self.pop_values();
    }

    fn if_expr(&mut self, cond: &mut Expr, then_e: &mut Expr, else_e: &mut Option<Box<Expr>>) {
        self.expr(cond);
        self.expr(then_e);
        if let Some(e) = else_e {
            self.expr(e);
        }
    }

    fn match_expr(&mut self, scrutinee: &mut Expr, arms: &mut [MatchArm]) {
        self.expr(scrutinee);
        for arm in arms {
            self.match_arm(arm);
        }
    }

    fn struct_literal_expr(
        &mut self,
        type_name: &mut String,
        fields: &mut [(String, Expr)],
        specs: &mut [(String, Expr)],
    ) {
        *type_name = self.map_type(type_name);
        for (_, value) in fields.iter_mut().chain(specs.iter_mut()) {
            self.expr(value);
        }
    }

    fn lambda_expr(&mut self, params: &[String], body: &mut Expr) {
        self.push_values(params.iter().cloned());
        self.expr(body);
        self.pop_values();
    }

    fn cast_expr(&mut self, inner: &mut Expr, ty: &mut Type) {
        self.expr(inner);
        self.ty(ty);
    }

    fn plugin_expr(
        &mut self,
        args: &mut [Expr],
        type_args: &mut [Type],
        receiver: Option<&mut Expr>,
    ) {
        for arg in args {
            self.expr(arg);
        }
        for ty in type_args {
            self.ty(ty);
        }
        if let Some(receiver) = receiver {
            self.expr(receiver);
        }
    }

    fn match_arm(&mut self, arm: &mut MatchArm) {
        let mut binders = Vec::new();
        self.pattern(&mut arm.pattern, &mut binders);
        self.push_values(binders);
        if let Some(guard) = &mut arm.guard {
            self.expr(guard);
        }
        self.expr(&mut arm.body);
        self.pop_values();
    }

    fn stmts(&mut self, stmts: &mut [Statement]) {
        for stmt in stmts {
            self.stmt(stmt);
        }
    }

    fn stmt(&mut self, stmt: &mut Statement) {
        match stmt {
            Statement::Let {
                name,
                names,
                ty,
                expr,
                ..
            } => {
                if let Some(t) = ty {
                    self.ty(t);
                }
                if let Some(e) = expr {
                    self.expr(e);
                }
                let bound_names = names.clone();
                for bound in &bound_names {
                    self.bind_value(bound);
                }
                self.bind_value(name);
            }
            Statement::Assign(lhs, rhs) => {
                self.expr(lhs);
                self.expr(rhs);
            }
            Statement::ArrowAssign { target, value, .. } => {
                if let Some(t) = target {
                    self.expr(t);
                }
                self.expr(value);
            }
            Statement::Term(e) | Statement::EndProgram(e) | Statement::Rollback(e) => {
                if let Some(e) = e {
                    self.expr(e);
                }
            }
            Statement::Tail(e)
            | Statement::Check(e)
            | Statement::Gate(e)
            | Statement::Wait(e)
            | Statement::Expression(e)
            | Statement::Expect(e) => self.expr(e),
            Statement::Guarded(cond, body) => {
                self.expr(cond);
                self.push_values(Vec::new());
                self.stmts(body);
                self.pop_values();
            }
            Statement::Block(body)
            | Statement::SyncBlock(body)
            | Statement::Defer(body)
            | Statement::Mutex(body) => {
                self.push_values(Vec::new());
                self.stmts(body);
                self.pop_values();
            }
            Statement::Foreach {
                item, list, body, ..
            } => {
                self.expr(list);
                self.push_values([item.clone()]);
                self.stmts(body);
                self.pop_values();
            }
            Statement::Match { expr, arms } => {
                self.expr(expr);
                for arm in arms {
                    self.stmt_match_arm(arm);
                }
            }
            Statement::Open(a, b) => {
                self.expr(a);
                self.expr(b);
            }
            Statement::InlineDefn(d) => {
                let name = d.name.clone();
                self.definition(d, true);
                self.bind_value(&name);
            }
            Statement::TrgBinding { name, instance } => {
                self.expr(instance);
                self.bind_value(name);
            }
            Statement::FreeHint(name) | Statement::KeepHint(name) => {
                *name = self.map_value(name);
            }
            Statement::Break
            | Statement::Trap
            | Statement::Halt
            | Statement::Yield
            | Statement::MetadataAssignment(_, _)
            | Statement::InlineAsm { .. } => {}
        }
    }

    fn stmt_match_arm(&mut self, arm: &mut StmtMatchArm) {
        let mut binders = Vec::new();
        for pattern in &mut arm.patterns {
            self.pattern(pattern, &mut binders);
        }
        self.push_values(binders);
        self.stmts(&mut arm.body);
        self.pop_values();
    }

    fn pattern(&mut self, pattern: &mut Pattern, binders: &mut Vec<String>) {
        match pattern {
            Pattern::Wildcard => {}
            Pattern::Literal(e) | Pattern::Range(e, _) | Pattern::RangeInclusive(e, _) => {
                self.expr(e);
                if let Pattern::Range(_, b) | Pattern::RangeInclusive(_, b) = pattern {
                    self.expr(b);
                }
            }
            Pattern::Binding(name) => binders.push(name.clone()),
            Pattern::TypedBinding(name, ty) => {
                binders.push(name.clone());
                self.ty(ty);
            }
            Pattern::EnumVariant(name, subs) => {
                *name = self.map_type(name);
                for sub in subs {
                    self.pattern(sub, binders);
                }
            }
            Pattern::Tuple(subs) | Pattern::Multi(subs) => {
                for sub in subs {
                    self.pattern(sub, binders);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_symbol_name_is_identifier_safe_and_origin_qualified() {
        let a = private_symbol_name(3, "oneError");
        let b = private_symbol_name(4, "oneError");
        assert_ne!(a, b);
        assert!(a.starts_with("__briev_private_m3_"));
        assert_eq!(
            private_identity(&a),
            Some((3, "oneError".to_string())),
            "the exact original name must be recoverable"
        );
        let odd = private_symbol_name(3, "odd#name");
        assert!(odd.contains("odd_23_name"));
        assert_eq!(private_identity(&odd), Some((3, "odd#name".to_string())));
        assert!(is_private_symbol(&a));
    }
}

/// Collect every named type referenced by an item, including local `let`
/// annotations, casts, struct literals, enum payloads and runtime type tests.
/// Used by the import dependency closure so a private type used only inside a
/// selected function body is retained (and then alpha-renamed) with it.
pub(crate) fn referenced_type_names(item: &TopLevel) -> Vec<String> {
    let mut out = Vec::new();
    crate::ast::visit::walk_toplevel(item, &mut |expr| {
        collect_expr_type_names(expr, &mut out);
    });
    collect_toplevel_types(item, &mut out);
    out
}

/// 2026-12-19 (#317): compile a signed constant to a positive extent; zero,
/// negatives and overflows remain unresolved so validation names them.
fn positive_extent(value: Option<i64>) -> usize {
    value
        .and_then(|value| usize::try_from(value).ok())
        .filter(|value| *value > 0)
        .unwrap_or(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DimensionExpressionClass {
    /// Arithmetic over literals only. If the resolved extent is still zero
    /// the expression evaluated to a non-positive value (or did not fold).
    Constant,
    /// Arithmetic over generic type parameters; resolved after substitution.
    DependsOnTypeParam,
    UnknownOrInvalid,
}

/// Classify a dimension expression for validation. Only arithmetic over
/// literals and in-scope generic parameters can be deferred; everything else
/// (runtime names, calls) is invalid here.
fn dimension_expression_class(
    expr: &Expr,
    in_type_scope: &dyn Fn(&str) -> bool,
) -> DimensionExpressionClass {
    match expr {
        Expr::Decimal(_) => DimensionExpressionClass::Constant,
        Expr::Identifier(name) if in_type_scope(name) => {
            DimensionExpressionClass::DependsOnTypeParam
        }
        Expr::UnaryOp(crate::ast::UnaryOpKind::Neg | crate::ast::UnaryOpKind::BitNot, inner) => {
            dimension_expression_class(inner, in_type_scope)
        }
        Expr::BinaryOp(
            crate::ast::BinaryOpKind::Add
            | crate::ast::BinaryOpKind::Sub
            | crate::ast::BinaryOpKind::Mul
            | crate::ast::BinaryOpKind::Div
            | crate::ast::BinaryOpKind::Mod
            | crate::ast::BinaryOpKind::BitAnd
            | crate::ast::BinaryOpKind::BitOr
            | crate::ast::BinaryOpKind::BitXor
            | crate::ast::BinaryOpKind::Shl
            | crate::ast::BinaryOpKind::Shr,
            left,
            right,
        ) => combine_dimension_classes(
            dimension_expression_class(left, in_type_scope),
            dimension_expression_class(right, in_type_scope),
        ),
        Expr::Cast(inner, _) => dimension_expression_class(inner, in_type_scope),
        _ => DimensionExpressionClass::UnknownOrInvalid,
    }
}

fn combine_dimension_classes(
    left: DimensionExpressionClass,
    right: DimensionExpressionClass,
) -> DimensionExpressionClass {
    use DimensionExpressionClass::*;
    match (left, right) {
        (UnknownOrInvalid, _) | (_, UnknownOrInvalid) => UnknownOrInvalid,
        (DependsOnTypeParam, _) | (_, DependsOnTypeParam) => DependsOnTypeParam,
        (Constant, Constant) => Constant,
    }
}

fn push_type_names(ty: &Type, out: &mut Vec<String>) {
    match ty {
        Type::Custom(name) | Type::Applied(name, _) | Type::Generic(name, _) => {
            out.push(name.clone());
            if let Type::Applied(_, args) | Type::Generic(_, args) = ty {
                for arg in args {
                    push_type_names(arg, out);
                }
            }
        }
        Type::Union(items) | Type::Tuple(items) => {
            for item in items {
                push_type_names(item, out);
            }
        }
        Type::Dyn(inner) | Type::Task(inner) | Type::Ptr(inner) | Type::PtrConst(inner) => {
            push_type_names(inner, out)
        }
        Type::Slice { element, .. } => push_type_names(element, out),
        Type::Function(params, ret) => {
            for param in params {
                push_type_names(param, out);
            }
            push_type_names(ret, out);
        }
        Type::Vector(element, dims) => {
            push_type_names(element, out);
            for dim in dims {
                match dim {
                    Dimension::Named(name, _) => out.push(name.clone()),
                    Dimension::Expression(expr, _) => {
                        collect_dimension_expression_names(expr, out);
                    }
                    Dimension::Anonymous(_) => {}
                }
            }
        }
        Type::Constrained(inner, _) => push_type_names(inner, out),
        Type::IndexIn(carrier, element) => {
            out.push(carrier.clone());
            push_type_names(element, out);
        }
        Type::Bits(_)
        | Type::Void
        | Type::TypeVar(_)
        | Type::Width(_)
        | Type::Number(_)
        | Type::LayoutPtr(_) => {}
    }
}

fn collect_dimension_expression_names(expr: &Expr, out: &mut Vec<String>) {
    match expr {
        Expr::Identifier(name) => out.push(name.clone()),
        Expr::BinaryOp(_, left, right) => {
            collect_dimension_expression_names(left, out);
            collect_dimension_expression_names(right, out);
        }
        Expr::UnaryOp(_, inner) => collect_dimension_expression_names(inner, out),
        Expr::Cast(inner, ty) => {
            collect_dimension_expression_names(inner, out);
            push_type_names(ty, out);
        }
        _ => {}
    }
}

fn collect_expr_type_names(expr: &Expr, out: &mut Vec<String>) {
    match expr {
        Expr::Cast(_, ty) | Expr::IsType(_, ty) => push_type_names(ty, out),
        Expr::StructLiteral { type_name, .. } | Expr::Spawn { type_name, .. } => {
            out.push(type_name.clone())
        }
        Expr::Match(_, arms) => {
            for arm in arms {
                collect_pattern_types(&arm.pattern, out);
            }
        }
        _ => {}
    }
}

fn collect_pattern_types(pattern: &Pattern, out: &mut Vec<String>) {
    match pattern {
        Pattern::TypedBinding(_, ty) => push_type_names(ty, out),
        Pattern::EnumVariant(name, subs) => {
            out.push(name.clone());
            for sub in subs {
                collect_pattern_types(sub, out);
            }
        }
        Pattern::Tuple(subs) | Pattern::Multi(subs) => {
            for sub in subs {
                collect_pattern_types(sub, out);
            }
        }
        Pattern::Wildcard
        | Pattern::Literal(_)
        | Pattern::Binding(_)
        | Pattern::Range(_, _)
        | Pattern::RangeInclusive(_, _) => {}
    }
}

fn collect_toplevel_types(item: &TopLevel, out: &mut Vec<String>) {
    if collect_callable_types(item, out) || collect_value_types(item, out) {
        return;
    }
    collect_wrapper_types(item, out);
}

fn push_type_pairs(pairs: &[(String, Type)], out: &mut Vec<String>) {
    for (_, ty) in pairs {
        push_type_names(ty, out);
    }
}

fn collect_callable_types(item: &TopLevel, out: &mut Vec<String>) -> bool {
    match item {
        TopLevel::Definition(d) | TopLevel::CompileTimeDefn(d) | TopLevel::TypeDefOperator(d) => {
            collect_definition_types(d, out)
        }
        TopLevel::Transaction(t) | TopLevel::CompileTimeTxn(t) => collect_transaction_types(t, out),
        TopLevel::TypeDef(td) => collect_type_def_types(td, out),
        TopLevel::Obj(sd) => {
            for txn in &sd.transactions {
                collect_transaction_types(txn, out);
            }
        }
        TopLevel::Cell(cd) => collect_cell_types(cd, out),
        TopLevel::StaticStruct(s) => push_type_pairs(&s.fields, out),
        TopLevel::Enum(e) => collect_enum_types(e, out),
        TopLevel::Trait(t) => {
            push_type_pairs(&t.fields, out);
            for function in &t.functions {
                collect_definition_types(function, out);
            }
        }
        TopLevel::Impl(i) => {
            for function in &i.functions {
                collect_definition_types(function, out);
            }
        }
        TopLevel::IsrHandler(h) => {
            push_type_pairs(&h.params, out);
            collect_statement_types(&h.body, out);
        }
        _ => return false,
    }
    true
}

fn collect_value_types(item: &TopLevel, out: &mut Vec<String>) -> bool {
    match item {
        TopLevel::Constant(c) => push_type_names(&c.ty, out),
        TopLevel::StateDecl(s) => push_type_names(&s.ty, out),
        TopLevel::ResourceDecl(r) => push_type_names(&r.ty, out),
        TopLevel::Device(d) => {
            for field in &d.fields {
                push_type_names(&field.ty, out);
            }
        }
        TopLevel::Data(d) => push_type_names(&d.ty, out),
        TopLevel::Init(i) => push_type_names(&i.ty, out),
        TopLevel::Signature(s) => {
            push_type_pairs(&s.params, out);
            for ty in &s.outputs {
                push_type_names(ty, out);
            }
        }
        TopLevel::ForeignBinding(fb) => {
            push_type_pairs(&fb.inputs, out);
            push_type_pairs(&fb.success_output, out);
            push_type_pairs(&fb.error_fields, out);
        }
        TopLevel::HoldLaw(law) => collect_statement_types(&law.facts, out),
        TopLevel::TestBlock(t) => collect_statement_types(&t.body, out),
        TopLevel::Statement(s) => collect_statement_types(std::slice::from_ref(s.as_ref()), out),
        TopLevel::StageBlock(b) => collect_statement_types(&b.body, out),
        _ => return false,
    }
    true
}

fn collect_wrapper_types(item: &TopLevel, out: &mut Vec<String>) {
    match item {
        TopLevel::Fuzzed { item, cases } => {
            collect_toplevel_types(item, out);
            collect_fuzz_cases(cases, out);
        }
        TopLevel::Export(e) => collect_toplevel_types(&e.inner, out),
        TopLevel::SyncGroup { item, .. } => collect_toplevel_types(item, out),
        TopLevel::Cfg(cfg) => {
            for item in &cfg.items {
                collect_toplevel_types(item, out);
            }
        }
        _ => {}
    }
}

fn collect_fuzz_cases(cases: &[crate::ast::top::FuzzCase], out: &mut Vec<String>) {
    for case in cases {
        collect_fuzz_case(case, out);
    }
}

fn collect_fuzz_case(case: &crate::ast::top::FuzzCase, out: &mut Vec<String>) {
    for (_, expr) in &case.bindings {
        collect_expr_type_names(expr, out);
    }
    collect_expr_type_names(&case.expected, out);
}

fn collect_cell_types(cd: &CellDef, out: &mut Vec<String>) {
    push_type_pairs(&cd.fields, out);
    push_type_pairs(&cd.parameters, out);
    if let Some(t) = &cd.output_type {
        collect_output_types(t, out);
    }
    for txn in &cd.transactions {
        collect_transaction_types(txn, out);
    }
    for defn in &cd.definitions {
        collect_definition_types(defn, out);
    }
}

fn collect_enum_types(e: &crate::ast::top::EnumDefinition, out: &mut Vec<String>) {
    for variant in &e.variants {
        collect_enum_variant(variant, out);
    }
}

fn collect_enum_variant(variant: &crate::ast::top::EnumVariant, out: &mut Vec<String>) {
    match variant {
        crate::ast::top::EnumVariant::Unit(_) => {}
        crate::ast::top::EnumVariant::Tuple(_, tys) => {
            for ty in tys {
                push_type_names(ty, out);
            }
        }
        crate::ast::top::EnumVariant::Struct(_, fields) => push_type_pairs(fields, out),
    }
}

fn collect_definition_types(d: &Definition, out: &mut Vec<String>) {
    for (_, ty) in &d.parameters {
        push_type_names(ty, out);
    }
    if let Some(ty) = &d.output_type {
        collect_output_types(ty, out);
    }
    for ty in &d.outputs {
        push_type_names(ty, out);
    }
    if let Some(v) = &d.variadic_param {
        push_type_names(&v.element_type, out);
    }
    collect_statement_types(&d.body, out);
}

fn collect_transaction_types(t: &Transaction, out: &mut Vec<String>) {
    for (_, ty) in &t.parameters {
        push_type_names(ty, out);
    }
    if let Some(ty) = &t.output_type {
        collect_output_types(ty, out);
    }
    for ty in &t.outputs {
        push_type_names(ty, out);
    }
    if let Some(v) = &t.variadic_param {
        push_type_names(&v.element_type, out);
    }
    collect_statement_types(&t.body, out);
}

fn collect_output_types(out: &OutputType, names: &mut Vec<String>) {
    match out {
        OutputType::Single(ty) => push_type_names(ty, names),
        OutputType::Union(items) | OutputType::Tuple(items) => {
            for item in items {
                collect_output_types(item, names);
            }
        }
        OutputType::Array(inner) => collect_output_types(inner, names),
        OutputType::Named(_, inner) => collect_output_types(inner, names),
    }
}

fn collect_type_def_types(td: &TypeDef, out: &mut Vec<String>) {
    if let Some(parent) = &td.parent {
        if let Expr::Identifier(name) = parent.as_ref() {
            out.push(name.clone());
        }
    }
    if let Some(protocol) = &td.protocol {
        out.push(protocol.clone());
    }
    out.extend(td.traits.iter().cloned());
    for (_, ty) in &td.ports_in {
        push_type_names(ty, out);
    }
    for (_, ty) in &td.ports_out {
        push_type_names(ty, out);
    }
    for slot in &td.body.slots {
        push_type_names(&slot.ty, out);
    }
    for binding in &td.body.bindings {
        push_type_names(&binding.ty, out);
    }
    for member in &td.body.members {
        collect_toplevel_types(member, out);
    }
    for law in &td.body.hold_laws {
        collect_statement_types(&law.facts, out);
    }
}

fn collect_statement_match_types(arms: &[StmtMatchArm], out: &mut Vec<String>) {
    for arm in arms {
        collect_stmt_arm_types(arm, out);
    }
}

fn collect_stmt_arm_types(arm: &StmtMatchArm, out: &mut Vec<String>) {
    for pattern in &arm.patterns {
        collect_pattern_types(pattern, out);
    }
    collect_statement_types(&arm.body, out);
}

fn collect_statement_types(stmts: &[Statement], out: &mut Vec<String>) {
    for stmt in stmts {
        match stmt {
            Statement::Let { ty, .. } => {
                if let Some(ty) = ty {
                    push_type_names(ty, out);
                }
            }
            Statement::InlineDefn(d) => collect_definition_types(d, out),
            Statement::Match { arms, .. } => collect_statement_match_types(arms, out),
            Statement::Guarded(_, body)
            | Statement::Block(body)
            | Statement::SyncBlock(body)
            | Statement::Defer(body)
            | Statement::Mutex(body) => collect_statement_types(body, out),
            Statement::Foreach { body, .. } => collect_statement_types(body, out),
            _ => {}
        }
    }
}
