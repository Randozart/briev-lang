//! Keep the committed Portability Ledger generated from the compiler.
//!
//! SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

use std::path::PathBuf;

#[test]
fn committed_portability_ledger_matches_compiler_generation() {
    let generated = briev_compiler::backend::bad::portability::PortabilityLedger::load()
        .expect("portability ledger must load")
        .to_markdown();
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("docs/architecture/bad-portability-ledger.md");
    let committed = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "cannot read {}: {e}; regenerate with `brievc bad --portability > docs/architecture/bad-portability-ledger.md`",
            path.display()
        )
    });
    assert_eq!(
        generated, committed,
        "docs/architecture/bad-portability-ledger.md is stale - regenerate with \
         `brievc bad --portability > docs/architecture/bad-portability-ledger.md`"
    );
}
