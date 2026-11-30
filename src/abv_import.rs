// ===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// ===----------------------------------------------------------------------===//

use crate::ast::{Expr, Statement, TopLevel};
use crate::backend::spirv::runner::{AbvElement, RunnerArtifact};
use std::fmt::Write;
use std::path::Path;

pub type CompileAbv = dyn Fn(&Path) -> Result<RunnerArtifact, String>;

const BRIDGE_SYMBOL: &str = "briev_abv_import_run";
// No source identifier can spell this binding, so callers can only reach
// the bridge through its typed receiver.
const BRIDGE_BINDING: &str = "abv import bridge";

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
        let element = match port.element {
            AbvElement::I64 => "Int",
            AbvElement::F32 => "Float32",
        };
        args.push(format!("buffer_{i}: Ptr<{element}[{}]>", port.count));
        params.push(format!("buffer_{i}: Int"));
        addresses.push(format!("buffer_{i} as Int"));
    }
    let source = format!(
        "frgn {BRIDGE_SYMBOL}({}) -> Int from #System;\n\
         obj {object} {{\n\
             spec Bits: 0; spec Alignment: 1;\n\
             defn run({}) -> Int {{ term {BRIDGE_SYMBOL}({}); }};\n\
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
        TopLevel::TypeDef(object),
        _,
    ] = items.as_mut_slice()
    else {
        return Err(format!(
            "{filename}: invalid generated accelerated interface"
        ));
    };
    let [TopLevel::Definition(method)] = object.body.members.as_mut_slice() else {
        return Err(format!("{filename}: invalid generated accelerated method"));
    };
    let [Statement::Term(Some(Expr::Call(name, _, _)))] = method.body.as_mut_slice() else {
        return Err(format!("{filename}: invalid generated accelerated call"));
    };
    binding.briev_name = Some(BRIDGE_BINDING.into());
    *name = BRIDGE_BINDING.into();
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
        "#define BRIEV_ABV_LIBRARY\n{}\n#include <pthread.h>\n\
         int64_t {BRIDGE_SYMBOL}({params}) {{\n  \
         static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;\n  \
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
    out.push_str(
        "  if (pthread_mutex_lock(&lock) != 0) return BRIEV_ABV_DEVICE_ERROR;\n  \
         int status = briev_accel_available() ? BRIEV_ABV_DEVICE_ERROR :\n      \
         briev_abv_run(buffers, sizeof(buffers) / sizeof(buffers[0]) - 1);\n  \
         pthread_mutex_unlock(&lock);\n  \
         return status;\n}\n",
    );
    Ok(out)
}
