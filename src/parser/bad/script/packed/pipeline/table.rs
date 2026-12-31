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

    pub(super) fn table_loop(&self, family: &str) -> Result<Vec<String>, String> {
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
            self.group_table(&mut out, family);
        }
        for line in tail.trim().lines() {
            match line {
                "SCALAR" => {
                    self.scalar_table(&mut out, family);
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

    fn group_table(&self, out: &mut Vec<String>, family: &str) {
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
            load_slot(out, family, i);
            out.extend(check.trim().lines().map(String::from));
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
        for &(op, i) in &self.stages {
            load_slot(out, family, i);
            let load = match (x86, self.inputs[2 + i].starts_with('[')) {
                (true, true) => "movdqu (%r8,%r11), %xmm2",
                (true, false) => "movd %r8d, %xmm2\npshufd $0, %xmm2, %xmm2",
                (false, true) => "ldr q2, [x6, x9]",
                (false, false) => "dup v2.4s, w6",
            };
            out.extend(load.lines().map(String::from));
            allocation::compute(x86, out, op, [1, 1, 2]);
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

    fn scalar_table(&self, out: &mut Vec<String>, family: &str) {
        for &(op, i) in &self.stages {
            load_slot(out, family, i);
            let array = self.inputs[2 + i].starts_with('[');
            match family {
                "x86_64" => {
                    let mnemonic = if op.name == "mul" { "imul" } else { op.name };
                    let rhs = if array { "(%r8,%r11)" } else { "%r8d" };
                    out.push(format!("{mnemonic}l {rhs}, %eax"));
                }
                "aarch64" => {
                    if array {
                        out.push("ldr w6, [x6, x9]".into());
                    }
                    out.push(format!("{} w5, w5, w6", op.neon));
                }
                _ => {
                    if array {
                        out.extend(["add t1, t1, t2".into(), "lw t1, 0(t1)".into()]);
                    }
                    out.push(format!("{} t0, t0, t1", op.rv));
                }
            }
        }
    }
}

// Use a register offset when the table exceeds an ISA's immediate range.
fn load_slot(out: &mut Vec<String>, family: &str, index: usize) {
    let off = index * 8;
    match family {
        "x86_64" => out.push(format!("movq {off}(%rdx), %r8")),
        "aarch64" if index < 4096 => out.push(format!("ldr x6, [x2, #{off}]")),
        "aarch64" => out.extend([
            format!("movz x6, #{}", off & 65535),
            format!("movk x6, #{}, lsl #16", off >> 16),
            "ldr x6, [x2, x6]".into(),
        ]),
        _ if off < 2048 => out.push(format!("ld t1, {off}(a2)")),
        _ => out.extend([
            format!("li t1, {off}"),
            "add t1, a2, t1".into(),
            "ld t1, 0(t1)".into(),
        ]),
    }
}
