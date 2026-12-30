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
                "A local policy needs a following defn, txn or node.",
            ));
        }
        let mut item = parser.parse_top_level()?;
        let target = modifiers(&mut item)
            .ok_or_else(|| invalid(parser, "Apply the contract policy to a defn, txn or node."))?;
        for name in pending {
            target.push(Annotation {
                name: CONTRACT_REQUIREMENT.into(),
                value: None,
            });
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
