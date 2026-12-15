// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! H1d frontend -> HIR boundary. All syntax-expanding stages run before
//! checked HIR, so no plugin/composite/desugar marker reaches the semantic IR.

use super::lower::{HirLowerIssue, lower_program_checked};
use super::program::HirProgram;
use crate::ast::{StageKind, TopLevel};
use crate::plugin::PluginManager;
use crate::type_universe::TypeUniverse;

/// Run the syntax-expanding frontend and lower checked HIR.
///
/// This mirrors the pre-typecheck half of the build pipeline. Type-dependent
/// plugins run later; H1d covers Parsed/Resolved syntax expansion only.
pub fn lower_program_after_frontend(
    items: &mut Vec<TopLevel>,
    pm: &mut PluginManager,
    universe: &mut TypeUniverse,
) -> Result<HirProgram, String> {
    pm.run_ast(StageKind::Parsed, items, universe)?;
    pm.run_ast(StageKind::Resolved, items, &mut TypeUniverse::new())?;
    crate::pipeline::expand_resolved_program(items, pm)?;
    lower_program_checked(items).map_err(format_issues)
}

fn format_issues(issues: Vec<HirLowerIssue>) -> String {
    let rendered: Vec<String> = issues
        .into_iter()
        .map(|issue| format!("{} x{}", issue.tag, issue.count))
        .collect();
    format!(
        "frontend left unresolved HIR nodes: {}",
        rendered.join(", ")
    )
}
