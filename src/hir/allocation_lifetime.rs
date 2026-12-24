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
use super::ids::NodeId;
use super::program::{HirCallable, HirProgram};
use super::stmt::{HirStmt, HirStmtKind, StorageKind};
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

#[derive(Clone, Default, PartialEq, Eq)]
struct State {
    env: BTreeMap<String, BTreeSet<Val>>,
    live: BTreeSet<Val>,
    nulled: BTreeSet<Val>,
    heap: BTreeMap<Val, BTreeMap<String, BTreeSet<Val>>>,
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

type SummaryMap = BTreeMap<String, Vec<ParamSummary>>;

struct Outcome {
    params: usize,
    all_fields: BTreeSet<String>,
    any_terminal: bool,
    self_ok: Vec<bool>,
    direct: Vec<BTreeSet<String>>,
    recursive: Vec<BTreeSet<String>>,
    failed: BTreeSet<Val>,
    inconclusive: bool,
}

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
                self_reclaimed: self.self_ok[index],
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

fn join_states(states: Vec<State>, all_fields: &BTreeSet<String>) -> State {
    if states.is_empty() {
        return State::default();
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
    joined.direct_covered = join_coverage(&states, all_fields, false);
    joined.recursive_covered = join_coverage(&states, all_fields, true);
    joined
}

fn merge_state(joined: &mut State, state: &State) {
    for (name, tokens) in &state.env {
        joined
            .env
            .entry(name.clone())
            .or_default()
            .extend(tokens.iter().cloned());
    }
    joined.live.extend(state.live.iter().cloned());
    joined.escaped.extend(state.escaped.iter().cloned());
    for (token, fields) in &state.heap {
        merge_heap(joined, token, fields);
    }
}

fn merge_heap(joined: &mut State, token: &Val, fields: &BTreeMap<String, BTreeSet<Val>>) {
    let target = joined.heap.entry(token.clone()).or_default();
    for (field, contents) in fields {
        target
            .entry(field.clone())
            .or_default()
            .extend(contents.iter().cloned());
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
    globals: &'a BTreeSet<String>,
    outcome: Outcome,
}

impl<'a> Analyzer<'a> {
    fn new(
        summaries: &'a SummaryMap,
        all_fields: &'a BTreeSet<String>,
        globals: &'a BTreeSet<String>,
        params: usize,
    ) -> Self {
        Self {
            summaries,
            all_fields,
            globals,
            outcome: Outcome::new(params, all_fields.clone()),
        }
    }

    fn analyze_callable(
        &mut self,
        callable: &HirCallable,
    ) -> (Vec<ParamSummary>, BTreeSet<Val>, bool) {
        let mut state = State::default();
        for (index, param) in callable.params.iter().enumerate() {
            let token = Val::Param(index);
            state
                .env
                .insert(param.name.clone(), BTreeSet::from([token.clone()]));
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
        (
            self.outcome.summaries(),
            self.outcome.failed.clone(),
            self.outcome.inconclusive,
        )
    }

    fn stmts(
        &mut self,
        states: Vec<State>,
        statements: &[HirStmt],
        breaks: &mut Vec<State>,
    ) -> Vec<State> {
        let mut current = states;
        for statement in statements {
            if current.is_empty() {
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
            HirStmtKind::Let { name, expr, .. } => {
                Some(self.step_let(state, name, expr.as_ref(), breaks))
            }
            HirStmtKind::Assign(target, value) => Some(
                self.assign(state, target, value, breaks)
                    .into_iter()
                    .collect(),
            ),
            HirStmtKind::ArrowAssign { target, value, .. } => {
                Some(self.step_arrow_assign(state, target.as_ref(), value, breaks))
            }
            HirStmtKind::LetInsert { name, expr, .. } => {
                let result = self.expr(&mut state, expr, breaks);
                if !result.continues {
                    return Some(Vec::new());
                }
                state.env.insert(name.clone(), result.tokens);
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
        name: &str,
        expr: Option<&HirExpr>,
        breaks: &mut Vec<State>,
    ) -> Vec<State> {
        let Some(expr) = expr else {
            state.env.insert(name.to_string(), BTreeSet::new());
            return vec![state];
        };
        let result = self.expr(&mut state, expr, breaks);
        if !result.continues {
            return Vec::new();
        }
        state.env.insert(name.to_string(), result.tokens);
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
            self.escape_all(&mut state, &rhs.tokens);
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
            HirStmtKind::Block(body)
            | HirStmtKind::SyncBlock(body)
            | HirStmtKind::Mutex(body)
            | HirStmtKind::Defer(body) => Some(self.stmts(vec![state], body, breaks)),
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
        out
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
            HirStmtKind::TempTransfer { expr, releases, .. } => {
                Some(self.step_temp_transfer(state, expr, releases, breaks))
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
        }
        self.outcome.terminal(state);
    }

    fn step_temp_transfer(
        &mut self,
        mut state: State,
        expr: &HirExpr,
        releases: &[(StorageKind, String)],
        breaks: &mut Vec<State>,
    ) -> Vec<State> {
        let result = self.expr(&mut state, expr, breaks);
        if !result.continues {
            return Vec::new();
        }
        for (_, name) in releases {
            self.reclaim_named(&mut state, name);
        }
        self.outcome.terminal(&state);
        Vec::new()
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
            HirStmtKind::FreeHint(name) => Some(self.step_free_hint(state, name)),
            HirStmtKind::KeepHint(name) => Some(self.step_keep_hint(state, name)),
            HirStmtKind::ReleaseOwned { storage, name } => {
                Some(self.step_release_owned(state, *storage, name))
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

    fn step_free_hint(&mut self, mut state: State, name: &str) -> Vec<State> {
        self.reclaim_named(&mut state, name);
        vec![state]
    }

    fn step_keep_hint(&mut self, mut state: State, name: &str) -> Vec<State> {
        let tokens = state.env.get(name).cloned().unwrap_or_default();
        for token in tokens {
            self.escape_reachable(&mut state, &token);
        }
        vec![state]
    }

    fn step_release_owned(
        &mut self,
        mut state: State,
        storage: StorageKind,
        name: &str,
    ) -> Vec<State> {
        let tokens = state.env.get(name).cloned().unwrap_or_default();
        for token in tokens {
            match storage {
                StorageKind::Str => self.reclaim(&mut state, &token),
                StorageKind::Coll => self.escape_reachable(&mut state, &token),
            }
        }
        vec![state]
    }

    fn reclaim_named(&self, state: &mut State, name: &str) {
        let tokens = state.env.get(name).cloned().unwrap_or_default();
        for token in tokens {
            self.reclaim(state, &token);
        }
    }

    fn foreach(&mut self, state: State, body: &[HirStmt]) -> Vec<State> {
        let entry = state;
        let mut current = vec![entry.clone()];
        let mut converged = false;
        for _ in 0..64 {
            let mut iter_breaks = Vec::new();
            let body_out = self.stmts(current.clone(), body, &mut iter_breaks);
            let mut joined_inputs = Vec::with_capacity(1 + body_out.len() + iter_breaks.len());
            joined_inputs.push(entry.clone());
            joined_inputs.extend(body_out);
            joined_inputs.extend(iter_breaks);
            let joined = self.join(joined_inputs).unwrap_or_else(State::default);
            if current.len() == 1 && current[0] == joined {
                converged = true;
                current = vec![joined];
                break;
            }
            current = vec![joined];
        }
        if !converged {
            self.outcome.inconclusive = true;
        }
        current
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

    fn assign_rhs(&mut self, mut state: State, lvalue: LValue, tokens: BTreeSet<Val>) -> State {
        match lvalue {
            LValue::Local(name) => {
                state.env.insert(name, tokens);
                state
            }
            LValue::External => {
                self.escape_all(&mut state, &tokens);
                state
            }
            LValue::Memory { bases, field } => {
                let Some(field) = field else {
                    self.escape_all(&mut state, &tokens);
                    return state;
                };
                if bases.is_empty() || bases.iter().any(|base| !matches!(base, Val::Alloc(_))) {
                    self.escape_all(&mut state, &tokens);
                    for base in bases {
                        if let Val::Alloc(_) = base {
                            state
                                .heap
                                .entry(base)
                                .or_default()
                                .entry(field.clone())
                                .or_default()
                                .extend(tokens.iter().cloned());
                        }
                    }
                    return state;
                }
                for base in bases {
                    state
                        .heap
                        .entry(base)
                        .or_default()
                        .entry(field.clone())
                        .or_default()
                        .extend(tokens.iter().cloned());
                }
                state
            }
        }
    }

    fn lvalue(
        &mut self,
        state: &mut State,
        expr: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> Option<LValue> {
        match &expr.kind {
            HirExprKind::Identifier(name) => Some(if state.env.contains_key(name) {
                LValue::Local(name.clone())
            } else {
                LValue::External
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
        let (then_null, else_null) = null_test_tokens(&state, condition);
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
            K::Identifier(name) => {
                ExprResult::continues(state.env.get(name).cloned().unwrap_or_default())
            }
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
            K::Cast { inner, .. } | K::Consume(inner) => self.expr(state, inner, breaks),
            K::Binary { left, right, .. } | K::Within(left, right) => {
                self.eval_pair(state, left, right, breaks)
            }
            K::Unary { inner, .. }
            | K::Field {
                receiver: inner, ..
            }
            | K::IsType { inner, .. }
            | K::Deref(inner)
            | K::AddrOf(inner)
            | K::Await(inner) => self.eval_discard(state, inner, breaks),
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

    fn eval_pair(
        &mut self,
        state: &mut State,
        left: &HirExpr,
        right: &HirExpr,
        breaks: &mut Vec<State>,
    ) -> ExprResult {
        if !self.expr(state, left, breaks).continues {
            return ExprResult::diverge();
        }
        if !self.expr(state, right, breaks).continues {
            return ExprResult::diverge();
        }
        ExprResult::continue_empty()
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
        let Some(index) = literal_int(index) else {
            return ExprResult::continue_empty();
        };
        ExprResult::continues(load_index_tokens(state, base.tokens, index))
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
        self.escape_all(state, &result.tokens);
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
            tokens.extend(result.tokens);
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
        let (mut states, tokens, covered) = self.match_expr_arms(state, arms, &scr.tokens, breaks);
        if !covered {
            states.push(state.clone());
        }
        let Some(joined) = self.join(states) else {
            return ExprResult::diverge();
        };
        *state = joined;
        ExprResult::continues(tokens)
    }

    fn match_expr_arms(
        &mut self,
        state: &State,
        arms: &[super::expr::HirMatchArm],
        scrutinee_tokens: &BTreeSet<Val>,
        breaks: &mut Vec<State>,
    ) -> (Vec<State>, BTreeSet<Val>, bool) {
        let mut states = Vec::new();
        let mut tokens = BTreeSet::new();
        let mut covered = false;
        for arm in arms {
            covered |= pattern_is_catch_all(&arm.pattern);
            let mut arm_state = state.clone();
            if let Some(guard) = &arm.guard {
                if !self.expr(&mut arm_state, guard, breaks).continues {
                    continue;
                }
            }
            bind_patterns(
                &mut arm_state,
                std::slice::from_ref(&arm.pattern),
                scrutinee_tokens,
            );
            let result = self.expr(&mut arm_state, &arm.body, breaks);
            if result.continues {
                tokens.extend(result.tokens);
                states.push(arm_state);
            }
        }
        (states, tokens, covered)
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
        let (then_null, else_null) = null_test_tokens(state, condition);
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
        self.finish_if(
            state,
            vec![(then_state, then_result), (else_state, else_result)],
        )
    }

    fn finish_if(&self, state: &mut State, branches: Vec<(State, ExprResult)>) -> ExprResult {
        let mut states = Vec::new();
        let mut tokens = BTreeSet::new();
        for (branch_state, result) in branches {
            if result.continues {
                tokens.extend(result.tokens);
                states.push(branch_state);
            }
        }
        let Some(joined) = self.join(states) else {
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
        let mut result_states = Vec::new();
        let mut tokens = BTreeSet::new();
        for mut prefix_state in prefix_states {
            let result = self.expr(&mut prefix_state, expr, breaks);
            if result.continues {
                tokens.extend(result.tokens);
                result_states.push(prefix_state);
            }
        }
        let Some(joined) = self.join(result_states) else {
            return ExprResult::diverge();
        };
        *state = joined;
        ExprResult::continues(tokens)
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
        if let Some(summary) = self.summaries.get(callee) {
            return self.call_summary(state, summary, &arg_tokens);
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
    ) -> Option<Vec<BTreeSet<Val>>> {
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

    fn call_free(&self, state: &mut State, arg_tokens: &[BTreeSet<Val>]) -> ExprResult {
        if let Some(first) = arg_tokens.first() {
            for token in first {
                self.reclaim(state, token);
            }
        }
        ExprResult::continue_empty()
    }

    fn call_allocation(&mut self, state: &mut State, site: NodeId, arity: usize) -> ExprResult {
        if arity == 0 || arity > 2 {
            self.outcome.inconclusive = true;
            return ExprResult::continue_empty();
        }
        let token = Val::Alloc(site.0);
        state.live.insert(token.clone());
        ExprResult::continues(BTreeSet::from([token]))
    }

    fn call_summary(
        &mut self,
        state: &mut State,
        summary: &[ParamSummary],
        arg_tokens: &[BTreeSet<Val>],
    ) -> ExprResult {
        for (index, tokens) in arg_tokens.iter().enumerate() {
            match summary.get(index) {
                Some(param) if param.self_reclaimed => {
                    self.apply_summary_tokens(state, tokens, param)
                }
                _ => self.escape_all(state, tokens),
            }
        }
        ExprResult::continue_empty()
    }

    fn apply_summary_tokens(
        &self,
        state: &mut State,
        tokens: &BTreeSet<Val>,
        param: &ParamSummary,
    ) {
        for token in tokens {
            self.apply_summary(state, token, param);
        }
    }

    fn call_intrinsic(
        &self,
        state: &mut State,
        callee: &str,
        arg_tokens: &[BTreeSet<Val>],
    ) -> ExprResult {
        if matches!(
            callee,
            "Store#"
                | "Copy#"
                | "Keep#"
                | "SysCall#"
                | "AtomicStore#"
                | "AtomicXchg#"
                | "AtomicCas#"
        ) {
            self.escape_token_sets(state, arg_tokens);
        }
        ExprResult::continue_empty()
    }

    fn escape_token_sets(&self, state: &mut State, arg_tokens: &[BTreeSet<Val>]) {
        for tokens in arg_tokens {
            self.escape_all(state, tokens);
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
            .map(|children| children.iter().cloned().collect())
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
    Local(String),
    External,
    Memory {
        bases: BTreeSet<Val>,
        field: Option<String>,
    },
}

struct FieldCoverage<'a> {
    state: &'a mut State,
    recursive: bool,
    visited: BTreeSet<(Val, String)>,
}

struct ExprResult {
    tokens: BTreeSet<Val>,
    continues: bool,
}

impl ExprResult {
    fn continue_empty() -> Self {
        Self {
            tokens: BTreeSet::new(),
            continues: true,
        }
    }

    fn continues(tokens: BTreeSet<Val>) -> Self {
        Self {
            tokens,
            continues: true,
        }
    }

    fn diverge() -> Self {
        Self {
            tokens: BTreeSet::new(),
            continues: false,
        }
    }
}

fn push_heap_children(pending: &mut Vec<Val>, fields: &BTreeMap<String, BTreeSet<Val>>) {
    for children in fields.values() {
        pending.extend(children.iter().cloned());
    }
}

fn load_index_tokens(state: &State, bases: BTreeSet<Val>, index: i64) -> BTreeSet<Val> {
    let field = format!("index:{index}");
    let mut loaded = BTreeSet::new();
    for base in bases {
        if let Some(children) = state.heap.get(&base).and_then(|fields| fields.get(&field)) {
            loaded.extend(children.iter().cloned());
        }
        loaded.insert(Val::field(base, field.clone()));
    }
    loaded
}

fn literal_int(expr: &HirExpr) -> Option<i64> {
    match &expr.kind {
        HirExprKind::Literal(HirLiteral::Int(value)) => Some(*value),
        HirExprKind::Cast { inner, .. } => literal_int(inner),
        _ => None,
    }
}

fn is_zero(expr: &HirExpr) -> bool {
    literal_int(expr) == Some(0)
}

fn transparent_aliases(state: &State, expr: &HirExpr) -> BTreeSet<Val> {
    match &expr.kind {
        HirExprKind::Identifier(name) => state.env.get(name).cloned().unwrap_or_default(),
        HirExprKind::Cast { inner, .. } | HirExprKind::Consume(inner) => {
            transparent_aliases(state, inner)
        }
        _ => BTreeSet::new(),
    }
}

fn null_test_tokens(state: &State, condition: &HirExpr) -> (BTreeSet<Val>, BTreeSet<Val>) {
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
    let tokens = transparent_aliases(state, operand);
    if is_eq {
        (tokens, BTreeSet::new())
    } else {
        (BTreeSet::new(), tokens)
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

fn bind_patterns(
    state: &mut State,
    patterns: &[super::pattern::HirPattern],
    tokens: &BTreeSet<Val>,
) {
    use super::pattern::HirPatternKind;
    for pattern in patterns {
        match &pattern.kind {
            HirPatternKind::Binding(name) | HirPatternKind::TypedBinding(name, _) => {
                state.env.insert(name.clone(), tokens.clone());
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

fn unique_callables(program: &HirProgram) -> BTreeMap<String, &HirCallable> {
    let mut counts = BTreeMap::new();
    for callable in &program.callables {
        *counts.entry(callable.name.clone()).or_insert(0usize) += 1;
    }
    program
        .callables
        .iter()
        .filter(|callable| counts.get(&callable.name) == Some(&1))
        .map(|callable| (callable.name.clone(), callable))
        .collect()
}

/// Derive the explicit-free plan for every allocation site in the final HIR.
pub fn analyze(program: &HirProgram) -> AllocationLifetimePlan {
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
    let globals = collect_globals(program);
    let unique = unique_callables(program);
    let Some(summaries) = compute_summaries(&unique, &all_fields, &globals, diag) else {
        return AllocationLifetimePlan::default();
    };
    let scope = AnalysisScope {
        summaries: &summaries,
        all_fields: &all_fields,
        globals: &globals,
        lambda_ids: &lambda_ids,
        diag,
    };
    let plan = collect_explicit_free_sites(program, &scope).unwrap_or_default();
    if diag {
        eprintln!(
            "[alloc-lifetime] proven {} / {} sites",
            plan.explicit_free_sites.len(),
            all_sites.len()
        );
    }
    plan
}

fn collect_globals(program: &HirProgram) -> BTreeSet<String> {
    program
        .globals
        .iter()
        .flat_map(|global| std::iter::once(global.name.clone()).chain(global.names.iter().cloned()))
        .chain(program.constants.iter().cloned())
        .collect()
}

fn compute_summaries(
    unique: &BTreeMap<String, &HirCallable>,
    all_fields: &BTreeSet<String>,
    globals: &BTreeSet<String>,
    diag: bool,
) -> Option<SummaryMap> {
    let mut summaries: SummaryMap = unique
        .iter()
        .map(|(name, callable)| {
            let params = vec![ParamSummary::top(all_fields); callable.params.len()];
            (name.clone(), params)
        })
        .collect();
    for _ in 0..64 {
        let next = summary_round(unique, &summaries, all_fields, globals, diag)?;
        if next == summaries {
            return Some(summaries);
        }
        summaries = next;
    }
    if diag {
        eprintln!("[alloc-lifetime] summary fixed point did not converge");
    }
    None
}

fn summary_round(
    unique: &BTreeMap<String, &HirCallable>,
    previous: &SummaryMap,
    all_fields: &BTreeSet<String>,
    globals: &BTreeSet<String>,
    diag: bool,
) -> Option<SummaryMap> {
    let mut next = SummaryMap::new();
    for (name, callable) in unique {
        let mut analyzer = Analyzer::new(previous, all_fields, globals, callable.params.len());
        let (summary, _, inconclusive) = analyzer.analyze_callable(callable);
        if inconclusive {
            if diag {
                eprintln!("[alloc-lifetime] summary inconclusive for {name}");
            }
            return None;
        }
        next.insert(name.clone(), summary);
    }
    Some(next)
}

struct AnalysisScope<'a> {
    summaries: &'a SummaryMap,
    all_fields: &'a BTreeSet<String>,
    globals: &'a BTreeSet<String>,
    lambda_ids: &'a BTreeSet<u32>,
    diag: bool,
}

fn collect_explicit_free_sites(
    program: &HirProgram,
    scope: &AnalysisScope<'_>,
) -> Option<AllocationLifetimePlan> {
    let mut explicit_free_sites = BTreeSet::new();
    for callable in &program.callables {
        let sites = callable_explicit_free_sites(callable, scope)?;
        explicit_free_sites.extend(sites);
    }
    Some(AllocationLifetimePlan {
        explicit_free_sites,
    })
}

fn callable_explicit_free_sites(
    callable: &HirCallable,
    scope: &AnalysisScope<'_>,
) -> Option<BTreeSet<u32>> {
    let mut analyzer = Analyzer::new(
        scope.summaries,
        scope.all_fields,
        scope.globals,
        callable.params.len(),
    );
    let (_, failed, inconclusive) = analyzer.analyze_callable(callable);
    if inconclusive {
        if scope.diag {
            eprintln!(
                "[alloc-lifetime] final analysis inconclusive for {}",
                callable.name
            );
        }
        return None;
    }
    Some(collect_proven_sites(
        &callable.body.statements,
        &failed,
        scope.lambda_ids,
        scope.diag,
        &callable.name,
    ))
}

fn collect_proven_sites(
    statements: &[HirStmt],
    failed: &BTreeSet<Val>,
    lambda_ids: &BTreeSet<u32>,
    diag: bool,
    callable: &str,
) -> BTreeSet<u32> {
    let mut sites = BTreeSet::new();
    walk_stmts(statements, &mut |expr| {
        if lambda_ids.contains(&expr.id.0) {
            return;
        }
        if let Some(site) = proven_site(expr, failed) {
            sites.insert(site);
            if diag {
                eprintln!("[alloc-lifetime] proven site {site} in {callable}");
            }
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
        analyze(&program)
    }

    fn sites(src: &str) -> Vec<u32> {
        let program = lower_program(&parse(src));
        let (_, mut sites, _) = collect_program_facts(&program);
        assert!(!sites.is_empty());
        sites.into_iter().collect()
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
}
