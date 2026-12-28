// ── .bad lowerer — defn expansion, exception resolution, register map ──
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
// 2026-09-21 (bad-dialect plan): lowers a parsed .bad program to target
// assembly text. All target knowledge comes from the two config
// registries; this module only interprets rows (Rule 15 — no type or
// vocabulary knowledge; the ISA table IS the data).
//
// Lowering order per instruction:
//   1. defn call → inline expansion (cycle-guarded, depth-capped)
//   2. attached exception matching the target family → raw emission
//   3. core ISA universal lowering (reg/imm form pick) → substitution
//   4. otherwise → loud what/why/fix error
//
// To undo: delete this module with the rest of src/backend/bad/.

mod constraints;
mod liveness;
mod parallel;

use super::comptime;
use super::contracts;
use super::registry::{BadIsa, BadRegisters, LoweringForm};
use crate::ast::bad::*;
use crate::parser::bad::parse_bad;
use std::collections::HashMap;

/// Max defn expansion depth (mutual-recursion guard). 64 matches the
/// `--optimize-budget` spirit: deep expansion is an authoring error.
const MAX_EXPANSION_DEPTH: usize = 64;

/// The FP literal pool: insertion-ordered entries + a bits index.
#[derive(Default)]
struct FloatPool {
    entries: Vec<(String, String)>,
    index: HashMap<u64, String>,
}

impl FloatPool {
    fn intern(&mut self, text: &str) -> String {
        let bits = text.parse::<f64>().unwrap_or(0.0).to_bits();
        if let Some(label) = self.index.get(&bits) {
            return label.clone();
        }
        let label = format!(".Lfloat_{}", self.entries.len());
        self.entries.push((label.clone(), text.to_string()));
        self.index.insert(bits, label.clone());
        label
    }
}

enum Temporary {
    Input(usize),
    Result,
}

pub struct Lowerer<'a> {
    isa: &'a BadIsa,
    regs: &'a BadRegisters,
    family: String,
    defns: HashMap<String, BadDefn>,
    aliases: HashMap<String, String>,
    /// `.const NAME expr` raw expressions — evaluated lazily (forward
    /// refs OK), cycle-guarded.
    consts: HashMap<String, String>,
    /// Sequential `.struct` field layout, computed after pass 1.
    structs: Vec<StructField>,
    /// The open `.struct` block, for `.field` context.
    current_struct: Option<String>,
    /// Enclosing global label — scopes local labels (`.loop:` / `local loop:`).
    current_label: Option<String>,
    /// Local label names in the body currently being emitted. Plain
    /// references (`jmp loop`) resolve through this set before falling
    /// back to a global label/symbol.
    current_locals: std::collections::HashSet<String>,
    /// Per-defn expansion counters (hygienic local-label gensym).
    defn_calls: HashMap<String, usize>,
    /// The active defn expansion scope, when inside one.
    local_scope: Option<String>,
    /// Global label names — `.export` targets must exist.
    label_names: std::collections::HashSet<String>,
    /// Import resolution root (the importing file's directory).
    base_dir: Option<std::path::PathBuf>,
    /// Canonicalized import paths already expanded (cycle guard).
    visited: std::collections::HashSet<std::path::PathBuf>,
    /// Depth-first flattened items: imported files expand at their
    /// `import` line, so pass 1 / pass 2 see them in source order.
    emit_items: Vec<BadTopLevel>,
    /// FP literal pool: value bits → (label, source text). Registration
    /// happens during substitution (&self path), so the map is a RefCell;
    /// the pool block is appended after pass 2.
    float_pool: std::cell::RefCell<FloatPool>,
    graph: Option<liveness::Graph>,
    scratch_live: Vec<u8>,
    allowed_scratch: u8,
    out: String,
    errors: Vec<String>,
    trace: bool,
    /// The friendly alias sheet loads by default; `--raw` skips it.
    friendly: bool,
    /// Names the sheet provided — user redeclarations overwrite these
    /// silently (the sheet is a default), user-vs-user dups still error.
    sheet_aliases: std::collections::HashSet<String>,
    /// 2026-09-21: When compiling a `bad fn` body from `.bv`, param names
    /// are pre-bound to physical registers. Merged into every env lookup.
    param_env: HashMap<String, Bound>,
    /// 2026-09-22: W-tier probable-error notices (never restrictive —
    /// acknowledged with `^`/`^^`/`^^^`, recorded, never silent).
    notices: Vec<crate::backend::bad::notices::Notice>,
    /// 2026-10-01 (bad-ptx-family plan M3): per-line instruction suffix —
    /// the generic template splitter eats the `;` separators, and PTX
    /// needs one per instruction. Empty for every GAS family.
    instr_suffix: &'static str,
    /// `.blockthreads` / `.sharedbytes` kernel geometry (ptx family).
    block_threads: Option<u32>,
    shared_bytes: Option<u32>,
    /// `--warn-unused-values`: collect defined-but-never-read symbolic
    /// values during symbolic lowering.
    warn_unused: bool,
    unused_values: Vec<crate::backend::bad::UnusedValue>,
}

/// One `.field name, size[, align]` inside a `.struct` block.
struct StructField {
    struct_name: String,
    field: String,
    size_expr: String,
    align_expr: Option<String>,
}

/// A resolved operand inside a defn expansion: either a final token
/// (register/label text) or an immediate value (gets the target prefix).
#[derive(Debug, Clone)]
pub enum Bound {
    Token(String),
    Imm(i64),
}

impl<'a> Lowerer<'a> {
    pub fn new(isa: &'a BadIsa, regs: &'a BadRegisters, family: &str) -> Self {
        Lowerer {
            isa,
            regs,
            family: family.to_string(),
            defns: HashMap::new(),
            aliases: HashMap::new(),
            consts: HashMap::new(),
            structs: Vec::new(),
            current_struct: None,
            current_label: None,
            current_locals: std::collections::HashSet::new(),
            defn_calls: HashMap::new(),
            local_scope: None,
            label_names: std::collections::HashSet::new(),
            base_dir: None,
            visited: std::collections::HashSet::new(),
            emit_items: Vec::new(),
            float_pool: std::cell::RefCell::new(FloatPool::default()),
            graph: None,
            scratch_live: Vec::new(),
            allowed_scratch: 3,
            out: String::new(),
            errors: Vec::new(),
            trace: false,
            friendly: true,
            sheet_aliases: std::collections::HashSet::new(),
            param_env: HashMap::new(),
            notices: Vec::new(),
            // Family key matching is the registries' own convention
            // (starts_with checks throughout); the suffix is a property
            // of the TARGET TEXT FORMAT, not of a vocabulary.
            instr_suffix: if family == "ptx" { ";" } else { "" },
            block_threads: None,
            shared_bytes: None,
            warn_unused: false,
            unused_values: Vec::new(),
        }
    }

    /// 2026-10-01 (bad-ptx-family plan M3): the declared kernel
    /// geometry, for the bridge (`.blockthreads` / `.sharedbytes`).
    pub fn kernel_geometry(&self) -> (Option<u32>, Option<u32>) {
        (self.block_threads, self.shared_bytes)
    }

    /// Enable per-instruction lowering traces on stderr.
    pub fn with_trace(mut self, trace: bool) -> Self {
        self.trace = trace;
        self
    }

    /// `--raw`: skip the default friendly alias sheet.
    pub fn with_friendly(mut self, friendly: bool) -> Self {
        self.friendly = friendly;
        self
    }

    /// Root directory for resolving `import` paths.
    pub fn with_base_dir(mut self, dir: Option<std::path::PathBuf>) -> Self {
        self.base_dir = dir;
        self
    }

    /// 2026-09-21: Inject parameter bindings for `bad fn` bodies compiled
    /// from `.bv`. The map is param-name → Bound::Token(register).
    pub fn with_param_env(mut self, env: HashMap<String, Bound>) -> Self {
        self.param_env = env;
        self
    }

    /// `--warn-unused-values`: collect defined-but-never-read symbolic
    /// values during lowering.
    pub fn with_warn_unused(mut self, warn: bool) -> Self {
        self.warn_unused = warn;
        self
    }

    /// The unused-value findings from the last run (empty unless
    /// `with_warn_unused(true)`).
    pub fn unused_values(&self) -> &[crate::backend::bad::UnusedValue] {
        &self.unused_values
    }

    /// Lower the whole program. First pass collects defns + aliases
    /// (forward references allowed); second pass emits.
    pub fn run(&mut self, program: &'a BadProgram) -> Result<String, String> {
        // Depth-first import expansion: imported files clone in at their
        // `import` line, so both passes see source order. Root items are
        // cloned once — a one-shot compile can afford it.
        let root: Vec<BadTopLevel> = program.items.clone();
        if self.friendly {
            self.load_friendly_sheet()?;
        }
        self.expand_imports(root, 0)?;

        // Pass 1: names — defns, aliases, consts, struct fields, labels.
        let pass1 = std::mem::take(&mut self.emit_items);
        for item in &pass1 {
            self.collect_names(item);
        }
        self.emit_items = pass1;
        self.layout_structs();
        self.lower_symbolic_regions()?;

        // Pass 2: emission (take the vec — borrow split vs self.errors).
        let emit_items = std::mem::take(&mut self.emit_items);
        // 2026-09-22: W-tier analysis — predicted probable errors,
        // acknowledged with `^`/`^^`/`^^^`. Recorded, never silent; they
        // do not block emission.
        self.collect_notices(&emit_items);
        // Reuse expansion and label hygiene for analysis. No template or
        // synthetic load is emitted until the successor masks are known.
        self.graph = Some(liveness::Graph::default());
        self.emit_pass(&emit_items);
        if !self.errors.is_empty() {
            return Err(self.errors.join("\n"));
        }
        self.scratch_live = self.graph.take().unwrap().solve();
        self.defn_calls.clear();
        self.current_label = None;
        self.emit_pass(&emit_items);

        self.flush_float_pool();

        // 2026-09-22: Surface the W-tier notices — warnings are
        // informative, never restrictive. Unacknowledged probable errors
        // print to stderr; acknowledged ones are recorded as info under
        // --trace-lowering (never silent).
        self.surface_notices();
        // A stale ack — a named warning that never fired — is a loud
        // error so markers can't rot.
        self.errors.extend(self.stale_acks(program));

        if self.errors.is_empty() {
            Ok(std::mem::take(&mut self.out))
        } else {
            Err(self.errors.join("\n"))
        }
    }

    /// Pass 2 emission: one match over the flattened items.
    /// Lower symbolic label bodies through the BILLD expression/allocator
    /// engine. Raw physical labels are untouched.
    fn lower_symbolic_regions(&mut self) -> Result<(), String> {
        let mut const_values = Vec::new();
        for name in self.consts.keys().cloned().collect::<Vec<_>>() {
            let v = self.const_value(&name, &[])?;
            const_values.push((name, v));
        }

        // `std/bad/engine.bad` is the default-on engine-verb prelude (like
        // the friendly alias sheet): its defns are the engine verbs, inlined
        // at call sites. Its aliases (e.g. `WaitForInterrupt = wfi`) join
        // the alias table so bare verb mnemonics canonicalize too.
        let engine_src = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/std/bad/engine.bad"));
        let engine_program = parse_bad(engine_src)
            .map_err(|e| format!("engine.bad prelude: line {}: {}", e.line, e.message))?;
        let mut engine_defns: std::collections::HashMap<String, BadDefn> =
            std::collections::HashMap::new();
        for item in &engine_program.items {
            match item {
                BadTopLevel::Defn(d) => {
                    engine_defns.insert(d.name.clone(), d.clone());
                }
                BadTopLevel::Alias(a) => {
                    self.aliases.insert(a.name.clone(), a.register.clone());
                }
                _ => {}
            }
        }
        let global_pins: Vec<(String, String)> = self
            .emit_items
            .iter()
            .filter_map(|i| match i {
                BadTopLevel::Declarations(d) => Some(d.pins.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        let mut extern_fns: Vec<crate::ast::bad::BadExternFn> = Vec::new();
        let mut extern_data: Vec<String> = Vec::new();
        let mut stack: Option<i64> = None;
        for i in &self.emit_items {
            if let BadTopLevel::Declarations(d) = i {
                extern_fns.extend(d.extern_fns.iter().cloned());
                extern_data.extend(d.extern_data.iter().cloned());
                if let Some(s) = &d.stack {
                    stack = Some(s.size);
                }
            }
        }
        // Extern data symbols are addressable labels in symbolic code.
        let mut label_names = self.label_names.clone();
        for name in &extern_data {
            label_names.insert(name.clone());
        }
        let symdefs: std::collections::HashMap<String, crate::ast::bad::BadFn> = self
            .emit_items
            .iter()
            .filter_map(|i| match i {
                BadTopLevel::SymDefn(f) => {
                    if engine_defns.contains_key(&f.name) {
                        self.errors.push(format!(
                            "inline defn `{}` shadows an engine verb - rename it",
                            f.name
                        ));
                    }
                    Some((f.name.clone(), f.clone()))
                }
                _ => None,
            })
            .collect();
        let ctx = crate::backend::bad::symbolic::SymCtx {
            isa: self.isa,
            regs: self.regs,
            family: &self.family,
            aliases: &self.aliases,
            consts: &self.consts,
            const_values: &const_values,
            label_names: &label_names,
            defns: &self.defns.keys().cloned().collect(),
            symdefs: &symdefs,
            bad_defns: &self.defns,
            engine_defns: &engine_defns,
            global_pins: &global_pins,
            extern_fns: &extern_fns,
            stack,
            warn_unused: self.warn_unused,
        };
        let mut items = std::mem::take(&mut self.emit_items);
        let res = crate::backend::bad::symbolic::lower_symbolic_labels(&mut items, &ctx);
        self.emit_items = items;
        match res {
            Ok(unused) => {
                self.unused_values = unused;
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    fn emit_pass(&mut self, items: &[BadTopLevel]) {
        for item in items {
            match item {
                BadTopLevel::Directive(d) => self.emit_directive(d),
                BadTopLevel::Data(d) => {
                    contracts::check_data_label(d, &mut self.errors);
                    let args = self.resolve_data_args(&d.directive.args);
                    self.push_line(&format!("{}: {} {}", d.name, d.directive.name, args));
                }
                BadTopLevel::Alias(_) | BadTopLevel::Defn(_) => {}
                BadTopLevel::Fn(f) => self.errors.push(format!(
                    "`call defn {}` reached emission - the symbolic lowering pass did not run",
                    f.name
                )),
                BadTopLevel::SymDefn(_) => {}
                BadTopLevel::Declarations(d) => self.emit_stack(d),
                BadTopLevel::Label(l) => self.emit_label(l),
                BadTopLevel::RawBlock(b) => self.emit_raw_block(b),
            }
        }
    }

    /// `declarations { stack N; }` — reserve an N-byte stack in `.bss` and
    /// define `__bad_stack` (base) / `__bad_stack_top` (end). The author
    /// still sets `sp` explicitly (`addr sp, __bad_stack_top`), which keeps
    /// stack setup a deliberate, visible step.
    fn emit_stack(&mut self, d: &BadDeclarations) {
        let Some(s) = &d.stack else { return };
        self.push_line(".section .bss");
        self.push_line(".align 16");
        self.push_line(".global __bad_stack");
        self.push_line("__bad_stack:");
        self.push_line(&format!("    .zero {}", s.size));
        self.push_line(".global __bad_stack_top");
        self.push_line("__bad_stack_top:");
        self.push_line(".section .text");
    }

    /// 2026-09-22: raw <target> ... end — verbatim for the active
    /// family, skipped otherwise. A named block emits its callable label
    /// AFTER any leading `.section` lines (a label before `.section`
    /// points at the old section's address, splitting the symbol from
    /// its code — the aarch64/thumb uart_init blocks open with sections).
    fn emit_raw_block(&mut self, b: &BadRawBlock) {
        if !self.family.starts_with(&b.target) {
            return;
        }
        if let Some(graph) = &mut self.graph {
            graph.opaque();
            return;
        }
        let Some(name) = &b.name else {
            for line in &b.lines {
                self.push_line(line);
            }
            return;
        };
        // The label goes AFTER the last leading `.section` line (and any
        // data it opens) — a label before a section switch points at the
        // wrong address, splitting the symbol from its code. The thumb
        // uart_init opens `.isr_vector` (data), then `.text` (code): the
        // label must land after the final `.section .text`.
        let last_sec = b
            .lines
            .iter()
            .rposition(|l| l.trim_start().starts_with(".section"));
        match last_sec {
            Some(i) => {
                for line in b.lines.iter().take(i + 1) {
                    self.push_line(line);
                }
                // Named raw blocks are callable across objects (a .bv
                // `bad fn` or another .bad body may `call` them) — global.
                self.push_line(&format!(".global {name}\n{name}:"));
                for line in b.lines.iter().skip(i + 1) {
                    self.push_line(line);
                }
            }
            None => {
                self.push_line(&format!(".global {name}\n{name}:"));
                for line in &b.lines {
                    self.push_line(line);
                }
            }
        }
    }

    /// 2026-09-22: Run the W-tier analysis over every label and defn.
    fn collect_notices(&mut self, items: &[BadTopLevel]) {
        for item in items {
            match item {
                BadTopLevel::Label(l) => {
                    let n = crate::backend::bad::notices::check_label(l, self.regs, &self.family);
                    self.notices.extend(n);
                }
                BadTopLevel::Declarations(d) => {
                    let mut seen = std::collections::HashSet::new();
                    for (name, _) in &d.pins {
                        if !seen.insert(name.clone()) {
                            self.errors
                                .push(format!("declaration `{name}` is pinned twice - remove one"));
                        }
                    }
                }
                BadTopLevel::Fn(f) | BadTopLevel::SymDefn(f) => {
                    if !self.label_names.insert(f.name.clone()) {
                        self.errors.push(format!(
                            "fn `{}` is declared twice - functions share one symbol namespace \
                         with labels; rename one",
                            f.name
                        ));
                    }
                }
                BadTopLevel::Defn(d) => {
                    let n = crate::backend::bad::notices::check_defn(d);
                    self.notices.extend(n);
                }
                _ => {}
            }
        }
    }

    /// 2026-09-22: Print the W-tier notices. Never silent: acknowledged
    /// ones still surface under --trace-lowering.
    fn surface_notices(&self) {
        for n in &self.notices {
            if n.acknowledged {
                if self.trace {
                    eprintln!("{}", crate::backend::bad::notices::format_acknowledged(n));
                }
            } else {
                eprintln!("{}", crate::backend::bad::notices::format(n));
            }
        }
    }

    /// 2026-09-22: The W-tier notices collected during lowering — the
    /// predicted probable errors, acknowledged and unacknowledged.
    pub fn notices(&self) -> &[crate::backend::bad::notices::Notice] {
        &self.notices
    }

    /// 2026-09-22: Stale acknowledge markers — a named warning that never
    /// fired is a loud error, so markers can't rot. Returns the errors.
    pub fn stale_acks(&self, program: &BadProgram) -> Vec<String> {
        crate::backend::bad::notices::stale_acks(program, &self.notices)
    }

    /// Pass 1 name collection for one item.
    fn collect_names(&mut self, item: &BadTopLevel) {
        match item {
            BadTopLevel::Defn(d) => {
                if self.defns.insert(d.name.clone(), d.clone()).is_some() {
                    self.errors.push(format!(
                        "defn `{}` is declared twice - remove one of the declarations",
                        d.name
                    ));
                }
            }
            BadTopLevel::Alias(a) => {
                // Sheet defaults are silently overridable; user-vs-user
                // duplicates remain a loud error.
                if self
                    .aliases
                    .insert(a.name.clone(), a.register.clone())
                    .is_some()
                    && !self.sheet_aliases.contains(&a.name)
                {
                    self.errors.push(format!(
                        "alias `{}` is declared twice - remove one of the declarations",
                        a.name
                    ));
                }
            }
            BadTopLevel::Directive(d) => self.collect_directive(d),
            // Data labels are symbols too; the symbolic-value inference
            // must not mistake `mov r0, msg` for a virtual.
            BadTopLevel::Data(d) => {
                self.label_names.insert(d.name.clone());
            }
            BadTopLevel::Label(l) if !l.local => {
                if !self.label_names.insert(l.name.clone()) {
                    self.errors.push(format!(
                        "label `{}` is declared twice - labels share one global \
                         namespace; rename one or use a local label (.name:)",
                        l.name
                    ));
                }
            }
            // 2026-09-22 (per-arch stdlib boot entries): a NAMED raw block
            // registers its callable label only for the matching family —
            // `raw riscv64 uart_init` + `raw thumbv7m uart_init` share the
            // name but never both register (one build = one target).
            BadTopLevel::RawBlock(b) => {
                if let Some(name) = &b.name {
                    if self.family.starts_with(&b.target) {
                        if !self.label_names.insert(name.clone()) {
                            self.errors.push(format!(
                                "named raw block `{name}` collides with an existing label - \
                                 labels share one global namespace"
                            ));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// The shipped friendly alias sheet (std/bad/friendly.bad, baked in)
    /// — aliases only, user declarations override.
    fn load_friendly_sheet(&mut self) -> Result<(), String> {
        let src = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/std/bad/friendly.bad"));
        let sheet = crate::parser::bad::parse_bad(src)
            .map_err(|e| format!("friendly sheet: line {}: {}", e.line, e.message))?;
        for item in &sheet.items {
            if let BadTopLevel::Alias(a) = item {
                self.sheet_aliases.insert(a.name.clone());
                self.aliases.insert(a.name.clone(), a.register.clone());
            }
        }
        Ok(())
    }

    /// Label aliases: `alias Name = real` where the value is neither a
    /// register nor a core op. Bounded chain, like mnemonics.
    fn canonical_label(&self, name: &str) -> String {
        let mut cur = name.to_string();
        for _ in 0..8 {
            match self.aliases.get(&cur) {
                Some(t) if !self.isa.is_core(t) && !self.regs.exists(t, &self.family) => {
                    cur = t.clone();
                }
                _ => break,
            }
        }
        cur
    }

    /// Canonicalize a mnemonic through the alias table (bounded chain).
    fn canonical_mnemonic(&self, mnemonic: &str) -> String {
        let mut cur = mnemonic.to_string();
        for _ in 0..8 {
            match self.aliases.get(&cur) {
                Some(t) if self.isa.is_core(t) || self.defns.contains_key(t) => {
                    cur = t.clone();
                }
                _ => break,
            }
        }
        cur
    }

    /// Recursively inline `import "path.bad"` files at their position.
    /// `depth` bounds pathological import graphs.
    fn expand_imports(&mut self, items: Vec<BadTopLevel>, depth: usize) -> Result<(), String> {
        if depth > 16 {
            return Err("import graph deeper than 16 - break the import cycle".to_string());
        }
        for item in items {
            if let BadTopLevel::Directive(d) = &item {
                if d.name == "import" {
                    let raw = d.args.trim().trim_matches('"').to_string();
                    self.load_import(&raw, depth)?;
                    continue;
                }
            }
            self.emit_items.push(item);
        }
        Ok(())
    }

    fn load_import(&mut self, path: &str, depth: usize) -> Result<(), String> {
        let mut candidates = Vec::new();
        if path.starts_with('/') {
            candidates.push(std::path::PathBuf::from(path));
        } else {
            if let Some(base) = &self.base_dir {
                candidates.push(base.join(path));
            }
            candidates.push(std::path::PathBuf::from(path));
        }
        let resolved = candidates
            .into_iter()
            .find(|p| p.is_file())
            .ok_or_else(|| {
                format!(
                    "import `{path}` not found - resolve it against the importing file's \
                     directory or the working directory"
                )
            })?;
        let canonical = resolved
            .canonicalize()
            .map_err(|e| format!("import `{path}` cannot be canonicalized: {e}"))?;
        if !self.visited.insert(canonical.clone()) {
            return Ok(()); // already expanded — imports are idempotent
        }
        let src = std::fs::read_to_string(&resolved)
            .map_err(|e| format!("import `{path}`: cannot read: {e}"))?;
        let imported = crate::parser::bad::parse_bad(&src)
            .map_err(|e| format!("import `{path}`: line {}: {}", e.line, e.message))?;
        self.expand_imports(imported.items, depth + 1)
    }
    /// Data-directive args: comptime consts resolve to values
    /// (`.zero Guest.size` → `.zero 24`); string literals pass verbatim;
    /// unknown identifiers stay (GAS resolves labels).
    fn resolve_data_args(&self, args: &str) -> String {
        if args.starts_with('"') {
            return args.to_string();
        }
        let mut out = String::new();
        let mut rest = args;
        while let Some(start) = find_word_start(rest) {
            let after = &rest[start..];
            let end = after
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
                .unwrap_or(after.len());
            let word = &after[..end];
            out.push_str(&rest[..start]);
            match self.const_value(word, &[]) {
                Ok(v) => out.push_str(&v.to_string()),
                Err(_) => out.push_str(word),
            }
            rest = &after[end..];
        }
        out.push_str(rest);
        out
    }

    fn emit_directive(&mut self, d: &BadDirective) {
        match d.name.as_str() {
            // Consumed in pass 1 — never emitted. The geometry pair too:
            // emitting it verbatim fed ptxas an unknown directive
            // (the M3 leak — plan `2026-10-01-bad-ptx-family.md` §2).
            ".const" | ".struct" | ".field" | ".end" => {}
            ".blockthreads" | ".sharedbytes" => {}
            "section" => self.push_line(&format!(".section {}", d.args)),
            "global" => self.push_line(&format!(".global {}", d.args.trim())),
            "export" => {
                let name = d.args.trim();
                if !self.label_names.contains(name) {
                    self.errors.push(format!(
                        "`export {name}` (line {}) names no label - an export must point \
                         at a label declared in this file",
                        d.span.line
                    ));
                }
                self.push_line(&format!(".global {name}"));
            }
            _ => self.push_line(&format!("{} {}", d.name, d.args)),
        }
    }

    /// 2026-10-01 (bad-ptx-family plan M3): `.blockthreads`/`.sharedbytes`
    /// — the kernel geometry the bridge carries into the runner desc. A
    /// geometry directive outside the ptx family is meaningless text to
    /// that assembler — loud error, never silent.
    fn collect_geometry(&mut self, d: &BadDirective) {
        if self.family != "ptx" {
            self.errors.push(format!(
                "`.{name} {args}` (line {line}) is a ptx-family kernel directive — the \
                 {fam} family assembles CPU text and has no kernel geometry",
                name = d.name.trim_start_matches('.'),
                args = d.args,
                line = d.span.line,
                fam = self.family,
            ));
            return;
        }
        let value = match d.args.trim().parse::<u32>() {
            Ok(v) => v,
            Err(_) => {
                self.errors.push(format!(
                    "`.{} {}` (line {}) needs a u32 thread/byte count",
                    d.name.trim_start_matches('.'),
                    d.args,
                    d.span.line
                ));
                return;
            }
        };
        let slot = if d.name == ".blockthreads" {
            &mut self.block_threads
        } else {
            &mut self.shared_bytes
        };
        if slot.is_some() {
            self.errors.push(format!(
                "`.{} {}` (line {}) is declared twice - remove one",
                d.name.trim_start_matches('.'),
                d.args,
                d.span.line
            ));
        }
        *slot = Some(value);
    }

    fn collect_directive(&mut self, d: &BadDirective) {
        let bare_name: &str = d.name.trim_start_matches('.');
        match bare_name {
            "const" => {
                let (name, expr) = split_ws(&d.args);
                if name.is_empty() || expr.is_empty() {
                    self.errors.push(format!(
                        ".const needs `const NAME expr` form (line {})",
                        d.span.line
                    ));
                    return;
                }
                if self
                    .consts
                    .insert(name.to_string(), expr.to_string())
                    .is_some()
                {
                    self.errors.push(format!(
                        "const `{}` is declared twice (line {}) - remove one declaration",
                        name, d.span.line
                    ));
                }
            }
            // 2026-10-01 (bad-ptx-family plan M3): kernel geometry —
            // consumed here, carried to the bridge via `kernel_geometry`.
            "blockthreads" | "sharedbytes" => self.collect_geometry(d),
            "struct" => {
                let (name, _) = split_ws(&d.args);
                if name.is_empty() {
                    self.errors
                        .push(format!(".struct needs a name (line {})", d.span.line));
                    return;
                }
                self.current_struct = Some(name.to_string());
            }
            "field" => {
                // `.field name, size[, align]` — context is the open
                // `.struct` block (directives are sequential).
                let Some(struct_name) = self.current_struct.clone() else {
                    self.errors.push(format!(
                        ".field outside a .struct block (line {})",
                        d.span.line
                    ));
                    return;
                };
                let mut parts = d.args.split(',');
                let field = parts.next().unwrap_or("").trim().to_string();
                let size_expr = parts.next().unwrap_or("").trim().to_string();
                let align_expr = parts.next().map(|a| a.trim().to_string());
                if field.is_empty() || size_expr.is_empty() {
                    self.errors.push(format!(
                        ".field needs `.field name, size[, align]` (line {})",
                        d.span.line
                    ));
                    return;
                }
                self.structs.push(StructField {
                    struct_name,
                    field,
                    size_expr,
                    align_expr,
                });
            }
            "end" => {
                self.current_struct = None;
            }
            _ => {}
        }
    }

    /// Sequential natural layout: each field's offset is its align
    /// (default: the field size clamped to 8) rounded up to; `.size`
    /// lands as the struct-name const.
    fn layout_structs(&mut self) {
        let mut offset: i64 = 0;
        let mut current = String::new();
        let fields = std::mem::take(&mut self.structs);
        for f in &fields {
            if f.struct_name != current {
                // New struct: close the previous one, reset the offset.
                if !current.is_empty() {
                    self.consts
                        .insert(format!("{current}.size"), offset.to_string());
                }
                current = f.struct_name.clone();
                offset = 0;
                self.consts.insert(current.clone(), "0".to_string());
            }
            let (size, align) = match self.eval_two(&f.size_expr, f.align_expr.as_deref()) {
                Ok(pair) => pair,
                Err(e) => {
                    self.errors.push(e);
                    continue;
                }
            };
            let natural = match size.clamp(1, 8) {
                1 | 2 => size.clamp(1, 8),
                3..=4 => 4,
                _ => 8,
            };
            let align = align.unwrap_or(natural).max(1);
            offset = (offset + align - 1) / align * align;
            self.consts
                .insert(format!("{current}.{}", f.field), offset.to_string());
            offset += size;
        }
        if !current.is_empty() {
            self.consts
                .insert(format!("{current}.size"), offset.to_string());
        }
    }

    /// Evaluate up to two const expressions (size, optional align).
    fn eval_two(&self, a: &str, b: Option<&str>) -> Result<(i64, Option<i64>), String> {
        let va = comptime::eval(a, &|n: &str| self.const_value(n, &[]))
            .map_err(|e| format!("struct field: {e}"))?;
        let vb = match b {
            Some(e) => Some(
                comptime::eval(e, &|n: &str| self.const_value(n, &[]))
                    .map_err(|e| format!("struct field: {e}"))?,
            ),
            None => None,
        };
        Ok((va, vb))
    }

    /// Const value with a cycle-guarded path.
    fn const_value(&self, name: &str, path: &[String]) -> Result<i64, String> {
        if path.iter().any(|p| p == name) {
            let mut cycle = path.join(" -> ");
            cycle.push_str(&format!(" -> {name}"));
            return Err(format!("const cycle: {cycle}"));
        }
        let expr = self
            .consts
            .get(name)
            .ok_or_else(|| format!("unknown constant `{name}`"))?;
        let mut next = path.to_vec();
        next.push(name.to_string());
        comptime::eval(expr, &|n: &str| self.const_value(n, &next))
    }

    /// Evaluate an operand expression: consts + defn-param immediates.
    fn eval_operand_expr(
        &self,
        expr: &str,
        env: &HashMap<String, Bound>,
        instr: &BadInstr,
    ) -> Result<i64, String> {
        comptime::eval(expr, &|n: &str| {
            if let Some(v) = self.const_value(n, &[]).ok() {
                return Ok(v);
            }
            if let Some(Bound::Imm(v)) = env.get(n) {
                return Ok(*v);
            }
            if env.contains_key(n) {
                return Err(format!(
                    "expression `{expr}` (line {}) uses `{n}`, which is bound to a \
                     REGISTER - register values are not compile-time constants",
                    instr.span.line
                ));
            }
            self.const_value(n, &[])
        })
        .map_err(|e| format!("{e} (line {})", instr.span.line))
    }

    fn emit_label(&mut self, l: &BadLabel) {
        // Local labels never open a new scope — the parser only nests
        // them inside a body, so current_label is already the parent.
        if !l.local {
            self.current_label = Some(l.name.clone());
        }
        let saved_locals = std::mem::take(&mut self.current_locals);
        self.current_locals = l
            .body
            .iter()
            .filter_map(|i| match i {
                BadBodyItem::Local(x) => Some(x.name.clone()),
                _ => None,
            })
            .collect();
        self.emit_symbol(&self.canonical_label(&l.name));
        let ctx = contracts::Ctx {
            regs: self.regs,
            isa: self.isa,
            aliases: &self.aliases,
            family: &self.family,
            label: &l.name,
        };
        let proven = contracts::check_label_contracts(l, &ctx, &mut self.errors);
        for note in &proven {
            self.push_line(&format!(
                "{} {}",
                self.regs.comment_prefix(&self.family),
                note
            ));
        }
        for item in &l.body {
            match item {
                BadBodyItem::Instr(instr) => {
                    if let Err(e) = self.emit_instr(instr, &HashMap::new(), 0) {
                        self.errors.push(e);
                    }
                }
                BadBodyItem::Local(local) => {
                    self.emit_symbol(&format!("L{}__{}", l.name, local.name));
                }
                BadBodyItem::Site(site) => {
                    if let Err(e) = self.emit_site(site) {
                        self.errors.push(e);
                    }
                }
                BadBodyItem::Let(_)
                | BadBodyItem::Assign(_)
                | BadBodyItem::When(_)
                | BadBodyItem::Loop(_)
                | BadBodyItem::While(_)
                | BadBodyItem::Break(_)
                | BadBodyItem::Continue(_)
                | BadBodyItem::CallStmt { .. }
                | BadBodyItem::Return { .. }
                | BadBodyItem::RawRegion { .. } => self.errors.push(
                    "symbolic statement reached emission - the symbolic lowering pass did not run"
                        .to_string(),
                ),
            }
        }
        self.current_locals = saved_locals;
    }

    /// 2026-10-01 (plan `2026-10-01-bad-site-blocks.md`): lower a site —
    /// exactly one row: the matching `target =>` row (raw emission), else
    /// the default row (core pipeline, validated like ordinary code).
    /// Neither = a loud capability error naming the family AND the
    /// available targets. This is the branch-defn row-pick, anonymous.
    fn emit_site(&mut self, site: &crate::ast::bad::BadSite) -> Result<(), String> {
        let Some(row) = site.selected_row(&self.family) else {
            let mut targets: Vec<String> = site.rows.iter().map(|r| r.target.clone()).collect();
            targets.sort();
            targets.dedup();
            return Err(format!(
                "target block (line {}) has no `{} =>` row and no default - the block lowers only \
                 on: {} - add a `{} =>` row or a default row",
                site.span.line,
                self.family,
                targets.join(", "),
                self.family
            ));
        };
        let env = HashMap::new();
        if row.is_default {
            for instr in &row.body {
                self.emit_instr(instr, &env, 0)?;
            }
        } else {
            for instr in &row.body {
                self.emit_raw_instr(instr, &env);
            }
        }
        Ok(())
    }

    /// Definitions and references share the scoped symbol on both passes.
    fn emit_symbol(&mut self, symbol: &str) {
        if let Some(graph) = &mut self.graph {
            graph.label(symbol);
        } else {
            self.push_line(&format!("{symbol}:"));
        }
    }

    /// The `Arg d, n` routine — uniform across targets, driven entirely
    /// by the abi_* config rows.
    fn emit_arg(&mut self, instr: &BadInstr, env: &HashMap<String, Bound>) -> Result<(), String> {
        if instr.operands.len() != 2 {
            return Err(format!(
                "`arg` takes 2 operands (dst, n), got {} at line {}",
                instr.operands.len(),
                instr.span.line
            ));
        }
        let n = match instr.operands[1].clone() {
            BadOperand::Int(n) => n,
            BadOperand::Name(name) => match self.eval_operand_expr(&name, env, instr) {
                Ok(v) => v,
                Err(_) => {
                    return Err(format!(
                        "`arg` index (line {}) must be a constant - the ABI position is \
                         compile-time data",
                        instr.span.line
                    ));
                }
            },
            BadOperand::Float(_) => {
                return Err(self.bad_arg_index(instr));
            }
            BadOperand::Expr(e) => self.eval_operand_expr(&e, env, instr)?,
        };
        if n < 1 {
            return Err(format!(
                "`arg` index {} (line {}) is out of range - arguments number from 1",
                n, instr.span.line
            ));
        }
        let reg_args = self.regs.abi_reg_args(&self.family);
        let route = if (n as usize) <= reg_args {
            // Register window: a move from the mapped arg register.
            let src = self
                .regs
                .abi_args(&self.family)
                .get(n as usize - 1)
                .cloned();
            match src {
                Some(src) => BadInstr {
                    mnemonic: "mov".to_string(),
                    operands: vec![instr.operands[0].clone(), BadOperand::Name(src)],
                    contract: None,
                    ack: None,
                    span: instr.span,
                },
                None => {
                    return Err(self.bad_arg_index(instr));
                }
            }
        } else {
            // Stack window: base + (n - reg_args - 1) * 8.
            let off = (n - reg_args as i64 - 1)
                .checked_mul(8)
                .and_then(|offset| offset.checked_add(self.regs.abi_stack_arg_base(&self.family)))
                .ok_or_else(|| self.bad_arg_index(instr))?;
            BadInstr {
                mnemonic: "loadoff".to_string(),
                operands: vec![
                    instr.operands[0].clone(),
                    BadOperand::Name("sp".to_string()),
                    BadOperand::Int(off),
                ],
                contract: None,
                ack: None,
                span: instr.span,
            }
        };
        self.emit_instr(&route, env, 0)
    }

    fn bad_arg_index(&self, instr: &BadInstr) -> String {
        format!(
            "`arg` index (line {}) must be an integer constant",
            instr.span.line
        )
    }

    /// Step 1 of the dispatch: non-core mnemonics are defn calls.
    fn route_non_core(
        &mut self,
        instr: &BadInstr,
        env: &HashMap<String, Bound>,
        depth: usize,
    ) -> Result<(), String> {
        if self.defns.contains_key(&instr.mnemonic) {
            let d = self.defns.get(&instr.mnemonic).cloned().unwrap();
            return self.expand_defn(&d, instr, env, depth);
        }
        Err(self.unknown_mnemonic(instr))
    }

    /// Arity + sym-position checks for a core-op call.
    fn check_call_shape(&self, instr: &BadInstr) -> Result<(), String> {
        let arity = self.isa.arity(&instr.mnemonic).unwrap_or(0);
        if let [lhs, rhs, label] = instr.operands.as_slice()
            && let Some(compare) = self.isa.comparison(&instr.mnemonic)
        {
            let op = &instr.mnemonic;
            let left = op_debug_name(lhs);
            let dest = op_debug_name(label);
            let replacement =
                if matches!(rhs, BadOperand::Int(0)) && matches!(lhs, BadOperand::Name(_)) {
                    format!("{op} {left}, {dest}")
                } else {
                    format!("{compare} {left}, {}, {dest}", op_debug_name(rhs))
                };
            return Err(format!(
                "line {}: `{op}` now tests one register against zero - use `{replacement}`",
                instr.span.line
            ));
        }
        if instr.operands.len() != arity {
            return Err(format!(
                "core op `{}` takes {} operand(s), got {} at line {} - fix the call",
                instr.mnemonic,
                arity,
                instr.operands.len(),
                instr.span.line
            ));
        }
        Ok(())
    }

    fn unknown_mnemonic(&self, instr: &BadInstr) -> String {
        format!(
            "instruction `{}` is unknown at line {} - it is not a core op ({}) \
             and no defn with that name exists",
            instr.mnemonic,
            instr.span.line,
            self.isa.known_ops().join(", ")
        )
    }

    /// Is this operand an immediate for form selection/materialization?
    fn operand_is_immediate(
        &self,
        op: &BadOperand,
        env: &HashMap<String, Bound>,
        instr: &BadInstr,
    ) -> bool {
        match op {
            BadOperand::Int(_) | BadOperand::Float(_) => true,
            BadOperand::Name(name) => match env.get(name).or_else(|| self.param_env.get(name)) {
                Some(Bound::Imm(_)) => true,
                Some(Bound::Token(token)) => self.consts.contains_key(token),
                None => self.consts.contains_key(name),
            },
            BadOperand::Expr(e) => self.eval_operand_expr(e, env, instr).is_ok(),
        }
    }

    /// Reservations narrow the target pool. They never override input or CFG liveness.
    pub(super) fn restrict_scratch(
        &mut self,
        mode: &str,
        reserve: Option<&str>,
    ) -> Result<(), String> {
        self.allowed_scratch = match (mode, reserve) {
            ("auto", None) => 3,
            ("none", None) => 0,
            ("reserved", Some(names)) => self.reserved_mask(names)?,
            ("reserved", None) => {
                return Err("--scratch=reserved requires --reserve=rN[,rM]".into());
            }
            ("auto" | "none", Some(_)) => {
                return Err("--reserve requires --scratch=reserved".into());
            }
            _ => {
                return Err(format!(
                    "invalid --scratch={mode}, expected auto, reserved or none"
                ));
            }
        };
        Ok(())
    }

    fn reserved_mask(&self, names: &str) -> Result<u8, String> {
        let pool = self.scratches();
        let mut mask = 0;
        for name in names.split(',') {
            let Some(i) = pool.iter().position(|&r| r == Some(name)) else {
                return Err(format!(
                    "invalid scratch reservation `{name}` for {} (configured: {})",
                    self.family,
                    pool.into_iter().flatten().collect::<Vec<_>>().join(", ")
                ));
            };
            if mask & (1 << i) != 0 {
                return Err(format!("duplicate scratch reservation `{name}`"));
            }
            mask |= 1 << i;
        }
        Ok(mask)
    }

    /// The quotient lives until the final multiply-subtract reads both sources.
    fn quotient_can_use_output(
        &self,
        instr: &BadInstr,
        env: &HashMap<String, Bound>,
    ) -> Result<bool, String> {
        let token = |n| {
            self.operand_text(
                instr,
                Ref {
                    n,
                    width: None,
                    bare: false,
                    named: false,
                },
                env,
                false,
            )
        };
        let dst = token(1)?;
        Ok(dst != token(2)? && dst != token(3)?)
    }

    /// One recipe-local register can be referenced multiple times.
    fn template_scratch(
        &self,
        template: &str,
        instr: &BadInstr,
        env: &HashMap<String, Bound>,
    ) -> Result<Option<&'static str>, String> {
        if template.contains("$tmp") {
            return Ok(Some("$tmp"));
        }
        if template.contains("$quot") && !self.quotient_can_use_output(instr, env)? {
            return Ok(Some("$quot"));
        }
        Ok(None)
    }

    fn bind_template(
        &self,
        template: &str,
        slot: Option<&str>,
        scratch: Option<&String>,
    ) -> Result<Option<String>, String> {
        let Some(slot) = slot else {
            return Ok(template
                .contains("$quot")
                .then(|| template.replace("$quot", "$1")));
        };
        let name = scratch.ok_or("missing template temporary")?;
        let physical = self
            .regs
            .resolve(name, &self.family)
            .ok_or("missing scratch binding")?;
        if self.trace {
            eprintln!("trace: template scratch {slot} = {name} ({physical})");
        }
        Ok(Some(template.replace(slot, physical)))
    }

    /// Allocate all temporaries for one expanded instruction together, so
    /// template internals cannot alias an already materialized operand.
    fn temporaries(
        &mut self,
        instr: &BadInstr,
        env: &HashMap<String, Bound>,
        count: usize,
    ) -> Result<Vec<String>, String> {
        if count == 0 {
            return Ok(Vec::new());
        }
        let live = self
            .scratch_live
            .pop()
            .ok_or("missing scratch liveness for expanded operation")?;
        let available = self.scratch_candidates(instr, env, live);
        if available.len() < count {
            let pool = self
                .scratches()
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!(
                "`{}` (line {}) has no free materialization scratch on `{}` ({pool} live, occupied or unavailable under scratch policy, need {count}, available {}) - free a scratch, change --scratch or load the value into a register yourself",
                instr.mnemonic,
                instr.span.line,
                self.family,
                available.len()
            ));
        }
        Ok(available)
    }

    /// Prefer a free register over reusing an input. A staged count
    /// shift can run in place on a dead full-width left source because
    /// its first move becomes a self move. Never overwrite the count.
    fn scratch_candidates(
        &self,
        instr: &BadInstr,
        env: &HashMap<String, Bound>,
        live: u8,
    ) -> Vec<String> {
        // These register templates consume both inputs before writing operand 1.
        // Its old destination value can be reused unless also an input.
        let order = self
            .isa
            .lookup(&instr.mnemonic, &self.family)
            .map(|row| row.order);
        let (operands, live) = match order {
            Some(
                super::registry::InputOrder::ProtectRight(..)
                | super::registry::InputOrder::Accumulate(_),
            ) => (
                &instr.operands[1..],
                live & !self.scratch_mask(&instr.operands[0], env, true),
            ),
            _ => (instr.operands.as_slice(), live),
        };
        let blocked = operands
            .iter()
            .fold(live, |mask, op| mask | self.scratch_mask(op, env, false));
        let reusable = match order {
            Some(super::registry::InputOrder::Count(_)) => {
                self.scratch_mask(&instr.operands[1], env, true)
                    & !self.scratch_mask(&instr.operands[2], env, false)
                    & !live
            }
            _ => 0,
        };
        let mut candidates: Vec<_> = self
            .scratches()
            .into_iter()
            .enumerate()
            .filter_map(|(i, name)| {
                let name = name?;
                (self.allowed_scratch & (1 << i) != 0
                    && blocked & !reusable & (1 << i) == 0
                    && !env.contains_key(name)
                    && !self.param_env.contains_key(name)
                    && !self.aliases.contains_key(name)
                    && !self.consts.contains_key(name))
                .then_some((reusable & (1 << i) != 0, name))
            })
            .collect();
        candidates.sort_by_key(|(reuse, _)| *reuse);
        candidates
            .into_iter()
            .map(|(_, name)| name.to_owned())
            .collect()
    }

    /// Copy inputs before the template. A staged destination instead needs
    /// a write back after the template has finished using its fixed register.
    /// The scratch names are canonical portable registers, so the normal
    /// register map resolves them. Disclosed clobber.
    fn materialize_operands(
        &mut self,
        instr: &mut BadInstr,
        env: &HashMap<String, Bound>,
        depth: usize,
        assignments: impl Iterator<Item = (Temporary, String)>,
    ) -> Result<Option<BadInstr>, String> {
        let mut write_back = None;
        for (temporary, scratch) in assignments {
            let idx = match temporary {
                Temporary::Input(i) => i,
                Temporary::Result => 0,
            };
            let op = instr.operands[idx].clone();
            if matches!(op, BadOperand::Float(_)) {
                return Err(format!(
                    "`{}` (line {}) has a float immediate with no generic scratch on \
                     `{}` - load it into a float register first or use a `raw <target>` block",
                    instr.mnemonic, instr.span.line, self.family
                ));
            }
            if self.trace {
                eprintln!(
                    "trace: `{}` (line {}) operand #{} materialized in `{}`",
                    instr.mnemonic,
                    instr.span.line,
                    idx + 1,
                    scratch
                );
            }
            let mut mov = BadInstr {
                mnemonic: "mov".to_string(),
                operands: vec![BadOperand::Name(scratch.clone()), op],
                contract: None,
                ack: None,
                span: instr.span,
            };
            if matches!(temporary, Temporary::Result) {
                mov.operands.reverse();
                write_back = Some(mov);
            } else {
                self.emit_instr(&mov, env, depth)?;
            }
            instr.operands[idx] = BadOperand::Name(scratch);
        }
        Ok(write_back)
    }

    /// Emit one instruction under `env` (defn param bindings). `depth`
    /// guards defn recursion.
    fn emit_instr(
        &mut self,
        instr: &BadInstr,
        env: &HashMap<String, Bound>,
        depth: usize,
    ) -> Result<(), String> {
        let ctx = contracts::Ctx {
            regs: self.regs,
            isa: self.isa,
            aliases: &self.aliases,
            family: &self.family,
            label: "",
        };
        contracts::check_inline_contract(instr, &ctx, &mut self.errors);

        // 0. Mnemonic aliases (`Move` → `mov`): canonicalize once, then
        // every later stage sees the core name.
        let canonical = self.canonical_mnemonic(&instr.mnemonic);
        let instr: BadInstr = if canonical == instr.mnemonic {
            instr.clone()
        } else {
            let mut owned = instr.clone();
            owned.mnemonic = canonical;
            owned
        };
        let mut owned = instr.clone();
        let instr = &mut owned;

        // 1. Defn call → inline expansion.
        if !self.isa.is_core(&instr.mnemonic) {
            return self.route_non_core(instr, env, depth);
        }

        // 1b. `Arg d, n` — ABI argument materialization. A general
        // routine over the config rows: within the register window it is
        // a move from the mapped arg register; beyond it, a stack
        // loadoff at abi_stack_arg_base + (n - reg_args - 1) * 8.
        if instr.mnemonic == "arg" {
            return self.emit_arg(instr, env);
        }

        // 2. Universal core lowering. (The attached-exception step was
        // retired 2026-10-01 — plan `2026-10-01-bad-site-blocks.md`;
        // target dispatch now lives in `targ` blocks and branch defns.)
        self.check_call_shape(instr)?;

        let lowering = match self.isa.lookup(&instr.mnemonic, &self.family).cloned() {
            Some(l) => l,
            None => {
                return Err(format!(
                    "core op `{}` has no `{}` lowering - add a row to config/bad-isa.dbvl \
                     or gate the use site with an exception ({} => ...)",
                    instr.mnemonic, self.family, self.family
                ));
            }
        };
        self.check_operands(instr, env, &lowering.operands)?;
        let (has_imm, copies) = self.prepare_inputs(instr, env, &lowering)?;
        let chosen = self.overlap_recipe(instr, env, &lowering)?;
        let template = chosen
            .as_deref()
            .unwrap_or(lowering.select(has_imm).template);
        let internal = self.template_scratch(template, instr, env)?;
        let count = copies.len() + usize::from(internal.is_some());
        if self.graph.is_some() {
            return self.record_step(instr, env, count != 0);
        }
        let available = self.temporaries(instr, env, count)?;
        let recipe = self.bind_template(template, internal, available.get(copies.len()))?;
        let write_back =
            self.materialize_operands(instr, env, depth, copies.into_iter().zip(available))?;

        let text = self.substitute(
            recipe.as_deref().unwrap_or(template),
            instr,
            env,
            self.isa.is_sym(&instr.mnemonic),
        )?;
        if self.trace {
            let form = if has_imm { "imm" } else { "reg" };
            eprintln!(
                "trace: `{mn}` (line {ln}) -> {fam} universal {form}-form",
                mn = instr.mnemonic,
                ln = instr.span.line,
                fam = self.family
            );
        }
        self.emit_mapped(&text, env);
        if let Some(mov) = write_back {
            self.emit_instr(&mov, env, depth)?;
        }
        Ok(())
    }

    /// Expand a defn call: bind params positionally, emit its body/rows.
    fn expand_defn(
        &mut self,
        d: &BadDefn,
        call: &BadInstr,
        outer: &HashMap<String, Bound>,
        depth: usize,
    ) -> Result<(), String> {
        if depth >= MAX_EXPANSION_DEPTH {
            return Err(format!(
                "defn `{}` exceeded the expansion depth of {} - the defn graph is \
                 recursive; break the cycle",
                d.name, MAX_EXPANSION_DEPTH
            ));
        }
        if call.operands.len() != d.params.len() {
            return Err(format!(
                "defn `{}` takes {} param(s), got {} at line {} - fix the call",
                d.name,
                d.params.len(),
                call.operands.len(),
                call.span.line
            ));
        }
        let mut env: HashMap<String, Bound> = outer.clone();
        for (param, op) in d.params.iter().zip(&call.operands) {
            let bound = match op {
                BadOperand::Int(n) => Bound::Imm(*n),
                BadOperand::Float(_) => {
                    return Err(format!(
                        "defn param `{}` bound to a float literal (line {}) - floats ride \
                         the FP register class (f0-f15) via fmov/fload, not integer params",
                        op_debug_name(op),
                        call.span.line
                    ));
                }
                BadOperand::Expr(e) => match self.eval_operand_expr(e, outer, call) {
                    Ok(v) => Bound::Imm(v),
                    Err(err) => {
                        self.errors.push(err);
                        return Ok(());
                    }
                },
                BadOperand::Name(name) => {
                    // An operand that names an outer param inherits its
                    // binding; anything else is a token resolved at
                    // emission (register, label, or symbol).
                    outer
                        .get(name)
                        .cloned()
                        .unwrap_or(Bound::Token(name.to_string()))
                }
            };
            env.insert(param.clone(), bound);
        }

        // Hygiene scope: every expansion renames its local labels
        // (`L<defn>__<local>__<n>`) and rewrites branch references
        // through the same scope — double invocation cannot collide.
        let call_n = self.defn_calls.entry(d.name.clone()).or_insert(0);
        *call_n += 1;
        let scope = format!("L{}__{}", d.name, call_n);
        let prev_scope = self.local_scope.take();
        self.local_scope = Some(scope);

        match &d.shape {
            BadDefnShape::Sequence(items) => {
                self.emit_sequence_body(items, &env, depth)?;
            }
            BadDefnShape::Branch(rows) => {
                let row = rows
                    .iter()
                    .find(|r| r.target == self.family)
                    .or_else(|| rows.iter().find(|r| r.is_default));
                let Some(row) = row else {
                    return Err(format!(
                        "defn `{}` has neither a `{} =>` row nor a `default =>` row - \
                         add the missing row",
                        d.name, self.family
                    ));
                };
                // A chosen target row emits raw; the default row re-enters
                // the core pipeline so it validates like ordinary code.
                for instr in &row.body {
                    if row.is_default {
                        self.emit_instr(instr, &env, depth + 1)?;
                    } else {
                        self.emit_raw_instr(instr, &env);
                    }
                }
            }
        }
        self.local_scope = prev_scope;
        Ok(())
    }

    /// Emit a defn sequence body (instructions, hygienic local labels,
    /// sites). Defn-param bindings flow through — site rows substitute
    /// params like any other body line.
    fn emit_sequence_body(
        &mut self,
        items: &[BadBodyItem],
        env: &HashMap<String, Bound>,
        depth: usize,
    ) -> Result<(), String> {
        let saved_locals = std::mem::take(&mut self.current_locals);
        self.current_locals = items
            .iter()
            .filter_map(|i| match i {
                BadBodyItem::Local(x) => Some(x.name.clone()),
                _ => None,
            })
            .collect();
        for item in items {
            match item {
                BadBodyItem::Instr(instr) => {
                    self.emit_instr(instr, env, depth + 1)?;
                }
                BadBodyItem::Local(local) => {
                    let s = self.local_scope.clone().unwrap_or_default();
                    self.emit_symbol(&format!("{}__{}", s, local.name));
                }
                BadBodyItem::Site(site) => {
                    self.emit_site_in_defn(site, env, depth)?;
                }
                BadBodyItem::Let(_)
                | BadBodyItem::Assign(_)
                | BadBodyItem::When(_)
                | BadBodyItem::Loop(_)
                | BadBodyItem::While(_)
                | BadBodyItem::Break(_)
                | BadBodyItem::Continue(_)
        | BadBodyItem::CallStmt { .. }
        | BadBodyItem::Return { .. }
        | BadBodyItem::RawRegion { .. } => {
                    return Err(
                        "symbolic statement inside a defn reached emission - the symbolic                          lowering pass did not run"
                            .to_string(),
                    )
                }
            }
        }
        self.current_locals = saved_locals;
        Ok(())
    }

    /// Site dispatch inside a defn expansion — the same row-pick as
    /// `emit_site`, with the defn's param `env` and expansion `depth`
    /// (default rows re-enter `emit_instr` at depth+1).
    fn emit_site_in_defn(
        &mut self,
        site: &crate::ast::bad::BadSite,
        env: &HashMap<String, Bound>,
        depth: usize,
    ) -> Result<(), String> {
        let Some(row) = site.selected_row(&self.family) else {
            let mut targets: Vec<String> = site.rows.iter().map(|r| r.target.clone()).collect();
            targets.sort();
            targets.dedup();
            return Err(format!(
                "target block (line {}) has no `{} =>` row and no default - the block lowers only \
                 on: {} - add a `{} =>` row or a default row",
                site.span.line,
                self.family,
                targets.join(", "),
                self.family
            ));
        };
        if row.is_default {
            for instr in &row.body {
                self.emit_instr(instr, env, depth + 1)?;
            }
        } else {
            for instr in &row.body {
                self.emit_raw_instr(instr, env);
            }
        }
        Ok(())
    }

    /// Emit a target-owned (raw) instruction: mnemonic verbatim, operands
    /// resolved through the env/register table with boundary replacement
    /// inside composite operand text.
    fn emit_raw_instr(&mut self, instr: &BadInstr, env: &HashMap<String, Bound>) {
        if let Some(graph) = &mut self.graph {
            graph.opaque();
            return;
        }
        // Raw bodies are target-owned, but friendly mnemonics still
        // canonicalize (the sheet is active grammar, not decoration).
        let mnemonic = self.canonical_mnemonic(&instr.mnemonic);
        let operands: Vec<String> = instr
            .operands
            .iter()
            .map(|op| self.resolve_raw_operand(op, env, instr.span.line, instr))
            .collect();
        let mut line = mnemonic;
        for op in &operands {
            line.push(' ');
            line.push_str(op);
            line.push(',');
        }
        if line.ends_with(',') {
            line.pop();
        }
        // Same suffix rule as `emit_mapped` — the ptx family needs the
        // per-instruction `;` on exception rows too.
        if self.instr_suffix.is_empty() {
            self.push_line(&line);
        } else {
            self.push_line(&format!("{line}{}", self.instr_suffix));
        }
    }

    /// Resolve one raw-instruction operand: env bindings first, then the
    /// register table, then boundary-replaced composite text.
    fn resolve_raw_operand(
        &mut self,
        op: &BadOperand,
        env: &HashMap<String, Bound>,
        line: usize,
        instr: &BadInstr,
    ) -> String {
        match op {
            BadOperand::Int(n) => format!("{}{}", self.regs.imm_prefix(&self.family), n),
            BadOperand::Float(t) => self.float_operand(t, instr),
            // Raw-row Expr operands are TARGET-OWNED text (`lsl #1`) —
            // verbatim with name substitution, never comptime.
            BadOperand::Expr(e) => self.resolve_raw_name(e, env, line),
            BadOperand::Name(name) => self.resolve_raw_name(name, env, line),
        }
    }

    fn resolve_raw_name(
        &mut self,
        name: &str,
        env: &HashMap<String, Bound>,
        line: usize,
    ) -> String {
        let imm = self.regs.imm_prefix(&self.family);
        match env.get(name) {
            Some(Bound::Imm(n)) => return format!("{imm}{n}"),
            Some(Bound::Token(t)) => {
                if let Some(tok) = self.resolve_register(t) {
                    return tok.to_string();
                }
                self.check_portable(t, line);
                return self.replace_names(t, env);
            }
            None => {}
        }
        if let Some(tok) = self.resolve_register(name) {
            return tok.to_string();
        }
        // Portable-register SYNTAX check: `r14` on x86_64 must be a loud
        // error, never a silent symbol.
        self.check_portable(name, line);
        // Symbol/label or composite text (e.g. `[sp, #-16]!`).
        self.replace_names(name, env)
    }

    /// Plan copies before recording the graph so analysis and emission
    /// consume the same live mask even for a register-only instruction.
    fn prepare_inputs(
        &self,
        instr: &mut BadInstr,
        env: &HashMap<String, Bound>,
        lowering: &super::registry::BadIsaLowering,
    ) -> Result<(bool, Vec<Temporary>), String> {
        use super::registry::InputOrder;
        if let InputOrder::Value(n) = lowering.order {
            let value = instr.operands.get(n - 1).ok_or("missing value operand")?;
            return Ok((self.operand_is_immediate(value, env, instr), Vec::new()));
        }
        if matches!(
            lowering.order,
            InputOrder::Count(_) | InputOrder::Accumulate(_) | InputOrder::ProtectRight(..)
        ) {
            return self.fixed_inputs(instr, env, lowering.order);
        }
        self.select_input_order(instr, env, lowering.order)?;
        let indices: Vec<_> = instr
            .operands
            .iter()
            .enumerate()
            .filter_map(|(i, op)| {
                self.operand_is_immediate(op, env, instr)
                    .then_some(Temporary::Input(i))
            })
            .collect();
        let has_imm = !indices.is_empty();
        let copies = if lowering.select(has_imm).form == LoweringForm::Materialize {
            indices
        } else {
            Vec::new()
        };
        Ok((has_imm, copies))
    }

    /// Fixed templates accept a literal left source in their initial move.
    fn fixed_inputs(
        &self,
        instr: &mut BadInstr,
        env: &HashMap<String, Bound>,
        order: super::registry::InputOrder,
    ) -> Result<(bool, Vec<Temporary>), String> {
        use super::registry::InputOrder;
        let [_, left, right] = instr.operands.as_slice() else {
            return Err(format!("{} requires three operands", instr.mnemonic));
        };
        let immediate = self.operand_is_immediate(right, env, instr);
        let token = |n| {
            self.operand_text(
                instr,
                Ref {
                    n,
                    width: None,
                    bare: false,
                    named: false,
                },
                env,
                false,
            )
        };
        let fixed = |r| self.regs.resolve(&format!("r{r}"), &self.family);
        let rhs = token(3)?;
        match order {
            InputOrder::Accumulate(r) => {
                let swap = fixed(r) == Some(&rhs) || (immediate && fixed(r) != Some(&token(2)?));
                let copy = if swap {
                    self.operand_is_immediate(left, env, instr)
                } else {
                    immediate
                };
                if swap {
                    instr.operands.swap(1, 2);
                }
                Ok((
                    copy,
                    copy.then_some(Temporary::Input(2)).into_iter().collect(),
                ))
            }
            _ if immediate => Ok((true, vec![])),
            InputOrder::Count(r) => {
                let dst = token(1)?;
                let tied = dst == rhs && dst != token(2)?;
                let overwritten = fixed(r) == Some(&dst) && dst != rhs;
                Ok((
                    false,
                    (tied || overwritten)
                        .then_some(Temporary::Result)
                        .into_iter()
                        .collect(),
                ))
            }
            InputOrder::ProtectRight(a, b) => {
                let conflict = [a, b].iter().any(|&r| fixed(r) == Some(&rhs));
                Ok((
                    false,
                    conflict
                        .then_some(Temporary::Input(2))
                        .into_iter()
                        .collect(),
                ))
            }
            _ => unreachable!("fixed input order required"),
        }
    }

    /// Resolve aliases before testing a destructive template's input tie.
    fn select_input_order(
        &self,
        instr: &mut BadInstr,
        env: &HashMap<String, Bound>,
        order: super::registry::InputOrder,
    ) -> Result<(), String> {
        use super::registry::InputOrder;
        if !matches!(order, InputOrder::Commute | InputOrder::Ordered) || instr.operands.len() != 3
        {
            return Ok(());
        }
        let token = |n| {
            self.operand_text(
                instr,
                Ref {
                    n,
                    width: None,
                    bare: false,
                    named: false,
                },
                env,
                false,
            )
        };
        let dst = token(1)?;
        if dst == token(2)? || dst != token(3)? {
            return Ok(());
        }
        if matches!(order, InputOrder::Ordered) {
            return Err(format!(
                "line {}: `{}` on {} would overwrite its right input. Use a distinct destination or copy the right input first.",
                instr.span.line, instr.mnemonic, self.family
            ));
        }
        instr.operands.swap(1, 2);
        Ok(())
    }

    /// Substitute `$N` operand refs in an ISA template. `allow_symbols`
    /// (branch ops) lets the last operand be a verbatim label/symbol;
    /// elsewhere an unresolvable name is a loud error.
    fn substitute(
        &self,
        template: &str,
        instr: &BadInstr,
        env: &HashMap<String, Bound>,
        allow_symbols: bool,
    ) -> Result<String, String> {
        let mut out = String::with_capacity(template.len());
        let mut i = 0;
        while i < template.len() {
            match take_operand_ref(template, i) {
                Some((r, next)) => {
                    out.push_str(&self.operand_text(instr, r, env, allow_symbols)?);
                    i = next;
                }
                None => {
                    out.push(template[i..].chars().next().unwrap());
                    i += 1;
                }
            }
        }
        Ok(out)
    }

    fn operand_text(
        &self,
        instr: &BadInstr,
        r: Ref,
        env: &HashMap<String, Bound>,
        allow_symbols: bool,
    ) -> Result<String, String> {
        if r.n == 0 || r.n > instr.operands.len() {
            return Ok(format!("$<{}>", r.n)); // unreachable: arity checked first
        }
        let imm = self.regs.imm_prefix(&self.family);
        match &instr.operands[r.n - 1] {
            BadOperand::Int(v) => {
                if r.bare {
                    return Ok(v.to_string());
                }
                Ok(format!("{imm}{v}"))
            }
            BadOperand::Float(t) => Ok(self.float_operand(t, instr)),
            BadOperand::Expr(e) => match self.eval_operand_expr(e, env, instr) {
                Ok(v) if r.bare => Ok(v.to_string()),
                Ok(v) => Ok(format!("{imm}{v}")),
                Err(err) => Err(err),
            },
            BadOperand::Name(name) => {
                if r.named {
                    return self.syscall_number_token(name, instr);
                }
                // Check local env first, then fn-level param_env.
                // A bare ref (`$N!`) demands the value with NO imm prefix
                // — opcode-encoded slots (`%cr$2!`, `csrw $1!`) splice it
                // into the mnemonic/CSR text.
                if let Some(Bound::Imm(v)) = env.get(name).or_else(|| self.param_env.get(name)) {
                    return Ok(if r.bare {
                        v.to_string()
                    } else {
                        format!("{imm}{v}")
                    });
                }
                let (bound_name, param) = match env.get(name).or_else(|| self.param_env.get(name)) {
                    Some(Bound::Token(t)) => (t.as_str(), Some(name.as_str())),
                    _ => (name.as_str(), None),
                };
                let req = TokReq {
                    name: bound_name,
                    width: r.width,
                    allow_symbols,
                    instr,
                    param,
                };
                let token = self.token_for(&req)?;
                if r.bare && !imm.is_empty() && token.starts_with(imm) {
                    // A bare ref to an immediate-bound param strips the
                    // prefix; a register token is already prefix-free.
                    return Ok(token[imm.len()..].to_string());
                }
                Ok(token)
            }
        }
    }

    /// `$N#` — a kernel-call number by name, per the syscall_nums rows.
    fn syscall_number_token(&self, name: &str, instr: &BadInstr) -> Result<String, String> {
        match self.regs.syscall_number(&self.family, name) {
            Some(v) => Ok(format!("{}{}", self.regs.imm_prefix(&self.family), v)),
            None => {
                let known = self.regs.known_syscalls(&self.family).join(", ");
                Err(format!(
                    "syscall `{}` (line {}) names `{}`, which is not in the \
                     syscall_nums row for `{}` - add it to config/bad-registers.dbvl \
                     (known: {known})",
                    instr.mnemonic, instr.span.line, name, self.family
                ))
            }
        }
    }

    fn token_for(&self, req: &TokReq) -> Result<String, String> {
        let TokReq {
            name,
            width,
            allow_symbols,
            instr,
            param,
        } = req;
        let name = *name;
        let width = *width;
        let allow_symbols = *allow_symbols;
        let tok = match width {
            Some(w) => {
                let canonical = self.aliases.get(name).map(String::as_str).unwrap_or(name);
                self.regs.resolve_w(canonical, &self.family, w).or_else(|| {
                    let (base, _) = self.regs.resolve_alias(canonical, &self.family)?;
                    self.regs.resolve_w(&base, &self.family, w)
                })
            }
            None => self.resolve_register(name),
        };
        if let Some(t) = tok {
            return Ok(t.to_string());
        }
        // A `.const` name resolves to an immediate token. Known key =
        // committed: cycle errors are loud, never a silent symbol.
        if self.consts.contains_key(name) {
            let v = self.const_value(name, &[])?;
            return Ok(format!("{}{}", self.regs.imm_prefix(&self.family), v));
        }
        // A real target spelling used on the wrong target: name the
        // targets that have it instead of the generic "not a register".
        let alias_targets = self.regs.alias_targets(name);
        if !alias_targets.is_empty() {
            let bound = param
                .map(|p| format!(" (bound from param `{p}`)"))
                .unwrap_or_default();
            return Err(format!(
                "operand `{name}`{bound} in `{mn}` (line {line}) is a target-specific \
                 register on [{}], not on `{fam}` - use a portable register (r0-r15, \
                 f0-f15) or a `raw <target>` block for target-only code",
                alias_targets.join(", "),
                mn = instr.mnemonic,
                line = instr.span.line,
                fam = self.family,
            ));
        }
        if allow_symbols {
            // Local-label reference: `.loop` inside label `foo` →
            // `Lfoo__loop`. A missing parent is a hard error (the
            // parser already rejects orphan local labels).
            if let Some(rest) = name.strip_prefix('.') {
                if let Some(scope) = &self.local_scope {
                    return Ok(format!("{scope}__{rest}"));
                }
                return match &self.current_label {
                    Some(parent) => Ok(format!("L{parent}__{rest}")),
                    None => Err(format!(
                        "reference `.{rest}` (line {}) is outside any label - local \
                         labels resolve within the global label that contains them",
                        instr.span.line
                    )),
                };
            }
            // Plain local reference (`jmp loop` for `local loop:`).
            if self.current_locals.contains(name) {
                if let Some(scope) = &self.local_scope {
                    return Ok(format!("{scope}__{name}"));
                }
                if let Some(parent) = &self.current_label {
                    return Ok(format!("L{parent}__{name}"));
                }
            }
            // Label aliases: `alias entry = _start` — references rewrite
            // to the canonical name (values naming registers or core ops
            // are register/mnemonic aliases, handled earlier).
            return Ok(self.canonical_label(name));
        }
        let bound = param
            .map(|p| format!(" (bound from param `{p}`)"))
            .unwrap_or_default();
        Err(format!(
            "operand `{name}`{bound} in `{mn}` (line {line}) is not a register on \
             `{fam}` and `{mn}` does not take a branch target - use `addr d, {name}` \
             to take an address, or load the value into a register first",
            name = name,
            mn = instr.mnemonic,
            line = instr.span.line,
            fam = self.family
        ))
    }

    /// Emit a fully substituted template line. NO name re-scan here: the
    /// output already holds final tokens, and boundary-replacing them
    /// would corrupt them (`%r8` contains the word `r8`, which would
    /// re-map to r8's own token). Raw-operand text is resolved earlier,
    /// per operand, in emit_raw_instr.
    fn emit_mapped(&mut self, text: &str, _env: &HashMap<String, Bound>) {
        // `;` inside a template splits into separate emitted lines
        // (documented row semantics — riscv push/pop, x86 push2, ...).
        for part in text.split(';') {
            let part = part.trim();
            if part.is_empty() || is_self_move(part) {
                continue;
            }
            if self.instr_suffix.is_empty() {
                self.push_line(part);
            } else {
                self.push_line(&format!("{part}{}", self.instr_suffix));
            }
        }
    }

    /// Identifier-boundary replacement of aliases, params, and portable
    /// register names within arbitrary operand text.
    fn replace_names(&self, text: &str, env: &HashMap<String, Bound>) -> String {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(start) = find_word_start(rest) {
            let after = &rest[start..];
            let end = after
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
                .unwrap_or(after.len());
            let word = &after[..end];
            out.push_str(&rest[..start]);
            out.push_str(&self.resolve_word(word, env));
            rest = &after[end..];
        }
        out.push_str(rest);
        out
    }

    fn resolve_word(&self, word: &str, env: &HashMap<String, Bound>) -> String {
        match env.get(word).or_else(|| self.param_env.get(word)) {
            Some(Bound::Imm(v)) => return format!("{}{}", self.regs.imm_prefix(&self.family), v),
            Some(Bound::Token(t)) => {
                if let Some(tok) = self.resolve_register(t) {
                    return tok.to_string();
                }
                return t.clone();
            }
            None => {}
        }
        if let Some(tok) = self.resolve_register(word) {
            return tok.to_string();
        }
        word.to_string()
    }

    /// Resolve a name through aliases then the register table.
    fn resolve_register(&self, name: &str) -> Option<&'a str> {
        let canonical = self.aliases.get(name).map(|s| s.as_str()).unwrap_or(name);
        self.regs
            .resolve(canonical, &self.family)
            .or_else(|| self.regs.resolve_real(canonical, &self.family))
    }

    /// Portable register SYNTAX check for raw operands: `r14` on x86_64
    /// must be a loud error, not a silent symbol pass-through.
    fn check_portable(&mut self, name: &str, line: usize) {
        let is_portable_shape = name == "sp"
            || name == "pc"
            || (name.len() >= 2
                && name.starts_with('r')
                && name[1..].chars().all(|c| c.is_ascii_digit()));
        if is_portable_shape
            && !self.regs.exists(name, &self.family)
            && !self.aliases.contains_key(name)
        {
            let targets = self.regs.known_targets(name).join(", ");
            self.errors.push(format!(
                "register `{}` (line {}) does not exist on `{}` - it maps only to [{}] \
                 on other targets; reduce register pressure or restructure the code",
                name, line, self.family, targets
            ));
        }
    }

    /// A Float operand's final text: a pool label (x86_64/riscv64 ride
    /// `.rodata` pool entries) or the literal itself (aarch64 `ldr =1.5`
    /// GAS literal pools), per the `float_literal` config row.
    fn float_operand(&self, text: &str, instr: &BadInstr) -> String {
        let mode = self.regs.float_literal(&self.family);
        match mode {
            "literal" => text.to_string(),
            // The parser validates the f64 parse; re-parse failure here
            // cannot occur. The instr parameter documents the call site.
            _ => {
                let _ = instr;
                self.float_pool.borrow_mut().intern(text)
            }
        }
    }

    /// Append the FP literal pool (`.rodata`) when the target rides the
    /// pool and any float was interned.
    fn flush_float_pool(&mut self) {
        if self.regs.float_literal(&self.family) != "pool" {
            return;
        }
        let entries = self.float_pool.borrow().entries.clone();
        if entries.is_empty() {
            return;
        }
        self.push_line("");
        self.push_line(".section .rodata");
        self.push_line(".balign 8");
        for (label, text) in &entries {
            self.push_line(&format!("{label}:"));
            self.push_line(&format!(".double {text}"));
        }
    }

    fn push_line(&mut self, line: &str) {
        if self.graph.is_some() {
            return;
        }
        self.out.push_str(line);
        self.out.push('\n');
    }
}

/// Everything `token_for` needs to resolve one name — keeps the helper
/// at two parameters.
struct TokReq<'a> {
    name: &'a str,
    width: Option<u8>,
    allow_symbols: bool,
    instr: &'a BadInstr,
    /// Set when `name` came from a defn param binding (for diagnostics).
    param: Option<&'a str>,
}

/// A parsed `$N` template reference: operand index, optional width
/// qualifier (`.w8/.w16/.w32`), the bare flag (`$N!` = no imm prefix),
/// and the named flag (`$N#` = kernel-call number by NAME, resolved
/// through the syscall_nums rows).
#[derive(Debug, Clone, Copy)]
struct Ref {
    n: usize,
    width: Option<u8>,
    bare: bool,
    named: bool,
}

/// `$N` template ref at byte `i` — `$N`, `$N.w8/.w16/.w32`, `$N!`.
/// Returns (Ref, next byte index).
fn take_operand_ref(s: &str, i: usize) -> Option<(Ref, usize)> {
    let bytes = s.as_bytes();
    if bytes.get(i) != Some(&b'$') {
        return None;
    }
    let mut j = i + 1;
    while j < bytes.len() && bytes[j].is_ascii_digit() {
        j += 1;
    }
    if j == i + 1 {
        return None;
    }
    let r = Ref {
        n: s[i + 1..j].parse().unwrap_or(0),
        width: None,
        bare: false,
        named: false,
    };
    let (r, j) = take_width_suffix(s, j, r);
    if bytes.get(j) == Some(&b'!') {
        return Some((Ref { bare: true, ..r }, j + 1));
    }
    if bytes.get(j) == Some(&b'#') {
        return Some((Ref { named: true, ..r }, j + 1));
    }
    Some((r, j))
}

/// `.w8` / `.w16` / `.w32` / `.w` suffix scan. `.w` is the target's
/// 32-bit-NAME register (aarch64 `w1`, distinct from `.w32`'s `x1` —
/// AArch64 byte/half loads must write a W-register).
fn take_width_suffix(s: &str, j: usize, r: Ref) -> (Ref, usize) {
    let bytes = s.as_bytes();
    if bytes.get(j) != Some(&b'.') || bytes.get(j + 1) != Some(&b'w') {
        return (r, j);
    }
    let mut k = j + 2;
    while k < bytes.len() && bytes[k].is_ascii_digit() {
        k += 1;
    }
    // A bare `.w` (no digits) = the target's 32-bit-name register.
    if k == j + 2 {
        return (
            Ref {
                width: Some(255),
                ..r
            },
            k,
        );
    }
    match s[j + 2..k].parse::<u8>() {
        Ok(w) if matches!(w, 8 | 16 | 32) => (
            Ref {
                width: Some(w),
                ..r
            },
            k,
        ),
        _ => (r, j),
    }
}

/// Start of the next identifier-ish word at or after byte 0 of `s`.
fn op_debug_name(op: &BadOperand) -> String {
    match op {
        BadOperand::Int(n) => n.to_string(),
        BadOperand::Float(t) => t.clone(),
        BadOperand::Name(n) => n.clone(),
        BadOperand::Expr(e) => e.clone(),
    }
}

fn split_ws(s: &str) -> (&str, &str) {
    match s.find(char::is_whitespace) {
        Some(i) => (&s[..i], s[i..].trim()),
        None => (s, ""),
    }
}

fn find_word_start(s: &str) -> Option<usize> {
    s.char_indices()
        .find(|(_, c)| c.is_alphabetic() || *c == '_' || *c == '.')
        .map(|(i, _)| i)
}

/// True for a register-to-register move with identical operands
/// (`movq %rax, %rax`, `mov x0, x0`, `mv a0, a0`, `fmov d0, d0`).
///
/// Template-generated core ops copy-then-op on some targets (`x86_64`
/// `sub`/`and`/`or`/`xor`, the x86 `add` imm form). When the destination
/// and source are already the same register the copy is dead. Raw blocks
/// bypass this filter — `emit_raw_block` pushes lines verbatim.
///
/// Deliberately excludes flag-setting `movs` (thumb) and memory operands.
fn is_self_move(part: &str) -> bool {
    let mut toks = part.split_whitespace();
    let Some(mn) = toks.next() else { return false };
    let simple_mov = matches!(
        mn,
        "mov" | "movq" | "movl" | "movw" | "movb" | "mv" | "fmov" | "movsd" | "movss" | "movd"
    );
    if !simple_mov {
        return false;
    }
    let ops: Vec<&str> = toks
        .map(|t| t.trim_end_matches(','))
        .filter(|t| !t.is_empty())
        .collect();
    if ops.len() != 2 {
        return false;
    }
    let looks_like_register = |t: &str| {
        !t.is_empty()
            && !t.starts_with('$')
            && !t.starts_with('#')
            && !t.starts_with('=')
            && !t.contains(['[', ']', '(', ')', ':', '+', '-'])
    };
    ops[0] == ops[1] && looks_like_register(ops[0])
}
