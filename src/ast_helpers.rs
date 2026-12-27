// Copyright 2026 Randy Smits-Schreuder Goedheijt
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

//! Small AST queries shared by the native backend helpers and the browser
//! kernel's typechecking surface.
//!
//! 2026-12-19 (#289 Slice 1): `member_briev_name`, the assigned-identifier
//! walk and the read-identifier walk previously lived in backend-specific
//! modules only because the backend happened to be their first caller. The
//! shared frontend reads them too; moving their bodies here keeps one
//! definition while allowing the kernel target to omit the LLVM backend.
//! Undo: inline them again only if a frontend module gains a different
//! semantic definition (not another spelling of the same query).

use crate::ast::{Expr, Statement, TopLevel};

/// 2026-12-27: elaboration, checking and both emitters must unwind the
/// same declarations. Record each spelling once per lexical depth, at the
/// declaration (after its initializer), so earlier writes reach the parent.
/// Retire when all four walks directly consume resolved HIR declarations.
#[derive(Clone, Debug)]
pub(crate) struct GuardBindings<T>(Vec<std::collections::HashMap<String, T>>);

impl<T> Default for GuardBindings<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> GuardBindings<T> {
    pub fn enter(&mut self) {
        self.0.push(Default::default());
    }

    pub fn declare(&mut self, name: &str, prior: impl FnOnce() -> T) -> bool {
        let Some(frame) = self.0.last_mut() else {
            return false;
        };
        if !frame.contains_key(name) {
            frame.insert(name.to_owned(), prior());
        }
        true
    }

    pub fn leave(&mut self) -> std::collections::HashMap<String, T> {
        self.0.pop().expect("guard exit requires a matching entry")
    }
}

pub(crate) fn restore_binding<T>(
    map: &mut std::collections::HashMap<String, T>,
    name: &str,
    previous: Option<T>,
) {
    if let Some(value) = previous {
        map.insert(name.to_owned(), value);
    } else {
        map.remove(name);
    }
}

pub(crate) fn restore_membership(
    set: &mut std::collections::HashSet<String>,
    name: &str,
    present: bool,
) {
    if present {
        set.insert(name.to_owned());
    } else {
        set.remove(name);
    }
}

/// The Briev name of an obj/type member declaration.
pub fn member_briev_name(member: &TopLevel) -> &str {
    match member {
        TopLevel::Transaction(t) => &t.name,
        TopLevel::Definition(d) => &d.name,
        TopLevel::TypeDefOperator(d) => &d.name,
        _ => "",
    }
}

/// Intent: Collect all identifiers assigned in a guarded statement body.
pub fn collect_assigned_identifiers(body: &[Statement]) -> Vec<String> {
    // 2026-10-18 (fixture campaign, BUGS.md): rebuilt on the exhaustive
    // AST visitor. The hand-rolled predecessor walked only TOP-LEVEL
    // bare-identifier assigns — writes inside `when` blocks, `foreach`
    // bodies, and match arms were invisible to the causal graph (a phase
    // machine performing its transition inside a `when` built a false
    // "no convergence" cycle) and to the Rule 22 concurrency gate's
    // write-disjointness check. Indexed stores (`arr[i] = v`) and field
    // stores (`obj.f = v`) count as writes of the BASE name — that is
    // what read-write overlap means.
    fn written_name(target: &Expr, out: &mut Vec<String>) {
        match target {
            Expr::Identifier(name) => out.push(name.clone()),
            Expr::Index(base, _) | Expr::Field(base, _) | Expr::Deref(base) => {
                written_name(base, out);
            }
            _ => {}
        }
    }
    let mut ids = Vec::new();
    crate::ast::visit::walk_assign_targets(body, &mut |target| {
        written_name(target, &mut ids);
    });
    ids
}

/// Intent: Collect all identifiers read by an expression/statement.
pub fn collect_read_identifiers(body: &[Statement]) -> std::collections::HashSet<String> {
    // 2026-10-18 (fixture campaign, BUGS.md): rebuilt on the exhaustive
    // visitor — every statement form (the predecessor descended `when`
    // blocks only and had no Foreach/Match arms).
    let mut ids = std::collections::HashSet::new();
    crate::ast::visit::walk_stmts(body, &mut |expr| {
        if let Expr::Identifier(name) = expr {
            ids.insert(name.clone());
        }
    });
    ids
}
