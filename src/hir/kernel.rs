//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Checked body analysis shared with the browser interpreter.
pub mod cast_paths;
pub mod expr;
pub mod expr_walk;
pub mod fact_layer;
pub mod ids;
pub mod lower;
pub mod ownership;
pub mod pattern;
pub mod program;
pub mod range;
pub mod stats;
pub mod stmt;
pub mod to_ast;
pub mod typing;
pub mod verify;
pub mod walk;

pub use ownership::HirValueKey;
pub use program::{HirCallable, HirCallableKind, HirProgram};
