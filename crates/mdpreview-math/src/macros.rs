use std::collections::HashMap;

#[derive(Debug, Clone)]
struct MacroDef {
    arity: usize,
    body: String,
}

/// Lightweight TeX macro environment supporting `\newcommand`, `\renewcommand`, and `\def`
/// commonly used across Obsidian / MathJax notes.
#[derive(Debug, Clone, Default)]
pub struct MacroEnv {
    defs: HashMap<String, MacroDef>,
}

impl MacroEnv {
    pub fn new() -> Self {
        let mut env = Self::default();
        // Common MathJax convenience aliases mapped cleanly for `latex-rust`
        env.insert("\\R", 0, "\\mathbb{R}");
        env.insert("\\N", 0, "\\mathbb{N}");
        env.insert("\\Z", 0, "\\mathbb{Z}");
        env.insert("\\Q", 0, "\\mathbb{Q}");
        env.insert("\\C", 0, "\\mathbb{C}");
        env
    }

    pub fn insert(&mut self, name: &str, arity: usize, body: &str) {
        self.defs.insert(
            name.to_string(),
            MacroDef {
                arity,
                body: body.to_string(),
            },
        );
    }

    /// Extract any `\newcommand` / `\renewcommand` / `\def` definitions from `latex`
    /// into this environment and return the remaining expanded math expression.
    pub fn process_and_expand(&mut self, input: &str) -> String {
        let stripped = self.extract_definitions(input);
        self.expand(&stripped, 0)
    }

    fn extract_definitions(&mut self, input: &str) -> String {
        let mut out = String::with_capacity(input.len());
        let bytes = input.as_bytes();
        let len = bytes.len();
        let mut i = 0;

        while i < len {
            if input[i..].starts_with("\\newcommand") || input[i..].starts_with("\\renewcommand") {
                let kw_len = if input[i..].starts_with("\\newcommand") {
                    "\\newcommand".len()
                } else {
                    "\\renewcommand".len()
                };
                if let Some((name, arity, body, next_i)) = parse_newcommand(input, i + kw_len) {
                    self.insert(&name, arity, &body);
                    i = next_i;
                    continue;
                }
            } else if input[i..].starts_with("\\def\\") {
                if let Some((name, body, next_i)) = parse_def(input, i + "\\def".len()) {
                    self.insert(&name, 0, &body);
                    i = next_i;
                    continue;
                }
            }
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
        out
    }

    fn expand(&self, input: &str, depth: usize) -> String {
        if depth >= 6 || self.defs.is_empty() {
            return input.to_string();
        }
        let mut out = String::with_capacity(input.len());
        let bytes = input.as_bytes();
        let len = bytes.len();
        let mut i = 0;
        let mut changed = false;

        while i < len {
            if bytes[i] == b'\\' && i + 1 < len && bytes[i + 1].is_ascii_alphabetic() {
                let mut j = i + 1;
                while j < len && bytes[j].is_ascii_alphabetic() {
                    j += 1;
                }
                let cmd = &input[i..j];
                if let Some(def) = self.defs.get(cmd) {
                    if def.arity == 0 {
                        out.push_str(&def.body);
                        i = j;
                        changed = true;
                        continue;
                    } else if let Some((args, next_i)) = read_n_args(input, j, def.arity) {
                        let mut replaced = def.body.clone();
                        for (idx, arg) in args.iter().enumerate() {
                            replaced = replaced.replace(&format!("#{}", idx + 1), arg);
                        }
                        out.push_str(&replaced);
                        i = next_i;
                        changed = true;
                        continue;
                    }
                }
                out.push_str(cmd);
                i = j;
                continue;
            }
            let ch = input[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }

        if changed {
            self.expand(&out, depth + 1)
        } else {
            out
        }
    }
}

fn skip_ws(s: &str, mut i: usize) -> usize {
    while i < s.len() && s.as_bytes()[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn read_braced(s: &str, start: usize) -> Option<(String, usize)> {
    let i = skip_ws(s, start);
    if !s[i..].starts_with('{') {
        return None;
    }
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut pos = i;
    while pos < bytes.len() {
        if bytes[pos] == b'\\' {
            pos += 2;
            continue;
        }
        if bytes[pos] == b'{' {
            depth += 1;
        } else if bytes[pos] == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some((s[i + 1..pos].to_string(), pos + 1));
            }
        }
        pos += 1;
    }
    None
}

fn read_n_args(s: &str, mut pos: usize, n: usize) -> Option<(Vec<String>, usize)> {
    let mut args = Vec::with_capacity(n);
    for _ in 0..n {
        pos = skip_ws(s, pos);
        if let Some((arg, next)) = read_braced(s, pos) {
            args.push(arg);
            pos = next;
        } else if pos < s.len() {
            let ch = s[pos..].chars().next()?;
            args.push(ch.to_string());
            pos += ch.len_utf8();
        } else {
            return None;
        }
    }
    Some((args, pos))
}

fn parse_newcommand(s: &str, pos: usize) -> Option<(String, usize, String, usize)> {
    let (name_raw, mut cur) = read_braced(s, pos)?;
    let name = name_raw.trim().to_string();
    cur = skip_ws(s, cur);
    let mut arity = 0usize;
    if s[cur..].starts_with('[') {
        let close = s[cur..].find(']')?;
        arity = s[cur + 1..cur + close].trim().parse::<usize>().ok()?;
        cur += close + 1;
    }
    let (body, next) = read_braced(s, cur)?;
    Some((name, arity, body, next))
}

fn parse_def(s: &str, pos: usize) -> Option<(String, String, usize)> {
    let bytes = s.as_bytes();
    if pos >= bytes.len() || bytes[pos] != b'\\' {
        return None;
    }
    let mut j = pos + 1;
    while j < bytes.len() && bytes[j].is_ascii_alphabetic() {
        j += 1;
    }
    let name = s[pos..j].to_string();
    let (body, next) = read_braced(s, j)?;
    Some((name, body, next))
}
