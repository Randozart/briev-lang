//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! 2027-01-01. A repeated alloca consumes stack until the function returns.
//! Place private scalar storage in the entry block, leaving every initializer
//! in place. Retire this pass when all emitters build structured LLVM blocks
//! with allocation placement and use lists.

use std::collections::HashSet;

/// Work on complete functions so even late address uses veto reuse. Preserve
/// source order, including for two different bindings with the same spelling.
pub(super) fn place(module: String, target: &str) -> String {
    if !target.starts_with("wasm32") {
        return module;
    }
    let mut result = String::with_capacity(module.len());
    let mut start = None;
    let mut offset = 0;
    for line in module.split_inclusive('\n') {
        if start.is_none() && line.starts_with("define ") && line.trim_end().ends_with('{') {
            start = Some(offset);
        }
        offset += line.len();
        match start {
            None => result.push_str(line),
            Some(begin) if line.trim() == "}" => {
                emit_function(&module[begin..offset], &mut result);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(begin) = start {
        result.push_str(&module[begin..]);
    }
    result
}

fn emit_function(function: &str, out: &mut String) {
    let mut lines = function.split_inclusive('\n');
    let header = lines.next().unwrap_or_default();
    let entry = lines.next().unwrap_or_default();
    if !header.trim_end().ends_with('{') || entry.trim() != "entry:" {
        out.push_str(function);
        return;
    }
    let body = &function[header.len() + entry.len()..];
    let slots = private_slots(body);
    if slots.is_empty() {
        out.push_str(function);
        return;
    }
    out.push_str(header);
    out.push_str(entry);
    let mut remaining = String::with_capacity(body.len());
    for line in body.split_inclusive('\n') {
        if scalar_slot(line).is_some_and(|slot| slots.contains(slot)) {
            out.push_str(line);
        } else {
            remaining.push_str(line);
        }
    }
    out.push_str(&remaining);
}

/// Accept only fixed scalar slots with an unconditional first store in the
/// defining block. Unknown uses (including calls, pointer casts and volatile
/// accesses) retain their original per-execution allocation.
fn private_slots(body: &str) -> HashSet<&str> {
    let mut slots: HashSet<_> = body
        .lines()
        .zip(body.lines().skip(1))
        .filter_map(|(line, next)| {
            let slot = scalar_slot(line)?;
            (next.trim_start().starts_with("store ") && direct_pointer(next) == Some(slot))
                .then_some(slot)
        })
        .collect();
    if slots.is_empty() {
        return slots;
    }
    for line in body.lines() {
        reject_observable_uses(line, &mut slots);
    }
    slots
}

// Count each register occurrence, including a slot stored into itself.
// LLVM also accepts quoted identifiers. Decline the entire candidate set
// on unfamiliar quoting rather than overlook an aliased spelling.
fn reject_observable_uses(line: &str, slots: &mut HashSet<&str>) {
    if line.contains("%\"") {
        slots.clear();
        return;
    }
    let mut allowed = scalar_slot(line).or_else(|| direct_pointer(line));
    for (start, _) in line.match_indices('%') {
        let name = line[start..]
            .split(|c: char| !c.is_ascii_alphanumeric() && !"%_.$-".contains(c))
            .next()
            .unwrap_or_default();
        if Some(name) == allowed {
            allowed = None;
        } else {
            slots.remove(name);
        }
    }
}

fn scalar_slot(line: &str) -> Option<&str> {
    let (slot, ty) = line.trim().split_once(" = alloca ")?;
    let ty = ty.strip_suffix(", align 8").unwrap_or(ty);
    let scalar = ty == "ptr"
        || super::int_width(ty)
            .or_else(|| super::fp_width(ty))
            .is_some_and(|bits| bits <= 64);
    (scalar && slot.starts_with("%t") && slot[2..].bytes().all(|b| b.is_ascii_digit()))
        .then_some(slot)
}

fn direct_pointer(line: &str) -> Option<&str> {
    let line = line.trim();
    let operands = line
        .strip_prefix("store ")
        .or_else(|| line.split_once(" = load ").map(|(_, s)| s))?;
    if operands.starts_with("volatile ") || operands.starts_with("atomic ") {
        return None;
    }
    let (_, ptr) = operands.split_once(", ptr ")?;
    ptr.split(',').next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_direct_initialized_slots_move() {
        let ir = "define void @step(i32 %n) {
entry:
  br label %body
body:
  %t1 = alloca i32
  store i32 %n, ptr %t1
  %t10 = alloca i32
  store i32 0, ptr %t10
  call void @observe(ptr %t10)
  %t2 = alloca i32, i32 %n
  store i32 0, ptr %t2
  %t3 = alloca ptr
  store ptr %t3, ptr %t3
  %t4 = alloca i32
  store i32 0, ptr %t4
  %v = load volatile i32, ptr %t4
  %t5 = alloca i32
  store i32 0, ptr %t5
  %addr = ptrtoint ptr %t5 to i32
  %t6 = alloca i32
  %old = load i32, ptr %t6
  ret void
}
";
        let fixed = place(ir.into(), "wasm32-unknown-wasi");
        let (entry, body) = fixed.split_once("body:").unwrap();
        assert_eq!(entry.matches("alloca").count(), 1);
        assert!(entry.contains("%t1 = alloca i32"));
        assert!(body.contains("store i32 %n, ptr %t1"));
        for name in ["%t10", "%t2", "%t3", "%t4", "%t5", "%t6"] {
            assert!(body.contains(&format!("{name} = alloca ")), "{name} moved");
        }
        assert_eq!(place(ir.into(), "x86_64-unknown-linux-gnu"), ir);
    }
}
