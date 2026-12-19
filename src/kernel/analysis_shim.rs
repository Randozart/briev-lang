// Copyright 2026 Randy Smits-Schreuder Goedheijt
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

//! Frontend analysis modules required by the browser kernel's typechecker and
//! reference interpreter. Each item is compiled from the shared source file.
//!
//! 2026-12-19 (#289 Slice 1): the wasm target compiles this explicit graph
//! instead of the native compiler's optimization/codegen analyses. The
//! production definitions remain in `src/analysis/`.

#[path = "../analysis/desugar.rs"]
pub mod desugar;

#[path = "../analysis/coll_storage.rs"]
pub mod coll_storage;

#[path = "../analysis/protocol_graph.rs"]
pub mod protocol_graph;

#[path = "../analysis/provenance.rs"]
pub mod provenance;

#[path = "../analysis/lifecycle.rs"]
pub mod lifecycle;

#[path = "../analysis/termination.rs"]
pub mod termination;

#[path = "../analysis/pointer_safety.rs"]
pub mod pointer_safety;

#[path = "../analysis/resource_effects.rs"]
pub mod resource_effects;

#[path = "../analysis/array_regions.rs"]
pub mod array_regions;

#[path = "../analysis/gemm_shape.rs"]
pub mod gemm_shape;

#[path = "../analysis/task_segments.rs"]
pub mod task_segments;
