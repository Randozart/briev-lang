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

//! Stage-block adapter shared by the native plugin loader and the browser
//! kernel's explicit plugin surface.
//!
//! 2026-12-19 (#289 Slice 1): split from `plugin/loader.rs` so the plugin
//! lifecycle type itself does not pull filesystem discovery into the
//! `wasm32-unknown-unknown` kernel graph. The native loader re-exports this
//! type to preserve its public path.

use super::{Plugin, PluginManager};
use crate::ast::{StageBlock, StageKind, TopLevel};
use crate::macros;
use crate::type_universe::TypeUniverse;

/// Wraps a parsed $(Stage) block into a Plugin.
///
/// The plugin runs at the stage specified by the block. Its body is a
/// sequence of statements that may call compiler-known $ intrinsics
/// (e.g., EmitInfo$). The stage determines the available operations.
///
/// 2026-07-15: Phase 2 — StageBlockPlugin wraps parsed AST blocks.
/// Native text, tree and observer dispatch share this adapter.
#[derive(Debug)]
pub struct StageBlockPlugin {
    name: String,
    stage: StageKind,
    priority: u32,
    body: Vec<crate::ast::Statement>,
}

impl StageBlockPlugin {
    pub fn new(name: String, block: StageBlock) -> Self {
        StageBlockPlugin {
            name,
            stage: block.stage,
            priority: block.priority,
            body: block.body,
        }
    }

    /// Evaluate the block's body statements using the new navigation engine.
    /// 2026-07-21: Replaced intrinsics::evaluate_statement with
    /// macros::eval::evaluate_stage_block for full navigation DSL support.
    pub(super) fn evaluate_body(
        &self,
        program: &mut Vec<TopLevel>,
        universe: &mut TypeUniverse,
        mut pm: Option<&mut PluginManager>,
    ) -> Result<(), String> {
        macros::eval::evaluate_stage_block(&self.body, program, universe, self.stage, &mut pm)
    }
}

impl Plugin for StageBlockPlugin {
    fn name(&self) -> &str {
        &self.name
    }

    fn stages(&self) -> Vec<StageKind> {
        vec![self.stage]
    }

    fn on_source(&self, source: &mut String) -> Result<(), String> {
        macros::ir_eval::evaluate_source_block(&self.body, source)
    }

    fn on_milestone(&self, stage: StageKind) -> Result<(), String> {
        use crate::ast::{Expr, Statement};
        let unsupported = || {
            format!("$({stage:?}) is read-only. Use EmitInfo$, EmitWarning$ or EmitError$ with one string literal. Move program edits to $(Typed) or earlier")
        };
        for statement in &self.body {
            let Statement::Expression(Expr::Call(name, args, _)) = statement else {
                return Err(unsupported());
            };
            let [Expr::Quoted(bytes)] = args.as_slice() else {
                return Err(unsupported());
            };
            let message = String::from_utf8_lossy(bytes);
            match name.as_str() {
                "EmitInfo$" => eprintln!("info: {message}"),
                "EmitWarning$" => eprintln!("warning: {message}"),
                "EmitError$" => return Err(format!("$({stage:?}): {message}")),
                _ => return Err(unsupported()),
            }
        }
        Ok(())
    }

    fn on_ast(
        &self,
        program: &mut Vec<TopLevel>,
        universe: &mut TypeUniverse,
    ) -> Result<(), String> {
        self.evaluate_body(program, universe, None)
    }

    fn on_ir(&self, ir: &mut String) -> Result<(), String> {
        // 2026-11-10: IR-stage blocks operate on the live backend IR text
        // (Find$/ReplaceWith$/InsertBefore$/InsertAfter$/Delete$/queries).
        // Unsupported statements error rather than silently no-op.
        macros::ir_eval::evaluate_ir_block(&self.body, ir)
    }

    fn as_any(&self) -> Option<&dyn std::any::Any> {
        Some(self)
    }
}
