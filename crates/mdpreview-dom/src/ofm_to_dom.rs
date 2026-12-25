use std::collections::HashSet;
use std::path::Path;

use mdpreview_diagram::{load_svg_file, render_mermaid_svg};
use mdpreview_math::{MacroEnv, render_math_svg};
use mdpreview_ofm::{CalloutFold, OfmBlock, OfmDocument, OfmInline, PropertyValue, TableAlign};
use mdpreview_render::decode_image_to_pixmap;

use crate::highlight::highlight_code;
use crate::html_ingest::{InlineHtmlToken, ingest_html_block, parse_inline_html_tag};
use crate::node::{DomTree, NodeId, ReplacedBox, ReplacedKind};

pub fn build_dom_from_ofm(
    doc: &OfmDocument,
    dark_mode: bool,
    collapsed_callouts: &HashSet<usize>,
) -> (DomTree, MacroEnv) {
    let mut tree = DomTree::new();
    let mut macros = MacroEnv::new();
    // Pre-scan all math blocks & inline math across the document so `\newcommand` / `\def`
    // defined in any paragraph are available to both inline and display equations (matching MathJax).
    collect_document_math_macros(&doc.blocks, &mut macros);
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
            dark_mode,
            &mut fold_counter,
            collapsed_callouts,
            &mut macros,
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
                        dark_mode,
                        &mut fold_counter,
                        collapsed_callouts,
                        &mut macros,
                    ),
                }
            }
            tree.append_child(fn_sec, item);
        }
        tree.append_child(article, fn_sec);
    }

    (tree, macros)
}

fn collect_document_math_macros(blocks: &[OfmBlock], macros: &mut MacroEnv) {
    for b in blocks {
        match b {
            OfmBlock::DisplayMath { latex, .. } => {
                let _ = macros.process_and_expand(latex);
            }
            OfmBlock::Paragraph { content, .. } | OfmBlock::Heading { content, .. } => {
                collect_inline_math_macros(content, macros);
            }
            OfmBlock::BlockQuote { children, .. }
            | OfmBlock::Callout { children, .. }
            | OfmBlock::Embed { children, .. } => {
                collect_document_math_macros(children, macros);
            }
            OfmBlock::List { items, .. } => {
                for item in items {
                    collect_document_math_macros(&item.blocks, macros);
                }
            }
            OfmBlock::Table { header, rows, .. } => {
                for c in header {
                    collect_inline_math_macros(c, macros);
                }
                for row in rows {
                    for c in row {
                        collect_inline_math_macros(c, macros);
                    }
                }
            }
            _ => {}
        }
    }
}

fn collect_inline_math_macros(inlines: &[OfmInline], macros: &mut MacroEnv) {
    for item in inlines {
        match item {
            OfmInline::InlineMath(latex) => {
                let _ = macros.process_and_expand(latex);
            }
            OfmInline::Emphasis(c)
            | OfmInline::Strong(c)
            | OfmInline::Strikethrough(c)
            | OfmInline::Highlight(c)
            | OfmInline::Link { children: c, .. } => {
                collect_inline_math_macros(c, macros);
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn append_block(
    tree: &mut DomTree,
    parent: NodeId,
    block: &OfmBlock,
    dark_mode: bool,
    fold_counter: &mut usize,
    collapsed_callouts: &HashSet<usize>,
    macros: &mut MacroEnv,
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
            // Standalone local image paragraph -> render as native ReplacedBox `<figure class="image-embed">`
            if let Some((dest, width, height)) = single_image_in_paragraph(content) {
                if let Some(replaced) = load_local_image(dest, width, height) {
                    let fig = tree.alloc_element("figure");
                    tree.add_class(fig, "image-embed");
                    if let Some(bid) = block_id {
                        tree.set_attr(fig, "data-block-id", bid.as_str());
                        if let Some(el) = tree.node_mut(fig).as_element_mut() {
                            el.anchor_id = Some(format!("^{bid}"));
                        }
                    }
                    if let Some(el) = tree.node_mut(fig).as_element_mut() {
                        el.replaced = Some(replaced);
                    }
                    tree.append_child(parent, fig);
                    return;
                }
            }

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
                append_block(
                    tree,
                    bq,
                    child,
                    dark_mode,
                    fold_counter,
                    collapsed_callouts,
                    macros,
                );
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
                    append_block(
                        tree,
                        content_div,
                        child,
                        dark_mode,
                        fold_counter,
                        collapsed_callouts,
                        macros,
                    );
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
                    append_block(
                        tree,
                        li,
                        b,
                        dark_mode,
                        fold_counter,
                        collapsed_callouts,
                        macros,
                    );
                }
                tree.append_child(list, li);
            }
            tree.append_child(parent, list);
        }
        OfmBlock::CodeBlock { lang, code, .. } => {
            // Native browserless Mermaid vector rendering!
            if lang
                .as_deref()
                .is_some_and(|l| l.eq_ignore_ascii_case("mermaid"))
            {
                if let Ok(diag) = render_mermaid_svg(code, dark_mode) {
                    let div = tree.alloc_element("div");
                    tree.add_class(div, "mermaid-block");
                    if let Some(el) = tree.node_mut(div).as_element_mut() {
                        el.replaced = Some(ReplacedBox {
                            kind: ReplacedKind::Svg {
                                tree: diag.tree,
                                tint_with_text_color: false,
                                center: true,
                            },
                            intrinsic_w: diag.width,
                            intrinsic_h: diag.height,
                            explicit_w: None,
                            explicit_h: None,
                        });
                    }
                    tree.append_child(parent, div);
                    return;
                }
            }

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
            if let Ok(msvg) = render_math_svg(latex, true, 19.0, macros) {
                if let Some(el) = tree.node_mut(div).as_element_mut() {
                    el.replaced = Some(ReplacedBox {
                        kind: ReplacedKind::Svg {
                            tree: msvg.tree,
                            tint_with_text_color: true,
                            center: true,
                        },
                        intrinsic_w: msvg.width_px,
                        intrinsic_h: msvg.height_px,
                        explicit_w: None,
                        explicit_h: None,
                    });
                }
            } else {
                // Graceful fallback to raw LaTeX text if an unsupported TeX macro is encountered
                let txt = tree.alloc_text(latex.trim().to_string());
                tree.append_child(div, txt);
            }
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
        OfmBlock::Embed {
            target,
            subpath,
            title,
            error,
            children,
            ..
        } => {
            let wrap = tree.alloc_element("div");
            tree.add_class(wrap, "internal-embed");
            tree.add_class(wrap, "markdown-embed");

            let hdr = tree.alloc_element("div");
            tree.add_class(hdr, "embed-title");
            let link = tree.alloc_element("a");
            tree.add_class(link, "internal-link");
            let full_dest = match subpath {
                Some(sp) => format!("wikilink:{target}#{sp}"),
                None => format!("wikilink:{target}"),
            };
            if let Some(el) = tree.node_mut(link).as_element_mut() {
                el.link_dest = Some(full_dest);
            }
            let t = tree.alloc_text(format!("↗ {title}"));
            tree.append_child(link, t);
            tree.append_child(hdr, link);
            tree.append_child(wrap, hdr);

            if let Some(err_msg) = error {
                let err_div = tree.alloc_element("div");
                tree.add_class(err_div, "embed-error");
                let et = tree.alloc_text(err_msg.clone());
                tree.append_child(err_div, et);
                tree.append_child(wrap, err_div);
            } else {
                for child in children {
                    append_block(
                        tree,
                        wrap,
                        child,
                        dark_mode,
                        fold_counter,
                        collapsed_callouts,
                        macros,
                    );
                }
            }
            tree.append_child(parent, wrap);
        }
    }
}

fn single_image_in_paragraph(inlines: &[OfmInline]) -> Option<(&str, Option<u32>, Option<u32>)> {
    let mut found = None;
    for item in inlines {
        match item {
            OfmInline::Image {
                dest,
                width,
                height,
                ..
            } => {
                if found.is_some() {
                    return None;
                }
                found = Some((dest.as_str(), *width, *height));
            }
            OfmInline::Text(s) if s.trim().is_empty() => {}
            OfmInline::SoftBreak | OfmInline::HardBreak => {}
            _ => return None,
        }
    }
    found
}

fn load_local_image(dest: &str, width: Option<u32>, height: Option<u32>) -> Option<ReplacedBox> {
    let path = Path::new(dest);
    if !path.is_file() {
        return None;
    }
    let is_svg = path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"));

    if is_svg {
        let diag = load_svg_file(path).ok()?;
        Some(ReplacedBox {
            kind: ReplacedKind::Svg {
                tree: diag.tree,
                tint_with_text_color: false,
                center: true,
            },
            intrinsic_w: diag.width,
            intrinsic_h: diag.height,
            explicit_w: width.map(|w| w as f32),
            explicit_h: height.map(|h| h as f32),
        })
    } else {
        let (pixmap, w, h) = decode_image_to_pixmap(path).ok()?;
        Some(ReplacedBox {
            kind: ReplacedKind::Image {
                pixmap,
                center: true,
            },
            intrinsic_w: w as f32,
            intrinsic_h: h as f32,
            explicit_w: width.map(|w| w as f32),
            explicit_h: height.map(|h| h as f32),
        })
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
                if let Some(ed) = tree.node_mut(el).as_element_mut() {
                    ed.inline_math_latex = Some(latex.clone());
                }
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
                resolved,
                ..
            } => {
                let a = tree.alloc_element("a");
                tree.add_class(a, if *embed { "internal-embed" } else { "internal-link" });
                if !*resolved {
                    tree.add_class(a, "is-unresolved");
                }
                let full_dest = match subpath {
                    Some(sp) if target.is_empty() => format!("#{sp}"),
                    Some(sp) => format!("wikilink:{target}#{sp}"),
                    None => format!("wikilink:{target}"),
                };
                if let Some(el) = tree.node_mut(a).as_element_mut() {
                    el.link_dest = Some(full_dest);
                }
                let label_fallback = match subpath {
                    Some(sp) if !target.is_empty() => format!("{target} > {sp}"),
                    Some(sp) => sp.clone(),
                    None => target.clone(),
                };
                let display = alias
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| {
                        if *embed {
                            format!("↗ {label_fallback}")
                        } else {
                            label_fallback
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
