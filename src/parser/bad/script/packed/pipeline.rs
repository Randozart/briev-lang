// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! Counted expressions retain all intermediates in one lane accumulator.
mod reuse;
mod table;
use super::{BadOperand, Decision, Functions, OPS, Op, Script, Span, allocation, arrays};
use crate::ast::bad::BadRawBlock;

struct Chain {
    inputs: Vec<String>,
    stages: Vec<(&'static Op, usize)>,
    extent: Option<usize>,
    mask: Option<String>,
    indices: std::collections::BTreeMap<String, usize>,
}

impl Chain {
    fn address(&mut self, s: &Script, text: &str) -> Result<String, String> {
        let (addr, size) = s.pipeline_address(text)?;
        if self.inputs.is_empty() {
            self.extent = size;
        } else if size != self.extent {
            self.extent = None;
        }
        Ok(addr)
    }

    fn stage(&mut self, s: &Script, text: &str) -> Result<(), String> {
        let (word, rhs) = super::split_ws(text.trim());
        let word = word.to_ascii_lowercase();
        let name = word.strip_suffix(".nx32").unwrap_or(&word);
        let op = OPS
            .iter()
            .find(|op| !op.copy() && op.name == name)
            .ok_or("expected ADD, SUB, MUL, AND, OR or XOR on 32-bit lanes")?;
        if rhs.is_empty() || rhs.contains(',') {
            return Err("each counted stage takes one array or scalar".into());
        }
        let value = if rhs.starts_with('[') {
            self.address(s, rhs)?
        } else {
            rhs.to_owned()
        };
        let idx = *self.indices.entry(value.clone()).or_insert_with(|| {
            self.inputs.push(value);
            self.inputs.len() - 3
        });
        self.stages.push((op, idx));
        Ok(())
    }

    fn count(&self, explicit: Option<&str>) -> Result<String, String> {
        if let Some(n) = explicit {
            return Ok(n.trim().into());
        }
        self.extent.map(|n| n.to_string()).ok_or_else(|| {
            "cannot infer equal .32 extents. Use [destination], count = [source] |> ADD 1".into()
        })
    }

    fn arguments(
        &self,
        f: &mut Functions<'_>,
        s: &mut Script,
        n: &str,
        span: Span,
    ) -> Result<(Vec<BadOperand>, i64), String> {
        let operands: Vec<_> = self
            .inputs
            .iter()
            .chain(&self.mask)
            .map(String::as_str)
            .collect();
        let (count, limit) = arrays::extent(s, n, &operands)?;
        let mut args = vec![
            s.packed_pointer(&self.inputs[0], true, 0)?,
            s.packed_pointer(&self.inputs[1], false, 0)?,
        ];
        if self.uses_table() {
            args.push(self.stage_table(f, s, span)?);
        } else {
            args.push(input(s, &self.inputs[2])?);
        }
        args.extend([count, BadOperand::Int(limit)]);
        if let Some(mask) = &self.mask {
            args.push(s.packed_pointer(mask, false, 0)?);
        } else if !self.uses_table() && self.inputs.len() == 4 {
            args.push(input(s, &self.inputs[3])?);
        }
        Ok((args, limit))
    }

    fn uses_table(&self) -> bool {
        self.mask.is_some() || self.inputs.len() > 4
    }
}

fn input(s: &mut Script, operand: &str) -> Result<BadOperand, String> {
    if operand.starts_with('[') {
        return s.packed_pointer(operand, false, 0);
    }
    s.read(operand, 32)
}

pub(in crate::parser::bad::script) fn lower(
    f: &mut Functions<'_>,
    s: &mut Script,
    piece: &str,
    span: Span,
) -> Result<(), String> {
    super::check_script(f, s)?;
    let (dst, expr) = piece
        .split_once('=')
        .ok_or("expected [destination] = [seed] |> ADD 1")?;
    let mut fields = dst.split(',').map(str::trim);
    let dst = fields.next().unwrap_or_default();
    let n = fields.next();
    let mask = fields.next();
    if fields.next().is_some() {
        return Err("use [destination], count, [mask] = [seed] |> ADD 1".into());
    }
    let (seed, rest) = expr.split_once("|>").ok_or("missing counted stage")?;
    let mut chain = Chain {
        inputs: Vec::new(),
        stages: Vec::new(),
        extent: None,
        indices: Default::default(),
        mask: mask
            .map(|m| s.pipeline_address(m).map(|a| a.0))
            .transpose()?,
    };
    for text in [dst, seed] {
        let addr = chain.address(s, text.trim())?;
        chain.inputs.push(addr);
    }
    let mut line = span.line + seed.matches('\n').count();
    for stage in rest.split("|>") {
        chain
            .stage(s, stage)
            .map_err(|e| format!("stage on line {line}: {e}"))?;
        line += stage.matches('\n').count();
    }
    let count = chain.count(n)?;
    let (args, limit) = chain.arguments(f, s, &count, span)?;
    let name = format!("packed.pipeline.{}", span.start);
    let mut reuse = String::new();
    let lines = chain.emit(f.family, &mut reuse)?;
    f.leaves.insert(
        name.clone(),
        BadRawBlock {
            target: f.family.into(),
            name: Some(format!("__bad_fn_{name}")),
            lines,
            span,
        },
    );
    f.call(s, &name, args, span)?;
    let lanes = if f.family == "riscv64" { 1 } else { 4 };
    let stages = chain
        .stages
        .iter()
        .map(|(op, i)| format!("{} {}", op.name.to_ascii_uppercase(), chain.inputs[2 + i]))
        .collect::<Vec<_>>()
        .join(" → ");
    let path = match f.family {
        "x86_64" => "SSE2 with scalar tail and overlap fallback",
        "aarch64" => "NEON with scalar tail and overlap fallback",
        _ => "scalar RV64",
    };
    let origin = if n.is_some() { "explicit" } else { "inferred" };
    let mut recipe = format!(
        "{} from {}, {origin} count, maximum {limit} elements, {path}, unbracketed inputs broadcast",
        chain.inputs[0], chain.inputs[1]
    );
    if chain.uses_table() {
        recipe.push_str(&format!(", {} staged right inputs", chain.indices.len()));
        recipe.push_str(&reuse);
    }
    if let Some(mask) = &chain.mask {
        recipe.push_str(&format!(", mask {mask} guards all data accesses"));
    }
    f.calls.packed.insert(
        span.start,
        Decision {
            line: span.line,
            lanes,
            count: Some(count),
            request: "pipeline",
            operation: stages,
            recipe,
        },
    );
    Ok(())
}

// x2/rdx and x5/r9 carry the two inputs. The ARM overlap check normally
// clobbers x5, so preserve the second argument in x7 before the first check.
impl Chain {
    fn emit(&self, family: &str, summary: &mut String) -> Result<Vec<String>, String> {
        if self.uses_table() {
            return self.table_loop(family, summary);
        }
        let (head, tail) = match family {
            "x86_64" => (arrays::X86_LEFT, arrays::X86_TAIL),
            "aarch64" => (arrays::ARM_LEFT, arrays::ARM_TAIL),
            "riscv64" => ("", arrays::RV_LOOP),
            _ => return Err(format!("unsupported counted pipeline target {family}")),
        };
        let mut lines = Vec::new();
        if family == "aarch64" && self.inputs.len() == 4 {
            lines.push("mov x7, x5".into());
        }
        lines.extend(head.trim().lines().map(String::from));
        if !head.is_empty() {
            self.group(&mut lines, family == "x86_64");
        }
        let mut scalar = Vec::new();
        for &(op, i) in &self.stages {
            scalar_stage(
                &mut scalar,
                family,
                op,
                i,
                self.inputs[2 + i].starts_with('['),
            );
        }
        // The single-op ARM tail has a post-indexed RHS load. Repeated
        // operands must keep the original address through the last stage.
        if family == "aarch64" {
            self.advance(&mut scalar, family, "add x2, x2, #4");
        }
        for line in tail.trim().lines() {
            match line {
                "SCALAR" => lines.extend(scalar.iter().cloned()),
                _ if line.starts_with("RHS ldr ") || line.starts_with("RHS lw ") => (),
                _ if line.starts_with("RHS ") => self.advance(&mut lines, family, line),
                _ => lines.push(line.into()),
            }
        }
        Ok(lines)
    }

    fn advance(&self, out: &mut Vec<String>, family: &str, line: &str) {
        for (i, input) in self.inputs[2..].iter().enumerate() {
            if !input.starts_with('[') {
                continue;
            }
            let step = line.trim_start_matches("RHS ");
            let adjusted = match family {
                "x86_64" => step.replace("%rdx", ["%rdx", "%r9"][i]),
                "aarch64" => step.replace("x2", ["x2", "x7"][i]),
                _ => step.replace("a2", ["a2", "a5"][i]),
            };
            out.push(adjusted);
        }
    }

    fn group(&self, out: &mut Vec<String>, x86: bool) {
        let mut loads = Vec::new();
        for (i, input) in self.inputs[2..].iter().enumerate() {
            let r = i + 2;
            let ptr = ["%rdx", "%r9"][i];
            let arm = [2, 7][i];
            match (x86, input.starts_with('[')) {
                (true, true) => {
                    out.extend(
                        arrays::X86_RIGHT
                            .trim()
                            .lines()
                            .map(|l| l.replace("%rdx", ptr)),
                    );
                    loads.push(format!("movdqu ({ptr}), %xmm{r}"));
                }
                (false, true) => {
                    out.extend(
                        arrays::ARM_RIGHT
                            .trim()
                            .lines()
                            .map(|l| l.replace("x2", &format!("x{arm}"))),
                    );
                    loads.push(format!("ldr q{r}, [x{arm}]"));
                }
                (true, false) => {
                    let reg = ["%edx", "%r9d"][i];
                    out.push(format!("movd {reg}, %xmm{r}"));
                    out.push(format!("pshufd $0, %xmm{r}, %xmm{r}"));
                }
                (false, false) => out.push(format!("dup v{r}.4s, w{arm}")),
            }
        }
        out.push("1:".into());
        out.push(
            if x86 {
                "movdqu (%rsi), %xmm1"
            } else {
                "ldr q1, [x1]"
            }
            .into(),
        );
        out.extend(loads);
        for &(op, i) in &self.stages {
            allocation::compute(x86, out, op, [1, 1, 2 + i]);
        }
        out.push(
            if x86 {
                "movdqu %xmm1, (%rdi)"
            } else {
                "str q1, [x0]"
            }
            .into(),
        );
    }
}

fn scalar_stage(out: &mut Vec<String>, family: &str, op: &Op, i: usize, array: bool) {
    match family {
        "x86_64" => {
            let rhs = if array {
                ["(%rdx)", "(%r9)"]
            } else {
                ["%edx", "%r9d"]
            };
            let mnemonic = if op.name == "mul" { "imul" } else { op.name };
            out.push(format!("{mnemonic}l {}, %eax", rhs[i]));
        }
        "aarch64" => {
            let mut r = [2, 7][i];
            if array {
                out.push(format!("ldr w6, [x{r}]"));
                r = 6;
            }
            out.push(format!("{} w5, w5, w{r}", op.neon));
        }
        _ => {
            let mut reg = ["a2", "a5"][i];
            if array {
                out.push(format!("lw t1, 0({reg})"));
                reg = "t1";
            }
            out.push(format!("{} t0, t0, {reg}", op.rv));
        }
    }
}
