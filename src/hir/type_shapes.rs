//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! The HIR's answer to [`TypeShapes`].
//!
//! `analysis::coll_storage` derives a value's storage and ownership from the
//! DECLARED shape (primordial table, then the coll's sequence member). It needs
//! three things from whichever phase is asking — the type's slots, a one-level
//! nested slot lookup, and whether a name is a `coll`. This module supplies them
//! from `HirProgram::type_defs`, so a frontend pass reads the declaration
//! instead of matching type names (`n == "String"`, `n == "List"` — Golden
//! Rule 19).
//!
//! The maps are built once and owned: `TypeShapes::nested_map` hands out a
//! reference, so the adapter cannot compute lazily on a borrowed program.

use std::collections::{HashMap, HashSet};

use crate::ast::{Type, TypeDefSlot};
use crate::hir::program::{HirProgram, HirTypeDefKind};

use crate::analysis::coll_storage::TypeShapes;

/// Declared shapes of one HIR program, in the form `coll_storage` consumes.
pub struct HirShapes {
    slots: HashMap<String, Vec<TypeDefSlot>>,
    nested: HashMap<String, Vec<(String, Type)>>,
    colls: HashSet<String>,
}

impl HirShapes {
    /// Index every declared type. Enums carry no slots: their payloads are
    /// variants, not a storage shape, and `coll_storage_mode` must not read a
    /// variant as a sequence member.
    pub fn from_program(program: &HirProgram) -> Self {
        let mut slots: HashMap<String, Vec<TypeDefSlot>> = HashMap::new();
        let mut nested: HashMap<String, Vec<(String, Type)>> = HashMap::new();
        let mut colls: HashSet<String> = HashSet::new();
        for definition in &program.type_defs {
            let declared: &[crate::hir::program::HirField] = match &definition.kind {
                HirTypeDefKind::Object { fields } | HirTypeDefKind::Struct { fields } => fields,
                HirTypeDefKind::Enum { .. } => &[],
            };
            slots.insert(
                definition.name.clone(),
                declared
                    .iter()
                    .map(|field| TypeDefSlot {
                        name: field.name.clone(),
                        ty: field.ty.clone(),
                        bit_range: None,
                    })
                    .collect(),
            );
            nested.insert(
                definition.name.clone(),
                declared
                    .iter()
                    .map(|field| (field.name.clone(), field.ty.clone()))
                    .collect(),
            );
            if definition.is_coll {
                colls.insert(definition.name.clone());
            }
        }
        Self {
            slots,
            nested,
            colls,
        }
    }
}

impl TypeShapes for HirShapes {
    fn slots_of(&self, name: &str) -> Option<&[TypeDefSlot]> {
        self.slots.get(name).map(Vec::as_slice)
    }

    fn nested_map(&self) -> &HashMap<String, Vec<(String, Type)>> {
        &self.nested
    }

    fn is_coll(&self, name: &str) -> bool {
        self.colls.contains(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::coll_storage::{
        CollStorage, Ownership, coll_storage_mode, owns_heap_storage,
    };

    fn shapes() -> HirShapes {
        HirShapes {
            slots: HashMap::from([
                (
                    "List".to_string(),
                    vec![TypeDefSlot {
                        name: "inner".to_string(),
                        ty: Type::Custom("ListBuffer".to_string()),
                        bit_range: None,
                    }],
                ),
                (
                    "ListBuffer".to_string(),
                    vec![TypeDefSlot {
                        name: "data".to_string(),
                        ty: Type::Ptr(Box::new(Type::int())),
                        bit_range: None,
                    }],
                ),
            ]),
            nested: HashMap::from([
                (
                    "List".to_string(),
                    vec![("inner".to_string(), Type::Custom("ListBuffer".to_string()))],
                ),
                (
                    "ListBuffer".to_string(),
                    vec![("data".to_string(), Type::Ptr(Box::new(Type::int())))],
                ),
            ]),
            colls: HashSet::from(["List".to_string()]),
        }
    }

    #[test]
    fn the_adapter_answers_the_shape_queries_the_derivation_asks() {
        // A growable coll resolves through the nested buffer, exactly as the
        // backend's own registry does.
        let shapes = shapes();
        assert!(shapes.is_coll("List"));
        assert!(!shapes.is_coll("ListBuffer"));
        let slots = shapes.slots_of("List").expect("declared slots");
        assert_eq!(
            coll_storage_mode(slots, shapes.nested_map()),
            Some(CollStorage::HeapGrowable)
        );
        assert_eq!(
            owns_heap_storage(&Type::Generic("List".to_string(), Vec::new()), &shapes),
            Ownership::Owned
        );
    }

    #[test]
    fn an_undeclared_type_is_unknown_never_inline() {
        // The conservative direction: a name the program never declared must not
        // read as "owns nothing", because that would drop a release.
        let shapes = shapes();
        assert!(shapes.slots_of("NoSuchType").is_none());
        assert_eq!(
            owns_heap_storage(&Type::Custom("NoSuchType".to_string()), &shapes),
            Ownership::Unknown
        );
    }
}
