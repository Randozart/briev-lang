// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! A private leaf receives a pointer to captured scalars and base addresses.
//! Only enabled lanes dereference the latter. The byte cursor advances even
//! for skipped lanes and is shared by all stage sources.
use super::{BadOperand, Chain, Functions, Script, Span, allocation, arrays, input};
use crate::parser::bad::script::{instr, vectors};

impl Chain {
    // Like vector homes, this per-site storage assumes nonrecursive scripts.
    // No calls intervene between capture and the consuming leaf.
    pub(super) fn stage_table(
        &self,
        f: &mut Functions<'_>,
        s: &mut Script,
        span: Span,
    ) -> Result<BadOperand, String> {
        let name = format!(".pipeline.{}", span.start);
        let lanes = (self.indices.len() * 2).next_multiple_of(4);
        let base = BadOperand::Name(vectors::slot_address(f, s, &name, lanes, span));
        let mut ptr = base.clone();
        for (i, text) in self.inputs[2..].iter().enumerate() {
            let mut value = input(s, text)?;
            if matches!(value, BadOperand::Int(_)) {
                let tmp = BadOperand::Name(s.fresh());
                s.body.push(instr("mov", vec![tmp.clone(), value], span));
                value = tmp;
            }
            if i != 0 {
                let next = BadOperand::Name(s.fresh());
                s.emit(
                    next.clone(),
                    ("add", 64),
                    vec![ptr, BadOperand::Int(8)],
                    span,
                );
                ptr = next;
            }
            s.body.push(instr("store", vec![value, ptr.clone()], span));
        }
        Ok(base)
    }

    pub(super) fn table_loop(
        &self,
        family: &str,
        summary: &mut String,
    ) -> Result<Vec<String>, String> {
        let masked = self.mask.is_some();
        let (init, head, tail) = match (family, masked) {
            ("x86_64", false) => ("xorq %r11, %r11", arrays::X86_LEFT, arrays::X86_TAIL),
            ("x86_64", true) => ("xorq %r11, %r11", arrays::X86_LEFT, arrays::X86_MASK_TAIL),
            ("aarch64", false) => ("mov x9, #0", arrays::ARM_LEFT, arrays::ARM_TAIL),
            ("aarch64", true) => ("mov x9, #0", arrays::ARM_LEFT, arrays::ARM_MASK_TAIL),
            ("riscv64", false) => ("li t2, 0", "", arrays::RV_LOOP),
            ("riscv64", true) => ("li t2, 0", "", arrays::RV_MASK),
            _ => return Err(format!("unsupported counted pipeline target {family}")),
        };
        let mut out = vec![init.into()];
        if masked && family == "aarch64" {
            out.push("mov x7, x5".into());
        }
        out.extend(head.trim().lines().map(String::from));
        if !head.is_empty() {
            self.group_table(&mut out, family, summary);
        }
        for line in tail.trim().lines() {
            match line {
                "SCALAR" => {
                    self.scalar_table(&mut out, family, summary);
                    if !masked && family == "aarch64" {
                        // ARM_TAIL uses a post-indexed load instead of a separate add.
                        out.push("add x9, x9, #4".into());
                    }
                }
                _ if line.starts_with("RHS add") => out.push(
                    line[4..]
                        .replace("%rdx", "%r11")
                        .replace("x2", "x9")
                        .replace("a2", "t2"),
                ),
                _ if line.starts_with("RHS ") => (),
                _ => out.push(line.into()),
            }
        }
        Ok(out)
    }

    fn check_overlap(&self, out: &mut Vec<String>, family: &str) {
        let x86 = family == "x86_64";
        let check = if x86 {
            arrays::X86_RIGHT.replace("%rdx", "%r8")
        } else {
            arrays::ARM_RIGHT.replace("x2", "x6")
        };
        for (i, operand) in self.inputs[2..].iter().enumerate() {
            if !operand.starts_with('[') {
                continue;
            }
            load_slot(out, family, i, if x86 { 8 } else { 6 });
            out.extend(check.trim().lines().map(String::from));
        }
    }

    fn group_table(&self, out: &mut Vec<String>, family: &str, summary: &mut String) {
        let x86 = family == "x86_64";
        self.check_overlap(out, family);
        let plan = self.vector_plan(x86);
        let hits = plan.stages.iter().filter(|u| !u.load).count();
        summary.push_str(&format!(
            ", {hits} SIMD RHS register hits per full enabled group, {} preloaded broadcasts",
            plan.splats.len()
        ));
        // Only captured values may cross the mask classifier and back edge.
        for &(idx, reg) in &plan.splats {
            vector_input(out, family, idx, reg, false);
        }
        let classify = match (x86, self.mask.is_some()) {
            (true, true) => arrays::X86_MASK,
            (false, true) => arrays::ARM_MASK,
            _ => "1:",
        };
        out.extend(classify.trim().lines().map(String::from));
        out.push(
            if x86 {
                "movdqu (%rsi), %xmm1"
            } else {
                "ldr q1, [x1]"
            }
            .into(),
        );
        for (&(op, i), usage) in self.stages.iter().zip(plan.stages) {
            if usage.load {
                vector_input(
                    out,
                    family,
                    i,
                    usage.reg,
                    self.inputs[2 + i].starts_with('['),
                );
            }
            allocation::compute(x86, out, op, [1, 1, usage.reg]);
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

    fn scalar_table(&self, out: &mut Vec<String>, family: &str, summary: &mut String) {
        let plan = self.scalar_plan(family);
        let hits = plan.iter().filter(|u| !u.load).count();
        summary.push_str(&format!(
            ", {hits} scalar RHS register hits per enabled lane"
        ));
        for (&(op, i), usage) in self.stages.iter().zip(plan) {
            let r = usage.reg;
            let array = self.inputs[2 + i].starts_with('[');
            if usage.load {
                scalar_input(out, family, i, r, array);
            }
            match family {
                "x86_64" => {
                    let mnemonic = if op.name == "mul" { "imul" } else { op.name };
                    let rhs = x86_rhs(r, array);
                    out.push(format!("{mnemonic}l {rhs}, %eax"));
                }
                "aarch64" => out.push(format!("{} w5, w5, w{r}", op.neon)),
                _ => out.push(format!("{} t0, t0, t{r}", op.rv)),
            }
        }
    }
}

// The scratch register can address a single-use operand directly.
fn x86_rhs(r: usize, array: bool) -> String {
    if array && r == 8 {
        return "(%r8,%r11)".into();
    }
    format!("%r{r}d")
}

fn scalar_input(out: &mut Vec<String>, family: &str, i: usize, r: usize, array: bool) {
    load_slot(out, family, i, r);
    if array {
        match family {
            "x86_64" if r == 8 => (), // Fold single-use loads into arithmetic.
            "x86_64" => out.push(format!("movl (%r{r},%r11), %r{r}d")),
            "aarch64" => out.push(format!("ldr w{r}, [x{r}, x9]")),
            _ => out.extend([format!("add t{r}, t{r}, t2"), format!("lw t{r}, 0(t{r})")]),
        }
    }
}

fn vector_input(out: &mut Vec<String>, family: &str, idx: usize, reg: usize, array: bool) {
    let x86 = family == "x86_64";
    load_slot(out, family, idx, if x86 { 8 } else { 6 });
    match (x86, array) {
        (true, true) => out.push(format!("movdqu (%r8,%r11), %xmm{reg}")),
        (true, false) => out.extend([
            format!("movd %r8d, %xmm{reg}"),
            format!("pshufd $0, %xmm{reg}, %xmm{reg}"),
        ]),
        (false, true) => out.push(format!("ldr q{reg}, [x6, x9]")),
        (false, false) => out.push(format!("dup v{reg}.4s, w6")),
    }
}

// Use a register offset when the table exceeds an ISA's immediate range.
fn load_slot(out: &mut Vec<String>, family: &str, index: usize, r: usize) {
    let off = index * 8;
    match family {
        "x86_64" => out.push(format!("movq {off}(%rdx), %r{r}")),
        "aarch64" if index < 4096 => out.push(format!("ldr x{r}, [x2, #{off}]")),
        "aarch64" => out.extend([
            format!("movz x{r}, #{}", off & 65535),
            format!("movk x{r}, #{}, lsl #16", off >> 16),
            format!("ldr x{r}, [x2, x{r}]"),
        ]),
        _ if off < 2048 => out.push(format!("ld t{r}, {off}(a2)")),
        _ => out.extend([
            format!("li t{r}, {off}"),
            format!("add t{r}, a2, t{r}"),
            format!("ld t{r}, 0(t{r})"),
        ]),
    }
}
