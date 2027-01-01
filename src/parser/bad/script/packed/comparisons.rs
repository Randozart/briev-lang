//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Counted comparisons use the same extent, forward overlap and tail rules
//! as arithmetic. Every target produces whole-word masks, even for one lane.
use super::{Op, Span, arrays};
use crate::ast::bad::BadRawBlock;

// Separate from the fixed-width operation table. These predicates have
// no standalone, dispatched or capability-query spelling.
const fn predicate(
    name: &'static str,
    sse: &'static str,
    neon: &'static str,
    rv: &'static str,
) -> Op {
    Op {
        name,
        sse,
        neon,
        rv,
        avx: "",
    }
}

pub(super) const OPS: &[Op] = &[
    predicate("eq", "pcmpeqd", "cmeq", "xor + seqz + neg"),
    predicate("ne", "pcmpeqd + invert", "cmeq", "xor + snez + neg"),
    predicate("lt", "pcmpgtd reversed", "cmgt", "slt + neg"),
    predicate("le", "pcmpgtd + invert", "cmge", "slt reversed + decrement"),
    predicate("gt", "pcmpgtd", "cmgt", "slt reversed + neg"),
    predicate("ge", "pcmpgtd reversed + invert", "cmge", "slt + decrement"),
    predicate("lo", "sign bias + pcmpgtd reversed", "cmhi", "sltu + neg"),
    predicate(
        "ls",
        "sign bias + pcmpgtd + invert",
        "cmhs",
        "sltu reversed + decrement",
    ),
    predicate("hi", "sign bias + pcmpgtd", "cmhi", "sltu reversed + neg"),
    predicate(
        "hs",
        "sign bias + pcmpgtd reversed + invert",
        "cmhs",
        "sltu + decrement",
    ),
];

pub(super) fn build(
    family: &str,
    op: &Op,
    name: &str,
    span: Span,
    broadcast: bool,
) -> Result<BadRawBlock, String> {
    let code = match family {
        "x86_64" => x86(op.name, broadcast),
        "aarch64" => arm(op, broadcast),
        "riscv64" => {
            let body = arrays::finish(arrays::RV_LOOP, &rv(op.name), broadcast);
            // Match the sign extension performed by LW on the left input.
            if broadcast {
                format!("sext.w t1, a2\n{body}")
            } else {
                body
            }
        }
        _ => return Err(format!("unsupported comparison target {family}")),
    };
    Ok(BadRawBlock {
        target: family.into(),
        name: Some(format!("__bad_fn_{name}")),
        lines: code
            .lines()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect(),
        span,
    })
}

fn x86(cc: &str, broadcast: bool) -> String {
    let condition = match cc {
        "eq" => "e",
        "lt" => "l",
        "gt" => "g",
        "lo" => "b",
        "ls" => "be",
        "hi" => "a",
        "hs" => "ae",
        _ => cc,
    };
    let rhs = if broadcast { "%edx" } else { "(%rdx)" };
    let scalar = format!("cmpl {rhs}, %eax\nset{condition} %al\nmovzbl %al, %eax\nnegl %eax");
    let tail = arrays::finish(arrays::X86_TAIL, &scalar, broadcast);
    let (setup, loads, source) = x86_inputs(cc, broadcast);
    let cmp = if matches!(cc, "eq" | "ne") {
        "pcmpeqd"
    } else {
        "pcmpgtd"
    };
    let invert = if matches!(cc, "ne" | "ge" | "le" | "ls" | "hs") {
        "pcmpeqd %xmm1, %xmm1\npxor %xmm1, %xmm0"
    } else {
        ""
    };
    format!(
        r"{}
{setup}
1:
{loads}
{cmp} %xmm{source}, %xmm0
{invert}
movdqu %xmm0, (%rdi)
{tail}",
        arrays::X86_LEFT
    )
}

// SSE2 only supplies signed ordering. Flip bit 31 to map unsigned order
// to signed order. Bias a broadcast once and keep it outside the scratch pair.
fn x86_inputs(cc: &str, broadcast: bool) -> (String, String, u8) {
    let unsigned = matches!(cc, "lo" | "ls" | "hi" | "hs");
    let reversed = matches!(cc, "lt" | "ge" | "lo" | "hs");
    let (left, right) = if reversed { (1, 0) } else { (0, 1) };
    let mut setup = if broadcast {
        "movd %edx, %xmm3\npshufd $0, %xmm3, %xmm3".to_owned()
    } else {
        arrays::X86_RIGHT.to_owned()
    };
    let mut loads = format!("movdqu (%rsi), %xmm{left}");
    if unsigned {
        setup.push_str("\npcmpeqd %xmm2, %xmm2\npslld $31, %xmm2");
        loads.push_str(&format!("\npxor %xmm2, %xmm{left}"));
    }
    if !broadcast {
        loads.push_str(&format!("\nmovdqu (%rdx), %xmm{right}"));
        if unsigned {
            loads.push_str(&format!("\npxor %xmm2, %xmm{right}"));
        }
        return (setup, loads, 1);
    }
    if unsigned {
        setup.push_str("\npxor %xmm2, %xmm3");
    }
    // Only reversed comparisons overwrite the threshold operand.
    if !reversed {
        return (setup, loads, 3);
    }
    loads.push_str("\nmovdqa %xmm3, %xmm0");
    (setup, loads, 1)
}

fn arm(op: &Op, broadcast: bool) -> String {
    let (setup, load, rhs) = if broadcast {
        ("dup v1.4s, w2", "", "w2")
    } else {
        (arrays::ARM_RIGHT, "ldr q1, [x2]", "w6")
    };
    let scalar = format!("cmp w5, {rhs}\ncsetm w5, {}", op.name);
    let tail = arrays::finish(arrays::ARM_TAIL, &scalar, broadcast);
    let (a, b) = if matches!(op.name, "lt" | "le" | "lo" | "ls") {
        (1, 0)
    } else {
        (0, 1)
    };
    let invert = if op.name == "ne" {
        "mvn v0.16b, v0.16b"
    } else {
        ""
    };
    format!(
        r"{}
{setup}
1:
ldr q0, [x1]
{load}
{} v0.4s, v{a}.4s, v{b}.4s
{invert}
str q0, [x0]
{tail}",
        arrays::ARM_LEFT,
        op.neon
    )
}

fn rv(cc: &str) -> String {
    // Both LW operands are sign-extended alike, preserving relative order
    // even under SLTU. Decrementing a 0/1 predicate inverts and widens it.
    let test = match cc {
        "eq" => "xor t0, t0, t1\nseqz t0, t0",
        "ne" => "xor t0, t0, t1\nsnez t0, t0",
        "lt" | "ge" => "slt t0, t0, t1",
        "gt" | "le" => "slt t0, t1, t0",
        "lo" | "hs" => "sltu t0, t0, t1",
        _ => "sltu t0, t1, t0",
    };
    let expand = if matches!(cc, "ge" | "le" | "hs" | "ls") {
        "addi t0, t0, -1"
    } else {
        "neg t0, t0"
    };
    format!("{test}\n{expand}")
}
