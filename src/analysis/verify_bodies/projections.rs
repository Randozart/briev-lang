//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2026-12-31 (#346) Project one immutable read into an independent scalar
//! proof. Never publish a scalarized signature to ordinary callers. Retire
//! this bridge when the verifier accepts typed HIR projection terms.
use super::BodyTypeModel;
use crate::analysis::coll_storage::{CollStorage, TypeShapes, coll_storage_mode};
use crate::ast::{Definition, Expr, Statement, TopLevel, Type, visit_mut};
use crate::hir::{program::HirProgram, type_shapes::HirShapes};
use briev_verify::domain::ScalarModel;
use std::collections::{HashMap, HashSet};

pub(super) struct Projections<'a> {
    fields: HashMap<&'a str, (&'a str, &'a Type)>,
    collections: HashSet<&'a str>,
    getters: HashMap<&'a str, &'a Type>,
}

impl<'a> Projections<'a> {
    pub(super) fn new(
        items: &'a [TopLevel],
        program: &'a HirProgram,
        model: &BodyTypeModel<'_>,
    ) -> Self {
        let shapes = HirShapes::from_program(program);
        let mut result = Self {
            fields: HashMap::new(),
            collections: HashSet::new(),
            getters: HashMap::new(),
        };
        for def in &program.type_defs {
            let Some(TopLevel::TypeDef(source)) = items.get(def.declaration_order) else {
                continue;
            };
            if !plain(def, source, model) {
                continue;
            }
            if def.is_coll
                && matches!(
                    coll_storage_mode(&source.body.slots, shapes.nested_map()),
                    Some(CollStorage::HeapGrowable)
                )
            {
                result.collections.insert(&def.name);
                continue;
            }
            if let Some(field) = scalar_field(source, model) {
                result.fields.insert(&def.name, field);
            }
        }
        result.index_getters(items);
        result
    }

    fn index_getters(&mut self, items: &'a [TopLevel]) {
        let mut names = HashSet::new();
        let mut duplicates = HashSet::new();
        for item in items {
            let TopLevel::Definition(d) = item else {
                continue;
            };
            if !names.insert(&d.name) {
                duplicates.insert(&d.name);
            }
            if let Some(ty) = self.getter(d) {
                self.getters.insert(&d.name, ty);
            }
        }
        for name in duplicates {
            self.getters.remove(name.as_str());
        }
    }

    fn getter(&self, d: &'a Definition) -> Option<&'a Type> {
        let [(param, ty @ Type::Custom(key))] = d.parameters.as_slice() else {
            return None;
        };
        let [
            Statement::Term(Some(Expr::Field(base, field)))
            | Statement::Tail(Expr::Field(base, field)),
        ] = d.body.as_slice()
        else {
            return None;
        };
        let (expected, field_ty) = self.fields.get(key.as_str())?;
        if !matches!(&d.output_type,Some(crate::ast::OutputType::Single(out)) if out==*field_ty)
            || !d.type_params.is_empty()
            || d.variadic_param.is_some()
        {
            return None;
        }
        (field == expected && ident(base, param)).then_some(ty)
    }

    pub(super) fn project(&self, item: &TopLevel) -> Option<TopLevel> {
        let TopLevel::Definition(d) = item else {
            return None;
        };
        if !d.type_params.is_empty() || d.variadic_param.is_some() || !d.contract.explicit {
            return None;
        }
        if let Some(count) = self.literal_count(d) {
            let mut projected = d.clone();
            projected.body = vec![Statement::Term(Some(Expr::Decimal(count)))];
            return Some(TopLevel::Definition(projected));
        }
        let [(param, ty @ Type::Custom(key))] = d.parameters.as_slice() else {
            return None;
        };
        let (field, scalar) = self.fields.get(key.as_str())?;
        let [Statement::Term(Some(value)) | Statement::Tail(value)] = d.body.as_slice() else {
            return None;
        };
        let valid = match value {
            Expr::Field(base, f) => f == field && ident(base, param),
            Expr::Call(name, args, _) => {
                self.getters.get(name.as_str()) == Some(&ty)
                    && matches!(args.as_slice(),[arg] if ident(arg,param))
            }
            _ => false,
        };
        if !valid {
            return None;
        }
        let mut projected = d.clone();
        let mut safe = true;
        let atom = format!("projection#{param}");
        crate::ast::visit::walk_contract(&d.contract, &mut |e| safe &= !ident(e, &atom));
        visit_mut::walk_contract(&mut projected.contract, &mut |e| {
            if matches!(e,Expr::Field(base,f) if ident(base,param) && f==field) {
                *e = Expr::Identifier(atom.clone());
            }
        });
        crate::ast::visit::walk_contract(&projected.contract, &mut |e| safe &= !ident(e, param));
        if !safe {
            return None;
        }
        projected.parameters = vec![(atom.clone(), (*scalar).clone())];
        projected.body = vec![Statement::Term(Some(Expr::Identifier(atom)))];
        Some(TopLevel::Definition(projected))
    }

    fn literal_count(&self, d: &Definition) -> Option<i64> {
        let [
            Statement::Let {
                name,
                names,
                ty: Some(Type::Applied(base, args)),
                expr: Some(Expr::List(elements)),
                modifiers,
            },
            Statement::Term(Some(value)) | Statement::Tail(value),
        ] = d.body.as_slice()
        else {
            return None;
        };
        if !self.collections.contains(base.as_str())
            || !modifiers.is_empty()
            || names.len() > 1
            || args.len() != 1
            || d.parameters.iter().any(|(n, _)| n == name)
            || !elements.iter().all(|e| matches!(e, Expr::Decimal(_)))
        {
            return None;
        }
        match value {
            Expr::MethodCall(recv, op, args, _)
                if op == "Count#" && args.is_empty() && ident(recv, name) =>
            {
                i64::try_from(elements.len()).ok()
            }
            _ => None,
        }
    }
}

fn ident(e: &Expr, name: &str) -> bool {
    matches!(e,Expr::Identifier(n) if n==name)
}

fn plain(
    def: &crate::hir::program::HirTypeDef,
    source: &crate::ast::TypeDef,
    model: &BodyTypeModel<'_>,
) -> bool {
    !(source.name != def.name
        || model.overridden.contains(&def.name)
        || def.parent.is_some()
        || def.has_user_operators
        || !def.op_bindings.is_empty()
        || !def.metadata.is_empty()
        || !source.body.projections.is_empty()
        || !source.body.hold_laws.is_empty()
        || !source.ports_in.is_empty()
        || !source.ports_out.is_empty()
        || !source.body.bindings.is_empty()
        || !source.body.modes.is_empty())
}

fn scalar_field<'a>(
    source: &'a crate::ast::TypeDef,
    model: &BodyTypeModel<'_>,
) -> Option<(&'a str, &'a Type)> {
    if source.coll || !source.type_params.is_empty() || source.protocol.is_some() {
        return None;
    }
    let [field] = source.body.slots.as_slice() else {
        return None;
    };
    (field.bit_range.is_none()
        && model.resolve(&field.ty) == (ScalarModel::SignedWord { bits: 64 }))
    .then_some((field.name.as_str(), &field.ty))
}
