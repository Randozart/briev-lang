//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Linux private ABI: destination, left, right, unsigned count, maximum,
//! then the optional mask pointer. A broadcast leaf takes a scalar in
//! place of the right pointer. The mask is also a forward dependency.
//! A destination 1..15 bytes above an input can affect a later lane in
//! the same group. Larger distances cross a completed store boundary.
use super::{BadOperand, Decision, Functions, Op, Request, Script, Span, comparisons};
use crate::ast::bad::{BadRawBlock, BadTopLevel};

const MAX_LANES: i64 = i64::MAX / 4;

pub(super) fn lower(
    f: &mut Functions<'_>,
    s: &mut Script,
    r: &Request<'_>,
    span: Span,
) -> Result<(), String> {
    let args: Vec<_> = r.args.split(',').map(str::trim).collect();
    let (n, operands) = args.split_last().ok_or("missing array count")?;
    validate(r, operands.len())?;
    let broadcast = !operands[2].starts_with('[');
    // lane_capacity only recognizes bracketed addresses. Always include
    // the mask, even when the preceding operand is a scalar.
    let (count, limit) = extent(s, n, operands)?;
    let mut args = vec![
        s.packed_pointer(operands[0], true, 0)?,
        s.packed_pointer(operands[1], false, 0)?,
        if broadcast {
            s.read(operands[2], 32)?
        } else {
            s.packed_pointer(operands[2], false, 0)?
        },
        count,
        BadOperand::Int(limit),
    ];
    if let Some(mask) = operands.get(3) {
        args.push(s.packed_pointer(mask, false, 0)?);
    }
    let name = ensure_leaf(f, r, span, broadcast)?;
    f.call(s, &name, args, span)?;
    let lanes = if f.family == "riscv64" { 1 } else { 4 };
    let mut recipe = describe(r, f.family, lanes, limit, operands.get(3).copied());
    if broadcast {
        recipe.push_str(&format!(", broadcast {} (low 32 bits)", operands[2]));
    }
    let prefix = match r.mode {
        "masked" => "MASK.",
        "comparison" => "CMP.",
        _ => "",
    };
    f.calls.packed.insert(
        span.start,
        Decision {
            line: span.line,
            operation: format!("{prefix}{}", r.op.name.to_ascii_uppercase()),
            request: r.mode,
            count: Some(n.to_string()),
            lanes,
            recipe,
        },
    );
    Ok(())
}

// Keep pointer and scalar ABIs distinct even when both occur in one program.
fn ensure_leaf(
    f: &mut Functions<'_>,
    r: &Request<'_>,
    span: Span,
    broadcast: bool,
) -> Result<String, String> {
    let kind = match (r.mode, broadcast) {
        ("comparison", true) => "broadcast",
        ("masked", true) => "masked_scalar",
        ("array", true) => "array_scalar",
        _ => r.mode,
    };
    let name = format!("packed.{kind}.{}", r.op.name);
    if !f.leaves.contains_key(&name) {
        let leaf = if r.mode == "comparison" {
            comparisons::build(f.family, r.op, &name, span, broadcast)?
        } else {
            build(f.family, r, &name, span, broadcast)?
        };
        f.leaves.insert(name.clone(), leaf);
    }
    Ok(name)
}

fn validate(r: &Request<'_>, len: usize) -> Result<(), String> {
    let masked = r.mode == "masked";
    match (masked, len) {
        (true, 4) | (false, 3) => (),
        (true, _) => {
            return Err(
                "use MASK.ADD.nx32 [destination], [left], [right] or scalar, [mask], count".into(),
            );
        }
        (false, _) if r.mode == "comparison" => {
            return Err("use CMP.GT.nx32 [mask], [left], [right] or scalar, count".into());
        }
        _ => {
            return Err(
                "use ADD.nx32 [destination], [left], [right] or scalar, count in elements".into(),
            );
        }
    }
    if r.op.copy() {
        return Err(
            "counted operations require binary arithmetic or logic and an integer lane count"
                .into(),
        );
    }
    Ok(())
}

fn describe(r: &Request<'_>, family: &str, lanes: usize, limit: i64, mask: Option<&str>) -> String {
    let mut recipe = r.op.baseline(family, lanes);
    if family == "aarch64" && r.mode == "comparison" {
        match r.op.name {
            "ne" => recipe.push_str(" + invert"),
            "lt" | "le" | "lo" | "ls" => recipe.push_str(" reversed"),
            _ => (),
        }
    }
    if lanes == 4 {
        recipe.push_str(", scalar tail and forward overlap fallback");
    }
    if r.mode == "masked" && lanes == 4 {
        recipe.push_str(", SIMD only for fully enabled groups, scalar mixed lanes");
    }
    if let Some(mask) = mask {
        recipe.push_str(&format!(
            ", mask {mask} skips zero lanes without data access"
        ));
    }
    recipe.push_str(&format!(", maximum {limit} elements"));
    if r.mode == "comparison" {
        recipe.push_str(", true = 0xffffffff, false = 0");
    }
    recipe
}

pub(super) fn extent(
    s: &mut Script,
    n: &str,
    operands: &[&str],
) -> Result<(BadOperand, i64), String> {
    if n.ends_with(".addr") {
        return Err("use an integer element count, not an address".into());
    }
    let count = s.read(n, 64)?;
    let limit = operands
        .iter()
        .filter_map(|a| s.lane_capacity(a))
        .min()
        .map_or(MAX_LANES, |v| v as i64);
    if let BadOperand::Int(value) = count
        && !(0..=limit).contains(&value)
    {
        return Err(format!(
            "array count {value} exceeds the valid extent. Use 0 through {limit} elements"
        ));
    }
    Ok((count, limit))
}

fn build(
    family: &str,
    r: &Request<'_>,
    name: &str,
    span: Span,
    broadcast: bool,
) -> Result<BadRawBlock, String> {
    let masked = r.mode == "masked";
    let op = r.op;
    let mut lines = Vec::new();
    let (head, classify, tail) = match (family, masked) {
        ("x86_64", false) => (X86_LEFT, "1:", X86_TAIL),
        ("x86_64", true) => (X86_LEFT, X86_MASK, X86_MASK_TAIL),
        ("aarch64", false) => (ARM_LEFT, "1:", ARM_TAIL),
        ("aarch64", true) => (ARM_LEFT, ARM_MASK, ARM_MASK_TAIL),
        ("riscv64", false) => ("", "", RV_LOOP),
        ("riscv64", true) => ("", "", RV_MASK),
        _ => return Err(format!("unsupported counted array target {family}")),
    };
    if family == "aarch64" && masked {
        // x5 is scratch in the ordinary overlap and scalar paths.
        lines.push("mov x7, x5".into());
    }
    append(&mut lines, head);
    if broadcast {
        scalar_group(&mut lines, family, op, classify);
    } else if !head.is_empty() {
        array_group(&mut lines, family, op, classify)?;
    }
    let body = scalar_op(family, op, broadcast);
    append(&mut lines, &finish(tail, &body, broadcast));
    Ok(BadRawBlock {
        target: family.into(),
        name: Some(format!("__bad_fn_{name}")),
        lines,
        span,
    })
}

fn array_group(
    lines: &mut Vec<String>,
    family: &str,
    op: &Op,
    classify: &str,
) -> Result<(), String> {
    append(
        lines,
        if family == "x86_64" {
            X86_RIGHT
        } else {
            ARM_RIGHT
        },
    );
    append(lines, classify);
    // The checked four-lane library body leaves count and mask untouched.
    let key = format!("packed.{}4", op.name);
    let BadTopLevel::RawBlock(mut chunk) = super::super::dispatch::helper(family, &key)? else {
        return Err("expected a raw four-lane library routine".into());
    };
    if chunk.lines.pop().as_deref() != Some("ret") {
        return Err(
            "invalid four-lane library routine. Restore the matching std.simd library".into(),
        );
    }
    lines.extend(chunk.lines);
    Ok(())
}

// Keep the replicated word outside the mask classifier's scratch registers.
// Short or overlapping ranges branch directly to scalar code using the ABI word.
fn scalar_group(lines: &mut Vec<String>, family: &str, op: &Op, classify: &str) {
    match family {
        "x86_64" => {
            append(lines, "movd %edx, %xmm3\npshufd $0, %xmm3, %xmm3");
            append(lines, classify);
            lines.push("movdqu (%rsi), %xmm0".into());
            if op.name == "mul" {
                // Both even and odd products use the same multiplier.
                append(lines, X86_MUL);
            } else {
                lines.push(format!("{} %xmm3, %xmm0", op.sse));
            }
            lines.push("movdqu %xmm0, (%rdi)".into());
        }
        "aarch64" => {
            lines.push("dup v1.4s, w2".into());
            append(lines, classify);
            lines.push("ldr q0, [x1]".into());
            lines.push(format!("{} v0{v}, v0{v}, v1{v}", op.neon, v = op.view()));
            lines.push("str q0, [x0]".into());
        }
        _ => lines.push("sext.w t1, a2".into()),
    }
}

const X86_MUL: &str = r"
movdqa %xmm0, %xmm1
psrldq $4, %xmm1
pmuludq %xmm3, %xmm0
pmuludq %xmm3, %xmm1
pshufd $0x88, %xmm0, %xmm0
pshufd $0x88, %xmm1, %xmm1
punpckldq %xmm1, %xmm0";

fn scalar_op(family: &str, op: &Op, broadcast: bool) -> String {
    match family {
        "x86_64" => {
            let scalar = if op.name == "mul" { "imul" } else { op.name };
            let rhs = if broadcast { "%edx" } else { "(%rdx)" };
            format!("{scalar}l {rhs}, %eax")
        }
        "aarch64" => format!(
            "{} w5, w5, {}",
            op.neon,
            if broadcast { "w2" } else { "w6" }
        ),
        _ => format!("{} t0, t0, t1", op.rv),
    }
}

// RHS marks only the load and pointer increments for an array operand.
// A scalar keeps its argument register intact across all iterations.
pub(super) fn finish(template: &str, scalar: &str, broadcast: bool) -> String {
    template
        .lines()
        .filter_map(|line| match line.strip_prefix("RHS ") {
            Some(_) if broadcast => None,
            Some(instruction) => Some(instruction),
            None if line == "SCALAR" => Some(scalar),
            None => Some(line),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn append(lines: &mut Vec<String>, text: &str) {
    lines.extend(text.trim().lines().map(str::to_owned));
}

pub(super) const X86_LEFT: &str = r"
cmpq %r8, %rcx
ja 9f
cmpq $4, %rcx
jb 2f
movq %rdi, %rax
subq %rsi, %rax
decq %rax
cmpq $15, %rax
jb 2f";
pub(super) const X86_RIGHT: &str = r"
movq %rdi, %rax
subq %rdx, %rax
decq %rax
cmpq $15, %rax
jb 2f";
pub(super) const X86_TAIL: &str = r"
addq $16, %rdi
addq $16, %rsi
RHS addq $16, %rdx
subq $4, %rcx
cmpq $4, %rcx
jae 1b
2:
testq %rcx, %rcx
jz 4f
3:
movl (%rsi), %eax
SCALAR
movl %eax, (%rdi)
addq $4, %rdi
addq $4, %rsi
RHS addq $4, %rdx
decq %rcx
jnz 3b
4:
ret
9:
ud2";

pub(super) const ARM_LEFT: &str = r"
cmp x3, x4
b.hi 9f
cmp x3, #4
b.lo 2f
sub x5, x0, x1
sub x5, x5, #1
cmp x5, #15
b.lo 2f";
pub(super) const ARM_RIGHT: &str = r"
sub x5, x0, x2
sub x5, x5, #1
cmp x5, #15
b.lo 2f";
pub(super) const ARM_TAIL: &str = r"
add x0, x0, #16
add x1, x1, #16
RHS add x2, x2, #16
sub x3, x3, #4
cmp x3, #4
b.hs 1b
2:
cbz x3, 4f
3:
ldr w5, [x1], #4
RHS ldr w6, [x2], #4
SCALAR
str w5, [x0], #4
subs x3, x3, #1
b.ne 3b
4:
ret
9:
brk #0";

pub(super) const RV_LOOP: &str = r"
bltu a4, a3, 9f
beqz a3, 4f
3:
lw t0, 0(a1)
RHS lw t1, 0(a2)
SCALAR
sw t0, 0(a0)
addi a0, a0, 4
addi a1, a1, 4
RHS addi a2, a2, 4
addi a3, a3, -1
bnez a3, 3b
4:
ret
9:
ebreak";

// Classify only complete mask groups. Skip empty groups, run the library
// body for full groups, and guard each data access in mixed groups. The
// scalar path also handles all forward hazards and the final short group.
pub(super) const X86_MASK: &str = r"
movq %rdi, %rax
subq %r9, %rax
decq %rax
cmpq $15, %rax
jb 2f
1:
movdqu (%r9), %xmm0
pxor %xmm1, %xmm1
pcmpeqd %xmm1, %xmm0
movmskps %xmm0, %eax
cmpl $15, %eax
je 6f
testl %eax, %eax
jnz 7f";

pub(super) const X86_MASK_TAIL: &str = r"
6:
addq $16, %rdi
addq $16, %rsi
RHS addq $16, %rdx
addq $16, %r9
subq $4, %rcx
cmpq $4, %rcx
jae 1b
2:
testq %rcx, %rcx
jz 4f
movq %rcx, %r10
jmp 3f
7:
movl $4, %r10d
3:
cmpl $0, (%r9)
je 5f
movl (%rsi), %eax
SCALAR
movl %eax, (%rdi)
5:
addq $4, %rdi
addq $4, %rsi
RHS addq $4, %rdx
addq $4, %r9
decq %rcx
decq %r10
jnz 3b
cmpq $4, %rcx
jae 1b
testq %rcx, %rcx
jnz 2b
4:
ret
9:
ud2";

pub(super) const ARM_MASK: &str = r"
sub x5, x0, x7
sub x5, x5, #1
cmp x5, #15
b.lo 2f
1:
ldr q0, [x7]
cmeq v0.4s, v0.4s, #0
addv s0, v0.4s
fmov w5, s0
cmn w5, #4
b.eq 6f
cbnz w5, 7f";

pub(super) const ARM_MASK_TAIL: &str = r"
6:
add x0, x0, #16
add x1, x1, #16
RHS add x2, x2, #16
add x7, x7, #16
sub x3, x3, #4
cmp x3, #4
b.hs 1b
2:
cbz x3, 4f
mov x8, x3
b 3f
7:
mov x8, #4
3:
ldr w5, [x7], #4
cbz w5, 5f
ldr w5, [x1]
RHS ldr w6, [x2]
SCALAR
str w5, [x0]
5:
add x0, x0, #4
add x1, x1, #4
RHS add x2, x2, #4
sub x3, x3, #1
subs x8, x8, #1
b.ne 3b
cmp x3, #4
b.hs 1b
cbnz x3, 2b
4:
ret
9:
brk #0";

pub(super) const RV_MASK: &str = r"
bltu a4, a3, 9f
beqz a3, 4f
3:
lw t0, 0(a5)
beqz t0, 5f
lw t0, 0(a1)
RHS lw t1, 0(a2)
SCALAR
sw t0, 0(a0)
5:
addi a0, a0, 4
addi a1, a1, 4
RHS addi a2, a2, 4
addi a5, a5, 4
addi a3, a3, -1
bnez a3, 3b
4:
ret
9:
ebreak";
