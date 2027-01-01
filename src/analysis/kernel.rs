// Copyright 2026 Randy Smits-Schreuder Goedheijt
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

//! Frontend analysis modules required by the browser kernel's typechecker and
//! reference interpreter. Each item is compiled from the shared source file.
//!
//! 2026-12-19 (#289 Slice 1): the wasm target compiles this explicit graph
//! instead of the native compiler's optimization/codegen analyses. The
//! production definitions remain in `src/analysis/`.

pub mod array_regions;
pub mod coll_storage;
pub mod defn_liveness;
pub mod desugar;
pub mod gemm_shape;
pub mod lifecycle;
pub mod pointer_safety;
pub mod protocol_graph;
pub mod provenance;
pub mod resource_effects;
pub mod task_segments;
pub mod termination;
pub mod variadic_specialize;
