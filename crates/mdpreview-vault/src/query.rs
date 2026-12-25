use std::ops::Range;

use mdpreview_ofm::{PropertyValue, QueryBlockData, QueryMatchItem};

use crate::index::{VaultEntry, VaultIndex};

#[derive(Debug, Clone)]
enum QueryClause {
    Tag(String),
    Path(String),
    File(String),
    Property { key: String, val: Option<String> },
    Line(Vec<String>),
    Section(Vec<String>),
    Text(String),
}

#[derive(Debug, Clone)]
struct QueryTerm {
    negated: bool,
    clause: QueryClause,
}

/// Evaluate an Obsidian ` ```query ` embedded search block against `VaultIndex`.
/// Supports `tag:#foo`, `path:dir`, `file:name`, `[prop:val]`, `line:(a b)`,
/// `section:(a b)`, `-negation`, `"quoted phrases"`, bare full-text terms, and `OR`.
pub fn evaluate_query_block(
    query_src: &str,
    vault: &VaultIndex,
    span: Range<usize>,
) -> QueryBlockData {
    let query = query_src.trim().to_string();
    let or_branches = parse_query_branches(&query);

    let mut matches = Vec::new();
    for entry in vault.markdown_entries() {
        let mut snippets = Vec::new();
        let matched = or_branches.is_empty()
            || or_branches
                .iter()
                .any(|branch| eval_and_branch(branch, entry, &mut snippets));

        if matched {
            if snippets.is_empty() {
                if let Some(ref body) = entry.body_text {
                    if let Some(first_line) = first_meaningful_line(body) {
                        snippets.push(first_line);
                    }
                }
            }
            snippets.truncate(2);
            matches.push(QueryMatchItem {
                note_path: entry.rel_path.clone(),
                note_title: entry.title.clone(),
                snippets,
            });
        }
    }

    matches.sort_by(|a, b| a.note_path.cmp(&b.note_path));
    let total_matches = matches.len();
    QueryBlockData {
        query,
        matches,
        total_matches,
        span,
    }
}

fn parse_query_branches(src: &str) -> Vec<Vec<QueryTerm>> {
    let tokens = split_query_tokens(src);
    let mut branches: Vec<Vec<QueryTerm>> = vec![Vec::new()];
    for tok in tokens {
        if tok == "OR" {
            if !branches.last().is_some_and(Vec::is_empty) {
                branches.push(Vec::new());
            }
            continue;
        }
        if let Some(term) = parse_term(&tok) {
            branches.last_mut().unwrap().push(term);
        }
    }
    branches.retain(|b| !b.is_empty());
    branches
}

fn split_query_tokens(src: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quote = false;
    let mut paren_depth = 0usize;
    let mut bracket_depth = 0usize;

    for ch in src.chars() {
        match ch {
            '"' => {
                in_quote = !in_quote;
                cur.push(ch);
            }
            '(' if !in_quote => {
                paren_depth += 1;
                cur.push(ch);
            }
            ')' if !in_quote => {
                paren_depth = paren_depth.saturating_sub(1);
                cur.push(ch);
            }
            '[' if !in_quote => {
                bracket_depth += 1;
                cur.push(ch);
            }
            ']' if !in_quote => {
                bracket_depth = bracket_depth.saturating_sub(1);
                cur.push(ch);
            }
            c if c.is_whitespace() && !in_quote && paren_depth == 0 && bracket_depth == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            other => cur.push(other),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn strip_quotes(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

fn parse_term(raw: &str) -> Option<QueryTerm> {
    let mut s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let negated = if let Some(rest) = s.strip_prefix('-') {
        s = rest;
        true
    } else {
        false
    };
    if s.is_empty() {
        return None;
    }

    let clause = if let Some(rest) = s.strip_prefix("tag:") {
        QueryClause::Tag(strip_quotes(rest).trim_start_matches('#').to_lowercase())
    } else if let Some(rest) = s.strip_prefix("path:") {
        QueryClause::Path(strip_quotes(rest).to_lowercase())
    } else if let Some(rest) = s.strip_prefix("file:") {
        QueryClause::File(strip_quotes(rest).to_lowercase())
    } else if let Some(rest) = s.strip_prefix("line:") {
        let inner = rest.trim().trim_start_matches('(').trim_end_matches(')');
        let terms = split_query_tokens(inner)
            .into_iter()
            .map(|t| strip_quotes(&t).to_lowercase())
            .collect();
        QueryClause::Line(terms)
    } else if let Some(rest) = s.strip_prefix("section:") {
        let inner = rest.trim().trim_start_matches('(').trim_end_matches(')');
        let terms = split_query_tokens(inner)
            .into_iter()
            .map(|t| strip_quotes(&t).to_lowercase())
            .collect();
        QueryClause::Section(terms)
    } else if s.starts_with('[') && s.ends_with(']') && s.len() > 2 {
        let inner = &s[1..s.len() - 1];
        if let Some((k, v)) = inner.split_once(':') {
            QueryClause::Property {
                key: k.trim().to_lowercase(),
                val: Some(strip_quotes(v).to_lowercase()),
            }
        } else {
            QueryClause::Property {
                key: inner.trim().to_lowercase(),
                val: None,
            }
        }
    } else {
        QueryClause::Text(strip_quotes(s).to_lowercase())
    };

    Some(QueryTerm { negated, clause })
}

fn eval_and_branch(branch: &[QueryTerm], entry: &VaultEntry, snippets: &mut Vec<String>) -> bool {
    let mut local_snippets = Vec::new();
    for term in branch {
        let ok = eval_clause(&term.clause, entry, &mut local_snippets);
        let pass = if term.negated { !ok } else { ok };
        if !pass {
            return false;
        }
    }
    snippets.extend(local_snippets);
    true
}

fn eval_clause(clause: &QueryClause, entry: &VaultEntry, snippets: &mut Vec<String>) -> bool {
    match clause {
        QueryClause::Tag(want) => entry.tags.iter().any(|t| {
            let tl = t.to_lowercase();
            tl == *want || tl.starts_with(&format!("{want}/"))
        }),
        QueryClause::Path(want) => entry.rel_lower.contains(want),
        QueryClause::File(want) => entry.file_name_lower.contains(want),
        QueryClause::Property { key, val } => entry.properties.iter().any(|(k, v)| {
            if k.to_lowercase() != *key {
                return false;
            }
            match val {
                None => true,
                Some(want_v) => prop_to_lower(v).contains(want_v),
            }
        }),
        QueryClause::Line(terms) => {
            let Some(ref body) = entry.body_text else {
                return false;
            };
            for line in body.lines() {
                let low = line.to_lowercase();
                if terms.iter().all(|t| low.contains(t)) {
                    snippets.push(trim_snippet(line));
                    return true;
                }
            }
            false
        }
        QueryClause::Section(terms) => {
            let Some(ref body) = entry.body_text else {
                return false;
            };
            let mut cur_section = String::new();
            let mut found = false;
            for line in body.lines() {
                if line.starts_with('#') && !cur_section.is_empty() {
                    let low = cur_section.to_lowercase();
                    if terms.iter().all(|t| low.contains(t)) {
                        snippets.push(trim_snippet(cur_section.lines().next().unwrap_or("")));
                        found = true;
                        break;
                    }
                    cur_section.clear();
                }
                cur_section.push_str(line);
                cur_section.push('\n');
            }
            if !found && !cur_section.is_empty() {
                let low = cur_section.to_lowercase();
                if terms.iter().all(|t| low.contains(t)) {
                    snippets.push(trim_snippet(cur_section.lines().next().unwrap_or("")));
                    found = true;
                }
            }
            found
        }
        QueryClause::Text(needle) => {
            if entry.title.to_lowercase().contains(needle) {
                return true;
            }
            let Some(ref body) = entry.body_text else {
                return false;
            };
            for line in body.lines() {
                if line.trim_start().starts_with("---") {
                    continue;
                }
                if line.to_lowercase().contains(needle) {
                    snippets.push(trim_snippet(line));
                    return true;
                }
            }
            false
        }
    }
}

fn prop_to_lower(v: &PropertyValue) -> String {
    match v {
        PropertyValue::Text(s) => s.to_lowercase(),
        PropertyValue::Number(n) => format!("{n}"),
        PropertyValue::Bool(b) => b.to_string(),
        PropertyValue::List(items) => items.join(", ").to_lowercase(),
        PropertyValue::Null => String::new(),
    }
}

fn first_meaningful_line(body: &str) -> Option<String> {
    let mut in_fm = false;
    for (idx, line) in body.lines().enumerate() {
        let t = line.trim();
        if idx == 0 && t == "---" {
            in_fm = true;
            continue;
        }
        if in_fm {
            if t == "---" {
                in_fm = false;
            }
            continue;
        }
        if t.is_empty() || t.starts_with('#') || t.starts_with("![[") {
            continue;
        }
        return Some(trim_snippet(t));
    }
    None
}

fn trim_snippet(line: &str) -> String {
    let clean = line.trim().replace("**", "").replace("`", "");
    let chars: Vec<char> = clean.chars().collect();
    if chars.len() > 110 {
        let mut s: String = chars[..108].iter().collect();
        s.push('…');
        s
    } else {
        clean
    }
}
