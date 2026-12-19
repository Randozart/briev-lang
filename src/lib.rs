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

pub mod accel_rt;
pub mod address_resolver;
pub mod annotator;
pub mod assertion_verify;
pub mod casting;
pub use briev_verify::ast;
pub mod abv_import;
pub mod analysis;
pub mod archive;
pub mod backend;
pub mod beast;
pub mod beastpack;
pub mod bounty;
pub mod cache;
pub mod config;
pub mod config_resolver;
pub mod config_tuning;
pub mod conformance;
pub mod dbriev;
pub mod derive;
pub mod desugarer;
pub mod diagnostics;
pub mod encoding_registry;
pub mod errors;
pub mod ffi;
pub mod fuzz_checker;
#[cfg(test)]
pub mod fuzzing;
pub mod glue;
pub mod gpu_rt;
pub mod hardware;
pub mod hardware_validator;
pub mod hir;
pub(crate) mod import_names;
pub mod import_resolver;
pub mod interpreter;
pub mod intrinsic_signatures;
/// 2026-11-18: post-codegen verification of the emitted module.
pub mod ir_verify;
pub mod layout;
pub mod lexer;
pub mod library;
pub mod lifetime;
pub mod linkage;
pub mod lsp;
pub mod manifest;
pub mod memory_spec;
pub mod meta_vocab;
pub mod normalize_types;
pub mod packages;
pub mod parser;
pub mod pipeline;
pub mod plugin;
pub mod proof_engine;
pub mod protocol_verify;
pub mod rbv;
pub mod reactor;
pub mod resolver;
pub mod scheduler;
pub mod signal_graph;
pub mod ssr;
pub mod target;
pub mod test_engine;
pub mod type_universe;
/// 2026-11-10: grammar-aware well-typed program generation + semantic oracle.
/// Always compiled under `cfg(test)`; the external `fuzz/` workspace enables
/// the `fuzzing` feature to reach it. Kept out of the default build because it
/// is test/fuzz support only.
#[cfg(any(test, feature = "fuzzing"))]
pub mod typed_program;
pub mod vocab;
pub mod web_publish;
pub use briev_verify::symbolic;
pub mod macros;
pub mod target_spec;
pub mod typechecker;
pub mod view_compiler;
pub mod watch;
pub mod wrapper;

pub mod doc;
pub mod mermaid;

pub mod optimizer;
pub mod registry;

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
