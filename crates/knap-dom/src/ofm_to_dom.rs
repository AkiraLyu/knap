use std::collections::HashSet;
use std::path::Path;

use knap_diagram::{
    load_canvas_file_with_locale, load_svg_file, render_mermaid_svg, render_pdf_file_with_locale,
};
use knap_i18n::Locale;
use knap_math::{MacroEnv, render_math_svg};
use knap_ofm::{
    BaseViewData, BaseViewType, CalloutFold, OfmBlock, OfmDocument, OfmInline, PropertyValue,
    QueryBlockData, TableAlign,
};
use knap_render::decode_image_to_pixmap;

use crate::highlight::highlight_code;
use crate::html_ingest::{InlineHtmlToken, ingest_html_block, parse_inline_html_tag};
use crate::node::{DomTree, NodeId, ReplacedBox, ReplacedKind};

pub fn build_dom_from_ofm(
    doc: &OfmDocument,
    dark_mode: bool,
    collapsed_callouts: &HashSet<usize>,
) -> (DomTree, MacroEnv) {
    build_dom_from_ofm_with_locale(doc, dark_mode, collapsed_callouts, Locale::default())
}

pub fn build_dom_from_ofm_with_locale(
    doc: &OfmDocument,
    dark_mode: bool,
    collapsed_callouts: &HashSet<usize>,
    locale: Locale,
) -> (DomTree, MacroEnv) {
    let mut tree = DomTree {
        locale,
        ..DomTree::new()
    };
    let mut macros = MacroEnv::new();
    // Pre-scan all math blocks & inline math across the document so `\newcommand` / `\def`
    // defined in any paragraph are available to both inline and display equations (matching MathJax).
    collect_document_math_macros(&doc.blocks, &mut macros);
    let body_id = tree.body_id;
    tree.add_class(
        body_id,
        if dark_mode {
            "theme-dark"
        } else {
            "theme-light"
        },
    );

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
            let trimmed = code.strip_suffix('\n').unwrap_or(code);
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
        OfmBlock::CanvasEmbed {
            path,
            title,
            width,
            height,
            ..
        } => {
            let wrap = tree.alloc_element("section");
            tree.add_class(wrap, "canvas-embed");
            let hdr = tree.alloc_element("div");
            tree.add_class(hdr, "embed-meta-header");
            let kind = format!("◇ {}", tree.locale.canvas().to_ascii_uppercase());
            let ht = tree.alloc_text(embed_heading(&kind, title.as_deref()));
            tree.append_child(hdr, ht);
            tree.append_child(wrap, hdr);

            match load_canvas_file_with_locale(Path::new(path), dark_mode, tree.locale) {
                Ok(diag) => {
                    let fig = tree.alloc_element("figure");
                    tree.add_class(fig, "canvas-figure");
                    if let Some(el) = tree.node_mut(fig).as_element_mut() {
                        el.replaced = Some(ReplacedBox {
                            kind: ReplacedKind::Svg {
                                tree: diag.tree,
                                tint_with_text_color: false,
                                center: true,
                            },
                            intrinsic_w: diag.width,
                            intrinsic_h: diag.height,
                            explicit_w: width.map(|w| w as f32),
                            explicit_h: height.map(|h| h as f32),
                        });
                    }
                    tree.append_child(wrap, fig);
                }
                Err(err) => {
                    let err_div = tree.alloc_element("div");
                    tree.add_class(err_div, "embed-error");
                    let et = tree.alloc_text(err);
                    tree.append_child(err_div, et);
                    tree.append_child(wrap, err_div);
                }
            }
            tree.append_child(parent, wrap);
        }
        OfmBlock::PdfEmbed {
            path,
            title,
            subpath,
            width,
            height,
            all_pages,
            ..
        } => {
            let wrap = tree.alloc_element("section");
            tree.add_class(wrap, "pdf-embed");
            let label = embed_heading("▤ PDF", title.as_deref());

            match render_pdf_file_with_locale(
                Path::new(path),
                subpath.as_deref(),
                2.0,
                *all_pages,
                tree.locale,
            ) {
                Ok((pages, spec)) => {
                    let total = pages.first().map_or(0, |p| p.total_pages);
                    let page_desc = tree.locale.pdf_pages(spec.start_page, spec.end_page, total);
                    let hdr = tree.alloc_element("div");
                    tree.add_class(hdr, "embed-meta-header");
                    let ht = tree.alloc_text(format!("{label} · {page_desc}"));
                    tree.append_child(hdr, ht);
                    tree.append_child(wrap, hdr);

                    let height_override = height.or(spec.height_hint);
                    for page in pages {
                        let fig = tree.alloc_element("figure");
                        tree.add_class(fig, "pdf-page");
                        if let Some(el) = tree.node_mut(fig).as_element_mut() {
                            el.replaced = Some(ReplacedBox {
                                kind: ReplacedKind::Image {
                                    pixmap: page.pixmap,
                                    center: true,
                                },
                                intrinsic_w: page.logical_width,
                                intrinsic_h: page.logical_height,
                                explicit_w: width.map(|w| w as f32),
                                explicit_h: height_override.map(|h| h as f32),
                            });
                        }
                        tree.append_child(wrap, fig);
                    }
                }
                Err(err) => {
                    let hdr = tree.alloc_element("div");
                    tree.add_class(hdr, "embed-meta-header");
                    let ht = tree.alloc_text(label);
                    tree.append_child(hdr, ht);
                    tree.append_child(wrap, hdr);

                    let err_div = tree.alloc_element("div");
                    tree.add_class(err_div, "embed-error");
                    let et = tree.alloc_text(err);
                    tree.append_child(err_div, et);
                    tree.append_child(wrap, err_div);
                }
            }
            tree.append_child(parent, wrap);
        }
        OfmBlock::BaseView(base) => {
            append_base_view(tree, parent, base);
        }
        OfmBlock::QueryResults(q) => {
            append_query_results(tree, parent, q);
        }
    }
}

fn embed_heading(kind: &str, title: Option<&str>) -> String {
    match title {
        Some(title) if !title.is_empty() => format!("{kind} · {title}"),
        _ => kind.to_owned(),
    }
}

fn append_base_view(tree: &mut DomTree, parent: NodeId, base: &BaseViewData) {
    let section = tree.alloc_element("section");
    tree.add_class(section, "bases-view");
    let kind_cls = match base.view_type {
        BaseViewType::Table => "bases-table-view",
        BaseViewType::Cards => "bases-cards-view",
        BaseViewType::List => "bases-list-view",
        BaseViewType::Kanban => "bases-kanban-view",
    };
    tree.add_class(section, kind_cls);

    // Header bar
    let hdr = tree.alloc_element("div");
    tree.add_class(hdr, "bases-header");
    let title_div = tree.alloc_element("div");
    tree.add_class(title_div, "bases-title");
    let kind = base.view_type.label(tree.locale);
    let mut heading = format!("▦ {}", base.view_name);
    if !base.view_name.eq_ignore_ascii_case(kind) {
        heading.push_str("  ·  ");
        heading.push_str(&kind.to_ascii_uppercase());
    }
    let title_t = tree.alloc_text(heading);
    tree.append_child(title_div, title_t);
    tree.append_child(hdr, title_div);

    let count_div = tree.alloc_element("div");
    tree.add_class(count_div, "bases-count");
    let count_t = tree.alloc_text(tree.locale.item_count(base.total_rows));
    tree.append_child(count_div, count_t);
    tree.append_child(hdr, count_div);
    tree.append_child(section, hdr);

    if let Some(ref err) = base.error {
        let err_div = tree.alloc_element("div");
        tree.add_class(err_div, "embed-error");
        let et = tree.alloc_text(err.clone());
        tree.append_child(err_div, et);
        tree.append_child(section, err_div);
        tree.append_child(parent, section);
        return;
    }

    match base.view_type {
        BaseViewType::Table => append_base_table(tree, section, base),
        BaseViewType::Cards => append_base_cards(tree, section, base),
        BaseViewType::List => append_base_list(tree, section, base),
        BaseViewType::Kanban => append_base_kanban(tree, section, base),
    }

    tree.append_child(parent, section);
}

fn append_note_link(
    tree: &mut DomTree,
    parent: NodeId,
    note_path: &str,
    label: &str,
    extra_cls: Option<&str>,
) {
    let a = tree.alloc_element("a");
    tree.add_class(a, "internal-link");
    if let Some(cls) = extra_cls {
        tree.add_class(a, cls);
    }
    if let Some(el) = tree.node_mut(a).as_element_mut() {
        el.link_dest = Some(format!("wikilink:{note_path}"));
    }
    let t = tree.alloc_text(label.to_string());
    tree.append_child(a, t);
    tree.append_child(parent, a);
}

fn append_base_table(tree: &mut DomTree, parent: NodeId, base: &BaseViewData) {
    let table = tree.alloc_element("table");
    tree.add_class(table, "bases-table");

    if !base.columns.is_empty() {
        let thead = tree.alloc_element("thead");
        let tr = tree.alloc_element("tr");
        for col in &base.columns {
            let th = tree.alloc_element("th");
            let t = tree.alloc_text(col.display_name.clone());
            tree.append_child(th, t);
            tree.append_child(tr, th);
        }
        tree.append_child(thead, tr);
        tree.append_child(table, thead);
    }

    let tbody = tree.alloc_element("tbody");
    for group in &base.groups {
        if let Some(ref glabel) = group.group_label {
            let gtr = tree.alloc_element("tr");
            tree.add_class(gtr, "bases-group-row");
            let gtd = tree.alloc_element("td");
            let gt = tree.alloc_text(format!("{glabel} ({})", group.rows.len()));
            tree.append_child(gtd, gt);
            tree.append_child(gtr, gtd);
            tree.append_child(tbody, gtr);
        }
        for row in &group.rows {
            let tr = tree.alloc_element("tr");
            for (ci, val) in row.cells.iter().enumerate() {
                let td = tree.alloc_element("td");
                let col_key = base.columns.get(ci).map_or("", |c| c.key.as_str());
                if matches!(col_key, "file.name" | "file.basename" | "file.title")
                    || (ci == 0 && col_key.starts_with("file."))
                {
                    let display = if val.is_empty() {
                        row.note_title.as_str()
                    } else {
                        val.as_str()
                    };
                    append_note_link(tree, td, &row.note_path, display, None);
                } else {
                    let t = tree
                        .alloc_text(if val.is_empty() { "—" } else { val.as_str() }.to_string());
                    tree.append_child(td, t);
                }
                tree.append_child(tr, td);
            }
            tree.append_child(tbody, tr);
        }
    }

    if base.summaries.iter().any(Option::is_some) {
        let str_row = tree.alloc_element("tr");
        tree.add_class(str_row, "bases-summary-row");
        for sum in &base.summaries {
            let td = tree.alloc_element("td");
            let t = tree.alloc_text(sum.as_deref().unwrap_or("").to_string());
            tree.append_child(td, t);
            tree.append_child(str_row, td);
        }
        tree.append_child(tbody, str_row);
    }

    tree.append_child(table, tbody);
    tree.append_child(parent, table);
}

fn append_base_cards(tree: &mut DomTree, parent: NodeId, base: &BaseViewData) {
    for group in &base.groups {
        if let Some(ref glabel) = group.group_label {
            let gh = tree.alloc_element("div");
            tree.add_class(gh, "bases-group-heading");
            let gt = tree.alloc_text(format!("{glabel} · {}", group.rows.len()));
            tree.append_child(gh, gt);
            tree.append_child(parent, gh);
        }
        let grid = tree.alloc_element("div");
        tree.add_class(grid, "bases-cards-grid");
        for row in &group.rows {
            append_single_base_card(tree, grid, base, row);
        }
        tree.append_child(parent, grid);
    }
}

fn append_base_kanban(tree: &mut DomTree, parent: NodeId, base: &BaseViewData) {
    let board = tree.alloc_element("div");
    tree.add_class(board, "bases-kanban-board");
    for group in &base.groups {
        let col = tree.alloc_element("div");
        tree.add_class(col, "bases-kanban-col");

        let chdr = tree.alloc_element("div");
        tree.add_class(chdr, "bases-kanban-col-header");
        let label = group.group_label.as_deref().unwrap_or(tree.locale.items());
        let ht = tree.alloc_text(format!("{label}  ({})", group.rows.len()));
        tree.append_child(chdr, ht);
        tree.append_child(col, chdr);

        for row in &group.rows {
            append_single_base_card(tree, col, base, row);
        }
        tree.append_child(board, col);
    }
    tree.append_child(parent, board);
}

fn append_single_base_card(
    tree: &mut DomTree,
    parent: NodeId,
    base: &BaseViewData,
    row: &knap_ofm::BaseRowData,
) {
    let card = tree.alloc_element("div");
    tree.add_class(card, "bases-card");

    let title_p = tree.alloc_element("div");
    tree.add_class(title_p, "bases-card-title");
    append_note_link(tree, title_p, &row.note_path, &row.note_title, None);
    tree.append_child(card, title_p);

    for (ci, col) in base.columns.iter().enumerate() {
        if matches!(
            col.key.as_str(),
            "file.name" | "file.basename" | "file.title"
        ) {
            continue;
        }
        let val = row.cells.get(ci).map(String::as_str).unwrap_or("");
        if val.is_empty() {
            continue;
        }
        let prop_row = tree.alloc_element("div");
        tree.add_class(prop_row, "bases-card-prop");
        let pt = tree.alloc_text(format!("{}: {val}", col.display_name));
        tree.append_child(prop_row, pt);
        tree.append_child(card, prop_row);
    }

    if !row.tags.is_empty() {
        let tags_line = tree.alloc_element("div");
        tree.add_class(tags_line, "bases-card-tags");
        for (ti, tag) in row.tags.iter().take(4).enumerate() {
            if ti > 0 {
                let sp = tree.alloc_text(" ".to_string());
                tree.append_child(tags_line, sp);
            }
            let span = tree.alloc_element("span");
            tree.add_class(span, "tag");
            let tt = tree.alloc_text(format!("#{tag}"));
            tree.append_child(span, tt);
            tree.append_child(tags_line, span);
        }
        tree.append_child(card, tags_line);
    }

    tree.append_child(parent, card);
}

fn append_base_list(tree: &mut DomTree, parent: NodeId, base: &BaseViewData) {
    let list_wrap = tree.alloc_element("div");
    tree.add_class(list_wrap, "bases-list");
    for group in &base.groups {
        if let Some(ref glabel) = group.group_label {
            let gh = tree.alloc_element("div");
            tree.add_class(gh, "bases-group-heading");
            let gt = tree.alloc_text(format!("{glabel} · {}", group.rows.len()));
            tree.append_child(gh, gt);
            tree.append_child(list_wrap, gh);
        }
        for row in &group.rows {
            let item = tree.alloc_element("div");
            tree.add_class(item, "bases-list-item");
            let bullet = tree.alloc_text("• ".to_string());
            tree.append_child(item, bullet);
            append_note_link(tree, item, &row.note_path, &row.note_title, None);

            let mut extras = Vec::new();
            for (ci, col) in base.columns.iter().enumerate() {
                if matches!(
                    col.key.as_str(),
                    "file.name" | "file.basename" | "file.title"
                ) {
                    continue;
                }
                if let Some(v) = row.cells.get(ci) {
                    if !v.is_empty() {
                        extras.push(format!("{}: {v}", col.display_name));
                    }
                }
            }
            if !extras.is_empty() {
                let meta = tree.alloc_element("span");
                tree.add_class(meta, "bases-list-meta");
                let mt = tree.alloc_text(format!("  —  {}", extras.join(" · ")));
                tree.append_child(meta, mt);
                tree.append_child(item, meta);
            }
            tree.append_child(list_wrap, item);
        }
    }
    tree.append_child(parent, list_wrap);
}

fn append_query_results(tree: &mut DomTree, parent: NodeId, q: &QueryBlockData) {
    let sec = tree.alloc_element("section");
    tree.add_class(sec, "internal-query");

    let hdr = tree.alloc_element("div");
    tree.add_class(hdr, "internal-query-header");
    let left = tree.alloc_element("div");
    tree.add_class(left, "internal-query-title");
    let lt = tree.alloc_text(tree.locale.query_title(&q.query));
    tree.append_child(left, lt);
    tree.append_child(hdr, left);

    let right = tree.alloc_element("div");
    tree.add_class(right, "bases-count");
    let rt = tree.alloc_text(tree.locale.match_count(q.total_matches));
    tree.append_child(right, rt);
    tree.append_child(hdr, right);
    tree.append_child(sec, hdr);

    if q.matches.is_empty() {
        let empty = tree.alloc_element("div");
        tree.add_class(empty, "internal-query-snippet");
        let et = tree.alloc_text(tree.locale.no_matches());
        tree.append_child(empty, et);
        tree.append_child(sec, empty);
    } else {
        for m in &q.matches {
            let item = tree.alloc_element("div");
            tree.add_class(item, "internal-query-item");

            let title_div = tree.alloc_element("div");
            tree.add_class(title_div, "internal-query-match-title");
            append_note_link(tree, title_div, &m.note_path, &m.note_title, None);
            let path_span = tree.alloc_element("span");
            tree.add_class(path_span, "bases-list-meta");
            let pt = tree.alloc_text(format!("  ({})", m.note_path));
            tree.append_child(path_span, pt);
            tree.append_child(title_div, path_span);
            tree.append_child(item, title_div);

            for snip in &m.snippets {
                let sdiv = tree.alloc_element("div");
                tree.add_class(sdiv, "internal-query-snippet");
                let st = tree.alloc_text(snip.clone());
                tree.append_child(sdiv, st);
                tree.append_child(item, sdiv);
            }
            tree.append_child(sec, item);
        }
    }

    tree.append_child(parent, sec);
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
            OfmInline::Link { dest, children, .. } => {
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
                let t = tree.alloc_text(tree.locale.image_placeholder(label));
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
                tree.add_class(
                    a,
                    if *embed {
                        "internal-embed"
                    } else {
                        "internal-link"
                    },
                );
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
