// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//
// 2026-12-19 (#325): source-preserving canonical formatting.
//
// The AST formatter intentionally works from semantic nodes, which do not
// carry ordinary comments. `brievc fmt` must nevertheless preserve license
// headers, intent comments and doc comments. This module keeps those comments
// as lexical trivia, aligns the original syntax tokens with the formatted
// syntax tokens, and reattaches each comment to the corresponding formatted
// boundary. It does not make the compiler's AST depend on source layout.

use crate::ast::TopLevel;
use crate::lexer::{self, Token};
use std::collections::HashMap;
use std::ops::Range;

// 2026-12-31: the canonical object printer cannot yet reproduce
// component laws or operator bindings. Preserve the source until it can.
fn needs_original_object(item: &TopLevel) -> bool {
    let TopLevel::TypeDef(t) = item else {
        return false;
    };
    !t.body.members.is_empty()
        && (!t.body.op_bindings.is_empty()
            || !t.body.operators.is_empty()
            || !t.body.hold_laws.is_empty()
            || !t.body.modes.is_empty())
}

/// Preserve policy spelling and attachment without consulting a machine's
/// registry. Semantic validation belongs to the build and check paths.
pub fn format_source(source: &str) -> Result<String, String> {
    let tokens = lexer::tokenize(source)?;
    let mut parser = crate::parser::Parser::new(tokens, source);
    let mut prefixes = crate::parser::policies::Prefixes::default();
    let items = parser
        .program_items(Some(&mut prefixes))
        .map_err(|e| format!("parse failed: {e}"))?;
    if items.iter().any(needs_original_object) {
        return Ok(source.to_owned());
    }
    if prefixes.headers.is_empty() && prefixes.locals.is_empty() {
        return format_program_with_comments(&items, source);
    }
    let mut formatted = String::new();
    for name in prefixes.headers {
        formatted.push_str(&format!("#!{name}\n"));
    }
    let mut local_text = vec![String::new(); items.len()];
    for (index, name) in prefixes.locals {
        local_text[index].push_str(&format!("#{name}\n"));
    }
    for (index, item) in items.iter().enumerate() {
        if !formatted.is_empty() {
            formatted.push('\n');
        }
        formatted.push_str(&local_text[index]);
        formatted.push_str(&crate::ast::format_program(std::slice::from_ref(item)));
    }
    preserve_comments(source, &lexer::tokenize(source)?, &formatted)
}

/// Format `items` and reattach every source comment (including `///`/`//!`
/// doc comments and SPDX headers) at the corresponding position in the
/// canonical output.
pub fn format_program_with_comments(items: &[TopLevel], source: &str) -> Result<String, String> {
    let source_tokens = lexer::tokenize(source)?;
    let formatted = crate::ast::format_program(items);
    preserve_comments(source, &source_tokens, &formatted)
}

#[derive(Debug, Clone)]
struct SourceComment {
    text: String,
    boundary: usize,
    own_line: bool,
    line_comment: bool,
    prev_same_line: bool,
    next_same_line: bool,
}

#[derive(Debug)]
struct Insertion {
    offset: usize,
    order: usize,
    text: String,
}

fn is_doc_comment(token: &Token) -> bool {
    matches!(token, Token::DocComment(_) | Token::DocCommentBang(_))
}

/// Collect ordinary comments from the whitespace gaps the lexer skips, plus
/// doc comments that the lexer emits as tokens. Because token spans already
/// cover strings and raw literals, scanning the gaps cannot mistake their
/// contents for comments.
fn collect_comments(source: &str, tokens: &[(Token, Range<usize>)]) -> Vec<SourceComment> {
    let syntax: Vec<&(Token, Range<usize>)> = tokens
        .iter()
        .filter(|(tok, _)| !is_doc_comment(tok))
        .collect();
    let mut raw: Vec<(usize, usize, String)> = Vec::new();
    let mut cursor = 0;
    for (token, span) in tokens {
        scan_comment_gap(source, cursor, span.start, &mut raw);
        if is_doc_comment(token) {
            raw.push((span.start, span.end, source[span.clone()].to_string()));
        }
        cursor = span.end;
    }
    scan_comment_gap(source, cursor, source.len(), &mut raw);
    raw.sort_by_key(|(start, _, _)| *start);

    raw.into_iter()
        .map(|(start, end, text)| describe_comment(source, &syntax, start, end, text))
        .collect()
}

fn line_comment_end(bytes: &[u8], start: usize, end: usize) -> usize {
    let mut cursor = start + 2;
    while cursor < end && bytes[cursor] != b'\n' {
        cursor += 1;
    }
    cursor
}

fn block_comment_end(bytes: &[u8], start: usize, end: usize) -> usize {
    let mut cursor = start + 2;
    while cursor + 1 < end {
        if bytes[cursor] == b'*' && bytes[cursor + 1] == b'/' {
            return cursor + 2;
        }
        cursor += 1;
    }
    end
}

fn comment_at(source: &str, bytes: &[u8], at: usize, end: usize) -> Option<(usize, usize, String)> {
    if at + 1 >= end || bytes[at] != b'/' {
        return None;
    }
    let comment_end = match bytes[at + 1] {
        b'/' => line_comment_end(bytes, at, end),
        b'*' => block_comment_end(bytes, at, end),
        _ => return None,
    };
    Some((at, comment_end, source[at..comment_end].to_string()))
}

fn scan_comment_gap(source: &str, start: usize, end: usize, out: &mut Vec<(usize, usize, String)>) {
    let bytes = source.as_bytes();
    let mut cursor = start;
    while cursor < end {
        if let Some(comment) = comment_at(source, bytes, cursor, end) {
            cursor = comment.1;
            out.push(comment);
        } else {
            cursor += 1;
        }
    }
}

fn describe_comment(
    source: &str,
    syntax: &[&(Token, Range<usize>)],
    start: usize,
    end: usize,
    text: String,
) -> SourceComment {
    let before = syntax.partition_point(|(_, span)| span.end <= start);
    let prev = before.checked_sub(1).and_then(|i| syntax.get(i));
    let next = syntax.get(before);
    let line_start = source[..start].rfind('\n').map_or(0, |i| i + 1);
    let own_line = source[line_start..start].trim().is_empty();
    let prev_same_line = prev.is_some_and(|(_, span)| !source[span.end..start].contains('\n'));
    let next_same_line = next.is_some_and(|(_, span)| !source[end..span.start].contains('\n'));
    let line_comment = text.starts_with("//");
    SourceComment {
        text,
        boundary: before,
        own_line,
        line_comment,
        prev_same_line,
        next_same_line,
    }
}

fn preserve_comments(
    source: &str,
    source_tokens: &[(Token, Range<usize>)],
    formatted: &str,
) -> Result<String, String> {
    let comments = collect_comments(source, source_tokens);
    if comments.is_empty() {
        return Ok(formatted.to_string());
    }
    let orig_syntax: Vec<(Token, Range<usize>)> = source_tokens
        .iter()
        .filter(|(tok, _)| !is_doc_comment(tok))
        .cloned()
        .collect();
    let fmt_tokens = lexer::tokenize(formatted)?;
    let alignment = align_tokens(&orig_syntax, &fmt_tokens);
    let mut insertions: Vec<Insertion> = comments
        .iter()
        .enumerate()
        .map(|(order, comment)| insertion_for(comment, order, formatted, &fmt_tokens, &alignment))
        .collect();
    insertions.sort_by_key(|item| (item.offset, item.order));
    Ok(apply_insertions(formatted, &insertions))
}

fn insertion_for(
    comment: &SourceComment,
    order: usize,
    formatted: &str,
    fmt_tokens: &[(Token, Range<usize>)],
    alignment: &[Option<usize>],
) -> Insertion {
    let prev = find_prev_mapped(alignment, comment.boundary);
    let next = find_next_mapped(alignment, comment.boundary);

    if comment.own_line {
        return own_line_insertion(comment, order, formatted, fmt_tokens, next);
    }
    let trailing = comment.prev_same_line && (comment.line_comment || !comment.next_same_line);
    if trailing {
        if let Some(prev) = prev {
            return trailing_insertion(comment, order, formatted, fmt_tokens[prev].1.end);
        }
    }
    if let Some(next) = next {
        return inline_insertion(comment, order, formatted, fmt_tokens[next].1.start);
    }
    let offset = prev.map_or(formatted.len(), |p| fmt_tokens[p].1.end);
    trailing_insertion(comment, order, formatted, offset)
}

fn own_line_insertion(
    comment: &SourceComment,
    order: usize,
    formatted: &str,
    fmt_tokens: &[(Token, Range<usize>)],
    next: Option<usize>,
) -> Insertion {
    let Some(next) = next else {
        let mut text = String::new();
        if !formatted.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&comment.text);
        text.push('\n');
        return Insertion {
            offset: formatted.len(),
            order,
            text,
        };
    };
    let token_start = fmt_tokens[next].1.start;
    let line_start = formatted[..token_start].rfind('\n').map_or(0, |i| i + 1);
    let indent = formatted[line_start..token_start]
        .chars()
        .take_while(|c| c.is_whitespace())
        .collect::<String>();
    Insertion {
        offset: line_start,
        order,
        text: format!("{}{}\n", indent, comment.text),
    }
}

fn trailing_insertion(
    comment: &SourceComment,
    order: usize,
    formatted: &str,
    offset: usize,
) -> Insertion {
    let mut text = format!(" {}", comment.text);
    if comment.line_comment && !formatted[offset..].starts_with('\n') {
        text.push('\n');
    }
    Insertion {
        offset,
        order,
        text,
    }
}

fn inline_insertion(
    comment: &SourceComment,
    order: usize,
    formatted: &str,
    token_start: usize,
) -> Insertion {
    let line_start = formatted[..token_start].rfind('\n').map_or(0, |i| i + 1);
    let indent = formatted[line_start..token_start]
        .chars()
        .take_while(|c| c.is_whitespace())
        .collect::<String>();
    let text = if comment.line_comment {
        format!("{}\n{}", comment.text, indent)
    } else {
        format!("{} ", comment.text)
    };
    Insertion {
        offset: token_start,
        order,
        text,
    }
}

fn apply_insertions(formatted: &str, insertions: &[Insertion]) -> String {
    let mut out = String::with_capacity(
        formatted.len() + insertions.iter().map(|i| i.text.len()).sum::<usize>(),
    );
    let mut cursor = 0;
    for insertion in insertions {
        let offset = insertion.offset.min(formatted.len());
        if offset > cursor {
            out.push_str(&formatted[cursor..offset]);
            cursor = offset;
        }
        out.push_str(&insertion.text);
    }
    out.push_str(&formatted[cursor..]);
    out
}

fn find_prev_mapped(alignment: &[Option<usize>], before: usize) -> Option<usize> {
    alignment[..before.min(alignment.len())]
        .iter()
        .rev()
        .find_map(|mapped| *mapped)
}

fn find_next_mapped(alignment: &[Option<usize>], after: usize) -> Option<usize> {
    alignment
        .iter()
        .skip(after.min(alignment.len()))
        .find_map(|mapped| *mapped)
}

/// Align source and formatted syntax token streams. Unique tokens are used as
/// patience anchors (an LIS keeps them monotonic); the gaps between anchors
/// are aligned with a small LCS, falling back to bounded greedy matching for
/// pathologically long unanchored spans.
fn align_tokens(
    original: &[(Token, Range<usize>)],
    formatted: &[(Token, Range<usize>)],
) -> Vec<Option<usize>> {
    let mut mapping = vec![None; original.len()];
    let a: Vec<&Token> = original.iter().map(|(tok, _)| tok).collect();
    let b: Vec<&Token> = formatted.iter().map(|(tok, _)| tok).collect();
    let anchors = unique_anchors(&a, &b);
    let mut prev_a = 0;
    let mut prev_b = 0;
    for (ia, ib) in anchors {
        align_gap(&a, &b, prev_a..ia, prev_b..ib, &mut mapping);
        mapping[ia] = Some(ib);
        prev_a = ia + 1;
        prev_b = ib + 1;
    }
    align_gap(&a, &b, prev_a..a.len(), prev_b..b.len(), &mut mapping);
    mapping
}

fn token_key(token: &Token) -> String {
    format!("{token:?}")
}

fn unique_anchors(a: &[&Token], b: &[&Token]) -> Vec<(usize, usize)> {
    let mut a_counts: HashMap<String, (usize, usize)> = HashMap::new();
    let mut b_counts: HashMap<String, (usize, usize)> = HashMap::new();
    for (index, token) in a.iter().enumerate() {
        let entry = a_counts.entry(token_key(token)).or_insert((0, index));
        entry.0 += 1;
    }
    for (index, token) in b.iter().enumerate() {
        let entry = b_counts.entry(token_key(token)).or_insert((0, index));
        entry.0 += 1;
    }
    let mut pairs: Vec<(usize, usize)> = a_counts
        .iter()
        .filter_map(|(key, (count, index))| {
            b_counts
                .get(key)
                .filter(|(other, _)| *count == 1 && *other == 1)
                .map(|(_, other_index)| (*index, *other_index))
        })
        .collect();
    pairs.sort_by_key(|(index, _)| *index);
    longest_increasing(&pairs)
}

fn longest_increasing(pairs: &[(usize, usize)]) -> Vec<(usize, usize)> {
    if pairs.is_empty() {
        return Vec::new();
    }
    let mut tails: Vec<usize> = Vec::new();
    let mut prev = vec![usize::MAX; pairs.len()];
    for (i, (_, b)) in pairs.iter().enumerate() {
        let pos = tails.partition_point(|&tail| pairs[tail].1 < *b);
        if pos > 0 {
            prev[i] = tails[pos - 1];
        }
        if pos == tails.len() {
            tails.push(i);
        } else {
            tails[pos] = i;
        }
    }
    let mut result = Vec::with_capacity(tails.len());
    let mut cursor = tails.last().copied();
    while let Some(i) = cursor {
        result.push(pairs[i]);
        cursor = if prev[i] == usize::MAX {
            None
        } else {
            Some(prev[i])
        };
    }
    result.reverse();
    result
}

fn align_gap(
    a: &[&Token],
    b: &[&Token],
    a_range: Range<usize>,
    b_range: Range<usize>,
    mapping: &mut [Option<usize>],
) {
    let n = a_range.len();
    let m = b_range.len();
    if n == 0 || m == 0 {
        return;
    }
    if n.saturating_mul(m) <= 300_000 {
        align_gap_lcs(a, b, a_range, b_range, mapping);
    } else {
        align_gap_greedy(a, b, a_range, b_range, mapping);
    }
}

fn fill_lcs_row(
    table: &mut [Vec<u32>],
    a: &[&Token],
    b: &[&Token],
    a_index: usize,
    bases: (usize, usize),
) {
    let (a_base, b_base) = bases;
    for j in 1..table[a_index].len() {
        table[a_index][j] = if a[a_base + a_index - 1] == b[b_base + j - 1] {
            table[a_index - 1][j - 1] + 1
        } else {
            table[a_index - 1][j].max(table[a_index][j - 1])
        };
    }
}

fn trace_lcs(
    inputs: (&[Vec<u32>], &[&Token], &[&Token]),
    ranges: (&Range<usize>, &Range<usize>),
    mapping: &mut [Option<usize>],
) {
    let (table, a, b) = inputs;
    let (a_range, b_range) = ranges;
    let mut i = a_range.len();
    let mut j = b_range.len();
    while i > 0 && j > 0 {
        let a_index = a_range.start + i - 1;
        let b_index = b_range.start + j - 1;
        if a[a_index] == b[b_index] {
            mapping[a_index] = Some(b_index);
            i -= 1;
            j -= 1;
            continue;
        }
        let move_up = table[i - 1][j] >= table[i][j - 1];
        if move_up {
            i -= 1;
        } else {
            j -= 1;
        }
    }
}

fn align_gap_lcs(
    a: &[&Token],
    b: &[&Token],
    a_range: Range<usize>,
    b_range: Range<usize>,
    mapping: &mut [Option<usize>],
) {
    let n = a_range.len();
    let m = b_range.len();
    let mut table = vec![vec![0u32; m + 1]; n + 1];
    for i in 1..=n {
        fill_lcs_row(&mut table, a, b, i, (a_range.start, b_range.start));
    }
    trace_lcs((&table, a, b), (&a_range, &b_range), mapping);
}

fn find_token_in_window(
    b: &[&Token],
    start: usize,
    token: &Token,
    max_offset: usize,
) -> Option<usize> {
    for offset in 0..=max_offset {
        if b[start + offset] == token {
            return Some(offset);
        }
    }
    None
}

fn greedy_resync(
    a: &[&Token],
    b: &[&Token],
    ranges: (&Range<usize>, &Range<usize>),
    i: usize,
    j: usize,
) -> Option<(usize, usize)> {
    const WINDOW: usize = 64;
    let (a_range, b_range) = ranges;
    let max_di = WINDOW.min(a_range.len() - i - 1);
    let max_dj = WINDOW.min(b_range.len() - j - 1);
    let mut best: Option<(usize, usize)> = None;
    for di in 0..=max_di {
        let token = a[a_range.start + i + di];
        let Some(dj) = find_token_in_window(b, b_range.start + j, token, max_dj) else {
            continue;
        };
        if best.is_none_or(|(best_di, best_dj)| di + dj < best_di + best_dj) {
            best = Some((di, dj));
        }
    }
    best
}

fn align_gap_greedy(
    a: &[&Token],
    b: &[&Token],
    a_range: Range<usize>,
    b_range: Range<usize>,
    mapping: &mut [Option<usize>],
) {
    let mut i = 0;
    let mut j = 0;
    while i < a_range.len() && j < b_range.len() {
        if a[a_range.start + i] == b[b_range.start + j] {
            mapping[a_range.start + i] = Some(b_range.start + j);
            i += 1;
            j += 1;
            continue;
        }
        let Some((di, dj)) = greedy_resync(a, b, (&a_range, &b_range), i, j) else {
            break;
        };
        i += di;
        j += dj;
        mapping[a_range.start + i] = Some(b_range.start + j);
        i += 1;
        j += 1;
    }
}
