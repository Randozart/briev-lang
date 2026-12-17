// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Sound write-disjointness proofs for counted GPU kernels.
//!
//! A counted kernel executes work item `i` for `0 <= i < N`. For every pair
//! of state-array store sites `(s, t)`, disjointness requires:
//!
//!   for all i in D_s, j in D_t: i != j => index_s(i) != index_t(j)
//!
//! where `D_s` is the active work-item domain restricted by the path guards
//! and preconditions that dominate site `s`. This module resolves immutable
//! body-local bindings, derives arithmetic-progression domains from guards,
//! evaluates indices as affine forms, and solves the pairwise equality
//! obligation exactly over the admitted fragment. Anything outside that
//! fragment is rejected conservatively (never accepted without proof).

use crate::ast::{BinaryOpKind, Expr, Statement, UnaryOpKind};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Linear {
    work: i128,
    foreign: BTreeMap<String, i128>,
    loops: BTreeMap<String, i128>,
    constant: i128,
}

impl Linear {
    fn constant(value: i128) -> Self {
        Self {
            work: 0,
            foreign: BTreeMap::new(),
            loops: BTreeMap::new(),
            constant: value,
        }
    }

    fn as_constant(&self) -> Option<i128> {
        (self.work == 0 && self.foreign.is_empty() && self.loops.is_empty())
            .then_some(self.constant)
    }

    fn add(&self, other: &Self) -> Option<Self> {
        let mut foreign = self.foreign.clone();
        for (name, coefficient) in &other.foreign {
            let next = foreign
                .get(name)
                .copied()
                .unwrap_or(0)
                .checked_add(*coefficient)?;
            if next == 0 {
                foreign.remove(name);
            } else {
                foreign.insert(name.clone(), next);
            }
        }
        let mut loops = self.loops.clone();
        for (name, coefficient) in &other.loops {
            let next = loops
                .get(name)
                .copied()
                .unwrap_or(0)
                .checked_add(*coefficient)?;
            if next == 0 {
                loops.remove(name);
            } else {
                loops.insert(name.clone(), next);
            }
        }
        Some(Self {
            work: self.work.checked_add(other.work)?,
            foreign,
            loops,
            constant: self.constant.checked_add(other.constant)?,
        })
    }

    fn sub(&self, other: &Self) -> Option<Self> {
        self.add(&other.scale(-1)?)
    }

    fn scale(&self, factor: i128) -> Option<Self> {
        let mut foreign = BTreeMap::new();
        for (name, coefficient) in &self.foreign {
            let next = coefficient.checked_mul(factor)?;
            if next != 0 {
                foreign.insert(name.clone(), next);
            }
        }
        let mut loops = BTreeMap::new();
        for (name, coefficient) in &self.loops {
            let next = coefficient.checked_mul(factor)?;
            if next != 0 {
                loops.insert(name.clone(), next);
            }
        }
        Some(Self {
            work: self.work.checked_mul(factor)?,
            foreign,
            loops,
            constant: self.constant.checked_mul(factor)?,
        })
    }

    fn foreign_difference(&self, other: &Self) -> bool {
        let mut names: Vec<&String> = self.foreign.keys().chain(other.foreign.keys()).collect();
        names.sort();
        names.dedup();
        names.into_iter().any(|name| {
            self.foreign.get(name).copied().unwrap_or(0)
                != other.foreign.get(name).copied().unwrap_or(0)
        })
    }
}

#[derive(Clone, Debug)]
enum Constraint {
    Fixed(i128),
    Mod { modulus: i128, residue: i128 },
}

#[derive(Clone, Debug)]
struct Domain {
    stride: i128,
    offset: i128,
    q_min: i128,
    q_max: Option<i128>,
    max_item: Option<i128>,
    empty: bool,
}

impl Domain {
    fn new(bound: Option<u64>) -> Self {
        let max_item = bound.map(|n| n as i128 - 1);
        let mut domain = Self {
            stride: 1,
            offset: 0,
            q_min: 0,
            q_max: None,
            max_item,
            empty: false,
        };
        domain.refresh_bounds();
        domain
    }

    fn refresh_bounds(&mut self) {
        if self.empty {
            return;
        }
        if self.stride == 0 {
            let valid = self.offset >= 0 && self.max_item.map_or(true, |max| self.offset <= max);
            self.empty = !valid;
            self.q_min = 0;
            self.q_max = Some(0);
            return;
        }
        self.q_min = ceil_div(-self.offset, self.stride);
        self.q_max = self
            .max_item
            .map(|max| floor_div(max - self.offset, self.stride));
        self.empty = self.q_max.is_some_and(|max| max < self.q_min);
    }

    fn apply(&mut self, constraint: &Constraint) {
        if self.empty {
            return;
        }
        match constraint {
            Constraint::Fixed(value) => {
                self.stride = 0;
                self.offset = *value;
                self.refresh_bounds();
            }
            Constraint::Mod { modulus, residue } => self.apply_mod(*modulus, *residue),
        }
    }

    fn apply_mod(&mut self, modulus: i128, residue: i128) {
        if modulus <= 0 {
            return;
        }
        let residue = residue.rem_euclid(modulus);
        if self.stride == 0 {
            if (self.offset - residue).rem_euclid(modulus) != 0 {
                self.empty = true;
            }
            return;
        }
        let a = self.stride;
        let g = gcd(a, modulus);
        let diff = residue - self.offset;
        if diff.rem_euclid(g) != 0 {
            self.empty = true;
            return;
        }
        let reduced_mod = modulus / g;
        if reduced_mod == 1 {
            return;
        }
        let Some(inverse) = mod_inverse((a / g).rem_euclid(reduced_mod), reduced_mod) else {
            return;
        };
        let rhs = (diff / g).rem_euclid(reduced_mod);
        let Some(q0) = rhs.checked_mul(inverse).map(|v| v.rem_euclid(reduced_mod)) else {
            return;
        };
        let Some(next_stride) = a.checked_mul(reduced_mod) else {
            return;
        };
        let Some(next_offset) = a.checked_mul(q0).and_then(|v| v.checked_add(self.offset)) else {
            return;
        };
        self.stride = next_stride;
        self.offset = next_offset;
        self.refresh_bounds();
    }

    fn item_at(&self, q: i128) -> Option<i128> {
        self.stride.checked_mul(q)?.checked_add(self.offset)
    }

    fn single_item(&self) -> Option<i128> {
        if self.empty {
            return None;
        }
        if self.stride == 0 {
            return Some(self.offset);
        }
        (self.q_max == Some(self.q_min))
            .then(|| self.item_at(self.q_min))
            .flatten()
    }

    fn has_distinct_pair_with(&self, other: &Self) -> bool {
        if self.empty || other.empty {
            return false;
        }
        match (self.single_item(), other.single_item()) {
            (Some(a), Some(b)) => a != b,
            _ => true,
        }
    }
}

#[derive(Clone, Debug)]
struct RawSite {
    array: String,
    index: Expr,
    guards: Vec<Expr>,
    source: String,
    opaque: HashSet<String>,
    loop_bounds: HashMap<String, (i128, i128)>,
}

#[derive(Clone, Debug)]
struct Site {
    array: String,
    linear: Linear,
    domain: Domain,
    source: String,
    loop_bounds: HashMap<String, (i128, i128)>,
}

#[derive(Clone, Debug, Default)]
struct FoldedConsts {
    values: HashMap<String, i128>,
}

impl FoldedConsts {
    fn build(consts: &HashMap<String, Expr>) -> Self {
        let mut names: Vec<&String> = consts.keys().collect();
        names.sort();
        let mut values = HashMap::new();
        for name in names {
            let mut visiting = HashSet::new();
            if let Some(value) = const_eval(&consts[name], consts, &mut visiting, 0) {
                values.insert(name.clone(), value);
            }
        }
        Self { values }
    }

    fn get(&self, name: &str) -> Option<i128> {
        self.values.get(name).copied()
    }
}

pub(crate) struct WriteProofRequest<'a> {
    pub body: &'a [Statement],
    pub work_var: &'a str,
    pub bound: Option<u64>,
    pub consts: &'a HashMap<String, Expr>,
    pub state_arrays: &'a HashSet<String>,
    pub precondition: Option<&'a Expr>,
}

struct ProofCtx<'a> {
    work_var: &'a str,
    bound: Option<u64>,
    consts: &'a FoldedConsts,
}

impl ProofCtx<'_> {
    fn site(
        &self,
        raw: RawSite,
        base_constraints: &[Constraint],
        reasons: &mut Vec<String>,
    ) -> Option<Site> {
        let domain = self.domain(&raw.guards, base_constraints);
        if domain.empty {
            return None;
        }
        let eval_ctx = EvalCtx {
            domain: &domain,
            work_var: self.work_var,
            consts: self.consts,
            opaque: &raw.opaque,
            loop_bounds: &raw.loop_bounds,
        };
        let Some(linear) = eval_index(&raw.index, &eval_ctx, 0) else {
            reasons.push(format!(
                "cross-work-item array write: '{}[{}]' index must be linear in work-item id '{}', or proven injective over its guarded active domain",
                raw.array, raw.source, self.work_var
            ));
            return None;
        };
        Some(Site {
            array: raw.array,
            linear,
            domain,
            source: raw.source,
            loop_bounds: raw.loop_bounds,
        })
    }

    fn domain(&self, guards: &[Expr], base_constraints: &[Constraint]) -> Domain {
        let mut domain = Domain::new(self.bound);
        apply_constraints(&mut domain, base_constraints);
        apply_guards(&mut domain, guards, self.work_var, self.consts);
        domain
    }
}

fn apply_constraints(domain: &mut Domain, constraints: &[Constraint]) {
    for constraint in constraints {
        domain.apply(constraint);
    }
}

fn apply_guards(domain: &mut Domain, guards: &[Expr], work_var: &str, consts: &FoldedConsts) {
    for guard in guards {
        let constraints = guard_constraints(guard, work_var, consts);
        apply_constraints(domain, &constraints);
    }
}

/// Prove that every pair of state-array stores in a counted kernel is
/// non-aliasing across distinct work items. Returns source-oriented reasons
/// when an obligation cannot be discharged.
pub(crate) fn prove_write_disjointness(request: WriteProofRequest<'_>) -> Vec<String> {
    let folded = FoldedConsts::build(request.consts);
    let base_constraints = request
        .precondition
        .map(|pre| guard_constraints(pre, request.work_var, &folded))
        .unwrap_or_default();
    let raw_sites = collect_all_sites(
        request.body,
        request.work_var,
        request.state_arrays,
        &folded,
    );
    if raw_sites.is_empty() {
        return Vec::new();
    }

    let proof = ProofCtx {
        work_var: request.work_var,
        bound: request.bound,
        consts: &folded,
    };
    let mut reasons = Vec::new();
    let mut sites = Vec::new();
    for raw in raw_sites {
        if let Some(site) = proof.site(raw, &base_constraints, &mut reasons) {
            sites.push(site);
        }
    }
    for (array, indices) in group_by_array(&sites) {
        if let Some(reason) = first_array_conflict(&array, &indices, &sites) {
            reasons.push(reason);
        }
    }
    reasons
}

fn group_by_array(sites: &[Site]) -> BTreeMap<String, Vec<usize>> {
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (index, site) in sites.iter().enumerate() {
        groups.entry(site.array.clone()).or_default().push(index);
    }
    groups
}

fn first_array_conflict(array: &str, indices: &[usize], sites: &[Site]) -> Option<String> {
    indices.iter().enumerate().find_map(|(position, &left)| {
        first_conflict_with_left(array, left, &indices[position..], sites)
    })
}

fn first_conflict_with_left(
    array: &str,
    left: usize,
    rights: &[usize],
    sites: &[Site],
) -> Option<String> {
    rights
        .iter()
        .find_map(|&right| conflict_reason(array, &sites[left], &sites[right], left == right))
}

fn conflict_reason(array: &str, a: &Site, b: &Site, same_site: bool) -> Option<String> {
    match collision_exists(a, b) {
        Some(false) => None,
        Some(true) if same_site => Some(format!(
            "cross-work-item array write: '{array}[{}]' is not provably injective over active work-item ids",
            a.source
        )),
        Some(true) => Some(format!(
            "cross-work-item array write: '{array}[{}]' and '{array}[{}]' can alias across work items",
            a.source, b.source
        )),
        None => Some(format!(
            "cross-work-item array write: '{array}[{}]' and '{array}[{}]' cannot be proven disjoint across work items",
            a.source, b.source
        )),
    }
}

/// Decide whether two sites can touch the same cell for distinct work items.
/// `Some(false)` means proven disjoint; `None` means outside the admitted
/// fragment and must be rejected conservatively.
fn collision_exists(a: &Site, b: &Site) -> Option<bool> {
    if a.linear.foreign_difference(&b.linear) {
        return None;
    }
    let (a_lo, a_hi) = loop_interval(a)?;
    let (b_lo, b_hi) = loop_interval(b)?;
    let base_constant = b.linear.constant.checked_sub(a.linear.constant)?;
    let rhs_lo = base_constant.checked_add(b_lo.checked_sub(a_hi)?)?;
    let rhs_hi = base_constant.checked_add(b_hi.checked_sub(a_lo)?)?;
    if rhs_lo != 0 || rhs_hi != 0 {
        if a.linear.work != b.linear.work {
            return None;
        }
        return collision_with_rhs_range(a, b, rhs_lo, rhs_hi);
    }
    // A zero-width rhs means every loop term is fixed and
    // `base_constant + b_loop - a_loop` is exactly zero. The remaining
    // equality is therefore `a.work*q = b.work*t`; passing base_constant
    // here would reintroduce offsets already cancelled by the loop terms.
    collision_exists_exact(a, b, 0)
}

fn loop_interval(site: &Site) -> Option<(i128, i128)> {
    let mut lower = 0i128;
    let mut upper = 0i128;
    for (name, coefficient) in &site.linear.loops {
        let (lo, hi) = *site.loop_bounds.get(name)?;
        let first = coefficient.checked_mul(lo)?;
        let second = coefficient.checked_mul(hi)?;
        lower = lower.checked_add(first.min(second))?;
        upper = upper.checked_add(first.max(second))?;
    }
    Some((lower, upper))
}

fn collision_with_rhs_range(a: &Site, b: &Site, rhs_lo: i128, rhs_hi: i128) -> Option<bool> {
    if rhs_lo > rhs_hi {
        return None;
    }
    let weight = a.linear.work;
    if weight == 0 {
        return (rhs_lo > 0 || rhs_hi < 0).then_some(false);
    }
    if a.domain.stride <= 0
        || a.domain.stride != b.domain.stride
        || a.domain.offset != b.domain.offset
    {
        return None;
    }
    let (weight_lo, weight_hi) = weight_shift_range(weight, rhs_lo, rhs_hi)?;
    let (s_min, s_max) = domain_shift_range(a, b, weight_lo, weight_hi)?;
    if s_min > s_max {
        return Some(false);
    }
    Some(s_min <= -1 || s_max >= 1)
}

fn weight_shift_range(weight: i128, rhs_lo: i128, rhs_hi: i128) -> Option<(i128, i128)> {
    if weight > 0 {
        return Some((ceil_div(rhs_lo, weight), floor_div(rhs_hi, weight)));
    }
    let magnitude = weight.checked_neg()?;
    let hi = rhs_hi.checked_neg()?;
    let lo = rhs_lo.checked_neg()?;
    Some((ceil_div(hi, magnitude), floor_div(lo, magnitude)))
}

fn domain_shift_range(
    a: &Site,
    b: &Site,
    weight_lo: i128,
    weight_hi: i128,
) -> Option<(i128, i128)> {
    let domain_min = match b.domain.q_max {
        Some(max) => Some(a.domain.q_min.checked_sub(max)?),
        None => None,
    };
    let domain_max = match a.domain.q_max {
        Some(max) => Some(max.checked_sub(b.domain.q_min)?),
        None => None,
    };
    let s_min = domain_min.map_or(weight_lo, |old| old.max(weight_lo));
    let s_max = domain_max.map_or(weight_hi, |old| old.min(weight_hi));
    Some((s_min, s_max))
}

fn collision_exists_exact(a: &Site, b: &Site, constant: i128) -> Option<bool> {
    let coeff_q = a.linear.work;
    let coeff_t = b.linear.work.checked_neg()?;
    if coeff_q == 0 && coeff_t == 0 {
        return Some(constant == 0 && a.domain.has_distinct_pair_with(&b.domain));
    }
    if coeff_q == 0 {
        return solve_fixed_one_side(coeff_t, constant, &b.domain, &a.domain);
    }
    if coeff_t == 0 {
        return solve_fixed_one_side(coeff_q, constant, &a.domain, &b.domain);
    }
    solve_two_sided_collision(a, b, coeff_q, coeff_t, constant)
}

fn solve_two_sided_collision(
    a: &Site,
    b: &Site,
    coeff_q: i128,
    coeff_t: i128,
    constant: i128,
) -> Option<bool> {
    let g = gcd(coeff_q.checked_abs()?, coeff_t.checked_abs()?);
    if constant.rem_euclid(g) != 0 {
        return Some(false);
    }
    let solution = diophantine_solution(coeff_q, coeff_t, constant, g)?;
    let mut k = KRange::default();
    if !k.constrain(solution.q0, solution.dq, a.domain.q_min, a.domain.q_max) {
        return Some(false);
    }
    if !k.constrain(solution.t0, solution.dt, b.domain.q_min, b.domain.q_max) {
        return Some(false);
    }
    solve_k_collision(a, b, &solution, k)
}

struct DiophantineSolution {
    q0: i128,
    t0: i128,
    dq: i128,
    dt: i128,
}

fn diophantine_solution(
    coeff_q: i128,
    coeff_t: i128,
    constant: i128,
    g: i128,
) -> Option<DiophantineSolution> {
    let (_, x, y) = extended_gcd(coeff_q.checked_abs()?, coeff_t.checked_abs()?);
    let x = if coeff_q < 0 { x.checked_neg()? } else { x };
    let y = if coeff_t < 0 { y.checked_neg()? } else { y };
    let scaled = constant.checked_div(g)?;
    Some(DiophantineSolution {
        q0: x.checked_mul(scaled)?,
        t0: y.checked_mul(scaled)?,
        dq: coeff_t.checked_div(g)?,
        dt: coeff_q.checked_neg()?.checked_div(g)?,
    })
}

#[derive(Default)]
struct KRange {
    min: Option<i128>,
    max: Option<i128>,
}

impl KRange {
    fn constrain(&mut self, base: i128, step: i128, lower: i128, upper: Option<i128>) -> bool {
        if step == 0 {
            return base >= lower && upper.map_or(true, |max| base <= max);
        }
        if step > 0 {
            self.constrain_positive(base, step, lower, upper);
        } else {
            self.constrain_negative(base, step, lower, upper);
        }
        !self.is_empty()
    }

    fn constrain_positive(&mut self, base: i128, step: i128, lower: i128, upper: Option<i128>) {
        let lo = ceil_div(lower - base, step);
        update_lower(&mut self.min, lo);
        if let Some(max) = upper {
            update_upper(&mut self.max, floor_div(max - base, step));
        }
    }

    fn constrain_negative(&mut self, base: i128, step: i128, lower: i128, upper: Option<i128>) {
        let magnitude = -step;
        update_upper(&mut self.max, floor_div(base - lower, magnitude));
        if let Some(max) = upper {
            update_lower(&mut self.min, ceil_div(base - max, magnitude));
        }
    }

    fn is_empty(&self) -> bool {
        matches!((self.min, self.max), (Some(lo), Some(hi)) if lo > hi)
    }
}

fn solve_k_collision(
    a: &Site,
    b: &Site,
    solution: &DiophantineSolution,
    k: KRange,
) -> Option<bool> {
    let q = |k_value: i128| solution.q0.checked_add(solution.dq.checked_mul(k_value)?);
    let t = |k_value: i128| solution.t0.checked_add(solution.dt.checked_mul(k_value)?);
    let item_diff = |k_value: i128| -> Option<i128> {
        let q = q(k_value)?;
        let t = t(k_value)?;
        let left = a.domain.item_at(q)?;
        let right = b.domain.item_at(t)?;
        left.checked_sub(right)
    };
    if let (Some(lo), Some(hi)) = (k.min, k.max) {
        if lo == hi {
            return Some(item_diff(lo)? != 0);
        }
    }
    let base = item_diff(0)?;
    let dq_item = a.domain.stride.checked_mul(solution.dq)?;
    let dt_item = b.domain.stride.checked_mul(solution.dt)?;
    let slope = dq_item.checked_sub(dt_item)?;
    if slope != 0 {
        return Some(true);
    }
    Some(base != 0)
}

fn solve_fixed_one_side(
    coefficient: i128,
    constant: i128,
    variable: &Domain,
    fixed: &Domain,
) -> Option<bool> {
    if constant.rem_euclid(coefficient) != 0 {
        return Some(false);
    }
    let value = constant / coefficient;
    if value < variable.q_min || variable.q_max.is_some_and(|max| value > max) {
        return Some(false);
    }
    let item = variable.item_at(value)?;
    let fixed_item = fixed.single_item()?;
    Some(item != fixed_item)
}

fn update_lower(bound: &mut Option<i128>, value: i128) {
    *bound = Some(bound.map_or(value, |old| old.max(value)));
}

fn update_upper(bound: &mut Option<i128>, value: i128) {
    *bound = Some(bound.map_or(value, |old| old.min(value)));
}

#[derive(Clone, Default)]
struct CollectState {
    env: HashMap<String, Expr>,
    opaque: HashSet<String>,
    loop_bounds: HashMap<String, (i128, i128)>,
    path: Vec<Expr>,
}

struct CollectCtx<'a> {
    work_var: &'a str,
    state_arrays: &'a HashSet<String>,
    consts: &'a FoldedConsts,
    sites: Vec<RawSite>,
}

fn collect_all_sites(
    body: &[Statement],
    work_var: &str,
    state_arrays: &HashSet<String>,
    consts: &FoldedConsts,
) -> Vec<RawSite> {
    let mut ctx = CollectCtx {
        work_var,
        state_arrays,
        consts,
        sites: Vec::new(),
    };
    let mut state = CollectState::default();
    ctx.collect_body(body, &mut state);
    ctx.sites
}

impl CollectCtx<'_> {
    fn collect_body(&mut self, body: &[Statement], state: &mut CollectState) {
        for statement in body {
            self.collect_statement(statement, state);
        }
    }

    fn collect_statement(&mut self, statement: &Statement, state: &mut CollectState) {
        match statement {
            Statement::Let { name, expr, .. } => self.collect_let(name, expr.as_ref(), state),
            Statement::Assign(lhs, _) => self.collect_assignment(lhs, state),
            Statement::Guarded(condition, nested) => self.collect_guarded(condition, nested, state),
            Statement::Block(nested) => self.collect_block(nested, state),
            Statement::Foreach {
                item, list, body, ..
            } => self.collect_foreach(item, list, body, state),
            _ => {}
        }
    }

    fn collect_let(&mut self, name: &str, expr: Option<&Expr>, state: &mut CollectState) {
        if let Some(expr) = expr {
            let resolved = substitute_locals(expr, &state.env, 0);
            state.env.insert(name.to_string(), resolved);
            state.opaque.remove(name);
            return;
        }
        state.env.remove(name);
        state.opaque.insert(name.to_string());
    }

    fn collect_guarded(
        &mut self,
        condition: &Expr,
        nested: &[Statement],
        state: &mut CollectState,
    ) {
        let condition = substitute_locals(condition, &state.env, 0);
        let mut inner = state.clone();
        inner.path.push(condition);
        self.collect_body(nested, &mut inner);
        invalidate_assigned(nested, self.work_var, state);
    }

    fn collect_block(&mut self, nested: &[Statement], state: &mut CollectState) {
        let mut inner = state.clone();
        self.collect_body(nested, &mut inner);
        invalidate_assigned(nested, self.work_var, state);
    }

    fn collect_foreach(
        &mut self,
        item: &str,
        list: &Expr,
        body: &[Statement],
        state: &mut CollectState,
    ) {
        let Some(mut inner) = foreach_state(item, list, state, self.consts) else {
            return;
        };
        self.collect_body(body, &mut inner);
        invalidate_assigned(body, self.work_var, state);
    }

    fn collect_assignment(&mut self, lhs: &Expr, state: &mut CollectState) {
        match lhs {
            Expr::Identifier(name) if name != self.work_var => {
                state.env.remove(name);
                state.opaque.insert(name.clone());
            }
            Expr::Index(array, index) => self.collect_index_assignment(array, index, state),
            _ => {}
        }
    }

    fn collect_index_assignment(&mut self, array: &Expr, index: &Expr, state: &CollectState) {
        let Expr::Identifier(array_name) = array else {
            return;
        };
        if !self.state_arrays.contains(array_name) {
            return;
        }
        self.sites.push(RawSite {
            array: array_name.clone(),
            index: substitute_locals(index, &state.env, 0),
            guards: state.path.clone(),
            source: index.to_string(),
            opaque: state.opaque.clone(),
            loop_bounds: state.loop_bounds.clone(),
        });
    }
}

fn foreach_state(
    item: &str,
    list: &Expr,
    state: &CollectState,
    consts: &FoldedConsts,
) -> Option<CollectState> {
    let mut inner = state.clone();
    if let Expr::Range {
        start,
        end,
        inclusive,
    } = list
    {
        let start = substitute_locals(start, &state.env, 0);
        let end = substitute_locals(end, &state.env, 0);
        if let (Some(lo), Some(end_value)) =
            (const_value(&start, consts), const_value(&end, consts))
        {
            let hi = if *inclusive { end_value } else { end_value - 1 };
            if lo > hi {
                return None;
            }
            inner.loop_bounds.insert(item.to_string(), (lo, hi));
            return Some(inner);
        }
    }
    inner.opaque.insert(item.to_string());
    inner.loop_bounds.remove(item);
    Some(inner)
}

fn invalidate_assigned(body: &[Statement], work_var: &str, state: &mut CollectState) {
    let mut names = HashSet::new();
    gather_assigned_names(body, work_var, &mut names);
    for name in names {
        if state.env.contains_key(&name) || state.opaque.contains(&name) {
            state.env.remove(&name);
            state.opaque.insert(name);
        }
    }
}

fn gather_assigned_names(body: &[Statement], work_var: &str, names: &mut HashSet<String>) {
    for statement in body {
        match statement {
            Statement::Assign(Expr::Identifier(name), _) if name != work_var => {
                names.insert(name.clone());
            }
            Statement::Guarded(_, nested) | Statement::Block(nested) => {
                gather_assigned_names(nested, work_var, names);
            }
            Statement::Foreach { body, .. } => gather_assigned_names(body, work_var, names),
            _ => {}
        }
    }
}

fn substitute_locals(expr: &Expr, env: &HashMap<String, Expr>, depth: usize) -> Expr {
    if depth > 64 {
        return expr.clone();
    }
    match expr {
        Expr::Identifier(name) => env.get(name).cloned().unwrap_or_else(|| expr.clone()),
        Expr::BinaryOp(op, left, right) => Expr::BinaryOp(
            *op,
            Box::new(substitute_locals(left, env, depth + 1)),
            Box::new(substitute_locals(right, env, depth + 1)),
        ),
        Expr::UnaryOp(op, inner) => {
            Expr::UnaryOp(*op, Box::new(substitute_locals(inner, env, depth + 1)))
        }
        Expr::Index(array, index) => Expr::Index(
            Box::new(substitute_locals(array, env, depth + 1)),
            Box::new(substitute_locals(index, env, depth + 1)),
        ),
        Expr::Field(receiver, name) => Expr::Field(
            Box::new(substitute_locals(receiver, env, depth + 1)),
            name.clone(),
        ),
        Expr::Call(name, args, analysis_id) => Expr::Call(
            name.clone(),
            args.iter()
                .map(|arg| substitute_locals(arg, env, depth + 1))
                .collect(),
            *analysis_id,
        ),
        Expr::Cast(inner, ty) => Expr::Cast(
            Box::new(substitute_locals(inner, env, depth + 1)),
            ty.clone(),
        ),
        Expr::Tuple(items) => Expr::Tuple(
            items
                .iter()
                .map(|item| substitute_locals(item, env, depth + 1))
                .collect(),
        ),
        Expr::List(items) => Expr::List(
            items
                .iter()
                .map(|item| substitute_locals(item, env, depth + 1))
                .collect(),
        ),
        Expr::If(condition, then_branch, else_branch) => Expr::If(
            Box::new(substitute_locals(condition, env, depth + 1)),
            Box::new(substitute_locals(then_branch, env, depth + 1)),
            else_branch
                .as_ref()
                .map(|branch| Box::new(substitute_locals(branch, env, depth + 1))),
        ),
        _ => expr.clone(),
    }
}

fn guard_constraints(expr: &Expr, work_var: &str, consts: &FoldedConsts) -> Vec<Constraint> {
    match expr {
        Expr::BinaryOp(BinaryOpKind::And, left, right) => {
            let mut out = guard_constraints(left, work_var, consts);
            out.extend(guard_constraints(right, work_var, consts));
            out
        }
        Expr::BinaryOp(BinaryOpKind::Eq, left, right) => {
            if let Some(value) = const_value(right, consts) {
                return equality_constraint(left, value, work_var, consts)
                    .into_iter()
                    .collect();
            }
            if let Some(value) = const_value(left, consts) {
                return equality_constraint(right, value, work_var, consts)
                    .into_iter()
                    .collect();
            }
            Vec::new()
        }
        _ => Vec::new(),
    }
}

fn equality_constraint(
    expr: &Expr,
    value: i128,
    work_var: &str,
    consts: &FoldedConsts,
) -> Option<Constraint> {
    if matches!(expr, Expr::Identifier(name) if name == work_var) {
        return Some(Constraint::Fixed(value));
    }
    if let Expr::BinaryOp(BinaryOpKind::BitAnd, left, right) = expr {
        if matches!(left.as_ref(), Expr::Identifier(name) if name == work_var) {
            return mask_constraint(const_value(right, consts)?, value);
        }
        if matches!(right.as_ref(), Expr::Identifier(name) if name == work_var) {
            return mask_constraint(const_value(left, consts)?, value);
        }
    }
    if let Expr::BinaryOp(BinaryOpKind::Mod, left, right) = expr {
        if matches!(left.as_ref(), Expr::Identifier(name) if name == work_var) {
            let modulus = const_value(right, consts)?;
            if modulus > 0 {
                return Some(Constraint::Mod {
                    modulus,
                    residue: value.rem_euclid(modulus),
                });
            }
        }
    }
    None
}

fn mask_constraint(mask: i128, value: i128) -> Option<Constraint> {
    if mask < 0 || value < 0 || value > mask {
        return None;
    }
    let modulus = mask.checked_add(1)?;
    if modulus <= 0 || modulus & (modulus - 1) != 0 {
        return None;
    }
    Some(Constraint::Mod {
        modulus,
        residue: value,
    })
}

struct EvalCtx<'a> {
    domain: &'a Domain,
    work_var: &'a str,
    consts: &'a FoldedConsts,
    opaque: &'a HashSet<String>,
    loop_bounds: &'a HashMap<String, (i128, i128)>,
}

fn eval_index(expr: &Expr, ctx: &EvalCtx<'_>, depth: usize) -> Option<Linear> {
    if depth > 64 {
        return None;
    }
    match expr {
        Expr::Decimal(value) => Some(Linear::constant(*value as i128)),
        Expr::Char(value) => Some(Linear::constant(*value as i128)),
        Expr::TaggedLiteral(value, _) => Some(Linear::constant(*value as i128)),
        Expr::Identifier(name) => eval_identifier(name, ctx),
        Expr::UnaryOp(UnaryOpKind::Neg, inner) => eval_index(inner, ctx, depth + 1)?.scale(-1),
        Expr::BinaryOp(op, left, right) => eval_binary_expr(*op, left, right, ctx, depth + 1),
        _ => None,
    }
}

fn eval_identifier(name: &str, ctx: &EvalCtx<'_>) -> Option<Linear> {
    if name == ctx.work_var {
        return Some(Linear {
            work: ctx.domain.stride,
            foreign: BTreeMap::new(),
            loops: BTreeMap::new(),
            constant: ctx.domain.offset,
        });
    }
    if ctx.loop_bounds.contains_key(name) {
        let mut loops = BTreeMap::new();
        loops.insert(name.to_string(), 1);
        return Some(Linear {
            work: 0,
            foreign: BTreeMap::new(),
            loops,
            constant: 0,
        });
    }
    if ctx.opaque.contains(name) {
        return None;
    }
    if let Some(value) = ctx.consts.get(name) {
        return Some(Linear::constant(value));
    }
    let mut foreign = BTreeMap::new();
    foreign.insert(name.to_string(), 1);
    Some(Linear {
        work: 0,
        foreign,
        loops: BTreeMap::new(),
        constant: 0,
    })
}

fn eval_binary_expr(
    op: BinaryOpKind,
    left: &Expr,
    right: &Expr,
    ctx: &EvalCtx<'_>,
    depth: usize,
) -> Option<Linear> {
    let left = eval_index(left, ctx, depth)?;
    let right = eval_index(right, ctx, depth)?;
    eval_binary(op, &left, &right)
}

fn eval_binary(op: BinaryOpKind, left: &Linear, right: &Linear) -> Option<Linear> {
    match op {
        BinaryOpKind::Add => left.add(right),
        BinaryOpKind::Sub => left.sub(right),
        BinaryOpKind::Mul => {
            if let Some(factor) = left.as_constant() {
                return right.scale(factor);
            }
            if let Some(factor) = right.as_constant() {
                return left.scale(factor);
            }
            None
        }
        BinaryOpKind::Div => divide_index(left, right),
        BinaryOpKind::Mod => modulo_index(left, right),
        BinaryOpKind::BitAnd => bitand_index(left, right),
        BinaryOpKind::BitOr | BinaryOpKind::BitXor => {
            if let Some(value) = left.as_constant() {
                if let Some(other) = right.as_constant() {
                    return fold_bit_binary(op, value, other).map(Linear::constant);
                }
            }
            if let Some(value) = right.as_constant() {
                if value == 0 {
                    return Some(left.clone());
                }
            }
            None
        }
        BinaryOpKind::Shr => shift_right_index(left, right),
        _ => None,
    }
}

fn divide_index(left: &Linear, right: &Linear) -> Option<Linear> {
    let divisor = right.as_constant()?;
    if divisor == 0 {
        return None;
    }
    if let Some(value) = left.as_constant() {
        return Some(Linear::constant(value / divisor));
    }
    if divisor <= 0 {
        return None;
    }
    if !left.foreign.is_empty() || !left.loops.is_empty() || left.work < 0 || left.constant < 0 {
        return None;
    }
    if left.work.rem_euclid(divisor) != 0 {
        return None;
    }
    Some(Linear {
        work: left.work / divisor,
        foreign: BTreeMap::new(),
        loops: BTreeMap::new(),
        constant: left.constant / divisor,
    })
}

fn modulo_index(left: &Linear, right: &Linear) -> Option<Linear> {
    let modulus = right.as_constant()?;
    if modulus <= 0 {
        return None;
    }
    if let Some(value) = left.as_constant() {
        return Some(Linear::constant(value.rem_euclid(modulus)));
    }
    if !left.foreign.is_empty()
        || !left.loops.is_empty()
        || left.work < 0
        || left.constant < 0
        || left.work.rem_euclid(modulus) != 0
    {
        return None;
    }
    Some(Linear::constant(left.constant.rem_euclid(modulus)))
}

fn bitand_index(left: &Linear, right: &Linear) -> Option<Linear> {
    if let (Some(a), Some(b)) = (left.as_constant(), right.as_constant()) {
        return fold_bit_binary(BinaryOpKind::BitAnd, a, b).map(Linear::constant);
    }
    let (value, mask) = bitand_operands(left, right)?;
    if mask == -1 {
        return Some(value.clone());
    }
    fold_replicated_mask(value, mask).map(Linear::constant)
}

fn bitand_operands<'a>(left: &'a Linear, right: &'a Linear) -> Option<(&'a Linear, i128)> {
    if let Some(mask) = right.as_constant() {
        return Some((left, mask));
    }
    left.as_constant().map(|mask| (right, mask))
}

fn fold_replicated_mask(value: &Linear, mask: i128) -> Option<i128> {
    let modulus = mask.checked_add(1)?;
    if mask < 0 || modulus <= 0 || modulus & (modulus - 1) != 0 {
        return None;
    }
    if !is_work_only_nonnegative(value) {
        return None;
    }
    if value.work & mask != 0 {
        return None;
    }
    Some(value.constant & mask)
}

fn is_work_only_nonnegative(value: &Linear) -> bool {
    value.work >= 0 && value.constant >= 0 && value.foreign.is_empty() && value.loops.is_empty()
}

fn shift_right_index(left: &Linear, right: &Linear) -> Option<Linear> {
    let shift = right.as_constant()?;
    if !(0..64).contains(&shift) {
        return None;
    }
    if let Some(value) = left.as_constant() {
        let value = i64::try_from(value).ok()?;
        return Some(Linear::constant((value >> shift) as i128));
    }
    if !left.foreign.is_empty() || !left.loops.is_empty() || left.work < 0 || left.constant < 0 {
        return None;
    }
    let divisor = 1i128.checked_shl(shift as u32)?;
    if left.work.rem_euclid(divisor) != 0 {
        return None;
    }
    Some(Linear {
        work: left.work / divisor,
        foreign: BTreeMap::new(),
        loops: BTreeMap::new(),
        constant: left.constant >> shift,
    })
}

fn fold_bit_binary(op: BinaryOpKind, a: i128, b: i128) -> Option<i128> {
    let a = i64::try_from(a).ok()?;
    let b = i64::try_from(b).ok()?;
    let value = match op {
        BinaryOpKind::BitAnd => a & b,
        BinaryOpKind::BitOr => a | b,
        BinaryOpKind::BitXor => a ^ b,
        _ => return None,
    };
    Some(value as i128)
}

fn const_value(expr: &Expr, consts: &FoldedConsts) -> Option<i128> {
    match expr {
        Expr::Decimal(value) => Some(*value as i128),
        Expr::Char(value) => Some(*value as i128),
        Expr::TaggedLiteral(value, _) => Some(*value as i128),
        Expr::Identifier(name) => consts.get(name),
        Expr::UnaryOp(UnaryOpKind::Neg, inner) => const_value(inner, consts)?.checked_neg(),
        Expr::BinaryOp(op, left, right) => {
            let left = const_value(left, consts)?;
            let right = const_value(right, consts)?;
            eval_const_binary(*op, left, right)
        }
        _ => None,
    }
}

fn const_eval(
    expr: &Expr,
    consts: &HashMap<String, Expr>,
    visiting: &mut HashSet<String>,
    depth: usize,
) -> Option<i128> {
    if depth > 64 {
        return None;
    }
    match expr {
        Expr::Identifier(name) => {
            if !visiting.insert(name.clone()) {
                return None;
            }
            let value = consts
                .get(name)
                .and_then(|inner| const_eval(inner, consts, visiting, depth + 1));
            visiting.remove(name);
            value
        }
        Expr::Decimal(value) => Some(*value as i128),
        Expr::Char(value) => Some(*value as i128),
        Expr::TaggedLiteral(value, _) => Some(*value as i128),
        Expr::UnaryOp(UnaryOpKind::Neg, inner) => {
            const_eval(inner, consts, visiting, depth + 1)?.checked_neg()
        }
        Expr::BinaryOp(op, left, right) => {
            let left = const_eval(left, consts, visiting, depth + 1)?;
            let right = const_eval(right, consts, visiting, depth + 1)?;
            eval_const_binary(*op, left, right)
        }
        _ => None,
    }
}

fn eval_const_binary(op: BinaryOpKind, left: i128, right: i128) -> Option<i128> {
    let value = match op {
        BinaryOpKind::Add => left.checked_add(right)?,
        BinaryOpKind::Sub => left.checked_sub(right)?,
        BinaryOpKind::Mul => left.checked_mul(right)?,
        BinaryOpKind::Div if right != 0 => left.checked_div(right)?,
        BinaryOpKind::Mod if right != 0 => left.checked_rem(right)?,
        BinaryOpKind::BitAnd | BinaryOpKind::BitOr | BinaryOpKind::BitXor => {
            return fold_bit_binary(op, left, right);
        }
        BinaryOpKind::Shl | BinaryOpKind::Shr => {
            let shift = u32::try_from(right).ok()?;
            if shift >= 64 {
                return None;
            }
            let value = i64::try_from(left).ok()?;
            let value = if op == BinaryOpKind::Shl {
                value.wrapping_shl(shift)
            } else {
                value >> shift
            };
            value as i128
        }
        _ => return None,
    };
    (i64::MIN as i128..=i64::MAX as i128)
        .contains(&value)
        .then_some(value)
}

fn gcd(a: i128, b: i128) -> i128 {
    let mut a = a.abs();
    let mut b = b.abs();
    while b != 0 {
        let remainder = a % b;
        a = b;
        b = remainder;
    }
    a
}

fn extended_gcd(a: i128, b: i128) -> (i128, i128, i128) {
    if b == 0 {
        (a, 1, 0)
    } else {
        let (g, x, y) = extended_gcd(b, a % b);
        (g, y, x - (a / b) * y)
    }
}

fn mod_inverse(value: i128, modulus: i128) -> Option<i128> {
    let (g, x, _) = extended_gcd(value, modulus);
    (g == 1).then(|| x.rem_euclid(modulus))
}

fn floor_div(value: i128, divisor: i128) -> i128 {
    let quotient = value / divisor;
    let remainder = value % divisor;
    if remainder != 0 && remainder.signum() != divisor.signum() {
        quotient - 1
    } else {
        quotient
    }
}

fn ceil_div(value: i128, divisor: i128) -> i128 {
    let quotient = value / divisor;
    let remainder = value % divisor;
    if remainder != 0 && remainder.signum() == divisor.signum() {
        quotient + 1
    } else {
        quotient
    }
}
