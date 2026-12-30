// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! PE-4: explicit-free lifetime facts for heap allocation sites.
//!
//! A site enters [`AllocationLifetimePlan`] only when every returning path
//! either explicitly reclaims the allocation or proves the pointer is null,
//! and no path publishes it through an escaping store or opaque call. The fact
//! is keyed by the HIR allocation expression's stable `NodeId`; LLVM emission
//! marks only those sites so the reclamation pass can leave them as plain
//! `malloc` calls while `Free#` still lowers to the record-aware release.

use super::expr::{HirExpr, HirExprKind, HirLiteral};
use super::expr_walk::{walk_expr_pub, walk_stmts};
use super::fact_layer::{CallTarget, HirFactLayer};
use super::ids::{DefId, NodeId};
use super::ownership::HirValueKey;
use super::program::{HirCallable, HirProgram};
use super::stmt::{HirStmt, HirStmtKind};
use std::collections::{BTreeMap, BTreeSet};

/// Allocation sites proven explicitly reclaimed on every path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AllocationLifetimePlan {
    explicit_free_sites: BTreeSet<u32>,
}

impl AllocationLifetimePlan {
    pub fn contains(&self, site: NodeId) -> bool {
        self.explicit_free_sites.contains(&site.0)
    }

    pub fn sites(&self) -> &BTreeSet<u32> {
        &self.explicit_free_sites
    }

    #[cfg(test)]
    pub(crate) fn from_sites(sites: impl IntoIterator<Item = u32>) -> Self {
        Self {
            explicit_free_sites: sites.into_iter().collect(),
        }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.explicit_free_sites.len()
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Val {
    Param(usize),
    Alloc(u32),
    Field(Box<Val>, String),
}

impl Val {
    fn field(base: Val, name: String) -> Self {
        Self::Field(Box::new(base), name)
    }
}

/// A pointer can cover an obligation conditionally on that object still
/// being live. Only an exact origin also licenses null refinement or use
/// of a callee's field summary.
#[derive(Clone, Default, PartialEq, Eq)]
struct Origins {
    possible: BTreeSet<Val>,
    covered: BTreeSet<Val>,
    exact: Option<Val>,
}

impl Origins {
    // 2026-12-30: arithmetic can publish an address without preserving
    // its identity. Only a proven identity may discharge a free or null test.
    fn derived<'a>(inputs: impl IntoIterator<Item = &'a Self>) -> Self {
        Self {
            possible: inputs
                .into_iter()
                .flat_map(|item| item.possible.iter().cloned())
                .collect(),
            ..Self::default()
        }
    }

    fn exact(token: Val) -> Self {
        Self {
            possible: BTreeSet::from([token.clone()]),
            covered: BTreeSet::from([token.clone()]),
            exact: Some(token),
        }
    }

    fn join<'a>(inputs: impl Iterator<Item = (&'a State, Option<&'a Self>)> + Clone) -> Self {
        let exact = inputs
            .clone()
            .next()
            .and_then(|(_, origins)| origins?.exact.as_ref());
        let exact = exact
            .filter(|token| {
                inputs
                    .clone()
                    .all(|(_, origins)| origins.and_then(|o| o.exact.as_ref()) == Some(*token))
            })
            .cloned();
        let possible = inputs
            .clone()
            .filter_map(|(_, origins)| origins)
            .flat_map(|origins| origins.possible.iter().cloned())
            .collect::<BTreeSet<_>>();
        let covered = possible
            .iter()
            .filter(|token| {
                inputs.clone().all(|(state, origins)| {
                    !state.live.contains(*token)
                        || origins.is_some_and(|origins| origins.covered.contains(*token))
                })
            })
            .cloned()
            .collect();
        Self {
            possible,
            covered,
            exact,
        }
    }

    fn forget_instance(&mut self, token: &Val) {
        self.possible.remove(token);
        self.covered.remove(token);
        if self.exact.as_ref() == Some(token) {
            self.exact = None;
        }
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
struct State {
    env: BTreeMap<HirValueKey, Origins>,
    live: BTreeSet<Val>,
    nulled: BTreeSet<Val>,
    heap: BTreeMap<Val, BTreeMap<String, Origins>>,
    direct_covered: BTreeMap<Val, BTreeSet<String>>,
    recursive_covered: BTreeMap<Val, BTreeSet<String>>,
    escaped: BTreeSet<Val>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParamSummary {
    self_reclaimed: bool,
    direct_fields: BTreeSet<String>,
    recursive_fields: BTreeSet<String>,
}

impl ParamSummary {
    fn top(all_fields: &BTreeSet<String>) -> Self {
        Self {
            self_reclaimed: true,
            direct_fields: all_fields.clone(),
            recursive_fields: all_fields.clone(),
        }
    }
}

type SummaryMap = BTreeMap<DefId, Vec<ParamSummary>>;

struct Outcome {
    params: usize,
    all_fields: BTreeSet<String>,
    any_terminal: bool,
    self_ok: Vec<bool>,
    direct: Vec<BTreeSet<String>>,
    recursive: Vec<BTreeSet<String>>,
    failed: BTreeSet<Val>,
    visited_sites: BTreeSet<u32>,
    inconclusive: bool,
}

// A structured join keeps a single continuing state. Bound transfer work
// separately for nested loops and recursive field projections. Exhaustion
// removes this callable's optional summary and keeps its records.
const MAX_TRANSFERS_PER_CALLABLE: usize = 32_768;

impl Outcome {
    fn new(params: usize, all_fields: BTreeSet<String>) -> Self {
        Self {
            params,
            self_ok: vec![true; params],
            direct: vec![all_fields.clone(); params],
            recursive: vec![all_fields.clone(); params],
            all_fields,
            any_terminal: false,
            failed: BTreeSet::new(),
            visited_sites: BTreeSet::new(),
            inconclusive: false,
        }
    }

    fn terminal(&mut self, state: &State) {
        self.failed.extend(state.live.iter().cloned());
        self.failed.extend(state.escaped.iter().cloned());
        for index in 0..self.params {
            let token = Val::Param(index);
            let self_ok = !state.live.contains(&token) && !state.escaped.contains(&token);
            let direct = coverage(state, &token, &self.all_fields, false);
            let recursive = coverage(state, &token, &self.all_fields, true);
            if !self.any_terminal {
                self.self_ok[index] = self_ok;
                self.direct[index] = direct;
                self.recursive[index] = recursive;
            } else {
                self.self_ok[index] &= self_ok;
                self.direct[index] = self.direct[index].intersection(&direct).cloned().collect();
                self.recursive[index] = self.recursive[index]
                    .intersection(&recursive)
                    .cloned()
                    .collect();
            }
        }
        self.any_terminal = true;
    }

    fn summaries(&self) -> Vec<ParamSummary> {
        (0..self.params)
            .map(|index| ParamSummary {
                self_reclaimed: self.any_terminal && self.self_ok[index],
                direct_fields: self.direct[index].clone(),
                recursive_fields: self.recursive[index].clone(),
            })
            .collect()
    }
}

fn coverage(
    state: &State,
    token: &Val,
    all_fields: &BTreeSet<String>,
    recursive: bool,
) -> BTreeSet<String> {
    if state.nulled.contains(token) {
        return all_fields.clone();
    }
    let map = if recursive {
        &state.recursive_covered
    } else {
        &state.direct_covered
    };
    map.get(token).cloned().unwrap_or_default()
}

fn join_states(mut states: Vec<State>, all_fields: &BTreeSet<String>) -> State {
    if states.len() < 2 {
        return states.pop().unwrap_or_default();
    }
    let mut joined = State {
        nulled: states[0].nulled.clone(),
        ..Default::default()
    };
    for state in &states[1..] {
        joined.nulled = joined.nulled.intersection(&state.nulled).cloned().collect();
    }
    for state in &states {
        merge_state(&mut joined, state);
    }
    for name in states
        .iter()
        .flat_map(|state| state.env.keys())
        .collect::<BTreeSet<_>>()
    {
        let origins = Origins::join(states.iter().map(|state| (state, state.env.get(name))));
        joined.env.insert(name.clone(), origins);
    }
    join_heap(&states, &mut joined);
    joined.direct_covered = join_coverage(&states, all_fields, false);
    joined.recursive_covered = join_coverage(&states, all_fields, true);
    joined
}

fn merge_state(joined: &mut State, state: &State) {
    joined.live.extend(state.live.iter().cloned());
    joined.escaped.extend(state.escaped.iter().cloned());
}

fn join_heap(states: &[State], joined: &mut State) {
    let places: BTreeSet<_> = states
        .iter()
        .flat_map(|state| {
            state
                .heap
                .iter()
                .flat_map(|(owner, fields)| fields.keys().map(move |field| (owner, field)))
        })
        .collect();
    for (owner, field) in places {
        let origins = Origins::join(states.iter().map(|state| {
            (
                state,
                state.heap.get(owner).and_then(|fields| fields.get(field)),
            )
        }));
        joined
            .heap
            .entry(owner.clone())
            .or_default()
            .insert(field.clone(), origins);
    }
}

fn join_coverage(
    states: &[State],
    all_fields: &BTreeSet<String>,
    recursive: bool,
) -> BTreeMap<Val, BTreeSet<String>> {
    let keys = coverage_keys(states, recursive);
    let mut out = BTreeMap::new();
    for key in keys {
        if let Some(value) = common_coverage(states, &key, all_fields, recursive) {
            out.insert(key, value);
        }
    }
    out
}

fn coverage_keys(states: &[State], recursive: bool) -> BTreeSet<Val> {
    let mut keys = BTreeSet::new();
    for state in states {
        keys.extend(state.nulled.iter().cloned());
        let map = if recursive {
            &state.recursive_covered
        } else {
            &state.direct_covered
        };
        keys.extend(map.keys().cloned());
    }
    keys
}

fn common_coverage(
    states: &[State],
    key: &Val,
    all_fields: &BTreeSet<String>,
    recursive: bool,
) -> Option<BTreeSet<String>> {
    let mut common: Option<BTreeSet<String>> = None;
    for state in states {
        let value = coverage(state, key, all_fields, recursive);
        common = Some(match common {
            None => value,
            Some(previous) => previous.intersection(&value).cloned().collect(),
        });
    }
    common.filter(|value| !value.is_empty())
}

struct Analyzer<'a> {
    summaries: &'a SummaryMap,
    all_fields: &'a BTreeSet<String>,
    facts: &'a HirFactLayer,
    outcome: Outcome,
    transfers_left: usize,
    dependencies: BTreeSet<DefId>,
}

impl<'a> Analyzer<'a> {
    fn new(
        summaries: &'a SummaryMap,
        all_fields: &'a BTreeSet<String>,
        facts: &'a HirFactLayer,
        params: usize,
    ) -> Self {
        Self {
            summaries,
            all_fields,
            facts,
            outcome: Outcome::new(params, all_fields.clone()),
            transfers_left: MAX_TRANSFERS_PER_CALLABLE,
            dependencies: BTreeSet::new(),
        }
    }

    fn admit_transfer(&mut self) -> bool {
        if self.transfers_left == 0 {
            self.outcome.inconclusive = true;
            return false;
        }
        self.transfers_left -= 1;
        true
    }

    fn analyze_callable(&mut self, callable: &HirCallable) {
        let mut state = State::default();
        for index in 0..callable.params.len() {
            let token = Val::Param(index);
            state.env.insert(
                HirValueKey::Param {
                    callable: callable.id,
                    index: index as u32,
                },
                Origins::exact(token.clone()),
            );
            state.live.insert(token);
        }
        let mut breaks = Vec::new();
        let fallthrough = self.stmts(vec![state], &callable.body.statements, &mut breaks);
        for state in fallthrough {
            self.outcome.terminal(&state);
        }
        // Break outside a loop is invalid HIR; treat it as a terminal path.
        for state in breaks {
            self.outcome.terminal(&state);
        }
        if !self.outcome.any_terminal {
            // Every modeled body should reach either a return or a terminal
            // trap/endprogram. Absent one, the proof is incomplete.
            self.outcome.inconclusive = true;
        }
    }

    fn stmts(
        &mut self,
        states: Vec<State>,
        statements: &[HirStmt],
        breaks: &mut Vec<State>,
    ) -> Vec<State> {
        let mut current = states;
        for statement in statements {
            if current.is_empty() || self.outcome.inconclusive {
                break;
            }
            current = self.statement(current, statement, breaks);
        }
        current
    }

    fn statement(
        &mut self,
        states: Vec<State>,
        statement: &HirStmt,
        breaks: &mut Vec<State>,
    ) -> Vec<State> {
        let mut out = Vec::new();
        for state in states {
            out.extend(self.step_statement(state, statement, breaks));
        }
        out
    }

    fn step_statement(
        &mut self,
        state: State,
        statement: &HirStmt,
        breaks: &mut Vec<State>,
    ) -> Vec<State> {
        if !self.admit_transfer() {
            return Vec::new();
        }
        if let Some(out) = self.step_binding_statement(state.clone(), statement, breaks) {
            return out;
        }
        if let Some(out) = self.step_control_statement(state.clone(), statement, breaks) {
            return out;
        }
        if let Some(out) = self.step_exit_statement(state.clone(), statement, breaks) {
            return out;
        }
        if let Some(out) = self.step_effect_statement(state.clone(), statement, breaks) {
            return out;
        }
        self.outcome.inconclusive = true;
        vec![state]
    }

    fn step_binding_statement(
        &mut self,
        mut state: State,
        statement: &HirStmt,
        breaks: &mut Vec<State>,
    ) -> Option<Vec<State>> {
        match &statement.kind {
            HirStmtKind::Let { names, expr, .. } => {
                let binding = HirValueKey::Let {
                    statement: statement.id,
                    binding: 0,
                };
                Some(self.step_let(
                    state,
                    (names.len() <= 1).then_some(binding),
                    expr.as_ref(),
                    breaks,
                ))
            }
            HirStmtKind::Assign(target, value) => Some(
                self.assign(state, target, value, breaks)
                    .into_iter()
                    .collect(),
            ),
            HirStmtKind::ArrowAssign { target, value, .. } => {
                Some(self.step_arrow_assign(state, target.as_ref(), value, breaks))
            }
            HirStmtKind::LetInsert { expr, .. } => {
                let result = self.expr(&mut state, expr, breaks);
                if !result.continues {
                    return Some(Vec::new());
                }
                state.env.insert(
                    HirValueKey::Let {
                        statement: statement.id,
                        binding: 0,
                    },
                    result.tokens,
                );
                Some(vec![state])
            }
            HirStmtKind::TrgBinding { instance, .. } => {
                let result = self.expr(&mut state, instance, breaks);
                Some(if result.continues {
                    vec![state]
                } else {
                    Vec::new()
                })
            }
            HirStmtKind::Open(left, right) => Some(self.step_open(state, left, right, breaks)),
            _ => None,
        }
    }

    fn step_let(
        &mut self,
        mut state: State,
        binding: Option<HirValueKey>,
        expr: Option<&HirExpr>,
        breaks: &mut Vec<State>,
    ) -> Vec<State> {
        let Some(expr) = expr else {
            return vec![state];
        };
        let result = self.expr(&mut state, expr, breaks);
        if !result.continues {
            return Vec::new();
        }
        if let Some(binding) = binding {
            state.env.insert(binding, result.tokens);
        } else {
            self.escape_all(&mut state, &result.tokens.possible);
        }
        vec![state]
    }

    fn step_arrow_assign(
        &mut self,
        mut state: State,
        target: Option<&HirExpr>,
        value: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> Vec<State> {
        let rhs = self.expr(&mut state, value, breaks);
        if !rhs.continues {
            return Vec::new();
        }
        let Some(target) = target else {
            self.escape_all(&mut state, &rhs.tokens.possible);
            return vec![state];
        };
        let Some(lvalue) = self.lvalue(&mut state, target, breaks) else {
            return Vec::new();
        };
        vec![self.assign_rhs(state, lvalue, rhs.tokens)]
    }

    fn step_open(
        &mut self,
        mut state: State,
        left: &HirExpr,
        right: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> Vec<State> {
        let left = self.expr(&mut state, left, breaks);
        if !left.continues {
            return Vec::new();
        }
        let right = self.expr(&mut state, right, breaks);
        if right.continues {
            vec![state]
        } else {
            Vec::new()
        }
    }

    fn step_control_statement(
        &mut self,
        state: State,
        statement: &HirStmt,
        breaks: &mut Vec<State>,
    ) -> Option<Vec<State>> {
        match &statement.kind {
            HirStmtKind::Guarded(condition, body) => {
                Some(self.step_guarded(state, condition, body, breaks))
            }
            HirStmtKind::Block(body) | HirStmtKind::SyncBlock(body) | HirStmtKind::Mutex(body) => {
                Some(self.stmts(vec![state], body, breaks))
            }
            HirStmtKind::Defer(_) => {
                // Cleanup runs at exit and can observe later bindings.
                self.outcome.inconclusive = true;
                Some(vec![state])
            }
            HirStmtKind::Foreach { list, body, .. } => {
                let mut state = state;
                let result = self.expr(&mut state, list, breaks);
                Some(if result.continues {
                    self.foreach(state, body)
                } else {
                    Vec::new()
                })
            }
            HirStmtKind::Match { expr, arms } => {
                Some(self.step_match_statement(state, expr, arms, breaks))
            }
            HirStmtKind::Break => {
                breaks.push(state);
                Some(Vec::new())
            }
            _ => None,
        }
    }

    fn step_guarded(
        &mut self,
        state: State,
        condition: &HirExpr,
        body: &[HirStmt],
        breaks: &mut Vec<State>,
    ) -> Vec<State> {
        let Some((then_state, else_state)) = self.branch(state, condition, breaks) else {
            return Vec::new();
        };
        let mut out = self.stmts(vec![then_state], body, breaks);
        out.push(else_state);
        self.join(out).into_iter().collect()
    }

    fn step_match_statement(
        &mut self,
        mut state: State,
        expr: &HirExpr,
        arms: &[super::stmt::HirStmtMatchArm],
        breaks: &mut Vec<State>,
    ) -> Vec<State> {
        let scr = self.expr(&mut state, expr, breaks);
        if !scr.continues {
            return Vec::new();
        }
        let mut covered = false;
        let mut arm_states = Vec::new();
        for arm in arms {
            covered |= arm.patterns.iter().any(pattern_is_catch_all);
            let mut arm_state = state.clone();
            bind_patterns(&mut arm_state, &arm.patterns, &scr.tokens);
            arm_states.extend(self.stmts(vec![arm_state], &arm.body, breaks));
        }
        if !covered {
            arm_states.push(state);
        }
        self.join(arm_states).into_iter().collect()
    }

    fn step_exit_statement(
        &mut self,
        mut state: State,
        statement: &HirStmt,
        breaks: &mut Vec<State>,
    ) -> Option<Vec<State>> {
        match &statement.kind {
            HirStmtKind::Term(value) | HirStmtKind::EndProgram(value) => {
                self.eval_optional(&mut state, value.as_ref(), breaks);
                Some(Vec::new())
            }
            HirStmtKind::Tail(value) => {
                self.eval_optional(&mut state, Some(value), breaks);
                Some(Vec::new())
            }
            HirStmtKind::Halt | HirStmtKind::Trap => {
                self.outcome.terminal(&state);
                Some(Vec::new())
            }
            HirStmtKind::Rollback(value) => {
                self.eval_optional(&mut state, value.as_ref(), breaks);
                Some(Vec::new())
            }
            HirStmtKind::TempTransfer { expr, .. } => {
                self.eval_optional(&mut state, Some(expr), breaks);
                Some(Vec::new())
            }
            _ => None,
        }
    }

    fn eval_optional(
        &mut self,
        state: &mut State,
        value: Option<&HirExpr>,
        breaks: &mut Vec<State>,
    ) {
        if let Some(value) = value {
            let result = self.expr(state, value, breaks);
            if !result.continues {
                return;
            }
            self.escape_all(state, &result.tokens.possible);
        }
        self.outcome.terminal(state);
    }

    fn step_effect_statement(
        &mut self,
        mut state: State,
        statement: &HirStmt,
        breaks: &mut Vec<State>,
    ) -> Option<Vec<State>> {
        match &statement.kind {
            HirStmtKind::Expression(expr)
            | HirStmtKind::Check(expr)
            | HirStmtKind::Gate(expr)
            | HirStmtKind::Wait(expr) => {
                let result = self.expr(&mut state, expr, breaks);
                Some(if result.continues {
                    vec![state]
                } else {
                    Vec::new()
                })
            }
            // These statements have no identifier expression in the fact
            // layer. None licenses eliding a raw allocation record.
            HirStmtKind::FreeHint(_) | HirStmtKind::ReleaseOwned { .. } => Some(vec![state]),
            HirStmtKind::KeepHint(_) => {
                let live = state.live.clone();
                self.escape_all(&mut state, &live);
                Some(vec![state])
            }
            HirStmtKind::MetadataAssignment(..)
            | HirStmtKind::InlineDefn(_)
            | HirStmtKind::Yield => Some(vec![state]),
            HirStmtKind::InlineAsm { .. } | HirStmtKind::Other(_) => {
                self.outcome.inconclusive = true;
                Some(vec![state])
            }
            _ => None,
        }
    }

    fn foreach(&mut self, state: State, body: &[HirStmt]) -> Vec<State> {
        let entry = state;
        let mut current = entry.clone();
        let mut exits = Vec::new();
        for _ in 0..64 {
            let body_out = self.stmts(vec![current.clone()], body, &mut exits);
            let mut backedges = vec![entry.clone()];
            backedges.extend(body_out);
            let joined = join_states(backedges, self.all_fields);
            if current == joined {
                exits.push(joined);
                return self.join(exits).into_iter().collect();
            }
            current = joined;
        }
        self.outcome.inconclusive = true;
        vec![current]
    }

    fn assign(
        &mut self,
        mut state: State,
        target: &HirExpr,
        value: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> Option<State> {
        let lvalue = self.lvalue(&mut state, target, breaks)?;
        let rhs = self.expr(&mut state, value, breaks);
        if !rhs.continues {
            return None;
        }
        Some(self.assign_rhs(state, lvalue, rhs.tokens))
    }

    fn assign_rhs(&mut self, mut state: State, lvalue: LValue, tokens: Origins) -> State {
        match lvalue {
            LValue::Local(name) => {
                state.env.insert(name, tokens);
            }
            LValue::External => self.escape_all(&mut state, &tokens.possible),
            LValue::Memory { bases, field } => {
                self.store_field(&mut state, bases, field, tokens);
            }
        }
        state
    }

    fn store_field(
        &self,
        state: &mut State,
        bases: Origins,
        field: Option<String>,
        tokens: Origins,
    ) {
        if let (Some(base @ Val::Alloc(_)), Some(field)) = (bases.exact, field) {
            if !state.escaped.contains(&base) {
                state.heap.entry(base).or_default().insert(field, tokens);
                return;
            }
        }
        self.escape_all(state, &tokens.possible);
        self.escape_all(state, &bases.possible);
    }

    fn lvalue(
        &mut self,
        state: &mut State,
        expr: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> Option<LValue> {
        match &expr.kind {
            HirExprKind::Identifier(_) => Some(match self.binding(expr.id) {
                Some(HirValueKey::Global { .. }) => LValue::External,
                Some(key) => LValue::Local(key.clone()),
                None => {
                    self.outcome.inconclusive = true;
                    LValue::External
                }
            }),
            HirExprKind::Index(base, index) => {
                let base_result = self.expr(state, base, breaks);
                if !base_result.continues {
                    return None;
                }
                let index_result = self.expr(state, index, breaks);
                if !index_result.continues {
                    return None;
                }
                let field = literal_int(index).map(|index| format!("index:{index}"));
                Some(LValue::Memory {
                    bases: base_result.tokens,
                    field,
                })
            }
            HirExprKind::Field { receiver, name } => {
                let result = self.expr(state, receiver, breaks);
                if !result.continues {
                    return None;
                }
                Some(LValue::Memory {
                    bases: result.tokens,
                    field: Some(format!("field:{name}")),
                })
            }
            _ => {
                let result = self.expr(state, expr, breaks);
                if !result.continues {
                    return None;
                }
                Some(LValue::External)
            }
        }
    }

    fn binding(&self, id: NodeId) -> Option<&HirValueKey> {
        self.facts
            .value_versions
            .expression_uses
            .get(&id)
            .map(|version| &version.value)
    }

    fn origins(&self, state: &State, id: NodeId) -> Origins {
        self.binding(id)
            .and_then(|key| state.env.get(key))
            .cloned()
            .unwrap_or_default()
    }

    fn transparent_origin(&self, state: &State, expr: &HirExpr) -> Option<Val> {
        match &expr.kind {
            HirExprKind::Identifier(_) => self.origins(state, expr.id).exact,
            HirExprKind::Cast { inner, to, via } if cast_preserves_origin(to, via.as_deref()) => {
                self.transparent_origin(state, inner)
            }
            HirExprKind::Consume(inner) => self.transparent_origin(state, inner),
            _ => None,
        }
    }

    fn null_test_tokens(
        &self,
        state: &State,
        condition: &HirExpr,
    ) -> (BTreeSet<Val>, BTreeSet<Val>) {
        // 2026-12-29: logical negation swaps the two edges of the same
        // evaluated test. Keep compound conditions opaque until the solver
        // can transfer each short-circuit edge independently.
        let mut condition = condition;
        let mut inverted = false;
        while let HirExprKind::Unary {
            op: crate::ast::UnaryOpKind::Not,
            inner,
        } = &condition.kind
        {
            inverted = !inverted;
            condition = inner;
        }
        let HirExprKind::Binary { op, left, right } = &condition.kind else {
            return (BTreeSet::new(), BTreeSet::new());
        };
        let (is_eq, operand) = match op {
            crate::ast::BinaryOpKind::Eq if is_zero(right) => (true, left.as_ref()),
            crate::ast::BinaryOpKind::Eq if is_zero(left) => (true, right.as_ref()),
            crate::ast::BinaryOpKind::Neq if is_zero(right) => (false, left.as_ref()),
            crate::ast::BinaryOpKind::Neq if is_zero(left) => (false, right.as_ref()),
            _ => return (BTreeSet::new(), BTreeSet::new()),
        };
        let tokens = self
            .transparent_origin(state, operand)
            .into_iter()
            .collect();
        if is_eq != inverted {
            (tokens, BTreeSet::new())
        } else {
            (BTreeSet::new(), tokens)
        }
    }

    fn branch(
        &mut self,
        mut state: State,
        condition: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> Option<(State, State)> {
        let tested = self.expr(&mut state, condition, breaks);
        if !tested.continues {
            return None;
        }
        let (then_null, else_null) = self.null_test_tokens(&state, condition);
        let mut then_state = state.clone();
        let mut else_state = state;
        for token in then_null {
            self.mark_null(&mut then_state, &token);
        }
        for token in else_null {
            self.mark_null(&mut else_state, &token);
        }
        Some((then_state, else_state))
    }

    fn mark_null(&self, state: &mut State, token: &Val) {
        state.live.remove(token);
        state.nulled.insert(token.clone());
        state.live.retain(|value| !is_field_of(value, token));
    }

    fn reclaim_origins(&self, state: &mut State, origins: &Origins) {
        for token in &origins.covered {
            if matches!(token, Val::Alloc(_)) || origins.exact.as_ref() == Some(token) {
                self.reclaim(state, token);
            }
        }
    }

    fn reclaim(&self, state: &mut State, token: &Val) {
        state.live.remove(token);
        if let Val::Field(base, field) = token {
            state
                .direct_covered
                .entry((**base).clone())
                .or_default()
                .insert(field.clone());
        }
    }

    fn escape_all(&self, state: &mut State, tokens: &BTreeSet<Val>) {
        for token in tokens {
            self.escape_reachable(state, token);
        }
    }

    fn escape_reachable(&self, state: &mut State, token: &Val) {
        let mut pending = vec![token.clone()];
        let mut visited = BTreeSet::new();
        while let Some(current) = pending.pop() {
            if !visited.insert(current.clone()) {
                continue;
            }
            state.escaped.insert(current.clone());
            if let Some(fields) = state.heap.get(&current) {
                push_heap_children(&mut pending, fields);
            }
        }
    }

    fn join(&self, states: Vec<State>) -> Option<State> {
        if states.is_empty() {
            None
        } else {
            Some(join_states(states, self.all_fields))
        }
    }

    fn expr(&mut self, state: &mut State, expr: &HirExpr, breaks: &mut Vec<State>) -> ExprResult {
        if !self.admit_transfer() {
            return ExprResult::diverge();
        }
        use HirExprKind as K;
        match &expr.kind {
            K::Literal(_)
            | K::Identifier(_)
            | K::Wildcard
            | K::UnitLiteral { .. }
            | K::Exists(_)
            | K::FormattingAnnotation(_)
            | K::Other(_)
            | K::Lambda { .. } => self.expr_leaf(state, expr),
            K::Binary { .. }
            | K::Unary { .. }
            | K::Field { .. }
            | K::Cast { .. }
            | K::Consume(_)
            | K::Index(_, _)
            | K::IsType { .. }
            | K::Deref(_)
            | K::AddrOf(_)
            | K::Await(_)
            | K::Within(_, _) => self.expr_operation(state, expr, breaks),
            K::Call { .. } | K::MethodCall { .. } | K::Reflect { .. } => {
                self.expr_call(state, expr, breaks)
            }
            K::If { .. } | K::Match { .. } | K::Block(_) => self.expr_control(state, expr, breaks),
            K::Slice { .. }
            | K::Range { .. }
            | K::Spawn { .. }
            | K::PluginIntercept { .. }
            | K::StructLiteral { .. }
            | K::Tuple(_)
            | K::List(_) => self.expr_aggregate(state, expr, breaks),
        }
    }

    fn expr_leaf(&mut self, state: &mut State, expr: &HirExpr) -> ExprResult {
        use HirExprKind as K;
        match &expr.kind {
            K::Identifier(_) => ExprResult::continues(self.origins(state, expr.id)),

            K::Literal(_)
            | K::Wildcard
            | K::UnitLiteral { .. }
            | K::Exists(_)
            | K::FormattingAnnotation(_)
            | K::Other(_) => ExprResult::continue_empty(),
            K::Lambda { .. } => {
                let live = state.live.clone();
                // A closure may capture any live pointer and run later.
                self.escape_all(state, &live);
                ExprResult::continue_empty()
            }
            _ => self.unhandled_expr(),
        }
    }

    fn expr_operation(
        &mut self,
        state: &mut State,
        expr: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> ExprResult {
        use HirExprKind as K;
        match &expr.kind {
            K::Cast { inner, to, via } => {
                let value = self.expr(state, inner, breaks);
                if cast_preserves_origin(to, via.as_deref()) {
                    value
                } else {
                    self.escape_all(state, &value.tokens.possible);
                    ExprResult {
                        tokens: Origins::default(),
                        ..value
                    }
                }
            }
            K::Consume(inner) => self.expr(state, inner, breaks),
            K::Binary {
                op: crate::ast::BinaryOpKind::And | crate::ast::BinaryOpKind::Or,
                left,
                right,
            } => self.eval_short_circuit(state, left, right, breaks),
            K::Binary { op, left, right } => {
                use crate::ast::BinaryOpKind::*;
                let derived = !matches!(op, Eq | Neq | Lt | Gt | Le | Ge);
                self.eval_pair(state, (left, right), breaks, derived)
            }
            K::Within(left, right) => self.eval_pair(state, (left, right), breaks, false),
            K::Unary {
                op: crate::ast::UnaryOpKind::Neg | crate::ast::UnaryOpKind::BitNot,
                inner,
            } => {
                let value = self.expr(state, inner, breaks);
                ExprResult {
                    tokens: Origins::derived([&value.tokens]),
                    ..value
                }
            }
            K::Unary { inner, .. }
            | K::Field {
                receiver: inner, ..
            }
            | K::IsType { inner, .. }
            | K::Deref(inner)
            | K::Await(inner) => self.eval_discard(state, inner, breaks),
            K::AddrOf(inner) => {
                let value = self.expr(state, inner, breaks);
                self.escape_all(state, &value.tokens.possible);
                if let Some(key) = self.binding(inner.id) {
                    state.env.remove(key);
                }
                ExprResult {
                    tokens: Origins::default(),
                    ..value
                }
            }
            K::Index(base, index) => self.eval_index(state, base, index, breaks),
            _ => self.unhandled_expr(),
        }
    }

    fn eval_discard(
        &mut self,
        state: &mut State,
        expr: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> ExprResult {
        if self.expr(state, expr, breaks).continues {
            ExprResult::continue_empty()
        } else {
            ExprResult::diverge()
        }
    }

    fn eval_short_circuit(
        &mut self,
        state: &mut State,
        left: &HirExpr,
        right: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> ExprResult {
        if !self.expr(state, left, breaks).continues {
            return ExprResult::diverge();
        }
        let mut taken = state.clone();
        if self.expr(&mut taken, right, breaks).continues {
            *state = join_states(vec![state.clone(), taken], self.all_fields);
        }
        ExprResult::continue_empty()
    }

    fn eval_pair(
        &mut self,
        state: &mut State,
        (left, right): (&HirExpr, &HirExpr),
        breaks: &mut Vec<State>,
        derived: bool,
    ) -> ExprResult {
        let lhs = self.expr(state, left, breaks);
        if !lhs.continues {
            return ExprResult::diverge();
        }
        let rhs = self.expr(state, right, breaks);
        if !rhs.continues || !derived {
            return ExprResult {
                tokens: Origins::default(),
                ..rhs
            };
        }
        ExprResult::continues(Origins::derived([&lhs.tokens, &rhs.tokens]))
    }

    fn eval_index(
        &mut self,
        state: &mut State,
        base: &HirExpr,
        index: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> ExprResult {
        let base = self.expr(state, base, breaks);
        if !base.continues {
            return ExprResult::diverge();
        }
        if !self.expr(state, index, breaks).continues {
            return ExprResult::diverge();
        }
        ExprResult::continues(load_index_tokens(state, base.tokens, literal_int(index)))
    }

    fn expr_call(
        &mut self,
        state: &mut State,
        expr: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> ExprResult {
        use HirExprKind as K;
        match &expr.kind {
            K::Call { .. } => self.call(state, expr, breaks),
            K::MethodCall { receiver, args, .. } => {
                self.eval_method_call(state, receiver, args, breaks)
            }
            K::Reflect { receiver, .. } => self.eval_reflect(state, receiver, breaks),
            _ => self.unhandled_expr(),
        }
    }

    fn eval_method_call(
        &mut self,
        state: &mut State,
        receiver: &HirExpr,
        args: &[HirExpr],
        breaks: &mut Vec<State>,
    ) -> ExprResult {
        let mut children: Vec<&HirExpr> = Vec::with_capacity(args.len() + 1);
        children.push(receiver);
        children.extend(args);
        let Some(tokens) = self.eval_children(state, children, breaks) else {
            return ExprResult::diverge();
        };
        self.escape_all(state, &tokens);
        ExprResult::continue_empty()
    }

    fn eval_reflect(
        &mut self,
        state: &mut State,
        receiver: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> ExprResult {
        let result = self.expr(state, receiver, breaks);
        if !result.continues {
            return ExprResult::diverge();
        }
        self.escape_all(state, &result.tokens.possible);
        ExprResult::continue_empty()
    }

    fn expr_control(
        &mut self,
        state: &mut State,
        expr: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> ExprResult {
        use HirExprKind as K;
        match &expr.kind {
            K::If { .. } => self.if_expr(state, expr, breaks),
            K::Match { .. } => self.match_expr(state, expr, breaks),
            K::Block(statements) => self.block_expr(state, statements, breaks),
            _ => self.unhandled_expr(),
        }
    }

    fn expr_aggregate(
        &mut self,
        state: &mut State,
        expr: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> ExprResult {
        // Aggregate/view construction is not a scalar ownership transfer. A
        // later `Free#` on the aggregate does not imply pointer elements were
        // reclaimed, so keep their records.
        let Some(tokens) = self.expr_subexpressions(state, expr, breaks) else {
            return ExprResult::diverge();
        };
        self.escape_all(state, &tokens);
        ExprResult::continue_empty()
    }

    fn unhandled_expr(&mut self) -> ExprResult {
        self.outcome.inconclusive = true;
        ExprResult::continue_empty()
    }

    fn expr_subexpressions(
        &mut self,
        state: &mut State,
        expr: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> Option<BTreeSet<Val>> {
        use HirExprKind as K;
        match &expr.kind {
            K::Slice {
                array,
                start,
                end,
                stride,
            } => self.eval_children(
                state,
                std::iter::once(array.as_ref())
                    .chain(start.as_deref())
                    .chain(end.as_deref())
                    .chain(stride.as_deref()),
                breaks,
            ),
            K::Range { start, end, .. } => {
                self.eval_children(state, [start.as_ref(), end.as_ref()], breaks)
            }
            K::Spawn { args, .. } => self.eval_children(state, args.iter(), breaks),
            K::PluginIntercept { args, receiver, .. } => self.eval_children(
                state,
                receiver
                    .iter()
                    .map(|value| value.as_ref())
                    .chain(args.iter()),
                breaks,
            ),
            K::StructLiteral { fields, specs, .. } => self.eval_children(
                state,
                fields.iter().chain(specs.iter()).map(|(_, value)| value),
                breaks,
            ),
            K::Tuple(items) | K::List(items) => self.eval_children(state, items.iter(), breaks),
            _ => Some(BTreeSet::new()),
        }
    }

    fn eval_children<'b, I>(
        &mut self,
        state: &mut State,
        children: I,
        breaks: &mut Vec<State>,
    ) -> Option<BTreeSet<Val>>
    where
        I: IntoIterator<Item = &'b HirExpr>,
    {
        let mut tokens = BTreeSet::new();
        for child in children {
            let result = self.expr(state, child, breaks);
            if !result.continues {
                return None;
            }
            tokens.extend(result.tokens.possible);
        }
        Some(tokens)
    }

    fn match_expr(
        &mut self,
        state: &mut State,
        expr: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> ExprResult {
        let HirExprKind::Match { scrutinee, arms } = &expr.kind else {
            return self.unhandled_expr();
        };
        let scr = self.expr(state, scrutinee, breaks);
        if !scr.continues {
            return ExprResult::diverge();
        }
        let (mut branches, covered) = self.match_expr_arms(state, arms, &scr.tokens, breaks);
        if !covered {
            branches.push((state.clone(), ExprResult::continue_empty()));
        }
        self.join_expression(state, branches)
    }

    fn match_expr_arms(
        &mut self,
        state: &State,
        arms: &[super::expr::HirMatchArm],
        scrutinee_tokens: &Origins,
        breaks: &mut Vec<State>,
    ) -> (Vec<(State, ExprResult)>, bool) {
        let mut branches = Vec::new();
        let mut covered = false;
        for arm in arms {
            covered |= arm.guard.is_none() && pattern_is_catch_all(&arm.pattern);
            let mut arm_state = state.clone();
            if arm.guard.is_some() {
                // A failed guard can carry effects into subsequent arms.
                self.outcome.inconclusive = true;
                return (Vec::new(), false);
            }
            bind_patterns(
                &mut arm_state,
                std::slice::from_ref(&arm.pattern),
                scrutinee_tokens,
            );
            let result = self.expr(&mut arm_state, &arm.body, breaks);
            if result.continues {
                branches.push((arm_state, result));
            }
        }
        (branches, covered)
    }

    fn if_expr(
        &mut self,
        state: &mut State,
        expr: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> ExprResult {
        let HirExprKind::If {
            condition,
            then_branch,
            else_branch,
        } = &expr.kind
        else {
            return self.unhandled_expr();
        };
        let guarded = self.expr(state, condition, breaks);
        if !guarded.continues {
            return ExprResult::diverge();
        }
        let (then_null, else_null) = self.null_test_tokens(state, condition);
        let mut then_state = state.clone();
        let mut else_state = state.clone();
        for token in then_null {
            self.mark_null(&mut then_state, &token);
        }
        for token in else_null {
            self.mark_null(&mut else_state, &token);
        }
        let then_result = self.expr(&mut then_state, then_branch, breaks);
        let else_result = match else_branch {
            Some(branch) => self.expr(&mut else_state, branch.as_ref(), breaks),
            None => ExprResult::continue_empty(),
        };
        self.join_expression(
            state,
            vec![(then_state, then_result), (else_state, else_result)],
        )
    }

    fn join_expression(
        &self,
        state: &mut State,
        mut branches: Vec<(State, ExprResult)>,
    ) -> ExprResult {
        branches.retain(|(_, result)| result.continues);
        let tokens = Origins::join(
            branches
                .iter()
                .map(|(state, result)| (state, Some(&result.tokens))),
        );
        let Some(joined) = self.join(branches.into_iter().map(|(state, _)| state).collect()) else {
            return ExprResult::diverge();
        };
        *state = joined;
        ExprResult::continues(tokens)
    }

    fn block_expr(
        &mut self,
        state: &mut State,
        statements: &[HirStmt],
        breaks: &mut Vec<State>,
    ) -> ExprResult {
        let Some((last, prefix)) = statements.split_last() else {
            return ExprResult::continue_empty();
        };
        let prefix_states = self.stmts(vec![state.clone()], prefix, breaks);
        if prefix_states.is_empty() {
            return ExprResult::diverge();
        }
        match &last.kind {
            HirStmtKind::Expression(expr) => {
                self.block_expr_tail(state, prefix_states, expr, breaks)
            }
            _ => self.block_stmt_tail(state, prefix_states, last, breaks),
        }
    }

    fn block_expr_tail(
        &mut self,
        state: &mut State,
        prefix_states: Vec<State>,
        expr: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> ExprResult {
        let branches = prefix_states
            .into_iter()
            .map(|mut branch| {
                let result = self.expr(&mut branch, expr, breaks);
                (branch, result)
            })
            .collect();
        self.join_expression(state, branches)
    }

    fn block_stmt_tail(
        &mut self,
        state: &mut State,
        prefix_states: Vec<State>,
        last: &HirStmt,
        breaks: &mut Vec<State>,
    ) -> ExprResult {
        let states = self.stmts(prefix_states, std::slice::from_ref(last), breaks);
        let Some(joined) = self.join(states) else {
            return ExprResult::diverge();
        };
        *state = joined;
        ExprResult::continue_empty()
    }

    fn call(&mut self, state: &mut State, expr: &HirExpr, breaks: &mut Vec<State>) -> ExprResult {
        let HirExprKind::Call { callee, args, .. } = &expr.kind else {
            return self.unhandled_expr();
        };
        let Some(arg_tokens) = self.eval_call_args(state, args, breaks) else {
            return ExprResult::diverge();
        };
        if callee == "Free#" {
            return self.call_free(state, &arg_tokens);
        }
        if callee == "Malloc#" || callee == "Alloc#" {
            return self.call_allocation(state, expr.id, args.len());
        }
        if let Some(CallTarget::Callable(id)) = self.facts.calls.get(&expr.id) {
            // A missing summary also influences the escape decision.
            self.dependencies.insert(*id);
            if let Some(summary) = self.summaries.get(id) {
                return self.call_summary(state, summary, &arg_tokens);
            }
        }
        if callee.ends_with('#') {
            return self.call_intrinsic(state, callee, &arg_tokens);
        }
        self.escape_token_sets(state, &arg_tokens);
        ExprResult::continue_empty()
    }

    fn eval_call_args(
        &mut self,
        state: &mut State,
        args: &[HirExpr],
        breaks: &mut Vec<State>,
    ) -> Option<Vec<Origins>> {
        let mut arg_tokens = Vec::with_capacity(args.len());
        for arg in args {
            let result = self.expr(state, arg, breaks);
            if !result.continues {
                return None;
            }
            arg_tokens.push(result.tokens);
        }
        Some(arg_tokens)
    }

    fn call_free(&self, state: &mut State, arg_tokens: &[Origins]) -> ExprResult {
        if let Some(first) = arg_tokens.first() {
            self.reclaim_origins(state, first);
        }
        ExprResult::continue_empty()
    }

    fn call_allocation(&mut self, state: &mut State, site: NodeId, arity: usize) -> ExprResult {
        if arity == 0 || arity > 2 {
            self.outcome.inconclusive = true;
            return ExprResult::continue_empty();
        }
        self.outcome.visited_sites.insert(site.0);
        let token = Val::Alloc(site.0);
        // The site can execute again with an earlier instance still live.
        // Only a per-instance proof could discharge both.
        if !state.live.insert(token.clone()) {
            self.outcome.failed.insert(token.clone());
        }
        for origins in state.env.values_mut().chain(
            state
                .heap
                .values_mut()
                .flat_map(|fields| fields.values_mut()),
        ) {
            origins.forget_instance(&token);
        }
        state.nulled.remove(&token);
        state.heap.remove(&token);
        state.direct_covered.remove(&token);
        state.recursive_covered.remove(&token);
        ExprResult::continues(Origins::exact(token))
    }

    fn call_summary(
        &mut self,
        state: &mut State,
        summary: &[ParamSummary],
        arg_tokens: &[Origins],
    ) -> ExprResult {
        for (index, tokens) in arg_tokens.iter().enumerate() {
            match summary.get(index) {
                Some(param) if param.self_reclaimed => {
                    self.apply_summary_tokens(state, tokens, param)
                }
                _ => self.escape_all(state, &tokens.possible),
            }
        }
        ExprResult::continue_empty()
    }

    fn apply_summary_tokens(&self, state: &mut State, origins: &Origins, param: &ParamSummary) {
        if let Some(token) = &origins.exact {
            self.apply_summary(state, token, param);
        } else {
            self.reclaim_origins(state, origins);
        }
    }

    fn call_intrinsic(
        &self,
        state: &mut State,
        callee: &str,
        arg_tokens: &[Origins],
    ) -> ExprResult {
        if matches!(callee, "PtrAdd#" | "PtrSub#" | "PtrDiff#") {
            return ExprResult::continues(Origins::derived(arg_tokens));
        }
        if matches!(
            callee,
            "Load#" | "VolatileLoad#" | "AtomicLoad#" | "AtomicLoadN#"
        ) {
            let base = arg_tokens.first().cloned().unwrap_or_default();
            return ExprResult::continues(load_index_tokens(state, base, None));
        }
        if matches!(
            callee,
            "Store#" | "VolatileStore#" | "Copy#" | "Fill#" | "Keep#" | "SysCall#"
        ) || crate::intrinsic_signatures::atomic_ordering_start(callee).is_some()
        {
            self.escape_token_sets(state, arg_tokens);
        }
        ExprResult::continue_empty()
    }

    fn escape_token_sets(&self, state: &mut State, arg_tokens: &[Origins]) {
        for tokens in arg_tokens {
            self.escape_all(state, &tokens.possible);
        }
    }

    fn apply_summary(&self, state: &mut State, token: &Val, summary: &ParamSummary) {
        if summary.self_reclaimed {
            self.reclaim(state, token);
        }
        let origin_field = match token {
            Val::Field(base, field) => Some((base.as_ref().clone(), field.clone())),
            _ => None,
        };
        if let Some((base, edge)) = &origin_field {
            if summary.self_reclaimed {
                state
                    .direct_covered
                    .entry(base.clone())
                    .or_default()
                    .insert(edge.clone());
                if summary.recursive_fields.contains(edge) {
                    state
                        .recursive_covered
                        .entry(base.clone())
                        .or_default()
                        .insert(edge.clone());
                }
            }
        }
        for field in &summary.direct_fields {
            self.cover_field(state, token, field, false);
        }
        for field in &summary.recursive_fields {
            self.cover_field(state, token, field, true);
        }
    }

    fn cover_field(&self, state: &mut State, owner: &Val, field: &str, recursive: bool) {
        let mut context = FieldCoverage {
            state,
            recursive,
            visited: BTreeSet::new(),
        };
        self.cover_field_once(&mut context, owner, field);
    }

    fn cover_field_once(&self, context: &mut FieldCoverage<'_>, owner: &Val, field: &str) {
        if !context.visited.insert((owner.clone(), field.to_string())) {
            return;
        }
        context
            .state
            .direct_covered
            .entry(owner.clone())
            .or_default()
            .insert(field.to_string());
        if context.recursive {
            context
                .state
                .recursive_covered
                .entry(owner.clone())
                .or_default()
                .insert(field.to_string());
        }
        context
            .state
            .live
            .remove(&Val::field(owner.clone(), field.to_string()));
        let children: Vec<Val> = context
            .state
            .heap
            .get(owner)
            .and_then(|fields| fields.get(field))
            .map(|children| children.exact.iter().cloned().collect())
            .unwrap_or_default();
        for child in children {
            self.reclaim(context.state, &child);
            if context.recursive {
                self.cover_field_once(context, &child, field);
            }
        }
    }
}

enum LValue {
    Local(HirValueKey),
    External,
    Memory {
        bases: Origins,
        field: Option<String>,
    },
}

struct FieldCoverage<'a> {
    state: &'a mut State,
    recursive: bool,
    visited: BTreeSet<(Val, String)>,
}

struct ExprResult {
    tokens: Origins,
    continues: bool,
}

impl ExprResult {
    fn continue_empty() -> Self {
        Self {
            tokens: Origins::default(),
            continues: true,
        }
    }

    fn continues(tokens: Origins) -> Self {
        Self {
            tokens,
            continues: true,
        }
    }

    fn diverge() -> Self {
        Self {
            tokens: Origins::default(),
            continues: false,
        }
    }
}

fn push_heap_children(pending: &mut Vec<Val>, fields: &BTreeMap<String, Origins>) {
    for children in fields.values() {
        pending.extend(children.possible.iter().cloned());
    }
}

fn load_index_tokens(state: &State, bases: Origins, index: Option<i64>) -> Origins {
    // 2026-12-30: a dynamic read can publish any reachable child, but it
    // cannot discharge a particular slot until both identities are proven.
    let (Some(base), Some(index)) = (&bases.exact, index) else {
        let possible = bases
            .possible
            .iter()
            .filter_map(|base| state.heap.get(base))
            .flat_map(|fields| fields.values())
            .flat_map(|child| child.possible.iter().cloned())
            .collect();
        return Origins {
            possible,
            ..Origins::default()
        };
    };
    let base = base.clone();
    if state.escaped.contains(&base) {
        return Origins::default();
    }
    let field = format!("index:{index}");
    match base {
        Val::Alloc(_) => state
            .heap
            .get(&base)
            .and_then(|fields| fields.get(&field))
            .cloned()
            .unwrap_or_default(),
        _ => Origins::exact(Val::field(base, field)),
    }
}

fn cast_preserves_origin(
    to: &crate::ast::Type,
    via: Option<&[crate::casting::graph::CastStep]>,
) -> bool {
    use crate::ast::Type;
    use crate::casting::graph::LaneKind;
    // 2026-12-30: a route alone gives no destination width. Until the
    // target supplies that evidence, only pointer and native address
    // carriers can preserve an exact origin across an unresolved cast.
    if !matches!(to, Type::Ptr(_) | Type::PtrConst(_) | Type::Bits(64..)) && *to != Type::int() {
        return false;
    }
    via.is_none_or(|steps| {
        steps.iter().all(|step| {
            matches!(
                step.lane,
                LaneKind::Bitcast | LaneKind::PtrToInt | LaneKind::IntToPtr | LaneKind::ZExt
            )
        })
    })
}

fn literal_int(expr: &HirExpr) -> Option<i64> {
    match &expr.kind {
        HirExprKind::Literal(HirLiteral::Int(value)) => Some(*value),
        // An explicit conversion may truncate. Only use a folded literal
        // until HIR supplies the converted index itself.
        _ => None,
    }
}

fn is_zero(expr: &HirExpr) -> bool {
    match &expr.kind {
        HirExprKind::Cast { inner, to, via } if cast_preserves_origin(to, via.as_deref()) => {
            is_zero(inner)
        }
        _ => literal_int(expr) == Some(0),
    }
}

fn is_field_of(value: &Val, token: &Val) -> bool {
    match value {
        Val::Field(base, _) => base.as_ref() == token,
        _ => false,
    }
}

fn pattern_is_catch_all(pattern: &super::pattern::HirPattern) -> bool {
    use super::pattern::HirPatternKind;
    match &pattern.kind {
        HirPatternKind::Wildcard
        | HirPatternKind::Binding(_)
        | HirPatternKind::TypedBinding(..) => true,
        HirPatternKind::Multi(patterns) => patterns.iter().any(pattern_is_catch_all),
        _ => false,
    }
}

fn bind_patterns(state: &mut State, patterns: &[super::pattern::HirPattern], tokens: &Origins) {
    use super::pattern::HirPatternKind;
    for pattern in patterns {
        match &pattern.kind {
            HirPatternKind::Binding(_) | HirPatternKind::TypedBinding(_, _) => {
                state.env.insert(
                    HirValueKey::PatternBinding {
                        pattern: pattern.id,
                        binding: 0,
                    },
                    tokens.clone(),
                );
            }
            HirPatternKind::Multi(patterns) => bind_patterns(state, patterns, tokens),
            _ => {}
        }
    }
}

fn collect_program_facts(program: &HirProgram) -> (BTreeSet<String>, BTreeSet<u32>, BTreeSet<u32>) {
    let lambda_ids = collect_lambda_ids(program);
    let mut fields = BTreeSet::new();
    let mut sites = BTreeSet::new();
    for callable in &program.callables {
        walk_stmts(&callable.body.statements, &mut |expr| {
            if lambda_ids.contains(&expr.id.0) {
                return;
            }
            match &expr.kind {
                HirExprKind::Call { callee, args, .. }
                    if (callee == "Malloc#" || callee == "Alloc#")
                        && !args.is_empty()
                        && args.len() <= 2 =>
                {
                    sites.insert(expr.id.0);
                }
                HirExprKind::Index(_, index) => {
                    if let Some(index) = literal_int(index) {
                        fields.insert(format!("index:{index}"));
                    }
                }
                HirExprKind::Field { name, .. } => {
                    fields.insert(format!("field:{name}"));
                }
                _ => {}
            }
        });
    }
    (fields, sites, lambda_ids)
}

fn collect_lambda_ids(program: &HirProgram) -> BTreeSet<u32> {
    let mut ids = BTreeSet::new();
    for callable in &program.callables {
        walk_stmts(&callable.body.statements, &mut |expr| {
            if let HirExprKind::Lambda { body, .. } = &expr.kind {
                collect_expr_ids(body, &mut ids);
            }
        });
    }
    ids
}

fn collect_expr_ids(expr: &HirExpr, ids: &mut BTreeSet<u32>) {
    walk_expr_pub(expr, &mut |inner| {
        ids.insert(inner.id.0);
    });
}

/// Derive the explicit-free plan for every allocation site in the final HIR.
pub(crate) fn analyze(program: &HirProgram, facts: &HirFactLayer) -> AllocationLifetimePlan {
    let diag = std::env::var_os("BRIEV_DIAG_ALLOC_LIFETIME").is_some();
    let (all_fields, all_sites, lambda_ids) = collect_program_facts(program);
    if diag {
        eprintln!(
            "[alloc-lifetime] callables={} sites={} fields={}",
            program.callables.len(),
            all_sites.len(),
            all_fields.len()
        );
    }
    if all_sites.is_empty() {
        return AllocationLifetimePlan::default();
    }
    let scope = AnalysisScope {
        all_fields: &all_fields,
        facts,
        lambda_ids: &lambda_ids,
        diag,
    };
    let plan = solve_lifetimes(&program.callables, &scope, !diag).unwrap_or_default();
    if diag {
        eprintln!(
            "[alloc-lifetime] proven {} / {} sites",
            plan.explicit_free_sites.len(),
            all_sites.len()
        );
    }
    plan
}

struct AnalysisScope<'a> {
    all_fields: &'a BTreeSet<String>,
    facts: &'a HirFactLayer,
    lambda_ids: &'a BTreeSet<u32>,
    diag: bool,
}

#[derive(Default)]
struct CallableEvidence {
    dependencies: BTreeSet<DefId>,
    sites: BTreeSet<u32>,
    inconclusive: bool,
}

// 2026-12-27: each transfer observes immutable HIR and facts plus exactly
// the summaries looked up by Analyzer::call. Publish changes after a whole
// wave so recursive callers see the same inputs as a synchronous full sweep.
// Disabling reuse restores full sweeps for the differential oracle.
fn solve_lifetimes(
    callables: &[HirCallable],
    scope: &AnalysisScope<'_>,
    reuse: bool,
) -> Option<AllocationLifetimePlan> {
    let mut summaries: SummaryMap = callables
        .iter()
        .map(|callable| {
            let params = vec![ParamSummary::top(scope.all_fields); callable.params.len()];
            (callable.id, params)
        })
        .collect();
    let mut evidence: Vec<_> = callables
        .iter()
        .map(|_| CallableEvidence::default())
        .collect();
    let mut readers = SummaryReaders::default();
    let mut pending = (0..callables.len()).collect::<BTreeSet<_>>();
    for _ in 0..64 {
        let updates = summary_round(
            pending.iter().map(|&index| (index, &callables[index])),
            &summaries,
            scope,
            &mut evidence,
            reuse.then_some(&mut readers),
        );
        if updates.is_empty() {
            return Some(finish_plan(callables, evidence, scope.diag));
        }
        let changed = publish_wave(&mut summaries, updates);
        if reuse {
            pending = readers.affected(&changed);
        }
    }
    if scope.diag {
        eprintln!("[alloc-lifetime] summary fixed point did not converge");
    }
    None
}

type SummaryUpdates = Vec<(DefId, Option<Vec<ParamSummary>>)>;

fn summary_round<'a>(
    pending: impl Iterator<Item = (usize, &'a HirCallable)>,
    summaries: &SummaryMap,
    scope: &AnalysisScope<'_>,
    evidence: &mut [CallableEvidence],
    mut readers: Option<&mut SummaryReaders>,
) -> SummaryUpdates {
    let mut updates = Vec::new();
    for (index, callable) in pending {
        let result = &mut evidence[index];
        let old = std::mem::take(&mut result.dependencies);
        let next = analyze_summary(callable, summaries, scope, result);
        if let Some(readers) = readers.as_deref_mut() {
            readers.replace(index, &old, &result.dependencies);
        }
        if summaries.get(&callable.id) != next.as_ref() {
            updates.push((callable.id, next));
        }
    }
    updates
}

/// Reader indices belong to this immutable callable slice only. Refresh
/// edges even when the summary is unchanged or a lookup failed.
#[derive(Default)]
struct SummaryReaders(BTreeMap<DefId, BTreeSet<usize>>);

impl SummaryReaders {
    fn replace(&mut self, index: usize, old: &BTreeSet<DefId>, new: &BTreeSet<DefId>) {
        for dep in old.difference(new) {
            if let Some(readers) = self.0.get_mut(dep) {
                readers.remove(&index);
            }
        }
        for dep in new.difference(old) {
            self.0.entry(*dep).or_default().insert(index);
        }
    }

    fn affected(&self, changed: &BTreeSet<DefId>) -> BTreeSet<usize> {
        changed
            .iter()
            .filter_map(|id| self.0.get(id))
            .flatten()
            .copied()
            .collect()
    }
}

fn publish_wave(summaries: &mut SummaryMap, updates: SummaryUpdates) -> BTreeSet<DefId> {
    let mut changed = BTreeSet::new();
    for (id, value) in updates {
        changed.insert(id);
        if let Some(params) = value {
            summaries.insert(id, params);
        } else {
            summaries.remove(&id);
        }
    }
    changed
}

fn analyze_summary(
    callable: &HirCallable,
    summaries: &SummaryMap,
    scope: &AnalysisScope<'_>,
    result: &mut CallableEvidence,
) -> Option<Vec<ParamSummary>> {
    let mut analyzer = Analyzer::new(
        summaries,
        scope.all_fields,
        scope.facts,
        callable.params.len(),
    );
    analyzer.analyze_callable(callable);
    result.dependencies = analyzer.dependencies;
    result.inconclusive = analyzer.outcome.inconclusive;
    result.sites.clear();
    if result.inconclusive {
        if scope.diag {
            eprintln!(
                "[alloc-lifetime] summary inconclusive for {}",
                callable.name
            );
        }
        return None;
    }
    if !analyzer.outcome.visited_sites.is_empty() {
        result.sites = collect_proven_sites(&callable.body.statements, &analyzer.outcome, scope);
    }
    Some(analyzer.outcome.summaries())
}

fn finish_plan(
    callables: &[HirCallable],
    evidence: Vec<CallableEvidence>,
    diag: bool,
) -> AllocationLifetimePlan {
    let mut plan = AllocationLifetimePlan::default();
    for (callable, result) in callables.iter().zip(evidence) {
        if diag {
            report_callable(callable, &result);
        }
        plan.explicit_free_sites.extend(result.sites);
    }
    plan
}

fn report_callable(callable: &HirCallable, result: &CallableEvidence) {
    if result.inconclusive {
        eprintln!(
            "[alloc-lifetime] final analysis inconclusive for {}",
            callable.name
        );
    }
    for site in &result.sites {
        eprintln!("[alloc-lifetime] proven site {site} in {}", callable.name);
    }
}

fn collect_proven_sites(
    statements: &[HirStmt],
    outcome: &Outcome,
    scope: &AnalysisScope<'_>,
) -> BTreeSet<u32> {
    let mut sites = BTreeSet::new();
    walk_stmts(statements, &mut |expr| {
        if scope.lambda_ids.contains(&expr.id.0) {
            return;
        }
        if let Some(site) =
            proven_site(expr, &outcome.failed).filter(|site| outcome.visited_sites.contains(site))
        {
            sites.insert(site);
        }
    });
    sites
}

fn proven_site(expr: &HirExpr, failed: &BTreeSet<Val>) -> Option<u32> {
    let HirExprKind::Call { callee, args, .. } = &expr.kind else {
        return None;
    };
    let allocation =
        (callee == "Malloc#" || callee == "Alloc#") && !args.is_empty() && args.len() <= 2;
    (allocation && !failed.contains(&Val::Alloc(expr.id.0))).then_some(expr.id.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::lower_program;

    fn parse(src: &str) -> Vec<crate::ast::TopLevel> {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        parser.parse_program().expect("parse")
    }

    fn plan(src: &str) -> AllocationLifetimePlan {
        let program = lower_program(&parse(src));
        let facts = super::super::build_fact_layer(&program, Default::default());
        let (fields, _, lambda_ids) = collect_program_facts(&program);
        let scope = AnalysisScope {
            all_fields: &fields,
            facts: &facts,
            lambda_ids: &lambda_ids,
            diag: false,
        };
        let expected = solve_lifetimes(&program.callables, &scope, false);
        assert_eq!(solve_lifetimes(&program.callables, &scope, true), expected);
        let actual = analyze(&program, &facts);
        assert_eq!(actual, expected.expect("full sweep must converge"));
        actual
    }

    fn sites(src: &str) -> Vec<u32> {
        let program = lower_program(&parse(src));
        let (_, mut sites, _) = collect_program_facts(&program);
        assert!(!sites.is_empty());
        sites.into_iter().collect()
    }

    #[test]
    fn changed_summary_retracts_transitive_free_but_preserves_local_free() {
        let src = "defn maybe(p: Ptr, flag: Bool) -> Void {
                       when flag { Free#(p); };
                       term;
                   };
                   defn forward(p: Ptr, flag: Bool) -> Void { maybe(p, flag); term; };
                   defn run(flag: Bool) -> Void {
                       let p: Ptr = Malloc#(16);
                       forward(p, flag);
                       let q: Ptr = Malloc#(32);
                       Free#(q);
                       term;
                   };";
        let ids = sites(src);
        assert_eq!(ids.len(), 2);
        let result = plan(src);
        assert_eq!(result, AllocationLifetimePlan::from_sites([ids[1]]));
    }

    #[test]
    fn missing_callee_summary_is_still_a_dependency() {
        let src = "defn release(p: Ptr) -> Void { Free#(p); term; };
                   defn run() -> Void { let q: Ptr = Malloc#(16); release(q); term; };";
        let program = lower_program(&parse(src));
        let facts = super::super::build_fact_layer(&program, Default::default());
        let (fields, _, _) = collect_program_facts(&program);
        let summaries = SummaryMap::new();
        let mut analyzer = Analyzer::new(&summaries, &fields, &facts, 0);
        analyzer.analyze_callable(&program.callables[1]);
        assert_eq!(
            analyzer.dependencies,
            BTreeSet::from([program.callables[0].id])
        );
        assert_eq!(plan(src).len(), 1);
    }

    #[test]
    fn unconditional_free_is_proven() {
        let src = "defn run() -> Void {\n\
                   let p: Ptr = Malloc#(16);\n\
                   Free#(p);\n\
                   term;\n\
                   };\n";
        let sites = sites(src);
        let plan = plan(src);
        assert_eq!(plan.len(), 1);
        assert!(plan.explicit_free_sites.contains(&sites[0]), "{plan:?}");
    }

    #[test]
    fn conditional_skip_keeps_the_record() {
        let src = "defn run(flag: Bool) -> Void {\n\
                   let p: Ptr = Malloc#(16);\n\
                   when flag { Free#(p); };\n\
                   term;\n\
                   };\n";
        assert!(plan(src).explicit_free_sites.is_empty());
    }

    #[test]
    fn escaping_store_keeps_the_record() {
        let src = "let slot: Int = 0;\n\
                   defn run() -> Void {\n\
                   let p: Ptr = Malloc#(16);\n\
                   slot = p as Int;\n\
                   Free#(p);\n\
                   term;\n\
                   };\n";
        assert!(plan(src).explicit_free_sites.is_empty());
    }

    #[test]
    fn callee_reclamation_propagates() {
        let src = "defn release(p: Ptr) -> Void {\n\
                   Free#(p);\n\
                   term;\n\
                   };\n\
                   defn run() -> Void {\n\
                   let p: Ptr = Malloc#(16);\n\
                   release(p);\n\
                   term;\n\
                   };\n";
        assert_eq!(plan(src).len(), 1);
    }

    #[test]
    fn a_callee_that_may_skip_free_does_not_propagate() {
        let src = "defn maybe(p: Ptr, flag: Bool) -> Void {\n\
                   when flag { Free#(p); };\n\
                   term;\n\
                   };\n\
                   defn run(flag: Bool) -> Void {\n\
                   let p: Ptr = Malloc#(16);\n\
                   maybe(p, flag);\n\
                   term;\n\
                   };\n";
        assert!(plan(src).explicit_free_sites.is_empty());
    }

    #[test]
    fn null_alternative_does_not_discharge_a_live_object() {
        let src = "defn run(flag: Bool) -> Void {
            let a: Ptr = Malloc#(16);
            let selected: Ptr = match flag { true => a, _ => 0 as Ptr, };
            when selected == 0 as Ptr { term; };
            Free#(selected);
            term;
        };";
        assert_eq!(sites(src).len(), 1);
        assert!(plan(src).sites().is_empty());
    }

    #[test]
    fn negated_null_guards_preserve_only_the_correct_branch() {
        for (condition, expected) in [
            ("p != 0 as Ptr", 1),
            ("!(p == 0 as Ptr)", 1),
            ("!!(0 as Ptr != p)", 1),
            ("!(p != 0 as Ptr)", 0),
            ("!(0 as Ptr == p) && flag", 0),
        ] {
            let src = format!(
                "defn run(flag: Bool) -> Void {{
                let p: Ptr = Malloc#(16);
                when {condition} {{ Free#(p); }};
                term;
            }};"
            );
            assert_eq!(sites(&src).len(), 1);
            assert_eq!(plan(&src).len(), expected, "{condition}");
        }
    }

    #[test]
    fn independent_optional_allocations_keep_their_proofs() {
        let count = 64;
        let params = (0..count)
            .map(|i| format!("v{i}: Bool"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut src = format!("defn run({params}) -> Void {{");
        for i in 0..count {
            src.push_str(&format!(
                "let p{i}: Ptr = 0 as Ptr; when v{i} {{ p{i} = Malloc#(16); }};"
            ));
        }
        for i in 0..count {
            src.push_str(&format!("Free#(p{i});"));
        }
        src.push_str("term; };");
        assert_eq!(plan(&src).len(), count);
    }

    #[test]
    fn loop_can_discharge_each_instance_before_reentry() {
        let src = "defn run(n: Int) -> Void {
            foreach i in 0..n { let p: Ptr = Malloc#(16); Free#(p); };
            term;
        };";
        assert_eq!(plan(src).len(), 1);
    }

    #[test]
    fn shadowed_binding_does_not_replace_the_outer_origin() {
        let src = "defn run() -> Void {
            let p: Ptr = Malloc#(16);
            { let p: Ptr = 0 as Ptr; Free#(p); };
            Free#(p);
            term;
        };";
        assert_eq!(plan(src).len(), 1);
    }

    #[test]
    fn missing_assignment_identity_cannot_leave_a_stale_free_proof() {
        let src = "defn run() -> Void {
            let p: Ptr = Malloc#(16);
            p = 0 as Ptr;
            Free#(p);
            term;
        };";
        let program = lower_program(&parse(src));
        let mut facts = super::super::build_fact_layer(&program, Default::default());
        let target = program.callables[0]
            .body
            .statements
            .iter()
            .find_map(|stmt| {
                if let HirStmtKind::Assign(target, _) = &stmt.kind {
                    Some(target.id)
                } else {
                    None
                }
            })
            .expect("assignment");
        assert!(
            facts
                .value_versions
                .expression_uses
                .remove(&target)
                .is_some()
        );
        assert_eq!(sites(src).len(), 1);
        assert!(analyze(&program, &facts).sites().is_empty());
    }

    #[test]
    fn exhausted_callable_does_not_supply_an_optimistic_summary() {
        let src = "defn release(p: Ptr) -> Void { Free#(p); term; };";
        let program = lower_program(&parse(src));
        let facts = super::super::build_fact_layer(&program, Default::default());
        let summaries = SummaryMap::new();
        let fields = BTreeSet::new();
        let mut analyzer = Analyzer::new(&summaries, &fields, &facts, 1);
        analyzer.transfers_left = 1;
        analyzer.analyze_callable(&program.callables[0]);
        assert!(analyzer.outcome.inconclusive);
        assert!(!analyzer.outcome.summaries()[0].self_reclaimed);
    }

    #[test]
    fn field_chain_is_reclaimed_through_recursive_callee() {
        let src = "defn release(node: Ptr<Int>, walked: Int) -> Int {\n\
                   when (node as Int) == 0 { term walked; };\n\
                   let next: Ptr<Int> = node[1] as Ptr<Int>;\n\
                   let value: Int = node[0];\n\
                   Free#(node as Ptr<Bit<8>>);\n\
                   term release(next, walked + value);\n\
                   };\n\
                   defn build(count: Int, head: Ptr<Int>) -> Int {\n\
                   when count <= 0 { let walked: Int = release(head, 0); term walked; };\n\
                   let node: Ptr<Int> = Malloc#(16) as Ptr<Int>;\n\
                   node[0] = count;\n\
                   node[1] = head as Int;\n\
                   term build(count - 1, node);\n\
                   };\n\
                   defn run() -> Int { let p: Ptr<Int> = Malloc#(16) as Ptr<Int>; p[1] = 0 as Int; term build(1, p); };\n";
        let plan = plan(src);
        assert!(
            plan.len() >= 1,
            "expected explicit-free linked-list node sites: {plan:?}"
        );
    }

    #[test]
    fn narrowed_index_does_not_release_the_uncast_slot() {
        let src = "defn run() -> Void {
            let owner: Ptr<Int> = Malloc#(4096) as Ptr<Int>;
            let child: Ptr = Malloc#(16);
            owner[256] = child as Int;
            owner[0] = 0;
            let p: Ptr = owner[256 as UInt8] as Ptr;
            Free#(p);
            Free#(owner as Ptr);
            term;
        };";
        let ids = sites(src);
        assert_eq!(ids.len(), 2);
        assert_eq!(plan(&src.replace("256 as UInt8", "256")).len(), 2);
        assert_eq!(plan(src), AllocationLifetimePlan::from_sites([ids[0]]));
        let store = src
            .replace("owner[256] =", "owner[256 as UInt8] =")
            .replace("owner[256 as UInt8] as", "owner[256] as");
        assert!(plan(&store).sites().is_empty());
    }

    #[test]
    fn derived_addresses_can_escape_but_cannot_discharge_a_free() {
        let src = "let sink: Int = 0;
            defn work() -> Void {
                let p: Ptr = Malloc#(16);
                sink = 0;
                Free#(p);
                term;
            };";
        assert_eq!(plan(src).len(), 1);
        for value in [
            "1 + (p as Int)",
            "-(p as Int)",
            "PtrSub#(p, 1) as Int",
            "PtrAdd#(p, 1) as Int",
        ] {
            let published = src.replace("sink = 0", &format!("sink = {value}"));
            assert!(plan(&published).sites().is_empty(), "{value}");
        }
        for write in [
            "AtomicStoreN#(0, p as Int, 8)",
            "VolatileStore#(0, p as Int, 8)",
            "AtomicXchg#(0, p as Int)",
        ] {
            assert!(
                plan(&src.replace("sink = 0", write)).sites().is_empty(),
                "{write}"
            );
        }
        let comparison = src.replace("sink = 0", "sink = ((p as Int) != 0) as Int");
        assert_eq!(plan(&comparison).len(), 1);
        let offset = src.replace("Free#(p)", "Free#(PtrAdd#(p, 1))");
        assert!(plan(&offset).sites().is_empty());
    }

    #[test]
    fn dynamic_publication_retains_possible_children() {
        let src = "let sink: Int = 0;
        defn run(i: Int) -> Void {
            let owner: Ptr<Int> = Malloc#(16) as Ptr<Int>;
            let child: Ptr = Malloc#(16);
            owner[0] = child as Int;
            owner[1] = 0;
            sink = owner[i];
            Free#(child);
            Free#(owner as Ptr);
            term;
        };";
        let ids = sites(src);
        assert_eq!(ids.len(), 2);
        for read in [
            "Load#(PtrAdd#(owner as Ptr, i), 8)",
            "VolatileLoad#(owner as Ptr, 8)",
            "AtomicLoad#(owner as Ptr)",
            "AtomicLoadN#(owner as Ptr, 8)",
        ] {
            let loaded = src.replace("owner[i]", read);
            assert_eq!(
                plan(&loaded),
                AllocationLifetimePlan::from_sites([ids[0]]),
                "{read}"
            );
        }
        assert_eq!(plan(&src.replace("owner[i]", "owner[1]")).len(), 2);
        assert_eq!(plan(src), AllocationLifetimePlan::from_sites([ids[0]]));
    }

    #[test]
    fn readers_follow_current_dependencies_including_self_edges() {
        let mut readers = SummaryReaders::default();
        let a = BTreeSet::from([DefId(0)]);
        let b = BTreeSet::from([DefId(1)]);
        readers.replace(0, &BTreeSet::new(), &a);
        readers.replace(1, &BTreeSet::new(), &a);
        assert_eq!(readers.affected(&a), BTreeSet::from([0, 1]));
        readers.replace(1, &a, &b);
        assert_eq!(readers.affected(&a), BTreeSet::from([0]));
        assert_eq!(readers.affected(&b), BTreeSet::from([1]));
    }

    #[test]
    fn truncated_address_is_not_a_null_witness() {
        let src = "defn run() -> Void {
            let p: Ptr = Malloc#(16);
            when ((p as Int) as UInt8) == 0 { term; };
            Free#(p);
            term;
        };";
        assert_eq!(
            plan(&src.replace("(p as Int) as UInt8", "p as Int")).len(),
            1
        );
        assert_eq!(plan(src).len(), 0);
    }
}
