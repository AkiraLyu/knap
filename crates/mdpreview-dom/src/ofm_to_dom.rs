use std::collections::HashSet;

use mdpreview_ofm::{
    CalloutFold, OfmBlock, OfmDocument, OfmInline, PropertyValue, TableAlign,
};

use crate::node::{DomTree, NodeId};

pub fn build_dom_from_ofm(
    doc: &OfmDocument,
    dark_mode: bool,
    collapsed_callouts: &HashSet<usize>,
) -> DomTree {
    let mut tree = DomTree::new();
    let body_id = tree.body_id;
    tree.add_class(body_id, if dark_mode { "theme-dark" } else { "theme-light" });

    let article = tree.alloc_element("article");
    tree.add_class(article, "markdown-preview-view");
    tree.add_class(article, "markdown-rendered");
    for cls in &doc.frontmatter.cssclasses {
        tree.add_class(article, cls);
    }
    tree.append_child(body_id, article);

    // Optional YAML Frontmatter Properties card
    if !doc.frontmatter.properties.is_empty() {
        let panel = tree.alloc_element("section");
        tree.add_class(panel, "frontmatter-panel");
        for (key, val) in &doc.frontmatter.properties {
            let row = tree.alloc_element("div");
            tree.add_class(row, "frontmatter-row");
            let formatted = match val {
                PropertyValue::Text(s) => s.clone(),
                PropertyValue::Number(n) => format!("{n}"),
                PropertyValue::Bool(b) => b.to_string(),
                PropertyValue::List(items) => items.join(", "),
                PropertyValue::Null => "null".to_string(),
            };
            let t = tree.alloc_text(format!("{key}: {formatted}"));
            tree.append_child(row, t);
            tree.append_child(panel, row);
        }
        tree.append_child(article, panel);
    }

    let mut callout_counter = 0usize;
    for block in &doc.blocks {
        append_block(
            &mut tree,
            article,
            block,
            &mut callout_counter,
            collapsed_callouts,
        );
    }

    if !doc.footnotes.is_empty() {
        let fn_sec = tree.alloc_element("section");
        tree.add_class(fn_sec, "footnotes");
        for fdef in &doc.footnotes {
            let item = tree.alloc_element("div");
            tree.add_class(item, "footnote-item");
            let prefix = tree.alloc_text(format!("[{}] ", fdef.number));
            tree.append_child(item, prefix);
            for b in &fdef.blocks {
                match b {
                    OfmBlock::Paragraph { content, .. } => {
                        append_inlines(&mut tree, item, content);
                    }
                    other => append_block(
                        &mut tree,
                        item,
                        other,
                        &mut callout_counter,
                        collapsed_callouts,
                    ),
                }
            }
            tree.append_child(fn_sec, item);
        }
        tree.append_child(article, fn_sec);
    }

    tree
}

fn append_block(
    tree: &mut DomTree,
    parent: NodeId,
    block: &OfmBlock,
    callout_counter: &mut usize,
    collapsed_callouts: &HashSet<usize>,
) {
    match block {
        OfmBlock::Heading {
            level,
            slug,
            content,
            block_id,
            ..
        } => {
            let tag = match level {
                1 => "h1",
                2 => "h2",
                3 => "h3",
                4 => "h4",
                5 => "h5",
                _ => "h6",
            };
            let h = tree.alloc_element(tag);
            tree.set_attr(h, "id", slug.as_str());
            if let Some(el) = tree.node_mut(h).as_element_mut() {
                el.anchor_id = Some(slug.clone());
            }
            if let Some(bid) = block_id {
                tree.set_attr(h, "data-block-id", bid.as_str());
            }
            append_inlines(tree, h, content);
            tree.append_child(parent, h);
        }
        OfmBlock::Paragraph {
            content, block_id, ..
        } => {
            let p = tree.alloc_element("p");
            if let Some(bid) = block_id {
                tree.set_attr(p, "data-block-id", bid.as_str());
                if let Some(el) = tree.node_mut(p).as_element_mut() {
                    el.anchor_id = Some(format!("^{bid}"));
                }
            }
            append_inlines(tree, p, content);
            tree.append_child(parent, p);
        }
        OfmBlock::BlockQuote { children, .. } => {
            let bq = tree.alloc_element("blockquote");
            for child in children {
                append_block(tree, bq, child, callout_counter, collapsed_callouts);
            }
            tree.append_child(parent, bq);
        }
        OfmBlock::Callout {
            callout_type,
            fold,
            title,
            children,
            ..
        } => {
            let cid = *callout_counter;
            *callout_counter += 1;

            let is_collapsed = match fold {
                CalloutFold::Collapsed => !collapsed_callouts.contains(&cid),
                CalloutFold::Expanded => collapsed_callouts.contains(&cid),
                CalloutFold::None => false,
            };

            let div = tree.alloc_element("div");
            tree.add_class(div, "callout");
            tree.set_attr(div, "data-callout", callout_type.as_str());
            tree.set_attr(
                div,
                "data-callout-fold",
                match fold {
                    CalloutFold::None => "none",
                    CalloutFold::Expanded => "expanded",
                    CalloutFold::Collapsed => "collapsed",
                },
            );

            let title_div = tree.alloc_element("div");
            tree.add_class(title_div, "callout-title");
            if *fold != CalloutFold::None {
                if let Some(el) = tree.node_mut(title_div).as_element_mut() {
                    el.callout_toggle_id = Some(cid);
                }
            }
            let icon = callout_glyph(callout_type);
            let fold_indicator = match fold {
                CalloutFold::None => "",
                _ if is_collapsed => "▸ ",
                _ => "▾ ",
            };
            let prefix = tree.alloc_text(format!("{fold_indicator}{icon} "));
            tree.append_child(title_div, prefix);
            append_inlines(tree, title_div, title);
            tree.append_child(div, title_div);

            if !children.is_empty() {
                let content_div = tree.alloc_element("div");
                tree.add_class(content_div, "callout-content");
                if is_collapsed {
                    tree.set_attr(content_div, "data-collapsed", "true");
                }
                for child in children {
                    append_block(tree, content_div, child, callout_counter, collapsed_callouts);
                }
                tree.append_child(div, content_div);
            }
            tree.append_child(parent, div);
        }
        OfmBlock::List {
            ordered_start,
            items,
            ..
        } => {
            let tag = if ordered_start.is_some() { "ol" } else { "ul" };
            let list = tree.alloc_element(tag);
            for (idx, item) in items.iter().enumerate() {
                let li = tree.alloc_element("li");
                let bullet = if let Some(task_ch) = item.task {
                    tree.add_class(li, "task-list-item");
                    tree.set_attr(li, "data-task", task_ch.to_string());
                    match task_ch {
                        ' ' => "☐ ".to_string(),
                        'x' | 'X' => "☑ ".to_string(),
                        '/' => "◐ ".to_string(),
                        '-' => "☒ ".to_string(),
                        '?' => "❓ ".to_string(),
                        '!' => "❗ ".to_string(),
                        other => format!("[{other}] "),
                    }
                } else if let Some(start) = ordered_start {
                    format!("{}. ", start + idx as u64)
                } else {
                    "• ".to_string()
                };

                for (bi, b) in item.blocks.iter().enumerate() {
                    if bi == 0 {
                        if let OfmBlock::Paragraph { content, .. } = b {
                            let p = tree.alloc_element("p");
                            let prefix = tree.alloc_text(bullet.clone());
                            tree.append_child(p, prefix);
                            append_inlines(tree, p, content);
                            tree.append_child(li, p);
                            continue;
                        }
                    }
                    append_block(tree, li, b, callout_counter, collapsed_callouts);
                }
                tree.append_child(list, li);
            }
            tree.append_child(parent, list);
        }
        OfmBlock::CodeBlock { lang, code, .. } => {
            let pre = tree.alloc_element("pre");
            tree.add_class(pre, "code-block");
            let code_el = tree.alloc_element("code");
            if let Some(l) = lang {
                tree.add_class(code_el, &format!("language-{l}"));
            }
            let txt = tree.alloc_text(code.trim_end_matches('\n').to_string());
            tree.append_child(code_el, txt);
            tree.append_child(pre, code_el);
            tree.append_child(parent, pre);
        }
        OfmBlock::DisplayMath { latex, .. } => {
            let div = tree.alloc_element("div");
            tree.add_class(div, "math-block");
            let txt = tree.alloc_text(latex.trim().to_string());
            tree.append_child(div, txt);
            tree.append_child(parent, div);
        }
        OfmBlock::Table {
            alignments,
            header,
            rows,
            ..
        } => {
            let table = tree.alloc_element("table");
            if !header.is_empty() {
                let thead = tree.alloc_element("thead");
                let tr = tree.alloc_element("tr");
                for (ci, cell) in header.iter().enumerate() {
                    let th = tree.alloc_element("th");
                    apply_table_align(tree, th, alignments.get(ci).copied());
                    append_inlines(tree, th, cell);
                    tree.append_child(tr, th);
                }
                tree.append_child(thead, tr);
                tree.append_child(table, thead);
            }
            if !rows.is_empty() {
                let tbody = tree.alloc_element("tbody");
                for row in rows {
                    let tr = tree.alloc_element("tr");
                    for (ci, cell) in row.iter().enumerate() {
                        let td = tree.alloc_element("td");
                        apply_table_align(tree, td, alignments.get(ci).copied());
                        append_inlines(tree, td, cell);
                        tree.append_child(tr, td);
                    }
                    tree.append_child(tbody, tr);
                }
                tree.append_child(table, tbody);
            }
            tree.append_child(parent, table);
        }
        OfmBlock::ThematicBreak { .. } => {
            let hr = tree.alloc_element("hr");
            tree.append_child(parent, hr);
        }
        OfmBlock::HtmlBlock { html, .. } => {
            // Simple Phase-1 HTML block ingestion (Phase 2 wires full html5ever tree sink)
            let trimmed = html.trim();
            if !trimmed.starts_with("<!--") && !trimmed.is_empty() {
                let div = tree.alloc_element("div");
                tree.add_class(div, "raw-html");
                let stripped = strip_basic_html_tags(trimmed);
                if !stripped.is_empty() {
                    let t = tree.alloc_text(stripped);
                    tree.append_child(div, t);
                    tree.append_child(parent, div);
                }
            }
        }
    }
}

fn apply_table_align(tree: &mut DomTree, cell: NodeId, align: Option<TableAlign>) {
    match align {
        Some(TableAlign::Center) => tree.set_attr(cell, "style", "text-align: center"),
        Some(TableAlign::Right) => tree.set_attr(cell, "style", "text-align: right"),
        Some(TableAlign::Left) => tree.set_attr(cell, "style", "text-align: left"),
        _ => {}
    }
}

fn append_inlines(tree: &mut DomTree, parent: NodeId, inlines: &[OfmInline]) {
    for item in inlines {
        match item {
            OfmInline::Text(s) => {
                let t = tree.alloc_text(s.clone());
                tree.append_child(parent, t);
            }
            OfmInline::SoftBreak => {
                let t = tree.alloc_text(" ");
                tree.append_child(parent, t);
            }
            OfmInline::HardBreak => {
                let br = tree.alloc_element("br");
                tree.append_child(parent, br);
            }
            OfmInline::Emphasis(c) => {
                let el = tree.alloc_element("em");
                append_inlines(tree, el, c);
                tree.append_child(parent, el);
            }
            OfmInline::Strong(c) => {
                let el = tree.alloc_element("strong");
                append_inlines(tree, el, c);
                tree.append_child(parent, el);
            }
            OfmInline::Strikethrough(c) => {
                let el = tree.alloc_element("del");
                append_inlines(tree, el, c);
                tree.append_child(parent, el);
            }
            OfmInline::Highlight(c) => {
                let el = tree.alloc_element("mark");
                append_inlines(tree, el, c);
                tree.append_child(parent, el);
            }
            OfmInline::Code(code) => {
                let el = tree.alloc_element("code");
                let t = tree.alloc_text(code.clone());
                tree.append_child(el, t);
                tree.append_child(parent, el);
            }
            OfmInline::InlineMath(latex) => {
                let el = tree.alloc_element("span");
                tree.add_class(el, "math-inline");
                let t = tree.alloc_text(latex.clone());
                tree.append_child(el, t);
                tree.append_child(parent, el);
            }
            OfmInline::Link {
                dest, children, ..
            } => {
                let a = tree.alloc_element("a");
                tree.set_attr(a, "href", dest.as_str());
                if let Some(el) = tree.node_mut(a).as_element_mut() {
                    el.link_dest = Some(dest.clone());
                }
                append_inlines(tree, a, children);
                tree.append_child(parent, a);
            }
            OfmInline::Image { alt, dest, .. } => {
                let span = tree.alloc_element("span");
                tree.add_class(span, "image-placeholder");
                let label = if alt.is_empty() { dest } else { alt };
                let t = tree.alloc_text(format!("[Image: {label}]"));
                tree.append_child(span, t);
                tree.append_child(parent, span);
            }
            OfmInline::Wikilink {
                target,
                subpath,
                alias,
                embed,
                ..
            } => {
                let a = tree.alloc_element("a");
                tree.add_class(a, if *embed { "internal-embed" } else { "internal-link" });
                let full_dest = match subpath {
                    Some(sp) => format!("{target}#{sp}"),
                    None => target.clone(),
                };
                if let Some(el) = tree.node_mut(a).as_element_mut() {
                    el.link_dest = Some(full_dest.clone());
                }
                let display = alias
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        if *embed {
                            format!("↗ {full_dest}")
                        } else {
                            full_dest
                        }
                    });
                let t = tree.alloc_text(display);
                tree.append_child(a, t);
                tree.append_child(parent, a);
            }
            OfmInline::Tag(tag) => {
                let span = tree.alloc_element("span");
                tree.add_class(span, "tag");
                let t = tree.alloc_text(format!("#{tag}"));
                tree.append_child(span, t);
                tree.append_child(parent, span);
            }
            OfmInline::FootnoteRef { number, .. } => {
                let sup = tree.alloc_element("sup");
                tree.add_class(sup, "footnote-ref");
                let t = tree.alloc_text(format!("[{number}]"));
                tree.append_child(sup, t);
                tree.append_child(parent, sup);
            }
            OfmInline::InlineHtml(raw) => {
                let lower = raw.trim().to_ascii_lowercase();
                if lower.starts_with("<br") {
                    let br = tree.alloc_element("br");
                    tree.append_child(parent, br);
                }
            }
        }
    }
}

fn callout_glyph(kind: &str) -> &'static str {
    match kind {
        "tip" => "◆",
        "warning" => "▲",
        "danger" | "failure" | "bug" => "✖",
        "success" => "✓",
        "question" => "?",
        "example" => "☰",
        "quote" => "❝",
        "abstract" => "≡",
        "todo" => "☐",
        _ => "ℹ",
    }
}

fn strip_basic_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.trim().to_string()
}
