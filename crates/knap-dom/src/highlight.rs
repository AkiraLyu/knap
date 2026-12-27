use std::sync::OnceLock;

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();

fn syntax_set() -> &'static SyntaxSet {
    SYNTAX_SET.get_or_init(two_face::syntax::extra_newlines)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightToken<'a> {
    pub text: &'a str,
    pub css_class: Option<&'static str>,
}

/// Highlight `code` using pure-Rust `two-face` TextMate grammars and emit CSS-classed spans
/// so user stylesheets control syntax highlighting colors via `--hl-*` CSS custom properties.
pub fn highlight_code<'a>(lang: Option<&str>, code: &'a str) -> Vec<HighlightToken<'a>> {
    let Some(lang) = lang.filter(|s| !s.is_empty()) else {
        return vec![HighlightToken {
            text: code,
            css_class: None,
        }];
    };

    let ss = syntax_set();
    let Some(syntax) = find_syntax(ss, lang) else {
        return vec![HighlightToken {
            text: code,
            css_class: None,
        }];
    };

    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut tokens: Vec<HighlightToken<'a>> = Vec::with_capacity(code.len() / 6 + 8);

    for line in code.split_inclusive('\n') {
        let Ok(ops) = state.parse_line(line, ss) else {
            push_token(&mut tokens, line, None);
            continue;
        };

        let mut offset = 0usize;
        for (idx, op) in ops {
            if idx > offset && idx <= line.len() {
                let slice = &line[offset..idx];
                let class = classify_scope_stack(&stack);
                push_token(&mut tokens, slice, class);
                offset = idx;
            }
            let _ = stack.apply(&op);
        }

        if offset < line.len() {
            let class = classify_scope_stack(&stack);
            push_token(&mut tokens, &line[offset..], class);
        }
    }

    tokens
}

fn find_syntax<'a>(ss: &'a SyntaxSet, raw: &str) -> Option<&'a SyntaxReference> {
    let lower = raw.to_ascii_lowercase();
    let normalized = match lower.as_str() {
        "rs" | "rust" => "rs",
        "ts" | "typescript" => "ts",
        "tsx" => "tsx",
        "js" | "javascript" => "js",
        "jsx" => "jsx",
        "py" | "python" => "py",
        "sh" | "bash" | "zsh" | "shell" => "sh",
        "yml" | "yaml" => "yaml",
        "toml" => "toml",
        "json" | "jsonc" => "json",
        "md" | "markdown" => "md",
        "c" => "c",
        "cpp" | "c++" | "cxx" | "cc" => "cpp",
        "css" => "css",
        "html" | "htm" => "html",
        "xml" | "svg" => "xml",
        "sql" => "sql",
        "go" | "golang" => "go",
        "nix" => "nix",
        "tex" | "latex" => "tex",
        other => other,
    };

    ss.find_syntax_by_token(normalized)
        .or_else(|| ss.find_syntax_by_token(raw))
        .or_else(|| ss.find_syntax_by_name(raw))
}

fn push_token<'a>(
    out: &mut Vec<HighlightToken<'a>>,
    text: &'a str,
    css_class: Option<&'static str>,
) {
    if text.is_empty() {
        return;
    }
    out.push(HighlightToken { text, css_class });
}

fn classify_scope_stack(stack: &ScopeStack) -> Option<&'static str> {
    // Walk from innermost (most specific) scope outward
    for scope in stack.as_slice().iter().rev() {
        if let Some(cls) = map_scope(*scope) {
            return Some(cls);
        }
    }
    None
}

fn map_scope(scope: Scope) -> Option<&'static str> {
    let s = scope.build_string();
    if s.starts_with("comment") {
        Some("hl-comment")
    } else if s.starts_with("string") {
        Some("hl-string")
    } else if s.starts_with("constant.numeric") {
        Some("hl-number")
    } else if s.starts_with("constant.language") || s.starts_with("constant.character.escape") {
        Some("hl-constant")
    } else if s.starts_with("meta.annotation") || s.starts_with("meta.attribute") {
        Some("hl-attribute")
    } else if s.starts_with("support.macro") || s.starts_with("entity.name.macro") {
        Some("hl-macro")
    } else if s.starts_with("keyword.operator") {
        Some("hl-operator")
    } else if s.starts_with("keyword")
        || s.starts_with("storage.type")
        || s.starts_with("storage.modifier")
    {
        Some("hl-keyword")
    } else if s.starts_with("entity.name.function")
        || s.starts_with("support.function")
        || s.starts_with("variable.function")
    {
        Some("hl-function")
    } else if s.starts_with("entity.name.type")
        || s.starts_with("entity.name.struct")
        || s.starts_with("entity.name.enum")
        || s.starts_with("entity.name.trait")
        || s.starts_with("entity.name.interface")
        || s.starts_with("entity.name.class")
        || s.starts_with("support.type")
    {
        Some("hl-type")
    } else if s.starts_with("entity.name.tag") {
        Some("hl-keyword")
    } else if s.starts_with("entity.other.attribute-name") {
        Some("hl-attribute")
    } else if s.starts_with("punctuation") {
        Some("hl-punctuation")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_rust_into_semantic_css_classes() {
        let code =
            "pub fn main() {\n    // hello\n    let x: usize = 42;\n    println!(\"ok\");\n}\n";
        let tokens = highlight_code(Some("rust"), code);
        assert!(
            tokens
                .iter()
                .any(|t| t.css_class == Some("hl-keyword") && t.text.contains("fn"))
        );
        assert!(
            tokens
                .iter()
                .any(|t| t.css_class == Some("hl-comment") && t.text.contains("hello"))
        );
        assert!(
            tokens
                .iter()
                .any(|t| t.css_class == Some("hl-number") && t.text == "42")
        );
        assert!(
            tokens
                .iter()
                .any(|t| t.css_class == Some("hl-string") && t.text.contains("ok"))
        );
        let reconstructed: String = tokens.iter().map(|t| t.text).collect();
        assert_eq!(reconstructed, code);
    }
}
