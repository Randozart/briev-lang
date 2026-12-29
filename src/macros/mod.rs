// ── AST Navigation Macros ───────────────────────────────────────────────
// 2026-07-21: Selection engine and navigation DSL for compile-time AST
// manipulation inside $(Stage) blocks.

pub mod actions;
#[cfg(not(target_arch = "wasm32"))]
pub mod audit;
#[cfg(not(target_arch = "wasm32"))]
pub mod compile_time;
#[cfg(not(target_arch = "wasm32"))]
pub mod diff;
pub mod eval;
#[cfg(not(target_arch = "wasm32"))]
pub mod lockfile;
#[cfg(not(target_arch = "wasm32"))]
pub mod memcheck;
#[cfg(not(target_arch = "wasm32"))]
pub mod pattern_live;
pub mod selection;
pub mod source_eval;
#[cfg(not(target_arch = "wasm32"))]
pub mod stage_target;
pub mod text_ops;

#[cfg(not(target_arch = "wasm32"))]
pub use pattern_live::*;
pub use selection::*;
