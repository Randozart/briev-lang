//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Static Linux script storage. Only compiler-built numeric directives reach GAS.
mod address;
use super::{Assets, library::Imports};
mod layout;
use super::{
    BadDataLabel, BadDirective, BadOperand, BadTopLevel, Script, Span, instr, is_ident, literal,
    width,
};
use layout::{Layout, array, identifier};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(super) type Objects = Arc<Storage>;

#[derive(Default, Clone)]
pub(super) struct Storage {
    family: String,
    values: BTreeMap<String, Object>,
    types: BTreeMap<String, Arc<Layout>>,
}
type Line<'a> = (usize, &'a str, usize);

#[derive(Clone)]
pub(super) struct Object {
    constant: bool,
    stride: usize,
    align: usize,
    record: Option<Arc<Layout>>,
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
    pub imports: Imports,
}

type Initializer<'a> = (&'a str, Image, Option<Arc<Layout>>);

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
    let (base, count) = array(kind)?;
    let bits = width(base)?;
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
        let mut start = lines
            .iter()
            .take_while(|l| Imports::module(l.1).is_some())
            .count();
        while let Some(&(_, head, _)) = lines.get(start) {
            let data = head == "data {";
            if !data && !head.starts_with("struct ") {
                break;
            }
            let Some(end) = lines[start..].iter().position(|l| l.1 == "}") else {
                break;
            };
            start += end + 1;
            if data {
                break;
            }
        }
        lines.split_at(start)
    }

    pub(super) fn parse(
        prefix: &[Line<'_>],
        family: &str,
        assets: &mut Assets,
    ) -> Result<Self, String> {
        let mut data = Self::default();
        Arc::make_mut(&mut data.objects).family = family.into();
        let mut rows = prefix;
        while let Some(module) = rows.first().and_then(|l| Imports::module(l.1)) {
            data.imports.add(module)?;
            rows = &rows[1..];
        }
        while let Some(&(_, head, _)) = rows.first() {
            let end = rows
                .iter()
                .position(|l| l.1 == "}")
                .ok_or("close the block with }")?;
            let body = &rows[1..end];
            if head == "data {" {
                data.declarations(body, assets)?;
            } else {
                data.define(head, body)?;
            }
            rows = &rows[end + 1..];
        }
        Ok(data)
    }

    fn define(&mut self, head: &str, body: &[Line<'_>]) -> Result<(), String> {
        let name = head
            .strip_prefix("struct ")
            .and_then(|s| s.strip_suffix('{'))
            .map(str::trim)
            .ok_or("use struct Name {")?;
        if !identifier(name) || self.objects.types.contains_key(name) {
            return Err(format!(
                "invalid or duplicate struct {name}. Choose a unique ASCII name"
            ));
        }
        let layout = Layout::parse(body)?;
        Arc::make_mut(&mut self.objects)
            .types
            .insert(name.into(), Arc::new(layout));
        Ok(())
    }

    fn declarations(&mut self, rows: &[Line<'_>], assets: &mut Assets) -> Result<(), String> {
        if rows.is_empty() {
            return Err("empty data block. Remove it or declare storage".into());
        }
        for &(offset, row, line) in rows {
            let span = Span::new(offset, offset + row.len(), line, 0);
            self.declare(row, span, assets)
                .map_err(|e| format!("bad: line {line}: {e}"))?;
        }
        Ok(())
    }

    fn record(&self, kind: &str, initialized: bool) -> Result<(Image, Arc<Layout>), String> {
        if initialized {
            return Err("record storage starts zeroed. Use a mutable declaration and STORE to initialize fields".into());
        }
        let (name, count) = array(kind)?;
        let record = self
            .objects
            .types
            .get(name)
            .ok_or_else(|| format!("unknown struct {name}. Define it before data"))?;
        let size = record
            .size
            .checked_mul(count.unwrap_or(1))
            .ok_or("record array too large. Reduce its length")?;
        Ok((
            Image {
                align: record.align,
                content: Vec::new(),
                size,
                terminated: false,
                scalars: None,
            },
            record.clone(),
        ))
    }

    fn initializer<'a>(
        &self,
        head: &'a str,
        value: Option<&str>,
        constant: bool,
        assets: &mut Assets,
    ) -> Result<Initializer<'a>, String> {
        if let Some(("embed", path)) = value.map(super::split_ws) {
            if !constant || !identifier(head) {
                return Err("use const name = embed with no type suffix".into());
            }
            let size = assets.embed(head, path)?;
            return Ok((
                head,
                Image {
                    align: 1,
                    content: Vec::new(),
                    size,
                    terminated: false,
                    scalars: None,
                },
                None,
            ));
        }
        if let Some((name, kind)) = head.split_once(':') {
            let (img, layout) = self.record(kind.trim(), constant || value.is_some())?;
            return Ok((name.trim(), img, Some(layout)));
        }
        let (name, kind) = head.split_once('.').unwrap_or((head, "utf8"));
        Ok((name, image(kind, value, constant)?, None))
    }

    fn declare(&mut self, row: &str, span: Span, assets: &mut Assets) -> Result<(), String> {
        let (align, row) = alignment(row)?;
        let (keyword, rest) = super::split_ws(row);
        let constant = keyword == "const";
        let declaration = if constant { rest } else { row };
        let (head, value) = declaration
            .split_once('=')
            .map_or((declaration, None), |(h, v)| (h.trim(), Some(v.trim())));
        let (name, mut img, record) = self.initializer(head, value, constant, assets)?;
        if !identifier(name)
            || self.objects.values.contains_key(name)
            || self.objects.types.contains_key(name)
        {
            return Err(format!(
                "invalid or duplicate data name {name}. Choose a unique ASCII identifier"
            ));
        }
        let stride = record.as_ref().map_or(img.align, |r| r.size);
        img.align = align.max(img.align);
        if img.size > 16 * 1024 * 1024 {
            return Err("object too large. Limit storage to 16 MiB".into());
        }
        let bytes = img.size - usize::from(img.terminated);
        Arc::make_mut(&mut self.objects).values.insert(
            name.into(),
            Object {
                constant,
                span,
                bytes,
                size: img.size,
                units: bytes / stride,
                stride,
                record,
                align: img.align,
                scalars: img.scalars,
            },
        );
        let section = match (constant, value.is_some()) {
            (true, _) => ".rodata",
            (false, true) => ".data",
            _ => ".bss",
        };
        self.emit(name, section, img, span);
        Ok(())
    }

    fn emit(&mut self, name: &str, section: &str, img: Image, span: Span) {
        let directive = |op: &str, args: String| BadDirective {
            name: op.into(),
            args,
            span,
        };
        self.items
            .push(BadTopLevel::Directive(directive("section", section.into())));
        self.items.push(BadTopLevel::Directive(directive(
            ".balign",
            img.align.to_string(),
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
    }
}

impl Script {
    pub(super) fn property(
        &mut self,
        name: &str,
        field: &str,
        width: u32,
    ) -> Result<BadOperand, String> {
        if let Some(layout) = self.objects.types.get(name) {
            return literal(&layout.property(field)?.to_string(), width).map(BadOperand::Int);
        }
        let obj = self
            .objects
            .values
            .get(name)
            .ok_or_else(|| format!("unknown data {name}. Declare it in data {{ }}"))?;
        let n = match field {
            "stride" => obj.stride,
            "align" => obj.align,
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
        let Some(obj) = self.objects.values.get(name) else {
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

    pub(super) fn pipeline_address(
        &self,
        operand: &str,
    ) -> Result<(String, Option<usize>), String> {
        let address = operand
            .strip_prefix('[')
            .and_then(|v| v.strip_suffix(']'))
            .ok_or("use a bracketed array for the destination and seed")?
            .trim();
        let name = address.strip_suffix(".addr").unwrap_or(address);
        let Some(obj) = self.objects.values.get(name) else {
            return Ok((operand.into(), None));
        };
        if address == name && self.defined.contains_key(name) {
            return Err(format!(
                "ambiguous [{name}]. Use [{name}.addr] or rename the pointer"
            ));
        }
        let inferred = (obj.stride == 4 && obj.record.is_none()).then_some(obj.units);
        Ok((format!("[{name}.addr]"), inferred))
    }

    // Direct object capacities constrain runtime counts. Bare pointers
    // have no extent metadata, so their caller supplies that guarantee.
    pub(super) fn lane_capacity(&self, operand: &str) -> Option<usize> {
        let name = operand
            .trim()
            .strip_prefix('[')?
            .strip_suffix(']')?
            .trim()
            .strip_suffix(".addr")?;
        self.objects.values.get(name).map(|obj| obj.size / 4)
    }

    pub(super) fn packed_pointer(
        &mut self,
        operand: &str,
        write: bool,
        bytes: usize,
    ) -> Result<BadOperand, String> {
        let address = operand
            .trim()
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .ok_or("use [pointer] or [object.addr] for each packed operand")?
            .trim();
        if let Some(name) = address.strip_suffix(".addr") {
            self.check_range(address, write, Some(bytes))?;
            if self
                .objects
                .values
                .get(name)
                .is_some_and(|obj| obj.align < 4)
            {
                return Err(
                    "packed lanes need four-byte alignment. Use align 4 or a .32 array".into(),
                );
            }
        } else if !identifier(address) {
            return Err("use a pointer register or object.addr inside brackets".into());
        }
        self.read(address, 64)
    }

    pub(super) fn check_clock(&self, address: &str) -> Result<(), String> {
        if let Some(name) = address.strip_suffix(".addr") {
            self.check_range(address, true, Some(16))?;
            if self
                .objects
                .values
                .get(name)
                .is_some_and(|obj| obj.align < 8)
            {
                return Err(
                    "monotonic requires eight-byte alignment. Use align 8 or a .64[2] buffer"
                        .into(),
                );
            }
            return Ok(());
        }
        if !identifier(address) {
            return Err(
                "use a pointer register or a writable .64[2] buffer address for monotonic".into(),
            );
        }
        Ok(())
    }

    pub(super) fn check_io(&mut self, op: &str, address: &str, count: &str) -> Result<(), String> {
        if literal(address, 64).is_ok() || (address.contains('.') && !address.ends_with(".addr")) {
            return Err("use a register or data.addr for the I/O address".into());
        }
        let length = if let Some((name, field)) = count.split_once('.') {
            if field == "addr" {
                return Err("use a byte count instead of an address".into());
            }
            let BadOperand::Int(n) = self.property(name, field, 64)? else {
                return Err("expected byte count".into());
            };
            Some(n as usize)
        } else {
            literal(count, 64)
                .ok()
                .map(|n| usize::try_from(n).unwrap_or(usize::MAX))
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
        let mut addr = self.address(address.trim(), op == "store", bits as usize / 8, span)?;
        let (load, store) = match bits {
            8 => ("ldub", "stb"),
            16 => ("lduh", "sth"),
            32 => ("lduw", "stw"),
            _ => ("load", "store"),
        };
        let core = if op == "load" { load } else { store };
        let mnemonic = addr.suffix.map_or_else(
            || core.to_owned(),
            |suffix| format!("__mem_{core}_{suffix}"),
        );
        if op == "load" {
            return self.write(value.trim(), (&mnemonic, 64), addr.args, span);
        }
        let mut src = self.read(value.trim(), bits)?;
        if matches!(src, BadOperand::Int(_)) {
            let tmp = BadOperand::Name(self.fresh());
            self.body.push(instr("mov", vec![tmp.clone(), src], span));
            src = tmp;
        }
        addr.args.insert(0, src);
        self.body.push(instr(&mnemonic, addr.args, span));
        Ok(())
    }
}
