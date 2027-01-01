//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Fixed-width operations have an exact byte extent even when split across
//! narrower instructions. Queries describe one full-width arithmetic op.
pub(super) mod allocation;
mod arrays;
mod comparisons;
pub(super) mod pipeline;
mod reductions;
use super::{BadOperand, Script, Span, functions::Functions, split_ws};

#[derive(Clone, serde::Serialize)]
pub(crate) struct Decision {
    pub line: usize,
    pub lanes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<String>,
    pub request: &'static str,
    pub operation: String,
    pub recipe: String,
}

pub(super) struct Request<'a> {
    op: &'static Op,
    mode: &'static str,
    lanes: usize,
    args: &'a str,
}

pub(super) fn parse(piece: &str) -> Option<Request<'_>> {
    let (word, rest) = split_ws(piece);
    let (mode, op, args) = match word.to_ascii_lowercase().as_str() {
        "has" | "has.runtime" => {
            let (dst, op) = rest.split_once(',')?;
            let mode = if word.eq_ignore_ascii_case("has") {
                "query"
            } else {
                "runtime query"
            };
            (mode, op.trim(), dst.trim())
        }
        "require" | "dispatch" => {
            let (op, args) = split_ws(rest);
            let mode = if word.eq_ignore_ascii_case("require") {
                "required"
            } else {
                "dispatch"
            };
            (mode, op, args)
        }
        _ => ("portable", word, rest),
    };
    if mode == "portable" {
        let lower = op.to_ascii_lowercase();
        if let Some((prefix, name)) = lower
            .strip_suffix(".nx32")
            .and_then(|op| op.split_once('.'))
        {
            let (mode, ops) = match prefix {
                "reduce" => ("reduction", OPS),
                "mask" => ("masked", OPS),
                "cmp" => ("comparison", comparisons::OPS),
                _ => return None,
            };
            let op = ops.iter().find(|o| o.name == name)?;
            return Some(Request {
                op,
                mode,
                lanes: 4,
                args,
            });
        }
    }
    let (name, width) = op.split_once('.')?;
    let lanes = match width.to_ascii_lowercase().as_str() {
        "4x32" => 4,
        "8x32" => 8,
        "nx32" if mode == "portable" => 4,
        _ => return None,
    };
    let op = OPS.iter().find(|o| o.name.eq_ignore_ascii_case(name))?;
    Some(Request {
        op,
        mode: if width.eq_ignore_ascii_case("nx32") {
            "array"
        } else {
            mode
        },
        lanes,
        args,
    })
}

struct Op {
    name: &'static str,
    sse: &'static str,
    avx: &'static str,
    neon: &'static str,
    rv: &'static str,
}

const OPS: &[Op] = &[
    Op {
        name: "add",
        sse: "paddd",
        avx: "vpaddd",
        neon: "add",
        rv: "addw",
    },
    Op {
        name: "sub",
        sse: "psubd",
        avx: "vpsubd",
        neon: "sub",
        rv: "subw",
    },
    Op {
        name: "mul",
        sse: "pmuludq+shuffle",
        avx: "vpmulld",
        neon: "mul",
        rv: "mulw",
    },
    Op {
        name: "and",
        sse: "pand",
        avx: "vpand",
        neon: "and",
        rv: "and",
    },
    Op {
        name: "or",
        sse: "por",
        avx: "vpor",
        neon: "orr",
        rv: "or",
    },
    Op {
        name: "xor",
        sse: "pxor",
        avx: "vpxor",
        neon: "eor",
        rv: "xor",
    },
    Op {
        name: "load",
        sse: "",
        avx: "",
        neon: "",
        rv: "",
    },
    Op {
        name: "store",
        sse: "",
        avx: "",
        neon: "",
        rv: "",
    },
];

impl Op {
    fn copy(&self) -> bool {
        matches!(self.name, "load" | "store")
    }
    fn single_instruction(&self, family: &str, lanes: usize) -> bool {
        lanes == 4 && (family == "aarch64" || (family == "x86_64" && self.name != "mul"))
    }
    fn baseline(&self, family: &str, lanes: usize) -> String {
        let count = if lanes == 8 { "2 × " } else { "" };
        match family {
            "x86_64" => format!("{count}SSE2 {}", self.sse),
            "aarch64" => format!("{count}NEON {} {}", self.neon, self.view()),
            _ => format!("scalar RV64 {} per lane", self.rv),
        }
    }
    fn view(&self) -> &'static str {
        if matches!(self.name, "and" | "or" | "xor") {
            ".16b"
        } else {
            ".4s"
        }
    }
    fn specialize(&self, line: &mut String) {
        let (mnemonic, rest) = split_ws(line);
        *line = match mnemonic {
            "vpaddd" => format!("{} {rest}", self.avx),
            "jmp" if rest == "__bad_fn_packed.add8" => {
                format!("jmp __bad_fn_packed.{}8", self.name)
            }
            "paddd" => format!("{} {rest}", self.sse),
            "add" if rest.starts_with('v') => {
                format!("{} {}", self.neon, rest.replace(".4s", self.view()))
            }
            "addw" => format!("{} {rest}", self.rv),
            _ => return,
        };
    }
}

// Specialize only the bundled ADD templates, never user assembly.
pub(super) fn helper(
    family: &str,
    name: &str,
    items: Vec<super::BadTopLevel>,
) -> Option<super::BadTopLevel> {
    use super::BadTopLevel::RawBlock;
    let key = name.strip_prefix("packed.")?;
    let runtime = key.strip_prefix("runtime.");
    let id = runtime.or_else(|| key.strip_suffix(['4', '8']))?;
    let op = OPS.iter().find(|op| !op.copy() && id == op.name);
    let template = match op {
        _ if runtime.is_some() => "packed.runtime8",
        None => name,
        Some(op) if family == "x86_64" && op.name == "mul" => name,
        _ if key.ends_with('4') => "packed.add4",
        _ => "packed.add8",
    };
    let label = format!("__bad_fn_{template}");
    let RawBlock(mut block) = items
        .into_iter()
        .find(|i| matches!(i,RawBlock(b) if b.target==family && b.name.as_ref()==Some(&label)))?
    else {
        unreachable!()
    };
    block.name = Some(format!("__bad_fn_{name}"));
    if let Some(op) = op {
        for line in &mut block.lines {
            op.specialize(line);
        }
    }
    Some(RawBlock(block))
}

fn operands(
    functions: &mut Functions<'_>,
    script: &mut Script,
    request: &Request<'_>,
    span: Span,
) -> Result<Vec<BadOperand>, String> {
    let args: Vec<_> = request.args.split(',').map(str::trim).collect();
    let lanes = request.lanes;
    let mut pointer =
        |arg: &str, write| super::vectors::pointer(functions, script, arg, (write, lanes), span);
    match (request.op.name, args.as_slice()) {
        ("load", [dst, src]) if !dst.starts_with('[') && src.starts_with('[') => {
            Ok(vec![pointer(dst, true)?, pointer(src, false)?])
        }
        ("store", [dst, src]) if dst.starts_with('[') && !src.starts_with('[') => {
            Ok(vec![pointer(dst, true)?, pointer(src, false)?])
        }
        ("load" | "store", _) => {
            Err("use LOAD.4x32 value, [source] or STORE.4x32 [destination], value".into())
        }
        (_, [dst, a, b]) => {
            let left = pointer(a, false)?;
            let right = pointer(b, false)?;
            Ok(vec![pointer(dst, true)?, left, right])
        }
        _ => Err("use three packed operands, for example ADD.4x32 result, left, right".into()),
    }
}

fn check_script(functions: &Functions<'_>, script: &mut Script) -> Result<(), String> {
    if !functions.imports.simd() {
        return Err("packed operations require import std.simd before data".into());
    }
    if *script.numbered.get_or_insert(false) {
        return Err("packed operations use ABI calls. Use symbolic registers".into());
    }
    Ok(())
}

pub(super) fn lower(
    functions: &mut Functions<'_>,
    script: &mut Script,
    request: Request<'_>,
    span: Span,
) -> Result<(), String> {
    check_script(functions, script)?;
    if request.mode == "reduction" {
        return reductions::lower(functions, script, &request, span);
    }
    if matches!(request.mode, "array" | "masked" | "comparison") {
        return arrays::lower(functions, script, &request, span);
    }
    let recipe = select(functions, script, &request, span)?;
    let Request { mode, lanes, .. } = request;
    functions.calls.packed.insert(
        span.start,
        Decision {
            line: span.line,
            lanes,
            operation: request.op.name.to_ascii_uppercase(),
            count: None,
            request: mode,
            recipe,
        },
    );
    Ok(())
}

fn select(
    functions: &mut Functions<'_>,
    script: &mut Script,
    request: &Request<'_>,
    span: Span,
) -> Result<String, String> {
    let Request {
        op,
        mode,
        lanes,
        args,
    } = *request;
    if op.copy() {
        if mode != "portable" {
            return Err("packed LOAD and STORE do not accept capability modifiers".into());
        }
        let inputs = operands(functions, script, request, span)?;
        functions.call(script, &format!("packed.copy{lanes}"), inputs, span)?;
        return Ok(format!(
            "{} byte copy via private vector storage",
            lanes * 4
        ));
    }
    let native = op.single_instruction(functions.family, lanes);
    if mode == "required" && !native {
        return Err(format!(
            "{} has no single baseline {}.{lanes}x32 instruction. Remove REQUIRE to allow splitting or multi-instruction lowering",
            functions.family,
            op.name.to_ascii_uppercase()
        ));
    }
    if matches!(
        (mode, lanes, functions.family),
        ("dispatch" | "runtime query", 8, "x86_64")
    ) {
        return runtime8(functions, script, request, span);
    }
    if matches!(mode, "query" | "runtime query") {
        script.write(
            args,
            ("mov", 64),
            vec![BadOperand::Int(native.into())],
            span,
        )?;
        return Ok(if native { "available" } else { "unavailable" }.into());
    }
    let inputs = operands(functions, script, request, span)?;
    functions.call(script, &format!("packed.{}{lanes}", op.name), inputs, span)?;
    Ok(op.baseline(functions.family, lanes))
}

fn runtime8(
    functions: &mut Functions<'_>,
    script: &mut Script,
    request: &Request<'_>,
    span: Span,
) -> Result<String, String> {
    let query = request.mode == "runtime query";
    let mut inputs = if query {
        vec![BadOperand::Int(0); 3]
    } else {
        operands(functions, script, request, span)?
    };
    inputs.push(BadOperand::Int(query.into()));
    let result = functions.call(
        script,
        &format!("packed.runtime.{}", request.op.name),
        inputs,
        span,
    )?;
    if query {
        script.write(request.args, ("mov", 64), vec![result], span)?;
        return Ok("AVX2 probe (CPUID and XCR0)".into());
    }
    Ok(format!(
        "AVX2 {} if CPUID and XCR0 permit, otherwise {}",
        request.op.avx,
        request.op.baseline(functions.family, 8)
    ))
}
