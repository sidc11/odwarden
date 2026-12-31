//! Colours code. Everything that comes out is escaped here.

use std::sync::LazyLock;

use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(SyntaxSet::load_defaults_newlines);

/// Longer code is shown without colours, so that a page never takes long.
const MAX_LINES: usize = 3000;

/// The first scope that fits decides about the class.
const CLASSES: [(&str, &str); 10] = [
    ("comment", "comment"),
    ("string", "string"),
    ("constant", "number"),
    ("keyword.operator", ""),
    ("keyword", "keyword"),
    ("storage", "keyword"),
    ("entity.other.attribute-name", "name"),
    ("entity.name", "name"),
    ("support", "name"),
    ("variable.language", "keyword"),
];

pub struct Highlighter {
    syntax: Option<&'static SyntaxReference>,
    left: usize,
}

/// The position in one version of a file.
#[derive(Clone)]
pub struct State {
    parser: ParseState,
    scopes: ScopeStack,
}

impl Highlighter {
    pub fn new(path: &str) -> Self {
        let extension = path.rsplit('.').next().unwrap_or_default().to_lowercase();
        let known = match extension.as_str() {
            "scss" | "less" => "css",
            "mjs" | "ts" => "js",
            "svg" => "xml",
            other => other,
        };
        Self {
            syntax: SYNTAXES.find_syntax_by_extension(known),
            left: MAX_LINES,
        }
    }

    pub fn start(&self) -> Option<State> {
        self.syntax.map(|syntax| State {
            parser: ParseState::new(syntax),
            scopes: ScopeStack::new(),
        })
    }

    /// One line as HTML.
    pub fn line(&mut self, state: &mut Option<State>, text: &str) -> String {
        self.left = self.left.saturating_sub(1);
        if self.left == 0 {
            *state = None;
        }
        let Some(current) = state else {
            return escape(text);
        };
        let source = format!("{text}\n");
        let Ok(parsed) = current.parser.parse_line(&source, &SYNTAXES) else {
            *state = None;
            return escape(text);
        };
        let mut out = String::new();
        let mut start = 0;
        for (end, change) in parsed {
            add(&mut out, &text[start..end.min(text.len())], &current.scopes);
            start = end.min(text.len());
            if current.scopes.apply(&change).is_err() {
                *state = None;
                out.push_str(&escape(&text[start..]));
                return out;
            }
        }
        add(&mut out, &text[start..], &current.scopes);
        out
    }
}

fn add(out: &mut String, text: &str, scopes: &ScopeStack) {
    if text.is_empty() {
        return;
    }
    let class = scopes.as_slice().iter().rev().find_map(|scope| {
        let name = scope.build_string();
        CLASSES
            .iter()
            .find(|(start, _)| name.starts_with(start))
            .map(|(_, class)| *class)
    });
    match class.filter(|class| !class.is_empty()) {
        Some(class) => {
            out.push_str("<span class=\"c-");
            out.push_str(class);
            out.push_str("\">");
            out.push_str(&escape(text));
            out.push_str("</span>");
        }
        None => out.push_str(&escape(text)),
    }
}

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn html(path: &str, text: &str) -> String {
        let mut highlighter = Highlighter::new(path);
        let mut state = highlighter.start();
        let lines = text.lines().map(|line| highlighter.line(&mut state, line));
        lines.collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn code_is_coloured_and_escaped() {
        let python = html("a.py", "def f():\n    return '<script>' # <b>");
        assert!(
            python.contains("<span class=\"c-keyword\">def</span>"),
            "{python}"
        );
        assert!(python.contains("&lt;script&gt;"), "{python}");
        assert!(python.contains("c-comment"), "{python}");
    }

    #[test]
    fn no_text_becomes_a_tag_in_any_language() {
        let nasty = "<script>alert('1')</script> \"&<img src=x onerror=alert(1)> é <!-- <b> -->";
        let tags = regex::Regex::new(r#"<span class="c-[a-z]+">|</span>"#).unwrap();
        for path in [
            "a.py", "a.xml", "a.js", "a.scss", "a.csv", "a.json", "a", "a.html",
        ] {
            let out = html(path, &format!("{nasty}\n{nasty}"));
            let rest = tags.replace_all(&out, "");
            assert!(!rest.contains(['<', '>', '"', '\'']), "{path}: {out}");
            assert_eq!(rest, escape(&format!("{nasty}\n{nasty}")), "{path}");
        }
    }
}
