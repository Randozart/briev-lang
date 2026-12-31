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

//! Canonical Briev source formatting.
//!
//! 2026-08-05 (normative spec Phase 2): this is the canonical formatter. Its
//! contract is **round-trip AST equivalence**: `parse(format(parse(source)))`
//! must equal `parse(source)`, and formatting must be idempotent
//! (`format(parse(format(parse(source)))) == format(parse(source))`).
//!
//! The formatter is separate from the debug `Display` impls (`src/ast/display.rs`).
//! Every syntax-family migration (Phases 3+) must be accompanied by formatter
//! support so macros, `briev fmt`, and the repository sweep emit canonical text.

use crate::ast::*;
use std::fmt::Write;

/// 2026-08-05: format a whole program (top-level items) canonically.
/// Each item is separated by a blank line; bodies are indented 4 spaces.
pub fn format_program(items: &[TopLevel]) -> String {
    let mut out = String::new();
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        format_item_into(item, &mut out, 0);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

fn format_header(
    out: &mut String,
    params: &[TypeParam],
    inputs: &[(String, Type)],
    outputs: &[(String, Type)],
) {
    if !params.is_empty() {
        let params = params
            .iter()
            .map(|p| match &p.bound {
                Some(bound) => format!("{}: {bound}", p.name),
                None => p.name.clone(),
            })
            .collect::<Vec<_>>();
        let _ = write!(out, "<{}>", params.join(", "));
    }
    if !inputs.is_empty() {
        out.push('(');
        format_named_types(out, inputs);
        out.push(')');
    }
    if !outputs.is_empty() {
        out.push_str(" -> ");
        format_named_types(out, outputs);
    }
}

// 2026-12-31: policy formatting must preserve the declaration being
// checked. Keep cells on the shared member printers until the syntax
// tree retains declaration text directly.
fn format_cell(out: &mut String, level: usize, cell: &CellDef) {
    indent(out, level);
    let keyword = if cell.extern_source.is_some() {
        "extern"
    } else {
        "cell"
    };
    let _ = write!(out, "{keyword} {}", cell.name);
    format_header(out, &cell.type_params, &cell.ports_in, &cell.ports_out);
    if let Some(path) = &cell.extern_source {
        let _ = write!(out, " from {path:?};");
        return;
    }
    out.push_str(" {");
    print_metadata_clauses(out, &cell.metadata);
    out.push('\n');
    format_cell_pins(out, level + 1, cell);
    for (name, ty) in &cell.fields {
        indent(out, level + 1);
        let _ = writeln!(out, "{name}: {ty};");
    }
    let triggers = cell
        .internal_triggers
        .iter()
        .cloned()
        .map(TopLevel::Trigger);
    let defs = cell.definitions.iter().cloned().map(TopLevel::Definition);
    let txns = cell.transactions.iter().cloned().map(TopLevel::Transaction);
    for item in triggers.chain(defs).chain(txns) {
        format_item_into(&item, out, level + 1);
        out.push('\n');
    }
    indent(out, level);
    out.push_str("};");
}

fn format_named_types(out: &mut String, parameters: &[(String, Type)]) {
    for (i, (name, ty)) in parameters.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        let _ = write!(out, "{name}: {ty}");
    }
}

fn cell_pin_name(
    name: &str,
    pins: &mut std::iter::Peekable<std::slice::Iter<'_, crate::ast::top::PinDecl>>,
) -> String {
    let Some(base) = name.strip_suffix("[0]") else {
        return name.to_owned();
    };
    let mut count = 1;
    while pins
        .next_if(|next| next.name == format!("{base}[{count}]"))
        .is_some()
    {
        count += 1;
    }
    format!("{base}[{count}]")
}

fn format_cell_pins(out: &mut String, level: usize, cell: &CellDef) {
    if let Some(reference) = &cell.reference {
        indent(out, level);
        let _ = writeln!(out, "reference {reference:?};");
    }
    // The parser expands a pin array into contiguous indexed names.
    let mut pins = cell.pins.iter().peekable();
    while let Some(pin) = pins.next() {
        indent(out, level);
        let name = cell_pin_name(&pin.name, &mut pins);
        let _ = write!(out, "pin {name} = {}", pin.number);
        if let Some(class) = &pin.class_ref {
            let _ = write!(out, ": {class}");
        }
        if let Some(unit) = &pin.unit {
            let _ = write!(out, " unit {unit}");
        }
        out.push_str(";\n");
    }
}

fn format_constant(out: &mut String, c: &Constant) {
    let _ = write!(out, "const {}", c.name);
    if c.ty_explicit {
        let _ = write!(out, ": {}", c.ty);
    }
    let _ = write!(out, " = {};", c.expr);
}

fn indent(out: &mut String, level: usize) {
    for _ in 0..level {
        out.push_str("    ");
    }
}

/// 2026-08-05: format one top-level item.
pub fn format_item(item: &TopLevel) -> String {
    let mut out = String::new();
    format_item_into(item, &mut out, 0);
    out
}

fn format_stage_block(out: &mut String, block: &StageBlock) {
    let _ = write!(out, "$({:?}", block.stage);
    if block.priority != 500 {
        let _ = write!(out, " @ {}", block.priority);
    }
    out.push_str(") { ");
    for stmt in &block.body {
        let _ = write!(out, "{} ", stmt);
    }
    let _ = write!(out, "}};");
}

fn format_item_into(item: &TopLevel, out: &mut String, level: usize) {
    match item {
        TopLevel::TestBlock(t) => {
            format_braced(out, level, &format!("test {} {{", t.domain), &t.body)
        }
        TopLevel::Import(import) => format_import_into(import, out, level),
        TopLevel::Export(export) => {
            indent(out, level);
            out.push_str("export ");
            format_item_into(&export.inner, out, 0);
        }
        TopLevel::Constant(c) => {
            indent(out, level);
            format_constant(out, c);
        }
        TopLevel::StateDecl(s) => {
            indent(out, level);
            let _ = write!(out, "let {}: {};", s.name, s.ty);
        }
        TopLevel::Definition(defn) => format_callable(
            out,
            level,
            "defn",
            &Callable {
                name: &defn.name,
                parameters: &defn.parameters,
                output_type: defn.output_type.as_ref(),
                contract: &defn.contract,
                derivation: defn.derivation.as_ref(),
                body: &defn.body,
            },
        ),
        TopLevel::TypeDefOperator(defn) => format_callable(
            out,
            level,
            "op",
            &Callable {
                name: &defn.name,
                parameters: &defn.parameters,
                output_type: defn.output_type.as_ref(),
                contract: &defn.contract,
                derivation: defn.derivation.as_ref(),
                body: &defn.body,
            },
        ),
        TopLevel::CompileTimeDefn(defn) => format_callable(
            out,
            level,
            "$defn",
            &Callable {
                name: &defn.name,
                parameters: &defn.parameters,
                output_type: defn.output_type.as_ref(),
                contract: &defn.contract,
                derivation: defn.derivation.as_ref(),
                body: &defn.body,
            },
        ),
        TopLevel::Transaction(txn) => {
            let prefix = if txn.is_reactive { "node" } else { "txn" };
            let async_prefix = if txn.is_async { "async " } else { "" };
            format_callable(
                out,
                level,
                &format!("{}{}{}", thread_pin_prefix(txn), async_prefix, prefix),
                &Callable {
                    name: &txn.name,
                    parameters: &txn.parameters,
                    output_type: txn.output_type.as_ref(),
                    contract: &txn.contract,
                    derivation: txn.derivation.as_ref(),
                    body: &txn.body,
                },
            )
        }
        TopLevel::CompileTimeTxn(txn) => format_callable(
            out,
            level,
            "$txn",
            &Callable {
                name: &txn.name,
                parameters: &txn.parameters,
                output_type: txn.output_type.as_ref(),
                contract: &txn.contract,
                derivation: txn.derivation.as_ref(),
                body: &txn.body,
            },
        ),
        TopLevel::StaticStruct(s) => {
            format_struct_into(out, level, s);
        }
        TopLevel::Enum(e) => format_enum_into(e, out, level),
        TopLevel::TypeDef(t) => format_typedef_into(t, out, level),
        TopLevel::Obj(obj) => {
            indent(out, level);
            let _ = write!(out, "obj {}", obj.name);
            if !obj.type_params.is_empty() {
                let _ = write!(out, "<{}>", obj.type_params.join(", "));
            }
            let _ = write!(out, " {{ ... }};");
        }
        TopLevel::Cell(cell) => format_cell(out, level, cell),
        TopLevel::Trigger(trg) => {
            indent(out, level);
            let _ = write!(out, "trg {} @ {};", trg.name, trg.instance);
        }
        TopLevel::Device(dev) => {
            indent(out, level);
            let _ = write!(out, "device {} @ 0x{:x} {{", dev.name, dev.base_address);
            for field in &dev.fields {
                let access = match field.access {
                    crate::ast::top::DeviceAccess::ReadWrite => "rw",
                    crate::ast::top::DeviceAccess::ReadOnly => "ro",
                    crate::ast::top::DeviceAccess::WriteOnly => "wo",
                };
                let _ = write!(out, "\n    {}: {} {};", field.name, field.ty, access);
            }
            let _ = write!(out, "\n}};");
        }
        TopLevel::Budget(b) => {
            indent(out, level);
            let _ = write!(out, "budget {};", b.contract);
        }
        // 2026-09-22 (Slice B): participation facts.
        TopLevel::Unpop(d) => {
            indent(out, level);
            let _ = write!(out, "unpop {};", d.instance);
        }
        TopLevel::ShortCircuit(d) => {
            indent(out, level);
            let _ = write!(out, "shortcircuit unpop {};", d.instance);
        }
        // 2026-11-09: the static hold law (`hold G { facts }`).
        TopLevel::HoldLaw(w) => {
            indent(out, level);
            let _ = write!(out, "hold {}", w.guard);
            for fact in &w.facts {
                indent(out, level + 1);
                let _ = write!(out, "{}", fact);
            }
            indent(out, level);
            out.push('}');
        }
        TopLevel::TriggerBinding { name, instance, .. } => {
            indent(out, level);
            let _ = write!(out, "trg {} @ {};", name, instance);
        }
        TopLevel::BadFn(bf) => {
            indent(out, level);
            writeln!(out, "bad {}(", bf.name).ok();
            // params
            for (i, (pn, pt)) in bf.params.iter().enumerate() {
                if i > 0 {
                    write!(out, ", ").ok();
                }
                write!(out, "{}: {}", pn, pt).ok();
            }
            writeln!(out, ") -> {} {{", bf.ret_type).ok();
            for line in bf.body.lines() {
                writeln!(out, "    {}", line).ok();
            }
            writeln!(out, "}}").ok();
        }
        TopLevel::AsmFn(f) => {
            indent(out, level);
            let _ = write!(out, "asm<{}> {}(", f.target, f.name);
            for (i, (name, ty)) in f.params.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                let _ = write!(out, "{}: {}", name, ty);
            }
            let _ = write!(out, ")");
            let _ = write!(out, " -> {}", f.ret_type);
            let _ = write!(out, " {{ ");
            for instr in &f.body {
                let _ = write!(out, "\"{}\"; ", instr);
            }
            let _ = write!(out, "}};");
        }
        // 2026-09-06 (ISR plan): the canonical form re-renders the explicit
        // mechanism when present; the vector prints literal-or-name as
        // written (round-trip fidelity — the resolution happens at
        // typecheck, not in the printer).
        TopLevel::IsrHandler(h) => {
            indent(out, level);
            if let Some(mech) = &h.mechanism {
                let _ = write!(out, "isr<{}> handler @ ", mech);
            } else {
                out.push_str("isr handler @ ");
            }
            let _ = write!(out, "{}: {}(", h.vector, h.name);
            for (i, (name, ty)) in h.params.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                let _ = write!(out, "{}: {}", name, ty);
            }
            let _ = write!(out, ")");
            let _ = write!(out, " {{ ");
            for stmt in &h.body {
                format_stmt_into(stmt, out, 0);
                out.push(' ');
            }
            let _ = write!(out, "}};");
        }
        TopLevel::Trait(t) => {
            indent(out, level);
            let _ = write!(out, "trait {}", t.name);
            if !t.type_params.is_empty() {
                let params: Vec<String> = t.type_params.iter().map(|p| p.name.clone()).collect();
                let _ = write!(out, "<{}>", params.join(", "));
            }
            let _ = write!(out, " {{ ");
            for (i, (fname, fty)) in t.fields.iter().enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                let _ = write!(out, "{}: {};", fname, fty);
            }
            for f in &t.functions {
                let _ = write!(out, " {};", TopLevel::Definition(f.clone()));
            }
            let _ = write!(out, " }};");
        }
        TopLevel::Impl(i) => {
            indent(out, level);
            let _ = write!(out, "impl {}", i.target);
            if !i.type_params.is_empty() {
                let params: Vec<String> = i.type_params.iter().map(|p| p.name.clone()).collect();
                let _ = write!(out, "<{}>", params.join(", "));
            }
            let _ = write!(out, " {{ ");
            for f in &i.functions {
                let _ = write!(out, " {};", TopLevel::Definition(f.clone()));
            }
            let _ = write!(out, " }};");
        }
        TopLevel::RenderBlock(r) => {
            indent(out, level);
            let _ = write!(out, "render {} {{ {} }};", r.struct_name, r.view_html);
        }
        TopLevel::FabBlock(f) => {
            indent(out, level);
            let _ = write!(
                out,
                "fab {{ board {}mm x {}mm; {} }};",
                f.board.0,
                f.board.1,
                f.placements
                    .iter()
                    .map(|p| format!("place {} @ ({}mm, {}mm) rot {};", p.inst, p.x, p.y, p.rot))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }
        TopLevel::ProtocolDef(p) => {
            indent(out, level);
            let _ = write!(out, "proto {}: {} {{ ... }};", p.name, p.category);
        }
        TopLevel::CompileTimeLet(name, expr) => {
            indent(out, level);
            let _ = write!(out, "$let {} = {};", name, expr);
        }
        TopLevel::CompileTimeConst(name, expr) => {
            indent(out, level);
            let _ = write!(out, "$const {} = {};", name, expr);
        }
        TopLevel::StageBlock(block) => {
            indent(out, level);
            format_stage_block(out, block);
        }
        TopLevel::Statement(stmt) => {
            format_stmt_into(stmt, out, level);
        }
        TopLevel::Fuzzed { item, .. } => format_item_into(item, out, level),
        TopLevel::SyncGroup { domains, item } => {
            indent(out, level);
            let _ = write!(out, "sync<{}> {{ ", domains.join(","));
            format_item_into(item, out, level + 1);
            let _ = write!(out, "}};");
        }
        TopLevel::Signature(s) => {
            indent(out, level);
            let _ = write!(out, "sig {}(", s.name);
            for (i, (name, ty)) in s.params.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                let _ = write!(out, "{}: {}", name, ty);
            }
            let _ = write!(out, ");");
        }
        TopLevel::LinkDependency(l) => {
            indent(out, level);
            let _ = write!(out, "link \"{}\";", l.path);
        }
        TopLevel::ModuleMetadata(meta) => {
            // Deterministic output: sort keys (HashMap iteration order varies).
            let mut keys: Vec<&String> = meta.keys().collect();
            keys.sort();
            for key in keys {
                indent(out, level);
                let _ = write!(out, "attr {}: {};", key, meta[key]);
            }
        }
        TopLevel::Init(init) => {
            indent(out, level);
            let _ = write!(out, "init {}", init.name);
            let _ = write!(out, ":");
            if let Some(bound) = &init.bound {
                let _ = write!(out, " [{}]", crate::ast::display::display_bound_set(bound));
            }
            let _ = write!(out, " {}", init.ty);
            if let Some(value) = &init.value {
                let _ = write!(out, " = {};", value);
            } else {
                let _ = write!(out, " {{ ");
                for stmt in &init.body {
                    let _ = write!(out, "{} ", stmt);
                }
                out.push_str("};");
            }
        }
        TopLevel::Data(t) => {
            indent(out, level);
            let _ = write!(out, "data {}: {} = [", t.name, t.ty);
            for (i, c) in t.cells.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                let _ = write!(out, "{}", c);
            }
            out.push_str("];");
        }
        // 2026-09-30 (D30): the module-config block round-trips as its
        // fenced raw text.
        TopLevel::ModuleConfig(cfg) => {
            indent(out, level);
            out.push_str("###\n");
            out.push_str(cfg.source.trim());
            out.push_str("\n###;");
        }
        TopLevel::ResourceDecl(_)
        | TopLevel::ForeignBinding(_)
        | TopLevel::Codec(_)
        | TopLevel::Assertion { .. }
        | TopLevel::Stylesheet(_)
        | TopLevel::SvgComponent { .. }
        | TopLevel::Cfg(_) => {
            // These legacy/rare forms use the debug Display as a fallback.
            let _ = write!(out, "{}", item);
        }
    }
}

/// 2026-08-13 (layout-keywords plan Phase 5): the set of field names declared
/// `atomic`, from the structured `atomic_fields` metadata List. Shared by the
/// struct and TypeDef formatters so the `atomic` prefix prints for both.
/// 2026-09-06: Returns a map of field name → ordering ("seq", "relaxed",
/// "acquire", "release", "bartered") from the `atomic_fields` metadata.
/// Entries are stored as `"field_name:ordering"`.
fn atomic_field_map(
    metadata: &std::collections::HashMap<String, crate::ast::PropertyValue>,
) -> std::collections::HashMap<&str, &str> {
    match metadata.get("atomic_fields") {
        Some(crate::ast::PropertyValue::List(entries)) => entries
            .iter()
            .filter_map(|e| match e {
                crate::ast::PropertyValue::String(s) => {
                    let (name, ordering) = s.split_once(':').unwrap_or((s.as_str(), "seq"));
                    Some((name, ordering))
                }
                _ => None,
            })
            .collect(),
        _ => std::collections::HashMap::new(),
    }
}

fn format_struct_into(out: &mut String, level: usize, def: &crate::ast::top::StructDef) {
    indent(out, level);
    if def.seq {
        out.push_str("seq ");
    }
    // 2026-08-13 (layout-keywords plan): `pack struct` — bit-contiguous.
    // Packed layouts are order-independent of `seq`, so both may be present.
    if def.pack {
        out.push_str("pack ");
    }
    // 2026-08-13 (layout-keywords plan Phase 6): `union` is standalone —
    // no `struct` keyword, no seq/pack prefixes.
    if def.union {
        let _ = write!(out, "union {}", def.name);
    } else {
        let _ = write!(out, "struct {}", def.name);
    }
    if !def.type_params.is_empty() {
        let params: Vec<String> = def.type_params.iter().map(|p| p.name.clone()).collect();
        let _ = write!(out, "<{}>", params.join(", "));
    }
    let _ = write!(out, " {{ ");
    let atomic = atomic_field_map(&def.metadata);
    for (i, (fname, fty)) in def.fields.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        if let Some(ordering) = atomic.get(fname.as_str()) {
            if *ordering != "seq" {
                out.push_str(ordering);
                out.push(' ');
            }
            out.push_str("atomic ");
        }
        let _ = write!(out, "{}: {};", fname, fty);
    }
    // 2026-08-13 (layout-keywords plan): struct physical-layout metadata prints
    // in the declared form. Deterministic: sorted keys.
    print_metadata_clauses(out, &def.metadata);
    let _ = write!(out, " }};");
}

/// 2026-08-13 (layout-keywords plan): print a type/struct body's metadata —
/// physical-layout keys in the declared `spec <PascalCase>` form, everything
/// else as `attr <key>: <value>`. Deterministic: sorted keys. The internal
/// `atomic_fields` carrier is skipped (the `atomic` field prefix encodes it).
fn print_metadata_clauses(
    out: &mut String,
    metadata: &std::collections::HashMap<String, crate::ast::PropertyValue>,
) {
    let mut meta_keys: Vec<&String> = metadata.keys().collect();
    meta_keys.sort();
    for key in meta_keys {
        if key == "atomic_fields" {
            continue;
        }
        out.push(' ');
        if let Some(spec_name) = spec_display_key(key) {
            let _ = write!(out, "spec {}: {};", spec_name, metadata[key]);
        } else {
            let _ = write!(out, "attr {}: {};", key, metadata[key]);
        }
    }
}

/// 2026-08-13 (layout-keywords plan): lowercase metadata key → PascalCase spec
/// name (the canonical formatter's half of `spec_name_to_key` in the parser —
/// keep in sync). Non-layout keys return None → printed as `attr`.
fn spec_display_key(key: &str) -> Option<&'static str> {
    match key {
        "alignment" => Some("Alignment"),
        "bits" => Some("Bits"),
        "maxbits" => Some("MaxBits"),
        "bytes" => Some("Bytes"),
        "endian" => Some("Endian"),
        // 2026-09-14 (Matrix type plan): shape keys (the parser's
        // spec_name_to_key half — keep in sync).
        "rows" => Some("Rows"),
        "cols" => Some("Cols"),
        "depth" => Some("Depth"),
        _ => None,
    }
}

// 2026-08-22 (Phase 4a): statement-match patterns are the unified
// `ast::expr::Pattern`; Display already renders each, `|` joins here.

/// 2026-08-05: format an enum variant in canonical form.
fn format_enum_variant(v: &EnumVariant) -> String {
    match v {
        EnumVariant::Unit(name) => name.clone(),
        EnumVariant::Tuple(name, types) => {
            let tys: Vec<String> = types.iter().map(|t| t.to_string()).collect();
            format!("{}({})", name, tys.join(", "))
        }
        EnumVariant::Struct(name, fields) => {
            let fields: Vec<String> = fields
                .iter()
                .map(|(n, t)| format!("{}: {}", n, t))
                .collect();
            format!("{}({})", name, fields.join(", "))
        }
    }
}

/// 2026-08-05: the parts of a callable declaration that the canonical
/// formatter needs. Bundled to keep `format_callable` under the parameter
/// limit (Praetor Rule 4).
struct Callable<'a> {
    name: &'a str,
    parameters: &'a [(String, Type)],
    output_type: Option<&'a OutputType>,
    contract: &'a Contract,
    derivation: Option<&'a DerivationBlock>,
    body: &'a [Statement],
}

/// 2026-08-05: format a callable declaration (`defn`, `txn`, `node`, `$defn`).
/// 2026-11-15 (thread-assignment plan): the canonical `on thread` prefix for a
/// node/txn. A `thread` annotation with no value is `on thread any` (the
/// compiler's own choice, written explicitly); an integer value is a pin
/// (`on thread 3`). Absent annotation → empty string (the default, unwritten
/// form). Any other payload shape is not produced by the parser and is
/// rendered as the explicit-any form rather than silently dropped.
fn thread_pin_prefix(txn: &Transaction) -> String {
    let Some(annotation) = txn.modifiers.iter().find(|m| m.name == "thread") else {
        return String::new();
    };
    match &annotation.value {
        Some(Expr::Decimal(n)) => format!("on thread {n} "),
        _ => "on thread any ".to_string(),
    }
}

fn format_callable(out: &mut String, level: usize, keyword: &str, c: &Callable) {
    indent(out, level);
    let _ = write!(out, "{} {}", keyword, c.name);
    if !c.parameters.is_empty() {
        out.push('(');
        format_named_types(out, c.parameters);
        out.push(')');
    }
    if let Some(oty) = c.output_type {
        let _ = write!(out, " -> {}", oty);
    }
    // 2026-12-05 (issue #201): `format_contract` returns empty for an omitted
    // contract, so only add the separating space when there is a contract to
    // separate.
    let contract = format_contract(c.contract);
    if !contract.is_empty() {
        let _ = write!(out, " {}", contract);
    }
    if let Some(deriv) = c.derivation {
        let _ = write!(out, " {}", deriv);
    }
    let _ = write!(out, " {{");
    if !c.body.is_empty() {
        out.push('\n');
        format_block(c.body, level + 1, out);
        indent(out, level);
    } else {
        out.push(' ');
    }
    let _ = write!(out, "}};");
}

/// 2026-08-05: format a braced block statement: `<header> { body };`.
/// `header` already includes the opening brace.
/// `when cond { … };` for a runtime guard, or
/// `hold cond { … } through Type;` for a conditional mechanism (the strategy
/// marker lives inside the guarded body as `MetadataAssignment("through", …)`).
fn format_guarded(out: &mut String, level: usize, cond: &Expr, body: &[Statement]) {
    let strategy = through_strategy(body);
    let keyword = if strategy.is_some() || is_hold_marker_body(body) {
        "hold"
    } else {
        "when"
    };
    let facts: Vec<Statement> = body
        .iter()
        .filter(|s| !is_hold_marker(s) && !is_through_marker(s))
        .cloned()
        .collect();
    indent(out, level);
    let _ = write!(out, "{} {} {{", keyword, cond);
    if facts.is_empty() {
        out.push(' ');
    } else {
        out.push('\n');
        format_block(&facts, level + 1, out);
        indent(out, level);
    }
    out.push('}');
    match strategy {
        Some(ty) => {
            let _ = write!(out, " through {};", ty);
        }
        None => out.push(';'),
    }
}

fn is_hold_marker_body(body: &[Statement]) -> bool {
    body.iter().any(is_hold_marker)
}

fn is_hold_marker(stmt: &Statement) -> bool {
    matches!(
        stmt,
        Statement::MetadataAssignment(key, PropertyValue::Bool(true)) if key == "hold"
    )
}

fn is_through_marker(stmt: &Statement) -> bool {
    matches!(
        stmt,
        Statement::MetadataAssignment(key, PropertyValue::Identifier(_)) if key == "through"
    )
}

fn through_strategy(body: &[Statement]) -> Option<&str> {
    body.iter().find_map(|s| match s {
        Statement::MetadataAssignment(key, PropertyValue::Identifier(name)) if key == "through" => {
            Some(name.as_str())
        }
        _ => None,
    })
}

fn format_braced(out: &mut String, level: usize, header: &str, body: &[Statement]) {
    indent(out, level);
    out.push_str(header);
    if !body.is_empty() {
        out.push('\n');
        format_block(body, level + 1, out);
        indent(out, level);
    } else {
        out.push(' ');
    }
    let _ = write!(out, "}};");
}

/// 2026-08-05: format a statement block with indentation. Leaf statements use
/// the debug `Display`; block-like statements recurse.
fn format_block(stmts: &[Statement], level: usize, out: &mut String) {
    for stmt in stmts {
        format_stmt_into(stmt, out, level);
    }
}

fn format_stmt_into(stmt: &Statement, out: &mut String, level: usize) {
    match stmt {
        Statement::Guarded(cond, body) => format_guarded(out, level, cond, body),
        Statement::Foreach {
            item,
            list,
            body,
            modifiers,
            ..
        } => {
            let head = if modifiers.iter().any(|m| m.name == "parallel") {
                format!("parallel({} in {}) {{", item, list)
            } else {
                let prefix: String = modifiers.iter().map(|m| format!("{} ", m.name)).collect();
                format!("{}foreach({} in {}) {{", prefix, item, list)
            };
            format_braced(out, level, &head, body);
        }
        Statement::Block(body) => format_braced(out, level, "{", body),
        Statement::SyncBlock(body) => format_braced(out, level, "sync {", body),
        Statement::Match { expr, arms } => {
            indent(out, level);
            let _ = write!(out, "match {} {{", expr);
            for arm in arms {
                out.push('\n');
                indent(out, level + 1);
                let _ = write!(
                    out,
                    "{} =>",
                    arm.patterns
                        .iter()
                        .map(|p| p.to_string())
                        .collect::<Vec<_>>()
                        .join(" | ")
                );
                if !arm.body.is_empty() {
                    out.push('\n');
                    format_block(&arm.body, level + 2, out);
                    indent(out, level + 1);
                } else {
                    out.push_str(" {}");
                }
            }
            out.push('\n');
            indent(out, level);
            let _ = write!(out, "}};");
        }
        Statement::InlineDefn(defn) => format_callable(
            out,
            level,
            "$defn",
            &Callable {
                name: &defn.name,
                parameters: &defn.parameters,
                output_type: defn.output_type.as_ref(),
                contract: &defn.contract,
                derivation: defn.derivation.as_ref(),
                body: &defn.body,
            },
        ),
        _ => {
            indent(out, level);
            let _ = write!(out, "{}", stmt);
        }
    }
    out.push('\n');
}

/// 2026-08-05: canonical contract rendering.
///
/// 2026-12-05 (issue #201): an OMITTED contract renders as nothing at all.
/// The previous form always emitted `[pre][post]`, so a defn with no brackets
/// became `[true][true]` — which the typechecker rejects as a tautology
/// ("the contract [true][true] asserts nothing"). The formatter's own doc
/// comment argued the brackets were needed for idempotence, but the value
/// that must round-trip is `explicit`, not the bracket text: emitting no
/// brackets re-parses to `explicit == false`, which formats to no brackets
/// again. The flag distinguishes a written pair from default predicates.
/// 2026-12-26: a single precondition also has `explicit == false`.
/// Preserve its non-default predicate. This branch can retire once each
/// contract side carries its own source provenance.
pub fn format_contract(c: &Contract) -> String {
    let mut out = String::new();
    if c.explicit || c.watchdog.is_some() {
        let _ = write!(out, "[{}][{}]", c.pre_condition, c.post_condition);
    } else if c.post_condition == Expr::Bool(true) && c.pre_condition != Expr::Bool(true) {
        let _ = write!(out, "[{}]", c.pre_condition);
    }
    if let Some(w) = &c.watchdog {
        format_watchdog(&mut out, w);
    }
    out
}

/// 2026-08-05: format a watchdog clause after the pre/post brackets.
fn format_watchdog(out: &mut String, w: &WatchdogSpec) {
    out.push(if w.is_required { '!' } else { '?' });
    let _ = write!(out, "[{}]", w.condition);
    if let Some(cyc) = w.cycles_bound {
        let _ = write!(out, " within {} cyc", cyc);
    } else if let Some(ns) = w.deadline_ns {
        format_deadline(out, ns);
    }
    if let Some(on_fire) = &w.on_fire {
        let _ = write!(out, " -> {}", on_fire.handler);
        if let Some(arg) = &on_fire.arg {
            let _ = write!(out, "({})", arg);
        } else {
            out.push_str("()");
        }
    }
}

/// 2026-08-05: deterministic unit selection for a deadline in nanoseconds.
/// Reparse of the emitted unit yields the same `deadline_ns`, so formatting
/// is idempotent.
fn format_deadline(out: &mut String, ns: u64) {
    if ns % 60_000_000_000 == 0 {
        let _ = write!(out, " within {} min", ns / 60_000_000_000);
        return;
    }
    if ns % 1_000_000_000 == 0 {
        let _ = write!(out, " within {} s", ns / 1_000_000_000);
        return;
    }
    if ns % 1_000_000 == 0 {
        let _ = write!(out, " within {} ms", ns / 1_000_000);
        return;
    }
    let _ = write!(out, " within {} ns", ns);
}

/// 2026-08-05: format an `import` item.
fn format_import_into(import: &Import, out: &mut String, level: usize) {
    indent(out, level);
    let symbols: Vec<String> = import
        .symbols
        .iter()
        .map(|(l, e)| {
            if l == e {
                l.clone()
            } else {
                format!("{}: {}", l, e)
            }
        })
        .collect();
    let symbols = symbols.join(", ");
    match &import.kind {
        ImportKind::Literal(path) => {
            if symbols.is_empty() {
                let _ = write!(out, "import \"{}\";", path);
            } else {
                let _ = write!(out, "import {{ {} }} from \"{}\";", symbols, path);
            }
        }
        ImportKind::Registry(name) => {
            if symbols.is_empty() {
                let _ = write!(out, "import <{}>;", name);
            } else {
                let _ = write!(out, "import {{ {} }} from <{}>;", symbols, name);
            }
        }
    }
}

/// 2026-08-05: format an `enum` item.
fn format_enum_into(e: &EnumDefinition, out: &mut String, level: usize) {
    indent(out, level);
    let _ = write!(out, "enum {}", e.name);
    if !e.type_params.is_empty() {
        let params: Vec<String> = e.type_params.iter().map(|p| p.name.clone()).collect();
        let _ = write!(out, "<{}>", params.join(", "));
    }
    let _ = write!(out, " {{ ");
    for (i, v) in e.variants.iter().enumerate() {
        if i > 0 {
            out.push_str("; ");
        }
        let _ = write!(out, "{}", format_enum_variant(v));
    }
    let _ = write!(out, " }};");
}

/// 2026-08-05: format a `type` item.
fn format_type_slots(t: &TypeDef, out: &mut String) {
    let atomic = atomic_field_map(&t.body.metadata);
    for (i, slot) in t.body.slots.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        if let Some(ordering) = atomic.get(slot.name.as_str()) {
            if *ordering != "seq" {
                out.push_str(ordering);
                out.push(' ');
            }
            out.push_str("atomic ");
        }
        let _ = write!(out, "{}: {};", slot.name, slot.ty);
    }
}

fn format_typedef_into(t: &TypeDef, out: &mut String, level: usize) {
    indent(out, level);
    let object =
        t.coll || !t.body.members.is_empty() || !t.ports_in.is_empty() || !t.ports_out.is_empty();
    if t.seq {
        out.push_str("seq ");
    }
    if t.coll {
        out.push_str("coll ");
    }
    out.push_str(if object { "obj " } else { "type " });
    out.push_str(&t.name);
    format_header(out, &t.type_params, &t.ports_in, &t.ports_out);
    if let Some(protocol) = &t.protocol {
        let _ = write!(out, ": {}", protocol);
    }
    let _ = write!(out, " {{ ");
    format_type_slots(t, out);
    // 2026-08-13 (layout-keywords plan): TypeDef metadata round-trips via the
    // shared printer (spec form for physical-layout keys, `attr` otherwise).
    print_metadata_clauses(out, &t.body.metadata);
    for member in &t.body.members {
        out.push('\n');
        format_item_into(member, out, level + 1);
    }
    if !t.body.members.is_empty() {
        out.push('\n');
        indent(out, level);
        out.push_str("};");
        return;
    }
    let _ = write!(out, " }};");
}

#[cfg(test)]
mod contract_render_tests {
    use super::format_contract;
    use crate::ast::{Contract, Expr};

    /// Invariant 3 (issue #201): an omitted contract renders as NOTHING.
    ///
    /// The old renderer always emitted `[pre][post]`, so a contract-less defn
    /// formatted to `[true][true]` — which the typechecker rejects as a
    /// tautology, making `brievc fmt` output uncompilable. `explicit` is the
    /// authority; the bracket text was only ever a proxy for it.
    #[test]
    fn contractless_defn_round_trips_without_brackets() {
        let implicit = Contract::new(Expr::Bool(true), Expr::Bool(true));
        assert!(
            !implicit.explicit,
            "no brackets in source ⇒ explicit == false"
        );
        assert_eq!(
            format_contract(&implicit),
            "",
            "an omitted contract must render empty, never `[true][true]`"
        );

        let mut explicit = Contract::new(Expr::Bool(true), Expr::Bool(true));
        explicit.explicit = true;
        assert_eq!(
            format_contract(&explicit),
            "[true][true]",
            "an authored contract still renders its brackets"
        );
    }
}
