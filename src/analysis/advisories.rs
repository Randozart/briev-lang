//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! One immutable advisory snapshot per caller: borrows the typed AST and
//! lowers the optional HIR at most once for termination, casing and purity.

use crate::analysis::{casing, purity, termination};
use crate::ast::TopLevel;

/// Borrowed analysis inputs plus one optional lowered HIR program.
pub struct Advisories<'a> {
    items: &'a [TopLevel],
    program: Option<crate::hir::HirProgram>,
}

impl<'a> Advisories<'a> {
    /// Capture the inputs once; HIR is lowered only when the HIR surface is on.
    pub fn new(items: &'a [TopLevel]) -> Self {
        let program = if crate::backend::hir_emit_enabled() {
            Some(crate::hir::lower_program(items))
        } else {
            None
        };
        Self { items, program }
    }

    /// Termination diagnostics, including linear-exit defn totality.
    fn termination(&self) -> (Vec<String>, Vec<String>) {
        termination::analyze_all_with_hir(self.items, self.program.as_ref())
    }

    /// Keep termination diagnostics ahead of the optional warnings.
    pub fn validate_termination(&self) -> Result<(), String> {
        let (errors, warnings) = self.termination();
        for warning in warnings {
            eprintln!("warning: {warning}");
        }
        if errors.is_empty() {
            return Ok(());
        }
        Err(format!("termination errors:\n{}", errors.join("\n")))
    }

    /// Identifier casing advisories.
    pub fn casing(&self) -> Vec<String> {
        casing::analyze_with_hir(self.items, self.program.as_ref())
    }

    /// Validate termination, then report casing advisories in the shared order.
    pub fn validate_termination_and_casing(&self) -> Result<(), String> {
        self.validate_termination()?;
        for warning in self.casing() {
            eprintln!("warning: {warning}");
        }
        Ok(())
    }

    /// State-purity advisories.
    pub fn purity(&self) -> Vec<crate::diagnostics::Block> {
        purity::analyze_with_hir(self.items, self.program.as_ref())
    }
}
