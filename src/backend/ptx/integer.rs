// ===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// ===----------------------------------------------------------------------===//

use std::{
    collections::{BTreeSet, HashMap},
    fmt::Write,
};

use crate::analysis::gpu_schedule::GpuSchedule;
use crate::ast::{BinaryOpKind, Expr, Statement, Type, UnaryOpKind};
use crate::backend::gpu_lowering::GeneralNodeCtx;
use crate::backend::spirv::SpirvBuilder;
use crate::casting::graph::SpirvShape;

use super::{GeneralKernelParts, general_blob, general_kernel};

const BLOCK_THREADS: u32 = 64;

/// Lower the straight-line signed integer surface using the analyzed work-item
/// binding and projection. Unsupported expressions fail before an image is
/// installed in the runner.
pub(super) fn lower(
    ctx: &GeneralNodeCtx<'_>,
    schedule: &GpuSchedule,
) -> Result<super::RunnerKernel, String> {
    let shape = ctx.shape;
    if schedule
        .fusions
        .iter()
        .any(|fusion| fusion.producer == ctx.name || fusion.consumer == ctx.name)
        || schedule.chain_fusion.as_ref().is_some_and(|fusion| {
            fusion.producer == ctx.name || fusion.middle == ctx.name || fusion.consumer == ctx.name
        })
    {
        return Err("integer kernels require an unfused node schedule".into());
    }
    let consts = super::module_expr_consts(ctx.program);
    let count = shape
        .count_expr
        .as_ref()
        .and_then(|expr| super::fold_side(expr, &consts).ok())
        .and_then(|count| u32::try_from(count).ok())
        .filter(|count| (1..=u32::MAX - (BLOCK_THREADS - 1)).contains(count))
        .ok_or("integer kernels require a positive constant work-item count")?;
    if ctx.int_bits != 64 || shape.work_cols.is_some() || shape.kernel_stmts.is_empty() {
        return Err("integer kernels require a flat, signed 64-bit work-item layout".into());
    }

    let declarations = super::field_type_map(ctx.program);
    let mut types = SpirvBuilder::new().with_universe(ctx.universe, ctx.int_bits);
    let mut emitter = Emitter {
        index: &shape.index_var,
        arrays: array_projections(ctx, &declarations, &mut types)?,
        scalars: scalar_projections(ctx, &declarations, &mut types),
        scalar_reads: BTreeSet::new(),
        count,
        consts: &consts,
        body: String::new(),
        registers: 0,
    };
    for stmt in &shape.kernel_stmts {
        let Statement::Assign(lhs, rhs) = stmt else {
            return Err("integer kernels require straight-line array assignments".into());
        };
        let Expr::Index(array, index) = lhs else {
            return Err("integer kernels write array elements".into());
        };
        let address = emitter.address(array, index, true)?;
        let value = emitter.value(rhs)?;
        writeln!(emitter.body, "    st.global.u64 [{address}], {value};").unwrap();
    }

    let ptx = format!(
        ".version 8.0\n.target sm_86\n.address_size 64\n\
         .visible .entry main (.param .b64 proj_param)\n{{\n\
         .reg .b64 %base, %slot, %gid, %v<{}>;\n\
         .reg .u32 %block, %thread, %item;\n\
         .reg .pred %outside;\n\
         ld.param.u64 %base, [proj_param];\n\
         mov.u32 %block, %ctaid.x;\n\
         mov.u32 %thread, %tid.x;\n\
         mad.lo.u32 %item, %block, {BLOCK_THREADS}, %thread;\n\
         setp.ge.u32 %outside, %item, {count};\n\
         @%outside ret;\n\
         cvt.u64.u32 %gid, %item;\n\
         mad.wide.u32 %slot, %item, 8, %base;\n{}\nret;\n}}\n",
        emitter.registers.max(1),
        emitter.body
    );
    let mut kernel = general_kernel(
        ctx,
        GeneralKernelParts {
            kname: ctx.name.clone(),
            kdomain: crate::backend::spirv::runner::KernelDomain::Shared,
            blob: general_blob(ptx, 0),
            block_threads: BLOCK_THREADS,
            block_per_workitem: false,
            def_split: 1,
        },
    );
    kernel.cuda_scalar_reads = Some(emitter.scalar_reads.into_iter().collect());
    Ok(kernel)
}

#[derive(Clone, Copy)]
struct ArrayProjection {
    offset: u64,
    elements: u64,
    writable: bool,
}

const SIGNED_WORD: SpirvShape = SpirvShape::Int {
    bits: 64,
    signed: true,
};

fn scalar_projections(
    ctx: &GeneralNodeCtx<'_>,
    declarations: &HashMap<String, Type>,
    types: &mut SpirvBuilder,
) -> HashMap<String, u64> {
    ctx.layout
        .fields
        .iter()
        .filter_map(|field| {
            if field.is_array
                || field.elem_bytes != 8
                || field.proj_offset.checked_add(8)? > ctx.layout.program_bytes
                || !ctx.shape.scalar_ins.contains(&field.name)
            {
                return None;
            }
            let ty = declarations.get(&field.name)?;
            (types.shape_of(ty).ok()? == SIGNED_WORD)
                .then(|| (field.name.clone(), field.proj_offset))
        })
        .collect()
}

fn array_projections(
    ctx: &GeneralNodeCtx<'_>,
    declarations: &HashMap<String, Type>,
    types: &mut SpirvBuilder,
) -> Result<HashMap<String, ArrayProjection>, String> {
    let mut offsets = HashMap::new();
    for name in ctx
        .shape
        .read_buffers
        .iter()
        .chain(&ctx.shape.write_buffers)
    {
        let Some(Type::Vector(element, dimensions)) = declarations.get(name) else {
            return Err(format!(
                "array '{name}' needs a declared element representation"
            ));
        };
        let shape = types.shape_of(element)?;
        if dimensions.len() != 1 || shape != SIGNED_WORD {
            return Err(format!(
                "array '{name}' needs a one-dimensional signed 64-bit representation"
            ));
        }
        let field = ctx.layout.fields.iter().find(|field| &field.name == name);
        let Some(field) = field.filter(|field| {
            field.is_array
                && field.elem_bytes == 8
                && field
                    .count
                    .checked_mul(u64::from(field.elem_bytes))
                    .and_then(|bytes| field.proj_offset.checked_add(bytes))
                    .is_some_and(|end| end <= ctx.layout.program_bytes)
        }) else {
            return Err(format!(
                "array '{name}' has no qualified integer projection"
            ));
        };
        offsets.insert(
            name.clone(),
            ArrayProjection {
                offset: field.proj_offset,
                elements: field.count,
                writable: ctx.shape.write_buffers.contains(name),
            },
        );
    }
    Ok(offsets)
}

/// Exact integer coefficients for an index over the static launch domain.
/// 2026-11-30: A checked affine proof covers the entire domain at its two
/// endpoints. Keeping the index expression in wrapping PTX arithmetic
/// preserves Briev's semantics even when an intermediate wraps.
struct AffineIndex {
    stride: i128,
    bias: i128,
}

impl AffineIndex {
    fn from_expr(expr: &Expr, item: &str, consts: &HashMap<String, Expr>) -> Option<Self> {
        match expr {
            Expr::Identifier(name) if name == item => Some(Self { stride: 1, bias: 0 }),
            Expr::BinaryOp(op, lhs, rhs) => Self::combine(
                *op,
                Self::from_expr(lhs, item, consts)?,
                Self::from_expr(rhs, item, consts)?,
            ),
            Expr::UnaryOp(UnaryOpKind::Neg, value) => {
                Self::from_expr(value, item, consts)?.scale(-1)
            }
            _ => Some(Self {
                stride: 0,
                bias: i128::from(super::expr_const_i64(expr, consts)?),
            }),
        }
    }

    fn combine(op: BinaryOpKind, lhs: Self, rhs: Self) -> Option<Self> {
        match op {
            BinaryOpKind::Add => Some(Self {
                stride: lhs.stride.checked_add(rhs.stride)?,
                bias: lhs.bias.checked_add(rhs.bias)?,
            }),
            BinaryOpKind::Sub => Some(Self {
                stride: lhs.stride.checked_sub(rhs.stride)?,
                bias: lhs.bias.checked_sub(rhs.bias)?,
            }),
            BinaryOpKind::Mul if lhs.stride == 0 => rhs.scale(lhs.bias),
            BinaryOpKind::Mul if rhs.stride == 0 => lhs.scale(rhs.bias),
            _ => None,
        }
    }

    fn scale(self, factor: i128) -> Option<Self> {
        Some(Self {
            stride: self.stride.checked_mul(factor)?,
            bias: self.bias.checked_mul(factor)?,
        })
    }

    fn in_bounds(&self, count: u32, elements: u64) -> bool {
        let Some(last) = self
            .stride
            .checked_mul(i128::from(count - 1))
            .and_then(|span| self.bias.checked_add(span))
        else {
            return false;
        };
        let limit = i128::from(elements).min(i128::from(i64::MAX) + 1);
        (0..limit).contains(&self.bias) && (0..limit).contains(&last)
    }
}

struct Emitter<'a> {
    index: &'a str,
    arrays: HashMap<String, ArrayProjection>,
    scalars: HashMap<String, u64>,
    scalar_reads: BTreeSet<String>,
    count: u32,
    consts: &'a HashMap<String, Expr>,
    body: String,
    registers: u32,
}

impl Emitter<'_> {
    fn register(&mut self) -> String {
        let index = self.registers;
        self.registers += 1;
        format!("%v{index}")
    }

    fn address(&mut self, array: &Expr, index: &Expr, store: bool) -> Result<String, String> {
        let Expr::Identifier(name) = array else {
            return Err("integer kernels need a named array".into());
        };
        let field = self
            .arrays
            .get(name)
            .copied()
            .ok_or_else(|| format!("array '{name}' has no qualified integer projection"))?;
        if matches!(index, Expr::Identifier(name) if name == self.index) {
            if u64::from(self.count) > field.elements {
                return Err(format!(
                    "array '{name}' must cover all {} work items",
                    self.count
                ));
            }
            return Ok(format!("%slot+{}", field.offset));
        }
        // A same-array read could otherwise observe another work item's write.
        if store || field.writable {
            return Err(format!(
                "index writable array '{name}' directly by the work-item counter"
            ));
        }
        let affine = AffineIndex::from_expr(index, self.index, self.consts)
            .ok_or_else(|| format!("array '{name}' needs a static affine read index"))?;
        if !affine.in_bounds(self.count, field.elements) {
            return Err(format!(
                "affine read of array '{name}' may index outside its {} elements",
                field.elements
            ));
        }
        let element = self.value(index)?;
        let address = self.register();
        writeln!(self.body, "    mad.lo.u64 {address}, {element}, 8, %base;").unwrap();
        Ok(format!("{address}+{}", field.offset))
    }

    fn value(&mut self, expr: &Expr) -> Result<String, String> {
        match expr {
            Expr::Decimal(value) => Ok(self.literal(*value)),
            Expr::Identifier(name) if name == self.index => Ok("%gid".into()),
            Expr::Identifier(name) => self.scalar(name),
            Expr::Index(array, index) => {
                let address = self.address(array, index, false)?;
                let out = self.register();
                writeln!(self.body, "    ld.global.u64 {out}, [{address}];").unwrap();
                Ok(out)
            }
            Expr::BinaryOp(op, lhs, rhs) => self.binary(op, lhs, rhs),
            Expr::UnaryOp(UnaryOpKind::Neg, arg) => {
                let arg = self.value(arg)?;
                let out = self.register();
                writeln!(self.body, "    neg.s64 {out}, {arg};").unwrap();
                Ok(out)
            }
            _ => Err("integer kernels support literals, array reads, and wrapping +, -, *".into()),
        }
    }

    fn scalar(&mut self, name: &str) -> Result<String, String> {
        if let Some(Expr::Decimal(value)) = self.consts.get(name) {
            return Ok(self.literal(*value));
        }
        let offset = self.scalars.get(name).copied().ok_or_else(|| {
            format!("value '{name}' needs a signed 64-bit scalar or literal binding")
        })?;
        let out = self.register();
        writeln!(self.body, "    ld.global.u64 {out}, [%base+{offset}];").unwrap();
        self.scalar_reads.insert(name.to_string());
        Ok(out)
    }

    fn literal(&mut self, value: i64) -> String {
        let out = self.register();
        writeln!(self.body, "    mov.u64 {out}, 0x{:016x};", value as u64).unwrap();
        out
    }

    fn binary(&mut self, op: &BinaryOpKind, lhs: &Expr, rhs: &Expr) -> Result<String, String> {
        if *op == BinaryOpKind::Shr {
            return self.shift_right(lhs, rhs);
        }
        let instruction = match op {
            BinaryOpKind::Add => "add.u64",
            BinaryOpKind::Sub => "sub.u64",
            BinaryOpKind::Mul => "mul.lo.u64",
            _ => return Err("integer kernels support only wrapping +, -, * arithmetic".into()),
        };
        let lhs = self.value(lhs)?;
        let rhs = self.value(rhs)?;
        let out = self.register();
        writeln!(self.body, "    {instruction} {out}, {lhs}, {rhs};").unwrap();
        Ok(out)
    }

    fn shift_right(&mut self, lhs: &Expr, rhs: &Expr) -> Result<String, String> {
        let shift = super::expr_const_i64(rhs, self.consts)
            .filter(|amount| (0..64).contains(amount))
            .ok_or("signed right shift requires a constant count from 0 through 63")?;
        let value = self.value(lhs)?;
        let out = self.register();
        writeln!(self.body, "    shr.s64 {out}, {value}, {shift};").unwrap();
        Ok(out)
    }
}
