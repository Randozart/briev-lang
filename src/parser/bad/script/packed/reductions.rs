//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Private Linux ABI: read-only base, lane count, maximum. Seed the SIMD
//! accumulator from the first complete group. Short inputs and empty ranges
//! start at the scalar identity, without speculatively loading a vector.
use super::{BadOperand, Decision, Functions, Op, Request, Script, Span, arrays};
use crate::ast::bad::BadRawBlock;

pub(super) fn lower(
    f: &mut Functions<'_>,
    s: &mut Script,
    r: &Request<'_>,
    span: Span,
) -> Result<(), String> {
    let identity = match r.op.name {
        "add" | "or" | "xor" => 0,
        "mul" => 1,
        "and" => u32::MAX,
        _ => return Err("REDUCE requires ADD, MUL, AND, OR or XOR".into()),
    };
    let args: Vec<_> = r.args.split(',').map(str::trim).collect();
    let [dst, src, n] = args.as_slice() else {
        return Err("use REDUCE.ADD.nx32 total, [source], count".into());
    };
    let (count, limit) = arrays::extent(s, n, &[src])?;
    let args = vec![
        s.packed_pointer(src, false, 0)?,
        count,
        BadOperand::Int(limit),
    ];
    let name = format!("packed.reduce.{}", r.op.name);
    let family = f.family;
    f.leaves.entry(name.clone()).or_insert_with(|| {
        let body = match family {
            "x86_64" => x86(r.op, identity),
            "aarch64" => arm(r.op, identity),
            _ => RV
                .replace("IDENTITY", &identity.to_string())
                .replace("OP", r.op.rv),
        };
        BadRawBlock {
            target: family.into(),
            name: Some(format!("__bad_fn_{name}")),
            lines: body.trim().lines().map(str::to_owned).collect(),
            span,
        }
    });
    let result = f.call(s, &name, args, span)?;
    s.write(dst, ("mov", 64), vec![result], span)?;
    let lanes = if family == "riscv64" { 1 } else { 4 };
    let mut recipe = r.op.baseline(family, lanes);
    if lanes == 4 {
        recipe.push_str(", horizontal fold and scalar tail");
    }
    recipe.push_str(&format!(", identity {identity}, maximum {limit} elements"));
    f.calls.packed.insert(
        span.start,
        Decision {
            line: span.line,
            operation: format!("REDUCE.{}", r.op.name.to_ascii_uppercase()),
            request: r.mode,
            count: Some(n.to_string()),
            lanes,
            recipe,
        },
    );
    Ok(())
}

fn x86(op: &Op, identity: u32) -> String {
    // SSE2 multiplies even lanes only. Pair adjacent factors first, then
    // accumulate the two low products in lanes 0 and 2.
    let (seed, step, fold, scalar) = if op.name == "mul" {
        (
            "pshufd $0xb1, %xmm0, %xmm1\npmuludq %xmm1, %xmm0".into(),
            "pshufd $0xb1, %xmm1, %xmm2\npmuludq %xmm2, %xmm1\npmuludq %xmm1, %xmm0".into(),
            "pshufd $0x4e, %xmm0, %xmm1\npmuludq %xmm1, %xmm0".into(),
            "imul",
        )
    } else {
        let step = format!("{} %xmm1, %xmm0", op.sse);
        let fold =
            format!("pshufd $0x4e, %xmm0, %xmm1\n{step}\npshufd $0xb1, %xmm0, %xmm1\n{step}");
        (String::new(), step, fold, op.name)
    };
    format!(
        r"
cmpq %rdx, %rsi
ja 9f
movl ${identity}, %eax
cmpq $4, %rsi
jb 3f
movdqu (%rdi), %xmm0
{seed}
addq $16, %rdi
subq $4, %rsi
cmpq $4, %rsi
jb 2f
1:
movdqu (%rdi), %xmm1
{step}
addq $16, %rdi
subq $4, %rsi
cmpq $4, %rsi
jae 1b
2:
{fold}
movd %xmm0, %eax
3:
testq %rsi, %rsi
jz 5f
4:
{scalar}l (%rdi), %eax
addq $4, %rdi
decq %rsi
jnz 4b
5:
ret
9:
ud2"
    )
}

fn arm(op: &Op, identity: u32) -> String {
    let step = format!("{} v0{v}, v0{v}, v1{v}", op.neon, v = op.view());
    let fold = if op.name == "add" {
        "addv s0, v0.4s".into()
    } else {
        format!("ext v1.16b, v0.16b, v0.16b, #8\n{step}\next v1.16b, v0.16b, v0.16b, #4\n{step}")
    };
    format!(
        r"
cmp x1, x2
b.hi 9f
mov w3, #{identity}
cmp x1, #4
b.lo 3f
ldr q0, [x0], #16
sub x1, x1, #4
cmp x1, #4
b.lo 2f
1:
ldr q1, [x0], #16
{step}
sub x1, x1, #4
cmp x1, #4
b.hs 1b
2:
{fold}
fmov w3, s0
3:
cbz x1, 5f
4:
ldr w4, [x0], #4
{} w3, w3, w4
subs x1, x1, #1
b.ne 4b
5:
mov w0, w3
ret
9:
brk #0",
        op.neon
    )
}

const RV: &str = r"
bltu a2, a1, 9f
li t0, IDENTITY
beqz a1, 2f
1:
lw t1, 0(a0)
OP t0, t0, t1
addi a0, a0, 4
addi a1, a1, -1
bnez a1, 1b
2:
slli a0, t0, 32
srli a0, a0, 32
ret
9:
ebreak";
