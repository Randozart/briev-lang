//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

//! Build-time Markdown inclusion for Rendered Briev (`b-markdown`).
//!
//! `b-markdown` is protected before component expansion and view binding
//! discovery.  The authored element keeps an inert comment placeholder while
//! the build-only attributes are removed; after `ViewCompiler` has finished,
//! the placeholder is replaced with rendered Markdown.  Generated markup is
//! therefore never scanned as RBV directives or component mounts.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};

use pulldown_cmark::{CowStr, Event, LinkType, Options, Parser, Tag, TagEnd};

const MARKER_PREFIX: &str = "<!--briev-markdown-include:";
const MARKER_SUFFIX: &str = "-->";
const MARKDOWN_ATTR: &str = "b-markdown";
const PREFIX_ATTR: &str = "b-markdown-prefix";

/// The position of the first byte of a view fragment in its containing RBV
/// source. Used to report include diagnostics at the referring directive.
#[derive(Debug, Clone)]
pub struct ViewOrigin {
    pub file: PathBuf,
    pub line: usize,
    pub column: usize,
}

impl ViewOrigin {
    pub fn new(file: impl Into<PathBuf>, line: usize, column: usize) -> Self {
        Self {
            file: file.into(),
            line: line.max(1),
            column: column.max(1),
        }
    }
}

/// Result of replacing all protected Markdown slots in one compiled view.
#[derive(Debug, Clone)]
pub struct MarkdownRender {
    pub html: String,
    pub dependencies: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
struct MarkdownInclude {
    value: String,
    prefix: Option<String>,
    origin: ViewOrigin,
    directive_line: usize,
    directive_column: usize,
}

/// Per-page collector for `b-markdown` elements. One instance is shared across
/// the root view and all render fragments of a page so heading anchors can be
/// checked for page-wide collisions.
#[derive(Debug, Default)]
pub struct MarkdownContext {
    includes: Vec<MarkdownInclude>,
}

impl MarkdownContext {
    pub fn new() -> Self {
        Self::default()
    }

    /// Find `b-markdown` elements in one authored view fragment, remember
    /// their inputs, and replace their empty body with an inert placeholder.
    /// Generated Markdown is not available here and is deliberately excluded
    /// from component and directive discovery.
    pub fn protect_html(&mut self, html: &str, origin: &ViewOrigin) -> Result<String, String> {
        let mut out = String::with_capacity(html.len());
        let mut pos = 0usize;
        while pos < html.len() {
            let Some(rel) = html[pos..].find('<') else {
                out.push_str(&html[pos..]);
                break;
            };
            let tag_start = pos + rel;
            out.push_str(&html[pos..tag_start]);
            pos = self.copy_or_protect_tag(html, tag_start, origin, &mut out)?;
        }
        Ok(out)
    }

    /// Resolve all protected slots in a compiled view, validating URLs and
    /// heading-ID uniqueness. `output_dir` is the directory of the emitted
    /// HTML document, used to rebase relative Markdown references.
    pub fn render_pending(&self, html: &str, output_dir: &Path) -> Result<MarkdownRender, String> {
        let mut page_ids = collect_element_ids(html);
        let mut dependencies = Vec::new();
        let mut rendered = String::with_capacity(html.len());
        let mut pos = 0usize;

        while let Some((marker, marker_id, marker_start)) =
            next_marker(html, pos, self.includes.len())
        {
            rendered.push_str(&html[pos..marker_start]);
            let include = self
                .includes
                .get(marker_id)
                .ok_or_else(|| "internal b-markdown placeholder has no include".to_string())?;
            let rendered_include = render_include(include, output_dir)?;
            if let Some(id) =
                claim_heading_ids(&mut page_ids, &rendered_include.heading_ids)
            {
                return Err(format!(
                    "{}:{}:{}: b-markdown include '{}': duplicate heading anchor '{}'; \
                     add a distinct b-markdown-prefix to each repeated include or rename the heading",
                    include.origin.file.display(),
                    include.directive_line,
                    include.directive_column,
                    include.value,
                    id
                ));
            }
            rendered.push_str(&rendered_include.html);
            dependencies.extend(rendered_include.dependencies);
            pos = marker_start + marker.len();
        }
        rendered.push_str(&html[pos..]);

        dependencies.sort();
        dependencies.dedup();
        Ok(MarkdownRender {
            html: rendered,
            dependencies,
        })
    }

    fn copy_or_protect_tag(
        &mut self,
        html: &str,
        tag_start: usize,
        origin: &ViewOrigin,
        out: &mut String,
    ) -> Result<usize, String> {
        let next = html.as_bytes().get(tag_start + 1).copied();
        if !next.is_some_and(|byte| byte.is_ascii_alphabetic()) {
            return copy_non_opening_tag(html, tag_start, origin, out);
        }
        let Some(open_end) = find_tag_end(html, tag_start) else {
            out.push('<');
            return Ok(tag_start + 1);
        };
        let open_tag = &html[tag_start..open_end];
        if !open_tag.to_ascii_lowercase().contains("b-markdown") {
            out.push_str(open_tag);
            return Ok(open_end);
        }
        let parsed = parse_open_tag(open_tag)
            .map_err(|message| diagnostic(origin, html, tag_start, message))?;
        if parsed.attr(MARKDOWN_ATTR).is_none() {
            if parsed.attr(PREFIX_ATTR).is_some() {
                return Err(diagnostic(
                    origin,
                    html,
                    tag_start,
                    "b-markdown-prefix requires b-markdown on the same element",
                ));
            }
            out.push_str(open_tag);
            return Ok(open_end);
        }
        let (next, protected) =
            self.protect_markdown_tag(html, tag_start, origin, &parsed)?;
        out.push_str(&protected);
        Ok(next)
    }

    fn protect_markdown_tag(
        &mut self,
        html: &str,
        tag_start: usize,
        origin: &ViewOrigin,
        parsed: &ParsedOpenTag,
    ) -> Result<(usize, String), String> {
        let open_end = tag_start + parsed.raw_len;
        let value = parsed
            .attr(MARKDOWN_ATTR)
            .and_then(|attr| attr.value.clone())
            .ok_or_else(|| {
                diagnostic(
                    origin,
                    html,
                    tag_start,
                    "b-markdown needs a quoted local Markdown path",
                )
            })?;
        let prefix = parsed.attr(PREFIX_ATTR).and_then(|attr| attr.value.clone());
        if let Some(prefix) = &prefix {
            validate_prefix(prefix)
                .map_err(|message| diagnostic(origin, html, tag_start, message))?;
        }
        let close = if parsed.self_closing {
            None
        } else {
            Some(
                empty_element_close(html, open_end, &parsed.name)
                    .map_err(|message| diagnostic(origin, html, tag_start, message))?,
            )
        };
        let (directive_line, directive_column) = locate(origin, html, tag_start);
        let marker_id = self.includes.len();
        self.includes.push(MarkdownInclude {
            value,
            prefix,
            origin: origin.clone(),
            directive_line,
            directive_column,
        });
        let mut clean_tag = parsed.without_attrs(&[MARKDOWN_ATTR, PREFIX_ATTR]);
        if parsed.self_closing {
            clean_tag.truncate(clean_tag.len().saturating_sub(2));
            clean_tag.push('>');
        }
        let mut out = clean_tag;
        write!(out, "{MARKER_PREFIX}{marker_id}{MARKER_SUFFIX}")
            .expect("write to String cannot fail");
        if let Some((close_start, close_end)) = close {
            out.push_str(&html[close_start..close_end]);
            return Ok((close_end, out));
        }
        write!(out, "</{}>", parsed.name).expect("write to String cannot fail");
        Ok((open_end, out))
    }
}

#[derive(Debug)]
struct RenderedInclude {
    html: String,
    heading_ids: Vec<String>,
    dependencies: Vec<PathBuf>,
}

fn render_include(include: &MarkdownInclude, output_dir: &Path) -> Result<RenderedInclude, String> {
    let (path_literal, fragment) = split_fragment(&include.value);
    if path_literal.is_empty() {
        return Err(include_error(
            include,
            "b-markdown needs a Markdown file path",
        ));
    }
    validate_local_path(path_literal).map_err(|message| include_error(include, message))?;
    let markdown_path = resolve_markdown_path(&include.origin.file, path_literal);
    let source = std::fs::read_to_string(&markdown_path).map_err(|error| {
        include_error(
            include,
            &format!(
                "cannot read Markdown '{}': {}",
                markdown_path.display(),
                error
            ),
        )
    })?;
    let events = parse_events(&source);
    let selected = match fragment {
        Some(fragment) => select_heading_section(&events, fragment).ok_or_else(|| {
            include_error(
                include,
                &format!(
                    "heading fragment '#{}' was not found in '{}'",
                    fragment,
                    markdown_path.display()
                ),
            )
        })?,
        None => events,
    };
    let prefix = include.prefix.as_deref();
    let (selected, heading_ids, heading_map) =
        attach_heading_ids(selected, prefix).map_err(|message| include_error(include, message))?;
    let rendered = render_events(selected, &markdown_path, output_dir, &heading_map)
        .map_err(|message| include_error(include, message))?;
    let dependency = normalize_path(&absolutize(&markdown_path));
    Ok(RenderedInclude {
        html: rendered,
        heading_ids,
        dependencies: vec![dependency],
    })
}

fn include_error(include: &MarkdownInclude, message: impl AsRef<str>) -> String {
    let message = message.as_ref();
    format!(
        "{}:{}:{}: b-markdown '{}': {}",
        include.origin.file.display(),
        include.directive_line,
        include.directive_column,
        include.value,
        message
    )
}

fn diagnostic(origin: &ViewOrigin, html: &str, at: usize, message: impl AsRef<str>) -> String {
    let message = message.as_ref();
    let (line, column) = locate(origin, html, at);
    format!("{}:{line}:{column}: {message}", origin.file.display())
}

fn locate(origin: &ViewOrigin, html: &str, at: usize) -> (usize, usize) {
    let before = &html[..at];
    match before.rfind('\n') {
        Some(last) => (
            origin.line + before[..=last].bytes().filter(|b| *b == b'\n').count(),
            before[last + 1..].chars().count() + 1,
        ),
        None => (origin.line, origin.column + before.chars().count()),
    }
}

fn next_marker(html: &str, from: usize, include_count: usize) -> Option<(String, usize, usize)> {
    let mut pos = from;
    while let Some(rel) = html[pos..].find(MARKER_PREFIX) {
        let start = pos + rel;
        let rest = &html[start + MARKER_PREFIX.len()..];
        let end = rest.find(MARKER_SUFFIX)?;
        let digits = &rest[..end];
        if let Ok(id) = digits.parse::<usize>()
            && id < include_count
        {
            let marker = format!("{MARKER_PREFIX}{id}{MARKER_SUFFIX}");
            return Some((marker, id, start));
        }
        pos = start + MARKER_PREFIX.len();
    }
    None
}

fn claim_heading_ids(page_ids: &mut HashSet<String>, ids: &[String]) -> Option<String> {
    ids.iter()
        .find(|id| !page_ids.insert((*id).clone()))
        .cloned()
}

fn copy_non_opening_tag(
    html: &str,
    tag_start: usize,
    origin: &ViewOrigin,
    out: &mut String,
) -> Result<usize, String> {
    if html[tag_start..].starts_with("<!--") {
        let end = html[tag_start + 4..]
            .find("-->")
            .map(|i| tag_start + 4 + i + 3)
            .ok_or_else(|| diagnostic(origin, html, tag_start, "unclosed HTML comment"))?;
        out.push_str(&html[tag_start..end]);
        return Ok(end);
    }
    if let Some(end) = find_tag_end(html, tag_start) {
        out.push_str(&html[tag_start..end]);
        return Ok(end);
    }
    out.push('<');
    Ok(tag_start + 1)
}

#[derive(Debug, Clone)]
struct ParsedAttr {
    name: String,
    value: Option<String>,
    raw: String,
}

#[derive(Debug, Clone)]
struct ParsedOpenTag {
    name: String,
    attrs: Vec<ParsedAttr>,
    self_closing: bool,
    suffix: &'static str,
    raw_len: usize,
}

impl ParsedOpenTag {
    fn attr(&self, name: &str) -> Option<&ParsedAttr> {
        self.attrs
            .iter()
            .find(|attr| attr.name.eq_ignore_ascii_case(name))
    }

    fn without_attrs(&self, names: &[&str]) -> String {
        let mut out = format!("<{}", self.name);
        for attr in &self.attrs {
            if names
                .iter()
                .any(|name| attr.name.eq_ignore_ascii_case(name))
            {
                continue;
            }
            out.push(' ');
            out.push_str(&attr.raw);
        }
        out.push_str(self.suffix);
        out
    }
}

fn parse_open_tag(tag: &str) -> Result<ParsedOpenTag, &'static str> {
    let name_end = scan_tag_name(tag)?;
    let name = tag[1..name_end].to_string();
    let bytes = tag.as_bytes();
    let mut attrs = Vec::new();
    let mut self_closing = false;
    let mut i = name_end;
    loop {
        i = skip_space(bytes, i);
        if i >= bytes.len() || bytes[i] == b'>' {
            break;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'>') {
            self_closing = true;
            break;
        }
        let (attr, next) = parse_one_attribute(tag, i)?;
        attrs.push(attr);
        i = next;
    }
    Ok(ParsedOpenTag {
        name,
        attrs,
        self_closing,
        suffix: if self_closing { "/>" } else { ">" },
        raw_len: tag.len(),
    })
}

fn scan_tag_name(tag: &str) -> Result<usize, &'static str> {
    let bytes = tag.as_bytes();
    let mut i = 1usize;
    while i < bytes.len() && is_name_byte(bytes[i]) {
        i += 1;
    }
    if i == 1 {
        return Err("< followed no tag name");
    }
    Ok(i)
}

fn parse_one_attribute(
    tag: &str,
    at: usize,
) -> Result<(ParsedAttr, usize), &'static str> {
    let bytes = tag.as_bytes();
    let mut name_end = at;
    while name_end < bytes.len()
        && !matches!(
            bytes[name_end],
            b' ' | b'\t' | b'\n' | b'\r' | b'=' | b'>' | b'/'
        )
    {
        name_end += 1;
    }
    if name_end == at {
        return Err("malformed attribute in b-markdown element");
    }
    let mut i = skip_space(bytes, name_end);
    let (value, raw_end) = if bytes.get(i) == Some(&b'=') {
        i = skip_space(bytes, i + 1);
        let (value, next) = parse_attr_value(tag, i)?;
        (Some(value), next)
    } else {
        (None, name_end)
    };
    Ok((
        ParsedAttr {
            name: tag[at..name_end].to_string(),
            value,
            raw: tag[at..raw_end].to_string(),
        },
        raw_end,
    ))
}
fn parse_attr_value(tag: &str, at: usize) -> Result<(String, usize), &'static str> {
    let bytes = tag.as_bytes();
    let Some(&first) = bytes.get(at) else {
        return Err("attribute ended before its value");
    };
    if first == b'"' || first == b'\'' {
        let quote = first;
        let start = at + 1;
        let mut i = start;
        while i < bytes.len() && bytes[i] != quote {
            i += 1;
        }
        if i >= bytes.len() {
            return Err("unclosed quoted attribute");
        }
        return Ok((decode_html_attr(&tag[start..i]), i + 1));
    }
    let start = at;
    let mut i = at;
    while i < bytes.len() && !is_unquoted_value_end(bytes, i) {
        i += 1;
    }
    if i == start {
        return Err("attribute has no value");
    }
    Ok((decode_html_attr(&tag[start..i]), i))
}

fn is_unquoted_value_end(bytes: &[u8], at: usize) -> bool {
    matches!(bytes[at], b' ' | b'\t' | b'\n' | b'\r' | b'>')
        || (bytes[at] == b'/' && bytes.get(at + 1) == Some(&b'>'))
}

fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b':')
}

fn skip_space(bytes: &[u8], mut i: usize) -> usize {
    while matches!(bytes.get(i).copied(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
        i += 1;
    }
    i
}

fn find_tag_end(html: &str, start: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut quote = None;
    let mut i = start + 1;
    while i < bytes.len() {
        let byte = bytes[i];
        match quote {
            Some(q) if byte == q => quote = None,
            Some(_) => {}
            None if byte == b'"' || byte == b'\'' => quote = Some(byte),
            None if byte == b'>' => return Some(i + 1),
            None => {}
        }
        i += 1;
    }
    None
}

fn empty_element_close(
    html: &str,
    content_start: usize,
    tag_name: &str,
) -> Result<(usize, usize), String> {
    let bytes = html.as_bytes();
    let mut i = skip_space(bytes, content_start);
    if bytes.get(i) != Some(&b'<') || bytes.get(i + 1) != Some(&b'/') {
        return Err("b-markdown element must be empty; remove its authored children".to_string());
    }
    let close_start = i;
    let close_end =
        find_tag_end(html, close_start).ok_or_else(|| "unclosed b-markdown element".to_string())?;
    let close = &html[close_start + 2..close_end - 1];
    let close_name = close.trim();
    if !close_name.eq_ignore_ascii_case(tag_name) {
        return Err(format!(
            "b-markdown element <{}> closes with </{}>",
            tag_name, close_name
        ));
    }
    if html[content_start..close_start]
        .chars()
        .any(|ch| !ch.is_whitespace())
    {
        return Err("b-markdown element must be empty; remove its authored children".to_string());
    }
    Ok((close_start, close_end))
}

fn split_fragment(value: &str) -> (&str, Option<&str>) {
    match value.split_once('#') {
        Some((path, fragment)) if !fragment.is_empty() => (path, Some(fragment)),
        Some((path, _)) => (path, None),
        None => (value, None),
    }
}

fn validate_local_path(path: &str) -> Result<(), String> {
    let decoded = percent_decode(path);
    let lower = decoded.to_ascii_lowercase();
    let has_scheme = decoded.find(':').is_some_and(|colon| {
        colon > 0 && !decoded[..colon].contains('/') && !decoded[..colon].contains('\\')
    });
    if has_scheme || lower.starts_with("//") || decoded.starts_with('/') {
        return Err("b-markdown needs a local file path relative to the RBV source".to_string());
    }
    if path.chars().any(|ch| ch.is_control() || ch.is_whitespace()) {
        return Err(
            "b-markdown path contains whitespace or control characters; percent-encode it"
                .to_string(),
        );
    }
    if path.contains('\\') {
        return Err("use forward slashes in b-markdown paths".to_string());
    }
    Ok(())
}

fn resolve_markdown_path(source_file: &Path, literal: &str) -> PathBuf {
    let decoded = percent_decode(literal);
    let base = source_file
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    normalize_path(&absolutize(&base.join(decoded)))
}

fn validate_prefix(prefix: &str) -> Result<(), String> {
    if prefix.is_empty()
        || !prefix
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '-' | '_'))
    {
        return Err(
            "b-markdown-prefix must be a non-empty identifier made of letters, digits, '-' or '_'"
                .to_string(),
        );
    }
    Ok(())
}

fn parse_events(markdown: &str) -> Vec<Event<'static>> {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    Parser::new_ext(markdown, options)
        .map(Event::into_static)
        .collect()
}

#[derive(Debug, Clone)]
struct HeadingInfo {
    start: usize,
    end: usize,
    level: pulldown_cmark::HeadingLevel,
    text: String,
}

fn collect_headings(events: &[Event<'static>]) -> Vec<HeadingInfo> {
    let mut headings = Vec::new();
    let mut i = 0usize;
    while i < events.len() {
        if let Event::Start(Tag::Heading { level, .. }) = &events[i] {
            let (heading, next) = consume_heading(events, i, *level);
            i = next;
            headings.push(heading);
            continue;
        }
        i += 1;
    }
    headings
}

fn consume_heading(
    events: &[Event<'static>],
    start: usize,
    level: pulldown_cmark::HeadingLevel,
) -> (HeadingInfo, usize) {
    let mut text = String::new();
    let mut i = start + 1;
    while i < events.len() {
        match &events[i] {
            Event::End(TagEnd::Heading(_)) => {
                i += 1;
                break;
            }
            Event::Text(value) | Event::Code(value) => text.push_str(value),
            Event::SoftBreak | Event::HardBreak => text.push(' '),
            _ => {}
        }
        i += 1;
    }
    (
        HeadingInfo {
            start,
            end: i,
            level,
            text,
        },
        i,
    )
}
fn select_heading_section(
    events: &[Event<'static>],
    fragment: &str,
) -> Option<Vec<Event<'static>>> {
    let headings = collect_headings(events);
    let decoded = percent_decode(fragment);
    let wanted = slugify(&decoded);
    let target_index = headings.iter().position(|heading| {
        slugify(&heading.text) == wanted || heading.text.trim().eq_ignore_ascii_case(&decoded)
    })?;
    let target = &headings[target_index];
    let section_end = headings
        .iter()
        .skip(target_index + 1)
        .find(|heading| heading.level <= target.level)
        .map(|heading| heading.start)
        .unwrap_or(events.len());
    Some(events[target.start..section_end].to_vec())
}

fn attach_heading_ids(
    mut events: Vec<Event<'static>>,
    prefix: Option<&str>,
) -> Result<(Vec<Event<'static>>, Vec<String>, HashMap<String, String>), String> {
    let headings = collect_headings(&events);
    let mut ids = Vec::with_capacity(headings.len());
    let mut seen = HashSet::new();
    let mut id_by_start = Vec::new();
    let mut slug_to_id = HashMap::new();
    for heading in &headings {
        let base = slugify(&heading.text);
        let slug = if base.is_empty() {
            "section".to_string()
        } else {
            base
        };
        let id = match prefix {
            Some(prefix) => format!("{prefix}-{slug}"),
            None => slug.clone(),
        };
        if !seen.insert(id.clone()) {
            return Err(format!(
                "duplicate heading anchor '{}'; rename the repeated heading or add b-markdown-prefix",
                id
            ));
        }
        slug_to_id.insert(slug, id.clone());
        ids.push(id.clone());
        id_by_start.push((heading.start, id));
    }
    for (start, id) in id_by_start {
        if let Some(Event::Start(Tag::Heading { level, .. })) = events.get(start).cloned() {
            events[start] = Event::Start(Tag::Heading {
                level,
                id: Some(CowStr::from(id)),
                classes: Vec::new(),
                attrs: Vec::new(),
            });
        }
    }
    Ok((events, ids, slug_to_id))
}

fn render_events(
    events: Vec<Event<'static>>,
    markdown_path: &Path,
    output_dir: &Path,
    heading_map: &HashMap<String, String>,
) -> Result<String, String> {
    let mut transformed = Vec::with_capacity(events.len());
    for mut event in events {
        match &mut event {
            Event::Start(Tag::Link { link_type, .. }) if *link_type == LinkType::Email => {}
            Event::Start(Tag::Link { dest_url, .. }) => {
                let rewritten =
                    rewrite_url(dest_url, markdown_path, output_dir, heading_map, false)?;
                *dest_url = CowStr::from(rewritten);
            }
            Event::Start(Tag::Image { dest_url, .. }) => {
                let rewritten =
                    rewrite_url(dest_url, markdown_path, output_dir, heading_map, true)?;
                *dest_url = CowStr::from(rewritten);
            }
            Event::Html(raw) | Event::InlineHtml(raw) => {
                event = Event::Text(CowStr::from(raw.to_string()));
            }
            _ => {}
        }
        transformed.push(event);
    }
    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, transformed.into_iter());
    Ok(html)
}

fn rewrite_url(
    destination: &str,
    markdown_path: &Path,
    output_dir: &Path,
    heading_map: &HashMap<String, String>,
    image: bool,
) -> Result<String, String> {
    if destination.is_empty() {
        return Ok(String::new());
    }
    if destination
        .chars()
        .any(|ch| ch.is_control() || ch.is_whitespace() || ch == '\\')
    {
        return Err(format!(
            "URL '{}' contains whitespace, control characters or a backslash",
            destination
        ));
    }
    if let Some(fragment) = destination.strip_prefix('#') {
        return Ok(rewrite_fragment(fragment, destination, heading_map));
    }
    if destination.starts_with("//") {
        return Err(format!(
            "protocol-relative URL '{}' is not supported; write https:// explicitly",
            destination
        ));
    }
    if let Some(scheme) = split_scheme(destination).0 {
        return validate_scheme(destination, scheme, image);
    }
    if destination.starts_with('/') || destination.starts_with('?') {
        return Ok(destination.to_string());
    }
    rebase_relative_url(destination, markdown_path, output_dir)
}

fn rewrite_fragment(
    fragment: &str,
    original: &str,
    heading_map: &HashMap<String, String>,
) -> String {
    let decoded = percent_decode(fragment);
    heading_map
        .get(&slugify(&decoded))
        .map(|id| format!("#{id}"))
        .unwrap_or_else(|| original.to_string())
}

fn validate_scheme(destination: &str, scheme: &str, image: bool) -> Result<String, String> {
    if matches!(
        scheme.to_ascii_lowercase().as_str(),
        "http" | "https" | "mailto" | "tel"
    ) {
        return Ok(destination.to_string());
    }
    Err(format!(
        "URL scheme '{}' is not allowed in {}; use http, https, mailto, tel or a relative path",
        scheme,
        if image { "an image" } else { "a link" }
    ))
}
fn split_scheme(url: &str) -> (Option<&str>, &str) {
    let colon = match url.find(':') {
        Some(colon) => colon,
        None => return (None, url),
    };
    let scheme = &url[..colon];
    if scheme.is_empty()
        || !scheme
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphabetic())
        || !scheme
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
    {
        return (None, url);
    }
    (Some(scheme), &url[colon + 1..])
}

fn rebase_relative_url(
    url: &str,
    markdown_path: &Path,
    output_dir: &Path,
) -> Result<String, String> {
    let split_at = url.find(['?', '#']).unwrap_or(url.len());
    let path_part = &url[..split_at];
    let suffix = &url[split_at..];
    if path_part.is_empty() {
        return Ok(url.to_string());
    }
    let decoded = percent_decode(path_part);
    let trailing_slash = decoded.ends_with('/');
    let md_abs = absolutize(markdown_path);
    let base = md_abs.parent().unwrap_or_else(|| Path::new("."));
    let target = normalize_path(&base.join(decoded.trim_end_matches('/')));
    let out_abs = absolutize(output_dir);
    let rel = relative_path(&out_abs, &target);
    let mut result = url_path(&rel);
    if trailing_slash && !result.ends_with('/') {
        result.push('/');
    }
    result.push_str(suffix);
    Ok(result)
}

fn absolutize(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return normalize_path(path);
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    normalize_path(&cwd.join(path))
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn relative_path(from: &Path, to: &Path) -> PathBuf {
    let from_parts: Vec<_> = from.components().collect();
    let to_parts: Vec<_> = to.components().collect();
    let common = from_parts
        .iter()
        .zip(to_parts.iter())
        .take_while(|(left, right)| left == right)
        .count();
    let mut result = PathBuf::new();
    for _ in common..from_parts.len() {
        result.push("..");
    }
    for part in &to_parts[common..] {
        result.push(part.as_os_str());
    }
    result
}

fn url_path(path: &Path) -> String {
    let mut out = String::new();
    for (index, component) in path.components().enumerate() {
        if index > 0 {
            out.push('/');
        }
        let text = component.as_os_str().to_string_lossy();
        out.push_str(&encode_url_path(&text));
    }
    out
}

fn encode_url_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~' | b'/') {
            out.push(byte as char);
        } else {
            write!(out, "%{byte:02X}").expect("write to String cannot fail");
        }
    }
    out
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex_value(bytes[i + 1]), hex_value(bytes[i + 2]))
        {
            out.push((high << 4) | low);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn slugify(text: &str) -> String {
    let mut out = String::new();
    let mut separator = false;
    for ch in text.trim().chars() {
        if ch.is_alphanumeric() || ch == '_' {
            append_slug_word(&mut out, ch, separator);
            separator = false;
        } else {
            separator = true;
        }
    }
    out
}

fn append_slug_word(out: &mut String, ch: char, separator: bool) {
    if separator && !out.is_empty() {
        out.push('-');
    }
    out.extend(ch.to_lowercase());
}
fn collect_element_ids(html: &str) -> HashSet<String> {
    let mut ids = HashSet::new();
    let mut pos = 0usize;
    while let Some(rel) = html[pos..].find('<') {
        let start = pos + rel;
        if html[start..].starts_with("<!--") {
            let Some(end) = html[start + 4..].find("-->") else {
                break;
            };
            pos = start + 4 + end + 3;
            continue;
        }
        let Some(end) = find_tag_end(html, start) else {
            break;
        };
        let tag = &html[start..end];
        if !tag.starts_with("</") && !tag.starts_with("<!") {
            if let Ok(parsed) = parse_open_tag(tag) {
                if let Some(value) = parsed.attr("id").and_then(|attr| attr.value.clone()) {
                    ids.insert(value);
                }
            }
        }
        pos = end;
    }
    ids
}

fn decode_html_attr(text: &str) -> String {
    let mut decoded = String::new();
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        decoded.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let reference = rest
            .find(';')
            .filter(|end| *end > 0 && *end <= 12)
            .map(|end| (&rest[..end], &rest[end + 1..]))
            .filter(|(name, _)| name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'#'));
        if let Some((name, tail)) = reference
            && let Some(ch) = html_entity(name)
        {
            decoded.push(ch);
            rest = tail;
            continue;
        }
        decoded.push('&');
    }
    decoded.push_str(rest);
    decoded
}

fn html_entity(name: &str) -> Option<char> {
    match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{a0}'),
        _ => {
            let number = name.strip_prefix('#')?;
            let value = if let Some(hex) = number.strip_prefix(['x', 'X']) {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                number.parse().ok()?
            };
            char::from_u32(value)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn origin() -> ViewOrigin {
        ViewOrigin::new("/tmp/site/page.rbv", 10, 1)
    }

    fn render_with_prefix(source: &str, prefix: Option<&str>) -> Result<String, String> {
        let dir = tempfile::tempdir().unwrap();
        let doc = dir.path().join("doc.md");
        std::fs::write(&doc, source).unwrap();
        let page = dir.path().join("page.rbv");
        let html = match prefix {
            Some(prefix) => {
                format!("<section b-markdown=\"doc.md\" b-markdown-prefix=\"{prefix}\"></section>")
            }
            None => "<section b-markdown=\"doc.md\"></section>".to_string(),
        };
        let mut context = MarkdownContext::new();
        let protected = context
            .protect_html(&html, &ViewOrigin::new(&page, 1, 1))
            .unwrap();
        assert!(protected.contains(MARKER_PREFIX));
        assert!(!protected.contains(MARKDOWN_ATTR));
        context
            .render_pending(&protected, dir.path())
            .map(|r| r.html)
    }

    #[test]
    fn renders_headings_tables_lists_and_fenced_code() {
        let html = render_with_prefix(
            "# Hello, World!\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n- one\n- two\n\n```rs\nlet x = { a < b };\n```\n",
            None,
        )
        .unwrap();
        assert!(html.contains("<h1 id=\"hello-world\">Hello, World!</h1>"));
        assert!(
            html.contains("<table>") && html.contains("<thead>") && html.contains("<td>1</td>")
        );
        assert!(html.contains("<ul>") && html.contains("<li>one</li>"));
        assert!(
            html.contains("<pre><code class=\"language-rs\">let x = { a &lt; b };\n</code></pre>")
        );
    }

    #[test]
    fn escapes_raw_html_and_preserves_rbv_text_unicode() {
        let html = render_with_prefix(
            "# Héllo\n\n<script>alert(1)</script>\n\n<div b-text=\"count\" b-trigger:click=\"go\">{x + y ≤ 2}</div>\n\n`b-text=\"x\"`\n",
            None,
        )
        .unwrap();
        assert!(html.contains("id=\"héllo\""));
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(html.contains("&lt;div b-text=\"count\" b-trigger:click=\"go\"&gt;"));
        assert!(html.contains("{x + y ≤ 2}"));
        assert!(html.contains("<code>b-text=\"x\"</code>"));
    }

    #[test]
    fn rebases_relative_links_and_validates_schemes() {
        let dir = tempfile::tempdir().unwrap();
        let docs = dir.path().join("learn");
        let page_dir = dir.path().join("site");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::create_dir_all(&page_dir).unwrap();
        std::fs::write(
            docs.join("guide.md"),
            "[next](other.md) [bad](javascript:alert(1))",
        )
        .unwrap();
        let page = page_dir.join("page.rbv");
        let mut context = MarkdownContext::new();
        let protected = context
            .protect_html(
                "<section b-markdown=\"../learn/guide.md\"></section>",
                &ViewOrigin::new(&page, 1, 1),
            )
            .unwrap();
        let err = context.render_pending(&protected, &page_dir).unwrap_err();
        assert!(err.contains("unsupported URL scheme") || err.contains("not allowed"));
        std::fs::write(
            docs.join("guide.md"),
            "[next](other.md#part) [ok](https://example.com/x)",
        )
        .unwrap();
        let out = context.render_pending(&protected, &page_dir).unwrap();
        assert!(out.html.contains("href=\"../learn/other.md#part\""));
        assert!(out.html.contains("href=\"https://example.com/x\""));
    }

    #[test]
    fn heading_fragment_selects_until_next_equal_or_higher_heading() {
        let source = "# Intro\n\n## Details\n\nkeep\n\n## Second\n\n## Third\n\nlater\n";
        let dir = tempfile::tempdir().unwrap();
        let page = dir.path().join("page.rbv");
        std::fs::write(dir.path().join("doc.md"), source).unwrap();
        let mut context = MarkdownContext::new();
        let protected = context
            .protect_html(
                "<section b-markdown=\"doc.md#details\"></section>",
                &ViewOrigin::new(&page, 1, 1),
            )
            .unwrap();
        let html = context.render_pending(&protected, dir.path()).unwrap().html;
        assert!(html.contains("Details") && html.contains("keep"));
        assert!(!html.contains("Second"));
        assert!(!html.contains("Intro"));
    }

    #[test]
    fn prefix_disambiguates_repeated_includes_and_duplicate_ids_error() {
        let dir = tempfile::tempdir().unwrap();
        let page = dir.path().join("page.rbv");
        std::fs::write(dir.path().join("doc.md"), "# Shared\n\ntext\n").unwrap();
        let html =
            "<section b-markdown=\"doc.md\"></section>\n<section b-markdown=\"doc.md\"></section>";
        let mut context = MarkdownContext::new();
        let protected = context
            .protect_html(html, &ViewOrigin::new(&page, 1, 1))
            .unwrap();
        let err = context.render_pending(&protected, dir.path()).unwrap_err();
        assert!(err.contains("duplicate heading anchor 'shared'"));
        assert!(err.contains("b-markdown-prefix"));

        let prefixed = "<section b-markdown=\"doc.md\" b-markdown-prefix=\"a\"></section>\n<section b-markdown=\"doc.md\" b-markdown-prefix=\"b\"></section>";
        let mut context = MarkdownContext::new();
        let protected = context
            .protect_html(prefixed, &ViewOrigin::new(&page, 1, 1))
            .unwrap();
        let html = context.render_pending(&protected, dir.path()).unwrap().html;
        assert!(html.contains("id=\"a-shared\""));
        assert!(html.contains("id=\"b-shared\""));
    }

    #[test]
    fn self_closing_include_is_filled_and_email_autolink_stays_mailto() {
        let dir = tempfile::tempdir().unwrap();
        let page = dir.path().join("page.rbv");
        std::fs::write(dir.path().join("doc.md"), "# Hi\n\n<foo@example.com>\n").unwrap();
        let mut context = MarkdownContext::new();
        let protected = context
            .protect_html(
                "<section b-markdown=\"doc.md\" />",
                &ViewOrigin::new(&page, 1, 1),
            )
            .unwrap();
        let html = context.render_pending(&protected, dir.path()).unwrap().html;
        assert!(html.starts_with("<section><h1 id=\"hi\">"));
        assert!(html.contains("<h1 id=\"hi\">Hi</h1>"));
        assert!(html.contains("href=\"mailto:foo@example.com\""));
    }

    #[test]
    fn missing_input_reports_referring_source_location() {
        let dir = tempfile::tempdir().unwrap();
        let page = dir.path().join("page.rbv");
        let html = "<div>\n  <section b-markdown=\"missing.md\"></section>\n</div>";
        let mut context = MarkdownContext::new();
        let protected = context
            .protect_html(html, &ViewOrigin::new(&page, 20, 1))
            .unwrap();
        let err = context.render_pending(&protected, dir.path()).unwrap_err();
        assert!(err.contains("page.rbv:21:3"), "{err}");
        assert!(err.contains("missing.md"), "{err}");
    }

    #[test]
    fn missing_heading_and_page_id_collision_report_referring_location() {
        let dir = tempfile::tempdir().unwrap();
        let page = dir.path().join("page.rbv");
        std::fs::write(dir.path().join("doc.md"), "# Intro\n\ntext\n").unwrap();
        let mut context = MarkdownContext::new();
        let protected = context
            .protect_html(
                "<div>\n  <section b-markdown=\"doc.md#missing\"></section>\n</div>",
                &ViewOrigin::new(&page, 5, 1),
            )
            .unwrap();
        let err = context.render_pending(&protected, dir.path()).unwrap_err();
        assert!(err.contains("page.rbv:6:3"), "{err}");
        assert!(err.contains("heading fragment '#missing' was not found"), "{err}");

        let mut context = MarkdownContext::new();
        let protected = context
            .protect_html(
                "<div id=\"intro\"></div>\n<section b-markdown=\"doc.md\"></section>",
                &ViewOrigin::new(&page, 1, 1),
            )
            .unwrap();
        let err = context.render_pending(&protected, dir.path()).unwrap_err();
        assert!(err.contains("duplicate heading anchor 'intro'"), "{err}");
    }

    #[test]
    fn non_empty_b_markdown_is_rejected() {
        let mut context = MarkdownContext::new();
        let err = context
            .protect_html(
                "<section b-markdown=\"doc.md\">authored</section>",
                &origin(),
            )
            .unwrap_err();
        assert!(err.contains("must be empty"));
    }

    #[test]
    fn relative_fragment_inside_prefix_is_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let page = dir.path().join("page.rbv");
        std::fs::write(
            dir.path().join("doc.md"),
            "# Intro\n\n[go](#intro)\n\n[out](other.md)\n",
        )
        .unwrap();
        let mut context = MarkdownContext::new();
        let protected = context
            .protect_html(
                "<section b-markdown=\"doc.md\" b-markdown-prefix=\"lesson\"></section>",
                &ViewOrigin::new(&page, 1, 1),
            )
            .unwrap();
        let html = context.render_pending(&protected, dir.path()).unwrap().html;
        assert!(html.contains("href=\"#lesson-intro\""));
        assert!(html.contains("href=\"other.md\""));
    }
}
