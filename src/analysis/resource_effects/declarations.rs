//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! 2026-12-29: one pre-guard declaration space for both pointer analyses.
//! Retire this index when checked HIR owns the same revision and call sites.

use crate::ast::{Definition, Statement, TopLevel, Transaction, Type, VariadicParam};
use crate::hir::{
    HirCallable, HirCallableKind,
    ids::{DefId, IdSupply},
    lower,
};
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub(crate) enum Source<'a> {
    Definition(&'a Definition),
    Transaction(&'a Transaction),
}

pub(crate) struct CallableInfo<'a> {
    pub id: DefId,
    pub item_index: usize,
    pub name: &'a str,
    pub params: &'a [(String, Type)],
    pub body: &'a [Statement],
    pub source: Source<'a>,
    pub owner: Option<&'a str>,
    pub member: bool,
    rest: Option<&'a VariadicParam>,
}

impl CallableInfo<'_> {
    pub fn lower(&self, ids: &mut IdSupply) -> HirCallable {
        use HirCallableKind::*;
        let mut callable = match self.source {
            Source::Definition(d) => lower::lower_definition_with_id(
                d,
                if self.member { MemberDefn } else { Defn },
                (false, None),
                ids,
                self.id,
            ),
            Source::Transaction(t) => lower::lower_transaction_with_id(
                t,
                if self.member {
                    MemberTransaction
                } else {
                    Transaction
                },
                (false, None),
                ids,
                self.id,
            ),
        };
        callable.owner = self.owner.map(str::to_owned);
        callable
    }

    fn accepts(&self, supplied: usize) -> bool {
        let Some(rest) = self.rest else {
            return self.params.len() == supplied;
        };
        let fixed = self.params.len().saturating_sub(1);
        supplied
            .checked_sub(fixed)
            .is_some_and(|n| n >= rest.min && rest.max.is_none_or(|m| n <= m))
    }

    fn method_offset(&self, supplied: usize) -> Option<usize> {
        if !self.member {
            return None;
        }
        let types: Vec<_> = self.params.iter().map(|(_, ty)| ty.clone()).collect();
        crate::typechecker::member_receiver_offset(&types, self.owner?, self.name, supplied).ok()
    }

    pub fn formal(&self, index: usize) -> usize {
        if self.rest.is_some() {
            index.min(self.params.len().saturating_sub(1))
        } else {
            index
        }
    }
}

#[derive(Default)]
pub(crate) struct Declarations<'a> {
    pub entries: Vec<CallableInfo<'a>>,
    occupied: std::collections::HashSet<&'a str>,
    names: HashMap<&'a str, Vec<DefId>>,
}

pub(crate) use crate::hir::ids::CallTarget as Target;

impl<'a> Declarations<'a> {
    pub fn new(items: &'a [TopLevel], ids: &mut IdSupply) -> Self {
        let mut result = Self::default();
        for (index, item) in items.iter().enumerate() {
            result.collect(item, None, false, (index, ids));
        }
        result
    }

    fn collect(
        &mut self,
        item: &'a TopLevel,
        owner: Option<&'a str>,
        member: bool,
        origin: (usize, &mut IdSupply),
    ) {
        let (index, ids) = origin;
        match item {
            TopLevel::Definition(d) => {
                self.push(Source::Definition(d), owner, member, (index, ids))
            }
            TopLevel::Transaction(t) => {
                self.push(Source::Transaction(t), owner, member, (index, ids))
            }
            TopLevel::Export(e) => self.collect(&e.inner, owner, member, (index, ids)),
            TopLevel::SyncGroup { item, .. } => self.collect(item, owner, member, (index, ids)),
            TopLevel::Cell(c) => {
                for t in &c.transactions {
                    self.push(Source::Transaction(t), Some(&c.name), false, (index, ids));
                }
                for d in &c.definitions {
                    self.push(Source::Definition(d), Some(&c.name), false, (index, ids));
                }
            }
            TopLevel::TypeDef(td) => {
                for m in &td.body.members {
                    self.collect(m, Some(&td.name), true, (index, ids));
                }
            }
            TopLevel::Impl(imp) => {
                for d in &imp.functions {
                    self.push(Source::Definition(d), Some(&imp.target), true, (index, ids));
                }
            }
            _ => {
                if let Some(name) = other_name(item) {
                    self.occupied.insert(name);
                }
            }
        }
    }

    pub fn function_value(&self, name: &str) -> Option<DefId> {
        let [id] = self.names.get(name)?.as_slice() else {
            return None;
        };
        let entry = self.get(*id);
        let Source::Definition(d) = entry.source else {
            return None;
        };
        (entry.owner.is_none()
            && d.type_params.is_empty()
            && entry.rest.is_none()
            && !self.occupied.contains(name))
        .then_some(*id)
    }

    fn push(
        &mut self,
        source: Source<'a>,
        owner: Option<&'a str>,
        member: bool,
        (item_index, ids): (usize, &mut IdSupply),
    ) {
        let (name, params, body, rest) = match source {
            Source::Definition(d) => (&d.name, &d.parameters, &d.body, d.variadic_param.as_ref()),
            Source::Transaction(t) => (&t.name, &t.parameters, &t.body, t.variadic_param.as_ref()),
        };
        let id = ids.def();
        debug_assert_eq!(id.0 as usize, self.entries.len());
        self.names.entry(name).or_default().push(id);
        self.entries.push(CallableInfo {
            id,
            item_index,
            name,
            params,
            body,
            source,
            owner,
            member,
            rest,
        });
    }

    pub fn get(&self, id: DefId) -> &CallableInfo<'a> {
        &self.entries[id.0 as usize]
    }

    fn named(&self, name: &str) -> impl Iterator<Item = &CallableInfo<'a>> {
        self.names
            .get(name)
            .into_iter()
            .flatten()
            .map(|id| self.get(*id))
    }

    pub fn has_name(&self, name: &str) -> bool {
        self.names.contains_key(name)
    }

    pub fn has_pointer_inputs(&self, name: &str) -> bool {
        self.named(name)
            .any(|d| d.params.iter().any(|(_, ty)| super::pointer_like_type(ty)))
    }

    pub fn direct(&self, caller: DefId, name: &str, arity: usize) -> Vec<Target> {
        let scope = self.get(caller).owner;
        self.named(name)
            .filter(|d| (d.owner.is_none() || d.owner == scope) && d.accepts(arity))
            .map(|d| Target {
                id: d.id,
                offset: 0,
            })
            .collect()
    }

    pub fn selected_member(
        &self,
        name: &str,
        owner: &str,
        params: &[Type],
        offset: usize,
    ) -> Option<Target> {
        let mut candidates = self
            .named(name.trim_end_matches('#'))
            .filter(|d| d.member && d.owner == Some(owner))
            .filter(|d| d.params.iter().map(|(_, ty)| ty).eq(params));
        let d = candidates.next()?;
        let supplied = params.len().checked_sub(offset)?;
        if candidates.next().is_some() || d.method_offset(supplied)? != offset {
            return None;
        }
        Some(Target { id: d.id, offset })
    }

    pub fn method(
        &self,
        caller: DefId,
        owner: Option<&str>,
        name: &str,
        arity: usize,
    ) -> Vec<Target> {
        let mut targets: Vec<_> = self
            .named(name.trim_end_matches('#'))
            .filter(|d| owner.is_none() || d.owner == owner)
            .filter_map(|d| {
                Some(Target {
                    id: d.id,
                    offset: d.method_offset(arity)?,
                })
            })
            .collect();
        // An unknown receiver may also use the free-function fallback.
        if owner.is_none() || targets.is_empty() {
            targets.extend(
                self.direct(caller, name, arity + 1)
                    .into_iter()
                    .map(|t| Target { offset: 1, ..t }),
            );
        }
        targets
    }
}

pub(crate) fn callable_bodies(items: &[TopLevel]) -> Vec<CallableInfo<'_>> {
    Declarations::new(items, &mut IdSupply::default())
        .entries
        .into_iter()
        .filter(|d| !d.member)
        .collect()
}

fn other_name(item: &TopLevel) -> Option<&str> {
    match item {
        TopLevel::ForeignBinding(f) => Some(f.effective_briev_name()),
        TopLevel::Init(i) => Some(&i.name),
        TopLevel::Data(t) => Some(&t.name),
        TopLevel::Device(d) => Some(&d.name),
        TopLevel::AsmFn(a) => Some(&a.name),
        TopLevel::BadFn(b) => Some(&b.name),
        TopLevel::Statement(s) => match s.as_ref() {
            Statement::Let { name, .. } => Some(name),
            _ => None,
        },
        _ => crate::macros::selection::top_level_name(item),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checked_member_requires_one_matching_signature_and_offset() {
        let src = "obj Meter<T> {
            defn pick(x: T) -> T {term x;};
            defn pick(x: Float) -> Float {term x;};
            defn same(x: Int) -> Int {term x;};
            defn same(y: Int) -> Int {term y;};
        };";
        let items = crate::parser::Parser::new(crate::lexer::tokenize(src).unwrap(), src)
            .parse_program()
            .unwrap();
        let table = Declarations::new(&items, &mut IdSupply::default());
        let params = [Type::Custom("T".into())];
        let selected = table.selected_member("pick", "Meter", &params, 0).unwrap();
        assert_eq!(table.get(selected.id).params[0].1, params[0]);
        assert!(table.selected_member("pick", "Meter", &params, 1).is_none());
        assert!(
            table
                .selected_member("same", "Meter", &[Type::int()], 0)
                .is_none()
        );
    }
}
