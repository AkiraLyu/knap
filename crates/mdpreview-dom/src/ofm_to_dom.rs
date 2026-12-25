use std::collections::HashSet;

use mdpreview_ofm::{CalloutFold, OfmBlock, OfmDocument, OfmInline, PropertyValue, TableAlign};

use crate::highlight::highlight_code;
use crate::html_ingest::{InlineHtmlToken, ingest_html_block, parse_inline_html_tag};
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

    let mut fold_counter = 0usize;
    for block in &doc.blocks {
        append_block(
            &mut tree,
            article,
            block,
            &mut fold_counter,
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
                        &mut fold_counter,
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
    fold_counter: &mut usize,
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
                append_block(tree, bq, child, fold_counter, collapsed_callouts);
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
            let cid = *fold_counter;
            *fold_counter += 1;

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
            let foldable = *fold != CalloutFold::None;
            if foldable {
                tree.set_attr(title_div, "data-foldable", "true");
            }
            if let Some(el) = tree.node_mut(title_div).as_element_mut() {
                el.callout_icon = Some(callout_type.clone());
                if foldable {
                    el.callout_toggle_id = Some(cid);
                    el.fold_chevron_collapsed = Some(is_collapsed);
                }
            }
            append_inlines(tree, title_div, title);
            tree.append_child(div, title_div);

            if !children.is_empty() {
                let content_div = tree.alloc_element("div");
                tree.add_class(content_div, "callout-content");
                if is_collapsed {
                    tree.set_attr(content_div, "data-collapsed", "true");
                }
                for child in children {
                    append_block(tree, content_div, child, fold_counter, collapsed_callouts);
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
                    append_block(tree, li, b, fold_counter, collapsed_callouts);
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
            let trimmed = code.trim_end_matches('\n');
            let tokens = highlight_code(lang.as_deref(), trimmed);
            for tok in tokens {
                if let Some(cls) = tok.css_class {
                    let span = tree.alloc_element("span");
                    tree.add_class(span, cls);
                    let t = tree.alloc_text(tok.text);
                    tree.append_child(span, t);
                    tree.append_child(code_el, span);
                } else {
                    let t = tree.alloc_text(tok.text);
                    tree.append_child(code_el, t);
                }
            }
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
            ingest_html_block(tree, parent, html, fold_counter, collapsed_callouts);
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

fn append_inlines(tree: &mut DomTree, root_parent: NodeId, inlines: &[OfmInline]) {
    // Stack of currently open paired inline HTML elements (e.g., `<kbd>`, `<span>`, `<sub>`, `<sup>`)
    let mut html_stack: Vec<(String, NodeId)> = Vec::new();

    for item in inlines {
        let cur_parent = html_stack.last().map_or(root_parent, |(_, id)| *id);
        match item {
            OfmInline::Text(s) => {
                let t = tree.alloc_text(s.clone());
                tree.append_child(cur_parent, t);
            }
            OfmInline::SoftBreak => {
                let t = tree.alloc_text(" ");
                tree.append_child(cur_parent, t);
            }
            OfmInline::HardBreak => {
                let br = tree.alloc_element("br");
                tree.append_child(cur_parent, br);
            }
            OfmInline::Emphasis(c) => {
                let el = tree.alloc_element("em");
                append_inlines(tree, el, c);
                tree.append_child(cur_parent, el);
            }
            OfmInline::Strong(c) => {
                let el = tree.alloc_element("strong");
                append_inlines(tree, el, c);
                tree.append_child(cur_parent, el);
            }
            OfmInline::Strikethrough(c) => {
                let el = tree.alloc_element("del");
                append_inlines(tree, el, c);
                tree.append_child(cur_parent, el);
            }
            OfmInline::Highlight(c) => {
                let el = tree.alloc_element("mark");
                append_inlines(tree, el, c);
                tree.append_child(cur_parent, el);
            }
            OfmInline::Code(code) => {
                let el = tree.alloc_element("code");
                let t = tree.alloc_text(code.clone());
                tree.append_child(el, t);
                tree.append_child(cur_parent, el);
            }
            OfmInline::InlineMath(latex) => {
                let el = tree.alloc_element("span");
                tree.add_class(el, "math-inline");
                let t = tree.alloc_text(latex.clone());
                tree.append_child(el, t);
                tree.append_child(cur_parent, el);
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
                tree.append_child(cur_parent, a);
            }
            OfmInline::Image { alt, dest, .. } => {
                let span = tree.alloc_element("span");
                tree.add_class(span, "image-placeholder");
                let label = if alt.is_empty() { dest } else { alt };
                let t = tree.alloc_text(format!("[Image: {label}]"));
                tree.append_child(span, t);
                tree.append_child(cur_parent, span);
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
                tree.append_child(cur_parent, a);
            }
            OfmInline::Tag(tag) => {
                let span = tree.alloc_element("span");
                tree.add_class(span, "tag");
                let t = tree.alloc_text(format!("#{tag}"));
                tree.append_child(span, t);
                tree.append_child(cur_parent, span);
            }
            OfmInline::FootnoteRef { number, .. } => {
                let sup = tree.alloc_element("sup");
                tree.add_class(sup, "footnote-ref");
                let t = tree.alloc_text(format!("[{number}]"));
                tree.append_child(sup, t);
                tree.append_child(cur_parent, sup);
            }
            OfmInline::InlineHtml(raw) => match parse_inline_html_tag(raw) {
                InlineHtmlToken::Open {
                    tag,
                    attrs,
                    self_closing,
                } => {
                    if tag == "br" {
                        let br = tree.alloc_element("br");
                        tree.append_child(cur_parent, br);
                    } else if !self_closing {
                        let el = tree.alloc_element(&tag);
                        for (k, v) in &attrs {
                            if k == "href" {
                                if let Some(ed) = tree.node_mut(el).as_element_mut() {
                                    ed.link_dest = Some(v.clone());
                                }
                            }
                            tree.set_attr(el, k, v.as_str());
                        }
                        if tag == "font" {
                            if let Some((_, color)) = attrs.iter().find(|(k, _)| k == "color") {
                                tree.set_attr(el, "style", format!("color: {color}"));
                            }
                        }
                        tree.append_child(cur_parent, el);
                        html_stack.push((tag, el));
                    }
                }
                InlineHtmlToken::Close { tag } => {
                    if let Some(pos) = html_stack.iter().rposition(|(t, _)| t == &tag) {
                        html_stack.truncate(pos);
                    }
                }
                InlineHtmlToken::Ignore => {}
            },
        }
    }
}
