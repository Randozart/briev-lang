// ===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// ===----------------------------------------------------------------------===//

use crate::ast::{Expr, Import, Statement, TopLevel};
use crate::backend::spirv::runner::{AbvElement, AbvPort, RunnerArtifact};
use std::fmt::Write;
use std::path::Path;

pub type CompileAbv = dyn Fn(&Path) -> Result<RunnerArtifact, String>;

const BRIDGE_SYMBOL: &str = "briev_abv_import_run";
// No source identifier can spell this binding, so callers can only reach
// the bridge through its typed receiver.
const BRIDGE_BINDING: &str = "abv import bridge";
const PREPARED_SYMBOL: &str = "briev_abv_import_prepared";
const PREPARED_BINDING: &str = "abv prepared bridge";

// Nonnegative operation IDs retain the existing prepared bridge layout.
fn transfers(ports: &[AbvPort]) -> impl Iterator<Item = (usize, &'static str)> {
    ports.iter().enumerate().flat_map(|(i, p)| {
        p.input
            .then_some((i, "upload"))
            .into_iter()
            .chain(p.output.then_some((i, "read")))
    })
}

/// 2026-11-30: Project the runner's checked buffer table as an ordinary
/// alias receiver. The method alone narrows raw bridge addresses to fixed
/// array pointers. Keep the bridge and this signature derived from one table.
pub(crate) fn project(
    path: &Path,
    alias: &str,
    runner: &RunnerArtifact,
) -> Result<Vec<TopLevel>, String> {
    let ports = runner.ports.as_ref().ok_or_else(|| format!(
        "accelerated module '{}' has a schedule that cannot be called from a host; use an ordinary buffer-backed schedule with known writes",
        path.display()
    ))?;
    let object = format!("AbvModule_{alias}");
    let mut args = Vec::new();
    let mut params = Vec::new();
    let mut addresses = Vec::new();
    for (i, port) in ports.iter().enumerate() {
        let element = port.element.briev_name();
        args.push(format!("buffer_{i}: Ptr<{element}[{}]>", port.count));
        params.push(format!("buffer_{i}: Int"));
        addresses.push(format!("buffer_{i} as Int"));
    }
    let mut methods = String::new();
    for (name, op, params, session) in [
        ("prepare", 0, "", "0"),
        ("execute", 1, "session: Int", "session"),
        ("close", 2, "session: Int", "session"),
        ("enqueue", -1, "session: Int", "session"),
        ("wait", -2, "session: Int", "session"),
    ] {
        writeln!(
            methods,
            "defn {name}({params}) -> Int {{ term {PREPARED_SYMBOL}({op}, {session}, 0); }};"
        )
        .unwrap();
    }
    for (id, (i, verb)) in transfers(ports).enumerate() {
        writeln!(methods, "defn {verb}_{}(session: Int, {}) -> Int {{ term {PREPARED_SYMBOL}({}, session, {}); }};",
                 ports[i].name, args[i], id + 3, addresses[i]).unwrap();
    }
    let source = format!(
        "frgn {BRIDGE_SYMBOL}({}) -> Int from #System;\n\
         frgn {PREPARED_SYMBOL}(op_id: Int, session: Int, address: Int) -> Int from #System;\n\
         obj {object} {{\n\
             spec Bits: 0; spec Alignment: 1;\n\
             defn run({}) -> Int {{ term {BRIDGE_SYMBOL}({}); }};\n\
             {methods}\n\
         }};\n\
         let {alias}: {object} = {object} {{}};\n",
        params.join(", "),
        args.join(", "),
        addresses.join(", "),
    );
    let filename = path.to_string_lossy();
    let tokens = crate::pipeline::lex_for_path("generated.bv", &source)?;
    let mut items = crate::pipeline::parse(&filename, &tokens, &source)?;
    let [
        TopLevel::ForeignBinding(binding),
        TopLevel::ForeignBinding(prepared),
        TopLevel::TypeDef(object),
        _,
    ] = items.as_mut_slice()
    else {
        return Err(format!(
            "{filename}: invalid generated accelerated interface"
        ));
    };
    binding.briev_name = Some(BRIDGE_BINDING.into());
    prepared.briev_name = Some(PREPARED_BINDING.into());
    for member in &mut object.body.members {
        let TopLevel::Definition(method) = member else {
            return Err(format!("{filename}: invalid generated accelerated method"));
        };
        let [Statement::Term(Some(Expr::Call(name, _, _)))] = method.body.as_mut_slice() else {
            return Err(format!("{filename}: invalid generated accelerated call"));
        };
        *name = if name == BRIDGE_SYMBOL {
            BRIDGE_BINDING
        } else {
            PREPARED_BINDING
        }
        .into();
    }
    // 2026-12-18 (#281): the native host signature spells unsigned byte
    // ports as `Byte`. That is a stdlib type (std/types.bv), not a primordial;
    // import it only for hosts that actually have a byte port so float/int
    // hosts keep their existing type universe and emitted metadata.
    if ports.iter().any(|port| port.element == AbvElement::U8) {
        items.insert(
            0,
            TopLevel::Import(Import::literal("std/types.bv", Vec::new())),
        );
    }
    Ok(items)
}

/// 2026-11-30: The imported module owns the runner's static projection for
/// the duration of one call. Serialize access across host workers and use
/// the same validate/stage/run/publish lifecycle as the C entry point.
pub fn bridge_source(runner: &RunnerArtifact) -> Result<String, String> {
    let ports = runner
        .ports
        .as_ref()
        .ok_or("accelerated module has no host interface")?;
    let params = (0..ports.len())
        .map(|i| format!("uintptr_t buffer_{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let params = if params.is_empty() { "void" } else { &params };
    let mut out = format!(
        "#define BRIEV_ABV_PREPARED\n#define BRIEV_ABV_LIBRARY\n{}\n#include <pthread.h>\n\
         int64_t {BRIDGE_SYMBOL}({params}) {{\n  \
         BrievAbvBuffer buffers[] = {{\n",
        runner.source
    );
    for (i, port) in ports.iter().enumerate() {
        let pointer = format!("(void *)buffer_{i}");
        let input = if port.input { &pointer } else { "NULL" };
        let output = if port.output { &pointer } else { "NULL" };
        writeln!(
            out,
            "    {{ \"{}\", {}, {}, {input}, {output} }},",
            port.name,
            port.element.c_name(),
            port.count
        )
        .map_err(|e| e.to_string())?;
    }
    out.push_str("    {0},\n  };\n");
    for i in 0..ports.len() {
        writeln!(out, "  if (!buffer_{i}) return BRIEV_ABV_INVALID_BINDING;")
            .map_err(|e| e.to_string())?;
    }
    out.push_str("  return briev_abv_run(buffers, sizeof(buffers) / sizeof(buffers[0]) - 1);\n}\n");
    emit_prepared_operations(&mut out, ports);
    Ok(out)
}

fn emit_prepared_operations(out: &mut String, ports: &[AbvPort]) {
    out.push_str("static const struct { const char *name; int upload; } abv_operations[] = {\n");
    for (i, verb) in transfers(ports) {
        writeln!(
            out,
            "  {{ \"{}\", {} }},",
            ports[i].name,
            u8::from(verb == "upload")
        )
        .unwrap();
    }
    out.push_str("  {NULL, 0}\n};\n");
    out.push_str(include_str!("backend/spirv/abv_session.inc"));
}
