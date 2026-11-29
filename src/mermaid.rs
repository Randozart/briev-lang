// ===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// ===----------------------------------------------------------------------===//
//! Static reactor view for a checked native program.
//! Edges describe direct, name-based references and assignments in the
//! frontend. The view does not follow calls or predict the next firing.

use crate::analysis::effective_txns;
use crate::ast::{Statement, TopLevel, Transaction};
use crate::backend::{
    collect_assigned_identifiers, collect_expr_identifiers, collect_read_identifiers,
};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt::Write;

pub fn from_source(file_path: &str, source: &str) -> Result<String, String> {
    let options = crate::pipeline::BuildOptions {
        file_path: file_path.into(),
        ..Default::default()
    };
    let (items, _) = crate::pipeline::parse_and_check(file_path, source, &options)?;
    Ok(render(&items))
}

fn render(items: &[TopLevel]) -> String {
    let storage: BTreeMap<_, _> = items.iter().filter_map(storage_label).collect();
    let mut nodes: Vec<_> = effective_txns(items)
        .into_iter()
        .filter(|node| node.is_reactive && !node.modifiers.iter().any(|m| m.name == "bootstrap"))
        .collect();
    nodes.sort_by_key(|node| &node.name);

    let mut out = String::from(
        "flowchart LR\n    %% Native top-level reactor. Edges show direct name references and assignments.\n",
    );
    let mut used = BTreeSet::new();
    let mut edges = String::new();
    for (id, node) in nodes.iter().enumerate() {
        let name = escape_label(&node.name);
        let guard = escape_label(&node.contract.pre_condition.to_string());
        let goal = escape_label(&node.contract.post_condition.to_string());
        let asynchronous = if node.is_async { "async " } else { "" };
        writeln!(
            out,
            "    n{id}[\"{asynchronous}node {name}<br/>Guard: {guard}<br/>Goal: {goal}\"]"
        )
        .ok();
        emit_edges(&mut edges, &mut used, id, node, &storage);
    }

    for (id, (name, kind)) in storage.iter().enumerate() {
        if *kind == "trigger" || used.contains(name) {
            writeln!(out, "    s{id}[\"{kind} {}\"]", escape_label(name)).ok();
        }
    }
    out.push_str(&edges);
    out
}

fn storage_label(item: &TopLevel) -> Option<(&str, &str)> {
    match item {
        TopLevel::StateDecl(decl) => Some((&decl.name, "state")),
        TopLevel::Trigger(decl) => Some((&decl.name, "trigger")),
        TopLevel::TriggerBinding { name, .. } => Some((name, "trigger")),
        TopLevel::Statement(stmt) => match stmt.as_ref() {
            Statement::Let { name, .. } => Some((name, "state")),
            _ => None,
        },
        _ => None,
    }
}

fn emit_edges<'a>(
    out: &mut String,
    used: &mut BTreeSet<&'a str>,
    id: usize,
    node: &Transaction,
    storage: &BTreeMap<&'a str, &str>,
) {
    let mut guard = HashSet::new();
    collect_expr_identifiers(&node.contract.pre_condition, &mut guard);
    let mentions = collect_read_identifiers(&node.body);
    let writes: HashSet<_> = collect_assigned_identifiers(&node.body)
        .into_iter()
        .collect();

    for (slot, &name) in storage.keys().enumerate() {
        if guard.contains(name) {
            writeln!(out, "    s{slot} -->|guard refers to| n{id}").ok();
            used.insert(name);
        }
        if mentions.contains(name) {
            writeln!(out, "    s{slot} -->|body refers to| n{id}").ok();
            used.insert(name);
        }
        if writes.contains(name) {
            writeln!(out, "    n{id} -->|assignment| s{slot}").ok();
            used.insert(name);
        }
    }
}

/// Escape source text inside Mermaid labels. Keep numeric IDs separate so
/// keywords, punctuation and string literals cannot change graph syntax.
fn escape_label(label: &str) -> String {
    let mut escaped = String::new();
    for ch in label.chars() {
        match ch {
            '\r' | '\n' | '\t' => escaped.push(' '),
            '"' | '<' | '>' | '&' | '#' | '`' | '\\' => {
                write!(escaped, "#{};", u32::from(ch)).ok();
            }
            _ if !ch.is_control() => escaped.push(ch),
            _ => {}
        }
    }
    escaped
}
