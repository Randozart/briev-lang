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

pub(super) fn build(family: &str, op: &Op, name: &str, span: Span) -> Result<BadRawBlock, String> {
    let code = match family {
        "x86_64" => x86(op.name),
        "aarch64" => arm(op),
        "riscv64" => arrays::RV_LOOP.replace("SCALAR", &rv(op.name)),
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

fn x86(cc: &str) -> String {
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
    let scalar = format!("cmpl (%rdx), %eax\nset{condition} %al\nmovzbl %al, %eax\nnegl %eax");
    let tail = arrays::X86_TAIL.replace("SCALAR", &scalar);
    // Flipping bit 31 maps unsigned order to signed order. Keep the bias
    // outside the loop. SSE2 only supplies equality and signed greater-than.
    let (setup, bias) = if matches!(cc, "lo" | "ls" | "hi" | "hs") {
        (
            "pcmpeqd %xmm2, %xmm2\npslld $31, %xmm2",
            "pxor %xmm2, %xmm0\npxor %xmm2, %xmm1",
        )
    } else {
        ("", "")
    };
    let (a, b) = if matches!(cc, "lt" | "ge" | "lo" | "hs") {
        ("rdx", "rsi")
    } else {
        ("rsi", "rdx")
    };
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
movdqu (%{a}), %xmm0
movdqu (%{b}), %xmm1
{bias}
{cmp} %xmm1, %xmm0
{invert}
movdqu %xmm0, (%rdi)
{tail}",
        arrays::X86_HEAD
    )
}

fn arm(op: &Op) -> String {
    let scalar = format!("cmp w5, w6\ncsetm w5, {}", op.name);
    let tail = arrays::ARM_TAIL.replace("SCALAR", &scalar);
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
1:
ldr q0, [x1]
ldr q1, [x2]
{} v0.4s, v{a}.4s, v{b}.4s
{invert}
str q0, [x0]
{tail}",
        arrays::ARM_HEAD,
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
