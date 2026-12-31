//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Linux private ABI: destination, left, right, unsigned count, maximum.
//! A destination 1..15 bytes above an input can affect a later lane in
//! the same group. Larger distances cross a completed store boundary.
use super::{BadOperand, Decision, Functions, Op, Request, Script, Span};
use crate::ast::bad::{BadRawBlock, BadTopLevel};

const MAX_LANES: i64 = i64::MAX / 4;

pub(super) fn lower(
    f: &mut Functions<'_>,
    s: &mut Script,
    r: &Request<'_>,
    span: Span,
) -> Result<(), String> {
    let args: Vec<_> = r.args.split(',').map(str::trim).collect();
    let [dst, left, right, n] = args.as_slice() else {
        return Err("use ADD.nx32 [destination], [left], [right], count in elements".into());
    };
    if r.op.copy() {
        return Err(
            "counted operations require binary arithmetic or logic and an integer lane count"
                .into(),
        );
    }
    let (count, limit) = extent(s, n, &[dst, left, right])?;
    let args = vec![
        s.packed_pointer(dst, true, 0)?,
        s.packed_pointer(left, false, 0)?,
        s.packed_pointer(right, false, 0)?,
        count,
        BadOperand::Int(limit),
    ];
    let name = format!("packed.array.{}", r.op.name);
    if !f.leaves.contains_key(&name) {
        let leaf = build(f.family, r.op, &name, span)?;
        f.leaves.insert(name.clone(), leaf);
    }
    f.call(s, &name, args, span)?;
    let lanes = if f.family == "riscv64" { 1 } else { 4 };
    let mut recipe = r.op.baseline(f.family, lanes);
    if lanes == 4 {
        recipe.push_str(", scalar tail and forward overlap fallback");
    }
    recipe.push_str(&format!(", maximum {limit} elements"));
    f.calls.packed.insert(
        span.start,
        Decision {
            line: span.line,
            operation: r.op.name.to_ascii_uppercase(),
            request: "array",
            count: Some(n.to_string()),
            lanes,
            recipe,
        },
    );
    Ok(())
}

pub(super) fn extent(
    s: &mut Script,
    n: &str,
    addresses: &[&str],
) -> Result<(BadOperand, i64), String> {
    if n.ends_with(".addr") {
        return Err("use an integer element count, not an address".into());
    }
    let count = s.read(n, 64)?;
    let limit = addresses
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

fn build(family: &str, op: &Op, name: &str, span: Span) -> Result<BadRawBlock, String> {
    let mut lines = Vec::new();
    if family != "riscv64" {
        append(
            &mut lines,
            if family == "x86_64" {
                X86_HEAD
            } else {
                ARM_HEAD
            },
        );
        // Inline the checked four-lane library body. Its input registers
        // match the first three parameters and it leaves count untouched.
        let key = format!("packed.{}4", op.name);
        let BadTopLevel::RawBlock(mut chunk) = super::super::dispatch::helper(family, &key)? else {
            unreachable!()
        };
        if chunk.lines.pop().as_deref() != Some("ret") {
            return Err(
                "invalid four-lane library routine. Restore the matching std.simd library".into(),
            );
        }
        lines.extend(chunk.lines);
    }
    let (tail, scalar) = match family {
        "x86_64" => (X86_TAIL, if op.name == "mul" { "imul" } else { op.name }),
        "aarch64" => (ARM_TAIL, op.neon),
        _ => (RV_LOOP, op.rv),
    };
    append(&mut lines, &tail.replace("OP", scalar));
    Ok(BadRawBlock {
        target: family.into(),
        name: Some(format!("__bad_fn_{name}")),
        lines,
        span,
    })
}

fn append(lines: &mut Vec<String>, text: &str) {
    lines.extend(text.trim().lines().map(str::to_owned));
}

const X86_HEAD: &str = r"
cmpq %r8, %rcx
ja 9f
cmpq $4, %rcx
jb 2f
movq %rdi, %rax
subq %rsi, %rax
decq %rax
cmpq $15, %rax
jb 2f
movq %rdi, %rax
subq %rdx, %rax
decq %rax
cmpq $15, %rax
jb 2f
1:";
const X86_TAIL: &str = r"
addq $16, %rdi
addq $16, %rsi
addq $16, %rdx
subq $4, %rcx
cmpq $4, %rcx
jae 1b
2:
testq %rcx, %rcx
jz 4f
3:
movl (%rsi), %eax
OPl (%rdx), %eax
movl %eax, (%rdi)
addq $4, %rdi
addq $4, %rsi
addq $4, %rdx
decq %rcx
jnz 3b
4:
ret
9:
ud2";

const ARM_HEAD: &str = r"
cmp x3, x4
b.hi 9f
cmp x3, #4
b.lo 2f
sub x5, x0, x1
sub x5, x5, #1
cmp x5, #15
b.lo 2f
sub x5, x0, x2
sub x5, x5, #1
cmp x5, #15
b.lo 2f
1:";
const ARM_TAIL: &str = r"
add x0, x0, #16
add x1, x1, #16
add x2, x2, #16
sub x3, x3, #4
cmp x3, #4
b.hs 1b
2:
cbz x3, 4f
3:
ldr w5, [x1], #4
ldr w6, [x2], #4
OP w5, w5, w6
str w5, [x0], #4
subs x3, x3, #1
b.ne 3b
4:
ret
9:
brk #0";

const RV_LOOP: &str = r"
bltu a4, a3, 9f
beqz a3, 4f
3:
lw t0, 0(a1)
lw t1, 0(a2)
OP t0, t0, t1
sw t0, 0(a0)
addi a0, a0, 4
addi a1, a1, 4
addi a2, a2, 4
addi a3, a3, -1
bnez a3, 3b
4:
ret
9:
ebreak";
