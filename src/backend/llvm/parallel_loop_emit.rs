//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! LLVM emission helpers for the standalone `parallel` iteration keyword.
//!
//! The frontend proves which loops are memory-independent and stores that
//! fact in `AnalysisResults.parallel_loops`. This module turns that licence
//! into LLVM loop metadata and, when proven, one access group on the loop's
//! state/global accesses. It never runs dependency analysis itself.

use crate::analysis::parallel_loop::{
    ParallelLoopEnv, ParallelLoopFacts, inspect_loop, is_parallel_safe_intrinsic,
};
use crate::ast::{Expr, Statement};
use crate::backend::llvm::LlvmBackend;
use crate::backend::llvm::context::CompilerContext;
use std::collections::HashSet;
use std::fmt::Write;

/// Resolve the frontend facts for one foreach. Original AST statements hit the
/// precomputed map; cloned/specialised bodies fall back to the same proof with
/// the analysis environment.
pub(super) fn facts_for(
    ctx: &CompilerContext,
    stmt: &Statement,
    item: &str,
    list: &Expr,
    ast_body: &[Statement],
) -> ParallelLoopFacts {
    ctx.parallel_loops
        .facts_for(stmt)
        .unwrap_or_else(|| inspect_loop(&ctx.parallel_loops.env, item, list, ast_body))
}

/// Allocate one `distinct` access-group metadata node. Instructions tagged
/// with it are independent of each other across iterations of one loop.
pub(super) fn allocate_access_group(backend: &mut LlvmBackend) -> usize {
    let id = backend.ctx.metadata_counter;
    backend.ctx.metadata_counter += 1;
    writeln!(backend.ctx.pending_metadata, "!{id} = distinct !{{}}").ok();
    id
}

/// Allocate a self-referencing loop metadata bundle and return its id.
/// `vectorize` is true for `parallel`, false for `seq`; `access_group` is
/// present only when the frontend proved memory independence.
pub(super) fn allocate_loop_metadata(
    backend: &mut LlvmBackend,
    vectorize: bool,
    access_group: Option<usize>,
) -> usize {
    let start = backend.ctx.metadata_counter;
    let vector_md = start + 1;
    let align_md = start + 2;
    let parallel_md = access_group.map(|_| start + 3);
    backend.ctx.metadata_counter += if parallel_md.is_some() { 4 } else { 3 };
    let entries = match parallel_md {
        Some(parallel_md) => format!("!{vector_md}, !{align_md}, !{parallel_md}"),
        None => format!("!{vector_md}, !{align_md}"),
    };
    writeln!(
        backend.ctx.pending_metadata,
        "!{start} = distinct !{{!{start}, {entries}}}"
    )
    .ok();
    writeln!(
        backend.ctx.pending_metadata,
        "!{vector_md} = !{{!\"llvm.loop.vectorize.enable\", i1 {vectorize}}}"
    )
    .ok();
    writeln!(
        backend.ctx.pending_metadata,
        "!{align_md} = !{{!\"llvm.loop.align\", i32 32}}"
    )
    .ok();
    if let (Some(parallel_md), Some(group)) = (parallel_md, access_group) {
        writeln!(
            backend.ctx.pending_metadata,
            "!{parallel_md} = !{{!\"llvm.loop.parallel_accesses\", !{group}}}"
        )
        .ok();
    }
    start
}

/// Tag state/global memory accesses in the emitted foreach body with
/// `!llvm.access.group !group`. Stack locals are deliberately excluded: the
/// loop counter and per-iteration temporaries are not cross-iteration
/// independent memory and LLVM must see their real dependencies.
pub(super) fn tag_body_accesses(
    out: &mut String,
    body_start: usize,
    group: usize,
    env: &ParallelLoopEnv,
) {
    let body = out.split_off(body_start);
    let mut tagged = String::with_capacity(body.len() + 64);
    let mut safe_ptrs: HashSet<String> = HashSet::new();
    safe_ptrs.insert("%state".to_string());
    for line in body.split_inclusive('\n') {
        let trimmed = line.trim_start();
        update_pointer_provenance(trimmed, &mut safe_ptrs);
        let mut rendered = line.to_string();
        if should_tag_line(trimmed, &safe_ptrs, env) {
            append_access_group(&mut rendered, group);
        }
        tagged.push_str(&rendered);
    }
    out.push_str(&tagged);
}

fn update_pointer_provenance(line: &str, safe: &mut HashSet<String>) {
    let Some((lhs, rhs)) = split_ssa(line) else {
        return;
    };
    let Some(base) = tracked_pointer_base(rhs) else {
        return;
    };
    if pointer_is_safe(base, safe) {
        safe.insert(lhs.to_string());
    }
}

fn tracked_pointer_base(rhs: &str) -> Option<&str> {
    let tracks = rhs.starts_with("getelementptr ")
        || rhs.starts_with("bitcast ")
        || rhs.starts_with("addrspacecast ");
    tracks.then(|| first_pointer_operand(rhs)).flatten()
}

fn should_tag_line(line: &str, safe: &HashSet<String>, env: &ParallelLoopEnv) -> bool {
    if line.starts_with(';')
        || line.contains("atomic")
        || line.contains("volatile")
        || line.contains("!llvm.access.group")
    {
        return false;
    }
    if line.contains(" = load ") {
        return last_pointer_operand(line).is_some_and(|ptr| pointer_is_safe(ptr, safe));
    }
    if line.starts_with("store ") {
        return last_pointer_operand(line)
            .is_some_and(|ptr| pointer_is_safe(ptr, safe) && !ptr.starts_with('@'));
    }
    if line.contains("call ") {
        return call_callee(line).is_some_and(|callee| {
            env.pure_callees.contains(callee) || is_parallel_safe_intrinsic(callee)
        });
    }
    false
}

fn split_ssa(line: &str) -> Option<(&str, &str)> {
    let (lhs, rhs) = line.split_once(" = ")?;
    if lhs.starts_with('%') && !lhs.contains(char::is_whitespace) {
        Some((lhs, rhs))
    } else {
        None
    }
}

fn first_pointer_operand(rest: &str) -> Option<&str> {
    // A GEP's mnemonic itself ends in "ptr ", so use the comma-delimited
    // pointer operand. Casts have a single `ptr` source before `to`.
    let after = if rest.starts_with("getelementptr ") {
        rest.split_once(", ptr ")?.1
    } else {
        rest.split_once("ptr ")?.1
    };
    after
        .split(|ch: char| ch.is_whitespace() || ch == ',' || ch == ')' || ch == '}')
        .next()
}

fn last_pointer_operand(line: &str) -> Option<&str> {
    let (_, after) = line.rsplit_once("ptr ")?;
    after
        .split(|ch: char| ch.is_whitespace() || ch == ',' || ch == ')' || ch == '}')
        .next()
}

fn pointer_is_safe(ptr: &str, safe: &HashSet<String>) -> bool {
    ptr.starts_with('@') || safe.contains(ptr)
}

fn call_callee(line: &str) -> Option<&str> {
    let after_call = line.split_once("call ")?.1;
    let at = after_call.find('@')?;
    let name = &after_call[at + 1..];
    name.split(|ch: char| ch == '(' || ch == ',' || ch == ' ' || ch == ')')
        .next()
}

fn append_access_group(line: &mut String, group: usize) {
    let (content, newline) = match line.strip_suffix('\n') {
        Some(content) => (content, "\n"),
        None => (line.as_str(), ""),
    };
    *line = format!("{content}, !llvm.access.group !{group}{newline}");
}

#[cfg(test)]
#[path = "parallel_loop_emit_tests.rs"]
mod tests;
