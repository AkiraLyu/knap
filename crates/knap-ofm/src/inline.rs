use crate::ast::{FootnoteDef, OfmBlock, OfmInline};

/// State for tracking inline footnotes `^[...]` and footnote numbering.
pub struct InlineContext {
    pub next_footnote_num: usize,
    pub label_to_num: std::collections::HashMap<String, usize>,
    pub inline_footnotes: Vec<FootnoteDef>,
}

impl Default for InlineContext {
    fn default() -> Self {
        Self {
            next_footnote_num: 1,
            label_to_num: std::collections::HashMap::new(),
            inline_footnotes: Vec::new(),
        }
    }
}

impl InlineContext {
    pub fn assign_number(&mut self, label: &str) -> usize {
        if let Some(&num) = self.label_to_num.get(label) {
            num
        } else {
            let num = self.next_footnote_num;
            self.next_footnote_num += 1;
            self.label_to_num.insert(label.to_string(), num);
            num
        }
    }
}

/// Expand Obsidian-specific inline syntax inside plain text runs:
/// - `%%hidden comments%%`
/// - `![[embed|alias]]` and `[[wikilink|alias]]`
/// - `==highlight==`
/// - `^[inline footnote]`
/// - `#nested/tag`
pub fn expand_ofm_inlines(inlines: Vec<OfmInline>, ctx: &mut InlineContext) -> Vec<OfmInline> {
    let mut out = Vec::with_capacity(inlines.len());
    for node in inlines {
        match node {
            OfmInline::Text(text) => {
                parse_ofm_text(&text, ctx, &mut out);
            }
            OfmInline::Emphasis(c) => out.push(OfmInline::Emphasis(expand_ofm_inlines(c, ctx))),
            OfmInline::Strong(c) => out.push(OfmInline::Strong(expand_ofm_inlines(c, ctx))),
            OfmInline::Strikethrough(c) => {
                out.push(OfmInline::Strikethrough(expand_ofm_inlines(c, ctx)))
            }
            OfmInline::Highlight(c) => out.push(OfmInline::Highlight(expand_ofm_inlines(c, ctx))),
            OfmInline::Link {
                dest,
                title,
                children,
            } => out.push(OfmInline::Link {
                dest,
                title,
                children: expand_ofm_inlines(children, ctx),
            }),
            other => out.push(other),
        }
    }
    out
}

fn push_text(out: &mut Vec<OfmInline>, s: &str) {
    if s.is_empty() {
        return;
    }
    if let Some(OfmInline::Text(prev)) = out.last_mut() {
        prev.push_str(s);
    } else {
        out.push(OfmInline::Text(s.to_string()));
    }
}

fn parse_ofm_text(text: &str, ctx: &mut InlineContext, out: &mut Vec<OfmInline>) {
    let bytes = text.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut plain_start = 0;

    while i < len {
        // 1. Escaped special sequences
        if bytes[i] == b'\\' && i + 1 < len {
            let next = bytes[i + 1];
            if matches!(next, b'[' | b']' | b'=' | b'%' | b'#' | b'^' | b'!') {
                push_text(out, &text[plain_start..i]);
                push_text(out, &text[i + 1..i + 2]);
                i += 2;
                plain_start = i;
                continue;
            }
        }

        // 2. Obsidian inline comments %%...%%
        if bytes[i] == b'%' && i + 1 < len && bytes[i + 1] == b'%' {
            if let Some(rel_end) = text[i + 2..].find("%%") {
                push_text(out, &text[plain_start..i]);
                i = i + 2 + rel_end + 2;
                plain_start = i;
                continue;
            }
        }

        // 3. Embed ![[...]] or Wikilink [[...]]
        if (bytes[i] == b'!' && i + 2 < len && bytes[i + 1] == b'[' && bytes[i + 2] == b'[')
            || (bytes[i] == b'[' && i + 1 < len && bytes[i + 1] == b'[')
        {
            let embed = bytes[i] == b'!';
            let content_start = if embed { i + 3 } else { i + 2 };
            if let Some(rel_end) = text[content_start..].find("]]") {
                let inner = &text[content_start..content_start + rel_end];
                if !inner.is_empty() && !inner.contains('\n') {
                    push_text(out, &text[plain_start..i]);
                    out.push(parse_wikilink(inner, embed));
                    i = content_start + rel_end + 2;
                    plain_start = i;
                    continue;
                }
            }
        }

        // 4. Highlight ==...==
        if bytes[i] == b'=' && i + 1 < len && bytes[i + 1] == b'=' {
            if let Some(rel_end) = text[i + 2..].find("==") {
                let inner = &text[i + 2..i + 2 + rel_end];
                if !inner.is_empty() && !inner.starts_with(' ') && !inner.ends_with(' ') {
                    push_text(out, &text[plain_start..i]);
                    let mut sub = Vec::new();
                    parse_ofm_text(inner, ctx, &mut sub);
                    out.push(OfmInline::Highlight(sub));
                    i = i + 2 + rel_end + 2;
                    plain_start = i;
                    continue;
                }
            }
        }

        // 5. Inline footnote ^[content]
        if bytes[i] == b'^' && i + 1 < len && bytes[i + 1] == b'[' {
            if let Some(end_idx) = find_matching_bracket(text, i + 1) {
                let inner = &text[i + 2..end_idx];
                if !inner.is_empty() {
                    push_text(out, &text[plain_start..i]);
                    let label = format!("__inline_{}", ctx.inline_footnotes.len() + 1);
                    let number = ctx.assign_number(&label);
                    let mut sub = Vec::new();
                    parse_ofm_text(inner, ctx, &mut sub);
                    ctx.inline_footnotes.push(FootnoteDef {
                        label: label.clone(),
                        number,
                        blocks: vec![OfmBlock::Paragraph {
                            content: sub,
                            block_id: None,
                            span: 0..0,
                        }],
                    });
                    out.push(OfmInline::FootnoteRef { label, number });
                    i = end_idx + 1;
                    plain_start = i;
                    continue;
                }
            }
        }

        // 6. Obsidian tag #nested/tag (preceded by start or whitespace/punctuation)
        if bytes[i] == b'#' {
            let valid_boundary = i == 0
                || text[..i].chars().next_back().is_some_and(|c| {
                    c.is_whitespace()
                        || matches!(
                            c,
                            '(' | '[' | ',' | ';' | ':' | '，' | '、' | '（' | '；' | '：' | '。'
                        )
                });
            if valid_boundary && i + 1 < len {
                let rest = &text[i + 1..];
                let tag_len = scan_tag(rest);
                if tag_len > 0 {
                    let tag = &rest[..tag_len];
                    // Exclude pure numbers (like #123) and hex colors (#ff00aa)
                    let has_non_digit = tag.chars().any(|c| !c.is_ascii_digit());
                    let is_hex_color = (tag.len() == 3 || tag.len() == 6 || tag.len() == 8)
                        && tag.chars().all(|c| c.is_ascii_hexdigit());
                    if has_non_digit && !is_hex_color {
                        push_text(out, &text[plain_start..i]);
                        out.push(OfmInline::Tag(tag.to_string()));
                        i = i + 1 + tag_len;
                        plain_start = i;
                        continue;
                    }
                }
            }
        }

        let ch_len = text[i..].chars().next().map_or(1, char::len_utf8);
        i += ch_len;
    }

    push_text(out, &text[plain_start..]);
}

fn find_matching_bracket(text: &str, open_idx: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut i = open_idx;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'[' {
            depth += 1;
        } else if bytes[i] == b']' {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn scan_tag(s: &str) -> usize {
    let mut len = 0;
    for (idx, ch) in s.char_indices() {
        if ch.is_alphanumeric() || matches!(ch, '_' | '-' | '/') {
            len = idx + ch.len_utf8();
        } else {
            break;
        }
    }
    while s[..len].ends_with('/') {
        len -= 1;
    }
    len
}

/// Parse `target#subpath|alias` (supporting escaped `\|` from GFM tables and image sizing `|300x200`).
pub fn parse_wikilink(inner: &str, embed: bool) -> OfmInline {
    // Support both unescaped `|` and table-escaped `\|`
    let (target_part, alias_part) = if let Some(pos) = inner.find("\\|") {
        (&inner[..pos], Some(&inner[pos + 2..]))
    } else if let Some(pos) = inner.find('|') {
        (&inner[..pos], Some(&inner[pos + 1..]))
    } else {
        (inner, None)
    };

    let (target, subpath) = if let Some(hash_pos) = target_part.find('#') {
        (
            target_part[..hash_pos].trim().to_string(),
            Some(target_part[hash_pos + 1..].trim().to_string()),
        )
    } else {
        (target_part.trim().to_string(), None)
    };

    let (alias, width, height) = if let Some(a) = alias_part {
        let trimmed = a.trim();
        if let Some((w, h)) = parse_image_dimensions(trimmed) {
            (None, Some(w), h)
        } else if trimmed.is_empty() {
            (None, None, None)
        } else {
            (Some(trimmed.to_string()), None, None)
        }
    } else {
        (None, None, None)
    };

    OfmInline::Wikilink {
        target,
        subpath,
        alias,
        embed,
        width,
        height,
        resolved: true,
    }
}

/// Parse Obsidian image sizing specifiers: `300` or `300x200`.
pub fn parse_image_dimensions(spec: &str) -> Option<(u32, Option<u32>)> {
    if let Some((w_str, h_str)) = spec.split_once('x').or_else(|| spec.split_once('X')) {
        let w = w_str.trim().parse::<u32>().ok()?;
        let h = h_str.trim().parse::<u32>().ok()?;
        Some((w, Some(h)))
    } else {
        let w = spec.trim().parse::<u32>().ok()?;
        Some((w, None))
    }
}
