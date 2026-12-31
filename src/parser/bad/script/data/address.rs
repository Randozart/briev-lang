//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Typed locations retain element width and extent. Brackets around an
//! entire expression explicitly select byte-addressed machine arithmetic.
use super::{BadOperand, Script, Span, instr, literal};

type RawTerms = (BadOperand, BadOperand, (usize, usize));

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

pub(super) struct Address {
    pub suffix: Option<String>,
    pub args: Vec<BadOperand>,
}

impl Address {
    fn plain(base: BadOperand) -> Self {
        Self {
            suffix: None,
            args: vec![base],
        }
    }
}

impl Script {
    pub(super) fn address(
        &mut self,
        text: &str,
        store: bool,
        size: usize,
        span: Span,
    ) -> Result<Address, String> {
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
        Ok(self.effective((base, index), (stride, offset), (store, size), span))
    }

    fn raw_address(
        &mut self,
        raw: &str,
        store: bool,
        size: usize,
        span: Span,
    ) -> Result<Address, String> {
        let (base, index, layout) = self.raw_terms(raw, store, size)?;
        Ok(self.effective((base, index), layout, (store, size), span))
    }

    pub(in crate::parser::bad::script) fn hint_address(
        &mut self,
        text: &str,
        write: bool,
        span: Span,
    ) -> Result<BadOperand, String> {
        let raw = text
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .ok_or("use PREFETCH [base + offset]")?;
        let (base, index, (scale, offset)) = self.raw_terms(raw, write, 1)?;
        let delta = match index {
            BadOperand::Int(n) => {
                BadOperand::Int(n.wrapping_mul(scale as i64).wrapping_add(offset as i64))
            }
            _ => {
                let scaled = self.scaled(index, scale, span);
                self.combine("add", scaled, BadOperand::Int(offset as i64), span)
            }
        };
        Ok(self.combine("add", base, delta, span))
    }

    fn raw_terms(&mut self, raw: &str, store: bool, size: usize) -> Result<RawTerms, String> {
        let mut terms = raw.split('+').map(str::trim);
        let first = terms.next().unwrap_or_default();
        let base = self.read(first, 64)?;
        if !matches!(base, BadOperand::Name(_)) {
            return Err("use a register or data.addr as the base".into());
        }
        let Some(term) = terms.next() else {
            self.check_range(first, store, Some(size))?;
            return Ok((base, BadOperand::Int(0), (1, 0)));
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
        Ok((base, index, (scale, offset)))
    }

    fn effective(
        &mut self,
        (base, index): (BadOperand, BadOperand),
        (stride, offset): (usize, usize),
        (store, size): (bool, usize),
        span: Span,
    ) -> Address {
        if let BadOperand::Int(n) = index {
            let delta = n.wrapping_mul(stride as i64).wrapping_add(offset as i64);
            return self.displaced(base, delta, size, span);
        }
        // A store would require three simultaneous source reloads. Keep its
        // address in a temporary so two scratch registers are always enough.
        if !store && matches!(stride, 1 | 2 | 4 | 8) {
            let suffix = Some(format!("idx{stride}"));
            match self.objects.family.as_str() {
                "x86_64" if i32::try_from(offset).is_ok() => {
                    return Address {
                        suffix,
                        args: vec![base, index, BadOperand::Int(offset as i64)],
                    };
                }
                "aarch64" if offset == 0 && (stride == 1 || stride == size) => {
                    return Address {
                        suffix,
                        args: vec![base, index],
                    };
                }
                _ => {}
            }
        }
        let scaled = self.scaled(index, stride, span);
        let base = self.combine("add", base, scaled, span);
        self.displaced(base, offset as i64, size, span)
    }

    fn scaled(&mut self, index: BadOperand, stride: usize, span: Span) -> BadOperand {
        match stride {
            1 => index,
            n if n.is_power_of_two() => self.combine(
                "shl",
                index,
                BadOperand::Int(n.trailing_zeros().into()),
                span,
            ),
            _ => self.combine("mul", index, BadOperand::Int(stride as i64), span),
        }
    }

    fn displaced(&mut self, base: BadOperand, delta: i64, size: usize, span: Span) -> Address {
        let fits = match self.objects.family.as_str() {
            "x86_64" => i32::try_from(delta).is_ok(),
            "aarch64" => delta >= 0 && delta % size as i64 == 0 && delta / size as i64 <= 4095,
            "riscv64" => (-2048..=2047).contains(&delta),
            _ => false,
        };
        if fits && delta != 0 {
            return Address {
                suffix: Some("off".into()),
                args: vec![base, BadOperand::Int(delta)],
            };
        }
        Address::plain(self.combine("add", base, BadOperand::Int(delta), span))
    }

    fn combine(&mut self, op: &str, left: BadOperand, right: BadOperand, span: Span) -> BadOperand {
        if op == "add" && matches!(right, BadOperand::Int(0)) {
            return left;
        }
        let out = BadOperand::Name(self.fresh());
        let mut args = [left, right];
        if op != "shl" {
            self.prepare_inputs(op, &out, &mut args, span);
        }
        let [a, b] = args;
        self.body.push(instr(op, vec![out.clone(), a, b], span));
        out
    }
}
