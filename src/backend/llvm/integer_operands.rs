//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
use super::divrem::DivRemProof;
use super::{LlvmBackend, TypedRegister};
use std::fmt::Write;

impl LlvmBackend {
    pub(super) fn emit_normalized_binary_op(
        &mut self,
        out: &mut String,
        location: (&str, &str),
        kind: &crate::ast::BinaryOpKind,
        operands: (&TypedRegister, &TypedRegister),
    ) -> TypedRegister {
        self.emit_normalized_binary_op_with_proof(out, location, kind, operands, None)
    }

    /// PE-5 C2: normalized binary emission carrying an optional HIR range
    /// proof. Existing callers use the wrapper above and stay unchanged.
    pub(super) fn emit_normalized_binary_op_with_proof(
        &mut self,
        out: &mut String,
        location: (&str, &str),
        kind: &crate::ast::BinaryOpKind,
        operands: (&TypedRegister, &TypedRegister),
        proof: Option<&DivRemProof>,
    ) -> TypedRegister {
        let (result, indent) = location;
        let (left, right) = operands;
        let (lhs, rhs) = if kind.is_comparison() {
            (
                self.comparison_operand(out, indent, left),
                self.comparison_operand(out, indent, right),
            )
        } else {
            (None, None)
        };
        let left = lhs.as_ref().unwrap_or(left);
        let right = rhs.as_ref().unwrap_or(right);
        if let Some((left, right)) = self.normalize_integer_pair(out, indent, left, right) {
            return self.emit_binary_op_with_proof(out, result, kind, &left, &right, indent, proof);
        }
        self.emit_binary_op_with_proof(out, result, kind, left, right, indent, proof)
    }

    /// 2026-12-26 (#335): a boxed parameter can occupy a wider ABI word
    /// than its logical integer carrier. Land it before pair promotion so
    /// both comparison emitters see compatible operands in either order.
    /// Retire when parameters carry their unboxed representation directly.
    fn comparison_operand(
        &mut self,
        out: &mut String,
        indent: &str,
        operand: &TypedRegister,
    ) -> Option<TypedRegister> {
        if !self.fun.boxed_scalar_regs.contains(&operand.name) {
            return None;
        }
        let target = self.llvm_type(&operand.ty);
        target.strip_prefix('i')?.parse::<u32>().ok()?;
        let name = self.narrow_emitted_to_width(out, indent, &operand.name, &target);
        (name != operand.name).then(|| TypedRegister {
            name,
            ty: operand.ty.clone(),
        })
    }

    /// 2026-11-06: scalar operands can share a source protocol while carrying
    /// different SSA widths (native enum payload versus boxed parameter).
    /// Normalize before either config or fallback dispatch. Remove only when
    /// all producers enforce one physical representation at binary boundaries.
    pub(super) fn normalize_integer_pair(
        &mut self,
        out: &mut String,
        indent: &str,
        left: &TypedRegister,
        right: &TypedRegister,
    ) -> Option<(TypedRegister, TypedRegister)> {
        let left_ll = self.llvm_type(&left.ty);
        let right_ll = self.llvm_type(&right.ty);
        let left_bits = left_ll.strip_prefix('i')?.parse::<u32>().ok()?;
        let right_bits = right_ll.strip_prefix('i')?.parse::<u32>().ok()?;
        if left_bits == right_bits {
            return None;
        }
        if left_bits < right_bits {
            return Some((
                self.extend_integer_operand(out, indent, left, right),
                right.clone(),
            ));
        }
        Some((
            left.clone(),
            self.extend_integer_operand(out, indent, right, left),
        ))
    }

    fn extend_integer_operand(
        &mut self,
        out: &mut String,
        indent: &str,
        narrow: &TypedRegister,
        wide: &TypedRegister,
    ) -> TypedRegister {
        let source = self.llvm_type(&narrow.ty);
        let target = self.llvm_type(&wide.ty);
        let signed = self.is_protocol_member(&narrow.ty, "Int");
        let opcode = if signed { "sext" } else { "zext" };
        let name = self.fun.gen_reg();
        writeln!(
            out,
            "{indent}{name} = {opcode} {source} {} to {target}",
            narrow.name
        )
        .ok();
        // 2026-11-28 (RC1): the widened register's record moves with it — an
        // unrecorded i64 result fell back to the Briev type at the next
        // consumer (binop adapter saw the type's i32 and truncated the
        // normalized pair back apart; rehash contains-lane).
        self.fun.record_value_width(name.clone(), &target);
        TypedRegister {
            name,
            ty: wide.ty.clone(),
        }
    }
}
