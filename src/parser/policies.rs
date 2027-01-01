//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//
//! Parse only at program declaration boundaries. The normal parser remains
//! fail-closed for callers that cannot consume verification requirements.

use super::Parser;
use crate::ast::{Annotation, TopLevel};
use crate::errors::SyntaxError;
use crate::lexer::Token;

// This identity is internal and cannot be authored as a modifier.
pub(crate) const CONTRACT_REQUIREMENT: &str = "verification.contract_gate.deny";

#[derive(Default)]
pub(crate) struct Prefixes {
    pub headers: Vec<String>,
    pub locals: Vec<(usize, String)>,
}

fn invalid(parser: &Parser<'_>, reason: &str) -> SyntaxError {
    SyntaxError::InvalidStatement {
        reason: reason.into(),
        span: parser.current_span(),
    }
}

fn prefix(parser: &Parser<'_>) -> Option<(bool, String, usize)> {
    let (Token::Identifier(word), span) = parser.tokens.get(parser.pos)? else {
        return None;
    };
    if word != "#" {
        let name = word.strip_prefix('#')?;
        return name
            .starts_with(|c: char| c.is_ascii_lowercase())
            .then(|| (false, name.to_owned(), 1));
    }
    let (Token::Not, bang) = parser.tokens.get(parser.pos + 1)? else {
        return None;
    };
    let (_, id) = parser.tokens.get(parser.pos + 2)?;
    let name = parser.source.get(id.clone())?;
    if span.end != bang.start || bang.end != id.start || name == "exit" {
        return None;
    }
    Some((true, name.to_owned(), 3))
}

pub(crate) fn valid_name(name: &str) -> bool {
    name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !matches!(name, "pragma" | "exit")
}

fn consume_prefix(
    parser: &mut Parser<'_>,
    (header, name, width): (bool, &str, usize),
    script: bool,
    after_declaration: bool,
) -> Result<(), SyntaxError> {
    if script || !valid_name(name) {
        return Err(invalid(
            parser,
            "Use a registered policy before a declaration, outside the script body.",
        ));
    }
    if header && (after_declaration) {
        return Err(invalid(
            parser,
            "Move the #! policy before imports and declarations.",
        ));
    }
    parser.pos += width;
    if parser.eat(&Token::LParen) && !parser.eat(&Token::RParen) {
        return Err(invalid(
            parser,
            "Contract gate policies take no arguments. Remove the arguments.",
        ));
    }
    if parser.check(&Token::Semicolon) {
        return Err(invalid(
            parser,
            "Remove the semicolon after the policy annotation.",
        ));
    }
    Ok(())
}

impl Prefixes {
    pub fn consume(
        &mut self,
        parser: &mut Parser<'_>,
        items: &mut Vec<TopLevel>,
        script: bool,
    ) -> Result<bool, SyntaxError> {
        let mut pending = Vec::new();
        let start = parser.pos;
        while let Some((header, name, width)) = prefix(parser) {
            consume_prefix(
                parser,
                (header, &name, width),
                script,
                !items.is_empty() || !pending.is_empty(),
            )?;
            if header {
                self.headers.push(name);
            } else {
                pending.push(name);
            }
        }
        if pending.is_empty() {
            return Ok(parser.pos != start);
        }
        if parser.is_at_end() {
            return Err(invalid(
                parser,
                "A local policy needs a following defn, txn, node, object or cell.",
            ));
        }
        let mut item = parser.parse_top_level()?;
        if !require_local(&mut item) {
            return Err(invalid(
                parser,
                "Apply the contract policy to a defn, txn, node, object or cell with callable members.",
            ));
        }
        for name in pending {
            self.locals.push((items.len(), name));
        }
        items.push(item);
        Ok(true)
    }
}

pub(crate) fn modifiers(item: &mut TopLevel) -> Option<&mut Vec<Annotation>> {
    match item {
        TopLevel::Definition(d) => Some(&mut d.modifiers),
        TopLevel::Transaction(t) => Some(&mut t.modifiers),
        TopLevel::Export(e) => modifiers(&mut e.inner),
        _ => None,
    }
}

// Keep AST marker handling available without the native policy registry.
pub(crate) fn visit_requirements(item: &mut TopLevel, visit: fn(&mut Vec<Annotation>)) {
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
            if let Some(modifiers) = modifiers(item) {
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
    let Some(target) = modifiers(item) else {
        return false;
    };
    require(target);
    true
}

pub(crate) fn require(modifiers: &mut Vec<Annotation>) {
    // 2026-12-31: a local policy and an inherited policy can select the
    // same obligation. Keep one marker until normalized settings replace it.
    if modifiers.iter().any(|a| a.name == CONTRACT_REQUIREMENT) {
        return;
    }
    modifiers.push(Annotation {
        name: CONTRACT_REQUIREMENT.into(),
        value: None,
    });
}
