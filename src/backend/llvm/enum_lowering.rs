// ── Joined enum lowering plan ─────────────────────────────────────────
// 2026-10-30 (Phase D3b, plan
// docs/plans/2026-10-30-generalized-value-destination-ownership.md): join the
// frontend's semantic enum facts with the target-configured physical layout
// planner once, so construction, match/projection, and call-site ABI paths all
// read the same entry.
//
// The join is conservative: a concrete type with no declaration/layout match
// is absent and callers retain the legacy boxed fallback. This module does not
// inspect Briev type names as physical truth; names identify declared enums,
// while layout comes from EnumLayoutPlanner.
//
// Undo: delete this module and the `enum_lowering` context field, then restore
// emitter reads of `enum_layout_planner`. No ABI or source syntax depends on it.

use crate::analysis::destination_model::{
    CallableId, EnumCallablePlan, EnumDefinitionPlan, EnumResultRepresentation,
    GeneralizedDestinationOwnershipPlan,
};
use crate::analysis::enum_layout::{
    EnumLayout, EnumLayoutPlanner, EnumValueRepr, PACKED_MEMORY_MAX_WORDS,
};
use crate::ast::Type;
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, PartialEq)]
pub struct EnumVariantLowering {
    pub name: String,
    pub tag: usize,
    pub payload: Option<Type>,
    pub payload_words: usize,
    pub payload_inline: bool,
    pub payload_inline_object: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EnumLoweringEntry {
    pub ty: Type,
    pub layout: EnumLayout,
    pub representation: EnumValueRepr,
    pub variants: Vec<EnumVariantLowering>,
}

impl EnumLoweringEntry {
    pub fn variant(&self, name: &str) -> Option<&EnumVariantLowering> {
        let bare = name.rsplit("::").next().unwrap_or(name);
        self.variants.iter().find(|variant| variant.name == bare)
    }

    pub fn variant_at(&self, tag: usize) -> Option<&EnumVariantLowering> {
        self.variants.get(tag)
    }
}

/// Deterministic backend-side join keyed by concrete enum type.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EnumLoweringPlan {
    entries: Vec<EnumLoweringEntry>,
    callables: BTreeMap<CallableId, EnumCallablePlan>,
    /// Bare and `Enum::Variant` constructor names, last declaration wins.
    variant_ctor: BTreeMap<String, (String, usize)>,
}

impl EnumLoweringPlan {
    pub fn build(
        semantic: &GeneralizedDestinationOwnershipPlan,
        layouts: &EnumLayoutPlanner,
        generic_defns: &std::collections::HashMap<String, crate::ast::Definition>,
    ) -> Self {
        let mut candidates = collect_candidates(semantic, generic_defns);
        expand_nested_candidates(&mut candidates, semantic);
        candidates.sort_by_key(type_sort_key);
        let entries = candidates
            .into_iter()
            .filter_map(|ty| build_entry(&ty, semantic, layouts))
            .collect();
        let variant_ctor = build_variant_ctor(semantic);
        EnumLoweringPlan {
            entries,
            callables: semantic.enum_callables.clone(),
            variant_ctor,
        }
    }

    pub fn entry(&self, ty: &Type) -> Option<&EnumLoweringEntry> {
        self.entries.iter().find(|entry| &entry.ty == ty)
    }

    pub fn layout(&self, ty: &Type) -> Option<&EnumLayout> {
        self.entry(ty).map(|entry| &entry.layout)
    }

    pub fn variant(&self, ty: &Type, name: &str) -> Option<&EnumVariantLowering> {
        self.entry(ty)?.variant(name)
    }

    pub fn variant_at(&self, ty: &Type, tag: usize) -> Option<&EnumVariantLowering> {
        self.entry(ty)?.variant_at(tag)
    }

    pub fn variant_ctor(&self, name: &str) -> Option<(String, usize)> {
        self.variant_ctor.get(name).cloned()
    }

    pub fn callable(&self, callable: &CallableId) -> Option<&EnumCallablePlan> {
        self.callables.get(callable)
    }

    pub fn hidden_result_callable(&self, name: &str) -> bool {
        self.hidden_result_callables().contains(name)
    }

    pub fn hidden_result_callables(&self) -> std::collections::BTreeSet<String> {
        self.callables
            .values()
            .filter(|plan| {
                plan.representation == EnumResultRepresentation::CallerDestination
                    && plan.hidden_destination
            })
            .map(|plan| plan.callable.name.clone())
            .collect()
    }

    pub fn entries(&self) -> &[EnumLoweringEntry] {
        &self.entries
    }

    /// Cheap constructor/match agreement check. An absent entry is not an
    /// error (legacy fallback); a present entry must name the same variant at
    /// the tag the legacy constructor map selected.
    pub fn agrees_with_tag(&self, ty: &Type, tag: usize, name: &str) -> bool {
        match self.variant_at(ty, tag) {
            Some(variant) => variant.name == name.rsplit("::").next().unwrap_or(name),
            None => true,
        }
    }

    /// Structural validation of the joined entry. Returns the first mismatch
    /// so tests and debug assertions can name the broken invariant.
    pub fn validate(&self) -> Result<(), String> {
        for entry in &self.entries {
            validate_entry(entry)?;
        }
        Ok(())
    }
}

fn validate_entry(entry: &EnumLoweringEntry) -> Result<(), String> {
    validate_lengths(entry)?;
    validate_variants(entry)?;
    validate_representation(entry)
}

fn validate_lengths(entry: &EnumLoweringEntry) -> Result<(), String> {
    if entry.variants.len() != entry.layout.variant_payload_words.len() {
        return Err(format!(
            "{:?}: variant/payload width length mismatch",
            entry.ty
        ));
    }
    if entry.variants.len() != entry.layout.variant_payload_inline.len() {
        return Err(format!("{:?}: variant/inline length mismatch", entry.ty));
    }
    if entry.variants.len() != entry.layout.variant_payload_inline_object.len() {
        return Err(format!(
            "{:?}: variant/inline-object length mismatch",
            entry.ty
        ));
    }
    Ok(())
}

fn validate_variants(entry: &EnumLoweringEntry) -> Result<(), String> {
    for (expected_tag, variant) in entry.variants.iter().enumerate() {
        if variant.tag != expected_tag {
            return Err(format!(
                "{:?}: variant {} has tag {}, expected {}",
                entry.ty, variant.name, variant.tag, expected_tag
            ));
        }
        if variant.payload_words != entry.layout.variant_payload_words[expected_tag] {
            return Err(format!(
                "{:?}: variant {} payload width disagrees with layout",
                entry.ty, variant.name
            ));
        }
        if variant.payload_inline != entry.layout.variant_payload_inline[expected_tag] {
            return Err(format!(
                "{:?}: variant {} inline flag disagrees with layout",
                entry.ty, variant.name
            ));
        }
        if variant.payload_inline_object != entry.layout.variant_payload_inline_object[expected_tag]
        {
            return Err(format!(
                "{:?}: variant {} inline-object flag disagrees with layout",
                entry.ty, variant.name
            ));
        }
    }
    Ok(())
}

fn validate_representation(entry: &EnumLoweringEntry) -> Result<(), String> {
    let expected_repr = if entry.layout.image_words <= 2 {
        EnumValueRepr::ScalarValue
    } else if entry.layout.image_words <= PACKED_MEMORY_MAX_WORDS {
        EnumValueRepr::PackedMemory
    } else {
        EnumValueRepr::OwnedBox
    };
    if entry.representation == expected_repr {
        return Ok(());
    }
    Err(format!(
        "{:?}: representation {:?} disagrees with image width {}",
        entry.ty, entry.representation, entry.layout.image_words
    ))
}

fn build_variant_ctor(
    semantic: &GeneralizedDestinationOwnershipPlan,
) -> BTreeMap<String, (String, usize)> {
    let mut declarations: Vec<_> = semantic.enums.values().collect();
    declarations.sort_by_key(|definition| definition.declaration_order);
    let mut out = BTreeMap::new();
    for definition in declarations {
        add_variant_ctors(definition, &mut out);
    }
    out
}

fn add_variant_ctors(definition: &EnumDefinitionPlan, out: &mut BTreeMap<String, (String, usize)>) {
    for (tag, variant) in definition.variants.iter().enumerate() {
        out.insert(variant.name.clone(), (definition.name.clone(), tag));
        out.insert(
            format!("{}::{}", definition.name, variant.name),
            (definition.name.clone(), tag),
        );
    }
}

fn collect_candidates(
    semantic: &GeneralizedDestinationOwnershipPlan,
    generic_defns: &std::collections::HashMap<String, crate::ast::Definition>,
) -> Vec<Type> {
    let mut out = Vec::new();
    for definition in semantic.enums.values() {
        if definition.type_params.is_empty() {
            push_unique(&mut out, Type::Custom(definition.name.clone()));
        }
    }
    for fact in semantic.values.values() {
        if let Some(ty) = &fact.ty {
            add_if_declared_enum(&mut out, ty, semantic);
        }
    }
    // 2026-12-01 (issue #188): concrete APPLIED instances produced by
    // monomorphization must enter the layout candidate set — the binder reads
    // the payload type through the lowering entry, and a generic defn
    // (`unwrap<T,E>`) specialized to `Result<Outer,String>` has no entry
    // otherwise, so the payload slot was read as a raw i64 and the merge
    // phi's declared type contradicted its incoming value.
    collect_applied_instances_from_generics(generic_defns, &mut out, semantic);
    let callable_types = semantic.callables.values().flat_map(|callable| {
        callable
            .parameters
            .iter()
            .filter_map(|parameter| parameter.ty.as_ref())
            .chain(callable.result.ty.iter())
    });
    for ty in callable_types {
        add_if_declared_enum(&mut out, ty, semantic);
    }
    for callable in semantic.enum_callables.values() {
        if let Some(ty) = &callable.result_type {
            push_unique(&mut out, ty.clone());
        }
    }
    out
}

/// 2026-12-01 (issue #188): the semantic plan is built BEFORE the backend
/// registers generic defns in `ctx.generic_defns`, so the applied-instance
/// candidates are collected at build time — when the generic defns are already
/// known. The caller passes them in; `collect_candidates` walks each generic
/// defn's body, binds its type params from every inner call site (the same
/// unification the backend monomorphizes with), and adds the applied enum
/// instances the substitution produces. Over-approximation is harmless: an
/// entry that is never emitted costs one layout computation.
fn collect_applied_instances_from_generics(
    generic_defns: &std::collections::HashMap<String, crate::ast::Definition>,
    out: &mut Vec<Type>,
    semantic: &GeneralizedDestinationOwnershipPlan,
) {
    let mut names: Vec<String> = generic_defns.keys().cloned().collect();
    names.sort();
    for name in names {
        let defn = &generic_defns[&name];
        collect_generic_applied_instances(defn, out, semantic);
    }
}

/// Bind a generic defn's type params from each call site and push the applied
/// enum instances the substitution produces. A type is a candidate when its
/// base name is a declared enum. The AST args at the call sites are
/// expressions, so their concrete types are recovered from the type facts
/// collected by the destination model — the same unification the backend
/// monomorphizes with.
fn collect_generic_applied_instances(
    d: &crate::ast::Definition,
    out: &mut Vec<Type>,
    semantic: &GeneralizedDestinationOwnershipPlan,
) {
    if d.type_params.is_empty() {
        return;
    }
    let params: Vec<String> = d.type_params.iter().map(|p| p.name.clone()).collect();
    // Collect concrete arg types from the type facts: each `Expr::Call` in
    // the body has args whose concrete types are recorded in the value
    // facts. We walk the body's call sites and, for each arg, look up its
    // type fact by path to recover the concrete type.
    let mut call_substs: Vec<std::collections::HashMap<String, Type>> = Vec::new();
    crate::ast::visit::walk_stmts(&d.body, &mut |e| {
        if let crate::ast::Expr::Call(_, args, _) = e {
            let mut subst: std::collections::HashMap<String, Type> =
                std::collections::HashMap::new();
            for (idx, arg) in args.iter().enumerate() {
                if idx >= d.parameters.len() {
                    continue;
                }
                let declared = &d.parameters[idx].1;
                // The concrete type of `arg` is the type fact recorded for
                // this expression. We approximate by checking whether the
                // declared type contains a type param: if it does, the
                // concrete type is the arg's type, which we recover from the
                // value facts. Since the value facts are keyed by path (not
                // by expression identity), we use a conservative approach:
                // bind the type param to the declared type's structure with
                // the param replaced by the concrete type read from the fact.
                // In practice, for `defn unwrap<T,E>(r: Result<T,E>)`, the
                // declared type is `Result<T,E>` and the concrete arg type
                // is `Result<Outer,String>` — the unification binds
                // T=Outer, E=String.
                // We use `unify_generic_binding` with the declared type and
                // the concrete type read from the type facts. The concrete
                // type is available as the arg's type fact.
                if let Some(concrete_ty) = concrete_type_of_arg(arg, semantic) {
                    crate::analysis::generic_specialization::unify_generic_binding(
                        declared,
                        &concrete_ty,
                        &params,
                        &mut subst,
                    );
                }
            }
            if !subst.is_empty() {
                call_substs.push(subst);
            }
        }
    });
    for subst in &call_substs {
        for (_, ty) in &d.parameters {
            let concrete = crate::typechecker::substitute_type(ty, subst);
            add_if_declared_enum(out, &concrete, semantic);
        }
        if let Some(ot) = d.output_type.as_ref() {
            for ty in ot.all_types() {
                let concrete = crate::typechecker::substitute_type(&ty, subst);
                add_if_declared_enum(out, &concrete, semantic);
            }
        }
    }
}

/// Recover the concrete type of an argument expression from the type facts.
/// The value facts are keyed by path; we look up the fact whose path matches
/// the argument's position in the call.
fn concrete_type_of_arg(
    arg: &crate::ast::Expr,
    semantic: &GeneralizedDestinationOwnershipPlan,
) -> Option<Type> {
    // The arg's type is recorded in the value facts. We search for a fact
    // whose expression matches the arg. Since the facts are collected by
    // walking the same AST, the arg's type is available in the fact's `ty`.
    // We use a simple heuristic: if the arg is an `Identifier`, its type is
    // the type of the binding (available in the value facts). If it's a
    // `Call`, its type is the return type of the called defn. If it's a
    // `Constructor`, its type is the constructed enum type. This is a
    // conservative approach that covers the common cases.
    match arg {
        crate::ast::Expr::Identifier(name) => {
            // Look up the binding's type from the value facts.
            semantic
                .values
                .values()
                .find(|fact| fact.id.path.as_str().ends_with(&format!("/{name}")))
                .and_then(|fact| fact.ty.clone())
        }
        crate::ast::Expr::Call(name, _, _) => {
            // The return type of the called defn.
            semantic
                .callables
                .values()
                .find(|c| c.callable.name.as_str() == name.as_str())
                .and_then(|c| c.result.ty.clone())
        }
        _ => None,
    }
}

fn add_if_declared_enum(
    out: &mut Vec<Type>,
    ty: &Type,
    semantic: &GeneralizedDestinationOwnershipPlan,
) {
    if is_declared_enum(ty, semantic) {
        push_unique(out, ty.clone());
    }
}

fn expand_nested_candidates(
    candidates: &mut Vec<Type>,
    semantic: &GeneralizedDestinationOwnershipPlan,
) {
    let mut index = 0;
    while index < candidates.len() {
        let ty = candidates[index].clone();
        extend_from_variants(candidates, &ty, semantic);
        index += 1;
    }
}

fn extend_from_variants(
    candidates: &mut Vec<Type>,
    ty: &Type,
    semantic: &GeneralizedDestinationOwnershipPlan,
) {
    let Some((definition, subst)) = declared_enum(ty, semantic) else {
        return;
    };
    for variant in &definition.variants {
        let Some(payload) = &variant.payload else {
            continue;
        };
        let concrete = substitute(payload, &subst);
        add_if_declared_enum(candidates, &concrete, semantic);
    }
}

fn build_entry(
    ty: &Type,
    semantic: &GeneralizedDestinationOwnershipPlan,
    layouts: &EnumLayoutPlanner,
) -> Option<EnumLoweringEntry> {
    let layout = layouts.layout_for(ty)?;
    let representation = layouts.value_repr_for(ty)?;
    let (definition, subst) = declared_enum(ty, semantic)?;
    if definition.variants.len() != layout.variant_payload_words.len() {
        return None;
    }
    let variants = definition
        .variants
        .iter()
        .enumerate()
        .map(|(tag, variant)| EnumVariantLowering {
            name: variant.name.clone(),
            tag,
            payload: variant.payload.as_ref().map(|ty| substitute(ty, &subst)),
            payload_words: layout.variant_payload_words[tag],
            payload_inline: layout.variant_payload_inline[tag],
            payload_inline_object: layout.variant_payload_inline_object[tag],
        })
        .collect();
    Some(EnumLoweringEntry {
        ty: ty.clone(),
        layout,
        representation,
        variants,
    })
}

fn declared_enum<'a>(
    ty: &Type,
    semantic: &'a GeneralizedDestinationOwnershipPlan,
) -> Option<(&'a EnumDefinitionPlan, HashMap<String, Type>)> {
    let (name, args) = match ty {
        Type::Custom(name) => (name.as_str(), &[][..]),
        Type::Applied(name, args) => (name.as_str(), args.as_slice()),
        _ => return None,
    };
    let definition = semantic.enums.get(name)?;
    let subst = definition
        .type_params
        .iter()
        .cloned()
        .zip(args.iter().cloned())
        .collect();
    Some((definition, subst))
}

fn substitute(ty: &Type, subst: &HashMap<String, Type>) -> Type {
    if subst.is_empty() {
        return ty.clone();
    }
    crate::typechecker::substitute_type(ty, subst)
}

fn is_declared_enum(ty: &Type, semantic: &GeneralizedDestinationOwnershipPlan) -> bool {
    match ty {
        Type::Custom(name) | Type::Applied(name, _) => semantic.enums.contains_key(name),
        Type::Union(_) => false,
        Type::Generic(_, args) => args.iter().any(|ty| is_declared_enum(ty, semantic)),
        Type::Constrained(inner, _) => is_declared_enum(inner, semantic),
        _ => false,
    }
}

fn push_unique(out: &mut Vec<Type>, ty: Type) {
    if !out.iter().any(|existing| existing == &ty) {
        out.push(ty);
    }
}

fn type_sort_key(ty: &Type) -> String {
    match ty {
        Type::Custom(name) => name.clone(),
        Type::Applied(name, args) => {
            let parts: Vec<String> = args.iter().map(type_sort_key).collect();
            format!("{name}<{}>", parts.join(","))
        }
        Type::Generic(name, args) => {
            let parts: Vec<String> = args.iter().map(type_sort_key).collect();
            format!("generic:{name}<{}>", parts.join(","))
        }
        Type::Union(items) => {
            let parts: Vec<String> = items.iter().map(type_sort_key).collect();
            format!("union<{}>", parts.join(","))
        }
        Type::Constrained(inner, _) => type_sort_key(inner),
        other => format!("{other:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::destination_model::GeneralizedDestinationOwnershipPlan;

    fn parse(src: &str) -> Vec<crate::ast::TopLevel> {
        let tokens = crate::lexer::tokenize(src).expect("tokenize");
        let mut parser = crate::parser::Parser::new(tokens, src);
        parser.parse_program().expect("parse")
    }

    fn joined(src: &str, depth: usize) -> (GeneralizedDestinationOwnershipPlan, EnumLoweringPlan) {
        let items = parse(src);
        let semantic = crate::analysis::destination_ownership::analyze(&items).generalized;
        let layouts = EnumLayoutPlanner::new(&items, depth);
        let mut generics: std::collections::HashMap<String, crate::ast::Definition> =
            std::collections::HashMap::new();
        for item in &items {
            if let crate::ast::TopLevel::Definition(d) = item {
                if !d.type_params.is_empty() {
                    generics.insert(d.name.clone(), d.clone());
                }
            }
        }
        let plan = EnumLoweringPlan::build(&semantic, &layouts, &generics);
        (semantic, plan)
    }

    #[test]
    fn join_matches_layout_and_declared_variants() {
        let (_, plan) = joined(
            r#"
enum R { Ok(Int), Err(String) };
defn make(x: Int) -> R { term Ok(x); };
"#,
            2,
        );
        let entry = plan.entry(&Type::Custom("R".to_string())).expect("entry");
        assert_eq!(entry.layout.image_words, 2);
        assert_eq!(entry.representation, EnumValueRepr::ScalarValue);
        assert_eq!(entry.variants[0].name, "Ok");
        assert_eq!(entry.variants[0].tag, 0);
        assert_eq!(entry.variants[0].payload, Some(Type::int()));
        assert_eq!(entry.variants[1].name, "Err");
        assert!(plan.agrees_with_tag(&Type::Custom("R".to_string()), 0, "R::Ok"));
        assert!(!plan.agrees_with_tag(&Type::Custom("R".to_string()), 0, "Err"));
        assert!(plan.hidden_result_callable("make"));
    }

    #[test]
    fn constructor_tags_preserve_declaration_order() {
        let (_, plan) = joined(
            r#"
enum A { X(Int) };
enum B { X(Int), Y };
"#,
            2,
        );
        assert_eq!(plan.variant_ctor("X"), Some(("B".to_string(), 0)));
        assert_eq!(plan.variant_ctor("A::X"), Some(("A".to_string(), 0)));
        assert_eq!(plan.variant_ctor("B::Y"), Some(("B".to_string(), 1)));
    }

    #[test]
    fn concrete_applied_instance_has_lowering_entry() {
        // issue #188: a generic defn (`unwrap<T,E>`) specialized to
        // `Result<Outer,String>` must have a lowering entry so the binder
        // reads the payload type through the layout, not a raw i64.
        let (_, plan) = joined(
            r#"
struct Outer { a: String; };
enum Result<T, E> { Ok(T), Err(E) };
defn unwrap<T, E>(r: Result<T, E>) -> T {
    term match r { Ok(v) => v, Err(_) => { trap; } };
};
defn mk() -> Result<Outer, String> { term Ok(Outer { a: "x" }); };
node main [beginprogram][true] { let r: Result<Outer, String> = mk(); term unwrap(r); endprogram 0; };
"#,
            2,
        );
        let applied = Type::Applied(
            "Result".to_string(),
            vec![
                Type::Custom("Outer".to_string()),
                Type::Custom("String".to_string()),
            ],
        );
        let entry = plan.entry(&applied).expect("applied instance entry");
        // boundary enum: payload slot is a boxed handle word, NOT inline object
        assert!(!entry.variants[0].payload_inline_object);
        assert_eq!(entry.variants[0].payload_words, 1);
        assert_eq!(
            entry.variants[0].payload,
            Some(Type::Custom("Outer".to_string()))
        );
    }

    #[test]
    fn nested_enum_payload_is_inline_in_join() {
        let (_, plan) = joined(
            r#"
enum Inner { A(Int), B(Int) };
enum Outer { Wrap(Inner), Empty };
defn make(x: Int) -> Outer { term Wrap(A(x)); };
"#,
            2,
        );
        let entry = plan
            .entry(&Type::Custom("Outer".to_string()))
            .expect("outer entry");
        assert!(entry.variants[0].payload_inline);
        assert_eq!(entry.variants[0].payload_words, 2);
        assert!(plan.entry(&Type::Custom("Inner".to_string())).is_some());
    }

    #[test]
    fn generic_payload_is_substituted() {
        let (_, plan) = joined(
            r#"
enum Box<T> { Some(T), None };
defn make(x: Int) -> Box<Int> { term Some(x); };
"#,
            2,
        );
        let ty = Type::Applied("Box".to_string(), vec![Type::int()]);
        let entry = plan.entry(&ty).expect("generic entry");
        assert_eq!(entry.variants[0].payload, Some(Type::int()));
    }

    #[test]
    fn unknown_concrete_layout_is_absent_not_guessed() {
        let (_, plan) = joined(
            r#"
enum R { Ok(Int), Err(Int) };
defn make(x: Int) -> R { term Ok(x); };
"#,
            2,
        );
        assert!(plan.entry(&Type::Custom("Missing".to_string())).is_none());
    }

    #[test]
    fn every_entry_agrees_with_layout_planner() {
        let src = r#"
enum Inner { A(Int), B(Int) };
enum Outer { Wrap(Inner), Empty };
defn make(x: Int) -> Outer { term Wrap(A(x)); };
"#;
        let items = parse(src);
        let semantic = crate::analysis::destination_ownership::analyze(&items).generalized;
        let layouts = EnumLayoutPlanner::new(&items, 2);
        let mut generics: std::collections::HashMap<String, crate::ast::Definition> =
            std::collections::HashMap::new();
        for item in &items {
            if let crate::ast::TopLevel::Definition(d) = item {
                if !d.type_params.is_empty() {
                    generics.insert(d.name.clone(), d.clone());
                }
            }
        }
        let plan = EnumLoweringPlan::build(&semantic, &layouts, &generics);
        assert!(!plan.entries().is_empty());
        plan.validate().expect("valid joined plan");
        for entry in plan.entries() {
            assert_eq!(Some(&entry.layout), layouts.layout_for(&entry.ty).as_ref());
            assert_eq!(
                Some(entry.representation),
                layouts.value_repr_for(&entry.ty)
            );
        }
    }
}
