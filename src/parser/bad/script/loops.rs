//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Each iteration enters through the same virtual homes. Only the taken
//! edge writes those homes, so the exit retains its own live values.
use super::{BadBodyItem, BadLocal, BadOperand, Script, Span, instr, split_ws};
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Rules = BTreeMap<String, BTreeSet<String>>;
pub(super) type Headers = BTreeMap<String, Rules>;

// All leading placement directives read the same incoming state.
// Delay restoration of names they replace so permutations can be staged.
pub(super) fn replacements(lines: &[(usize, &str, usize)]) -> BTreeSet<String> {
    lines
        .iter()
        .flat_map(|(_, text, _)| text.split(';'))
        .map(str::trim)
        .map_while(|piece| {
            let (word, args) = split_ws(piece);
            match word {
                "pin" if !args.ends_with('{') => args.split(['=', '(']).next().map(str::trim),
                "unpin" => Some(args),
                _ => None,
            }
        })
        .map(str::to_owned)
        .collect()
}

pub(super) fn discover(lines: &[(usize, &str, usize)]) -> Headers {
    let mut seen = BTreeSet::new();
    let mut headers = Headers::new();
    for &(_, text, _) in lines {
        if let Some(name) = text.strip_suffix(':') {
            seen.insert(name);
            continue;
        }
        let (word, args) = split_ws(text);
        if super::flow::arity(&word.to_ascii_lowercase()).is_none() {
            continue;
        }
        let name = args.rsplit(',').next().unwrap_or_default().trim();
        if seen.contains(name) {
            headers.entry(name.into()).or_default();
        }
    }
    headers
}

// Invert the test to jump past the entire transfer on the exit path.
fn inverse(op: &str) -> &'static str {
    match op {
        "jz" => "jnz",
        "jnz" => "jz",
        "jeq" => "jne",
        "jne" => "jeq",
        "jlt" => "jge",
        "jge" => "jlt",
        "jle" => "jgt",
        "jgt" => "jle",
        "jlo" => "jhs",
        "jhs" => "jlo",
        "jls" => "jhi",
        "jhi" => "jls",
        _ => unreachable!("only conditional script branches have inverses"),
    }
}

pub(super) fn guard(
    s: &mut Script,
    op: &str,
    mut operands: Vec<BadOperand>,
    span: Span,
) -> Option<BadBodyItem> {
    if op == "jmp" {
        return None;
    }
    let name = format!("{}exit_{}", s.namespace, s.body.len());
    operands.push(BadOperand::Name(format!(".{name}")));
    s.body.push(instr(inverse(op), operands, span));
    Some(BadBodyItem::Local(BadLocal { name, span }))
}

// Accumulate all incoming placements, including the absence of a rule.
// A later pass may add a conflict but cannot erase one already observed.
pub(super) fn merge(rules: &mut Rules, other: &Rules) {
    for (name, choices) in rules.iter_mut() {
        if !other.contains_key(name) {
            choices.insert("free".into());
        }
    }
    for (name, choices) in other {
        rules
            .entry(name.clone())
            .or_insert_with(|| BTreeSet::from(["free".into()]))
            .extend(choices.iter().cloned());
    }
}
