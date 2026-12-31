//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Preserve collection types at call and foreach boundaries.

use super::*;

// 2026-10-21: a generic callee's raw parameter is List<T>, even when inference
// has proved T=String. Codegen constructs literal arguments before specializing
// the call, so passing that raw type loses the element representation. Elaborate
// the literal to an ordinary typed value block using the SAME inference as call
// checking. This applies to every declared collection, not a known function name.
// Remove this bridge only when typed expressions carry their inferred types
// directly through lowering. The block stays at the argument's evaluation site;
// it neither hoists effects nor evaluates a literal twice.
pub(super) fn elaborate(expr: &mut Expr, ctx: &mut TypecheckContext, errors: &mut Vec<TypeError>) {
    if let Expr::MethodCall(recv, name, args, _) = expr {
        elaborate_method(recv, name, args, ctx, errors);
        return;
    }
    let Expr::Call(name, args, _) = expr else {
        return;
    };
    if !args.iter().any(|arg| matches!(arg, Expr::List(_))) {
        return;
    }
    let Some(params) = ctx.fn_type_params.get(name).cloned() else {
        return;
    };
    if params.is_empty() {
        return;
    }
    let concrete = match infer_defn_type_args(name, &params, args, ctx) {
        Ok(Some(types)) => types,
        Ok(None) => return,
        Err(error) => {
            errors.push(error);
            return;
        }
    };
    let subst: HashMap<String, Type> = params.into_iter().zip(concrete).collect();
    let declared = ctx.fn_param_types.get(name).cloned().unwrap_or_default();
    for (arg, param) in args.iter_mut().zip(declared) {
        let ty = substitute_type(&param, &subst);
        if !matches!(arg, Expr::List(_)) {
            continue;
        }
        let result =
            infer_type_only(arg, ctx).and_then(|inferred| preserve_list(arg, &ty, &inferred, ctx));
        if let Err(error) = result {
            errors.push(error);
        }
    }
}

fn elaborate_method(
    recv: &Expr,
    name: &str,
    args: &mut [Expr],
    ctx: &mut TypecheckContext,
    errors: &mut Vec<TypeError>,
) {
    let targets = args
        .iter()
        .any(empty_source)
        .then(|| method_targets(recv, name, args.len(), ctx))
        .flatten();
    for (index, arg) in args.iter_mut().enumerate() {
        if !matches!(arg, Expr::List(_)) {
            continue;
        }
        let target = targets.as_ref().and_then(|params| params.get(index));
        let result = preserve_method_argument(arg, target, ctx);
        if let Err(error) = result {
            errors.push(error);
        }
    }
}

// 2026-12-31: only a first-element chain ending in [] lacks an
// inference seed. Keep exact method checks for all other arguments.
// Retire this lookup when checked dispatch precedes elaboration.
fn empty_source(expr: &Expr) -> bool {
    let Expr::List(elems) = expr else {
        return false;
    };
    elems.first().is_none_or(empty_source)
}

fn method_targets(
    recv: &Expr,
    name: &str,
    supplied: usize,
    ctx: &mut TypecheckContext,
) -> Option<Vec<Type>> {
    let receiver = infer_type_only(recv, ctx).ok()?;
    let owner = match &receiver {
        Type::Custom(n) | Type::Applied(n, _) => n,
        _ => return None,
    };
    let member = declared_member(ctx, owner, name)?;
    let (params, offset, subst) =
        member_signature(ctx, (&receiver, owner), name, member, supplied).ok()?;
    Some(
        params[offset..]
            .iter()
            .map(|p| substitute_type(p, &subst))
            .collect(),
    )
}

pub(super) fn contextual_empty(arg: &Expr, inferred: &Type, target: &Type) -> bool {
    let Type::Applied(base, _) = inferred else {
        return false;
    };
    let mut value = arg;
    let mut ty = target;
    while let Expr::List(items) = value {
        let Some(inner) = list_element(ty, base) else {
            return false;
        };
        let Some(first) = items.first() else {
            return true;
        };
        ty = inner;
        value = first;
    }
    false
}

fn preserve_method_argument(
    arg: &mut Expr,
    target: Option<&Type>,
    ctx: &mut TypecheckContext,
) -> Result<(), TypeError> {
    let inferred = infer_type_only(arg, ctx)?;
    if let Some(target) = target
        && contextual_empty(arg, &inferred, target)
    {
        return preserve_list(arg, target, &inferred, ctx);
    }
    preserve_inferred_list(arg, &inferred, ctx)
}

pub(super) fn preserve_inferred_list(
    list: &mut Expr,
    ty: &Type,
    ctx: &mut TypecheckContext,
) -> Result<(), TypeError> {
    preserve_list(list, ty, ty, ctx)
}

// 2026-12-31 (#337): inference samples the first element. Check every
// leaf before lowering, including the first row. Only the inferred list
// constructor guarantees a single element parameter. Other collections
// retain their own literal construction rules. Retire this walk when
// inference checks every element against its contextual type directly.
fn preserve_list(
    list: &mut Expr,
    target: &Type,
    inferred: &Type,
    ctx: &mut TypecheckContext,
) -> Result<(), TypeError> {
    validate_context(list, inferred, target, ctx)?;
    preserve_literal_type(list, target.clone(), ctx);
    Ok(())
}

pub(super) fn validate_context(
    list: &Expr,
    inferred: &Type,
    target: &Type,
    ctx: &mut TypecheckContext,
) -> Result<(), TypeError> {
    let (Expr::List(elems), Type::Applied(base, _)) = (list, inferred) else {
        return Ok(());
    };
    if let Some(element) = list_element(target, base) {
        validate_elements(elems, element, base, ctx)?;
    }
    Ok(())
}

fn list_element<'a>(ty: &'a Type, base: &str) -> Option<&'a Type> {
    let Type::Applied(name, args) = ty else {
        return None;
    };
    let [element] = args.as_slice() else {
        return None;
    };
    (name == base).then_some(element)
}

fn validate_elements(
    elems: &[Expr],
    expected: &Type,
    base: &str,
    ctx: &mut TypecheckContext,
) -> Result<(), TypeError> {
    let nested = list_element(expected, base);
    for expr in elems {
        if let (Expr::List(row), Some(inner)) = (expr, nested) {
            validate_elements(row, inner, base, ctx)?;
            continue;
        }
        let found = infer_type_only(expr, ctx)?;
        if types_compatible(expected, &found, ctx)
            || (nested.is_none() && try_coerce_via_parse(expr, &found, expected, ctx))
        {
            continue;
        }
        return Err(TypeError::TypeMismatch {
            expected: expected.to_string(),
            found: found.to_string(),
            context: "inferred list element".into(),
        });
    }
    Ok(())
}

fn preserve_literal_type(arg: &mut Expr, ty: Type, ctx: &TypecheckContext) {
    let Expr::List(elems) = arg else { return };
    if !list_literal_accepted_by(&ty, elems, ctx) {
        return;
    }
    // '.' cannot occur in a source binding identifier, so this block-local
    // temporary cannot capture an author binding. Nested blocks finish their
    // initializer before binding their own result under the same internal name.
    let name = "$call.collection".to_string();
    let literal = arg.clone();
    *arg = Expr::Block(vec![
        Statement::Let {
            name: name.clone(),
            names: vec![],
            ty: Some(ty),
            expr: Some(literal),
            modifiers: vec![],
        },
        Statement::Expression(Expr::Identifier(name)),
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checked(src: &str) -> Vec<TopLevel> {
        crate::library::parse_and_check("scratch/call_literal_regression.bv", src)
            .expect("generic collection argument must check")
            .0
    }

    fn literal_types(items: &[TopLevel], function: &str) -> Vec<Type> {
        let mut types = vec![];
        for item in items {
            let (name, body) = match item {
                TopLevel::Definition(defn) => (&defn.name, &defn.body),
                TopLevel::Transaction(txn) => (&txn.name, &txn.body),
                _ => continue,
            };
            if name != function {
                continue;
            }
            crate::ast::visit::walk_stmts(body, &mut |expr| {
                let Expr::Block(stmts) = expr else { return };
                if let Some(Statement::Let {
                    ty: Some(ty),
                    expr: Some(Expr::List(_)),
                    ..
                }) = stmts.first()
                {
                    types.push(ty.clone());
                }
            });
        }
        types
    }

    #[test]
    fn operator_generated_call_preserves_string_literal_type() {
        let items = checked(
            r#"
import "std/collections.bv";
import "std/iterator.bv";
defn append_text(values: List<String>, text: String) -> List<String> {
    term values + [text];
};
defn append_empty(values: List<String>) -> List<String> {
    term values + [""];
};
"#,
        );
        assert_eq!(
            literal_types(&items, "append_text"),
            vec![Type::Applied("List".into(), vec![Type::string()])]
        );
        assert_eq!(
            literal_types(&items, "append_empty"),
            vec![Type::Applied("List".into(), vec![Type::string()])]
        );
    }

    #[test]
    fn direct_generic_call_infers_first_argument_literal() {
        let items = checked(
            r#"
import "std/collections.bv";
defn identity<T>(values: List<T>) -> List<T> { term values; };
defn strings() -> List<String> { term identity(["hello", ""]); };
defn integers() -> List<Int> { term identity([11, 22]); };
"#,
        );
        assert_eq!(
            literal_types(&items, "strings"),
            vec![Type::Applied("List".into(), vec![Type::string()])]
        );
        assert_eq!(
            literal_types(&items, "integers"),
            vec![Type::Applied("List".into(), vec![Type::int()])]
        );
    }

    #[test]
    fn nested_generic_literal_call_keeps_both_concrete_types() {
        let items = checked(
            r#"
import "std/collections.bv";
defn identity<T>(values: List<T>) -> List<T> { term values; };
defn nested() -> List<List<String>> {
    term identity([identity(["hello"])]);
};
"#,
        );
        let types = literal_types(&items, "nested");
        let strings = Type::Applied("List".into(), vec![Type::string()]);
        assert!(
            types.contains(&strings),
            "inner argument must remain typed: {types:?}"
        );
        assert!(
            types.contains(&Type::Applied("List".into(), vec![strings])),
            "outer argument must retain its nested element type: {types:?}"
        );
    }

    #[test]
    fn empty_tuple_accumulators_keep_declared_return_context() {
        let items = checked(
            r#"
import "std/collections.bv";
import "std/iterator.bv";
txn enumerate_again<T>(values: List<T>)
    [values.Count#() > 0][term.Count#() >= 0] -> List<(Int, T)>
{
    term iter_enumerate_loop(values, [], 0);
};
"#,
        );
        let type_param = Type::Custom("T".into());
        let enumerated = Type::Applied(
            "List".into(),
            vec![Type::Tuple(vec![Type::int(), type_param.clone()])],
        );
        assert_eq!(
            literal_types(&items, "iter_enumerate"),
            vec![enumerated.clone()]
        );
        assert_eq!(literal_types(&items, "enumerate_again"), vec![enumerated]);
        let zipped = Type::Applied(
            "List".into(),
            vec![Type::Tuple(vec![type_param, Type::Custom("U".into())])],
        );
        assert_eq!(literal_types(&items, "iter_zip"), vec![zipped]);
    }
}
