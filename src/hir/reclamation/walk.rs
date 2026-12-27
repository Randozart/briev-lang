// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! 2026-11-12: HIR constraint construction, mirroring
//! `analysis::reclamation::walk`. Unsupported forms capture their inputs
//! instead of being interpreted as evidence for reclamation.

use super::graph::{Callable, Graph, Node};
use crate::analysis::reclamation::Constraint;
use crate::ast::{BinaryOpKind, Type, UnaryOpKind};
use crate::hir::expr::{HirExpr, HirExprKind, HirLiteral};
use crate::hir::ids::NodeId;
use crate::hir::pattern::{HirPattern, HirPatternKind};
use crate::hir::program::{
    HirCallable, HirCallableKind, HirEnumVariant, HirOutput, HirProgram, HirTypeDef, HirTypeDefKind,
};
use crate::hir::stmt::{HirStmt, HirStmtKind, HirStmtMatchArm};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(super) fn register(graph: &mut Graph, program: &HirProgram) {
    register_globals(graph, program);
    for (name, expression) in &program.const_exprs {
        let node = graph.global(name);
        if let HirExprKind::Literal(HirLiteral::Int(value)) = &expression.kind {
            graph.points[node].clear();
            graph.constants[node].insert(*value);
            graph.inexact_constants.remove(&node);
        }
    }
    for (name, ty) in &program.const_types {
        graph.global(name);
        std::sync::Arc::make_mut(&mut graph.global_types).insert(name.clone(), ty.clone());
    }
    for definition in &program.type_defs {
        register_typedef(graph, definition);
    }
    for definition in &program.type_defs {
        register_methods(graph, definition, program);
    }
    for callable in &program.callables {
        register_free(graph, callable);
    }
    for foreign in &program.foreign {
        let params = foreign
            .params
            .iter()
            .enumerate()
            .map(|(index, (name, ty))| {
                (
                    name.clone(),
                    foreign
                        .param_ownership
                        .get(index)
                        .and_then(|ownership| *ownership),
                    ty.clone(),
                )
            })
            .collect();
        std::sync::Arc::make_mut(&mut graph.foreign_params).insert(foreign.name.clone(), params);
    }
    register_defaults(graph, program);
}

fn register_globals(graph: &mut Graph, program: &HirProgram) {
    for global in &program.globals {
        graph.global(&global.name);
        if let Some(ty) = &global.ty {
            std::sync::Arc::make_mut(&mut graph.global_types)
                .insert(global.name.clone(), ty.clone());
        }
        if let Some(expr) = &global.expr {
            if global.names.len() <= 1 {
                std::sync::Arc::make_mut(&mut graph.initializer_expressions).push((
                    global.name.clone(),
                    global.ty.clone(),
                    expr.clone(),
                ));
            } else {
                // Destructured top-level bindings do not map a single
                // allocation provenance to one global; stay conservative.
                graph.initializer_unprovable = true;
            }
        }
    }
}

fn register_typedef(graph: &mut Graph, definition: &HirTypeDef) {
    let HirTypeDefKind::Enum { variants } = &definition.kind else {
        if definition.has_user_operators {
            std::sync::Arc::make_mut(&mut graph.user_operators).insert(definition.name.clone());
        }
        return;
    };
    for variant in variants {
        let (name, fields) = variant_fields(variant);
        std::sync::Arc::make_mut(&mut graph.constructors).insert(name.clone());
        std::sync::Arc::make_mut(&mut graph.variant_types)
            .insert(name, (definition.type_params.clone(), fields));
    }
    if definition.has_user_operators {
        std::sync::Arc::make_mut(&mut graph.user_operators).insert(definition.name.clone());
    }
}

fn variant_fields(variant: &HirEnumVariant) -> (String, Vec<Type>) {
    match variant {
        HirEnumVariant::Unit(name) => (name.clone(), Vec::new()),
        HirEnumVariant::Tuple(name, fields) => (name.clone(), fields.clone()),
        HirEnumVariant::Struct(name, fields) => (
            name.clone(),
            fields.iter().map(|field| field.ty.clone()).collect(),
        ),
    }
}

fn register_methods(graph: &mut Graph, definition: &HirTypeDef, program: &HirProgram) {
    let field_names = member_field_names(definition);
    let members = program.callables.iter().filter(|callable| {
        callable.owner.as_deref() == Some(definition.name.as_str())
            && !callable.is_impl_fn
            && !callable.trait_default
            && matches!(
                callable.kind,
                HirCallableKind::MemberDefn | HirCallableKind::MemberTransaction
            )
    });
    for callable in members {
        register_method(graph, definition, callable, &field_names);
    }
}

fn member_field_names(definition: &HirTypeDef) -> Vec<String> {
    match &definition.kind {
        HirTypeDefKind::Object { fields } | HirTypeDefKind::Struct { fields } => {
            fields.iter().map(|field| field.name.clone()).collect()
        }
        HirTypeDefKind::Enum { .. } => Vec::new(),
    }
}

fn register_method(
    graph: &mut Graph,
    definition: &HirTypeDef,
    callable: &HirCallable,
    field_names: &[String],
) {
    let key = (definition.name.clone(), callable.name.clone());
    std::sync::Arc::make_mut(&mut graph.methods).insert(key.clone(), None);
    // Member transactions participate in the same receiver/call model as
    // member definitions: `m.insert((k, v))` is a call whose body may unpack
    // and use the argument without retaining its tuple image. Generic
    // owner/method parameters are specialized at the call site exactly like
    // free generic defns. Undo: treat transactions and generic members as
    // shadowing barriers (the pre-2026-12-23 shape).
    let (name, synthetic, implicit) = method_callable(definition, callable, field_names);
    let generic = !synthetic.type_params.is_empty();
    if implicit {
        std::sync::Arc::make_mut(&mut graph.implicit_receivers)
            .insert(name.clone(), field_names.to_vec());
    }
    if generic {
        std::sync::Arc::make_mut(&mut graph.generics)
            .insert(name.clone(), std::sync::Arc::new(synthetic));
    } else if callable.kind == HirCallableKind::MemberTransaction {
        register_transaction(graph, &synthetic);
    } else {
        register_definition(graph, &synthetic);
    }
    std::sync::Arc::make_mut(&mut graph.methods).insert(key, Some(name));
}

fn method_callable(
    definition: &HirTypeDef,
    callable: &HirCallable,
    field_names: &[String],
) -> (String, HirCallable, bool) {
    let name = format!("{}::{}", definition.name, callable.name);
    let implicit = !explicit_receiver(definition, callable, field_names);
    let mut synthetic = callable.clone();
    synthetic.name = name.clone();
    synthetic.owner = None;
    synthetic.is_impl_fn = false;
    synthetic.trait_default = false;
    synthetic.is_isr = false;
    if !definition.type_params.is_empty() || !callable.type_params.is_empty() {
        synthetic.type_params = member_type_params(definition, callable);
    }
    if implicit {
        synthetic.params.insert(
            0,
            super::super::program::HirParam {
                name: "self".to_string(),
                ty: receiver_type(definition),
            },
        );
    }
    (name, synthetic, implicit)
}

fn member_type_params(definition: &HirTypeDef, callable: &HirCallable) -> Vec<String> {
    let mut params = definition.type_params.clone();
    for param in &callable.type_params {
        if !params.contains(param) {
            params.push(param.clone());
        }
    }
    params
}

fn receiver_type(definition: &HirTypeDef) -> Type {
    if definition.type_params.is_empty() {
        Type::Custom(definition.name.clone())
    } else {
        Type::Applied(
            definition.name.clone(),
            definition
                .type_params
                .iter()
                .cloned()
                .map(Type::Custom)
                .collect(),
        )
    }
}

fn explicit_receiver(
    definition: &HirTypeDef,
    callable: &HirCallable,
    field_names: &[String],
) -> bool {
    if !matches!(
        callable.kind,
        HirCallableKind::MemberDefn | HirCallableKind::MemberTransaction
    ) || super::uses_implicit_receiver(callable, field_names)
    {
        return false;
    }
    callable.params.first().is_some_and(|receiver| {
        receiver.ty.universe_key() == Some(definition.name.as_str())
            || matches!(&receiver.ty, Type::Custom(name) if name == "Self")
    })
}

fn register_specialized(
    graph: &mut Graph,
    generic: &HirCallable,
    definition: &HirCallable,
    name: &str,
) {
    if let Some(fields) = graph.implicit_receivers.get(&generic.name).cloned() {
        std::sync::Arc::make_mut(&mut graph.implicit_receivers).insert(name.to_string(), fields);
    }
    if matches!(
        definition.kind,
        HirCallableKind::Transaction | HirCallableKind::MemberTransaction
    ) {
        register_transaction(graph, definition);
    } else {
        register_definition(graph, definition);
    }
}

fn register_free(graph: &mut Graph, callable: &HirCallable) {
    if callable.owner.is_some() || callable.is_isr || callable.trait_default || callable.is_impl_fn
    {
        return;
    }
    match callable.kind {
        HirCallableKind::Defn => {
            if !callable.type_params.is_empty() {
                std::sync::Arc::make_mut(&mut graph.generics)
                    .insert(callable.name.clone(), std::sync::Arc::new(callable.clone()));
                return;
            }
            register_definition(graph, callable);
        }
        HirCallableKind::Transaction => register_transaction(graph, callable),
        _ => {}
    }
}

fn register_definition(graph: &mut Graph, callable: &HirCallable) {
    register_callable(
        graph,
        &callable.name,
        callable.params.len(),
        Some(callable.id),
    );
    let params: Vec<(String, Type)> = callable
        .params
        .iter()
        .map(|param| (param.name.clone(), param.ty.clone()))
        .collect();
    std::sync::Arc::make_mut(&mut graph.bodies).insert(
        callable.name.clone(),
        std::sync::Arc::new((params, callable.body.statements.clone())),
    );
    register_result(graph, &callable.name, callable.outputs.as_ref(), false);
}

fn register_transaction(graph: &mut Graph, callable: &HirCallable) {
    register_callable(
        graph,
        &callable.name,
        callable.params.len(),
        Some(callable.id),
    );
    let mut body = callable.body.statements.clone();
    if let Some(contract) = &callable.contract {
        body.push(contract_statement(contract.pre.clone()));
        body.push(contract_statement(contract.post.clone()));
    }
    let params: Vec<(String, Type)> = callable
        .params
        .iter()
        .map(|param| (param.name.clone(), param.ty.clone()))
        .collect();
    std::sync::Arc::make_mut(&mut graph.bodies)
        .insert(callable.name.clone(), std::sync::Arc::new((params, body)));
    register_result(
        graph,
        &callable.name,
        callable.outputs.as_ref(),
        callable.is_reactive,
    );
    if callable.is_reactive {
        std::sync::Arc::make_mut(&mut graph.entry_nodes).insert(callable.name.clone());
    }
    if callable.is_async {
        graph.unsupported.insert(callable.name.clone());
    }
}

fn contract_statement(expression: HirExpr) -> HirStmt {
    HirStmt {
        id: NodeId(0),
        span: expression.span,
        kind: HirStmtKind::Expression(expression),
    }
}

fn register_result(graph: &mut Graph, name: &str, output: Option<&HirOutput>, void_default: bool) {
    let ty = output.and_then(output_value_type);
    let scalar = match output {
        Some(HirOutput::Single(ty)) => scalar_result(graph, ty),
        None => void_default,
        _ => false,
    };
    if let Some(ty) = ty {
        std::sync::Arc::make_mut(&mut graph.return_types)
            .insert(name.into(), std::sync::Arc::new(ty.into()));
    }
    if scalar {
        return;
    }
    std::sync::Arc::make_mut(&mut graph.handle_returns).insert(name.into());
    // 2026-12-20: a direct pointer result carries the address itself. Keep
    // real allocation edges and transfer checks. Restore the image if the
    // raw pointer ABI ever materializes storage at the return boundary.
    if matches!(output, Some(HirOutput::Single(Type::Ptr(_)))) {
        return;
    }
    let image = graph.allocation(name);
    std::sync::Arc::make_mut(&mut graph.image_nodes).insert(image);
    let result = graph.callables[name].result;
    graph.copy(image, result);
}

fn output_value_type(output: &HirOutput) -> Option<Type> {
    match output {
        HirOutput::Tuple(items) => items
            .iter()
            .map(output_value_type)
            .collect::<Option<Vec<_>>>()
            .map(Type::Tuple),
        HirOutput::Named(_, inner) => output_value_type(inner),
        _ => output.all_types().into_iter().next(),
    }
}

fn scalar_result(graph: &Graph, ty: &Type) -> bool {
    let fields = ty
        .universe_key()
        .and_then(|key| graph.universe.get(key))
        .is_some_and(|resolved| !resolved.fields.is_empty());
    if fields {
        return false;
    }
    crate::type_universe::protocol_category(&graph.universe, ty).is_some_and(|category| {
        matches!(
            category.as_str(),
            "Int" | "UInt" | "Bool" | "Float" | "Char" | "Bit"
        )
    })
}

fn register_defaults(graph: &mut Graph, program: &HirProgram) {
    for callable in &program.callables {
        if !callable.trait_default || callable.body.statements.is_empty() {
            continue;
        }
        if graph.callables.contains_key(&callable.name)
            || graph.generics.contains_key(&callable.name)
        {
            continue;
        }
        let mut generic = callable.clone();
        generic.type_params = vec!["Self".into()];
        std::sync::Arc::make_mut(&mut graph.generics)
            .insert(callable.name.clone(), std::sync::Arc::new(generic));
    }
}

fn register_callable(
    graph: &mut Graph,
    name: &str,
    count: usize,
    id: Option<crate::hir::ids::DefId>,
) {
    let params = (0..count).map(|_| graph.root()).collect();
    let result = graph.node();
    if let Some(id) = id {
        std::sync::Arc::make_mut(&mut graph.owner_ids).insert(name.into(), id);
    }
    std::sync::Arc::make_mut(&mut graph.callables).insert(name.into(), Callable { params, result });
}

pub(super) fn build_owner(graph: &mut Graph, owner: &str) {
    if !graph.built.insert(owner.into()) {
        return;
    }
    if let Some(declaration) = graph.bodies.get(owner).cloned() {
        body(graph, owner, &declaration.0, &declaration.1);
    }
}

/// Build the synthetic process-initializer owner used by the #254 privacy
/// proof. Each top-level `let` is an assignment into its HIR global node so
/// the ordinary copy/store points graph carries allocation provenance.
pub(super) fn build_global_initializers(graph: &mut Graph) {
    if graph.initializer_expressions.is_empty() {
        return;
    }
    let statements: Vec<HirStmt> = graph
        .initializer_expressions
        .iter()
        .map(|(name, ty, expr)| {
            let target = HirExpr {
                id: NodeId(0),
                span: None,
                ty: ty.clone(),
                kind: HirExprKind::Identifier(name.clone()),
            };
            HirStmt {
                id: NodeId(0),
                span: None,
                kind: HirStmtKind::Assign(target, expr.clone()),
            }
        })
        .collect();
    register_callable(
        graph,
        crate::analysis::reclamation::GLOBAL_INIT_OWNER,
        0,
        None,
    );
    body(
        graph,
        crate::analysis::reclamation::GLOBAL_INIT_OWNER,
        &[],
        &statements,
    );
}

fn body(graph: &mut Graph, owner: &str, params: &[(String, Type)], statements: &[HirStmt]) {
    let Some(callable) = graph.callables.get(owner).cloned() else {
        return;
    };
    let bindings = params
        .iter()
        .zip(callable.params)
        .map(|((name, _), node)| (name.clone(), node))
        .collect();
    let types = params.iter().cloned().collect();
    let param_names = params.iter().map(|(name, _)| name.clone()).collect();
    let mut builder = Builder {
        graph,
        owner,
        bindings,
        types,
        result: callable.result,
        param_names,
        alloc_bindings: BTreeSet::new(),
        implicit_receiver: None,
        implicit_fields: BTreeSet::new(),
        loop_depth: 0,
        expression_sites: Vec::new(),
    };
    builder.bind_implicit_receiver();
    builder.statements(statements);
}

struct Builder<'a> {
    graph: &'a mut Graph,
    owner: &'a str,
    bindings: BTreeMap<String, Node>,
    types: BTreeMap<String, Type>,
    result: Node,
    param_names: BTreeSet<String>,
    alloc_bindings: BTreeSet<String>,
    /// 2026-12-06: receiver node + field names for an implicit-receiver
    /// member. Mirrors the AST Builder fields.
    implicit_receiver: Option<Node>,
    implicit_fields: BTreeSet<String>,
    loop_depth: usize,
    /// 2026-12-24 (PE-4 W1): expression ids currently being evaluated, so an
    /// allocation created by a call/intrinsic keeps the call expression's
    /// stable HIR identity after its argument walks return.
    expression_sites: Vec<NodeId>,
}

impl Builder<'_> {
    fn allocate(&mut self) -> Node {
        let site = self.expression_sites.last().copied();
        self.graph.allocation_at(self.owner, site)
    }

    fn allocate_at(&mut self, site: Option<NodeId>) -> Node {
        self.graph.allocation_at(self.owner, site)
    }

    /// 2026-12-06: mirror of the AST `bind_implicit_receiver`.
    fn bind_implicit_receiver(&mut self) {
        let Some(fields) = self.graph.implicit_receivers.get(self.owner).cloned() else {
            return;
        };
        let Some(receiver) = self.bindings.get("self").copied() else {
            return;
        };
        self.implicit_receiver = Some(receiver);
        for field in fields {
            self.implicit_fields.insert(field.clone());
            if self.bindings.contains_key(&field) {
                continue;
            }
            let node = self.graph.node();
            self.graph
                .constraints
                .push(Constraint::FieldLoad(receiver, field.clone(), node));
            self.bindings.insert(field, node);
        }
    }

    fn binding(&mut self, name: &str) -> Node {
        if let Some(node) = self.bindings.get(name) {
            return *node;
        }
        self.graph.global(name)
    }

    fn local(&mut self, name: &str) -> Node {
        if let Some(node) = self.bindings.get(name) {
            return *node;
        }
        let node = self.graph.node();
        self.bindings.insert(name.into(), node);
        node
    }

    fn statements(&mut self, statements: &[HirStmt]) {
        for statement in statements {
            self.statement(statement);
        }
    }

    fn statement(&mut self, statement: &HirStmt) {
        match &statement.kind {
            HirStmtKind::Let {
                name,
                names,
                expr,
                ty,
                ..
            } => self.statement_let(name, names, ty.as_ref(), expr.as_ref()),
            HirStmtKind::Assign(target, value) => self.statement_assign(target, value),
            HirStmtKind::Term(Some(value)) | HirStmtKind::Tail(value) => {
                let value = self.expression(value);
                self.graph.copy(value, self.result);
            }
            HirStmtKind::Term(None) => {}
            HirStmtKind::Expression(value)
            | HirStmtKind::Check(value)
            | HirStmtKind::Gate(value) => {
                self.expression(value);
            }
            HirStmtKind::Guarded(condition, body) => {
                self.expression(condition);
                self.statements(body);
            }
            HirStmtKind::Block(body)
            | HirStmtKind::SyncBlock(body)
            | HirStmtKind::Mutex(body)
            | HirStmtKind::Defer(body) => self.statements(body),
            HirStmtKind::Foreach {
                item, list, body, ..
            } => {
                if matches!(list.kind, HirExprKind::Range { .. }) {
                    self.types.insert(item.clone(), Type::int());
                }
                let source = self.expression(list);
                let target = self.local(item);
                self.load(source, target);
                self.loop_depth += 1;
                self.statements(body);
                self.loop_depth -= 1;
            }
            HirStmtKind::Match { expr, arms } => self.statement_match(expr, arms),
            HirStmtKind::ArrowAssign { target, value, .. } => {
                let value = self.expression(value);
                if let Some(target) = target {
                    let target = self.expression(target);
                    let backing = self.allocate_at(Some(statement.id));
                    self.graph.growers.insert(self.owner.into());
                    // 2026-11-12: mark the proxy as container storage, not an
                    // element value. Element reads exclude it; container escape
                    // still reaches it through `root_contents`.
                    self.graph.container_storage.insert(backing);
                    self.graph
                        .constraints
                        .push(Constraint::Store(target, backing));
                    self.graph
                        .constraints
                        .push(Constraint::Store(target, value));
                }
            }
            HirStmtKind::EndProgram(value) | HirStmtKind::Rollback(value) => {
                if let Some(value) = value {
                    self.expression(value);
                }
            }
            HirStmtKind::KeepHint(name) => {
                let value = self.binding(name);
                self.capture(&[value]);
            }
            HirStmtKind::FreeHint(name) if self.graph.loop_observations.is_some() => {
                let node = self.binding(name);
                self.observe(node, false);
            }
            HirStmtKind::Break
            | HirStmtKind::Trap
            | HirStmtKind::Halt
            | HirStmtKind::MetadataAssignment(..)
            | HirStmtKind::FreeHint(_) => {}
            _ => self.unsupported(),
        }
    }

    fn statement_match(&mut self, expression: &HirExpr, arms: &[HirStmtMatchArm]) {
        let value = self.expression(expression);
        let ty = self.expression_type(expression);
        for arm in arms {
            self.statement_arm_typed(arm, value, ty.as_ref());
        }
    }

    fn statement_arm_typed(&mut self, arm: &HirStmtMatchArm, value: Node, ty: Option<&Type>) {
        for pattern in &arm.patterns {
            self.pattern_types(pattern, ty);
        }
        self.statement_arm(value, arm);
    }

    fn bind_types(
        &mut self,
        name: &str,
        names: &[String],
        declared: Option<&Type>,
        expr: Option<&HirExpr>,
    ) {
        let Some(ty) = declared
            .cloned()
            .or_else(|| expr.and_then(|expr| self.expression_type(expr)))
        else {
            return;
        };
        self.types.insert(name.into(), ty.clone());
        if names.len() <= 1 {
            return;
        }
        if let Type::Tuple(elements) = ty {
            self.types.extend(names.iter().cloned().zip(elements));
        }
    }

    fn statement_let(
        &mut self,
        name: &str,
        names: &[String],
        ty: Option<&Type>,
        expr: Option<&HirExpr>,
    ) {
        self.bind_types(name, names, ty, expr);
        let target = self.local(name);
        let Some(expr) = expr else { return };
        if self.value_allocates(expr) {
            self.alloc_bindings.insert(name.into());
        }
        let value = self.expression(expr);
        if names.len() <= 1 {
            self.graph.copy(value, target);
            return;
        }
        self.destructure_names(value, names);
    }

    fn statement_assign(&mut self, target: &HirExpr, value_expr: &HirExpr) {
        let allocating = self.value_allocates(value_expr);
        let value = self.expression(value_expr);
        if allocating {
            if let HirExprKind::Identifier(name) = &target.kind {
                self.alloc_bindings.insert(name.clone());
            }
        }
        self.record_publish_value(target, value_expr);
        self.assign(target, value, allocating);
    }

    /// 2026-12-06: mirror of the AST `record_publish_value`.
    fn record_publish_value(&mut self, target: &HirExpr, value_expr: &HirExpr) {
        let Some(receiver) = self.publish_receiver_index(target) else {
            return;
        };
        if let HirExprKind::Identifier(name) = &value_expr.kind {
            if let Some(index) = self.parameter_index(name) {
                self.graph
                    .publish_exports
                    .entry(self.owner.into())
                    .or_default()
                    .insert(index);
                self.graph.publication.store(self.owner, receiver);
                return;
            }
        }
        if self.value_may_own_storage(value_expr) {
            self.graph.publication.store(self.owner, receiver);
            self.graph.publish_uncovered.insert(self.owner.into());
        }
    }

    /// 2026-12-06: mirror of the AST `value_may_own_storage`.
    fn value_may_own_storage(&self, expr: &HirExpr) -> bool {
        match &expr.kind {
            HirExprKind::Literal(HirLiteral::Int(_) | HirLiteral::TaggedInt(..))
            | HirExprKind::Literal(HirLiteral::Float(_))
            | HirExprKind::Literal(HirLiteral::Bool(_))
            | HirExprKind::Literal(HirLiteral::Char(_)) => false,
            HirExprKind::Identifier(name) => self
                .types
                .get(name)
                .map(|ty| !scalar_result(self.graph, ty))
                .unwrap_or(true),
            _ => self
                .expression_type(expr)
                .map(|ty| !scalar_result(self.graph, &ty))
                .unwrap_or(true),
        }
    }

    /// The incoming parameter index a store target projects through, if any.
    fn publish_receiver_index(&self, target: &HirExpr) -> Option<usize> {
        match &target.kind {
            HirExprKind::Field { receiver, .. } => match projection_root_and_path(receiver) {
                Some((root, _)) => match &root.kind {
                    HirExprKind::Identifier(name) => self.parameter_index(name),
                    _ => None,
                },
                None => None,
            },
            HirExprKind::Identifier(name) if self.implicit_fields.contains(name) => {
                self.parameter_index("self")
            }
            _ => None,
        }
    }

    fn statement_arm(&mut self, value: Node, arm: &HirStmtMatchArm) {
        for pattern in &arm.patterns {
            self.pattern(pattern, value);
        }
        self.statements(&arm.body);
    }

    fn assign(&mut self, target: &HirExpr, value: Node, allocating: bool) {
        if let HirExprKind::Identifier(name) = &target.kind {
            // 2026-12-06: a bare store to an implicit receiver's field is a
            // store through the receiver. Mirrors the AST `assign`.
            if let Some(receiver) = self.implicit_receiver {
                if self.implicit_fields.contains(name) {
                    if allocating {
                        self.graph.publication.store(self.owner, 0);
                    }
                    self.graph.constraints.push(Constraint::FieldStore(
                        receiver,
                        name.clone(),
                        value,
                    ));
                    return;
                }
            }
            let target = self.binding(name);
            self.graph.copy(value, target);
            return;
        }
        if self.assign_field(target, value, allocating) {
            return;
        }
        let base = match &target.kind {
            HirExprKind::Field { receiver, .. }
            | HirExprKind::Index(receiver, _)
            | HirExprKind::Deref(receiver) => self.expression(receiver),
            _ => {
                self.unsupported();
                if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
                    eprintln!("reclamation HIR unsupported {}", self.owner);
                }
                return;
            }
        };
        self.graph.constraints.push(Constraint::Store(base, value));
    }

    fn assign_field(&mut self, target: &HirExpr, value: Node, allocating: bool) -> bool {
        if !matches!(target.kind, HirExprKind::Field { .. }) {
            return false;
        }
        if let Some((root, path)) = projection_root_and_path(target) {
            self.record_incoming_store(allocating, root);
            let base = self.forwarded_value(root);
            self.graph
                .constraints
                .push(Constraint::FieldStore(base, path, value));
            return true;
        }
        if let HirExprKind::Field { receiver, name } = &target.kind {
            let base = self.expression(receiver);
            self.graph
                .constraints
                .push(Constraint::FieldStore(base, name.clone(), value));
        }
        true
    }

    fn record_incoming_store(&mut self, allocating: bool, root: &HirExpr) {
        if !allocating {
            return;
        }
        if let HirExprKind::Identifier(root_name) = &root.kind {
            if let Some(index) = self.parameter_index(root_name) {
                self.graph.publication.store(self.owner, index);
            }
        }
    }

    fn load(&mut self, base: Node, value: Node) {
        self.graph.constraints.push(Constraint::Load(base, value));
    }

    fn destructure_names(&mut self, value: Node, names: &[String]) {
        for (index, name) in names.iter().enumerate() {
            let target = self.local(name);
            self.graph
                .constraints
                .push(Constraint::FieldLoad(value, index.to_string(), target));
        }
    }

    fn pattern(&mut self, pattern: &HirPattern, value: Node) {
        match &pattern.kind {
            HirPatternKind::Binding(name) | HirPatternKind::TypedBinding(name, _) => {
                let target = self.local(name);
                self.graph.copy(value, target);
            }
            HirPatternKind::EnumVariant(variant, fields) => {
                let payload = self.graph.node();
                let variant = self
                    .graph
                    .constructor_key(variant)
                    .unwrap_or_else(|| variant.clone());
                self.graph.constraints.push(Constraint::FieldLoad(
                    value,
                    format!("@variant:{variant}"),
                    payload,
                ));
                for field in fields {
                    self.pattern(field, payload);
                }
            }
            HirPatternKind::Tuple(fields) => {
                for (index, field) in fields.iter().enumerate() {
                    let payload = self.graph.node();
                    self.graph.constraints.push(Constraint::FieldLoad(
                        value,
                        index.to_string(),
                        payload,
                    ));
                    self.pattern(field, payload);
                }
            }
            HirPatternKind::Multi(patterns) => {
                for pattern in patterns {
                    self.pattern(pattern, value);
                }
            }
            HirPatternKind::Literal(expression) => {
                self.expression(expression);
            }
            HirPatternKind::Range(start, end) | HirPatternKind::RangeInclusive(start, end) => {
                self.expression(start);
                self.expression(end);
            }
            HirPatternKind::Wildcard => {}
        }
    }

    fn pattern_types(&mut self, pattern: &HirPattern, ty: Option<&Type>) {
        match &pattern.kind {
            HirPatternKind::Binding(name) => {
                if let Some(ty) = ty {
                    self.types.insert(name.clone(), ty.clone());
                }
            }
            HirPatternKind::TypedBinding(name, ty) => {
                self.types.insert(name.clone(), ty.clone());
            }
            HirPatternKind::EnumVariant(name, patterns) => {
                self.variant_pattern_types(name, patterns, ty)
            }
            HirPatternKind::Tuple(patterns) => {
                if let Some(Type::Tuple(fields)) = ty {
                    for (pattern, field) in patterns.iter().zip(fields) {
                        self.pattern_types(pattern, Some(field));
                    }
                }
            }
            HirPatternKind::Multi(patterns) => {
                for pattern in patterns {
                    self.pattern_types(pattern, ty);
                }
            }
            _ => {}
        }
    }

    fn variant_pattern_types(&mut self, name: &str, patterns: &[HirPattern], ty: Option<&Type>) {
        let name = self
            .graph
            .constructor_key(name)
            .unwrap_or_else(|| name.into());
        let Some((params, fields)) = self.graph.variant_types.get(&name).cloned() else {
            return;
        };
        let args = match ty {
            Some(Type::Applied(_, args) | Type::Generic(_, args)) => args.as_slice(),
            _ => &[],
        };
        let substitution = params.into_iter().zip(args.iter().cloned()).collect();
        for (pattern, field) in patterns.iter().zip(fields) {
            self.pattern_types(
                pattern,
                Some(&crate::typechecker::substitute_type(&field, &substitution)),
            );
        }
    }

    fn tuple(&mut self, expression: NodeId, values: &[HirExpr]) -> Node {
        let root = self.allocate();
        self.graph
            .tuple_sites
            .insert(root, (self.owner.to_string(), expression));
        if self.loop_depth > 0 {
            self.graph.loop_tuple_sites.insert(root);
        }
        for (index, expression) in values.iter().enumerate() {
            let value = self.expression(expression);
            self.graph
                .constraints
                .push(Constraint::FieldStore(root, index.to_string(), value));
        }
        root
    }

    fn mark_opaque_call_args(&mut self, args: &[Node]) {
        self.graph.opaque_call_args.extend(args.iter().copied());
    }

    // 2026-12-22: only a bare identifier passed to a modeled helper
    // or used as the base of a field store may forward the receiver.
    fn forwarded_value(&mut self, expression: &HirExpr) -> Node {
        if let HirExprKind::Identifier(name) = &expression.kind {
            let node = self.binding(name);
            self.observe(node, true);
            return node;
        }
        self.expression(expression)
    }

    fn observe(&mut self, node: Node, forwarded: bool) {
        let Some(obs) = &mut self.graph.loop_observations else {
            return;
        };
        obs.reads.push(node);
        if !forwarded {
            obs.non_forwarded.push(node);
        }
    }

    fn expression(&mut self, expression: &HirExpr) -> Node {
        self.expression_sites.push(expression.id);
        let node = self.expression_value(expression);
        self.expression_sites.pop();
        self.observe(node, false);
        node
    }

    fn expression_value(&mut self, expression: &HirExpr) -> Node {
        match &expression.kind {
            HirExprKind::Identifier(name) => self.binding(name),
            HirExprKind::Literal(HirLiteral::Int(value)) => {
                let node = self.graph.node();
                self.graph.constants[node].insert(*value);
                node
            }
            HirExprKind::Literal(HirLiteral::Bytes(_)) => self.graph.root(),
            HirExprKind::Call { callee, args, .. } => self.call(callee, args),
            other => self.expression_structural(expression, other),
        }
    }

    fn expression_structural(&mut self, expression: &HirExpr, kind: &HirExprKind) -> Node {
        match kind {
            HirExprKind::StructLiteral { .. }
            | HirExprKind::List(_)
            | HirExprKind::Tuple(_)
            | HirExprKind::Slice { .. }
            | HirExprKind::Index(..)
            | HirExprKind::Field { .. }
            | HirExprKind::Deref(_)
            | HirExprKind::Cast { .. }
            | HirExprKind::MethodCall { .. }
            | HirExprKind::Consume(_)
            | HirExprKind::AddrOf(_)
            | HirExprKind::IsType { .. } => self.expression_composite(expression, kind),
            HirExprKind::Unary { op, inner } => self.unary(*op, inner),
            HirExprKind::Binary { op, left, right } => self.binary(*op, left, right),
            HirExprKind::Reflect { receiver, name, .. } => {
                let value = self.expression(receiver);
                if matches!(
                    name.as_str(),
                    "Length"
                        | "Size"
                        | "Count"
                        | "Bytes"
                        | "Bits"
                        | "Capacity"
                        | "Alignment"
                        | "StorageClass"
                ) {
                    return self.graph.unknown_value();
                }
                if !matches!(name.as_str(), "Ptr" | "Data" | "Address") {
                    self.unsupported();
                    if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
                        eprintln!("reclamation HIR unsupported {}", self.owner);
                    }
                    self.capture(&[value]);
                }
                value
            }
            HirExprKind::If {
                condition,
                then_branch,
                else_branch,
            } => {
                self.expression(condition);
                let result = self.graph.unknown_value();
                let yes = self.expression(then_branch);
                self.graph.copy(yes, result);
                if let Some(no) = else_branch {
                    let value = self.expression(no);
                    self.graph.copy(value, result);
                }
                result
            }
            HirExprKind::Match { scrutinee, arms } => {
                let ty = self.expression_type(scrutinee);
                let value = self.expression(scrutinee);
                let result = self.graph.node();
                for arm in arms {
                    self.pattern_types(&arm.pattern, ty.as_ref());
                    self.expression_arm(value, result, arm);
                }
                result
            }
            HirExprKind::Block(statements) => self.block(statements),
            HirExprKind::Range { start, end, .. } => {
                self.expression(start);
                self.expression(end);
                self.graph.node()
            }
            HirExprKind::Literal(
                HirLiteral::Bool(_)
                | HirLiteral::Char(_)
                | HirLiteral::Float(_)
                | HirLiteral::BeginProgram,
            )
            | HirExprKind::UnitLiteral { .. }
            | HirExprKind::Other("formatting-annotation")
            | HirExprKind::Other("exists") => self.graph.node(),
            _ => {
                if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
                    eprintln!(
                        "reclamation HIR unsupported expression in {}: {expression:?}",
                        self.owner
                    );
                }
                self.unsupported();
                if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
                    eprintln!("reclamation HIR unsupported {}", self.owner);
                }
                self.graph.root()
            }
        }
    }

    fn expression_composite(&mut self, expression: &HirExpr, kind: &HirExprKind) -> Node {
        match kind {
            HirExprKind::StructLiteral { fields, specs, .. } => {
                let root = self.allocate();
                for (field, value) in fields.iter().chain(specs) {
                    let value = self.expression(value);
                    self.graph
                        .constraints
                        .push(Constraint::FieldStore(root, field.clone(), value));
                }
                root
            }
            HirExprKind::List(values) => {
                let root = self.allocate();
                for value in values {
                    self.store_expression(root, value);
                }
                root
            }
            HirExprKind::Tuple(values) => self.tuple(expression.id, values),
            HirExprKind::Slice {
                array,
                start,
                end,
                stride,
            } => {
                let base = self.indexed_base(array);
                for bound in [start, end, stride].into_iter().flatten() {
                    self.expression(bound);
                }
                let result = self.allocate();
                self.graph.copy(base, result);
                self.graph
                    .constraints
                    .push(Constraint::CopyMemory(base, result));
                result
            }
            HirExprKind::Index(base, index) => {
                self.expression(index);
                let base = self.indexed_base(base);
                let result = self.graph.node();
                self.load(base, result);
                result
            }
            HirExprKind::Field { receiver, name } => {
                let base = self.expression(receiver);
                let result = if self.graph.constructor_key(name).is_some() {
                    self.allocate()
                } else {
                    self.graph.node()
                };
                self.graph
                    .constraints
                    .push(Constraint::FieldLoad(base, name.clone(), result));
                result
            }
            HirExprKind::Deref(base) => {
                let base = self.expression(base);
                let result = self.graph.node();
                self.load(base, result);
                result
            }
            HirExprKind::Cast { inner, to, .. } => self.cast(inner, to),
            HirExprKind::MethodCall {
                receiver,
                name,
                args,
                analysis_id,
            } => {
                if analysis_id.is_some() {
                    self.unsupported();
                    if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
                        eprintln!("reclamation HIR unsupported {}", self.owner);
                    }
                    return self.graph.root();
                }
                if crate::intrinsic_signatures::get_intrinsic_signature(name)
                    .is_some_and(|signature| !signature.observable)
                {
                    let mut values = vec![self.expression(receiver)];
                    values.extend(args.iter().map(|argument| self.expression(argument)));
                    self.intrinsic_or_unknown(name, &values)
                } else {
                    self.method_call(receiver, name, args)
                }
            }
            HirExprKind::Consume(value) => self.expression(value),
            HirExprKind::AddrOf(value) => {
                let value = self.expression(value);
                let result = self.allocate();
                self.graph
                    .constraints
                    .push(Constraint::Store(result, value));
                result
            }
            HirExprKind::IsType { inner, .. } => {
                self.expression(inner);
                self.graph.node()
            }
            _ => {
                self.unsupported();
                if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
                    eprintln!("reclamation HIR unsupported {}", self.owner);
                }
                self.graph.root()
            }
        }
    }

    fn indexed_base(&mut self, expression: &HirExpr) -> Node {
        let value = self.expression(expression);
        match self.expression_type(expression) {
            Some(ty) if self.has_user_operators(&ty) => {
                self.unsupported();
                if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
                    eprintln!("reclamation HIR unsupported {}", self.owner);
                }
                self.capture(&[value]);
            }
            None => {
                // 2026-12-04: parity with the AST walk — an unresolved base type
                // is a type-resolution gap, not a user-operator effect. Capture
                // conservatively without unclassifying the callable.
                self.capture(&[value]);
            }
            Some(_) => {}
        }
        value
    }

    fn store_expression(&mut self, target: Node, value: &HirExpr) {
        let value = self.expression(value);
        self.graph
            .constraints
            .push(Constraint::Store(target, value));
    }

    fn expression_arm(&mut self, value: Node, result: Node, arm: &crate::hir::expr::HirMatchArm) {
        self.pattern(&arm.pattern, value);
        if let Some(guard) = &arm.guard {
            self.expression(guard);
        }
        let value = self.expression(&arm.body);
        self.graph.copy(value, result);
    }

    fn block(&mut self, statements: &[HirStmt]) -> Node {
        let result = self.graph.node();
        let Some((last, prefix)) = statements.split_last() else {
            return result;
        };
        self.statements(prefix);
        match &last.kind {
            HirStmtKind::Expression(value) | HirStmtKind::Tail(value) => {
                let value = self.expression(value);
                self.graph.copy(value, result);
            }
            _ => self.statement(last),
        }
        result
    }

    fn binary(&mut self, operator: BinaryOpKind, lhs: &HirExpr, rhs: &HirExpr) -> Node {
        let left = self.expression(lhs);
        let right = self.expression(rhs);
        let result = self.binary_value(operator, left, right);
        self.note_operand_effects(lhs, rhs, left, right);
        if matches!(
            operator,
            BinaryOpKind::Eq
                | BinaryOpKind::Neq
                | BinaryOpKind::Lt
                | BinaryOpKind::Gt
                | BinaryOpKind::Le
                | BinaryOpKind::Ge
                | BinaryOpKind::And
                | BinaryOpKind::Or
        ) {
            return result;
        }
        if operator == BinaryOpKind::Concat
            || self.allocating_operator(lhs, operator)
            || self.allocating_operator(rhs, operator)
        {
            let allocation = self.allocate();
            self.graph.copy(allocation, result);
        }
        result
    }

    /// 2026-12-04: parity with the AST walk — see `note_operand_effects` there.
    fn note_operand_effects(&mut self, lhs: &HirExpr, rhs: &HirExpr, left: Node, right: Node) {
        let lhs_ty = self.expression_type(lhs);
        let rhs_ty = self.expression_type(rhs);
        if lhs_ty
            .as_ref()
            .is_some_and(|ty| self.has_user_operators(ty))
        {
            self.unsupported();
            if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
                eprintln!("reclamation HIR unsupported {}", self.owner);
            }
            self.capture(&[left, right]);
        } else if lhs_ty.is_none() || rhs_ty.is_none() {
            self.capture(&[left, right]);
        }
    }

    fn binary_value(&mut self, operator: BinaryOpKind, left: Node, right: Node) -> Node {
        if matches!(
            operator,
            BinaryOpKind::BitAnd | BinaryOpKind::BitOr | BinaryOpKind::BitXor
        ) {
            let result = self.graph.node();
            self.graph
                .constraints
                .push(Constraint::Bitwise(operator, left, right, result));
            return result;
        }
        let result = self.graph.unknown_value();
        if matches!(
            operator,
            BinaryOpKind::Eq
                | BinaryOpKind::Neq
                | BinaryOpKind::Lt
                | BinaryOpKind::Gt
                | BinaryOpKind::Le
                | BinaryOpKind::Ge
                | BinaryOpKind::And
                | BinaryOpKind::Or
        ) {
            return result;
        }
        self.graph.copy(left, result);
        self.graph.copy(right, result);
        result
    }

    fn unary(&mut self, operator: UnaryOpKind, expression: &HirExpr) -> Node {
        let value = self.expression(expression);
        let ty = self.expression_type(expression);
        if ty.as_ref().is_some_and(|ty| self.has_user_operators(ty)) {
            self.unsupported();
            if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
                eprintln!("reclamation HIR unsupported {}", self.owner);
            }
            self.capture(&[value]);
        } else if ty.is_none() {
            // 2026-12-04: parity with the AST walk — resolution gap, not a
            // user-operator effect.
            self.capture(&[value]);
        }
        if operator == UnaryOpKind::Not {
            return self.graph.node();
        }
        if operator == UnaryOpKind::BitNot
            && self.allocating_operator(expression, BinaryOpKind::BitXor)
        {
            let fresh = self.allocate();
            self.graph.copy(value, fresh);
            return fresh;
        }
        let result = self.graph.unknown_value();
        self.graph.copy(value, result);
        result
    }

    fn method_expression_type(
        &self,
        receiver: &HirExpr,
        name: &str,
        args: &[HirExpr],
        analysis_id: Option<usize>,
    ) -> Option<Type> {
        {
            if analysis_id.is_some() {
                return None;
            }
            let intrinsic =
                crate::intrinsic_signatures::get_intrinsic_signature(name).and_then(|signature| {
                    match signature.return_kind {
                        crate::intrinsic_signatures::ReturnKind::Native(category) => {
                            Some(Some(Type::Custom(category.into())))
                        }
                        crate::intrinsic_signatures::ReturnKind::Exact(ty) => Some(Some(ty)),
                        _ => None,
                    }
                });
            match intrinsic {
                Some(ty) => ty,
                None => {
                    let target = self.method_target(receiver, name, args.len())?;
                    let mut arguments = vec![receiver.clone()];
                    arguments.extend_from_slice(args);
                    self.graph
                        .return_types
                        .get(&target)
                        .map(|result| result.ty.clone())
                        .or_else(|| self.generic_result(&target, &arguments))
                }
            }
        }
    }

    fn call_expression_type(&self, callee: &str, args: &[HirExpr]) -> Option<Type> {
        self.graph
            .return_types
            .get(callee)
            .map(|result| result.ty.clone())
            .or_else(|| self.generic_result(callee, args))
            .or_else(|| {
                let target = self.free_member_target(callee, args)?;
                self.graph
                    .return_types
                    .get(&target)
                    .map(|result| result.ty.clone())
            })
            .or_else(|| {
                use crate::intrinsic_signatures::ReturnKind;
                match crate::intrinsic_signatures::get_intrinsic_signature(callee)?.return_kind {
                    ReturnKind::Exact(ty) => Some(ty),
                    ReturnKind::Native(category) => Some(Type::Custom(category.into())),
                    _ => None,
                }
            })
    }

    fn has_user_operators(&self, ty: &Type) -> bool {
        let Some(mut key) = ty.universe_key() else {
            return false;
        };
        let mut visited = BTreeSet::new();
        while visited.insert(key.to_string()) {
            if self.graph.user_operators.contains(key) {
                return true;
            }
            let Some(resolved) = self.graph.universe.get(key) else {
                break;
            };
            key = &resolved.base;
        }
        false
    }

    fn expression_type(&self, expression: &HirExpr) -> Option<Type> {
        match &expression.kind {
            HirExprKind::Identifier(name) => self
                .types
                .get(name)
                .or_else(|| self.graph.global_types.get(name))
                .cloned(),
            HirExprKind::Literal(HirLiteral::Bytes(_)) => Some(Type::string()),
            HirExprKind::Literal(HirLiteral::Int(_) | HirLiteral::TaggedInt(..)) => {
                Some(Type::int())
            }
            HirExprKind::Literal(HirLiteral::Char(_)) => Some(Type::char_()),
            HirExprKind::Literal(HirLiteral::Float(_)) => Some(Type::float()),
            HirExprKind::Literal(HirLiteral::Bool(_)) => Some(Type::bool_()),
            HirExprKind::Tuple(values) => values
                .iter()
                .map(|value| self.expression_type(value))
                .collect::<Option<Vec<_>>>()
                .map(Type::Tuple),
            HirExprKind::Cast { to, .. } => Some(to.clone()),
            HirExprKind::MethodCall {
                receiver,
                name,
                args,
                analysis_id,
            } => self.method_expression_type(receiver, name, args, *analysis_id),
            HirExprKind::Call { callee, args, .. } => self.call_expression_type(callee, args),
            HirExprKind::Unary { inner, .. } | HirExprKind::Consume(inner) => {
                self.expression_type(inner)
            }
            HirExprKind::Reflect { .. } => Some(Type::int()),
            HirExprKind::StructLiteral { type_name, .. } => Some(Type::Custom(type_name.clone())),
            HirExprKind::Index(base, index) => {
                if let (HirExprKind::Tuple(values), HirExprKind::Literal(HirLiteral::Int(index))) =
                    (&base.kind, &index.kind)
                {
                    return usize::try_from(*index)
                        .ok()
                        .and_then(|index| values.get(index))
                        .and_then(|value| self.expression_type(value));
                }
                let mut context = crate::typechecker::TypecheckContext::new(&self.graph.universe);
                context
                    .bindings
                    .insert("base".into(), self.expression_type(base)?);
                context
                    .bindings
                    .insert("index".into(), self.expression_type(index)?);
                let expression = crate::ast::Expr::Index(
                    Box::new(crate::ast::Expr::Identifier("base".into())),
                    Box::new(crate::ast::Expr::Identifier("index".into())),
                );
                crate::typechecker::infer_type_only(&expression, &mut context).ok()
            }
            HirExprKind::Slice { array, .. } => self.expression_type(array),
            HirExprKind::Binary { left, .. } => self.expression_type(left),
            HirExprKind::Field { receiver, name } => {
                let ty = self.expression_type(receiver)?;
                if let Type::Tuple(elements) = &ty {
                    return name
                        .parse::<usize>()
                        .ok()
                        .and_then(|index| elements.get(index))
                        .cloned();
                }
                let resolved = self.graph.universe.get(ty.universe_key()?)?;
                let field_type = &resolved.fields.iter().find(|(field, _)| field == name)?.1;
                let args = match &ty {
                    Type::Applied(_, args) | Type::Generic(_, args) => args.as_slice(),
                    _ => &[],
                };
                let substitution = resolved
                    .type_params
                    .iter()
                    .cloned()
                    .zip(args.iter().cloned())
                    .collect();
                Some(crate::typechecker::substitute_type(
                    field_type,
                    &substitution,
                ))
            }
            _ => None,
        }
    }

    fn generic_result(&self, name: &str, arguments: &[HirExpr]) -> Option<Type> {
        let generic = self.graph.generics.get(name)?;
        let params: Vec<_> = generic.type_params.clone();
        let mut substitution = HashMap::new();
        for (declared, argument) in generic.params.iter().zip(arguments) {
            if let Some(concrete) = self.expression_type(argument) {
                crate::analysis::generic_specialization::unify_generic_binding(
                    &declared.ty,
                    &concrete,
                    &params,
                    &mut substitution,
                );
            }
        }
        let output = output_value_type(generic.outputs.as_ref()?)?;
        Some(crate::typechecker::substitute_type(&output, &substitution))
    }

    fn allocating_operator(&self, value: &HirExpr, operator: BinaryOpKind) -> bool {
        let Some(ty) = self.expression_type(value) else {
            return false;
        };
        let rune = match operator {
            BinaryOpKind::Add => "+",
            BinaryOpKind::BitAnd => "&",
            BinaryOpKind::BitOr => "|",
            BinaryOpKind::BitXor => "^",
            _ => return false,
        };
        matches!(
            crate::type_universe::get_operator_intrinsic(&self.graph.universe, rune, &ty),
            Some(crate::ast::OpBinding::Intrinsic(name))
                if matches!(
                    name.as_str(),
                    "StringConcat#" | "StringBitAnd#" | "StringBitOr#" | "StringBitXor#"
                )
        )
    }

    fn cast(&mut self, expression: &HirExpr, target: &Type) -> Node {
        let original = self.expression(expression);
        let mut value = self.graph.unknown_value();
        self.graph.copy(original, value);
        let Some(source) = self.expression_type(expression) else {
            // 2026-12-04: parity with the AST walk — an unresolved cast source
            // is a resolution gap; capture conservatively without
            // unclassifying the callable.
            self.capture(&[original]);
            return value;
        };
        if self.has_user_operators(&source) || self.has_user_operators(target) {
            self.unsupported();
            if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
                eprintln!("reclamation HIR unsupported {}", self.owner);
            }
            return value;
        }
        let encoding_target = target.universe_key().map(str::to_owned);
        let address_cast = matches!(&source, Type::Ptr(_) | Type::PtrConst(_))
            || matches!(target, Type::Ptr(_) | Type::PtrConst(_));
        let (source, source_variant) = self
            .graph
            .casts
            .type_to_protocol(&self.graph.universe, &source);
        let (target, target_variant) = self
            .graph
            .casts
            .type_to_protocol(&self.graph.universe, target);
        let Some(steps) =
            self.graph
                .casts
                .find_path(&source, &source_variant, &target, &target_variant)
        else {
            if !address_cast
                && !crate::analysis::reclamation::scalar_width_cast(
                    &self.graph.casts,
                    &self.graph.universe,
                    (&source, &source_variant),
                    (&target, &target_variant),
                )
            {
                self.unsupported();
                if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
                    eprintln!("reclamation HIR unsupported {}", self.owner);
                }
            }
            return value;
        };
        for step in steps {
            value = self.cast_lane(&step.lane, value, encoding_target.as_deref());
        }
        value
    }

    fn cast_lane(
        &mut self,
        lane: &crate::casting::graph::LaneKind,
        value: Node,
        encoding_target: Option<&str>,
    ) -> Node {
        use crate::casting::graph::LaneKind;
        match lane {
            LaneKind::ExtCall(name) => self.call_nodes(name, &[value]),
            LaneKind::ExtCallDyn(name) => self.call_nodes(name, &[value]),
            LaneKind::Chain(first, second) => {
                let value = self.cast_lane(first, value, encoding_target);
                self.cast_lane(second, value, encoding_target)
            }
            LaneKind::CastFromBitCallback => {
                let Some(target) = encoding_target else {
                    self.unsupported();
                    if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
                        eprintln!("reclamation HIR unsupported {}", self.owner);
                    }
                    return value;
                };
                self.graph.default_encoding_targets.insert(target.into());
                let fresh = self.allocate();
                self.graph
                    .constraints
                    .push(Constraint::CopyMemory(value, fresh));
                fresh
            }
            _ => value,
        }
    }

    fn method_target(&self, receiver: &HirExpr, name: &str, supplied: usize) -> Option<String> {
        let ty = self.expression_type(receiver)?;
        let key = (ty.universe_key()?.to_string(), name.to_string());
        if let Some(target) = self.graph.methods.get(&key) {
            let target = target.as_ref()?;
            let arity = self
                .graph
                .callables
                .get(target)
                .map(|callable| callable.params.len())
                .or_else(|| {
                    self.graph
                        .generics
                        .get(target)
                        .map(|generic| generic.params.len())
                })?;
            return (arity == supplied + 1).then(|| target.clone());
        }
        (self.graph.callables.contains_key(name) || self.graph.generics.contains_key(name))
            .then(|| name.to_string())
    }

    fn method_call(&mut self, receiver: &HirExpr, name: &str, args: &[HirExpr]) -> Node {
        let target = self.method_target(receiver, name, args.len());
        let mut arguments = vec![receiver.clone()];
        arguments.extend_from_slice(args);
        if let Some(target) = target {
            // Concrete member bodies are inlined by the AST and HIR emitters;
            // a free fallback is an actual call and remains opaque.
            let member = self
                .graph
                .methods
                .values()
                .any(|entry| entry.as_deref() == Some(target.as_str()));
            return self.call_with_boundary(&target, &arguments, !member);
        }
        let values = arguments
            .iter()
            .map(|arg| self.expression(arg))
            .collect::<Vec<_>>();
        self.capture(&values);
        self.unsupported();
        if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
            eprintln!(
                "reclamation HIR method gap owner={} method={} receiver_type={:?} expr={:?}",
                self.owner,
                name,
                self.expression_type(receiver),
                receiver.kind
            );
        }
        self.graph.unknown_value()
    }

    /// 2026-12-11: mirror of the AST lane's `borrowing_syscall` — the quoted op
    /// name is still present here, so the shared name-keyed table decides before
    /// the node conversion loses it.
    fn borrowing_syscall(&mut self, name: &str, arguments: &[HirExpr]) -> Option<Node> {
        if name != "SysCall#" {
            return None;
        }
        let HirExprKind::Literal(HirLiteral::Bytes(op)) = &arguments.first()?.kind else {
            return None;
        };
        let Some(mask) = crate::analysis::reclamation::socket_effects::op_borrowing_rule(
            &String::from_utf8_lossy(op),
        ) else {
            return None;
        };
        let buffers: Vec<Node> = arguments[1..]
            .iter()
            .map(|argument| self.expression(argument))
            .collect();
        self.mark_opaque_call_args(&buffers);
        self.graph.constraints.push(Constraint::BorrowingSyscall {
            args: buffers,
            mask,
        });
        Some(self.graph.unknown_value())
    }

    fn call(&mut self, name: &str, arguments: &[HirExpr]) -> Node {
        self.call_with_boundary(name, arguments, true)
    }

    fn call_with_boundary(&mut self, name: &str, arguments: &[HirExpr], opaque: bool) -> Node {
        if let Some(result) = self.borrowing_syscall(name, arguments) {
            return result;
        }
        let args: Vec<_> = arguments
            .iter()
            .map(|arg| self.forwarded_value(arg))
            .collect();
        if opaque {
            self.mark_opaque_call_args(&args);
        }
        if let Some(params) = self.graph.foreign_params.get(name).cloned() {
            // 2026-12-22: a borrow prevents retention but permits reading
            // the old payload. Only a modeled body can prove write-only use.
            if let Some(obs) = &mut self.graph.loop_observations {
                obs.non_forwarded.extend_from_slice(&args);
            }
            return self.foreign_call(name, &args, &params);
        }
        if let Some(generic) = self.graph.generics.get(name).cloned() {
            return self.specialize(&generic, arguments, &args);
        }
        if let Some(target) = self.free_member_target(name, arguments) {
            let result = self.call_nodes(&target, &args);
            self.record_publish_call(&target, arguments);
            self.check_export_exactness(&target, &args);
            return result;
        }
        let result = self.call_nodes(name, &args);
        self.record_publish_call(name, arguments);
        self.check_export_exactness(name, &args);
        result
    }

    /// 2026-12-06: mirror of the AST `check_export_exactness`.
    fn check_export_exactness(&mut self, callee: &str, args: &[Node]) {
        let Some(indices) = self.graph.publish_exports.get(callee).cloned() else {
            return;
        };
        for index in indices {
            let Some(node) = args.get(index) else {
                continue;
            };
            if self.value_reaches_nested_allocation(*node) {
                self.graph.publish_uncovered.insert(callee.to_string());
                return;
            }
        }
    }

    /// Mirror of the AST `value_reaches_nested_allocation`.
    fn value_reaches_nested_allocation(&self, node: Node) -> bool {
        let reached = self.graph.reachable(self.graph.points[node].iter());
        reached.iter().any(|root| {
            self.graph.allocation_owner.contains_key(root)
                && self
                    .graph
                    .reachable([*root])
                    .iter()
                    .any(|inner| *inner != *root && self.graph.allocation_owner.contains_key(inner))
        })
    }

    /// 2026-11-11: include backend-inserted helper effects from the shared
    /// intrinsic-helper registry. The registry carries no positional ABI
    /// mapping, so each helper body enters the intrinsic's call closure (its
    /// allocations and escapes are modeled) and its result feeds the intrinsic
    /// result.
    ///
    /// 2026-12-04 (#218): do NOT feed a union of the intrinsic's arguments into
    /// every helper parameter. The union crossed type-incompatible helpers — a
    /// printed String was routed into the print family's byte-level
    /// `stdout_byte(b: Int)`, whose body stores its parameter into the global
    /// stdout buffer. That made the printed value look globally reachable and
    /// forced every build-and-print callable to an escape barrier. Registry
    /// helpers are sinks/scanners that own their fresh results (e.g.
    /// `briev_str_substr` allocates and copies), so entering their bodies with
    /// opaque inputs models their real effects without inventing cross-type
    /// aliases. A helper whose body is unavailable still rejects closed-call
    /// ownership via `unmodeled_helpers`.
    fn intrinsic_helper_effects(&mut self, intrinsic: &str, result: Node) {
        let helpers = crate::analysis::defn_liveness::intrinsic_helpers(intrinsic);
        for helper in helpers {
            self.record_helper_effect(helper, result);
        }
    }

    fn record_helper_effect(&mut self, helper: &str, result: Node) {
        let Some(callable) = self.graph.callables.get(helper).cloned() else {
            self.graph.unmodeled_helpers.insert(self.owner.into());
            return;
        };
        if let Some(obs) = &mut self.graph.loop_observations {
            obs.opaque_params.extend(&callable.params);
        }
        self.graph.record_call(self.owner, helper);
        self.graph.copy(callable.result, result);
        build_owner(self.graph, helper);
    }

    fn record_publish_call(&mut self, target: &str, arguments: &[HirExpr]) {
        use crate::analysis::reclamation::publication::Argument;
        if !self.graph.bodies.contains_key(target) {
            return;
        }
        let args = arguments
            .iter()
            .map(|arg| {
                let parameter =
                    projection_root_and_path(arg).and_then(|(root, _)| match &root.kind {
                        HirExprKind::Identifier(name) => self.parameter_index(name),
                        _ => None,
                    });
                let local = match &arg.kind {
                    HirExprKind::Identifier(name) if !self.param_names.contains(name) => {
                        self.bindings.get(name).copied()
                    }
                    _ => None,
                };
                Argument { parameter, local }
            })
            .collect();
        self.graph.publication.call(self.owner, target, args);
    }

    fn value_allocates(&self, expr: &HirExpr) -> bool {
        match &expr.kind {
            HirExprKind::Identifier(name) => self.alloc_bindings.contains(name),
            _ => expression_allocates(expr),
        }
    }

    fn parameter_index(&self, name: &str) -> Option<usize> {
        self.graph
            .bodies
            .get(self.owner)?
            .0
            .iter()
            .position(|(param, _)| param == name)
    }

    fn free_member_target(&self, name: &str, arguments: &[HirExpr]) -> Option<String> {
        if self.graph.callables.contains_key(name) {
            return None;
        }
        self.method_target(arguments.first()?, name, arguments.len() - 1)
    }

    fn specialize(&mut self, generic: &HirCallable, arguments: &[HirExpr], args: &[Node]) -> Node {
        let params: Vec<_> = generic.type_params.clone();
        let mut substitution = HashMap::new();
        for (declared, argument) in generic.params.iter().zip(arguments) {
            if let Some(concrete) = self.expression_type(argument) {
                crate::analysis::generic_specialization::unify_generic_binding(
                    &declared.ty,
                    &concrete,
                    &params,
                    &mut substitution,
                );
            }
        }
        let Some(concrete) = params
            .iter()
            .map(|param| substitution.get(param).cloned())
            .collect::<Option<Vec<_>>>()
        else {
            self.unsupported();
            if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
                eprintln!("reclamation HIR unsupported {}", self.owner);
            }
            return self.graph.node();
        };
        let name = crate::analysis::generic_specialization::mangle_specialization(
            &generic.name,
            &concrete,
        );
        if !self.graph.callables.contains_key(&name) {
            let mut definition = generic.clone();
            definition.name = name.clone();
            definition.type_params.clear();
            for param in &mut definition.params {
                param.ty = crate::typechecker::substitute_type(&param.ty, &substitution);
            }
            substitute_body(&mut definition.body.statements, &substitution);
            if let Some(outputs) = &mut definition.outputs {
                substitute_output(outputs, &substitution);
            }
            if let Some(result) = &mut definition.result {
                *result = crate::typechecker::substitute_type(result, &substitution);
            }
            definition.output_list = definition
                .output_list
                .iter()
                .map(|ty| crate::typechecker::substitute_type(ty, &substitution))
                .collect();
            register_specialized(self.graph, generic, &definition, &name);
            build_owner(self.graph, &name);
        }
        self.record_publish_call(&name, arguments);
        self.call_nodes(&name, args)
    }

    fn call_nodes(&mut self, name: &str, args: &[Node]) -> Node {
        if let Some(variant) = self.graph.constructor_key(name) {
            let root = self.allocate();
            for arg in args {
                self.graph.constraints.push(Constraint::FieldStore(
                    root,
                    format!("@variant:{variant}"),
                    *arg,
                ));
            }
            return root;
        }
        if let Some(callable) = self.graph.callables.get(name).cloned() {
            if self.graph.loop_observations.is_some()
                && (args.len() != callable.params.len() || !self.graph.bodies.contains_key(name))
            {
                self.graph.unmodeled_helpers.insert(self.owner.into());
            }
            self.graph.record_call(self.owner, name);
            self.graph.record_frame_call(self.owner, name);
            for (arg, param) in args.iter().zip(&callable.params) {
                self.graph.copy(*arg, *param);
            }
            build_owner(self.graph, name);
            return callable.result;
        }
        self.intrinsic_or_unknown(name, args)
    }

    /// Model a foreign boundary as declared by the `frgn` signature.
    ///
    /// `borrow` means the callee does not retain the argument, so it is not an
    /// escape. `consume` transfers ownership out of Briev, so the argument is
    /// captured to the external sink and cannot be reclaimed. An unannotated
    /// object-pointer parameter keeps the old conservative boundary and, in
    /// the isolated initializer proof, is recorded so a global initializer
    /// reaching it is diagnosed with the exact fix.
    fn foreign_call(
        &mut self,
        name: &str,
        args: &[Node],
        params: &[(String, Option<crate::ast::ForeignOwnership>, Type)],
    ) -> Node {
        let mut captured = Vec::new();
        let mut has_unannotated = false;
        for (index, arg) in args.iter().enumerate() {
            let (param_name, ownership, ty) = params
                .get(index)
                .cloned()
                .unwrap_or_else(|| (format!("arg{index}"), None, Type::int()));
            match ownership {
                Some(crate::ast::ForeignOwnership::Borrow) => {}
                Some(crate::ast::ForeignOwnership::Consume) => captured.push(*arg),
                None => {
                    captured.push(*arg);
                    has_unannotated = true;
                    if self.type_may_own_storage(&ty) {
                        self.graph.unannotated_foreign_args.push(
                            crate::analysis::reclamation::UnannotatedForeignArg {
                                owner: self.owner.to_string(),
                                callee: name.to_string(),
                                param_name,
                                index,
                                arg: *arg,
                            },
                        );
                    }
                }
            }
        }
        if has_unannotated && !self.graph.initializer_proof {
            // 2026-11-04 compatibility: an unclassified foreign boundary
            // suspends the caller's region exactly as before.
            self.unsupported();
        } else {
            self.capture(&captured);
            if has_unannotated {
                self.graph.unsupported.insert(self.owner.into());
            }
        }
        self.graph.unknown_value()
    }

    fn type_may_own_storage(&self, ty: &Type) -> bool {
        if let Some(category) = crate::type_universe::protocol_category(&self.graph.universe, ty) {
            return !matches!(
                category.as_str(),
                "Int" | "UInt" | "Bool" | "Float" | "Char" | "Bit"
            );
        }
        !match ty {
            Type::Bits(_) | Type::Void => true,
            Type::Custom(name) => matches!(
                name.as_str(),
                "Int" | "UInt" | "Bool" | "Float" | "Float64" | "Char" | "Bit"
            ),
            _ => false,
        }
    }

    fn intrinsic_or_unknown(&mut self, name: &str, args: &[Node]) -> Node {
        if let Some(obs) = &mut self.graph.loop_observations {
            obs.non_forwarded.extend_from_slice(args);
        }
        let result = self.graph.unknown_value();
        self.intrinsic_helper_effects(name, result);
        match name {
            "Alloc#" | "Malloc#" => {
                // 2026-12-04 (#221): parity with the AST walk — the optional
                // second argument names the allocation source and does not
                // change the block's reclamation identity. Only a missing or
                // 3+-argument form is unmodeled.
                if args.is_empty() || args.len() > 2 {
                    self.unsupported();
                    if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
                        eprintln!("reclamation HIR unsupported {}", self.owner);
                    }
                }
                return self.allocate();
            }
            "Free#" => {}
            "Load#" => {
                if let Some(base) = args.first() {
                    self.load(*base, result);
                }
            }
            "Store#" | "Fill#" => {
                if args.len() >= 2 {
                    self.graph
                        .constraints
                        .push(Constraint::Store(args[0], args[1]));
                }
            }
            "Copy#" => {
                if args.len() >= 2 {
                    self.graph
                        .constraints
                        .push(Constraint::CopyMemory(args[1], args[0]));
                }
            }
            "SysCall#" => {
                if let Some(number) = args.first() {
                    self.graph
                        .constraints
                        .push(Constraint::Syscall(*number, args[1..].to_vec()));
                }
            }
            "Print#" => {
                // 2026-12-04 (#218): parity with the AST walk — Print# is a
                // write-only sink (write(2) copies the bytes, retains nothing),
                // so its contents do not escape. Liveness stays separate.
            }
            // 2026-12-11: `StringData#` is an INTERIOR POINTER into the
            // receiver's storage -- a view, never a fresh allocation. The
            // fallback would treat its result as an allocation, and the
            // enclosing callable (and every caller inlining it) then gains a
            // region frame: measured at 539 added `region.frame` lines across
            // the 21 IR pins before this arm existed.
            "StringData#" => {
                if let Some(base) = args.first() {
                    self.graph.constraints.push(Constraint::Copy(*base, result));
                }
            }
            // 2026-12-16 (#277): the address aliases the base allocation
            // but cannot transfer its record by exact address at return.
            "PtrAdd#" | "PtrSub#" => {
                if let Some(base) = args.first() {
                    self.graph
                        .constraints
                        .push(Constraint::InteriorAddress(*base, result));
                }
            }
            "Environ#" => {
                self.graph.points[result].insert(result);
            }
            "StringConcat#" | "StringBitAnd#" | "StringBitOr#" | "StringBitXor#" => {
                return self.allocate();
            }
            _ => self.signature_effects(name, args, result),
        }
        result
    }

    fn signature_effects(&mut self, name: &str, args: &[Node], result: Node) {
        use crate::intrinsic_signatures::{ReturnKind, get_intrinsic_signature};
        let Some(signature) = get_intrinsic_signature(name).filter(|s| !s.observable) else {
            if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
                eprintln!(
                    "reclamation HIR unclassified call in {}: {name}",
                    self.owner
                );
            }
            self.capture(args);
            self.unsupported();
            if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
                eprintln!("reclamation HIR unsupported {}", self.owner);
            }
            return;
        };
        for arg in args {
            self.graph.copy(*arg, result);
        }
        if !matches!(
            signature.return_kind,
            ReturnKind::Native(_) | ReturnKind::Never
        ) {
            let allocation = self.allocate();
            self.graph.copy(allocation, result);
        }
    }

    fn capture(&mut self, args: &[Node]) {
        let sink = self.graph.global("$external");
        for arg in args {
            self.graph.copy(*arg, sink);
        }
    }

    fn unsupported(&mut self) {
        if std::env::var_os("BRIEV_DIAG_RECLAMATION").is_some() {
            eprintln!(
                "reclamation HIR unsupported owner={} bt={}",
                self.owner,
                std::backtrace::Backtrace::force_capture()
            );
        }
        self.graph.unsupported.insert(self.owner.into());
        let inputs: Vec<_> = self.bindings.values().copied().collect();
        self.capture(&inputs);
    }
}

fn projection_root_and_path(expr: &HirExpr) -> Option<(&HirExpr, String)> {
    let mut names: Vec<&str> = Vec::new();
    let mut current = expr;
    loop {
        match &current.kind {
            HirExprKind::Field { receiver, name } => {
                names.push(name.as_str());
                current = receiver.as_ref();
            }
            HirExprKind::Identifier(_) => {
                names.reverse();
                return Some((current, names.join(".")));
            }
            _ => return None,
        }
    }
}

fn expression_allocates(expr: &HirExpr) -> bool {
    matches!(
        expr.kind,
        HirExprKind::Call { .. }
            | HirExprKind::StructLiteral { .. }
            | HirExprKind::List(_)
            | HirExprKind::Tuple(_)
            | HirExprKind::Slice { .. }
            | HirExprKind::AddrOf(_)
            | HirExprKind::If { .. }
            | HirExprKind::Match { .. }
            | HirExprKind::Block(_)
    )
}

fn substitute_body(statements: &mut [HirStmt], substitution: &HashMap<String, Type>) {
    for statement in statements {
        substitute_statement(statement, substitution);
    }
}

fn substitute_statement(statement: &mut HirStmt, substitution: &HashMap<String, Type>) {
    match &mut statement.kind {
        HirStmtKind::Let { ty, expr, .. } => {
            if let Some(ty) = ty {
                *ty = crate::typechecker::substitute_type(ty, substitution);
            }
            if let Some(expr) = expr {
                substitute_expression(expr, substitution);
            }
        }
        HirStmtKind::Assign(left, right) => {
            substitute_expression(left, substitution);
            substitute_expression(right, substitution);
        }
        HirStmtKind::ArrowAssign { target, value, .. } => {
            if let Some(target) = target {
                substitute_expression(target, substitution);
            }
            substitute_expression(value, substitution);
        }
        HirStmtKind::Term(Some(expr))
        | HirStmtKind::EndProgram(Some(expr))
        | HirStmtKind::Rollback(Some(expr))
        | HirStmtKind::Tail(expr)
        | HirStmtKind::Check(expr)
        | HirStmtKind::Gate(expr)
        | HirStmtKind::Expression(expr) => substitute_expression(expr, substitution),
        HirStmtKind::Guarded(condition, body) => {
            substitute_expression(condition, substitution);
            substitute_body(body, substitution);
        }
        HirStmtKind::Block(body)
        | HirStmtKind::SyncBlock(body)
        | HirStmtKind::Defer(body)
        | HirStmtKind::Mutex(body)
        | HirStmtKind::Foreach { body, .. } => substitute_body(body, substitution),
        _ => {}
    }
}

fn substitute_expression(expression: &mut HirExpr, substitution: &HashMap<String, Type>) {
    match &mut expression.kind {
        HirExprKind::Cast { inner, to, .. } | HirExprKind::IsType { inner, ty: to } => {
            substitute_expression(inner, substitution);
            *to = crate::typechecker::substitute_type(to, substitution);
            return;
        }
        _ => {}
    }
    substitute_expression_children(expression, substitution);
}

fn substitute_expression_children(expression: &mut HirExpr, substitution: &HashMap<String, Type>) {
    match &mut expression.kind {
        HirExprKind::Call { args, .. } | HirExprKind::Tuple(args) | HirExprKind::List(args) => {
            for arg in args {
                substitute_expression(arg, substitution);
            }
        }
        HirExprKind::Binary { left, right, .. } => {
            substitute_expression(left, substitution);
            substitute_expression(right, substitution);
        }
        HirExprKind::Unary { inner, .. }
        | HirExprKind::Deref(inner)
        | HirExprKind::AddrOf(inner)
        | HirExprKind::Consume(inner)
        | HirExprKind::Await(inner) => substitute_expression(inner, substitution),
        HirExprKind::Field { receiver, .. } | HirExprKind::Reflect { receiver, .. } => {
            substitute_expression(receiver, substitution);
        }
        HirExprKind::MethodCall { receiver, args, .. } => {
            substitute_expression(receiver, substitution);
            for arg in args {
                substitute_expression(arg, substitution);
            }
        }
        HirExprKind::Index(left, right) => {
            substitute_expression(left, substitution);
            substitute_expression(right, substitution);
        }
        HirExprKind::Slice {
            array,
            start,
            end,
            stride,
        } => {
            substitute_expression(array, substitution);
            for part in [start, end, stride].into_iter().flatten() {
                substitute_expression(part, substitution);
            }
        }
        HirExprKind::Range { start, end, .. } => {
            substitute_expression(start, substitution);
            substitute_expression(end, substitution);
        }
        HirExprKind::Block(body) => substitute_body(body, substitution),
        HirExprKind::If {
            condition,
            then_branch,
            else_branch,
        } => {
            substitute_expression(condition, substitution);
            substitute_expression(then_branch, substitution);
            if let Some(else_branch) = else_branch {
                substitute_expression(else_branch, substitution);
            }
        }
        HirExprKind::Match { scrutinee, arms } => {
            substitute_expression(scrutinee, substitution);
            for arm in arms {
                if let HirPatternKind::TypedBinding(_, ty) = &mut arm.pattern.kind {
                    *ty = crate::typechecker::substitute_type(ty, substitution);
                }
                if let Some(guard) = &mut arm.guard {
                    substitute_expression(guard, substitution);
                }
                substitute_expression(&mut arm.body, substitution);
            }
        }
        HirExprKind::StructLiteral { fields, specs, .. } => {
            for (_, value) in fields.iter_mut().chain(specs.iter_mut()) {
                substitute_expression(value, substitution);
            }
        }
        HirExprKind::Lambda { body, .. } => substitute_expression(body, substitution),
        HirExprKind::Spawn { args, .. } => {
            for arg in args {
                substitute_expression(arg, substitution);
            }
        }
        HirExprKind::PluginIntercept { args, receiver, .. } => {
            if let Some(receiver) = receiver {
                substitute_expression(receiver, substitution);
            }
            for arg in args {
                substitute_expression(arg, substitution);
            }
        }
        _ => {}
    }
}

fn substitute_output(output: &mut HirOutput, substitution: &HashMap<String, Type>) {
    match output {
        HirOutput::Single(ty) => *ty = crate::typechecker::substitute_type(ty, substitution),
        HirOutput::Union(items) | HirOutput::Tuple(items) => {
            for item in items {
                substitute_output(item, substitution);
            }
        }
        HirOutput::Array(inner) | HirOutput::Named(_, inner) => {
            substitute_output(inner, substitution)
        }
    }
}
