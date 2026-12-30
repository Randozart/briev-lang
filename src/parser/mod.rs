// ── Parser Module Entry Point ──────────────────────────────────────────
// 2026-07-12: Phase 1.0 — Parse pipeline entry, Parser struct, re-exports.
// The Parser struct is defined in helpers.rs; methods are added via impl blocks
// in the submodules. This file re-exports the public API.

pub mod bad;
pub(crate) mod bld;
mod definitions;
mod expressions;
mod helpers;
mod metadata;
pub(crate) mod policies;
pub(crate) mod quantity;
mod statements;
mod types;

pub use bad::{BadParseError, parse_bad};
pub(crate) use bld::parse_bld;
pub use definitions::*;
pub use expressions::*;
pub use helpers::Parser;
pub use metadata::*;
pub use statements::*;
pub use types::*;
