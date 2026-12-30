//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Opt-in project requirements for a synchronous whole-program check.
//! Only the existing call-precondition and explicit check gate is supported.
//! Source annotations and other consumers need their own scope evidence.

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
    if !name.starts_with(|c: char| c.is_ascii_lowercase())
        || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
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
