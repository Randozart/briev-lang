//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Dispatch by destination shape. Scalar pipelines share the script operand, placement and instruction paths.
use super::{BadOperand, Script, Span, operation};
use std::borrow::Cow;

#[derive(Default, serde::Serialize)]
pub(crate) struct Decision {
    pub line: usize,
    pub destination: String,
    pub width: u32,
    pub stages: Vec<String>,
}

// Join before definition and control-flow analysis. Retain the physical
// byte positions of stages and any following semicolon-separated calls.
pub(super) fn join<'a>(lines: &[(usize, &'a str, usize)]) -> Vec<(usize, Cow<'a, str>, usize)> {
    let mut joined: Vec<(usize, Cow<'a, str>, usize)> = Vec::new();
    let mut assignment = false;
    let mut last_line = 0;
    for &(offset, text, line) in lines {
        if text.starts_with("|>")
            && let Some((start, previous, _)) = joined.last_mut()
            && assignment
        {
            let buffer = previous.to_mut();
            let gap = offset - *start - buffer.len();
            let breaks = line - last_line;
            buffer.extend(std::iter::repeat_n('\n', breaks));
            buffer.extend(std::iter::repeat_n(' ', gap - breaks));
            last_line = line;
            buffer.push_str(text);
            if let Some((_, tail)) = text.rsplit_once(';') {
                assignment = tail.contains('=');
            }
            continue;
        }
        last_line = line;
        assignment = text.rsplit(';').next().is_some_and(|s| s.contains('='));
        joined.push((offset, Cow::Borrowed(text), line));
    }
    joined
}

pub(super) fn lower(
    functions: &mut super::Functions<'_>,
    script: &mut Script,
    piece: &str,
    span: Span,
) -> Result<(), String> {
    if piece.starts_with('[') {
        return super::packed::pipeline::lower(functions, script, piece, span);
    }
    let decision = scalar(script, piece, functions.family, span)?;
    functions.calls.pipelines.insert(span.start, decision);
    Ok(())
}

fn scalar(s: &mut Script, piece: &str, family: &str, span: Span) -> Result<Decision, String> {
    let (dst, expr) = piece
        .split_once('=')
        .ok_or("a pipeline needs a destination: result = a |> ADD b")?;
    let dst = dst.trim();
    let (seed, rest) = expr.split_once("|>").ok_or("expected a stage after |>")?;
    let mut line = span.line + seed.bytes().filter(|&b| b == b'\n').count();
    let seed = seed.trim();
    let mut stages = rest.split("|>").peekable();
    let mut result = Decision {
        line: span.line,
        destination: dst.into(),
        ..Decision::default()
    };
    let mut previous = None;
    while let Some(stage) = stages.next() {
        let breaks = stage.bytes().filter(|&b| b == b'\n').count();
        let stage = stage.trim();
        let (op, width, rhs) = result
            .stage(stage, family)
            .map_err(|e| format!("stage on line {line}: {e}"))?;
        let lhs = match previous.take() {
            Some(value) => value,
            None => s.read(seed, width)?,
        };
        let rhs = s
            .read(rhs, width)
            .map_err(|e| format!("stage on line {line}: {e}"))?;
        let inputs = vec![lhs, rhs];
        let start = span.start + (stage.as_ptr() as usize - piece.as_ptr() as usize);
        let at = Span {
            start,
            line,
            end: start + stage.len(),
            ..span
        };
        line += breaks;
        // Intermediate values must never replace a pin or an incoming
        // destination still referenced by a later stage.
        if stages.peek().is_none() {
            s.write(dst, (&op, width), inputs, at)?;
        } else {
            let temp = BadOperand::Name(s.fresh());
            s.emit(temp.clone(), (&op, width), inputs, at);
            previous = Some(temp);
        }
    }
    Ok(result)
}

impl Decision {
    fn stage<'a>(
        &mut self,
        stage: &'a str,
        family: &str,
    ) -> Result<(String, u32, &'a str), String> {
        let (op, width, rhs) = operation(stage, family)?;
        if !matches!(op.as_str(), "add" | "sub" | "mul" | "and" | "or" | "xor")
            || rhs.is_empty()
            || rhs.contains([',', '(', ')'])
        {
            return Err(
                "use a pure binary stage with one source after |> (ADD, SUB, MUL, AND, OR or XOR)"
                    .into(),
            );
        }
        if self.width != 0 && self.width != width {
            return Err("pipeline widths differ on this target. Use matching widths or separate instructions".into());
        }
        self.width = width;
        self.stages.push(op.to_ascii_uppercase());
        Ok((op, width, rhs))
    }
}
