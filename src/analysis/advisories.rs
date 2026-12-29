//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! One immutable advisory snapshot per caller: borrows the typed AST and
//! shares structural HIR for watchdog, termination, casing and purity.
//! Check consumes that same revision for typed verification.

use crate::analysis::{casing, purity, termination};
use crate::ast::TopLevel;
use crate::hir::lower::StructuralProgram;

/// Borrowed analysis inputs plus one optional lowered HIR program.
pub struct Advisories<'a> {
    items: &'a [TopLevel],
    program: Option<StructuralProgram>,
}

impl<'a> Advisories<'a> {
    /// Capture the inputs once; HIR is lowered only when the HIR surface is on.
    pub fn new(items: &'a [TopLevel]) -> Self {
        let program = if crate::backend::hir_emit_enabled() {
            Some(StructuralProgram::new(items))
        } else {
            None
        };
        Self { items, program }
    }

    /// Structural view for read-only diagnostics before any typed rewrites.
    /// Opting out of HIR advisories leaves this view absent.
    pub fn program(&self) -> Option<&crate::hir::HirProgram> {
        self.program.as_ref().map(StructuralProgram::program)
    }

    pub(crate) fn validate_watchdog(&self) -> Result<(), String> {
        super::watchdog::validate_with_hir(self.items, self.program())
    }

    /// The AST opt-out applies only to advisories. Always verify the typed
    /// program at the acceptance boundary, after earlier diagnostics.
    pub(crate) fn into_checked(
        self,
        universe: &crate::type_universe::TypeUniverse,
    ) -> Result<crate::hir::HirProgram, String> {
        self.program
            .unwrap_or_else(|| StructuralProgram::new(self.items))
            .checked(universe, "final")
    }

    /// Termination diagnostics, including linear-exit defn totality.
    fn termination(&self) -> (Vec<String>, Vec<String>) {
        termination::analyze_all_with_hir(self.items, self.program())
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
        casing::analyze_with_hir(self.items, self.program())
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
        purity::analyze_with_hir(self.items, self.program())
    }
}
