#![allow(unused)]
#![allow(unused_variables)]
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
// Runtime Exception for Use as a Language:
// When the Work or any Derivative Work thereof is used to generate code
// ("generated code"), such generated code shall not be subject to the
// terms of this License, provided that the generated code itself is not
// a Derivative Work of the Work. This exception does not apply to code
// that is itself a compiler, interpreter, or similar tool that incorporates
// or embeds the Work.

pub use briev_verify::ast;
pub use briev_verify::symbolic;

// 2026-12-19 (#289 Slice 1): the browser kernel compiles only the shared
// frontend + reference interpreter graph. Native compiler modules remain
// unchanged behind `not(target_arch = "wasm32")`; the wasm shims below
// point at the same shared source files for the few backend/dbriev helpers
// the typechecker requires.
pub mod ast_helpers;
pub mod casting;
pub mod config_tuning;
pub mod diagnostics;
pub mod errors;
pub mod formatter;
#[cfg(not(target_arch = "wasm32"))]
pub mod graphics;
pub mod host;
pub mod interpreter;
pub mod intrinsic_signatures;
pub mod layout;
pub mod lexer;
pub mod macros;
pub mod meta_vocab;
pub mod parser;
pub mod plugin;
#[cfg(not(target_arch = "wasm32"))]
pub mod policy;
#[cfg(not(target_arch = "wasm32"))]
pub mod proof_census;
pub mod proof_engine;
pub mod target;
#[cfg(not(target_arch = "wasm32"))]
pub mod target_spec;
pub mod type_universe;
pub mod typechecker;
pub mod vocab;

#[cfg(not(target_arch = "wasm32"))]
pub mod analysis;
#[cfg(target_arch = "wasm32")]
#[path = "analysis/kernel.rs"]
pub mod analysis;
#[cfg(not(target_arch = "wasm32"))]
pub mod backend;
#[cfg(target_arch = "wasm32")]
#[path = "kernel/backend_shim.rs"]
pub mod backend;
#[cfg(not(target_arch = "wasm32"))]
pub mod dbriev;
#[cfg(target_arch = "wasm32")]
#[path = "kernel/dbriev_shim.rs"]
pub mod dbriev;

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
pub mod fuzzing;

/// 2026-11-10: grammar-aware well-typed program generation + semantic oracle.
/// Always compiled under `cfg(test)`; the external `fuzz/` workspace enables
/// the `fuzzing` feature to reach it. Kept out of the default build because it
/// is test/fuzz support only.
#[cfg(any(test, feature = "fuzzing"))]
#[cfg(not(target_arch = "wasm32"))]
pub mod typed_program;

#[cfg(not(target_arch = "wasm32"))]
pub mod abv_import;
#[cfg(not(target_arch = "wasm32"))]
pub mod accel_rt;
#[cfg(not(target_arch = "wasm32"))]
pub mod address_resolver;
#[cfg(not(target_arch = "wasm32"))]
pub mod annotator;
#[cfg(not(target_arch = "wasm32"))]
pub mod archive;
#[cfg(not(target_arch = "wasm32"))]
pub mod assertion_verify;
#[cfg(not(target_arch = "wasm32"))]
pub mod beast;
#[cfg(not(target_arch = "wasm32"))]
pub mod beastpack;
#[cfg(not(target_arch = "wasm32"))]
pub mod bounty;
#[cfg(not(target_arch = "wasm32"))]
pub mod cache;
#[cfg(not(target_arch = "wasm32"))]
mod compiler_work;
#[cfg(not(target_arch = "wasm32"))]
pub mod config;
#[cfg(not(target_arch = "wasm32"))]
pub mod config_resolver;
#[cfg(not(target_arch = "wasm32"))]
pub mod conformance;
#[cfg(not(target_arch = "wasm32"))]
pub mod derive;
#[cfg(not(target_arch = "wasm32"))]
pub mod desugarer;
#[cfg(not(target_arch = "wasm32"))]
pub mod doc;
#[cfg(not(target_arch = "wasm32"))]
pub mod encoding_registry;
#[cfg(not(target_arch = "wasm32"))]
pub mod ffi;
#[cfg(not(target_arch = "wasm32"))]
pub mod fuzz_checker;
#[cfg(not(target_arch = "wasm32"))]
pub mod glue;
#[cfg(not(target_arch = "wasm32"))]
pub mod gpu_rt;
#[cfg(not(target_arch = "wasm32"))]
pub mod hardware;
#[cfg(not(target_arch = "wasm32"))]
pub mod hardware_validator;
#[cfg(not(target_arch = "wasm32"))]
pub mod hir;
#[cfg(target_arch = "wasm32")]
#[path = "hir/kernel.rs"]
pub mod hir;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod import_names;
#[cfg(not(target_arch = "wasm32"))]
pub mod import_resolver;
/// 2026-11-18: post-codegen verification of the emitted module.
#[cfg(not(target_arch = "wasm32"))]
pub mod ir_verify;
#[cfg(not(target_arch = "wasm32"))]
pub mod library;
#[cfg(not(target_arch = "wasm32"))]
pub mod lifetime;
#[cfg(not(target_arch = "wasm32"))]
pub mod linkage;
#[cfg(not(target_arch = "wasm32"))]
pub mod lsp;
#[cfg(not(target_arch = "wasm32"))]
pub mod manifest;
#[cfg(not(target_arch = "wasm32"))]
pub mod memory_spec;
#[cfg(not(target_arch = "wasm32"))]
pub mod mermaid;
#[cfg(not(target_arch = "wasm32"))]
pub mod normalize_types;
#[cfg(not(target_arch = "wasm32"))]
pub mod optimizer;
#[cfg(not(target_arch = "wasm32"))]
pub mod packages;
#[cfg(not(target_arch = "wasm32"))]
pub mod pipeline;
#[cfg(not(target_arch = "wasm32"))]
pub mod protocol_verify;
#[cfg(not(target_arch = "wasm32"))]
pub mod rbv;
#[cfg(not(target_arch = "wasm32"))]
pub mod reactor;
#[cfg(not(target_arch = "wasm32"))]
pub mod registry;
#[cfg(not(target_arch = "wasm32"))]
pub mod resolver;
#[cfg(not(target_arch = "wasm32"))]
pub mod scheduler;
#[cfg(not(target_arch = "wasm32"))]
pub mod signal_graph;
#[cfg(not(target_arch = "wasm32"))]
pub mod ssr;
#[cfg(not(target_arch = "wasm32"))]
#[doc(hidden)]
pub mod test_cache;
#[cfg(not(target_arch = "wasm32"))]
pub mod test_engine;
#[cfg(not(target_arch = "wasm32"))]
pub mod view_compiler;
#[cfg(not(target_arch = "wasm32"))]
pub mod watch;
#[cfg(not(target_arch = "wasm32"))]
pub mod web_publish;
#[cfg(not(target_arch = "wasm32"))]
pub mod wrapper;

/// 2026-10-06 (install story, folio): the base directory holding `lib/`
/// (stdlib, runtime, targets). Resolved at RUNTIME so an installed compiler
/// finds its resources without the source tree:
///   1. `BRIEV_HOME` env var (explicit override)
///   2. `<exe>/../share/briev` — the installed layout (`<prefix>/bin/brievc`
///      + `<prefix>/share/briev/lib`)
///   3. The executable directory in a self-contained release archive.
///   4. `<exe>/../../` — the dev layout (`<repo>/target/{debug,release}/brievc`)
///   5. `CARGO_MANIFEST_DIR` (cargo test / cargo run)
///   6. `.`
#[cfg(target_arch = "wasm32")]
pub fn resource_root() -> std::path::PathBuf {
    // The browser kernel carries only compiled-in config/resources; it has no
    // filesystem resource tree to discover. Native builds keep the existing
    // executable/env lookup below.
    std::path::PathBuf::from(".")
}

#[cfg(not(target_arch = "wasm32"))]
pub fn resource_root() -> std::path::PathBuf {
    use std::path::PathBuf;
    let configured_root = |key| {
        std::env::var(key)
            .ok()
            .map(PathBuf::from)
            .filter(|p| p.join("lib").exists())
    };
    if let Some(home) = configured_root("BRIEV_HOME") {
        return home;
    }
    if let Some(root) = executable_resource_root() {
        return root;
    }
    configured_root("CARGO_MANIFEST_DIR").unwrap_or_else(|| PathBuf::from("."))
}

/// 2026-11-29: both policy and module lookup must identify a Briev resource
/// tree. An operating-system lib directory alone is not a development tree.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn executable_resource_root() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    [
        dir.join("../share/briev"),
        dir.to_owned(),
        dir.join("../.."),
    ]
    .into_iter()
    .find(|root| root.join("lib/std").is_dir())
}
