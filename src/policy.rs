//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Opt-in project requirements for a synchronous whole-program check.
//! Only the existing call-precondition and explicit check gate is supported.
//! Source requirements follow declaration and resolved module identities.

use crate::ast::TopLevel;
use crate::dbriev::v2::{DataEntry, DataField, DataValue, parse_document_quoted};
use crate::errors::TypeError;
use crate::type_universe::TypeUniverse;
use std::collections::BTreeSet;

/// All accepted policies currently accumulate the same mandatory check.
/// Keep names case-sensitive, including when resolving forward references.
#[derive(Debug)]
pub struct PolicyRegistry {
    names: BTreeSet<String>,
    defaults: BTreeSet<String>,
}

impl PolicyRegistry {
    /// Read a self-contained DBV registry with built-in row schemas.
    /// No implicit filesystem lookup, imports or user-defined schema changes.
    pub fn parse(source: &str) -> Result<Self, String> {
        let doc = parse_document_quoted(source)?;
        if !doc.imports.is_empty() || !doc.schemas.is_empty() {
            return Err("Supply Policy, Setting and Default groups directly without imports or schema declarations.".into());
        }
        let mut names = BTreeSet::new();
        let mut settings = BTreeSet::new();
        let mut defaults = BTreeSet::new();
        for group in doc.data_groups {
            let kind = group.schema_name.as_deref().unwrap_or_default();
            if !matches!(kind, "Policy" | "Setting" | "Default") {
                return Err(format!(
                    "Unknown group '{kind}'. Use Policy, Setting or Default."
                ));
            }
            read_group(
                kind,
                group.entries,
                &mut names,
                &mut settings,
                &mut defaults,
            )?;
        }
        if let Some(name) = settings
            .union(&defaults)
            .find(|name| !names.contains(*name))
        {
            return Err(format!(
                "Unknown policy '{name}'. Declare it in the Policy group."
            ));
        }
        if let Some(name) = names.difference(&settings).next() {
            return Err(format!(
                "Policy '{name}' has no setting. Add its contract_gate requirement."
            ));
        }
        Ok(Self { names, defaults })
    }

    /// Check resolved items under the union of defaults and explicit selections.
    /// With no requirements, keep the caller's existing contract gate unchanged.
    pub fn check_program(
        &self,
        items: &mut [TopLevel],
        universe: &TypeUniverse,
        selected: &[&str],
    ) -> Result<(), Vec<TypeError>> {
        if let Some(name) = selected.iter().find(|name| !self.names.contains(**name)) {
            return Err(vec![TypeError::InvalidOperation {
                operation: format!(
                    "Unknown policy '{name}'. Select a declared policy using its exact spelling."
                ),
                type_name: "policy".into(),
            }]);
        }
        if selected.is_empty() && self.defaults.is_empty() {
            return crate::typechecker::check_program(items, universe);
        }
        crate::config_tuning::with_strict_contract_gate(|| {
            crate::typechecker::check_program(items, universe)
        })
    }
}

fn string_fields(row: &DataEntry) -> Result<Vec<&str>, String> {
    if row.schema_name.is_some() {
        return Err("Remove the nested schema and use positional policy fields.".into());
    }
    row.fields
        .iter()
        .map(|field| match field {
            DataField::Positional(DataValue::String(value)) => Ok(value.as_str()),
            _ => Err("Use positional string values in the policy registry.".into()),
        })
        .collect()
}

fn register(names: &mut BTreeSet<String>, name: &str) -> Result<(), String> {
    if !crate::parser::policies::valid_name(name) {
        return Err(format!(
            "Invalid policy '{name}'. Use snake_case or camelCase."
        ));
    }
    if !names.insert(name.to_owned()) {
        return Err(format!("Duplicate policy '{name}'. Keep one declaration."));
    }
    Ok(())
}

fn read_group(
    kind: &str,
    entries: Vec<DataEntry>,
    names: &mut BTreeSet<String>,
    settings: &mut BTreeSet<String>,
    defaults: &mut BTreeSet<String>,
) -> Result<(), String> {
    for row in entries {
        let fields = string_fields(&row)?;
        match (kind, row.key.as_deref(), fields.as_slice()) {
            ("Policy", Some(name), ["declaration", "accumulate"]) => register(names, name)?,
            ("Setting", None, [name, "verification", "contract_gate", "deny"]) => {
                settings.insert((*name).to_owned());
            }
            ("Default", None, [name]) => {
                defaults.insert((*name).to_owned());
            }
            _ => {
                return Err(format!(
                    "Unsupported {kind} row {fields:?}. Use 'name: declaration; accumulate;', '> name; verification; contract_gate; deny;' or '> name;' for a default."
                ));
            }
        }
    }
    Ok(())
}

impl PolicyRegistry {
    pub(crate) fn load(config: Option<&str>) -> Result<Option<Self>, String> {
        use std::path::Path;
        let dir = crate::config_resolver::ConfigResolver::resolve_config_dir(config.map(Path::new));
        let path = if dir == Path::new("__baked__") {
            Path::new("config").join("policies.dbv")
        } else {
            dir.join("policies.dbv")
        };
        match std::fs::read_to_string(&path) {
            Ok(source) => Self::parse(&source)
                .map(Some)
                .map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!(
                "Cannot read {}: {e}. Check the registry path and permissions.",
                path.display()
            )),
        }
    }

    pub(crate) fn parse_unit(
        &self,
        parser: &mut crate::parser::Parser<'_>,
    ) -> Result<(Vec<TopLevel>, bool), String> {
        let mut prefixes = crate::parser::policies::Prefixes::default();
        let items = parser
            .program_items(Some(&mut prefixes))
            .map_err(|e| e.to_string())?;
        for name in prefixes
            .headers
            .iter()
            .chain(prefixes.locals.iter().map(|(_, name)| name))
        {
            if !self.names.contains(name) {
                return Err(format!(
                    "Unknown policy '{name}'. Declare it in policies.dbv or correct its spelling."
                ));
            }
        }
        Ok((
            items,
            !prefixes.headers.is_empty() || !self.defaults.is_empty(),
        ))
    }
}

/// Accumulate mandatory checks by module instance. A diamond can gain a
/// stricter incoming path after the first copy has already been spliced.
#[derive(Default)]
pub(crate) struct Inheritance {
    pub strict: BTreeSet<u32>,
    pub edges: std::collections::BTreeMap<u32, BTreeSet<u32>>,
}

impl Inheritance {
    pub fn apply(mut self, items: &mut [TopLevel], origins: &[Option<u32>]) {
        let mut pending: Vec<_> = self.strict.iter().copied().collect();
        while let Some(parent) = pending.pop() {
            if let Some(children) = self.edges.remove(&parent) {
                pending.extend(
                    children
                        .into_iter()
                        .filter(|child| self.strict.insert(*child)),
                );
            }
        }
        for (item, origin) in items.iter_mut().zip(origins) {
            if origin.is_some_and(|id| self.strict.contains(&id)) {
                visit_requirements(item, require);
            }
        }
    }
}

// Verification metadata must not become a scheduling or layout request.
// Retire this temporary carrier once all checking runs on semantic HIR.
pub(crate) fn finish_checks(items: &mut [TopLevel]) {
    for item in items {
        visit_requirements(item, |annotations| {
            annotations.retain(|a| a.name != crate::parser::policies::CONTRACT_REQUIREMENT)
        });
    }
}

fn visit_requirements(item: &mut TopLevel, visit: fn(&mut Vec<crate::ast::Annotation>)) {
    match item {
        TopLevel::Export(e) => visit_requirements(&mut e.inner, visit),
        TopLevel::TypeDef(t) => t
            .body
            .members
            .iter_mut()
            .for_each(|member| visit_requirements(member, visit)),
        TopLevel::Cell(c) => {
            for d in &mut c.definitions {
                visit(&mut d.modifiers);
            }
            for t in &mut c.transactions {
                visit(&mut t.modifiers);
            }
        }
        TopLevel::Trait(t) => t.functions.iter_mut().for_each(|d| visit(&mut d.modifiers)),
        TopLevel::TypeDefOperator(d) => visit(&mut d.modifiers),
        _ => {
            if let Some(modifiers) = crate::parser::policies::modifiers(item) {
                visit(modifiers)
            }
        }
    }
}

// 2026-12-31: a local requirement covers the same cell members as
// inheritance. Reject an empty scope until a non-callable consumer exists.
pub(crate) fn require_local(item: &mut TopLevel) -> bool {
    match item {
        TopLevel::TypeDef(t)
            if t.body.members.iter().any(|m| {
                matches!(
                    m,
                    TopLevel::Definition(_)
                        | TopLevel::Transaction(_)
                        | TopLevel::TypeDefOperator(_)
                )
            }) =>
        {
            visit_requirements(item, require);
            true
        }
        TopLevel::Cell(c) if !c.definitions.is_empty() || !c.transactions.is_empty() => {
            visit_requirements(item, require);
            true
        }
        _ => modifiers_for_local(item),
    }
}

fn modifiers_for_local(item: &mut TopLevel) -> bool {
    let Some(target) = crate::parser::policies::modifiers(item) else {
        return false;
    };
    require(target);
    true
}

fn require(modifiers: &mut Vec<crate::ast::Annotation>) {
    // 2026-12-31: a local policy and an inherited policy can select the
    // same obligation. Keep one marker until normalized settings replace it.
    if modifiers
        .iter()
        .any(|a| a.name == crate::parser::policies::CONTRACT_REQUIREMENT)
    {
        return;
    }
    modifiers.push(crate::ast::Annotation {
        name: crate::parser::policies::CONTRACT_REQUIREMENT.into(),
        value: None,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inherited_and_local_checks_compose_once_and_clear_before_lowering() {
        let source = "defn read() -> Int {term 7;};";
        let tokens = crate::lexer::tokenize(source).unwrap();
        let mut items = crate::parser::Parser::new(tokens, source)
            .parse_program()
            .unwrap();
        items.resize(4, items[0].clone());
        assert!(require_local(&mut items[0]));
        let inherited = Inheritance {
            strict: [1].into(),
            edges: [(1, [2, 3].into()), (2, [3].into()), (3, [1].into())].into(),
        };
        inherited.apply(&mut items, &[Some(2), Some(3), Some(4), None]);
        let count = |item: &mut TopLevel| {
            crate::parser::policies::modifiers(item)
                .unwrap()
                .iter()
                .filter(|m| m.name == crate::parser::policies::CONTRACT_REQUIREMENT)
                .count()
        };
        assert_eq!(
            items.iter_mut().map(count).collect::<Vec<_>>(),
            [1, 1, 0, 0]
        );
        finish_checks(&mut items);
        assert_eq!(items.iter_mut().map(count).collect::<Vec<_>>(), [0; 4]);
    }
}
