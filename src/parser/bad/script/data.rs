//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Static Linux script storage. Only compiler-built numeric directives reach GAS.
use super::{
    BadDataLabel, BadDirective, BadOperand, BadTopLevel, Script, Span, instr, is_ident, literal,
    width,
};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(super) type Objects = Arc<BTreeMap<String, Object>>;
type Line<'a> = (usize, &'a str, usize);

#[derive(Clone)]
pub(super) struct Object {
    constant: bool,
    span: Span,
    bytes: usize,
    size: usize,
    units: usize,
    scalars: Option<usize>,
}

#[derive(Default)]
pub(super) struct Data {
    pub objects: Objects,
    pub items: Vec<BadTopLevel>,
    pub io: bool,
}

struct Image {
    align: usize,
    content: Vec<u8>,
    size: usize,
    terminated: bool,
    scalars: Option<usize>,
}

fn text(kind: &str, value: &str) -> Result<Image, String> {
    let s: String = serde_json::from_str(value)
        .map_err(|e| format!("expected a quoted string with JSON escapes ({e})"))?;
    let terminated = kind == "utf8z";
    if terminated && s.contains('\0') {
        return Err("interior zero in utf8z. Use utf8 for embedded zeros".into());
    }
    let scalars = Some(s.chars().count());
    let (align, mut content) = match kind {
        "ascii" if !s.is_ascii() => return Err("non-ASCII text. Choose utf8".into()),
        "ascii" | "utf8" | "utf8z" => (1, s.into_bytes()),
        "utf16le" => (2, s.encode_utf16().flat_map(u16::to_le_bytes).collect()),
        _ => {
            return Err(format!(
                "unknown encoding {kind}. Use utf8, utf8z, ascii or utf16le"
            ));
        }
    };
    if terminated {
        content.push(0);
    }
    Ok(Image {
        size: content.len(),
        align,
        content,
        terminated,
        scalars,
    })
}

fn numbers(kind: &str, value: Option<&str>) -> Result<Image, String> {
    let (bits, count) = match kind.split_once('[') {
        Some((bits, n)) => {
            let count = n
                .strip_suffix(']')
                .and_then(|s| s.parse::<usize>().ok())
                .filter(|&n| n > 0)
                .ok_or("expected a positive array length such as .8[16]")?;
            (width(bits)?, Some(count))
        }
        None => (width(kind)?, None),
    };
    let align = bits as usize / 8;
    let size = count
        .unwrap_or(1)
        .checked_mul(align)
        .filter(|&n| n <= 16 * 1024 * 1024)
        .ok_or("array too large. Limit each object to 16 MiB")?;
    let mut content = Vec::new();
    if let Some(raw) = value {
        let values = if count.is_some() {
            raw.strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .ok_or("use [1, 2] for an array initializer")?
        } else {
            raw
        };
        for token in values.split(',') {
            let n = literal(token.trim(), bits)?;
            content.extend_from_slice(&n.to_le_bytes()[..align]);
        }
        if content.len() != size {
            return Err("initializer count differs from declared element count. Supply one value per element".into());
        }
    }
    Ok(Image {
        align,
        content,
        size,
        terminated: false,
        scalars: None,
    })
}

fn image(kind: &str, value: Option<&str>, constant: bool) -> Result<Image, String> {
    if constant && value.is_none() {
        return Err("const data needs an initializer".into());
    }
    if let Some(s) = value.filter(|s| s.starts_with('"')) {
        return text(kind, s);
    }
    numbers(kind, value)
}

fn alignment(row: &str) -> Result<(usize, &str), String> {
    let ("align", rest) = super::split_ws(row) else {
        return Ok((1, row));
    };
    let (n, body) = super::split_ws(rest);
    let align = n
        .parse::<usize>()
        .ok()
        .filter(|n| n.is_power_of_two() && *n <= 4096)
        .ok_or("align needs a power of two from 1 through 4096")?;
    Ok((align, body))
}

impl Data {
    // Strict modules also start with data blocks. Defer interpreting the rows
    // until the following code has established script ownership.
    pub(super) fn split<'a>(lines: &'a [Line<'a>]) -> (&'a [Line<'a>], &'a [Line<'a>]) {
        let start = usize::from(lines.first().is_some_and(|l| l.1 == "import std.io"));
        if lines.get(start).is_some_and(|l| l.1 == "data {")
            && let Some(end) = lines.iter().position(|l| l.1 == "}")
        {
            return lines.split_at(end + 1);
        }
        lines.split_at(start)
    }

    pub(super) fn parse(prefix: &[Line<'_>]) -> Result<Self, String> {
        let io = prefix.first().is_some_and(|l| l.1 == "import std.io");
        let mut data = Self {
            io,
            ..Self::default()
        };
        let rows = &prefix[usize::from(io)..];
        if rows.len() == 2 {
            return Err("empty data block. Remove it or declare storage".into());
        }
        for &(offset, row, line) in rows.iter().skip(1).take(rows.len().saturating_sub(2)) {
            let span = Span::new(offset, offset + row.len(), line, 0);
            data.declare(row, span)
                .map_err(|e| format!("bad: line {line}: {e}"))?;
        }
        Ok(data)
    }

    fn declare(&mut self, row: &str, span: Span) -> Result<(), String> {
        let (align, row) = alignment(row)?;
        let (keyword, rest) = super::split_ws(row);
        let constant = keyword == "const";
        let declaration = if constant { rest } else { row };
        let (head, value) = declaration
            .split_once('=')
            .map_or((declaration, None), |(h, v)| (h.trim(), Some(v.trim())));
        let (name, kind) = head.split_once('.').unwrap_or((head, "utf8"));
        if !is_ident(name)
            || !name.is_ascii()
            || name.contains('.')
            || self.objects.contains_key(name)
        {
            return Err(format!(
                "invalid or duplicate data name {name}. Choose a unique ASCII identifier"
            ));
        }
        let img = image(kind, value, constant)?;
        if img.size > 16 * 1024 * 1024 {
            return Err("object too large. Limit storage to 16 MiB".into());
        }
        let bytes = img.size - usize::from(img.terminated);
        Arc::make_mut(&mut self.objects).insert(
            name.into(),
            Object {
                constant,
                span,
                bytes,
                size: img.size,
                units: bytes / img.align,
                scalars: img.scalars,
            },
        );
        let section = match (constant, value.is_some()) {
            (true, _) => ".rodata",
            (false, true) => ".data",
            _ => ".bss",
        };
        let directive = |op: &str, args: String| BadDirective {
            name: op.into(),
            args,
            span,
        };
        self.items
            .push(BadTopLevel::Directive(directive("section", section.into())));
        self.items.push(BadTopLevel::Directive(directive(
            ".balign",
            align.max(img.align).to_string(),
        )));
        let body = if img.content.is_empty() {
            directive(".zero", img.size.to_string())
        } else {
            directive(
                ".byte",
                img.content
                    .iter()
                    .map(u8::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
            )
        };
        self.items.push(BadTopLevel::Data(BadDataLabel {
            name: format!("__bad_data_{name}"),
            directive: body,
            span,
        }));
        Ok(())
    }
}

impl Script {
    pub(super) fn property(
        &mut self,
        name: &str,
        field: &str,
        width: u32,
    ) -> Result<BadOperand, String> {
        let obj = self
            .objects
            .get(name)
            .ok_or_else(|| format!("unknown data {name}. Declare it in data {{ }}"))?;
        let n = match field {
            "bytes" => obj.bytes,
            "size" => obj.size,
            "units" => obj.units,
            "scalars" => obj
                .scalars
                .ok_or("numeric storage has no scalars. Use .units")?,
            "addr" => {
                if width != 64 {
                    return Err("address requires a full-width operand. Use MOV.64".into());
                }
                let span = obj.span;
                let dst = BadOperand::Name(self.fresh());
                self.body.push(instr(
                    "addr",
                    vec![dst.clone(), BadOperand::Name(format!("__bad_data_{name}"))],
                    span,
                ));
                return Ok(dst);
            }
            _ => {
                return Err(format!(
                    "unknown property {field}. Use addr, bytes, size, units or scalars"
                ));
            }
        };
        literal(&n.to_string(), width).map(BadOperand::Int)
    }

    // Only direct references carry a known extent. A register is a raw address.
    fn check_range(
        &self,
        address: &str,
        writable: bool,
        count: Option<usize>,
    ) -> Result<(), String> {
        let Some(name) = address.strip_suffix(".addr") else {
            return Ok(());
        };
        let Some(obj) = self.objects.get(name) else {
            return Ok(());
        };
        if writable && obj.constant {
            return Err(format!(
                "cannot write to const data {name}. Use writable storage"
            ));
        }
        if count.is_some_and(|n| n > obj.size) {
            return Err(format!(
                "access exceeds {name} ({} bytes). Reduce the width or count",
                obj.size
            ));
        }
        Ok(())
    }

    pub(super) fn check_io(&self, op: &str, address: &str, count: &str) -> Result<(), String> {
        if literal(address, 64).is_ok() || (address.contains('.') && !address.ends_with(".addr")) {
            return Err("use a register or data.addr for the I/O address".into());
        }
        let length = match count.split_once('.') {
            Some((name, "size")) => self.objects.get(name).map(|o| o.size),
            Some((name, "bytes")) => self.objects.get(name).map(|o| o.bytes),
            Some((name, "units")) => self.objects.get(name).map(|o| o.units),
            Some((name, "scalars")) => self.objects.get(name).and_then(|o| o.scalars),
            Some((_, "addr")) => return Err("use a byte count instead of an address".into()),
            _ => literal(count, 64)
                .ok()
                .map(|n| usize::try_from(n).unwrap_or(usize::MAX)),
        };
        self.check_range(address, op == "read", length)
    }

    pub(super) fn memory(
        &mut self,
        op: &str,
        bits: u32,
        args: &str,
        span: Span,
    ) -> Result<(), String> {
        let (left, right) = args
            .split_once(',')
            .ok_or("use LOAD value, [address] or STORE [address], value")?;
        let (value, address) = if op == "load" {
            (left, right)
        } else {
            (right, left)
        };
        let address = address
            .trim()
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .ok_or("put the address in brackets")?
            .trim();
        self.check_range(address, op == "store", Some((bits / 8) as usize))?;
        let base = self.read(address, 64)?;
        if !matches!(base, BadOperand::Name(_)) {
            return Err("use a register or data.addr as the base".into());
        }
        let (load, store) = match bits {
            8 => ("ldub", "stb"),
            16 => ("lduh", "sth"),
            32 => ("lduw", "stw"),
            _ => ("load", "store"),
        };
        if op == "load" {
            return self.write(value.trim(), (load, 64), vec![base], span);
        }
        let mut src = self.read(value.trim(), bits)?;
        if matches!(src, BadOperand::Int(_)) {
            let tmp = BadOperand::Name(self.fresh());
            self.body.push(instr("mov", vec![tmp.clone(), src], span));
            src = tmp;
        }
        self.body.push(instr(store, vec![src, base], span));
        Ok(())
    }
}

// Keep syscall clobbers behind a real ABI boundary. The third argument
// register is free for the file descriptor on all three Linux targets.
pub(super) fn io_wrapper(name: &str, abi: &[String], span: Span) -> BadTopLevel {
    let fd = BadOperand::Name(abi[2].clone());
    let args = vec![
        BadOperand::Name(name.into()),
        fd.clone(),
        BadOperand::Name(abi[0].clone()),
        BadOperand::Name(abi[1].clone()),
    ];
    BadTopLevel::Label(super::BadLabel {
        name: format!("__bad_fn_{name}"),
        local: false,
        contracts: Vec::new(),
        body: vec![
            instr(
                "mov",
                vec![fd, BadOperand::Int(i64::from(name == "write"))],
                span,
            ),
            instr("syscall", args, span),
            instr("ret", vec![], span),
        ],
        reserved_regs: abi[..3].to_vec(),
        symbolic: true,
        span,
    })
}
