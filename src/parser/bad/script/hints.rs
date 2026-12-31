//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Script hints and their capability queries share the exact core recipe.
//! Cross-compilation never consults the build host's CPU.
use super::{BadOperand, Calls, Script, Span, instr, split_ws};
use crate::backend::bad::registry::BadIsa;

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
        "prefetch" | "has" | "require"
    )
}

pub(super) fn lower(
    script: &mut Script,
    piece: &str,
    span: Span,
    target: (&BadIsa, &str),
    calls: &mut Calls,
) -> Result<(), String> {
    let (word, rest) = split_ws(piece);
    let (request, op, arg) = match word.to_ascii_lowercase().as_str() {
        "has" => {
            let (dst, query) = rest
                .split_once(',')
                .ok_or("use HAS destination, PREFETCH.L1")?;
            ("query", operation(query.trim())?, dst.trim())
        }
        "require" => {
            let (kind, address) = split_ws(rest);
            ("required", operation(kind)?, address)
        }
        _ => ("optional", operation(word)?, rest),
    };
    let (isa, family) = target;
    let recipe = isa.lookup(op, family).map(|row| row.reg_form.clone());
    let outcome = match (request, recipe.is_some()) {
        ("query", available) => {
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
    };
    calls.hints.insert(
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
