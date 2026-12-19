// Copyright 2026 Randy Smits-Schreuder Goedheijt
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

//! Frontend-facing pieces of the native backend that the typechecker and
//! universe registration share.
//!
//! 2026-12-19 (#289 Slice 1): the browser kernel never emits code, but it
//! still registers type metadata with the same `register_typedefs`, uses the
//! same collection scaffold, and validates the same target register rows.
//! Compiling only these shared source files keeps the aspect identical while
//! excluding the LLVM/SPIR-V/CIRCT emitters and every host link step.

pub use crate::ast_helpers::{collect_assigned_identifiers, collect_read_identifiers};

#[path = "../backend/metadata.rs"]
pub mod metadata;

#[path = "../backend/register_types.rs"]
pub mod register_types;

#[path = "../backend/bad/registry.rs"]
mod bad_registry_impl;

pub mod bad {
    pub mod registry {
        pub use super::super::bad_registry_impl::*;
    }
}

#[path = "../backend/llvm/type_encoding.rs"]
mod type_encoding_impl;

#[path = "../backend/llvm/types.rs"]
mod llvm_types_impl;

#[path = "../backend/llvm/coll_scaffold.rs"]
mod llvm_coll_scaffold_impl;

pub mod llvm {
    pub use super::type_encoding_impl::{protocol_llvm_type, slice_llvm_type};

    pub mod types {
        pub use super::super::llvm_types_impl::*;
    }

    pub mod coll_scaffold {
        pub use super::super::llvm_coll_scaffold_impl::*;
    }
}
