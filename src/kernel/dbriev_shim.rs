// Copyright 2026 Randy Smits-Schreuder Goedheijt
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

//! Minimal DBriev surface for the browser kernel.
//!
//! 2026-12-19 (#289 Slice 1): the data-Briev parser and config loader are
//! shared verbatim; the serialization, bridge and validation modules stay in
//! the native compiler surface. Paths are relative to this file.

#[path = "../dbriev/config_db.rs"]
pub mod config_db;

#[path = "../dbriev/v2.rs"]
pub mod v2;

pub use v2::*;
