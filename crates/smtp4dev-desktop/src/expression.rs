//! JavaScript expression editor helpers: syntax highlighting and completion.

use gpui_fluent_ui::base::input::{
    FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter,
};
use gpui_fluent_ui::{HighlightStyle, SharedString};
use std::ops::Range;

#[derive(Clone, Debug)]
pub struct ExpressionSuggestion {
    pub label: String,
    pub insert: String,
    pub detail: String,
    pub prefix_len: usize,
}

impl ExpressionSuggestion {
    pub fn new(label: &str, detail: &str, _documentation: &str) -> Self {
        Self {
            label: label.to_string(),
            insert: label.to_string(),
            detail: detail.to_string(),
            prefix_len: 0,
        }
    }
}

/// The JSON-safe completion list used by the expression editor. The completion
/// engine is intentionally small and local, mirroring the old Ace editor's
/// live autocompletion of variables, keywords, helper functions and common
/// string/array methods.
pub fn suggestions_for_expression(
    expression_type: &str,
    value: &str,
    cursor: usize,
) -> (String, usize, Vec<ExpressionSuggestion>) {
    let cursor = clamp_boundary(value, cursor.min(value.len()));
    let start = value[..cursor]
        .char_indices()
        .rev()
        .take_while(|(_, c)| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '$'))
        .last()
        .map(|(i, _)| i)
        .unwrap_or(cursor);
    let prefix = &value[start..cursor];
    if prefix.is_empty() {
        return (String::new(), 0, Vec::new());
    }
    let lower_prefix = prefix.to_ascii_lowercase();
    let mut candidates: Vec<ExpressionSuggestion> = Vec::new();
    let mut push = |label: &str, detail: &str, doc: &str| {
        if candidates.iter().any(|c| c.label == label) {
            return;
        }
        candidates.push(ExpressionSuggestion::new(label, detail, doc));
    };

    for keyword in [
        "true", "false", "null", "undefined", "return", "if", "else", "for", "while",
        "function", "let", "const", "var", "new", "typeof", "instanceof", "in", "of", "this",
    ] {
        push(keyword, "keyword", "JavaScript keyword");
    }
    for var in smtp4dev_expr_help::top_level_variables(expression_type) {
        push(var.name, var.ty, var.description);
        for prop in var.properties {
            let full = format!("{}.{}", var.name, prop.name);
            push(&full, prop.ty, prop.description);
        }
    }
    for var in smtp4dev_expr_help::available_variables(expression_type) {
        push(var.name, var.ty, var.description);
    }
    for func in smtp4dev_expr_help::standard_api_functions() {
        push(func.name, func.returns, func.description);
    }
    for (name, detail, doc) in [
        ("includes()", "boolean", "Check if a string or array contains a value"),
        ("startsWith()", "boolean", "Check if a string starts with a prefix"),
        ("endsWith()", "boolean", "Check if a string ends with a suffix"),
        ("match()", "RegExpMatchArray", "Match against a regular expression"),
        ("replace()", "string", "Replace a substring or regular expression match"),
        ("toLowerCase()", "string", "Convert a string to lower case"),
        ("toUpperCase()", "string", "Convert a string to upper case"),
        ("trim()", "string", "Remove whitespace from both ends"),
    ] {
        push(name, detail, doc);
    }

    let prefix_len = prefix.len();
    let mut filtered: Vec<ExpressionSuggestion> = candidates
        .into_iter()
        .filter(|c| c.label.to_ascii_lowercase().starts_with(&lower_prefix))
        .take(12)
        .collect();
    for item in &mut filtered {
        item.prefix_len = prefix_len;
    }
    (prefix.to_string(), prefix_len, filtered)
}

fn clamp_boundary(value: &str, mut offset: usize) -> usize {
    while offset > 0 && !value.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

fn js_keywords() -> &'static [&'static str] {
    &[
        "true", "false", "null", "undefined", "return", "if", "else", "for", "while",
        "function", "let", "const", "var", "new", "typeof", "instanceof", "in", "of", "this",
    ]
}

#[derive(Clone, Debug, Default)]
pub struct JavaScriptHighlighter {
    spans: Vec<(Range<usize>, &'static str)>,
}

impl JavaScriptHighlighter {
    pub fn new() -> Self {
        Self::default()
    }

    fn rebuild(&mut self, text: &str) {
        let mut spans: Vec<(Range<usize>, &'static str)> = Vec::new();
        let bytes = text.as_bytes();
        let mut i = 0;
        let mut default_start = 0;
        let flush_default = |spans: &mut Vec<(Range<usize>, &'static str)>, start: usize, end: usize| {
            if start < end {
                spans.push((start..end, "default"));
            }
        };
        while i < bytes.len() {
            let b = bytes[i];
            let token = if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                let start = i;
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                Some((start, i, "comment"))
            } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                let start = i;
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
                Some((start, i, "comment"))
            } else if matches!(b, b'\'' | b'"' | b'`') {
                let quote = b;
                let start = i;
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i = (i + 2).min(bytes.len());
                    } else if bytes[i] == quote {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
                Some((start, i, "string"))
            } else if b.is_ascii_digit() {
                let start = i;
                i += 1;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.' || bytes[i] == b'_') {
                    i += 1;
                }
                Some((start, i, "number"))
            } else if b.is_ascii_alphabetic() || b == b'_' || b == b'$' {
                let start = i;
                i += 1;
                while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'$') {
                    i += 1;
                }
                let word = &text[start..i];
                let kind = if js_keywords().contains(&word) {
                    "keyword"
                } else {
                    let mut j = i;
                    while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                        j += 1;
                    }
                    if j < bytes.len() && bytes[j] == b'(' {
                        "function"
                    } else {
                        "default"
                    }
                };
                Some((start, i, kind))
            } else if matches!(b, b'(' | b')' | b'{' | b'}' | b'[' | b']' | b',' | b';' | b':' | b'.' | b'?' | b'+' | b'-' | b'*' | b'/' | b'%' | b'=' | b'<' | b'>' | b'!' | b'&' | b'|') {
                let start = i;
                i += 1;
                Some((start, i, "punctuation"))
            } else {
                if default_start < i {
                    flush_default(&mut spans, default_start, i);
                }
                i += 1;
                default_start = i;
                None
            };
            if let Some((start, end, kind)) = token {
                if default_start < start {
                    flush_default(&mut spans, default_start, start);
                }
                if kind != "default" {
                    spans.push((start..end, kind));
                }
                default_start = end;
            }
        }
        if default_start < bytes.len() {
            flush_default(&mut spans, default_start, bytes.len());
        }
        self.spans = spans;
    }
}

impl InputHighlighter for JavaScriptHighlighter {
    fn language(&self) -> SharedString {
        "javascript".into()
    }

    fn update(
        &mut self,
        _edit: Option<InputEdit>,
        text: &gpui_fluent_ui::base::input::Rope,
        _folding: bool,
        _window: &mut gpui_fluent_ui::Window,
        _cx: &mut gpui_fluent_ui::Context<gpui_fluent_ui::component::EditorState>,
    ) {
        self.rebuild(&text.to_string());
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut out = Vec::new();
        let start = range.start;
        let end = range.end;
        if start >= end {
            return out;
        }
        let mut cursor = start;
        for (span, kind) in &self.spans {
            let from = span.start.max(start);
            let to = span.end.min(end);
            if from >= to {
                continue;
            }
            if cursor < from {
                out.push((cursor..from, HighlightStyle::default()));
            }
            let style = if *kind == "default" {
                HighlightStyle::default()
            } else {
                resolver.style(kind).unwrap_or_default()
            };
            out.push((from..to, style));
            cursor = to;
            if cursor >= end {
                break;
            }
        }
        if cursor < end {
            out.push((cursor..end, HighlightStyle::default()));
        }
        out
    }

    fn fold_ranges(&self, _text: &gpui_fluent_ui::base::input::Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}
