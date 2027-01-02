//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2027-01-01 #347/#348/#351. Project a literal's measure on successful
//! construction. Only exact immutable text supports content observations.
//! Replace this bridge when the verifier models checked sequence versions.
use super::*;
use std::collections::BTreeMap;
use std::rc::Rc;
mod text;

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
            && self.scalar_type(&p.ty))
        .then_some(name)
    }

    pub(super) fn sequence_observation(&self, c: &HirCallable) -> Option<Expr> {
        let (ret, prefix) = c.body.statements.split_last()?;
        let (S::Term(Some(value)) | S::Tail(value)) = &ret.kind else {
            return None;
        };
        let observation = self.measure_read(value);
        let text_result = observation
            .as_ref()
            .is_some_and(|(_, m)| !matches!(m, Measure::Slots));
        if observation.is_none() && !text::candidate(self, value) {
            return None;
        }
        match prefix.first().map(|stmt| &stmt.kind) {
            Some(S::Let { name, .. }) if !c.params.iter().any(|p| &p.name == name) => {}
            None if text_result || observation.is_none() => {}
            _ => return None,
        }
        let (bindings, calls) = self.targets.resolve(c);
        let mut flow = MeasureFlow {
            projections: self,
            text_budget: text::BUDGET,
            bindings,
            calls,
            sequences: BTreeMap::new(),
            scalars: BTreeMap::new(),
        };
        for stmt in prefix {
            flow.step(stmt)?;
        }
        let Some((receiver, measure)) = observation else {
            return flow.content(value);
        };
        let sequence = if text_result {
            flow.version(receiver.ty.as_ref()?, receiver)?
        } else {
            flow.sequence(receiver)?
        };
        let count = sequence.measure(measure)?;
        Some(Expr::Decimal(i64::try_from(count).ok()?))
    }

    pub(super) fn collection_element<'a>(&self, ty: &'a Type) -> Option<&'a Type> {
        let Type::Applied(base, args) = ty else {
            return None;
        };
        let [element] = args.as_slice() else {
            return None;
        };
        self.collections.contains(base.as_str()).then_some(element)
    }

    fn string_type(&self, ty: &Type) -> bool {
        matches!(self.model.resolve(ty), ScalarModel::OpaqueHandle)
            && crate::type_universe::operators::protocol_category(self.model.universe, ty)
                .as_deref()
                == Some("String")
    }

    fn sequence_type(&self, ty: &Type) -> bool {
        self.collection_element(ty).is_some() || self.string_type(ty)
    }

    fn measure_read<'a>(&self, v: &'a HirExpr) -> Option<(&'a HirExpr, Measure)> {
        match &v.kind {
            E::MethodCall {
                receiver,
                name,
                args,
                ..
            } if name == "Count#"
                && args.is_empty()
                && self.collection_element(receiver.ty.as_ref()?).is_some() =>
            {
                Some((receiver, Measure::Slots))
            }
            E::Reflect { receiver, name, .. }
                if name == "Length" && self.string_type(receiver.ty.as_ref()?) =>
            {
                Some((receiver, Measure::Bytes))
            }
            E::Call { callee, args, .. }
                if callee == "CharCount#"
                    && args.len() == 1
                    && self.string_type(args[0].ty.as_ref()?) =>
            {
                Some((&args[0], Measure::Characters))
            }
            _ => None,
        }
    }

    // 2027-01-02 #351. Finish children before composing slot bounds.
    // Share requirements, never the verdict for a particular argument.
    // Retire when general effects prove termination and measure preservation.
    fn minimum_counts(&self, root: DefId) -> Option<Vec<usize>> {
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
            let writes = self.measure_dependencies(target)?;
            let finish = work.len();
            work.extend(writes.calls.iter().map(|edge| Visit::Enter(edge.target)));
            work.insert(finish, Visit::Finish(target, writes));
        }
        done.remove(&root)
    }

    // A summary alone cannot discharge a precondition. Admit only
    // checked stores and calls on resolved formals. No returned value
    // is substituted for a call or used as a fact.
    fn measure_dependencies(&self, target: DefId) -> Option<HelperWrites> {
        let c = self.helpers.get(&target)?;
        self.simple_helper(c).then_some(())?;
        let (last, prefix) = c.body.statements.split_last()?;
        let (S::Term(Some(value)) | S::Tail(value)) = &last.kind else {
            return None;
        };
        let (bindings, calls) = self.targets.resolve(c);
        let formal = |arg: &HirExpr, expected: &Type| {
            (matches!(arg.kind, E::Identifier(_)) && arg.ty.as_ref() == Some(expected))
                .then_some(())?;
            let i = formal_index(c, bindings.uses.get(&arg.id)?)?;
            (&c.params[i].ty == expected).then_some(i)
        };
        let scalar = |expected: &Type, arg: &HirExpr| {
            self.scalar(expected, arg)
                || (self.scalar_type(expected) && formal(arg, expected).is_some())
        };
        let callee = |expr: &HirExpr| {
            let E::Call { args, .. } = &expr.kind else {
                return None;
            };
            let CallTarget::Callable(id) = calls.get(&expr.id)? else {
                return None;
            };
            let target = self.helpers.get(id)?;
            let sources =
                argument_sources(target, args, |t| self.sequence_type(t), formal, scalar)?;
            Some(MeasureCall {
                target: *id,
                sources,
            })
        };
        let mut writes = HelperWrites {
            minima: vec![0; c.params.len()],
            calls: Vec::new(),
        };
        for stmt in prefix {
            match &stmt.kind {
                S::Assign(..) => {
                    let (key, ty, slot) = self.checked_store(&bindings, stmt, scalar)?;
                    let index = formal_index(c, key)?;
                    (&c.params[index].ty == ty).then_some(())?;
                    writes.minima[index] = writes.minima[index].max(slot.checked_add(1)?);
                }
                S::Expression(call) => writes.calls.push(callee(call)?),
                _ => return None,
            }
        }
        // The general effects pass treats method dispatch as opaque.
        // Require the same checked terminal read as the caller.
        if let Some((receiver, _)) = self.measure_read(value) {
            formal(receiver, receiver.ty.as_ref()?)?;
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
    fn checked_store<'b, 's>(
        &self,
        bindings: &'b BodyBindings,
        stmt: &'s HirStmt,
        scalar: impl Fn(&Type, &HirExpr) -> bool,
    ) -> Option<(&'b HirValueKey, &'s Type, usize)> {
        let S::Assign(lhs, rhs) = &stmt.kind else {
            return None;
        };
        let E::Index(base, index) = &lhs.kind else {
            return None;
        };
        let ty = base.ty.as_ref()?;
        let element = self.collection_element(ty)?;
        let E::Literal(HirLiteral::Int(i)) = index.kind else {
            return None;
        };
        if !matches!(base.kind, E::Identifier(_)) {
            return None;
        }
        let key = bindings.uses.get(&base.id)?;
        let slot = usize::try_from(i).ok()?;
        (bindings.write_targets.contains(&lhs.id)
            && self.scalar(index.ty.as_ref()?, index)
            && lhs.ty.as_ref() == Some(element)
            && scalar(element, rhs))
        .then_some((key, ty, slot))
    }

    fn simple_helper(&self, c: &HirCallable) -> bool {
        let Some(contract) = &c.contract else {
            return false;
        };
        c.modifiers.is_empty()
            && c.type_params.is_empty()
            && !c.variadic
            && c.params.iter().any(|p| self.sequence_type(&p.ty))
            && c.params
                .iter()
                .all(|p| self.sequence_type(&p.ty) || self.scalar_type(&p.ty))
            && contract.watchdog.is_none()
            && [&contract.pre, &contract.post]
                .iter()
                .all(|e| matches!(e.kind, E::Literal(HirLiteral::Bool(true))))
    }

    fn scalar_type(&self, ty: &Type) -> bool {
        matches!(
            self.model.resolve(ty),
            ScalarModel::SignedWord { bits: 64 } | ScalarModel::Bool
        )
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

// 2027-01-02 #351. Only sequence positions carry slot requirements.
// Scalar inputs must still be safe to evaluate, even when unused.
enum ArgumentSource {
    Sequence(usize),
    Scalar,
}

fn argument_sources(
    target: &HirCallable,
    args: &[HirExpr],
    is_sequence: impl Fn(&Type) -> bool,
    formal: impl Fn(&HirExpr, &Type) -> Option<usize>,
    scalar: impl Fn(&Type, &HirExpr) -> bool,
) -> Option<Vec<ArgumentSource>> {
    (args.len() == target.params.len()).then_some(())?;
    args.iter()
        .zip(&target.params)
        .map(|(arg, p)| {
            if is_sequence(&p.ty) {
                return formal(arg, &p.ty).map(ArgumentSource::Sequence);
            }
            scalar(&p.ty, arg).then_some(ArgumentSource::Scalar)
        })
        .collect()
}

struct MeasureCall {
    target: DefId,
    sources: Vec<ArgumentSource>,
}

impl MeasureCall {
    fn apply(self, minima: &mut [usize], required: &[usize]) -> Option<()> {
        (required.len() == self.sources.len()).then_some(())?;
        for (source, &need) in self.sources.into_iter().zip(required) {
            match source {
                ArgumentSource::Sequence(i) => minima[i] = minima[i].max(need),
                ArgumentSource::Scalar => (need == 0).then_some(())?,
            }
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

// 2027-01-02 #351. Copy the logical version on each binding. Replacing
// one local cannot change another's measure, even with shared storage.
// Retire when general HIR flow supplies checked sequence versions.
enum Measure {
    Slots,
    Bytes,
    Characters,
}

#[derive(Clone)]
enum Extent {
    Slots(usize),
    Text(Rc<str>),
}

#[derive(Clone)]
struct Sequence<'a> {
    ty: &'a Type,
    extent: Extent,
    origin: crate::hir::ids::NodeId,
    view: bool,
}

impl Sequence<'_> {
    fn measure(&self, read: Measure) -> Option<usize> {
        match (&self.extent, read) {
            (Extent::Slots(n), Measure::Slots) => Some(*n),
            (Extent::Text(text), Measure::Bytes) => Some(text.len()),
            (Extent::Text(text), Measure::Characters) => Some(text.chars().count()),
            _ => None,
        }
    }
}

struct MeasureFlow<'a, 'p> {
    text_budget: usize,
    projections: &'a Projections<'p>,
    bindings: BodyBindings,
    calls: BTreeMap<crate::hir::ids::NodeId, CallTarget>,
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
        if !matches!(v.kind, E::Identifier(_)) {
            return None;
        }
        self.bindings.uses.get(&v.id)
    }

    fn sequence(&self, v: &HirExpr) -> Option<Sequence<'a>> {
        let seq = self.sequences.get(self.key(v)?)?.clone();
        (v.ty.as_ref() == Some(seq.ty)).then_some(seq)
    }

    fn version(&mut self, ty: &'a Type, expr: &'a HirExpr) -> Option<Sequence<'a>> {
        self.derive(ty, expr, text::DEPTH)
    }

    fn derive(&mut self, ty: &'a Type, expr: &'a HirExpr, depth: usize) -> Option<Sequence<'a>> {
        let next = depth.checked_sub(1)?;
        // An unannotated list assignment inherits only its target's
        // checked type. An explicit conflicting type always vetoes it.
        if expr.ty.as_ref() != Some(ty) && !(expr.ty.is_none() && matches!(expr.kind, E::List(_))) {
            return None;
        }
        if let Some(seq) = self.sequence(expr) {
            return Some(seq);
        }
        if let E::Slice {
            array,
            start,
            end,
            stride: None,
        } = &expr.kind
        {
            let base = if self.projections.string_type(ty) {
                self.derive(ty, array, next)?
            } else {
                self.sequence(array)?
            };
            (base.ty == ty).then_some(())?;
            return self.slice(base, start.as_deref(), end.as_deref());
        }
        let extent = match &expr.kind {
            E::List(items)
                if self.projections.collection_element(ty).is_some()
                    && items.iter().all(inert_literal) =>
            {
                Extent::Slots(items.len())
            }
            _ if self.projections.string_type(ty) => Extent::Text(self.text_value(ty, expr, next)?),
            _ => return None,
        };
        Some(Sequence {
            ty,
            extent,
            origin: expr.id,
            view: false,
        })
    }

    fn slice(
        &mut self,
        base: Sequence<'a>,
        start: Option<&HirExpr>,
        end: Option<&HirExpr>,
    ) -> Option<Sequence<'a>> {
        let count = match &base.extent {
            Extent::Slots(n) => {
                self.projections.count_element(base.ty)?;
                *n
            }
            Extent::Text(s) => s.len(),
        };
        let lo = self.offset(start, 0)?;
        let hi = self.offset(end, count)?;
        (hi <= count).then_some(())?;
        let size = hi.checked_sub(lo)?;
        let extent = match &base.extent {
            Extent::Slots(_) => Extent::Slots(size),
            Extent::Text(s) => Extent::Text(self.retain_text(s.get(lo..hi)?)?),
        };
        Some(Sequence {
            extent,
            view: true,
            ..base
        })
    }

    fn scalar_value(&self, ty: &Type, arg: &HirExpr) -> bool {
        if self.projections.scalar(ty, arg) {
            return true;
        }
        matches!(arg.kind, E::Identifier(_))
            && arg.ty.as_ref() == Some(ty)
            && self
                .bindings
                .uses
                .get(&arg.id)
                .and_then(|key| self.scalars.get(key))
                == Some(&ty)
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
        if self.scalar_value(ty, expr) {
            self.scalars.insert(local_key(stmt), ty);
            return Some(());
        }
        let sequence = self.version(ty, expr)?;
        self.sequences.insert(local_key(stmt), sequence);
        Some(())
    }

    fn offset(&self, value: Option<&HirExpr>, default: usize) -> Option<usize> {
        let Some(v) = value else { return Some(default) };
        let E::Literal(HirLiteral::Int(n)) = v.kind else {
            return None;
        };
        self.projections.scalar(&Type::int(), v).then_some(())?;
        usize::try_from(n).ok()
    }

    // #347: only the compiler-managed growable scaffold, on normal return.
    // Copies and contiguous views share the literal's storage identity. Never
    // update a count through an alias, or resize a slice after its base dies.
    fn resize(&mut self, receiver: &HirExpr, insert: Option<&HirExpr>) -> Option<()> {
        let key = self.key(receiver)?.clone();
        let version = self.sequence(receiver)?;
        let element = self.projections.count_element(version.ty)?;
        let count = version.measure(Measure::Slots)?;
        if version.view
            || self
                .sequences
                .iter()
                .any(|(k, s)| k != &key && s.origin == version.origin)
        {
            return None;
        }
        let count = match insert {
            Some(v) if self.scalar_value(element, v) => count.checked_add(1)?,
            None => count.checked_sub(1)?,
            _ => return None,
        };
        i64::try_from(count).ok()?;
        self.sequences.get_mut(&key)?.extent = Extent::Slots(count);
        Some(())
    }

    fn step(&mut self, stmt: &'a HirStmt) -> Option<()> {
        match &stmt.kind {
            S::ArrowAssign {
                target: Some(lhs),
                value,
                consume: false,
            } if self.bindings.write_targets.contains(&lhs.id) => self.resize(lhs, Some(value)),
            S::ArrowAssign {
                target: None,
                value,
                consume: true,
            } => self.resize(value, None),
            S::Let { .. } => self.declare(stmt),
            S::Assign(target, rhs) if self.sequence(target).is_some() => {
                let key = self.key(target)?.clone();
                let next = self.version(target.ty.as_ref()?, rhs)?;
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
                .is_some_and(|ty| lhs.ty.as_ref() == Some(*ty) && self.scalar_value(ty, rhs)),
            S::Assign(..) => self
                .projections
                .checked_store(&self.bindings, stmt, |ty, v| self.scalar_value(ty, v))
                .is_some_and(|(key, ty, index)| {
                    self.sequences.get(key).is_some_and(|seq| {
                        seq.ty == ty && seq.measure(Measure::Slots).is_some_and(|n| index < n)
                    })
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
        let Some(target) = self.projections.helpers.get(id) else {
            return false;
        };
        let Some(required) = self.projections.minimum_counts(*id) else {
            return false;
        };
        args.len() == required.len()
            && args
                .iter()
                .zip(&target.params)
                .zip(required)
                .all(|((arg, p), need)| {
                    if self.projections.sequence_type(&p.ty) {
                        return self.sequence(arg).is_some_and(|seq| {
                            seq.ty == &p.ty
                                && (need == 0
                                    || seq.measure(Measure::Slots).is_some_and(|n| n >= need))
                        });
                    }
                    need == 0 && self.scalar_value(&p.ty, arg)
                })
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
        self.projections
            .measure_read(end)
            .is_some_and(|(receiver, _)| self.sequence(receiver).is_some())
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
