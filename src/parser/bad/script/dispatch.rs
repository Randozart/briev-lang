//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Runtime probes are explicit calls. The internal dotted name cannot
//! collide with a script definition, which requires a simple identifier.
use super::{BadOperand, BadTopLevel, Script, Span, functions::Functions};

pub(super) const HELPER: &str = "runtime.write";

pub(super) fn helper(family: &str, name: &str) -> Result<BadTopLevel, String> {
    let source = match name {
        HELPER => include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/std/bad/prefetch.bad")),
        _ => include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/std/bad/packed.bad")),
    };
    let program =
        crate::parser::bad::parse_bad(source).map_err(|e| format!("std/bad helper {name}: {e}"))?;
    if name != HELPER {
        return super::packed::helper(family, name, program.items)
            .ok_or_else(|| format!("missing {name} helper for {family}"));
    }
    let label = format!("__bad_fn_{name}");
    program.items.into_iter().find(|item| {
        matches!(item,BadTopLevel::RawBlock(b) if b.target==family && b.name.as_ref()==Some(&label))
    }).ok_or_else(||format!("missing {name} helper for {family}"))
}

pub(super) fn recipe(family: &str, op: &str) -> Option<&'static str> {
    match (family, op) {
        ("x86_64", "prefetchwrite") => Some("CPUID.80000001H:ECX[8] → prefetchw"),
        ("riscv64", "prefetchwrite") => Some("riscv_hwprobe IMA_EXT_0[60] → prefetch.w"),
        _ => None,
    }
}

pub(super) fn lower(
    functions: &mut Functions<'_>,
    script: &mut Script,
    query: bool,
    arg: &str,
    span: Span,
) -> Result<(), String> {
    let base = if query {
        BadOperand::Int(0)
    } else {
        script.hint_address(arg, true, span)?
    };
    let args = vec![base, BadOperand::Int(i64::from(!query))];
    let value = functions.call(script, HELPER, args, span)?;
    if query {
        script.write(arg, ("mov", 64), vec![value], span)?;
    }
    Ok(())
}
