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
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception

//! Shared protocol-to-LLVM type spelling.
//!
//! 2026-12-19 (#289 Slice 1): extracted from `llvm/mod.rs` and
//! `llvm/context.rs` so the browser kernel's type-registration seam and the
//! native backend consume the same spelling without compiling the backend.
//! Native callers keep their previous paths through re-exports.

use crate::ast::Type;

/// The boxed-word width: state slots, tuple/enum payloads, and the C ABI are
/// `i64` on every triple — `FunctionContext::handle_int_ty` documents why. Named
/// once so the width-literal ratchet measures target-width GUESSES, not this
/// fixed representation width, and so a future target-parametric boxed word has
/// one place to change.
pub(crate) const BOXED_WORD: &str = "i64";

/// The fixed two-word `Slice<T>` ABI: an address word followed by the
/// compiler's fixed boxed length word. This predates `Type::Slice` (the
/// stdlib `Slice<T>` had `data: Ptr<T>` and `len: Int` lowered through the
/// same fixed pair), so keep the spelling named once instead of repeating a
/// target-width literal at each emission site.

pub(crate) const SLICE_LLVM_OPEN: &str = "{ ptr, ";
pub(crate) const SLICE_LLVM_CLOSE: &str = " }";
/// The LLVM GEP index word used throughout this backend. GEP indices are
/// carried at a fixed 64-bit index width; the target pointer word is applied
/// to the address operand, not to the index spelling. Naming it keeps this
/// distinct from a target-width guess.
pub(crate) const GEP_INDEX_WORD: &str = BOXED_WORD;

/// Render the fixed `Slice<T>` LLVM aggregate from the one boxed-word spelling.
pub fn slice_llvm_type() -> String {
    format!("{SLICE_LLVM_OPEN}{BOXED_WORD}{SLICE_LLVM_CLOSE}")
}

/// 2026-07-26: Protocol-driven LLVM type. Reads llvm_type from the
/// type's ResolvedType in the universe. No name matching — the primordial
/// llvm_type property is the single source of truth. Returns "i64" if the
/// universe is unavailable or the type is unknown (safe default).
/// Derive LLVM type string from a Type, using protocol membership + bytes.
/// 2026-07-30: No longer reads llvm_type from universe properties.
/// Protocol-based resolution is handled by CastingGraph::resolve_llvm_type()
/// (accessible via LlvmBackend::llvm_type() in codegen contexts).
/// Ptr<T> and Vector<T,N> are compiler constructs, not universe types.
pub fn protocol_llvm_type(
    ty: &Type,
    universe: Option<&crate::type_universe::TypeUniverse>,
) -> String {
    if matches!(ty, Type::Slice { .. }) {
        return slice_llvm_type();
    }
    if matches!(ty, Type::Ptr(_) | Type::Vector(_, _)) {
        return "ptr".to_string();
    }
    // 2026-07-30: String uses the ptr representation (bits model).
    // 2026-07-31: Phase 3 (§8.4-D7) — String detection via the Cast.String
    // protocol property.
    // 2026-08-01 (B4): the structural is_string_like (2-int-field) check was
    // retired — protocol membership is the sole String test (rule #18; a
    // String has no fields under B0, so the structural check was false anyway).
    let is_string_protocol = universe
        .and_then(|u| ty.universe_key().and_then(|k| u.get(k)))
        .map_or(false, |rt| rt.properties.contains_key("Cast.String"));
    if is_string_protocol {
        // 2026-08-01 (B0): A String value is a ptr to a length-prefixed
        // [len][bytes] buffer. protocol_llvm_type previously claimed
        // { i64, i64 } here, which made frgn declares disagree with the
        // i64-typed call sites and i64 state slots (the split-brain). Every
        // type-claiming site now says ptr; state slots keep the i64 machine
        // word and convert via adapt_to_i64/ensure_typed_value.
        return "ptr".to_string();
    }
    if let Some(ref u) = universe {
        if let Some(rt) = ty.universe_key().and_then(|k| u.get(k)) {
            // Check protocol membership first — float types get native float/double
            if rt.properties.contains_key("Cast.Float") {
                return if rt.max_bits <= 32 {
                    "float".to_string()
                } else if rt.max_bits <= 64 {
                    "double".to_string()
                } else {
                    "i64".to_string()
                };
            }
            // Use bytes as fallback for non-protocol types
            if rt.bytes > 0 {
                return format!("i{}", rt.bytes * 8);
            }
        }
    }
    "i64".to_string()
}
