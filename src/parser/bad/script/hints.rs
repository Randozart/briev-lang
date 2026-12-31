//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Script hints and their capability queries share the exact core recipe.
//! Cross-compilation never consults the build host's CPU.
use super::{BadOperand, Script, Span, dispatch, functions::Functions, instr, split_ws};

#[derive(serde::Serialize)]
pub(crate) struct Decision {
    pub line: usize,
    pub operation: &'static str,
    pub request: &'static str,
    pub recipe: Option<String>,
    pub outcome: &'static str,
}

fn operation(word: &str) -> Result<&'static str, String> {
    match word.to_ascii_lowercase().as_str() {
        "prefetch" | "prefetch.l1" => Ok("prefetchl1"),
        "prefetch.l2" => Ok("prefetchl2"),
        "prefetch.write" => Ok("prefetchwrite"),
        _ => Err(format!(
            "unknown hint {word}. Choose PREFETCH, PREFETCH.L1, PREFETCH.L2 or PREFETCH.write"
        )),
    }
}

pub(super) fn recognizes(word: &str) -> bool {
    let op = word.split('.').next().unwrap_or_default();
    matches!(
        op.to_ascii_lowercase().as_str(),
        "prefetch" | "has" | "require" | "dispatch"
    )
}

fn request(piece: &str) -> Result<(&'static str, &'static str, &str), String> {
    let (word, rest) = split_ws(piece);
    let key = word.to_ascii_lowercase();
    Ok(match key.as_str() {
        "has" | "has.runtime" => {
            let (dst, query) = rest
                .split_once(',')
                .ok_or("use HAS destination, PREFETCH.L1")?;
            (
                if key == "has" {
                    "query"
                } else {
                    "runtime query"
                },
                operation(query.trim())?,
                dst.trim(),
            )
        }
        "require" | "dispatch" => {
            let (kind, address) = split_ws(rest);
            (
                if key == "require" {
                    "required"
                } else {
                    "dispatch"
                },
                operation(kind)?,
                address,
            )
        }
        _ => ("optional", operation(word)?, rest),
    })
}

pub(super) fn lower(
    functions: &mut Functions<'_>,
    script: &mut Script,
    piece: &str,
    span: Span,
) -> Result<(), String> {
    let (request, op, arg) = request(piece)?;
    let family = functions.family;
    let mut recipe = functions
        .isa
        .lookup(op, family)
        .map(|row| row.reg_form.clone());
    let runtime = matches!(request, "runtime query" | "dispatch");
    if runtime && *script.numbered.get_or_insert(false) {
        return Err("runtime dispatch requires symbolic names. Replace numbered registers".into());
    }
    let probe = dispatch::recipe(family, op).filter(|_| runtime && recipe.is_none());
    let outcome = if let Some(probe) = probe {
        let query = request == "runtime query";
        dispatch::lower(functions, script, query, arg, span)?;
        recipe = Some(probe.into());
        if query { "runtime probe" } else { "guarded" }
    } else {
        baseline(script, (request, op, arg), span, family, recipe.is_some())?
    };
    functions.calls.hints.insert(
        span.start,
        Decision {
            line: span.line,
            operation: op,
            request,
            recipe,
            outcome,
        },
    );
    Ok(())
}

fn baseline(
    script: &mut Script,
    (request, op, arg): (&str, &str, &str),
    span: Span,
    family: &str,
    available: bool,
) -> Result<&'static str, String> {
    Ok(match (request, available) {
        ("query" | "runtime query", available) => {
            script.write(
                arg,
                ("mov", 64),
                vec![BadOperand::Int(available.into())],
                span,
            )?;
            if available {
                "available"
            } else {
                "unavailable"
            }
        }
        ("required", false) => {
            return Err(format!(
                "{family} has no baseline {op} recipe. Remove REQUIRE to allow omission"
            ));
        }
        (_, available) => {
            let start = script.body.len();
            let base = script.hint_address(arg, op == "prefetchwrite", span)?;
            if available {
                script.body.push(instr(op, vec![base], span));
                "emitted"
            } else {
                // Address expressions are pure. Preserve name and range checks,
                // but discard the address temporaries along with the hint.
                script.body.truncate(start);
                "omitted"
            }
        }
    })
}
