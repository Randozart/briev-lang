//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Identify each label by its enclosing opener, not just its nesting depth.
//! An edge may leave ancestors but cannot enter a sibling's placement.
use super::split_ws;
use std::collections::BTreeMap;

pub(super) fn opens(text: &str) -> bool {
    split_ws(text).0 == "pin" && text.ends_with('{')
}

pub(super) fn labels(lines: &[(usize, &str, usize)]) -> Result<BTreeMap<String, usize>, String> {
    let mut scopes = Vec::new();
    let mut labels = BTreeMap::new();
    for &(_, text, line) in lines {
        if let Some(name) = text.strip_suffix(':') {
            labels.insert(name.into(), scopes.last().copied().unwrap_or(0));
            continue;
        }
        if text == "}" {
            scopes.pop();
            continue;
        }
        if text.contains(';') && text.contains('{') {
            return Err(format!("line {line}: put the scoped pin on its own line"));
        }
        if opens(text) {
            scopes.push(line);
        }
    }
    Ok(labels)
}

// A private definition can contain nested pin scopes before its final RET.
pub(super) fn definition_end(lines: &[(usize, &str, usize)]) -> Option<usize> {
    let mut depth = 0;
    for (i, &(_, text, _)) in lines.iter().enumerate().skip(1) {
        if opens(text) {
            depth += 1;
        }
        if text != "}" {
            continue;
        }
        if depth == 0 {
            return Some(i);
        }
        depth -= 1;
    }
    None
}
