//===----------------------------------------------------------------------===//
// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//===----------------------------------------------------------------------===//

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use crate::lexer::render_tag_len;

#[derive(Clone, Debug, Default)]
pub struct DocumentHead {
    title: Option<String>,
    entries: Vec<Entry>,
}

#[derive(Clone, Debug)]
enum Entry {
    Meta {
        key: &'static str,
        name: String,
        content: String,
    },
    Link {
        rel: &'static str,
        href: String,
    },
}

impl DocumentHead {
    pub(super) fn parse(text: &str) -> Result<Self, (usize, &'static str)> {
        let mut head = Self::default();
        let mut seen = BTreeSet::new();
        let mut rest = text;
        loop {
            rest = rest.trim_start();
            let at = text.len() - rest.len();
            if rest.is_empty() {
                return Ok(head);
            }
            let len = render_tag_len(rest).ok_or((at, "expected a complete metadata tag"))?;
            let (tag, tail) = rest.split_at(len);
            rest = tail;
            if tag.starts_with("<!--") {
                continue;
            }
            if tag == "<title>" {
                let (title, tail) = tail
                    .split_once("</title>")
                    .ok_or((at, "close the title with </title>"))?;
                if title.contains('<') || head.title.is_some() {
                    return Err((
                        at,
                        "declare one text-only <title>; encode literal angle brackets",
                    ));
                }
                head.title = Some(decode(title.trim()));
                rest = tail;
                continue;
            }
            let entry = parse_entry(tag).map_err(|message| (at, message))?;
            let singleton = match &entry {
                Entry::Meta { name, .. } => Some(format!("meta:{}", name.to_ascii_lowercase())),
                Entry::Link {
                    rel: "canonical", ..
                } => Some("canonical".to_owned()),
                _ => None,
            };
            if singleton.is_some_and(|key| !seen.insert(key)) {
                return Err((at, "duplicate document metadata; declare each field once"));
            }
            head.entries.push(entry);
        }
    }

    pub(crate) fn render(&self, default_title: Option<&str>) -> String {
        let mut html = String::new();
        if let Some(title) = self.title.as_deref().or(default_title) {
            writeln!(html, "<title>{}</title>", escape(title)).unwrap();
        }
        for entry in &self.entries {
            match entry {
                Entry::Meta { key, name, content } => {
                    writeln!(
                        html,
                        "<meta {key}=\"{}\" content=\"{}\">",
                        escape(name),
                        escape(content)
                    )
                    .unwrap();
                }
                Entry::Link { rel, href } => {
                    writeln!(html, "<link rel=\"{rel}\" href=\"{}\">", escape(href)).unwrap();
                }
            }
        }
        html
    }
}

fn parse_entry(tag: &str) -> Result<Entry, &'static str> {
    let start = tag.trim_start_matches('<');
    let body = start.trim_end_matches('>').trim_end_matches('/').trim_end();
    let (name, attrs) = body
        .split_once(char::is_whitespace)
        .ok_or("add the required quoted metadata attributes")?;
    let mut attrs = parse_attributes(attrs)?;
    let entry = match name {
        "meta" => parse_meta(&mut attrs)?,
        "link" => parse_link(&mut attrs)?,
        _ => return Err("use only title, descriptive meta, canonical links and icons in <head>"),
    };
    if !attrs.is_empty() {
        return Err("remove unsupported metadata attributes");
    }
    Ok(entry)
}

fn parse_attributes(mut rest: &str) -> Result<BTreeMap<&str, String>, &'static str> {
    let mut attrs = BTreeMap::new();
    while !rest.trim_start().is_empty() {
        let (key, value, tail) = parse_attribute(rest.trim_start())?;
        if attrs.insert(key, decode(value)).is_some() {
            return Err("declare each metadata attribute once");
        }
        rest = tail;
    }
    Ok(attrs)
}

fn parse_attribute(rest: &str) -> Result<(&str, &str, &str), &'static str> {
    let (key, value) = rest
        .split_once('=')
        .ok_or("write metadata attributes as key=\"value\"")?;
    let key = key.trim_end();
    if key.is_empty() || !key.bytes().all(|b| b.is_ascii_lowercase() || b == b'-') {
        return Err("use lowercase metadata attribute names");
    }
    let value = value.trim_start();
    let quote = value
        .chars()
        .next()
        .filter(|c| matches!(c, '\'' | '"'))
        .ok_or("quote the metadata attribute value")?;
    let (value, tail) = value[1..]
        .split_once(quote)
        .ok_or("close the quoted metadata attribute")?;
    if !tail.is_empty() && !tail.starts_with(char::is_whitespace) {
        return Err("separate metadata attributes with whitespace");
    }
    Ok((key, value, tail))
}

fn parse_meta(attrs: &mut BTreeMap<&str, String>) -> Result<Entry, &'static str> {
    let content = attrs
        .remove("content")
        .ok_or("supply content for the meta entry")?;
    let (key, name) = match (attrs.remove("name"), attrs.remove("property")) {
        (Some(name), None) => ("name", name),
        (None, Some(name)) => ("property", name),
        _ => return Err("supply exactly one of name or property for the meta entry"),
    };
    let lower = name.to_ascii_lowercase();
    let descriptive =
        key == "name" && matches!(lower.as_str(), "description" | "author" | "keywords");
    let social = lower
        .strip_prefix("og:")
        .or_else(|| lower.strip_prefix("twitter:"));
    if !descriptive
        && !social.is_some_and(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'-'))
        })
    {
        return Err(
            "use descriptive or social metadata; the compiler supplies charset and viewport",
        );
    }
    Ok(Entry::Meta { key, name, content })
}

fn parse_link(attrs: &mut BTreeMap<&str, String>) -> Result<Entry, &'static str> {
    let rel = match attrs.remove("rel").as_deref() {
        Some("canonical") => "canonical",
        Some("icon") => "icon",
        _ => return Err("set link rel to canonical or icon"),
    };
    let href = attrs.remove("href").ok_or("supply an href for the link")?;
    let absolute = href.split_once("://").is_some_and(|(scheme, rest)| {
        (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
            && !rest.split(['/', '?', '#']).next().unwrap_or("").is_empty()
    });
    let relative = !href.starts_with("//")
        && !href
            .split(['/', '?', '#'])
            .next()
            .unwrap_or("")
            .contains(':');
    if href.is_empty()
        || href
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        || !(absolute || relative)
    {
        return Err("use an HTTP(S) or relative URL for the link");
    }
    Ok(Entry::Link { rel, href })
}

fn decode(mut text: &str) -> String {
    let mut decoded = String::new();
    while let Some(at) = text.find('&') {
        decoded.push_str(&text[..at]);
        text = &text[at + 1..];
        let reference = text
            .bytes()
            .take(17)
            .position(|byte| byte == b';')
            .map(|end| (&text[..end], &text[end + 1..]))
            .filter(|(name, _)| name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'#'));
        if let Some((name, tail)) = reference
            && let Some(ch) = entity(name)
        {
            decoded.push(ch);
            text = tail;
        } else {
            decoded.push('&');
        }
    }
    decoded.push_str(text);
    decoded
}

fn entity(name: &str) -> Option<char> {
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

fn escape(text: &str) -> String {
    let mut html = String::new();
    for ch in text.chars() {
        match ch {
            '&' => html.push_str("&amp;"),
            '<' => html.push_str("&lt;"),
            '>' => html.push_str("&gt;"),
            '"' => html.push_str("&quot;"),
            '\0' => html.push('\u{fffd}'),
            _ => html.push(ch),
        }
    }
    html
}
