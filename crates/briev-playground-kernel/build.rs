// Copyright 2026 Randy Smits-Schreuder Goedheijt
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

//! 2026-12-19 (#289 Slice 1): bake the approved 32 MiB browser memory ceiling
//! into the exported WASM memory. The module has zero imports, so the memory
//! is module-owned; a maximum in the memory section is what makes the host's
//! instantiation bounded without an imported memory object.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo:rustc-link-arg=--max-memory=33554432");
    }
}
