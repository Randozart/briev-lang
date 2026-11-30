// ===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
// ===----------------------------------------------------------------------===//

use std::{collections::HashMap, fmt::Write};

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

    let mut emitter = Emitter {
        index: &shape.index_var,
        offsets: array_offsets(ctx, count)?,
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
        let address = emitter.address(array, index)?;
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
    Ok(general_kernel(
        ctx,
        GeneralKernelParts {
            kname: ctx.name.clone(),
            kdomain: crate::backend::spirv::runner::KernelDomain::Shared,
            blob: general_blob(ptx, 0),
            block_threads: BLOCK_THREADS,
            block_per_workitem: false,
            def_split: 1,
        },
    ))
}

fn array_offsets(ctx: &GeneralNodeCtx<'_>, count: u32) -> Result<HashMap<String, u64>, String> {
    let mut types = SpirvBuilder::new().with_universe(ctx.universe, ctx.int_bits);
    let declarations = super::field_type_map(ctx.program);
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
        if dimensions.len() != 1
            || shape
                != (SpirvShape::Int {
                    bits: 64,
                    signed: true,
                })
        {
            return Err(format!(
                "array '{name}' needs a one-dimensional signed 64-bit representation"
            ));
        }
        let field = ctx.layout.fields.iter().find(|field| &field.name == name);
        let Some(field) =
            field.filter(|field| field.count >= u64::from(count) && field.elem_bytes == 8)
        else {
            return Err(format!("array '{name}' must cover all {count} work items"));
        };
        offsets.insert(name.clone(), field.proj_offset);
    }
    Ok(offsets)
}

struct Emitter<'a> {
    index: &'a str,
    offsets: HashMap<String, u64>,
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

    fn address(&self, array: &Expr, index: &Expr) -> Result<String, String> {
        let Expr::Identifier(name) = array else {
            return Err("integer kernels need a named array".into());
        };
        if !matches!(index, Expr::Identifier(name) if name == self.index) {
            return Err(format!(
                "index array '{name}' directly by the work-item counter"
            ));
        }
        let offset = self
            .offsets
            .get(name)
            .ok_or_else(|| format!("array '{name}' has no qualified integer projection"))?;
        Ok(format!("%slot+{offset}"))
    }

    fn value(&mut self, expr: &Expr) -> Result<String, String> {
        match expr {
            Expr::Decimal(value) => Ok(self.literal(*value)),
            Expr::Identifier(name) if name == self.index => Ok("%gid".into()),
            Expr::Identifier(name) => match self.consts.get(name) {
                Some(Expr::Decimal(value)) => Ok(self.literal(*value)),
                _ => Err(format!(
                    "value '{name}' needs a signed integer literal binding"
                )),
            },
            Expr::Index(array, index) => {
                let address = self.address(array, index)?;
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

    fn literal(&mut self, value: i64) -> String {
        let out = self.register();
        writeln!(self.body, "    mov.u64 {out}, 0x{:016x};", value as u64).unwrap();
        out
    }

    fn binary(&mut self, op: &BinaryOpKind, lhs: &Expr, rhs: &Expr) -> Result<String, String> {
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
}
