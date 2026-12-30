//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Natural integer layout shared by metadata queries and effective addresses.
use super::{BTreeMap, Line, is_ident, width};

#[derive(Default)]
pub(super) struct Layout {
    fields: BTreeMap<String, (usize, usize)>,
    pub align: usize,
    pub size: usize,
}

pub(super) fn identifier(name: &str) -> bool {
    is_ident(name) && name.is_ascii() && !name.contains('.')
}

pub(super) fn array(kind: &str) -> Result<(&str, Option<usize>), String> {
    let Some((base, n)) = kind.split_once('[') else {
        return Ok((kind, None));
    };
    let count = n
        .strip_suffix(']')
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&n| n > 0)
        .ok_or("expected a positive array length such as .8[16]")?;
    Ok((base, Some(count)))
}

impl Layout {
    pub fn parse(rows: &[Line<'_>]) -> Result<Self, String> {
        let mut layout = Self::default();
        for &(_, row, line) in rows {
            layout
                .add(row)
                .map_err(|e| format!("bad: line {line}: {e}"))?;
        }
        if layout.fields.is_empty() {
            return Err("empty struct. Add an integer field such as count.16".into());
        }
        layout.size = layout.size.next_multiple_of(layout.align);
        Ok(layout)
    }

    fn add(&mut self, row: &str) -> Result<(), String> {
        let (name, bits) = row
            .split_once('.')
            .ok_or("expected an integer field such as count.16")?;
        if !identifier(name) || self.fields.contains_key(name) {
            return Err(format!(
                "invalid or duplicate field {name}. Choose a unique ASCII name"
            ));
        }
        let size = width(bits)? as usize / 8;
        let offset = self.size.next_multiple_of(size);
        self.size = offset + size;
        self.align = self.align.max(size);
        self.fields.insert(name.into(), (offset, size));
        Ok(())
    }

    pub fn field(&self, name: &str) -> Result<(usize, usize), String> {
        self.fields
            .get(name)
            .copied()
            .ok_or_else(|| format!("unknown field {name}. Use a field declared on this struct"))
    }

    pub fn property(&self, key: &str) -> Result<usize, String> {
        match key {
            "size" | "stride" => Ok(self.size),
            "align" => Ok(self.align),
            _ => self
                .field(
                    key.strip_suffix(".offset")
                        .ok_or("use Type.size, Type.align or Type.field.offset")?,
                )
                .map(|f| f.0),
        }
    }
}
