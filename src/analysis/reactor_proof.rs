// ===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// ===----------------------------------------------------------------------===//
//! Evidence for closed, scalar hosted reactors. One enabled node determines
//! the next state. An ambiguous schedule, external input or unsupported
//! operation ends the proof with an explicit unknown result.

use crate::ast::{BinaryOpKind as Op, Expr, Statement, TopLevel, Transaction, Type, UnaryOpKind};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write};

const STATE_LIMIT: usize = 4096;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Scalar {
    Bool(bool),
    Int(i32),
}

impl fmt::Display for Scalar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Bool(value) => value.fmt(f),
            Self::Int(value) => value.fmt(f),
        }
    }
}

type State<'a> = BTreeMap<&'a str, Scalar>;

pub fn from_source(file: &str, source: &str) -> Result<String, String> {
    let options = crate::pipeline::BuildOptions {
        file_path: file.into(),
        ..Default::default()
    };
    let (items, _) = crate::pipeline::parse_and_check(file, source, &options)?;
    if crate::conformance::is_bare(std::path::Path::new(file)) {
        return Ok("unknown: bare targets have a different equilibrium policy\n".into());
    }
    Ok(report(&items, STATE_LIMIT))
}

fn report(items: &[TopLevel], limit: usize) -> String {
    match prepare(items).and_then(|(initial, nodes)| explore(initial, &nodes, limit)) {
        Ok(report) => report,
        Err(reason) => format!("unknown: {reason}\n"),
    }
}

fn prepare(items: &[TopLevel]) -> Result<(State<'_>, Vec<&Transaction>), String> {
    let mut initial = State::new();
    for item in items {
        match item {
            TopLevel::Statement(stmt) => seed(stmt, &mut initial)?,
            TopLevel::Trigger(_) | TopLevel::TriggerBinding { .. } | TopLevel::IsrHandler(_) => {
                return Err("external triggers or interrupts can change eligibility".into());
            }
            TopLevel::BadFn(entry) if entry.bootstrap => {
                return Err("authored machine entry is outside the hosted model".into());
            }
            TopLevel::Init(_)
            | TopLevel::HoldLaw(_)
            | TopLevel::ModuleConfig(_)
            | TopLevel::SyncGroup { .. }
            | TopLevel::Cfg(_)
            | TopLevel::Fuzzed { .. } => {
                return Err(
                    "runtime init, hold laws, conditional items or explicit scheduling require a wider model".into(),
                );
            }
            _ => {}
        }
    }
    let nodes: Vec<_> = crate::analysis::effective_txns(items)
        .into_iter()
        .filter(|node| node.is_reactive)
        .collect();
    if nodes.is_empty() {
        return Err("no top-level reactor nodes to check".into());
    }
    let mut relevant = std::collections::HashSet::new();
    for node in &nodes {
        if !node.parameters.is_empty()
            || node.is_async
            || node.contract.watchdog.is_some()
            || !node.modifiers.is_empty()
        {
            return Err(format!(
                "node {} has scheduling or entry semantics outside the model",
                node.name
            ));
        }
        crate::backend::collect_expr_identifiers(&node.contract.pre_condition, &mut relevant);
        relevant.extend(crate::backend::collect_read_identifiers(&node.body));
        relevant.extend(crate::backend::collect_assigned_identifiers(&node.body));
    }
    initial.retain(|name, _| relevant.contains(*name));
    Ok((initial, nodes))
}

fn seed<'a>(stmt: &'a Statement, initial: &mut State<'a>) -> Result<(), String> {
    let Statement::Let {
        name,
        names,
        ty: Some(ty),
        expr: Some(expr),
        modifiers,
    } = stmt
    else {
        return Err("startup requires explicitly initialized scalar bindings".into());
    };
    if names.len() != 1
        || modifiers
            .iter()
            .any(|m| m.name == "vol" || m.name == "atomic")
    {
        return Err(format!(
            "initializer for {name} uses destructuring or externally visible storage"
        ));
    }
    let value = evaluate(expr, initial)?;
    match value {
        Scalar::Int(_) if *ty == Type::int() => {}
        Scalar::Bool(_) if *ty == Type::bool_() => {}
        _ => {
            return Err(format!(
                "initializer for {name} requires an unsupported type or conversion"
            ));
        }
    }
    if initial.insert(name, value).is_some() {
        return Err(format!("multiple initial bindings for {name}"));
    }
    Ok(())
}

fn evaluate(expr: &Expr, state: &State<'_>) -> Result<Scalar, String> {
    match expr {
        Expr::Bool(value) => Ok(Scalar::Bool(*value)),
        Expr::Decimal(value) => i32::try_from(*value)
            .map(Scalar::Int)
            .map_err(|_| "integer outside the portable scalar range".into()),
        Expr::Identifier(name) => state
            .get(name.as_str())
            .copied()
            .ok_or_else(|| format!("no modeled scalar value for {name}")),
        Expr::UnaryOp(UnaryOpKind::Not, inner) => Ok(Scalar::Bool(!boolean(inner, state)?)),
        Expr::BinaryOp(Op::And, left, right) => Ok(Scalar::Bool(
            boolean(left, state)? && boolean(right, state)?,
        )),
        Expr::BinaryOp(Op::Or, left, right) => Ok(Scalar::Bool(
            boolean(left, state)? || boolean(right, state)?,
        )),
        Expr::BinaryOp(op, left, right) => {
            binary(*op, evaluate(left, state)?, evaluate(right, state)?)
        }
        _ => Err(format!("expression outside the scalar model: {expr}")),
    }
}

fn boolean(expr: &Expr, state: &State<'_>) -> Result<bool, String> {
    match evaluate(expr, state)? {
        Scalar::Bool(value) => Ok(value),
        Scalar::Int(_) => Err(format!("guard requires unsupported conversion: {expr}")),
    }
}

fn binary(op: Op, a: Scalar, b: Scalar) -> Result<Scalar, String> {
    match (op, a, b) {
        (Op::Eq, Scalar::Bool(a), Scalar::Bool(b)) => Ok(Scalar::Bool(a == b)),
        (Op::Neq, Scalar::Bool(a), Scalar::Bool(b)) => Ok(Scalar::Bool(a != b)),
        (_, Scalar::Int(a), Scalar::Int(b)) => integer_binary(op, a, b),
        _ => Err(format!("operator {op} outside the scalar model")),
    }
}

fn integer_binary(op: Op, a: i32, b: i32) -> Result<Scalar, String> {
    match op {
        Op::Eq => Ok(Scalar::Bool(a == b)),
        Op::Neq => Ok(Scalar::Bool(a != b)),
        Op::Lt => Ok(Scalar::Bool(a < b)),
        Op::Le => Ok(Scalar::Bool(a <= b)),
        Op::Gt => Ok(Scalar::Bool(a > b)),
        Op::Ge => Ok(Scalar::Bool(a >= b)),
        Op::Add | Op::Sub => {
            let value = if op == Op::Add {
                a.checked_add(b)
            } else {
                a.checked_sub(b)
            };
            value
                .map(Scalar::Int)
                .ok_or_else(|| "arithmetic leaves the portable scalar range".into())
        }
        _ => Err(format!("operator {op} outside the scalar model")),
    }
}

fn fire<'a>(node: &'a Transaction, state: &mut State<'a>) -> Result<(), String> {
    for stmt in &node.body {
        match stmt {
            Statement::Assign(Expr::Identifier(name), expr) => assign(name, expr, state)?,
            Statement::Term(None) => break,
            _ => {
                return Err(format!(
                    "node {} uses a statement outside the scalar model: {stmt}",
                    node.name
                ));
            }
        }
    }
    Ok(())
}

fn assign<'a>(name: &'a str, expr: &Expr, state: &mut State<'a>) -> Result<(), String> {
    let value = evaluate(expr, state)?;
    let slot = state
        .get_mut(name)
        .ok_or_else(|| format!("assignment to unmodeled state {name}"))?;
    if std::mem::discriminant(slot) != std::mem::discriminant(&value) {
        return Err(format!(
            "assignment to {name} requires an unsupported conversion"
        ));
    }
    *slot = value;
    Ok(())
}

fn explore<'a>(
    mut state: State<'a>,
    nodes: &[&'a Transaction],
    limit: usize,
) -> Result<String, String> {
    let mut seen = BTreeMap::new();
    let mut trace = Vec::new();
    for step in 0..limit {
        if let Some(start) = seen.insert(state.clone(), step) {
            let summary = format!(
                "repeatable cycle at step {step}: {}\n{}",
                state_text(&state),
                trace[start..].join(" -> ")
            );
            return Ok(complete_report(&summary, nodes, &trace, seen.len()));
        }
        let enabled = enabled_nodes(nodes, &state)?;
        match enabled.as_slice() {
            [] => {
                let summary = format!("quiescent exit at step {step}: {}", state_text(&state));
                return Ok(complete_report(&summary, nodes, &trace, seen.len()));
            }
            [node] => {
                fire(node, &mut state)?;
                trace.push(node.name.as_str());
            }
            _ => return Ok(overlap_report(&enabled, &state, step)),
        }
    }
    Err(format!(
        "state limit ({limit}) reached before exit or a repeated state"
    ))
}

fn enabled_nodes<'a>(
    nodes: &[&'a Transaction],
    state: &State<'_>,
) -> Result<Vec<&'a Transaction>, String> {
    let mut enabled = Vec::new();
    for &node in nodes {
        if boolean(&node.contract.pre_condition, state)? {
            enabled.push(node);
        }
    }
    Ok(enabled)
}

fn overlap_report(nodes: &[&Transaction], state: &State<'_>, step: usize) -> String {
    let names: Vec<_> = nodes.iter().map(|node| node.name.as_str()).collect();
    let mut out = format!(
        "co-enabled at step {step}: {} ({})\n",
        names.join(", "),
        state_text(state)
    );
    let mut writers: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    let mut readers: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for &node in nodes {
        if fire(node, &mut state.clone()).is_err() {
            writeln!(out, "unknown: effects of {}", node.name).ok();
            continue;
        }
        record_accesses(node, &mut readers, &mut writers);
    }
    for (name, writers) in &writers {
        if writers.len() > 1 {
            writeln!(
                out,
                "shared write candidate: {name} ({})",
                join_names(writers)
            )
            .ok();
        }
        if let Some(readers) = readers.get(name).filter(|readers| {
            writers
                .iter()
                .any(|writer| readers.iter().any(|reader| writer != reader))
        }) {
            writeln!(
                out,
                "read/write candidate: {name} (writers: {}; readers: {})",
                join_names(writers),
                join_names(readers)
            )
            .ok();
        }
    }
    out.push_str("unknown: scheduling beyond the first co-enabled state\n");
    out
}

fn record_accesses<'a>(
    node: &'a Transaction,
    readers: &mut BTreeMap<String, BTreeSet<&'a str>>,
    writers: &mut BTreeMap<String, BTreeSet<&'a str>>,
) {
    let mut reads = std::collections::HashSet::new();
    crate::backend::collect_expr_identifiers(&node.contract.pre_condition, &mut reads);
    for stmt in &node.body {
        match stmt {
            Statement::Assign(Expr::Identifier(name), rhs) => {
                writers.entry(name.clone()).or_default().insert(&node.name);
                crate::backend::collect_expr_identifiers(rhs, &mut reads);
            }
            Statement::Term(None) => break,
            _ => {}
        }
    }
    for name in reads {
        readers.entry(name).or_default().insert(&node.name);
    }
}

fn join_names(names: &BTreeSet<&str>) -> String {
    names.iter().copied().collect::<Vec<_>>().join(", ")
}

fn complete_report(summary: &str, nodes: &[&Transaction], trace: &[&str], states: usize) -> String {
    let fired: BTreeSet<_> = trace.iter().copied().collect();
    let unreachable: BTreeSet<_> = nodes
        .iter()
        .map(|node| node.name.as_str())
        .filter(|name| !fired.contains(name))
        .collect();
    let mut out = format!("{summary}\nchecked states: {states}\n");
    for name in unreachable {
        writeln!(out, "unreachable node: {name}").ok();
    }
    out
}

fn state_text(state: &State<'_>) -> String {
    state
        .iter()
        .map(|(name, value)| format!("{name}={value}"))
        .collect::<Vec<_>>()
        .join(", ")
}
