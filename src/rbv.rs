// Copyright 2026 Randy Smits-Schreuder Goedheijt
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.
//
// Runtime Exception for Use as a Language:
// When the Work or any Derivative Work thereof is used to generate code
// ("generated code"), such generated code shall not be subject to the
// terms of this License, provided that the generated code itself is not
// a Derivative Work of the Work. This exception does not apply to code
// that is itself a compiler, interpreter, or similar tool that incorporates
// or embeds the Work.

use logos::Logos;
use thiserror::Error;

use crate::lexer::{Token, lex_location, render_markup_end, render_name_spelling, render_tag_len};

mod head;
pub mod markdown;
pub use head::DocumentHead;

#[derive(Error, Debug)]
pub enum RbvError {
    #[error("Missing <view> block")]
    MissingView,
    #[error("Parse error: {0}")]
    Parse(String),
    #[error("IO error: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug, Clone)]
pub struct RbvFile {
    pub briev_source: String,
    pub view_html: String,
    pub style_css: Option<String>,
    pub head: Option<DocumentHead>,
}

impl RbvFile {
    pub fn parse(source: &str) -> Result<Self, RbvError> {
        Self::parse_document(source)?.ok_or(RbvError::MissingView)
    }

    /// #267 (2026-12-16): use code token boundaries so quoted strings and
    /// comments cannot introduce sections. Skip markup before resuming the
    /// code lexer and preserve offsets for diagnostics in the remaining code.
    pub(crate) fn parse_document(source: &str) -> Result<Option<Self>, RbvError> {
        let mut lexer = Token::lexer(source);
        let mut view = None;
        let mut style = None;
        let mut head = None;
        let mut code = source.as_bytes().to_vec();
        let mut braces: usize = 0;
        let mut previous = [None, None];
        while let Some(token) = lexer.next() {
            let span = lexer.span();
            let rest = &source[span.start..];
            if braces == 0 && rest.starts_with("<!--") {
                let len = render_tag_len(rest)
                    .ok_or_else(|| error(source, span.start, "unclosed HTML comment"))?;
                mask_section(&mut code, span.start..span.start + len);
                lexer.bump(len - span.len());
                continue;
            }
            if braces == 0 && matches!(tag_name(rest), Some("script" | "/script")) {
                return Err(error(
                    source,
                    span.start,
                    "<script> wrappers are invalid; write Briev code directly",
                ));
            }
            if braces == 0
                && let Some(section) = DocumentSection::opening(rest)
            {
                let (body, len) = section
                    .body(rest)
                    .ok_or_else(|| error(source, span.start, "unclosed document section"))?;
                match section {
                    DocumentSection::View => {
                        view.get_or_insert(body.trim().to_owned());
                    }
                    DocumentSection::Style => {
                        style.get_or_insert(body.trim().to_owned());
                    }
                    DocumentSection::Head => {
                        if head.is_some() {
                            return Err(error(
                                source,
                                span.start,
                                "duplicate <head>; declare one document head",
                            ));
                        }
                        let body_start = span.start + "<head>".len();
                        head =
                            Some(DocumentHead::parse(body).map_err(|(at, message)| {
                                error(source, body_start + at, message)
                            })?);
                    }
                }
                mask_section(&mut code, span.start..span.start + len);
                lexer.bump(len - span.len());
                previous = [None, None];
                continue;
            }
            if braces == 0 && matches!(tag_name(rest), Some("head" | "/head")) {
                return Err(error(
                    source,
                    span.start,
                    "use a plain <head> opening tag and a matching </head>",
                ));
            }
            match token {
                Ok(Token::LBrace) if previous == [Some(true), Some(false)] => {
                    let end = render_markup_end(lexer.remainder())
                        .ok_or_else(|| error(source, span.start, "unclosed render attachment"))?;
                    lexer.bump(end + 1);
                }
                Ok(Token::LBrace) => braces += 1,
                Ok(Token::RBrace) => braces = braces.saturating_sub(1),
                _ => {}
            }
            previous = [
                previous[1],
                match token {
                    Ok(Token::Render) => Some(true),
                    _ if render_name_spelling(&source[span]) => Some(false),
                    _ => None,
                },
            ];
        }
        let Some(view_html) = view else {
            return if style.is_some() || head.is_some() {
                Err(RbvError::MissingView)
            } else {
                Ok(None)
            };
        };
        Ok(Some(Self {
            briev_source: String::from_utf8(code).expect("masking preserves UTF-8"),
            view_html,
            style_css: style,
            head,
        }))
    }
}

fn error(source: &str, at: usize, message: &str) -> RbvError {
    RbvError::Parse(lex_location(source, at, message))
}

fn mask_section(code: &mut [u8], range: std::ops::Range<usize>) {
    for byte in &mut code[range] {
        if !matches!(*byte, b'\n' | b'\r') {
            *byte = b' ';
        }
    }
}

fn tag_name(rest: &str) -> Option<&str> {
    let name = rest.strip_prefix('<')?;
    let end = name.find(|c: char| c.is_ascii_whitespace() || c == '>')?;
    Some(&name[..end])
}

#[derive(Clone, Copy)]
enum DocumentSection {
    View,
    Style,
    Head,
}

impl DocumentSection {
    fn opening(text: &str) -> Option<Self> {
        match tag_name(text)? {
            "view" if text.starts_with("<view>") => Some(Self::View),
            "style" if text.starts_with("<style>") => Some(Self::Style),
            "head" if text.starts_with("<head>") => Some(Self::Head),
            _ => None,
        }
    }

    fn body(self, text: &str) -> Option<(&str, usize)> {
        let (start, close) = match self {
            Self::View => (6, "</view>"),
            Self::Style => (7, "</style>"),
            Self::Head => (6, "</head>"),
        };
        let body = &text[start..];
        let end = if matches!(self, Self::Style) {
            body.find(close)?
        } else {
            markup_close(body, close)?
        };
        Some((&body[..end], start + end + close.len()))
    }
}

fn markup_close(text: &str, close: &str) -> Option<usize> {
    let mut offset = 0;
    while let Some(next) = text[offset..].find('<') {
        offset += next;
        let rest = &text[offset..];
        if rest.starts_with(close) {
            return Some(offset);
        }
        offset += render_tag_len(rest).unwrap_or(1);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_rbv_briev_as_default() {
        let source = r#"
let count: Int = 0;

txn increment [true][@count + 1 == count] {
    &count = count + 1;
    term;
};

<view>
<p b-text="count">0</p>
<button b-trigger:click="increment">+</button>
</view>
"#;
        let rbv = RbvFile::parse(source).unwrap();
        assert!(rbv.briev_source.contains("count"));
        assert!(rbv.briev_source.contains("increment"));
        assert!(rbv.view_html.contains("b-text"));
        assert!(rbv.style_css.is_none());
    }

    #[test]
    fn test_parse_rbv_no_script_style_is_extracted() {
        // Briev code interleaved with view — everything outside <view> is source
        let source = r#"
let x: Int = 42;

<view>
<span b-text="x">42</span>
</view>

txn double [true][@x * 2 == x] {
    &x = x * 2;
    term;
};
"#;
        let rbv = RbvFile::parse(source).unwrap();
        assert!(rbv.briev_source.contains("let x: Int = 42"));
        assert!(rbv.briev_source.contains("txn double"));
        assert!(rbv.view_html.contains("b-text"));
    }

    /// 2026-08-09 (Phase 14, SPEC 21.1): a `<script>` wrapper is a hard error.
    #[test]
    fn test_parse_rbv_script_wrapper_is_invalid() {
        let source = r#"
<script type="briev">
let count: Int = 0;
</script>

<view>
<p b-text="count">0</p>
</view>
"#;
        let err = RbvFile::parse(source).unwrap_err();
        assert!(
            format!("{}", err).contains("<script> wrappers are invalid"),
            "script wrapper must be rejected: {err}"
        );
    }

    /// 2026-08-11: a `//` comment containing the literal text `<script>` is
    /// NOT markup — `examples/todo.rbv` documents the legacy wrapper removal
    /// in a comment and must still compile.
    #[test]
    fn test_parse_rbv_script_in_comment_is_allowed() {
        let source = r#"// removed old <script> wrapper — plain Briev now
let count: Int = 0;
txn inc [count < 10][true] {
    count = count + 1;
    term;
};
<view>
<span b-text="count">0</span>
</view>
"#;
        let rbv = RbvFile::parse(source).expect("comment mentioning <script> must not be rejected");
        assert!(rbv.briev_source.contains("let count: Int = 0;"));
        assert!(rbv.view_html.contains("b-text"));
    }

    #[test]
    fn authored_head_is_inert_and_preserves_source_locations() {
        let source = r#"// <head><title>ignored</title></head>
let sample = "<head><title>also ignored</title></head>";
<head>
<title>π &amp; &lt;Briev&gt;</title>
<meta name="description" content="An &quot;example&quot; &amp; a > sign">
<link rel="canonical" href="https://example.org/lesson?q=a&amp;b=c">
<link rel="icon" href="../icons/one.svg">
<link rel="icon" href="../icons/two.svg">
<meta property="og:title" content="&amp;lt;">
</head>
<view><main title="</view>">Lesson</main></view>
let after = 1;
"#;
        let document = RbvFile::parse(source).unwrap();
        let html = document.head.unwrap().render(Some("default"));
        for expected in [
            "<title>π &amp; &lt;Briev&gt;</title>",
            "content=\"An &quot;example&quot; &amp; a &gt; sign\"",
            "href=\"https://example.org/lesson?q=a&amp;b=c\"",
            "property=\"og:title\" content=\"&amp;lt;\"",
        ] {
            assert!(html.contains(expected), "{html}");
        }
        assert!(html.find("one.svg").unwrap() < html.find("two.svg").unwrap());
        assert_eq!(
            document.briev_source.find("let after"),
            source.find("let after")
        );
        assert!(document.view_html.contains("Lesson</main>"));
    }

    #[test]
    fn authored_head_is_serialized_by_every_document_renderer() {
        use crate::glue::web_generator::{
            BundleRender, render_bundle_html_with_head, render_index_html_with_head,
        };
        use crate::ssr::render_ssr_with_head;
        let document =
            RbvFile::parse("<head><title>π &amp; proof</title></head><view><p>Body</p></view>")
                .unwrap();
        let head = document.head.as_ref();
        let bundle = BundleRender {
            view_html: document.view_html.clone(),
            stem: "plain".into(),
            css: None,
            shim_src: String::new(),
            wasm_bytes: Vec::new(),
            page_key: None,
        };
        for html in [
            render_index_html_with_head(&document.view_html, "plain", false, false, (None, head)),
            render_bundle_html_with_head(&bundle, head),
            render_ssr_with_head(&document.view_html, &[], None, "plain", head).full_html,
        ] {
            let (before_body, body) = html.split_once("</head>").unwrap();
            assert_eq!(
                before_body.matches("<title>π &amp; proof</title>").count(),
                1
            );
            assert!(!before_body.contains("<title>plain</title>"));
            assert!(body.contains("<p>Body</p>"));
        }
    }

    #[test]
    fn authored_head_rejects_ambiguous_or_active_metadata() {
        for (head, expected) in [
            ("<head></head><head></head>", "duplicate <head>"),
            (
                "<head><title>one</title><title>two</title></head>",
                "one text-only",
            ),
            ("<head><meta charset='utf-8'></head>", "supply content"),
            (
                "<head><link rel='icon' href='javascript&#58;alert(1)'></head>",
                "HTTP(S)",
            ),
            (
                "<head><meta name='description' content='ok' onclick='x'></head>",
                "unsupported metadata attributes",
            ),
            ("<head><script></script></head>", "required quoted metadata"),
            (
                "<head><meta name='description' content='unclosed></head>",
                "complete metadata tag",
            ),
            (
                "<head><link rel='canonical' href='/a'><link rel='canonical' href='/b'></head>",
                "duplicate document metadata",
            ),
        ] {
            let source = format!("<view><main>Lesson</main></view>\n{head}");
            let err = RbvFile::parse(&source).unwrap_err().to_string();
            assert!(err.contains(expected) && err.contains("line 2"), "{err}");
        }
    }

    #[test]
    fn test_parse_rbv_missing_view_errors() {
        let err = RbvFile::parse("let x: Int = 0;").unwrap_err();
        assert!(format!("{}", err).contains("Missing <view>"));
    }
}
