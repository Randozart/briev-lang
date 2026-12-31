//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Linux private ABI: destination, left, right, unsigned count, maximum,
//! then the optional mask pointer. The mask is also a forward dependency.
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
    let (n, addresses) = args.split_last().ok_or("missing array count")?;
    let masked = r.mode == "masked";
    match (masked, addresses.len()) {
        (true, 4) | (false, 3) => (),
        (true, _) => {
            return Err("use MASK.ADD.nx32 [destination], [left], [right], [mask], count".into());
        }
        (false, _) if r.mode == "comparison" => {
            return Err("use CMP.GT.nx32 [mask], [left], [right], count".into());
        }
        _ => return Err("use ADD.nx32 [destination], [left], [right], count in elements".into()),
    }
    if r.op.copy() {
        return Err(
            "counted operations require binary arithmetic or logic and an integer lane count"
                .into(),
        );
    }
    let (count, limit) = extent(s, n, addresses)?;
    let mut args = vec![
        s.packed_pointer(addresses[0], true, 0)?,
        s.packed_pointer(addresses[1], false, 0)?,
        s.packed_pointer(addresses[2], false, 0)?,
        count,
        BadOperand::Int(limit),
    ];
    if let Some(mask) = addresses.get(3) {
        args.push(s.packed_pointer(mask, false, 0)?);
    }
    let name = format!("packed.{}.{}", r.mode, r.op.name);
    if !f.leaves.contains_key(&name) {
        let leaf = if r.mode == "comparison" {
            comparisons::build(f.family, r.op, &name, span)?
        } else {
            build(f.family, r.op, &name, span, masked)?
        };
        f.leaves.insert(name.clone(), leaf);
    }
    f.call(s, &name, args, span)?;
    let lanes = if f.family == "riscv64" { 1 } else { 4 };
    let recipe = describe(r, f.family, lanes, limit, addresses.get(3).copied());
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

fn build(
    family: &str,
    op: &Op,
    name: &str,
    span: Span,
    masked: bool,
) -> Result<BadRawBlock, String> {
    let mut lines = Vec::new();
    let (head, classify, tail) = match (family, masked) {
        ("x86_64", false) => (X86_HEAD, "1:", X86_TAIL),
        ("x86_64", true) => (X86_HEAD, X86_MASK, X86_MASK_TAIL),
        ("aarch64", false) => (ARM_HEAD, "1:", ARM_TAIL),
        ("aarch64", true) => (ARM_HEAD, ARM_MASK, ARM_MASK_TAIL),
        ("riscv64", false) => ("", "", RV_LOOP),
        ("riscv64", true) => ("", "", RV_MASK),
        _ => return Err(format!("unsupported counted array target {family}")),
    };
    let scalar = match family {
        "x86_64" if op.name == "mul" => "imul",
        "x86_64" => op.name,
        "aarch64" => op.neon,
        _ => op.rv,
    };
    if !head.is_empty() {
        if family == "aarch64" && masked {
            // x5 is scratch in the ordinary overlap and scalar paths.
            lines.push("mov x7, x5".into());
        }
        append(&mut lines, head);
        append(&mut lines, classify);
        // Inline the checked four-lane library body. Its input registers
        // match the first three parameters and it leaves count untouched.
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
    }
    let body = match family {
        "x86_64" => format!("{scalar}l (%rdx), %eax"),
        "aarch64" => format!("{scalar} w5, w5, w6"),
        _ => format!("{scalar} t0, t0, t1"),
    };
    append(&mut lines, &tail.replace("SCALAR", &body));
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

pub(super) const X86_HEAD: &str = r"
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
jb 2f";
pub(super) const X86_TAIL: &str = r"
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
SCALAR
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

pub(super) const ARM_HEAD: &str = r"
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
b.lo 2f";
pub(super) const ARM_TAIL: &str = r"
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
lw t1, 0(a2)
SCALAR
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

// Classify only complete mask groups. Skip empty groups, run the library
// body for full groups, and guard each data access in mixed groups. The
// scalar path also handles all forward hazards and the final short group.
const X86_MASK: &str = r"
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

const X86_MASK_TAIL: &str = r"
6:
addq $16, %rdi
addq $16, %rsi
addq $16, %rdx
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
addq $4, %rdx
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

const ARM_MASK: &str = r"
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

const ARM_MASK_TAIL: &str = r"
6:
add x0, x0, #16
add x1, x1, #16
add x2, x2, #16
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
ldr w6, [x2]
SCALAR
str w5, [x0]
5:
add x0, x0, #4
add x1, x1, #4
add x2, x2, #4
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

const RV_MASK: &str = r"
bltu a4, a3, 9f
beqz a3, 4f
3:
lw t0, 0(a5)
beqz t0, 5f
lw t0, 0(a1)
lw t1, 0(a2)
SCALAR
sw t0, 0(a0)
5:
addi a0, a0, 4
addi a1, a1, 4
addi a2, a2, 4
addi a5, a5, 4
addi a3, a3, -1
bnez a3, 3b
4:
ret
9:
ebreak";
