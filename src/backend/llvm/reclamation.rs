//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Consume frontend region proofs; never infer ownership from handle types.
//! 2026-11-04: unknown callables suspend inheritance. Explicit free/realloc
//! update private records, preserving borrowed storage and allocator ABI.
use crate::analysis::reclamation::ReclamationPlan;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;

pub(super) fn lower(
    module: String,
    plan: &ReclamationPlan,
    iteration_lowered: &BTreeSet<String>,
) -> String {
    // 2026-12-06: entry exports are meaningful only when frames can exist, but
    // the calls still need the runtime appended, so the gate must run whenever
    // a publisher export is declared.
    let exports_declared = !plan.publish_exports.is_empty();
    let has_scopes = plan.entry_region || plan.post_init_entry_region || !plan.regions.is_empty();
    if (!has_scopes && !exports_declared)
        || module.contains("musttail ")
        || (!has_heap_calls(&module) && !exports_declared)
    {
        return module;
    }
    let groups = EffectGroups::build(&module);
    let mut lowering = ModuleLowering {
        plan,
        groups: &groups,
        iteration_lowered,
        output: String::with_capacity(module.len()),
        mode: None,
        entry: false,
        transfer: false,
        header: None,
        iteration_closed: false,
        exports: Vec::new(),
        export_index: 0,
    };
    let mut lines = module.lines();
    while let Some(line) = lines.next() {
        if !line.starts_with("define ") {
            lowering.line(line);
            continue;
        }
        let Some(header) = definition_header(line, &mut lines) else {
            return module;
        };
        lowering.definition(&header);
    }
    lowering.output.push_str(&groups.definitions);
    for line in include_str!("reclamation.ll")
        .lines()
        .filter(|line| !line.starts_with(';'))
    {
        writeln!(lowering.output, "{line}").ok();
    }
    lowering.output
}

/// Signatures, including dynamic-dispatch thunks, may span multiple lines.
fn definition_header<'a>(
    first: &'a str,
    lines: &mut std::str::Lines<'a>,
) -> Option<std::borrow::Cow<'a, str>> {
    let mut header = std::borrow::Cow::Borrowed(first);
    loop {
        if header.trim_end().ends_with('{') {
            return Some(header);
        }
        // An inline body needs instruction-level parsing. Leave such modules alone.
        if header.trim_end().ends_with('}') {
            return None;
        }
        let next = lines.next()?;
        header.to_mut().push('\n');
        header.to_mut().push_str(next);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Region,
    PostInitRegion,
    ClosedRegion,
    /// 2026-12-05 (#223): a region scoped to the loop iterations of a
    /// loop-lowered direct self-tail recursion. The loop lowering emits the
    /// frame allocas and the per-iteration enter; this pass emits only the
    /// leave at every non-backedge return.
    Iteration,
    ClosedIteration,
    Barrier,
    Inherit,
}

struct ModuleLowering<'a> {
    plan: &'a ReclamationPlan,
    groups: &'a EffectGroups,
    /// 2026-12-05 (#223): functions this compilation actually loop-lowered.
    /// An iteration region outside this set is handled as an ordinary region
    /// (never an unscoped frame).
    iteration_lowered: &'a BTreeSet<String>,
    output: String,
    mode: Option<Mode>,
    entry: bool,
    /// 2026-12-04 (#221): the current function is a transfer region — its
    /// `ptr` result is unlinked from the frame so the caller receives it.
    transfer: bool,
    /// 2026-12-05 (#223): the current iteration region's tail-loop header
    /// label, once its definition has been seen. A branch to it AFTER the
    /// label is a loop backedge; the frame is reclaimed before the branch.
    header: Option<String>,
    /// 2026-12-05 (#223): the current iteration region is closed (its closure
    /// contains a barrier/grower), so its enter is `enter_closed`.
    iteration_closed: bool,
    /// 2026-12-06: parameter entry exports for the current definition
    /// (publisher escape partitioning). Each is (register, llvm type); the
    /// exports run at the first instruction of the body.
    exports: Vec<(String, String)>,
    /// 2026-12-06: unique suffix for the export's inttoptr temporaries.
    export_index: usize,
}

impl ModuleLowering<'_> {
    fn line(&mut self, line: &str) {
        if line == "}" {
            self.mode = None;
            self.transfer = false;
            self.header = None;
            self.iteration_closed = false;
            self.exports.clear();
        }
        if matches!(self.mode, Some(Mode::Region | Mode::PostInitRegion)) {
            super::overwrite_loop::boundary(&mut self.output, line);
        }
        self.boundaries(line);
        // 2026-12-05 (#223): a branch to the loop header AFTER the header
        // label is the loop backedge. Free the iteration frame here; the next
        // header visit re-enters it. Nothing adopted by this iteration can be
        // reachable from the backedge arguments or the eventual result (the
        // region proof), so the leave is safe. Emitting from this pass keeps
        // the enter/leave pair with the same gate that appends the runtime.
        let backedge = self
            .header
            .as_ref()
            .is_some_and(|header| line.trim() == format!("br label %{header}"));
        if backedge {
            writeln!(
                self.output,
                "  call void @__briev_region_leave(ptr %briev.region.frame)"
            )
            .ok();
        }
        // 2026-12-06 (escape partitioning): a pointer value stored into module
        // global storage outlives every frame; unlink it so no frame teardown
        // frees storage the global still references. i64 stores are skipped —
        // the global counters in the stdlib hot paths are integers, and a
        // handle reaching a global through a setter is covered by that
        // publisher's entry export.
        if self.mode.is_some() {
            if let Some(value) = global_pointer_store(line) {
                writeln!(
                    self.output,
                    "  call void @__briev_region_export(ptr {value})"
                )
                .ok();
            }
        }
        let line = if self.mode.is_some() {
            rewrite_allocator_call(line)
        } else {
            line.to_string()
        };
        writeln!(self.output, "{line}").ok();
        // The enter runs at every visit to the header; the frame allocas are
        // emitted at the first entry instruction (`emit_entry`). Only an
        // actual iteration mode enters: a loop-lowered function that is NOT an
        // iteration region (owned-carrying, carrier, wasm) has no frame.
        if is_iteration_mode(self.mode) && is_tail_header_label(&line) {
            self.header = Some(line.trim_end().trim_end_matches(':').to_string());
            if self.iteration_closed {
                writeln!(self.output, "  call void @__briev_region_enter_closed(ptr %briev.region.frame, ptr %briev.region.closed)").ok();
            } else {
                writeln!(
                    self.output,
                    "  call void @__briev_region_enter(ptr %briev.region.frame)"
                )
                .ok();
            }
        }
    }

    fn definition(&mut self, line: &str) {
        if line.split_whitespace().any(|token| token == "naked") {
            self.mode = None;
            self.entry = false;
            self.transfer = false;
            writeln!(self.output, "{line}").ok();
            return;
        }
        let name = function_name(line);
        self.mode = name.map(|name| effective_mode(self.plan, name, self.iteration_lowered));
        self.entry = self.mode.is_some_and(|mode| mode != Mode::Inherit);
        self.transfer = name.is_some_and(|name| self.plan.transfer_returns.contains(name));
        self.header = None;
        self.iteration_closed = name.is_some_and(|name| self.plan.closed_regions.contains(name));
        // 2026-12-06 (escape partitioning): a publisher whose stored values
        // are its own parameters exports them at entry, unlinking them from
        // every caller frame (see the plan field's note).
        self.exports.clear();
        if let Some(indices) = name.and_then(|name| self.plan.publish_exports.get(name)) {
            let params = parameter_registers(line);
            self.exports = indices
                .iter()
                .filter_map(|index| params.get(*index).cloned())
                .collect();
        }
        let changes_effects =
            self.entry || name.is_some_and(|name| self.plan.mutating.contains(name));
        let scoped = matches!(
            self.mode,
            Some(
                Mode::Region
                    | Mode::PostInitRegion
                    | Mode::ClosedRegion
                    | Mode::Iteration
                    | Mode::ClosedIteration
            )
        );
        let line = if scoped {
            strip_inline_attributes(line)
        } else {
            line.into()
        };
        let mut line = if changes_effects {
            self.groups.rewrite_reference(&line, scoped)
        } else {
            line
        };
        if scoped
            && !attribute_pattern()
                .captures_iter(&line)
                .any(|capture| capture.get(1).is_some())
        {
            // An aggregate return type can also contain braces.
            if let Some(body) = line.rfind('{') {
                line.insert_str(body, "noinline ");
            }
        }
        writeln!(self.output, "{line}").ok();
    }

    fn boundaries(&mut self, line: &str) {
        // An iteration region's loop can only be a defn (the tail-loop plan
        // refuses `endprogram` boundaries), so the finish marker never appears
        // in one; keep the guard anyway to avoid a double frame pop.
        let finishing = self
            .mode
            .is_some_and(|mode| !matches!(mode, Mode::Iteration | Mode::ClosedIteration));
        if self.mode == Some(Mode::PostInitRegion) && line.trim() == "; briev.global_init_complete"
        {
            writeln!(
                self.output,
                "  call void @__briev_region_restore(ptr %briev.region.frame)"
            )
            .ok();
        }
        if finishing && line.trim() == "; briev.program_end" {
            writeln!(self.output, "  call void @__briev_region_finish()").ok();
        }
        // 2026-12-06: the publisher's entry exports run before the frame
        // enter, so they see exactly the caller's frame chain.
        if !self.exports.is_empty() && is_instruction(line) {
            let exports = std::mem::take(&mut self.exports);
            for (register, ty) in exports {
                self.export_index += 1;
                if ty == "ptr" {
                    writeln!(
                        self.output,
                        "  call void @__briev_region_export(ptr {register})"
                    )
                    .ok();
                    continue;
                }
                if !ty.starts_with('i') || !ty[1..].chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                writeln!(
                    self.output,
                    "  %briev.export.{}.ptr = inttoptr {ty} {register} to ptr",
                    self.export_index
                )
                .ok();
                writeln!(
                    self.output,
                    "  call void @__briev_region_export(ptr %briev.export.{}.ptr)",
                    self.export_index
                )
                .ok();
            }
        }
        if self.entry && is_instruction(line) {
            emit_entry(&mut self.output, self.mode.unwrap(), self.iteration_closed);
            self.entry = false;
        }
        if !line.trim_start().starts_with("ret ") {
            return;
        }
        // 2026-12-04 (#221): a transfer region hands its fresh `ptr` result to
        // the caller. Re-home the value's record into the parent frame before
        // the leave, so the caller's region owns it (or it is dropped when the
        // caller has no region) — the producer's teardown must not free it.
        if self.transfer {
            if let Some(register) = returned_pointer(line) {
                writeln!(
                    self.output,
                    "  call void @__briev_region_transfer(ptr {register})"
                )
                .ok();
            }
        }
        if let Some(mode) = self.mode {
            emit_exit(&mut self.output, mode);
        }
    }
}

/// 2026-12-05 (#223): a label line for the tail-loop lowering's header
/// (`.tail_header_<n>:` at column 0). The reclamation pass places the
/// per-iteration enter after it.
fn is_tail_header_label(line: &str) -> bool {
    line.ends_with(':') && line.trim().starts_with(".tail_header_")
}

/// 2026-12-05 (#223): only the iteration modes own a per-iteration frame. A
/// loop-lowered function that is not an iteration region (owned-carrying,
/// carrier, wasm) must not enter or leave one.
fn is_iteration_mode(mode: Option<Mode>) -> bool {
    matches!(mode, Some(Mode::Iteration | Mode::ClosedIteration))
}

fn effective_mode(
    plan: &ReclamationPlan,
    name: &str,
    iteration_lowered: &BTreeSet<String>,
) -> Mode {
    // 2026-12-05 (#223): a recursive callable granted an iteration region is
    // only safe when the loop lowering actually ran. Otherwise the frontend
    // classification is demoted to its pre-#223 verdict: an activation-scoped
    // frame on a recursive callable would block tail-call elimination and
    // turn the loop into stack growth.
    if plan.iteration_regions.contains(name) && !iteration_lowered.contains(name) {
        return refused_mode(plan, name);
    }
    mode_for(plan, name, iteration_lowered)
}

fn mode_for(plan: &ReclamationPlan, name: &str, iteration_lowered: &BTreeSet<String>) -> Mode {
    // 2026-12-05 (#223): an iteration region is scoped to the loop only when
    // this compilation lowered that loop. Outside the set the ordinary region
    // handling applies (closure reasons still hold; no recursive frame).
    let iteration = plan.iteration_regions.contains(name) && iteration_lowered.contains(name);
    if iteration && plan.closed_regions.contains(name) {
        return Mode::ClosedIteration;
    }
    if plan.closed_regions.contains(name) {
        return Mode::ClosedRegion;
    }
    if name == "main" && plan.entry_region {
        return Mode::Region;
    }
    if name == "main" && plan.post_init_entry_region {
        return Mode::PostInitRegion;
    }
    if iteration && plan.regions.contains(name) {
        return Mode::Iteration;
    }
    if plan.regions.contains(name) {
        return Mode::Region;
    }
    if plan.barriers.contains(name) || !plan.known.contains(name) {
        return Mode::Barrier;
    }
    Mode::Inherit
}

/// 2026-12-05 (#223): an iteration candidate whose loop was not lowered keeps
/// its pre-#223 verdict (barrier or inherit) — never an activation-scoped
/// frame, which would block tail-call elimination on the recursion.
fn refused_mode(plan: &ReclamationPlan, name: &str) -> Mode {
    if plan.barriers.contains(name) || !plan.known.contains(name) {
        return Mode::Barrier;
    }
    Mode::Inherit
}

fn function_name(line: &str) -> Option<&str> {
    line.split_once('@')?
        .1
        .split_once('(')
        .map(|(name, _)| name)
}

/// 2026-12-04 (#221): the register a `ret ptr %value` hands back, if any.
/// Aggregate and i64 returns are not transferable by value.
fn returned_pointer(line: &str) -> Option<&str> {
    let mut parts = line.split_whitespace();
    if parts.next()? != "ret" || parts.next()? != "ptr" {
        return None;
    }
    let register = parts.next()?;
    register.starts_with('%').then_some(register)
}

/// 2026-12-06: parse a definition header's parameter list into
/// (register, llvm type) pairs, in declaration order. Aggregate and vector
/// parameters are reported with an empty type so they are skipped (their
/// values cannot be unlinked by a scalar register). Handles nested
/// parentheses in attributes (`dereferenceable(25)`), braces in aggregate
/// types, and multi-line headers.
fn parameter_registers(header: &str) -> Vec<(String, String)> {
    let Some(open) = header.find('(') else {
        return Vec::new();
    };
    let mut depth = 1i32;
    let mut end = None;
    for (offset, byte) in header[open + 1..].bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(open + 1 + offset);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(end) = end else {
        return Vec::new();
    };
    let mut registers = Vec::new();
    let mut braces = 0i32;
    let mut start = open + 1;
    let mut segments = Vec::new();
    for (offset, byte) in header[open + 1..end].bytes().enumerate() {
        match byte {
            b'{' | b'<' | b'[' => braces += 1,
            b'}' | b'>' | b']' => braces -= 1,
            b',' if braces == 0 => {
                segments.push(&header[start..open + 1 + offset]);
                start = open + 1 + offset + 1;
            }
            _ => {}
        }
    }
    segments.push(&header[start..end]);
    for segment in segments {
        let tokens: Vec<&str> = segment.split_whitespace().collect();
        let Some(register) = tokens.iter().rev().find(|token| token.starts_with('%')) else {
            continue;
        };
        let ty = match tokens.first() {
            Some(token) if *token == "ptr" => "ptr",
            Some(token)
                if token.starts_with('i') && token[1..].chars().all(|c| c.is_ascii_digit()) =>
            {
                token
            }
            _ => "",
        };
        registers.push(((*register).to_string(), ty.to_string()));
    }
    registers
}

/// 2026-12-06: the pointer value of a `store ptr %v, ptr @global`
/// instruction, if the destination is a module global (SSA values cannot be
/// spelled `@name`, so a `@` destination is always global memory).
fn global_pointer_store(line: &str) -> Option<&str> {
    let trimmed = line.trim_start();
    let rest = trimmed.strip_prefix("store ptr ")?;
    let (value, target) = rest.split_once(", ptr @")?;
    value.starts_with('%').then_some(value)
}

fn is_instruction(line: &str) -> bool {
    let line = line.split(';').next().unwrap_or("").trim();
    !line.is_empty() && !line.starts_with(';') && !line.ends_with(':')
}

#[derive(Default)]
struct EffectGroups {
    references: BTreeMap<u64, u64>,
    scoped_references: BTreeMap<u64, u64>,
    definitions: String,
}

impl EffectGroups {
    fn build(module: &str) -> Self {
        let ids: BTreeSet<_> = attribute_pattern()
            .captures_iter(module)
            .filter_map(|captures| {
                captures
                    .get(1)
                    .and_then(|id| id.as_str().parse::<u64>().ok())
            })
            .collect();
        let mut next = ids.iter().max().copied().unwrap_or(0) + 1;
        let mut result = Self::default();
        for id in &ids {
            result.references.insert(*id, next);
            result.scoped_references.insert(*id, next + 1);
            next += 2;
        }
        let mut defined = BTreeSet::new();
        let mut inside = false;
        let mut scoped = String::new();
        let mut scoped_id = 0;
        for line in module.lines() {
            let mut header = None;
            if let Some(id) = attribute_id(line) {
                defined.insert(id);
                header = Some((id, result.references[&id]));
                scoped_id = result.scoped_references[&id];
                inside = true;
            }
            if !inside {
                continue;
            }
            let mut line = strip_effect_attributes(line);
            let mut scoped_line = strip_inline_attributes(&line);
            if let Some((old, new)) = header {
                line = line.replacen(&format!("#{old}"), &format!("#{new}"), 1);
            }
            if let Some((old, _)) = header {
                scoped_line = scoped_line
                    .replacen(&format!("#{old}"), &format!("#{scoped_id}"), 1)
                    .replacen('{', "{ noinline", 1);
            }
            writeln!(result.definitions, "{line}").ok();
            writeln!(scoped, "{scoped_line}").ok();
            if line.trim_end().ends_with('}') {
                inside = false;
                result.definitions.push_str(&scoped);
                scoped.clear();
            }
        }
        for id in ids.difference(&defined) {
            result.neutral_groups(*id);
        }
        result
    }

    fn neutral_groups(&mut self, id: u64) {
        // Reserve referenced-but-undefined IDs too: assigning a new group to
        // one would silently change every old reference (including recursion).
        writeln!(self.definitions, "attributes #{id} = {{ }}").ok();
        writeln!(
            self.definitions,
            "attributes #{} = {{ }}",
            self.references[&id]
        )
        .ok();
        writeln!(
            self.definitions,
            "attributes #{} = {{ noinline }}",
            self.scoped_references[&id]
        )
        .ok();
    }

    fn rewrite_reference(&self, line: &str, scoped: bool) -> String {
        let references = if scoped {
            &self.scoped_references
        } else {
            &self.references
        };
        attribute_pattern()
            .replace_all(line, |captures: &regex::Captures<'_>| {
                let Some(id) = captures.get(1) else {
                    return captures[0].to_string();
                };
                let id = id.as_str().parse::<u64>().unwrap();
                format!("#{}", references.get(&id).unwrap_or(&id))
            })
            .into_owned()
    }
}

fn attribute_pattern() -> &'static regex::Regex {
    static REFERENCE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    REFERENCE.get_or_init(|| regex::Regex::new(r#""(?:\\.|[^"\\])*"|;[^\n]*|#([0-9]+)"#).unwrap())
}

fn attribute_id(line: &str) -> Option<u64> {
    line.strip_prefix("attributes #")?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn strip_inline_attributes(line: &str) -> String {
    // 2026-11-04: retaining a region's private frame in its own call prevents
    // an inlined TLS-visible alloca from disabling the caller's tail loop.
    // Retire noinline only with a lowering whose frame lifetime survives TCE.
    static INLINE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    INLINE
        .get_or_init(|| {
            regex::Regex::new(r#""(?:\\.|[^"\\])*"|\b(?:alwaysinline|inlinehint|noinline)\b"#)
                .unwrap()
        })
        .replace_all(line, |captures: &regex::Captures<'_>| {
            let value = captures.get(0).unwrap().as_str();
            if value.starts_with('"') {
                value.to_string()
            } else {
                String::new()
            }
        })
        .into_owned()
}

fn strip_effect_attributes(line: &str) -> String {
    // Region calls invalidate memory-effect summaries, not CPU features,
    // inlining policy or ABI. Quoted attribute values are preserved verbatim.
    static EFFECT: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let expression = r#""(?:\\.|[^"\\])*"|\bmemory\([^)]*\)|\b(?:nofree|nosync|speculatable|readnone|readonly|argmemonly|inaccessiblememonly|inaccessiblemem_or_argmemonly|nocallback)\b"#;
    EFFECT
        .get_or_init(|| regex::Regex::new(expression).unwrap())
        .replace_all(line, |captures: &regex::Captures<'_>| {
            let value = captures.get(0).unwrap().as_str();
            if value.starts_with('"') {
                value.to_string()
            } else {
                String::new()
            }
        })
        .into_owned()
}

fn allocator_pattern() -> &'static regex::Regex {
    static CALL: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    CALL.get_or_init(|| regex::Regex::new(r"^(\s*(?:%[^\s=]+ = )?(?:(?:tail|notail) )?call (?:noalias )?(?:ptr|void) )@(malloc|free|realloc)\(").unwrap())
}

fn has_heap_calls(module: &str) -> bool {
    module.lines().any(|line| {
        owned_call(line).is_some()
            || allocator_pattern()
                .captures(line)
                .is_some_and(|captures| &captures[2] == "malloc")
    })
}

fn owned_call(line: &str) -> Option<(&str, &str, &str)> {
    let call = line.strip_suffix(" ; briev.owned_return")?;
    let (register, instruction) = call.trim_start().split_once(" = ")?;
    if !register.starts_with('%') || !instruction.starts_with("call ptr @") {
        return None;
    }
    Some((
        &call[..call.len() - call.trim_start().len()],
        register,
        instruction,
    ))
}

fn rewrite_allocator_call(line: &str) -> String {
    // The encoding provider allocates outside this module. Adopt its owned
    // result at the ABI boundary, after the call and before any possible use.
    if let Some((indent, register, instruction)) = owned_call(line) {
        return format!(
            "{indent}{register}.untracked = {instruction}\n{indent}{register} = call ptr @__briev_region_adopt(ptr {register}.untracked)"
        );
    }
    allocator_pattern()
        .replace(line, |captures: &regex::Captures<'_>| {
            format!("{}@__briev_region_{}(", &captures[1], &captures[2])
        })
        .into_owned()
}

fn emit_entry(output: &mut String, mode: Mode, closed_iteration: bool) {
    match mode {
        Mode::Region | Mode::PostInitRegion => {
            writeln!(
                output,
                "  %briev.region.frame = alloca {{ ptr, ptr, ptr }}, align 8"
            )
            .ok();
            writeln!(
                output,
                "  call void @__briev_region_enter(ptr %briev.region.frame)"
            )
            .ok();
            // Keep the frame balanced even on an initializer's early exit.
            // It can adopt allocations only after the initialization boundary.
            if mode == Mode::PostInitRegion {
                writeln!(
                    output,
                    "  %briev.region.initializing = call ptr @__briev_region_suspend()"
                )
                .ok();
            }
        }
        Mode::ClosedRegion => {
            writeln!(
                output,
                "  %briev.region.frame = alloca {{ ptr, ptr, ptr }}, align 8"
            )
            .ok();
            writeln!(
                output,
                "  %briev.region.closed = alloca {{ ptr, ptr }}, align 8"
            )
            .ok();
            writeln!(output, "  call void @__briev_region_enter_closed(ptr %briev.region.frame, ptr %briev.region.closed)").ok();
        }
        // 2026-12-05 (#223): an iteration region's frame allocas live in the
        // loop's entry block (reused, never growing the stack); the enter is
        // emitted at each visit to the loop header (`line`), so it always
        // travels with the runtime append decision.
        Mode::Iteration | Mode::ClosedIteration => {
            writeln!(
                output,
                "  %briev.region.frame = alloca {{ ptr, ptr, ptr }}, align 8"
            )
            .ok();
            if closed_iteration {
                writeln!(
                    output,
                    "  %briev.region.closed = alloca {{ ptr, ptr }}, align 8"
                )
                .ok();
            }
        }
        Mode::Barrier => {
            writeln!(
                output,
                "  %briev.region.saved = call ptr @__briev_region_suspend()"
            )
            .ok();
        }
        Mode::Inherit => {}
    }
}

fn emit_exit(output: &mut String, mode: Mode) {
    match mode {
        Mode::Region
        | Mode::PostInitRegion
        | Mode::ClosedRegion
        | Mode::Iteration
        | Mode::ClosedIteration => {
            writeln!(
                output,
                "  call void @__briev_region_leave(ptr %briev.region.frame)"
            )
            .ok();
        }
        Mode::Barrier => {
            writeln!(
                output,
                "  call void @__briev_region_restore(ptr %briev.region.saved)"
            )
            .ok();
        }
        Mode::Inherit => {}
    }
}

#[cfg(test)]
pub(super) fn contains_heap_allocation(ir: &str, bytes: u64) -> bool {
    let mut implementation = false;
    let size = format!("i64 {bytes})");
    for line in ir.lines() {
        if line.starts_with("define ") {
            implementation =
                function_name(line).is_some_and(|name| name.starts_with("__briev_region_"));
        }
        if implementation {
            continue;
        }
        let normalized = line.replace("@__briev_region_malloc(", "@malloc(");
        let Some(call) = allocator_pattern().captures(&normalized) else {
            continue;
        };
        if &call[2] == "malloc" && normalized[call.get(0).unwrap().end()..].starts_with(&size) {
            return true;
        }
    }
    false
}

#[cfg(test)]
pub(super) fn permits_raw_memory(ir: &str, name: &str) -> bool {
    let name = name.trim_start_matches('@');
    let definition = ir
        .lines()
        .find(|line| line.starts_with("define ") && function_name(line) == Some(name))
        .unwrap();
    let mut effects = String::new();
    for reference in attribute_pattern()
        .captures_iter(definition)
        .filter_map(|captures| captures.get(1))
    {
        let prefix = format!("attributes #{} =", reference.as_str());
        let mut lines = ir.lines().skip_while(|line| !line.starts_with(&prefix));
        let first = lines
            .next()
            .expect("referenced attribute group must be defined");
        effects.push_str(first);
        if first.contains('}') {
            continue;
        }
        effects.push_str(
            &lines
                .take_while(|line| !line.contains('}'))
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    if effects.contains("readnone")
        || effects.contains("readonly")
        || effects.contains("argmemonly")
    {
        return false;
    }
    !effects.contains("memory(") || effects.contains("memory(readwrite)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_init_frame_is_balanced_on_initializer_and_body_exits() {
        let module = r#"declare ptr @malloc(i64)
define i32 @main(i1 %skip) {
entry:
  %global = call ptr @malloc(i64 16)
  br i1 %skip, label %early, label %body
early:
  ret i32 1
body:
  ; briev.global_init_complete
  %temporary = call ptr @malloc(i64 32)
  ret i32 0
}
"#;
        let plan = ReclamationPlan {
            post_init_entry_region: true,
            ..Default::default()
        };
        let ir = lower(module.into(), &plan, &BTreeSet::new());
        let main = ir.split_once("\n}").unwrap().0;
        let suspend = main.find("call ptr @__briev_region_suspend()").unwrap();
        let global = main.find("%global = call").unwrap();
        let resume = main
            .find("call void @__briev_region_restore(ptr %briev.region.frame)")
            .unwrap();
        let temporary = main.find("%temporary = call").unwrap();
        assert!(suspend < global && global < resume && resume < temporary);
        assert_eq!(main.matches("call void @__briev_region_leave(").count(), 2);
    }

    #[test]
    fn closed_proof_adds_an_owner_without_removing_helper_barriers() {
        let module = "declare ptr @malloc(i64)\ndefine void @outer() {\nentry:\n  call void @publish()\n  ret void\n}\ndefine void @publish() {\nentry:\n  %value = call ptr @malloc(i64 32)\n  ret void\n}\n";
        let mut plan = ReclamationPlan::default();
        plan.regions.insert("outer".into());
        plan.closed_regions.insert("outer".into());
        plan.barriers.insert("publish".into());
        let ir = lower(module.into(), &plan, &BTreeSet::new());
        assert!(ir.contains("call void @__briev_region_enter_closed(ptr %briev.region.frame, ptr %briev.region.closed)"));
        assert!(ir.contains("%briev.region.saved = call ptr @__briev_region_suspend()"));
        assert!(ir.contains("call void @__briev_region_restore(ptr %briev.region.saved)"));
        assert!(ir.contains("define void @outer() noinline"));
    }

    #[test]
    fn multiline_signature_preserves_the_aggregate_return_and_starts_tracking_in_the_body() {
        let module = "declare ptr @malloc(i64)\ndefine { i64, i64 } @owned(\ni64 %arg) {\nentry:\n  %value = call ptr @malloc(i64 %arg)\n  ret { i64, i64 } zeroinitializer\n}\n";
        let mut plan = ReclamationPlan::default();
        plan.regions.insert("owned".into());
        let ir = lower(module.into(), &plan, &BTreeSet::new());
        assert!(ir.contains("define { i64, i64 } @owned(\ni64 %arg) noinline {\nentry:\n  %briev.region.frame = alloca"));
    }

    #[test]
    fn undefined_attribute_references_cannot_collide_with_new_groups() {
        let module = r#"declare ptr @malloc(i64)
define void @owned() #1 {
entry:
  %value = call ptr @malloc(i64 8)
  ret void
}
attributes #0 = { norecurse }
"#;
        let mut plan = ReclamationPlan::default();
        plan.known.insert("owned".into());
        plan.regions.insert("owned".into());
        let lowered = lower(module.into(), &plan, &BTreeSet::new());
        assert!(lowered.contains("define void @owned() #5"));
        assert!(lowered.contains("attributes #1 = { }"));
        assert!(lowered.contains("attributes #5 = { noinline }"));
        assert!(!lowered.contains("attributes #5 = { norecurse"));
    }
    #[test]
    fn pure_attributes_and_quoted_values_survive_scoped_cloning() {
        let module = "declare ptr @malloc(i64)\ndefine i64 @pure() #0 {\nentry:\n  ret i64 1\n}\ndefine void @owned() #0 {\nentry:\n  %value = call ptr @malloc(i64 8)\n  ret void\n}\nattributes #0 = { alwaysinline nounwind memory(none) \"custom\"=\"#1 nofree\" }\n";
        let mut plan = ReclamationPlan::default();
        plan.known.extend(["pure".into(), "owned".into()]);
        plan.regions.insert("owned".into());
        let lowered = lower(module.into(), &plan, &BTreeSet::new());
        assert!(lowered.contains("define i64 @pure() #0"));
        assert!(lowered.contains("attributes #0 = { alwaysinline nounwind memory(none)"));
        assert!(lowered.contains("define void @owned() #2"));
        assert!(lowered.contains("attributes #2 = { noinline"));
        assert_eq!(lowered.matches("\"custom\"=\"#1 nofree\"").count(), 3);
    }

    #[test]
    fn allocator_text_alone_does_not_enable_regions() {
        let module = "@message = constant [17 x i8] c\"call ptr @malloc(\"\n";
        let mut plan = ReclamationPlan::default();
        plan.regions.insert("owned".into());
        assert_eq!(lower(module.into(), &plan, &BTreeSet::new()), module);
    }
    #[test]
    fn an_unlowered_iteration_region_keeps_the_recursive_refusal() {
        // 2026-12-05 (#223): the iteration frame is only safe when the loop
        // lowering ran. A frontend iteration region the backend did not lower
        // must fall back to INHERIT (no activation-scoped frame: an alloca on
        // a recursive callable blocks LLVM TCE).
        let module = "declare ptr @malloc(i64)\ndefine i64 @iter(i64 %i) {\nentry:\n  %value = call ptr @malloc(i64 8)\n  %r = call i64 @iter(i64 %i)\n  ret i64 %r\n}\n";
        let mut plan = ReclamationPlan::default();
        plan.known.insert("iter".into());
        plan.regions.insert("iter".into());
        plan.closed_regions.insert("iter".into());
        plan.iteration_regions.insert("iter".into());
        let unlowered = lower(module.into(), &plan, &BTreeSet::new());
        let unlowered_body = unlowered
            .split("define i64 @iter")
            .nth(1)
            .and_then(|rest| rest.split("\n}").next())
            .expect("iter body");
        assert!(
            !unlowered_body.contains("__briev_region_enter"),
            "{unlowered}"
        );
        assert!(
            !unlowered_body.contains("__briev_region_leave"),
            "{unlowered}"
        );
        assert!(
            !unlowered_body.contains("%briev.region.frame"),
            "{unlowered}"
        );
    }

    #[test]
    fn a_non_iteration_loop_lowering_gets_no_frame() {
        // 2026-12-05 (#223): owned-carrying / carrier loop lowerings keep
        // their own per-backedge destruction and are NOT iteration regions.
        // The textual pass must not enter a frame for them (no alloca exists,
        // and the enter would be undefined).
        let module = "declare ptr @malloc(i64)\ndefine i64 @iter(i64 %i) {\nentry:\n  %tpsl0 = alloca i64, align 8\n  br label %.tail_header_0\n.tail_header_0:\n  %v = load i64, ptr %tpsl0\n  br label %base\nbase:\n  ret i64 %v\n}\n";
        let mut plan = ReclamationPlan::default();
        plan.known.insert("iter".into());
        let lowered = lower(module.into(), &plan, &BTreeSet::new());
        let body = lowered
            .split("define i64 @iter")
            .nth(1)
            .and_then(|rest| rest.split("\n}").next())
            .expect("iter body");
        assert!(!body.contains("__briev_region_enter"), "{body}");
        assert!(!body.contains("__briev_region_leave"), "{body}");
    }

    #[test]
    fn a_loop_lowered_iteration_region_enters_at_the_header_and_leaves_at_the_backedge() {
        // 2026-12-05 (#223): the frame allocas sit in the loop's entry block,
        // the enter runs after the tail-loop header label, and the backedge
        // and base-case return both leave. Emission lives in this pass so a
        // skipped pass (library mode / custom encoding / bad bootstrap) never
        // leaves region calls undefined.
        let module = "declare ptr @malloc(i64)\ndefine i64 @iter(i64 %i) {\nentry:\n  %tpsl0 = alloca i64, align 8\n  br label %.tail_header_0\n.tail_header_0:\n  %v = load i64, ptr %tpsl0\n  %c = icmp sge i64 %v, %i\n  br i1 %c, label %base, label %body\nbase:\n  ret i64 %v\nbody:\n  %value = call ptr @malloc(i64 8)\n  store i64 %i, ptr %tpsl0\n  br label %.tail_header_0\n}\n";
        let mut plan = ReclamationPlan::default();
        plan.known.insert("iter".into());
        plan.regions.insert("iter".into());
        plan.closed_regions.insert("iter".into());
        plan.iteration_regions.insert("iter".into());
        let lowered_set: BTreeSet<String> = ["iter".to_string()].into_iter().collect();
        let lowered = lower(module.into(), &plan, &lowered_set);
        let body = lowered
            .split("define i64 @iter")
            .nth(1)
            .and_then(|rest| rest.split("\n}").next())
            .expect("iter body");
        let header = body.find(".tail_header_0:").expect("header label");
        assert!(!body[..header].contains("__briev_region_enter"), "{body}");
        assert!(
            !body[..header].contains("__briev_region_leave"),
            "the prologue branch must not leave:\n{body}"
        );
        assert!(
            body[..header].contains("%briev.region.frame = alloca"),
            "the frame allocas belong to the loop entry block:\n{body}"
        );
        assert!(
            body[header..]
                .contains("call void @__briev_region_enter_closed(ptr %briev.region.frame, ptr %briev.region.closed)"),
            "the closed enter runs at the header:\n{body}"
        );
        assert!(
            body.contains(
                "call void @__briev_region_leave(ptr %briev.region.frame)\n  br label %.tail_header_0"
            ),
            "the backedge leaves before branching:\n{body}"
        );
        assert!(
            body.contains("call void @__briev_region_leave(ptr %briev.region.frame)\n  ret i64 %v"),
            "the base-case return leaves:\n{body}"
        );
    }

    #[test]
    fn rewriting_allocator_calls_preserves_constants_and_inline_assembly() {
        assert_eq!(
            rewrite_allocator_call("  %value = call ptr @malloc(i64 32)"),
            "  %value = call ptr @__briev_region_malloc(i64 32)"
        );
        let assembly = "  call void asm sideeffect \"call ptr @malloc(\", \"\"()";
        assert_eq!(rewrite_allocator_call(assembly), assembly);
        let constant = "@message = constant [17 x i8] c\"call ptr @malloc(\"";
        assert_eq!(rewrite_allocator_call(constant), constant);
    }

    #[test]
    fn allocator_effects_preserve_target_and_inlining_attributes() {
        let group = "attributes #2 = { nofree nosync nounwind alwaysinline memory(argmem: read) \"target-cpu\"=\"x86-64\" }";
        let rewritten = strip_effect_attributes(group);
        assert!(!rewritten.contains("nofree"));
        assert!(!rewritten.contains("memory("));
        assert!(rewritten.contains("nounwind alwaysinline"));
        assert!(rewritten.contains("\"target-cpu\"=\"x86-64\""));
    }

    #[test]
    fn a_publisher_export_unlinks_its_parameter_at_entry() {
        // 2026-12-06 (escape partitioning): `set_request(v) { st.request = v }`
        // stores its own parameter into its receiver. The entry export unlinks
        // the value's record from the caller's frame, so the receiver (state)
        // keeps it and the caller's frame frees only its own transients.
        let module = "declare ptr @malloc(i64)\ndefine void @publish(ptr noundef dereferenceable(25) align 8 %st, ptr %v) {\nentry:\n  %slot = getelementptr i8, ptr %st, i64 8\n  store ptr %v, ptr %slot\n  ret void\n}\n";
        let mut plan = ReclamationPlan::default();
        plan.known.insert("publish".into());
        plan.publish_exports
            .entry("publish".into())
            .or_default()
            .insert(1);
        let ir = lower(module.into(), &plan, &BTreeSet::new());
        let body = ir
            .split("define void @publish")
            .nth(1)
            .expect("publish body");
        assert!(
            body.contains("call void @__briev_region_export(ptr %v)"),
            "{ir}"
        );
    }

    #[test]
    fn an_integer_parameter_export_converts_before_unlinking() {
        // An i64 handle is the box/collection pointer; the runtime record holds
        // the raw allocation pointer, so the export sees the same bits.
        let module =
            "declare ptr @malloc(i64)\ndefine void @publish(i64 %h) {\nentry:\n  ret void\n}\n";
        let mut plan = ReclamationPlan::default();
        plan.known.insert("publish".into());
        plan.publish_exports
            .entry("publish".into())
            .or_default()
            .insert(0);
        let ir = lower(module.into(), &plan, &BTreeSet::new());
        let body = ir
            .split("define void @publish")
            .nth(1)
            .expect("publish body");
        let convert = body.find("inttoptr i64 %h to ptr").expect("inttoptr");
        let export = body
            .find("call void @__briev_region_export(ptr %briev.export.")
            .expect("export");
        assert!(convert < export, "{ir}");
    }

    #[test]
    fn a_module_global_pointer_store_exports_the_value_first() {
        // A value stored into module-global storage outlives every frame.
        let module = "declare ptr @malloc(i64)\n@held = global ptr null\ndefine void @keep() {\nentry:\n  %v = call ptr @malloc(i64 8)\n  store ptr %v, ptr @held\n  ret void\n}\n";
        let mut plan = ReclamationPlan::default();
        plan.known.insert("keep".into());
        plan.regions.insert("keep".into());
        let ir = lower(module.into(), &plan, &BTreeSet::new());
        let body = ir.split("define void @keep").nth(1).expect("keep body");
        let export = body
            .find("call void @__briev_region_export(ptr %v)")
            .expect("global store export");
        let store = body.find("store ptr %v, ptr @held").expect("global store");
        assert!(export < store, "the export must precede the store:\n{ir}");
    }

    #[test]
    fn parameter_registers_handle_multiline_aggregate_signatures() {
        let header = "define { i64, i64 } @f(\nptr noundef align 8 %a,\ni64 %b) {";
        let params = parameter_registers(header);
        assert_eq!(params.len(), 2);
        assert_eq!(params[0].0, "%a");
        assert_eq!(params[1].0, "%b");
        assert_eq!(params[1].1, "i64");
    }
}
