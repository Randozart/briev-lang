//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2027-01-01 #347/#348/#351. Project a literal's measure on successful
//! construction. No fact about allocation success or contents follows.
//! Replace this bridge when the verifier models checked sequence versions.
use super::*;
use std::collections::BTreeMap;

impl Projections<'_> {
    // 2027-01-01 #351: on normal return a discarded nullary input
    // has no path to a by-value parameter. Do not copy this projection
    // into call summaries or infer anything about repeated observations.
    pub(super) fn preserved_parameter<'a>(&self, c: &'a HirCallable) -> Option<&'a str> {
        let (last, prefix) = c.body.statements.split_last()?;
        let (S::Term(Some(value)) | S::Tail(value)) = &last.kind else {
            return None;
        };
        let E::Identifier(name) = &value.kind else {
            return None;
        };
        if prefix.is_empty() || !prefix.iter().all(discarded_input) {
            return None;
        }
        let bindings = body_bindings(c);
        let (i, p) = c.params.iter().enumerate().find(|(_, p)| p.name == *name)?;
        (bindings.shadowed.is_empty()
            && bindings.uses.get(&value.id) == Some(&body_parameter(c, i))
            && value.ty.as_ref() == Some(&p.ty)
            && matches!(
                self.model.resolve(&p.ty),
                ScalarModel::SignedWord { bits: 64 } | ScalarModel::Bool
            ))
        .then_some(name)
    }

    pub(super) fn literal_measure(&self, c: &HirCallable) -> Option<i64> {
        let [binding, middle @ .., ret] = c.body.statements.as_slice() else {
            return None;
        };
        let S::Let {
            name,
            names,
            ty: Some(ty),
            expr: Some(expr),
            modifiers,
        } = &binding.kind
        else {
            return None;
        };
        if !modifiers.is_empty() || names.len() > 1 || c.params.iter().any(|p| &p.name == name) {
            return None;
        }
        let (S::Term(Some(value)) | S::Tail(value)) = &ret.kind else {
            return None;
        };
        if expr.ty.as_ref() != Some(ty) {
            return None;
        }
        let (receiver, count) = self.measure(ty, expr, value)?;
        let (bindings, calls) = self.targets.resolve(c);
        let mut flow = MeasureFlow {
            projections: self,
            bindings,
            calls,
            sequences: BTreeMap::from([(
                local_key(binding),
                Sequence {
                    literal: expr,
                    count,
                },
            )]),
            ty,
            result: value,
            scalars: Default::default(),
        };
        for stmt in middle {
            flow.step(stmt)?;
        }
        i64::try_from(flow.sequence(receiver)?.count).ok()
    }

    fn measure<'a>(
        &self,
        ty: &Type,
        expr: &HirExpr,
        value: &'a HirExpr,
    ) -> Option<(&'a HirExpr, usize)> {
        if let (Type::Applied(base, params), E::List(elements)) = (ty, &expr.kind) {
            let E::MethodCall {
                receiver,
                name,
                args,
                ..
            } = &value.kind
            else {
                return None;
            };
            if expr.ty.as_ref().is_some_and(|t| t != ty)
                || !self.collections.contains(base.as_str())
                || params.len() != 1
                || name != "Count#"
                || !args.is_empty()
            {
                return None;
            }
            return elements
                .iter()
                .all(inert_literal)
                .then_some((receiver, elements.len()));
        }
        self.string_measure(ty, expr, value)
    }

    fn string_measure<'a>(
        &self,
        ty: &Type,
        expr: &HirExpr,
        value: &'a HirExpr,
    ) -> Option<(&'a HirExpr, usize)> {
        let E::Literal(HirLiteral::Bytes(bytes)) = &expr.kind else {
            return None;
        };
        if expr.ty.as_ref() != Some(ty)
            || !matches!(self.model.resolve(ty), ScalarModel::OpaqueHandle)
            || crate::type_universe::operators::protocol_category(self.model.universe, ty)
                .as_deref()
                != Some("String")
        {
            return None;
        }
        let text = std::str::from_utf8(bytes).ok()?;
        match &value.kind {
            E::Reflect { receiver, name, .. } if name == "Length" => Some((receiver, text.len())),
            E::Call { callee, args, .. } if callee == "CharCount#" && args.len() == 1 => {
                Some((&args[0], text.chars().count()))
            }
            _ => None,
        }
    }

    // 2027-01-02 #351. Finish children before composing slot bounds.
    // Share requirements, never the verdict for a particular argument.
    // Retire when general effects prove termination and measure preservation.
    fn minimum_counts(&self, root: DefId, ty: &Type, literal: &HirExpr) -> Option<Vec<usize>> {
        enum Visit {
            Enter(DefId),
            Finish(DefId, HelperWrites),
        }
        let mut work = vec![Visit::Enter(root)];
        let mut active = HashSet::new();
        let mut done = HashMap::new();
        while let Some(visit) = work.pop() {
            let target = match visit {
                Visit::Finish(id, writes) => {
                    active.remove(&id);
                    done.insert(id, writes.compose(&done)?);
                    continue;
                }
                Visit::Enter(id) if done.contains_key(&id) => continue,
                Visit::Enter(id) => id,
            };
            active.insert(target).then_some(())?;
            let writes = self.measure_dependencies(target, ty, literal)?;
            let finish = work.len();
            work.extend(writes.calls.iter().map(|edge| Visit::Enter(edge.target)));
            work.insert(finish, Visit::Finish(target, writes));
        }
        done.remove(&root)
    }

    // A summary alone cannot discharge a precondition. Admit only
    // checked stores and calls on resolved formals. No returned value
    // is substituted for a call or used as a fact.
    fn measure_dependencies(
        &self,
        target: DefId,
        ty: &Type,
        literal: &HirExpr,
    ) -> Option<HelperWrites> {
        let c = self.helpers.get(&target)?;
        simple_helper(c, ty).then_some(())?;
        let (last, prefix) = c.body.statements.split_last()?;
        let (S::Term(Some(value)) | S::Tail(value)) = &last.kind else {
            return None;
        };
        let (bindings, calls) = self.targets.resolve(c);
        let formal = |arg: &HirExpr| {
            (matches!(arg.kind, E::Identifier(_)) && arg.ty.as_ref() == Some(ty)).then_some(())?;
            formal_index(c, bindings.uses.get(&arg.id)?)
        };
        let callee = |expr: &HirExpr| {
            let E::Call { args, .. } = &expr.kind else {
                return None;
            };
            let CallTarget::Callable(id) = calls.get(&expr.id)? else {
                return None;
            };
            Some(MeasureCall {
                target: *id,
                sources: args.iter().map(formal).collect::<Option<_>>()?,
            })
        };
        let mut writes = HelperWrites {
            minima: vec![0; c.params.len()],
            calls: Vec::new(),
        };
        for stmt in prefix {
            match &stmt.kind {
                S::Assign(lhs, rhs) => {
                    let (key, slot) = self.checked_store(&bindings, ty, lhs, rhs)?;
                    let index = formal_index(c, key)?;
                    writes.minima[index] = writes.minima[index].max(slot.checked_add(1)?);
                }
                S::Expression(call) => writes.calls.push(callee(call)?),
                _ => return None,
            }
        }
        // The general effects pass treats method dispatch as opaque.
        // Require the same checked terminal read as the caller.
        if let Some((receiver, _)) = self.measure(ty, literal, value) {
            formal(receiver)?;
            return Some(writes);
        }
        if prefix.is_empty()
            && !self
                .targets
                .local_effects_allow_read(c, self.model.universe)
        {
            return None;
        }
        if !inert_literal(value) {
            writes.calls.push(callee(value)?);
        }
        Some(writes)
    }

    // Only the checked growable scaffold writes one existing slot.
    // No contents, address, capacity or allocation fact survives.
    fn checked_store<'b>(
        &self,
        bindings: &'b BodyBindings,
        ty: &Type,
        lhs: &HirExpr,
        rhs: &HirExpr,
    ) -> Option<(&'b HirValueKey, usize)> {
        let E::Index(base, index) = &lhs.kind else {
            return None;
        };
        let Type::Applied(coll, args) = ty else {
            return None;
        };
        let [element] = args.as_slice() else {
            return None;
        };
        let E::Literal(HirLiteral::Int(i)) = index.kind else {
            return None;
        };
        if base.ty.as_ref() != Some(ty)
            || !matches!(base.kind, E::Identifier(_))
            || !self.collections.contains(coll.as_str())
        {
            return None;
        }
        let key = bindings.uses.get(&base.id)?;
        let slot = usize::try_from(i).ok()?;
        (bindings.write_targets.contains(&lhs.id)
            && self.scalar(index.ty.as_ref()?, index)
            && lhs.ty.as_ref() == Some(element)
            && self.scalar(element, rhs))
        .then_some((key, slot))
    }

    fn scalar(&self, ty: &Type, value: &HirExpr) -> bool {
        value.ty.as_ref() == Some(ty)
            && matches!(
                (self.model.resolve(ty), &value.kind),
                (
                    ScalarModel::SignedWord { bits: 64 },
                    E::Literal(HirLiteral::Int(_))
                ) | (ScalarModel::Bool, E::Literal(HirLiteral::Bool(_)))
            )
    }
}

fn formal_index(c: &HirCallable, key: &HirValueKey) -> Option<usize> {
    let HirValueKey::Param { callable, index } = key else {
        return None;
    };
    let i = *index as usize;
    (*callable == c.id && i < c.params.len()).then_some(i)
}

struct MeasureCall {
    target: DefId,
    sources: Vec<usize>,
}

impl MeasureCall {
    fn apply(self, minima: &mut [usize], required: &[usize]) -> Option<()> {
        (required.len() == self.sources.len()).then_some(())?;
        for (source, &need) in self.sources.into_iter().zip(required) {
            minima[source] = minima[source].max(need);
        }
        Some(())
    }
}

struct HelperWrites {
    minima: Vec<usize>,
    calls: Vec<MeasureCall>,
}

impl HelperWrites {
    // Repeated or aliased arguments must satisfy every position.
    // Existing-slot stores never consume length, so take the maximum.
    fn compose(mut self, done: &HashMap<DefId, Vec<usize>>) -> Option<Vec<usize>> {
        for edge in self.calls {
            let required = done.get(&edge.target)?;
            edge.apply(&mut self.minima, required)?;
        }
        Some(self.minima)
    }
}

fn inert_literal(expr: &HirExpr) -> bool {
    matches!(
        expr.kind,
        E::Literal(
            HirLiteral::Int(_) | HirLiteral::Bool(_) | HirLiteral::Char(_) | HirLiteral::Bytes(_)
        )
    )
}

fn simple_helper(c: &HirCallable, ty: &Type) -> bool {
    let Some(contract) = &c.contract else {
        return false;
    };
    c.modifiers.is_empty()
        && c.type_params.is_empty()
        && !c.variadic
        && !c.params.is_empty()
        && c.params.iter().all(|p| &p.ty == ty)
        && contract.watchdog.is_none()
        && [&contract.pre, &contract.post]
            .iter()
            .all(|e| matches!(e.kind, E::Literal(HirLiteral::Bool(true))))
}

// 2027-01-02 #351. Copy the logical version on each binding. Replacing
// one local cannot change another's measure, even with shared storage.
// Retire when general HIR flow supplies checked sequence versions.
#[derive(Clone, Copy)]
struct Sequence<'a> {
    literal: &'a HirExpr,
    count: usize,
}

struct MeasureFlow<'a, 'p> {
    projections: &'a Projections<'p>,
    bindings: BodyBindings,
    calls: BTreeMap<crate::hir::ids::NodeId, CallTarget>,
    ty: &'a Type,
    result: &'a HirExpr,
    sequences: BTreeMap<HirValueKey, Sequence<'a>>,
    scalars: BTreeMap<HirValueKey, &'a Type>,
}

fn local_key(stmt: &HirStmt) -> HirValueKey {
    HirValueKey::Let {
        statement: stmt.id,
        binding: 0,
    }
}

impl<'a> MeasureFlow<'a, '_> {
    fn key(&self, v: &HirExpr) -> Option<&HirValueKey> {
        if !matches!(v.kind, E::Identifier(_)) || v.ty.as_ref() != Some(self.ty) {
            return None;
        }
        self.bindings.uses.get(&v.id)
    }

    fn sequence(&self, v: &HirExpr) -> Option<Sequence<'a>> {
        self.sequences.get(self.key(v)?).copied()
    }

    fn version(&self, expr: &'a HirExpr) -> Option<Sequence<'a>> {
        if let Some(seq) = self.sequence(expr) {
            return Some(seq);
        }
        let (_, count) = self.projections.measure(self.ty, expr, self.result)?;
        Some(Sequence {
            literal: expr,
            count,
        })
    }

    fn declare(&mut self, stmt: &'a HirStmt) -> Option<()> {
        let S::Let {
            names,
            ty: Some(ty),
            expr: Some(expr),
            modifiers,
            ..
        } = &stmt.kind
        else {
            return None;
        };
        if names.len() != 1 || !modifiers.is_empty() || expr.ty.as_ref() != Some(ty) {
            return None;
        }
        if self.projections.scalar(ty, expr) {
            self.scalars.insert(local_key(stmt), ty);
            return Some(());
        }
        if ty != self.ty {
            return None;
        }
        let sequence = self.version(expr)?;
        self.sequences.insert(local_key(stmt), sequence);
        Some(())
    }

    fn step(&mut self, stmt: &'a HirStmt) -> Option<()> {
        match &stmt.kind {
            S::Let { .. } => self.declare(stmt),
            S::Assign(target, rhs) if self.sequence(target).is_some() => {
                let key = self.key(target)?.clone();
                let next = self.version(rhs)?;
                self.sequences.insert(key, next);
                Some(())
            }
            _ => self.preserving(stmt).then_some(()),
        }
    }

    fn preserving(&self, stmt: &HirStmt) -> bool {
        match &stmt.kind {
            S::Expression(call) => self.discarded(call),
            S::Assign(lhs, rhs) if matches!(lhs.kind, E::Identifier(_)) => self
                .bindings
                .uses
                .get(&lhs.id)
                .and_then(|key| self.scalars.get(key))
                .is_some_and(|ty| lhs.ty.as_ref() == Some(*ty) && self.projections.scalar(ty, rhs)),
            S::Assign(lhs, rhs) => self
                .projections
                .checked_store(&self.bindings, self.ty, lhs, rhs)
                .is_some_and(|(key, index)| {
                    self.sequences.get(key).is_some_and(|seq| index < seq.count)
                }),
            S::Foreach {
                list,
                body,
                modifiers,
                ..
            } => {
                modifiers.is_empty() && self.finite(list) && body.iter().all(|s| self.preserving(s))
            }
            _ => false,
        }
    }

    fn discarded(&self, call: &HirExpr) -> bool {
        let E::Call { args, .. } = &call.kind else {
            return false;
        };
        let Some(CallTarget::Callable(id)) = self.calls.get(&call.id) else {
            return false;
        };
        // All tracked arguments have the same type. The witness only
        // validates the terminal read form. Bounds use each actual count.
        let Some(witness) = args.first().and_then(|arg| self.sequence(arg)) else {
            return false;
        };
        let Some(required) = self
            .projections
            .minimum_counts(*id, self.ty, witness.literal)
        else {
            return false;
        };
        args.len() == required.len()
            && args
                .iter()
                .zip(required)
                .all(|(arg, need)| self.sequence(arg).is_some_and(|seq| seq.count >= need))
    }

    fn finite(&self, list: &HirExpr) -> bool {
        // Only half-open nonnegative ranges. No inclusive successor
        // overflow, custom iterator dispatch or re-evaluation of a call.
        let E::Range {
            start,
            end,
            inclusive: false,
        } = &list.kind
        else {
            return false;
        };
        let bound = |e: &HirExpr| matches!(e.kind,E::Literal(HirLiteral::Int(n)) if n>=0);
        if !bound(start) {
            return false;
        }
        if bound(end) {
            return true;
        }
        let receiver = match &end.kind {
            E::MethodCall { receiver, .. } | E::Reflect { receiver, .. } => receiver.as_ref(),
            E::Call { args, .. } if args.len() == 1 => &args[0],
            _ => return false,
        };
        self.sequence(receiver).is_some_and(|seq| {
            self.projections
                .measure(self.ty, seq.literal, end)
                .is_some()
        })
    }
}

fn discarded_input(stmt: &HirStmt) -> bool {
    use crate::intrinsic_signatures::{ReturnKind, get_intrinsic_signature};
    let S::Expression(call) = &stmt.kind else {
        return false;
    };
    let E::Call { callee, args, .. } = &call.kind else {
        return false;
    };
    args.is_empty()
        && get_intrinsic_signature(callee).is_some_and(|sig| {
            sig.parameters.is_empty()
                && !sig.variadic
                && !sig.observable
                && matches!(sig.return_kind, ReturnKind::Native(_))
        })
}
