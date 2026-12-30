//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Typed locations retain element width and extent. Brackets around an
//! entire expression explicitly select byte-addressed machine arithmetic.
use super::{BadOperand, Script, Span, instr, literal};

fn location(text: &str) -> Result<(&str, Option<&str>, Option<&str>), String> {
    let (head, field) = match text.split_once('.') {
        Some((head, field)) => (head, Some(field)),
        None => (text, None),
    };
    let Some((name, index)) = head.split_once('[') else {
        return Ok((head, None, field));
    };
    let index = index
        .strip_suffix(']')
        .ok_or("close the array index with ]")?
        .trim();
    Ok((name, Some(index), field))
}

impl Script {
    pub(super) fn address(
        &mut self,
        text: &str,
        store: bool,
        size: usize,
        span: Span,
    ) -> Result<BadOperand, String> {
        if let Some(raw) = text.strip_prefix('[') {
            let raw = raw
                .strip_suffix(']')
                .ok_or("close the address with ]")?
                .trim();
            return self.raw_address(raw, store, size, span);
        }
        let (name, index, field) = location(text)?;
        let obj = self
            .objects
            .values
            .get(name)
            .ok_or_else(|| format!("unknown storage {name}. Use [register] for a pointer"))?;
        if obj.constant && store {
            return Err(format!(
                "cannot write to const data {name}. Use writable storage"
            ));
        }
        let (offset, bytes) = match (&obj.record, field) {
            (Some(layout), Some(key)) => layout.field(key)?,
            (None, None) if index.is_some() => (0, obj.stride),
            _ => {
                return Err(
                    "select an array element or record field, or put a pointer in brackets".into(),
                );
            }
        };
        if size != bytes {
            return Err(format!("wrong access width for {text}. Use .{}", bytes * 8));
        }
        let (stride, units) = (obj.stride, obj.units);
        let index = match index {
            Some(i) => self.read(i, 64)?,
            None if units == 1 => BadOperand::Int(0),
            None => return Err(format!("select a record with {name}[index]")),
        };
        if let BadOperand::Int(n) = index
            && (n < 0 || n >= units as i64)
        {
            return Err(format!(
                "index {n} outside {name}. Use a nonnegative index below {units}"
            ));
        }
        let base = self.property(name, "addr", 64)?;
        Ok(self.effective(base, index, (stride, offset), span))
    }

    fn raw_address(
        &mut self,
        raw: &str,
        store: bool,
        size: usize,
        span: Span,
    ) -> Result<BadOperand, String> {
        let mut terms = raw.split('+').map(str::trim);
        let first = terms.next().unwrap_or_default();
        let base = self.read(first, 64)?;
        if !matches!(base, BadOperand::Name(_)) {
            return Err("use a register or data.addr as the base".into());
        }
        let Some(term) = terms.next() else {
            self.check_range(first, store, Some(size))?;
            return Ok(base);
        };
        let (index, scale) = term.split_once('*').unwrap_or((term, "1"));
        let scale = match scale.trim() {
            "1" => 1,
            "2" => 2,
            "4" => 4,
            "8" => 8,
            _ => return Err("use address scale 1, 2, 4 or 8".into()),
        };
        let index = self.read(index.trim(), 64)?;
        let offset = literal(terms.next().unwrap_or("0"), 64)?;
        if offset < 0 || terms.next().is_some() {
            return Err("use [base + index * scale + nonnegative_offset]".into());
        }
        let offset = usize::try_from(offset).map_err(|_| "address offset too large")?;
        let limit = match index {
            BadOperand::Int(n) => Some(
                usize::try_from(n)
                    .ok()
                    .and_then(|v| v.checked_mul(scale))
                    .and_then(|v| v.checked_add(offset))
                    .and_then(|v| v.checked_add(size))
                    .ok_or("invalid address range. Use smaller nonnegative values")?,
            ),
            _ => None,
        };
        self.check_range(first, store, limit)?;
        Ok(self.effective(base, index, (scale, offset), span))
    }

    fn effective(
        &mut self,
        base: BadOperand,
        index: BadOperand,
        (stride, offset): (usize, usize),
        span: Span,
    ) -> BadOperand {
        let delta = match index {
            BadOperand::Int(n) => {
                BadOperand::Int(n.wrapping_mul(stride as i64).wrapping_add(offset as i64))
            }
            _ => {
                let scaled = if stride == 1 {
                    index
                } else {
                    self.combine("mul", index, BadOperand::Int(stride as i64), span)
                };
                self.combine("add", scaled, BadOperand::Int(offset as i64), span)
            }
        };
        self.combine("add", base, delta, span)
    }

    fn combine(&mut self, op: &str, left: BadOperand, right: BadOperand, span: Span) -> BadOperand {
        if op == "add" && matches!(right, BadOperand::Int(0)) {
            return left;
        }
        let out = BadOperand::Name(self.fresh());
        let mut args = [left, right];
        self.prepare_inputs(op, &out, &mut args, span);
        let [a, b] = args;
        self.body.push(instr(op, vec![out.clone(), a, b], span));
        out
    }
}
