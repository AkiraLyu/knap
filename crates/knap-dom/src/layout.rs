use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use knap_kp::{AtomKind, InputAtom, KpAlign, solve_greedy, solve_knuth_plass, solve_preformatted};
use knap_math::{MacroEnv, render_math_svg};
use markup5ever::local_name;
use parley::{
    FontContext, FontFamily, FontStyle as ParleyFontStyle, FontWeight as ParleyFontWeight,
    LayoutContext, StyleProperty,
};
use peniko::color::{AlphaColor, Srgb};
use rayon::prelude::*;
use style::properties::ComputedValues;
use style::values::computed::font::LineHeight as StyloLineHeight;
use style::values::specified::box_::{DisplayInside, DisplayOutside};
use style::values::specified::text::TextDecorationLine;
use stylo_taffy::{CopyStyleGetters, StyleFlags, TaffyStyloStyle};
use taffy::prelude::*;

use crate::node::{
    AtomRenderMeta, DomTree, HyphenGlyphMeta, InlineBlockCache, InlineSvgAtom, NodeData, NodeId,
    ReplacedBox, ShapedGlyph, ViewportConfig,
};
use crate::stylo_glue::{bg_color_of, extract_kp_config, text_color_of};

#[derive(Debug, Default, Clone, Copy)]
pub struct LayoutKpStats {
    pub paragraph_count: usize,
    pub total_lines: usize,
    pub hyphen_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct TextBrush {
    color: AlphaColor<Srgb>,
    background: Option<AlphaColor<Srgb>>,
    underline: bool,
    strikethrough: bool,
    baseline_shift: f32,
    no_hyphenate: bool,
    span_id: usize,
}

impl Default for TextBrush {
    fn default() -> Self {
        Self {
            color: AlphaColor::new([0.0, 0.0, 0.0, 1.0]),
            background: None,
            underline: false,
            strikethrough: false,
            baseline_shift: 0.0,
            no_hyphenate: false,
            span_id: 0,
        }
    }
}

struct InlineSpanSpec {
    byte_range: std::ops::Range<usize>,
    style: style::servo_arc::Arc<ComputedValues>,
    link_dest: Option<String>,
    is_block_bg_exempt: bool,
    baseline_shift: f32,
    no_hyphenate: bool,
}

fn solve_inline(cache: &mut InlineBlockCache, width: f32, use_kp: bool) {
    let result = if cache.preserve_newlines {
        solve_preformatted(&cache.atoms, width)
    } else if use_kp {
        solve_knuth_plass(&cache.atoms, width, &cache.kp_config)
    } else {
        solve_greedy(&cache.atoms, width, &cache.kp_config)
    };
    cache.solved_width = width;
    cache.solved_result = Some(result);
}

/// Prepare layout tree structure and shape all inline roots via `Parley 0.14`,
/// then execute `Taffy 0.17` box layout with `knap-kp` Knuth-Plass leaf line breaking.
pub fn compute_document_layout(
    tree: &mut DomTree,
    viewport: ViewportConfig,
    font_ctx: Arc<Mutex<FontContext>>,
    use_knuth_plass: bool,
    macros: &mut MacroEnv,
) -> LayoutKpStats {
    classify_layout_tree(tree, tree.html_id);
    shape_all_inline_roots(tree, &font_ctx, macros);

    // Pre-solve Knuth-Plass in parallel across all inline roots for the primary article column
    // width so `Taffy` leaf measurement hits the solved cache in O(1) on long documents.
    if let Some(col_w) = predict_primary_column_width(tree, viewport.width) {
        let caches: Vec<&mut InlineBlockCache> = tree
            .nodes
            .iter_mut()
            .filter_map(|n| n.inline_cache.as_mut())
            .filter(|c| !c.atoms.is_empty())
            .collect();
        if caches.len() >= 8 {
            caches.into_par_iter().for_each(|cache| {
                solve_inline(cache, col_w, use_knuth_plass);
            });
        }
    }

    let root_id = taffy::NodeId::from(tree.html_id.0);
    let mut layout_tree = TaffyDocument {
        tree,
        use_knuth_plass,
    };

    let available = Size {
        width: AvailableSpace::Definite(viewport.width),
        height: AvailableSpace::MaxContent,
    };

    taffy::compute_root_layout(&mut layout_tree, root_id, available);
    taffy::round_layout(&mut layout_tree, root_id);

    let mut stats = LayoutKpStats::default();
    for node in &tree.nodes {
        if let Some(cache) = &node.inline_cache {
            if let Some(res) = &cache.solved_result {
                stats.paragraph_count += 1;
                stats.total_lines += res.lines.len();
                stats.hyphen_count += res.metrics.hyphen_count;
            }
        }
    }
    stats
}

fn is_display_none(tree: &DomTree, id: NodeId) -> bool {
    tree.nodes[id.0]
        .primary_style()
        .is_some_and(|s| s.clone_display().is_none())
}

fn is_inline_display(style: &ComputedValues) -> bool {
    let d = style.clone_display();
    d.outside() == DisplayOutside::Inline && d.inside() == DisplayInside::Flow
}

/// Determine which block nodes are inline formatting roots vs block/flex containers
/// and populate `layout_children` cleanly.
fn classify_layout_tree(tree: &mut DomTree, id: NodeId) {
    if is_display_none(tree, id) {
        tree.nodes[id.0].layout_children.clear();
        tree.nodes[id.0].is_inline_root = false;
        return;
    }

    // Replaced elements (Display Math SVGs, Mermaid diagrams, local images) are leaf boxes
    if tree.nodes[id.0]
        .as_element()
        .is_some_and(|e| e.replaced.is_some())
    {
        tree.nodes[id.0].layout_children.clear();
        tree.nodes[id.0].is_inline_root = false;
        return;
    }

    // A mixed container needs an anonymous block for each contiguous
    // inline run. Only the layout tree changes, preserving CSS selectors.
    let mut inline = Vec::new();
    let mut blocks = Vec::new();
    for cid in tree.nodes[id.0].children.clone() {
        let child = &tree.nodes[cid.0];
        if is_display_none(tree, cid) {
            continue;
        }
        if child.is_text() || child.primary_style().is_some_and(|s| is_inline_display(&s)) {
            inline.push(cid);
        } else if child.is_element() {
            flush_inline_run(tree, id, &mut inline, &mut blocks);
            classify_layout_tree(tree, cid);
            blocks.push(cid);
        }
    }
    tree.nodes[id.0].is_inline_root = blocks.is_empty() && !inline.is_empty();
    if !blocks.is_empty() {
        flush_inline_run(tree, id, &mut inline, &mut blocks);
    }
    tree.nodes[id.0].layout_children = blocks;
}

fn flush_inline_run(
    tree: &mut DomTree,
    parent: NodeId,
    run: &mut Vec<NodeId>,
    blocks: &mut Vec<NodeId>,
) {
    if run.is_empty() {
        return;
    }
    let children = std::mem::take(run);
    if children
        .iter()
        .all(|id| matches!(&tree.nodes[id.0].data, NodeData::Text(t) if t.trim().is_empty()))
    {
        return;
    }
    // This node has no CSS box of its own. Its text inherits the parent's
    // computed style without duplicating the parent's margins or borders.
    let id = tree.alloc_element("div");
    let node = &mut tree.nodes[id.0];
    node.parent = Some(parent);
    node.children = children;
    node.is_inline_root = true;
    blocks.push(id);
}

fn predict_primary_column_width(tree: &DomTree, viewport_width: f32) -> Option<f32> {
    // Inspect `<article class="markdown-preview-view">` max-width & horizontal padding from Stylo.
    let article = tree.nodes.iter().find(|n| {
        n.as_element()
            .is_some_and(|e| e.name.local == local_name!("article"))
    })?;
    let style = article.primary_style()?;
    let pos = style.get_position();
    let max_w = match pos.max_width {
        style::values::generics::length::GenericMaxSize::LengthPercentage(ref lp) => {
            lp.0.resolve(style::values::computed::CSSPixelLength::new(viewport_width))
                .px()
        }
        _ => viewport_width,
    };
    let pad = style.get_padding();
    let pl = pad
        .padding_left
        .0
        .resolve(style::values::computed::CSSPixelLength::new(viewport_width))
        .px();
    let pr = pad
        .padding_right
        .0
        .resolve(style::values::computed::CSSPixelLength::new(viewport_width))
        .px();
    let outer = viewport_width.min(max_w);
    let inner = (outer - pl - pr).max(1.0);
    Some(inner)
}

type HyphenCacheKey = (String, u32, u32, u8);

fn shape_all_inline_roots(
    tree: &mut DomTree,
    font_ctx: &Arc<Mutex<FontContext>>,
    macros: &mut MacroEnv,
) {
    let inline_roots: Vec<NodeId> = tree
        .nodes
        .iter()
        .filter(|n| n.is_inline_root)
        .map(|n| n.id)
        .collect();

    let mut layout_cx: LayoutContext<TextBrush> = LayoutContext::new();
    let mut fctx = font_ctx.lock().unwrap();
    let mut hyphen_cache: HashMap<HyphenCacheKey, Option<HyphenGlyphMeta>> = HashMap::new();

    for root_id in inline_roots {
        let root = &tree.nodes[root_id.0];
        let Some(root_style) = root
            .primary_style()
            .or_else(|| root.parent.and_then(|p| tree.nodes[p.0].primary_style()))
        else {
            continue;
        };
        let preserve_newlines = tree.nodes[root_id.0]
            .as_element()
            .is_some_and(|e| e.name.local == local_name!("pre"));

        let mut text = String::new();
        let mut spans = Vec::new();
        let mut inline_svgs: HashMap<usize, InlineSvgAtom> = HashMap::new();
        collect_inline_text_and_spans(
            tree,
            root_id,
            &root_style,
            None,
            preserve_newlines,
            true,
            0.0,
            preserve_newlines,
            macros,
            &mut text,
            &mut spans,
            &mut inline_svgs,
        );

        if text.is_empty() {
            continue;
        }

        let cache = shape_inline_block(
            &mut fctx,
            &mut layout_cx,
            &mut hyphen_cache,
            text,
            &root_style,
            &spans,
            &inline_svgs,
            preserve_newlines,
        );
        tree.nodes[root_id.0].inline_cache = Some(cache);
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_inline_text_and_spans(
    tree: &DomTree,
    node_id: NodeId,
    inherited_style: &style::servo_arc::Arc<ComputedValues>,
    inherited_link: Option<&str>,
    preserve_ws: bool,
    is_root: bool,
    baseline_shift: f32,
    no_hyphenate: bool,
    macros: &mut MacroEnv,
    out_text: &mut String,
    out_spans: &mut Vec<InlineSpanSpec>,
    inline_svgs: &mut HashMap<usize, InlineSvgAtom>,
) {
    let node = &tree.nodes[node_id.0];
    match &node.data {
        NodeData::Text(raw) => {
            let start = out_text.len();
            if preserve_ws {
                out_text.push_str(raw);
            } else {
                let mut prev_space = out_text.ends_with(' ') || out_text.ends_with('\n');
                for ch in raw.chars() {
                    if ch == '\n' || ch == '\r' || ch == '\t' || ch == ' ' {
                        if !prev_space {
                            out_text.push(' ');
                            prev_space = true;
                        }
                    } else {
                        out_text.push(ch);
                        prev_space = false;
                    }
                }
            }
            let end = out_text.len();
            if end > start {
                out_spans.push(InlineSpanSpec {
                    byte_range: start..end,
                    style: inherited_style.clone(),
                    link_dest: inherited_link.map(str::to_string),
                    is_block_bg_exempt: is_root,
                    baseline_shift,
                    no_hyphenate,
                });
            }
        }
        NodeData::Element(el) => {
            if is_display_none(tree, node_id) {
                return;
            }
            if el.name.local == local_name!("br") {
                let start = out_text.len();
                out_text.push('\n');
                out_spans.push(InlineSpanSpec {
                    byte_range: start..out_text.len(),
                    style: inherited_style.clone(),
                    link_dest: inherited_link.map(str::to_string),
                    is_block_bg_exempt: true,
                    baseline_shift: 0.0,
                    no_hyphenate: true,
                });
                return;
            }
            let cur_style = node
                .primary_style()
                .unwrap_or_else(|| inherited_style.clone());

            // Native inline LaTeX SVG rendered at exact Stylo font-size & embedded as U+FFFC InlineBox!
            if let Some(ref latex) = el.inline_math_latex {
                let fsize = cur_style.get_font().font_size.computed_size().px();
                if let Ok(msvg) = render_math_svg(latex, false, fsize, macros) {
                    let start = out_text.len();
                    out_text.push('\u{FFFC}');
                    inline_svgs.insert(
                        start,
                        InlineSvgAtom {
                            latex: latex.clone(),
                            tree: msvg.tree,
                            width: msvg.width_px,
                            height: msvg.height_px,
                            baseline: msvg.baseline_px,
                            tint_with_text_color: true,
                        },
                    );
                    out_spans.push(InlineSpanSpec {
                        byte_range: start..out_text.len(),
                        style: cur_style,
                        link_dest: inherited_link.map(str::to_string),
                        is_block_bg_exempt: true,
                        baseline_shift: 0.0,
                        no_hyphenate: true,
                    });
                    return;
                }
            }

            let cur_link = el.link_dest.as_deref().or(inherited_link);
            let child_shift = if el.name.local == local_name!("sup") {
                -4.5
            } else if el.name.local == local_name!("sub") {
                3.5
            } else {
                baseline_shift
            };
            let child_no_hyph = no_hyphenate
                || el.name.local == local_name!("code")
                || el.name.local == local_name!("pre")
                || el.name.local == local_name!("kbd")
                || el
                    .classes
                    .iter()
                    .any(|c| &**c == "tag" || &**c == "math-inline" || &**c == "internal-link");
            for &cid in &node.children {
                collect_inline_text_and_spans(
                    tree,
                    cid,
                    &cur_style,
                    cur_link,
                    preserve_ws,
                    is_root && tree.nodes[cid.0].is_text(),
                    child_shift,
                    child_no_hyph,
                    macros,
                    out_text,
                    out_spans,
                    inline_svgs,
                );
            }
        }
        NodeData::Document => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn shape_inline_block(
    font_ctx: &mut FontContext,
    layout_cx: &mut LayoutContext<TextBrush>,
    hyphen_cache: &mut HashMap<HyphenCacheKey, Option<HyphenGlyphMeta>>,
    text: String,
    root_style: &ComputedValues,
    spans: &[InlineSpanSpec],
    inline_svgs: &HashMap<usize, InlineSvgAtom>,
    preserve_newlines: bool,
) -> InlineBlockCache {
    let root_font_size = root_style.get_font().font_size.computed_size().px();
    let mut root_line_height = resolve_line_height(root_style, root_font_size);

    // Measure tabs using a space in the same font. Both occupy one UTF-8
    // byte, so cluster ranges still index the original text for copying.
    let tab_text;
    let shape_text = if preserve_newlines && text.contains('\t') {
        tab_text = text.replace('\t', " ");
        &tab_text
    } else {
        &text
    };
    let mut builder = layout_cx.ranged_builder(font_ctx, shape_text, 1.0, false);
    push_stylo_font_defaults(
        &mut builder,
        root_style,
        TextBrush {
            color: text_color_of(root_style),
            background: None,
            underline: has_underline(root_style),
            strikethrough: has_strikethrough(root_style),
            baseline_shift: 0.0,
            no_hyphenate: preserve_newlines,
            span_id: 0,
        },
    );

    for (span_idx, span) in spans.iter().enumerate() {
        let s = &span.style;
        let bg = if span.is_block_bg_exempt {
            None
        } else {
            let c = bg_color_of(s);
            (c.components[3] > 0.01).then_some(c)
        };
        let brush = TextBrush {
            color: text_color_of(s),
            background: bg,
            underline: has_underline(s),
            strikethrough: has_strikethrough(s),
            baseline_shift: span.baseline_shift,
            no_hyphenate: span.no_hyphenate,
            span_id: span_idx,
        };
        let r = span.byte_range.clone();
        let fsize = s.get_font().font_size.computed_size().px();
        builder.push(StyleProperty::FontSize(fsize), r.clone());
        builder.push(
            StyleProperty::FontWeight(ParleyFontWeight::new(s.get_font().font_weight.value())),
            r.clone(),
        );
        builder.push(StyleProperty::FontStyle(stylo_font_style(s)), r.clone());
        builder.push(StyleProperty::Brush(brush), r.clone());
        let fam_list = stylo_font_family_stack(s);
        if !fam_list.is_empty() {
            builder.push(
                StyleProperty::FontFamily(FontFamily::from(fam_list.as_str())),
                r,
            );
        }
    }

    let mut layout = builder.build(shape_text);
    // Shape runs once on an unconstrained infinite line
    layout.break_all_lines(None);

    let mut atoms = Vec::new();
    let mut atom_meta = Vec::new();
    let mut max_ascent = root_font_size * 0.8;

    // Extract shaped clusters across all lines — iterate `line.runs()` so each Run is visited EXACTLY ONCE!
    let line_count = layout.len();
    for (line_idx, line) in layout.lines().enumerate() {
        let mut column = 0;
        for run in line.runs() {
            let font = run.font().clone();
            let font_size = run.font_size();
            let norm_coords: Arc<[i16]> = run
                .normalized_coords()
                .iter()
                .map(|c| c.to_bits())
                .collect::<Vec<i16>>()
                .into();
            let metrics = run.font_metrics();
            max_ascent = max_ascent.max(metrics.ascent);

            for cluster in run.clusters() {
                let range = cluster.text_range();
                let ch = text[range.clone()].chars().next().unwrap_or(' ');
                let columns = if ch == '\t' { 4 - column % 4 } else { 1 };
                column += columns;
                let advance = cluster.advance() * columns as f32;
                let brush = cluster.style().brush;

                let mut first_glyph: Option<ShapedGlyph> = None;
                let mut extra_vec: Option<Vec<ShapedGlyph>> = None;
                let mut gx = 0.0f32;
                for g in cluster.glyphs() {
                    let sg = ShapedGlyph {
                        id: g.id as u32,
                        x_offset: gx + g.x,
                        y_offset: g.y,
                    };
                    if first_glyph.is_none() {
                        first_glyph = Some(sg);
                    } else {
                        extra_vec.get_or_insert_with(Vec::new).push(sg);
                    }
                    gx += g.advance;
                }
                let extra_glyphs = extra_vec.map(Vec::into_boxed_slice);

                let idx = atoms.len();
                let (atom, inline_svg, fg, eg) = if ch == '\u{FFFC}' {
                    if let Some(svg_atom) = inline_svgs.get(&range.start) {
                        max_ascent = max_ascent.max(svg_atom.baseline + 1.0);
                        root_line_height = root_line_height.max(svg_atom.height + 6.0);
                        (
                            InputAtom {
                                width: svg_atom.width,
                                kind: AtomKind::InlineBox {
                                    id: range.start as u64,
                                    em_size: font_size,
                                    cluster_idx: idx,
                                },
                            },
                            Some(svg_atom.clone()),
                            None,
                            None,
                        )
                    } else {
                        (
                            InputAtom::glyph_ex(' ', advance, font_size, true, range.clone(), idx),
                            None,
                            None,
                            None,
                        )
                    }
                } else if ch == '\n' {
                    (
                        InputAtom {
                            width: 0.0,
                            kind: AtomKind::HardBreak {
                                text_range: range.clone(),
                                cluster_idx: idx,
                            },
                        },
                        None,
                        None,
                        None,
                    )
                } else {
                    (
                        InputAtom::glyph_ex(
                            ch,
                            advance,
                            font_size,
                            brush.no_hyphenate,
                            range.clone(),
                            idx,
                        ),
                        None,
                        first_glyph,
                        extra_glyphs,
                    )
                };

                let link_dest = spans.get(brush.span_id).and_then(|sp| sp.link_dest.clone());

                atoms.push(atom);
                atom_meta.push(AtomRenderMeta {
                    font: font.clone(),
                    font_size,
                    normalized_coords: Arc::clone(&norm_coords),
                    color: brush.color,
                    background: brush.background,
                    underline: brush.underline,
                    strikethrough: brush.strikethrough,
                    baseline_shift: brush.baseline_shift,
                    ascent: metrics.ascent,
                    descent: metrics.descent,
                    first_glyph: fg,
                    extra_glyphs: eg,
                    inline_svg,
                    ch,
                    text_range: range,
                    link_dest,
                });
            }
        }

        // Preserve hard line breaks created by `\n`
        if line_idx + 1 < line_count {
            let idx = atoms.len();
            if !matches!(
                atoms.last().map(|a| &a.kind),
                Some(AtomKind::HardBreak { .. })
            ) {
                atoms.push(InputAtom {
                    width: 0.0,
                    kind: AtomKind::HardBreak {
                        text_range: 0..0,
                        cluster_idx: idx,
                    },
                });
                if let Some(last_meta) = atom_meta.last().cloned() {
                    atom_meta.push(AtomRenderMeta {
                        first_glyph: None,
                        extra_glyphs: None,
                        inline_svg: None,
                        ch: '\n',
                        text_range: 0..0,
                        background: None,
                        ..last_meta
                    });
                }
            }
        }
    }

    // Shape a single hyphen glyph `-` using cached root font signature (eliminates O(N) Parley calls!)
    let hyphen_meta = if preserve_newlines {
        None
    } else {
        let hkey: HyphenCacheKey = (
            stylo_font_family_stack(root_style),
            root_font_size.to_bits(),
            root_style.get_font().font_weight.value().to_bits(),
            match stylo_font_style(root_style) {
                ParleyFontStyle::Normal => 0,
                ParleyFontStyle::Italic => 1,
                ParleyFontStyle::Oblique(_) => 2,
            },
        );
        hyphen_cache
            .entry(hkey)
            .or_insert_with(|| shape_hyphen_glyph(font_ctx, layout_cx, root_style, root_font_size))
            .clone()
    };

    let mut kp_config = extract_kp_config(root_style);
    if let Some(ref hm) = hyphen_meta {
        kp_config.hyphen_width = Some(hm.advance);
    }
    if preserve_newlines {
        kp_config.align = KpAlign::Left;
        kp_config.hyphenate = false;
        kp_config.cjk_autospace = false;
        kp_config.cjk_punct_trim = false;
        kp_config.hanging_punctuation = false;
    }

    InlineBlockCache {
        text,
        atoms,
        atom_meta,
        hyphen_meta,
        line_height: root_line_height,
        max_ascent,
        preserve_newlines,
        kp_config,
        solved_width: -1.0,
        solved_result: None,
    }
}

fn shape_hyphen_glyph(
    font_ctx: &mut FontContext,
    layout_cx: &mut LayoutContext<TextBrush>,
    root_style: &ComputedValues,
    font_size: f32,
) -> Option<HyphenGlyphMeta> {
    let mut b = layout_cx.ranged_builder(font_ctx, "-", 1.0, false);
    push_stylo_font_defaults(&mut b, root_style, TextBrush::default());
    b.push_default(StyleProperty::FontSize(font_size));
    let mut l = b.build("-");
    l.break_all_lines(None);
    let line = l.lines().next()?;
    let item = line.items().next()?;
    let parley::PositionedLayoutItem::GlyphRun(gr) = item else {
        return None;
    };
    let run = gr.run();
    let cluster = run.clusters().next()?;
    let glyph = cluster.glyphs().next()?;
    Some(HyphenGlyphMeta {
        font: run.font().clone(),
        font_size: run.font_size(),
        normalized_coords: run
            .normalized_coords()
            .iter()
            .map(|c| c.to_bits())
            .collect::<Vec<i16>>()
            .into(),
        glyph_id: glyph.id as u32,
        advance: cluster.advance(),
    })
}

fn push_stylo_font_defaults(
    builder: &mut parley::RangedBuilder<'_, TextBrush>,
    s: &ComputedValues,
    brush: TextBrush,
) {
    let fsize = s.get_font().font_size.computed_size().px();
    builder.push_default(StyleProperty::FontSize(fsize));
    builder.push_default(StyleProperty::FontWeight(ParleyFontWeight::new(
        s.get_font().font_weight.value(),
    )));
    builder.push_default(StyleProperty::FontStyle(stylo_font_style(s)));
    builder.push_default(StyleProperty::Brush(brush));
    let fam_stack = stylo_font_family_stack(s);
    if !fam_stack.is_empty() {
        builder.push_default(StyleProperty::FontFamily(FontFamily::from(
            fam_stack.as_str(),
        )));
    }
}

fn stylo_font_style(s: &ComputedValues) -> ParleyFontStyle {
    let fs = s.get_font().font_style;
    if fs == style::values::computed::font::FontStyle::ITALIC {
        ParleyFontStyle::Italic
    } else if fs == style::values::computed::font::FontStyle::NORMAL {
        ParleyFontStyle::Normal
    } else {
        ParleyFontStyle::Oblique(Some(fs.oblique_degrees()))
    }
}

fn stylo_font_family_stack(s: &ComputedValues) -> String {
    let mut parts = Vec::new();
    for fam in s.get_font().font_family.families.iter() {
        match fam {
            style::values::computed::font::SingleFontFamily::FamilyName(n) => {
                parts.push(format!("'{}'", n.name.as_str()));
            }
            style::values::computed::font::SingleFontFamily::Generic(g) => {
                let gstr = match g {
                    style::values::computed::font::GenericFontFamily::Serif => "serif",
                    style::values::computed::font::GenericFontFamily::SansSerif
                    | style::values::computed::font::GenericFontFamily::None => "sans-serif",
                    style::values::computed::font::GenericFontFamily::Monospace => "monospace",
                    style::values::computed::font::GenericFontFamily::Cursive => "cursive",
                    style::values::computed::font::GenericFontFamily::Fantasy => "fantasy",
                    style::values::computed::font::GenericFontFamily::SystemUi => "system-ui",
                };
                parts.push(gstr.to_string());
            }
        }
    }
    parts.join(", ")
}

fn resolve_line_height(s: &ComputedValues, font_size: f32) -> f32 {
    match s.get_font().line_height {
        StyloLineHeight::Normal => font_size * 1.4,
        StyloLineHeight::Number(n) => font_size * n.0,
        StyloLineHeight::Length(l) => l.0.px(),
    }
}

fn has_underline(s: &ComputedValues) -> bool {
    s.get_text()
        .text_decoration_line
        .contains(TextDecorationLine::UNDERLINE)
}

fn has_strikethrough(s: &ComputedValues) -> bool {
    s.get_text()
        .text_decoration_line
        .contains(TextDecorationLine::LINE_THROUGH)
}

// =========================================================================
// Taffy 0.17 LayoutTree Implementation bridged via `stylo_taffy`
// =========================================================================

struct TaffyDocument<'a> {
    tree: &'a mut DomTree,
    use_knuth_plass: bool,
}

impl TaffyDocument<'_> {
    fn style_for(
        &self,
        id: taffy::NodeId,
    ) -> TaffyStyloStyle<style::servo_arc::Arc<ComputedValues>> {
        let style = self.tree.nodes[usize::from(id)]
            .primary_style()
            .unwrap_or_else(|| {
                ComputedValues::initial_values_with_font_override(
                    style::properties::style_structs::Font::initial_values(),
                )
            });
        TaffyStyloStyle::new(style, StyleFlags::empty())
    }
}

struct NodeChildIter<'a> {
    slice: &'a [NodeId],
    idx: usize,
}

impl Iterator for NodeChildIter<'_> {
    type Item = taffy::NodeId;

    fn next(&mut self) -> Option<Self::Item> {
        let id = *self.slice.get(self.idx)?;
        self.idx += 1;
        Some(taffy::NodeId::from(id.0))
    }
}

impl taffy::TraversePartialTree for TaffyDocument<'_> {
    type ChildIter<'a>
        = NodeChildIter<'a>
    where
        Self: 'a;

    fn child_ids(&self, parent_node_id: taffy::NodeId) -> Self::ChildIter<'_> {
        NodeChildIter {
            slice: &self.tree.nodes[usize::from(parent_node_id)].layout_children,
            idx: 0,
        }
    }

    fn child_count(&self, parent_node_id: taffy::NodeId) -> usize {
        self.tree.nodes[usize::from(parent_node_id)]
            .layout_children
            .len()
    }

    fn get_child_id(&self, parent_node_id: taffy::NodeId, index: usize) -> taffy::NodeId {
        taffy::NodeId::from(self.tree.nodes[usize::from(parent_node_id)].layout_children[index].0)
    }
}

impl taffy::TraverseTree for TaffyDocument<'_> {}

impl taffy::LayoutPartialTree for TaffyDocument<'_> {
    type CoreContainerStyle<'a>
        = TaffyStyloStyle<style::servo_arc::Arc<ComputedValues>>
    where
        Self: 'a;
    type CustomIdent = style::Atom;

    fn get_core_container_style(&self, node_id: taffy::NodeId) -> Self::CoreContainerStyle<'_> {
        self.style_for(node_id)
    }

    fn set_unrounded_layout(&mut self, node_id: taffy::NodeId, layout: &taffy::Layout) {
        self.tree.nodes[usize::from(node_id)].taffy_layout = *layout;
    }

    fn resolve_calc_value(&self, _val: taffy::CalcHandle, _basis: f32) -> f32 {
        0.0
    }

    fn compute_child_layout(
        &mut self,
        node_id: taffy::NodeId,
        inputs: taffy::LayoutInput,
    ) -> taffy::LayoutOutput {
        let idx = usize::from(node_id);
        let is_inline_root = self.tree.nodes[idx].is_inline_root;
        let has_children = !self.tree.nodes[idx].layout_children.is_empty();

        if is_inline_root {
            let style = self.style_for(node_id);
            let use_kp = self.use_knuth_plass;
            return taffy::compute_leaf_layout(
                inputs,
                &style,
                |_val, _basis| 0.0,
                |known_dims, avail_space| {
                    measure_inline_node(&mut self.tree.nodes[idx], known_dims, avail_space, use_kp)
                },
            );
        }

        if !has_children {
            let style = self.style_for(node_id);
            let replaced = self.tree.nodes[idx]
                .as_element()
                .and_then(|e| e.replaced.clone());
            return taffy::compute_leaf_layout(
                inputs,
                &style,
                |_val, _basis| 0.0,
                |known_dims, avail_space| {
                    if let Some(ref rep) = replaced {
                        measure_replaced_box(rep, known_dims, avail_space)
                    } else {
                        Size {
                            width: known_dims.width.unwrap_or(0.0),
                            height: known_dims.height.unwrap_or(0.0),
                        }
                    }
                },
            );
        }

        let display = self.style_for(node_id).effective_display();
        match display.inside() {
            DisplayInside::Flex => taffy::compute_flexbox_layout(self, node_id, inputs),
            DisplayInside::Grid => taffy::compute_grid_layout(self, node_id, inputs),
            _ => taffy::compute_block_layout(self, node_id, inputs, None),
        }
    }
}

impl taffy::LayoutContainingBlock for TaffyDocument<'_> {
    type OofItemStyle<'a>
        = TaffyStyloStyle<style::servo_arc::Arc<ComputedValues>>
    where
        Self: 'a;

    fn get_oof_item_style(&self, node_id: taffy::NodeId) -> Self::OofItemStyle<'_> {
        self.style_for(node_id)
    }

    fn clear_hoisted_children(&mut self, _node_id: taffy::NodeId) {}

    fn add_hoisted_children(&mut self, _node_id: taffy::NodeId, _hoisted: &[taffy::NodeId]) {}
}

impl taffy::CacheTree for TaffyDocument<'_> {
    fn cache_get(
        &self,
        node_id: taffy::NodeId,
        input: &taffy::LayoutInput,
    ) -> Option<taffy::LayoutOutput> {
        self.tree.nodes[usize::from(node_id)].taffy_cache.get(input)
    }

    fn cache_store(
        &mut self,
        node_id: taffy::NodeId,
        input: &taffy::LayoutInput,
        layout_output: taffy::LayoutOutput,
    ) {
        self.tree.nodes[usize::from(node_id)]
            .taffy_cache
            .store(input, layout_output);
    }

    fn cache_clear(&mut self, node_id: taffy::NodeId) {
        self.tree.nodes[usize::from(node_id)].taffy_cache.clear();
    }
}

impl taffy::LayoutBlockContainer for TaffyDocument<'_> {
    type BlockContainerStyle<'a>
        = TaffyStyloStyle<style::servo_arc::Arc<ComputedValues>>
    where
        Self: 'a;
    type BlockItemStyle<'a>
        = TaffyStyloStyle<style::servo_arc::Arc<ComputedValues>>
    where
        Self: 'a;

    fn get_block_container_style(&self, node_id: taffy::NodeId) -> Self::BlockContainerStyle<'_> {
        self.style_for(node_id)
    }

    fn get_block_child_style(&self, child_node_id: taffy::NodeId) -> Self::BlockItemStyle<'_> {
        self.style_for(child_node_id)
    }
}

impl taffy::LayoutFlexboxContainer for TaffyDocument<'_> {
    type FlexboxContainerStyle<'a>
        = TaffyStyloStyle<style::servo_arc::Arc<ComputedValues>>
    where
        Self: 'a;
    type FlexboxItemStyle<'a>
        = TaffyStyloStyle<style::servo_arc::Arc<ComputedValues>>
    where
        Self: 'a;

    fn get_flexbox_container_style(
        &self,
        node_id: taffy::NodeId,
    ) -> Self::FlexboxContainerStyle<'_> {
        self.style_for(node_id)
    }

    fn get_flexbox_child_style(&self, child_node_id: taffy::NodeId) -> Self::FlexboxItemStyle<'_> {
        self.style_for(child_node_id)
    }
}

impl taffy::LayoutGridContainer for TaffyDocument<'_> {
    type GridContainerStyle<'a>
        = TaffyStyloStyle<style::servo_arc::Arc<ComputedValues>>
    where
        Self: 'a;
    type GridItemStyle<'a>
        = TaffyStyloStyle<style::servo_arc::Arc<ComputedValues>>
    where
        Self: 'a;

    fn get_grid_container_style(&self, node_id: taffy::NodeId) -> Self::GridContainerStyle<'_> {
        self.style_for(node_id)
    }

    fn get_grid_child_style(&self, child_node_id: taffy::NodeId) -> Self::GridItemStyle<'_> {
        self.style_for(child_node_id)
    }
}

impl taffy::RoundTree for TaffyDocument<'_> {
    fn get_unrounded_layout(&self, node_id: taffy::NodeId) -> taffy::Layout {
        self.tree.nodes[usize::from(node_id)].taffy_layout
    }

    fn set_final_layout(&mut self, node_id: taffy::NodeId, layout: &taffy::Layout) {
        self.tree.nodes[usize::from(node_id)].taffy_layout = *layout;
    }

    fn is_out_of_flow(&self, _node_id: taffy::NodeId) -> bool {
        false
    }

    fn hoisted_child_count(&self, _node_id: taffy::NodeId) -> usize {
        0
    }

    fn get_hoisted_child_id(&self, _node_id: taffy::NodeId, _index: usize) -> taffy::NodeId {
        unreachable!("no hoisted out-of-flow children in document flow")
    }
}

fn measure_replaced_box(
    rep: &ReplacedBox,
    known_dims: Size<Option<f32>>,
    avail_space: Size<AvailableSpace>,
) -> Size<f32> {
    let iw = rep.intrinsic_w.max(1.0);
    let ih = rep.intrinsic_h.max(1.0);
    let aspect = iw / ih;

    let (mut w, mut h) = match (rep.explicit_w, rep.explicit_h) {
        (Some(ew), Some(eh)) => (ew.max(1.0), eh.max(1.0)),
        (Some(ew), None) => (ew.max(1.0), (ew / aspect).max(1.0)),
        (None, Some(eh)) => ((eh * aspect).max(1.0), eh.max(1.0)),
        (None, None) => (iw, ih),
    };

    let max_w = match (avail_space.width, known_dims.width) {
        (AvailableSpace::Definite(aw), _) => Some(aw.max(1.0)),
        (_, Some(kw)) => Some(kw.max(1.0)),
        _ => None,
    };

    if let Some(mw) = max_w {
        if w > mw {
            let scale = mw / w;
            w = mw;
            h = (h * scale).max(1.0);
        }
    }

    Size {
        width: known_dims.width.unwrap_or(w.ceil()),
        height: known_dims.height.unwrap_or(h.ceil()),
    }
}

fn measure_inline_node(
    node: &mut crate::node::DomNode,
    known_dims: Size<Option<f32>>,
    avail_space: Size<AvailableSpace>,
    use_knuth_plass: bool,
) -> Size<f32> {
    let Some(cache) = node.inline_cache.as_mut() else {
        return Size::ZERO;
    };
    if cache.atoms.is_empty() {
        return Size::ZERO;
    }

    // Prefer Taffy's `avail_space.width` (which already subtracts padding & border content-box inset!)
    let max_width = match (avail_space.width, known_dims.width) {
        (AvailableSpace::Definite(w), _) => w.max(1.0),
        (_, Some(w)) => w.max(1.0),
        (AvailableSpace::MinContent, None) => {
            let max_atom = cache.atoms.iter().map(|a| a.width).fold(0.0f32, f32::max);
            max_atom.max(24.0)
        }
        (AvailableSpace::MaxContent, None) => {
            // Single-line natural width (split at hard breaks)
            let mut max_line = 0.0f32;
            let mut cur = 0.0f32;
            let mut hard_lines = 1usize;
            for atom in &cache.atoms {
                if matches!(atom.kind, AtomKind::HardBreak { .. }) {
                    max_line = max_line.max(cur);
                    cur = 0.0;
                    hard_lines += 1;
                } else {
                    cur += atom.width;
                }
            }
            max_line = max_line.max(cur);
            return Size {
                width: max_line.ceil(),
                height: (hard_lines as f32 * cache.line_height).ceil(),
            };
        }
    };

    if (cache.solved_width - max_width).abs() > 0.25 || cache.solved_result.is_none() {
        solve_inline(cache, max_width, use_knuth_plass);
    }

    let res = cache.solved_result.as_ref().unwrap();
    let measured_w = res
        .lines
        .iter()
        .map(|l| l.rendered_width)
        .fold(0.0f32, f32::max)
        .min(max_width);
    let measured_h = (res.lines.len().max(1) as f32) * cache.line_height;

    Size {
        width: known_dims.width.unwrap_or(measured_w.ceil()),
        height: known_dims.height.unwrap_or(measured_h.ceil()),
    }
}
