//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Fixed-width operations have an exact byte extent even when split across
//! narrower instructions. Queries describe one full-width arithmetic op.
use super::{BadOperand, Script, Span, functions::Functions, split_ws};

#[derive(serde::Serialize)]
pub(crate) struct Decision {
    pub line: usize,
    pub lanes: usize,
    pub request: &'static str,
    pub recipe: &'static str,
}

pub(super) struct Request<'a> {
    mode: &'static str,
    lanes: usize,
    args: &'a str,
}

pub(super) fn parse(piece: &str) -> Option<Request<'_>> {
    let (word, rest) = split_ws(piece);
    let (mode, op, args) = match word.to_ascii_lowercase().as_str() {
        "has" | "has.runtime" => {
            let (dst, op) = rest.split_once(',')?;
            let mode = if word.eq_ignore_ascii_case("has") {
                "query"
            } else {
                "runtime query"
            };
            (mode, op.trim(), dst.trim())
        }
        "require" | "dispatch" => {
            let (op, args) = split_ws(rest);
            let mode = if word.eq_ignore_ascii_case("require") {
                "required"
            } else {
                "dispatch"
            };
            (mode, op, args)
        }
        _ => ("portable", word, rest),
    };
    let lanes = match op.to_ascii_lowercase().as_str() {
        "add.4x32" => 4,
        "add.8x32" => 8,
        _ => return None,
    };
    Some(Request { mode, lanes, args })
}

fn baseline(family: &str, lanes: usize) -> &'static str {
    match (family, lanes) {
        ("x86_64", 4) => "SSE2 paddd",
        ("x86_64", _) => "2 × SSE2 paddd",
        ("aarch64", 4) => "NEON add .4s",
        ("aarch64", _) => "2 × NEON add .4s",
        _ => "scalar RV64 addw per lane",
    }
}

fn operands(script: &mut Script, request: &Request<'_>) -> Result<Vec<BadOperand>, String> {
    let mut args = request.args.split(',');
    let bytes = request.lanes * 4;
    let (Some(dst), Some(a), Some(b), None) = (args.next(), args.next(), args.next(), args.next())
    else {
        return Err("use ADD.4x32 [destination], [left], [right]".into());
    };
    Ok(vec![
        script.packed_pointer(dst, true, bytes)?,
        script.packed_pointer(a, false, bytes)?,
        script.packed_pointer(b, false, bytes)?,
    ])
}

pub(super) fn lower(
    functions: &mut Functions<'_>,
    script: &mut Script,
    request: Request<'_>,
    span: Span,
) -> Result<(), String> {
    if !functions.imports.simd() {
        return Err("packed addition requires import std.simd before data".into());
    }
    if *script.numbered.get_or_insert(false) {
        return Err("packed operations use ABI calls. Use symbolic registers".into());
    }
    let recipe = select(functions, script, &request, span)?;
    let Request { mode, lanes, .. } = request;
    functions.calls.packed.insert(
        span.start,
        Decision {
            line: span.line,
            lanes,
            request: mode,
            recipe,
        },
    );
    Ok(())
}

fn select(
    functions: &mut Functions<'_>,
    script: &mut Script,
    request: &Request<'_>,
    span: Span,
) -> Result<&'static str, String> {
    let Request { mode, lanes, args } = *request;
    let native = matches!((functions.family, lanes), ("x86_64" | "aarch64", 4));
    if mode == "required" && !native {
        return Err(format!(
            "{} has no single baseline ADD.{lanes}x32 instruction. Remove REQUIRE to allow splitting or scalar lanes",
            functions.family
        ));
    }
    if matches!(
        (mode, lanes, functions.family),
        ("dispatch" | "runtime query", 8, "x86_64")
    ) {
        return runtime8(functions, script, request, span);
    }
    if matches!(mode, "query" | "runtime query") {
        script.write(
            args,
            ("mov", 64),
            vec![BadOperand::Int(native.into())],
            span,
        )?;
        return Ok(if native { "available" } else { "unavailable" });
    }
    let inputs = operands(script, request)?;
    functions.call(script, &format!("packed.add{lanes}"), inputs, span)?;
    Ok(baseline(functions.family, lanes))
}

fn runtime8(
    functions: &mut Functions<'_>,
    script: &mut Script,
    request: &Request<'_>,
    span: Span,
) -> Result<&'static str, String> {
    let query = request.mode == "runtime query";
    let mut inputs = if query {
        vec![BadOperand::Int(0); 3]
    } else {
        operands(script, request)?
    };
    inputs.push(BadOperand::Int(query.into()));
    let result = functions.call(script, "packed.runtime8", inputs, span)?;
    if query {
        script.write(request.args, ("mov", 64), vec![result], span)?;
        return Ok("AVX2 probe (CPUID and XCR0)");
    }
    Ok("AVX2 vpaddd if CPUID and XCR0 permit, otherwise 2 × SSE2 paddd")
}
