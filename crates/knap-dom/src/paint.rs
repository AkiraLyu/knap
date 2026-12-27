use std::collections::HashMap;

use knap_ofm::TocEntry;
use knap_render::{DisplayList, DisplayListBuilder, PositionedGlyph};
use kurbo::{Point, Rect};
use peniko::FontData;
use peniko::color::{AlphaColor, Srgb};
use style::properties::ComputedValues;

use crate::icons::{callout_icon, chevron_icon};
use crate::node::{DomTree, InlineBlockCache, NodeId, ReplacedKind};
use crate::stylo_glue::{bg_color_of, computed_color_to_peniko, text_color_of};

#[derive(Debug, Clone)]
pub enum HitRegion {
    CalloutToggle { callout_id: usize, rect: Rect },
    Link { dest: String, rect: Rect },
}

#[derive(Debug, Clone)]
pub struct TocItem {
    pub level: u8,
    pub title: String,
    pub slug: String,
    pub y: f32,
}

#[derive(Debug, Clone)]
pub struct SelectableLine {
    pub y0: f32,
    pub y1: f32,
    /// `(x_start, x_end, char)` in document logical coordinates.
    pub chars: Vec<(f32, f32, char)>,
    // Each hit box corresponds to a whole cluster, which may contain several
    // scalars or stand for a rendered equation. Offsets index the copy text.
    text: String,
    offsets: Vec<usize>,
    separator_before: String,
}

#[derive(Debug, Clone, Default)]
pub struct RenderStats {
    pub dom_ms: f64,
    pub style_ms: f64,
    pub layout_kp_ms: f64,
    pub display_list_ms: f64,
    pub total_ms: f64,
    pub paragraph_count: usize,
    pub total_lines: usize,
    pub hyphen_count: usize,
    pub display_items: usize,
    pub use_knuth_plass: bool,
}

pub struct DocumentScene {
    pub display_list: DisplayList,
    pub hit_regions: Vec<HitRegion>,
    pub anchors: HashMap<String, f32>,
    pub toc_items: Vec<TocItem>,
    pub selectable_lines: Vec<SelectableLine>,
    pub stats: RenderStats,
}

impl DocumentScene {
    fn normalize_pair(&self, p0: (f32, f32), p1: (f32, f32)) -> ((f32, f32), (f32, f32)) {
        let same_line = self
            .selectable_lines
            .iter()
            .any(|line| line.y0 <= p0.1.min(p1.1) && p0.1.max(p1.1) <= line.y1);
        let in_order = if same_line {
            p0.0 <= p1.0
        } else {
            p0.1 <= p1.1
        };
        if in_order { (p0, p1) } else { (p1, p0) }
    }

    /// Compute per-line highlight rectangles in document logical coordinates for translucent selection overlay.
    pub fn selection_rects(&self, p0: (f32, f32), p1: (f32, f32)) -> Vec<Rect> {
        let (start, end) = self.normalize_pair(p0, p1);
        let mut rects = Vec::new();
        for line in &self.selectable_lines {
            if line.y1 < start.1 || line.y0 > end.1 {
                continue;
            }
            let same_start = start.1 >= line.y0 && start.1 <= line.y1;
            let same_end = end.1 >= line.y0 && end.1 <= line.y1;
            let mut min_x = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            for &(x0, x1, _) in &line.chars {
                let cx = (x0 + x1) * 0.5;
                if same_start && cx < start.0 {
                    continue;
                }
                if same_end && cx > end.0 {
                    continue;
                }
                min_x = min_x.min(x0);
                max_x = max_x.max(x1);
            }
            if max_x > min_x {
                rects.push(Rect::new(
                    min_x as f64,
                    line.y0 as f64,
                    max_x as f64,
                    line.y1 as f64,
                ));
            }
        }
        rects
    }

    /// Extract plain logical text selected between two document logical points.
    pub fn extract_selection(&self, p0: (f32, f32), p1: (f32, f32)) -> String {
        let (start, end) = self.normalize_pair(p0, p1);
        let mut out = String::new();
        for line in &self.selectable_lines {
            if line.y1 < start.1 || line.y0 > end.1 {
                continue;
            }
            let same_start = start.1 >= line.y0 && start.1 <= line.y1;
            let same_end = end.1 >= line.y0 && end.1 <= line.y1;
            let mut wrote = false;
            for (i, &(x0, x1, _)) in line.chars.iter().enumerate() {
                let cx = (x0 + x1) * 0.5;
                if same_start && cx < start.0 {
                    continue;
                }
                if same_end && cx > end.0 {
                    continue;
                }
                if !wrote && !out.is_empty() {
                    out.push_str(&line.separator_before);
                }
                out.push_str(&line.text[line.offsets[i]..line.offsets[i + 1]]);
                wrote = true;
            }
        }
        out
    }

    /// Return word selection endpoints for double-click at document logical coordinate `pt`.
    pub fn word_bounds_at(&self, pt: (f32, f32)) -> Option<((f32, f32), (f32, f32))> {
        let line = self
            .selectable_lines
            .iter()
            .find(|l| pt.1 >= l.y0 && pt.1 <= l.y1)?;
        let hit_idx = line
            .chars
            .iter()
            .position(|&(x0, x1, _)| pt.0 >= x0 && pt.0 <= x1)?;
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        let target_is_word = is_word(line.chars[hit_idx].2);
        let mut lo = hit_idx;
        while lo > 0 && is_word(line.chars[lo - 1].2) == target_is_word {
            lo -= 1;
        }
        let mut hi = hit_idx;
        while hi + 1 < line.chars.len() && is_word(line.chars[hi + 1].2) == target_is_word {
            hi += 1;
        }
        let mid_y = (line.y0 + line.y1) * 0.5;
        Some(((line.chars[lo].0, mid_y), (line.chars[hi].1, mid_y)))
    }

    /// Return whole-line selection endpoints for triple-click at document logical coordinate `pt`.
    pub fn line_bounds_at(&self, pt: (f32, f32)) -> Option<((f32, f32), (f32, f32))> {
        let line = self
            .selectable_lines
            .iter()
            .find(|l| pt.1 >= l.y0 && pt.1 <= l.y1)?;
        let first = line.chars.first()?;
        let last = line.chars.last()?;
        let mid_y = (line.y0 + line.y1) * 0.5;
        Some(((first.0, mid_y), (last.1, mid_y)))
    }
}

pub fn paint_document(tree: &DomTree, viewport_width: f32, raw_toc: &[TocEntry]) -> DocumentScene {
    let page_bg = tree.nodes[tree.body_id.0]
        .primary_style()
        .map(|s| bg_color_of(&s))
        .filter(|c| c.components[3] > 0.01)
        .unwrap_or_else(|| AlphaColor::new([0.08, 0.09, 0.10, 1.0]));

    let mut builder = DisplayListBuilder::new(page_bg);
    let mut hit_regions = Vec::new();
    let mut anchors = HashMap::new();
    let mut selectable_lines = Vec::new();

    paint_node(
        tree,
        tree.html_id,
        0.0,
        0.0,
        &mut builder,
        &mut hit_regions,
        &mut anchors,
        &mut selectable_lines,
    );

    let html_layout = tree.nodes[tree.html_id.0].taffy_layout;
    let total_h = html_layout.size.height.max(100.0);
    builder.set_dimensions(viewport_width.max(html_layout.size.width), total_h);

    let toc_items = raw_toc
        .iter()
        .map(|entry| TocItem {
            level: entry.level,
            title: entry.title.clone(),
            slug: entry.slug.clone(),
            y: anchors.get(&entry.slug).copied().unwrap_or(0.0),
        })
        .collect();

    DocumentScene {
        display_list: builder.finish(),
        hit_regions,
        anchors,
        toc_items,
        selectable_lines,
        stats: RenderStats::default(),
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_node(
    tree: &DomTree,
    id: NodeId,
    parent_x: f32,
    parent_y: f32,
    builder: &mut DisplayListBuilder,
    hit_regions: &mut Vec<HitRegion>,
    anchors: &mut HashMap<String, f32>,
    selectable_lines: &mut Vec<SelectableLine>,
) {
    let node = &tree.nodes[id.0];
    let layout = node.taffy_layout;
    let x = parent_x + layout.location.x;
    let y = parent_y + layout.location.y;
    let w = layout.size.width;
    let h = layout.size.height;

    let rect = Rect::new(x as f64, y as f64, (x + w) as f64, (y + h) as f64);

    if let Some(el) = node.as_element() {
        if let Some(ref anchor) = el.anchor_id {
            anchors.insert(anchor.clone(), y);
        }
        if let Some(cid) = el.callout_toggle_id {
            hit_regions.push(HitRegion::CalloutToggle {
                callout_id: cid,
                rect,
            });
        }
    }

    let style_opt = node.primary_style();
    if let Some(ref style) = style_opt {
        let radius = border_radius_px(style);

        if id != tree.html_id && id != tree.body_id {
            let bg = bg_color_of(style);
            if bg.components[3] > 0.005 {
                builder.fill_rect(rect, radius, bg);
            }
        }

        paint_borders(style, rect, radius, layout.border, builder);

        // Paint block-level replaced vector/image content (Display Math, Mermaid diagrams, local Images)
        if let Some(el) = node.as_element() {
            if let Some(ref rep) = el.replaced {
                let inner_x = (x + layout.border.left + layout.padding.left) as f64;
                let inner_y = (y + layout.border.top + layout.padding.top) as f64;
                let inner_w = (w
                    - layout.border.left
                    - layout.border.right
                    - layout.padding.left
                    - layout.padding.right)
                    .max(1.0) as f64;
                let inner_h = (h
                    - layout.border.top
                    - layout.border.bottom
                    - layout.padding.top
                    - layout.padding.bottom)
                    .max(1.0) as f64;

                let iw = rep.intrinsic_w.max(1.0) as f64;
                let ih = rep.intrinsic_h.max(1.0) as f64;
                let aspect = iw / ih;
                let (mut draw_w, mut draw_h) = match (rep.explicit_w, rep.explicit_h) {
                    (Some(ew), Some(eh)) => (ew as f64, eh as f64),
                    (Some(ew), None) => (ew as f64, ew as f64 / aspect),
                    (None, Some(eh)) => (eh as f64 * aspect, eh as f64),
                    (None, None) => (iw, ih),
                };
                if draw_w > inner_w {
                    let s = inner_w / draw_w;
                    draw_w = inner_w;
                    draw_h *= s;
                }
                if draw_h > inner_h {
                    let s = inner_h / draw_h;
                    draw_h = inner_h;
                    draw_w *= s;
                }

                let center = match &rep.kind {
                    ReplacedKind::Svg { center, .. } | ReplacedKind::Image { center, .. } => {
                        *center
                    }
                };
                let dx = if center {
                    inner_x + ((inner_w - draw_w) * 0.5).max(0.0)
                } else {
                    inner_x
                };
                let dy = inner_y + ((inner_h - draw_h) * 0.5).max(0.0);
                let target_rect = Rect::new(dx, dy, dx + draw_w, dy + draw_h);

                match &rep.kind {
                    ReplacedKind::Svg {
                        tree: svg_tree,
                        tint_with_text_color,
                        ..
                    } => {
                        let tint = tint_with_text_color.then(|| text_color_of(style));
                        builder.svg(svg_tree.clone(), target_rect, tint);
                    }
                    ReplacedKind::Image { pixmap, .. } => {
                        builder.image(pixmap.clone(), target_rect, radius);
                    }
                }
            }
        }

        // Paint Lucide vector SVG icons & fold chevrons in the left padding gutter of Callout titles and `<summary>`
        if let Some(el) = node.as_element() {
            let icon_color = text_color_of(style);
            let icon_sz = 15.0;
            let base_y = (y + layout.border.top + layout.padding.top) as f64
                + ((h
                    - layout.border.top
                    - layout.border.bottom
                    - layout.padding.top
                    - layout.padding.bottom)
                    .min(24.0) as f64
                    - icon_sz)
                    * 0.5;
            let mut cursor_x = (x + layout.border.left) as f64;

            if let Some(collapsed) = el.fold_chevron_collapsed {
                if let Some(svg_tree) = chevron_icon(collapsed) {
                    let r = Rect::new(cursor_x, base_y, cursor_x + icon_sz, base_y + icon_sz);
                    builder.svg(svg_tree, r, Some(icon_color));
                    cursor_x += icon_sz + 3.0;
                }
            }
            if let Some(ref icon_kind) = el.callout_icon {
                if let Some(svg_tree) = callout_icon(icon_kind) {
                    let r = Rect::new(cursor_x, base_y, cursor_x + icon_sz, base_y + icon_sz);
                    builder.svg(svg_tree, r, Some(icon_color));
                }
            }
        }
    }

    if let Some(cache) = &node.inline_cache {
        let content_x = x + layout.border.left + layout.padding.left;
        let content_y = y + layout.border.top + layout.padding.top;
        paint_inline_cache(
            cache,
            content_x,
            content_y,
            builder,
            hit_regions,
            selectable_lines,
        );
    }

    for &cid in &node.layout_children {
        paint_node(
            tree,
            cid,
            x,
            y,
            builder,
            hit_regions,
            anchors,
            selectable_lines,
        );
    }
}

fn border_radius_px(style: &ComputedValues) -> f64 {
    let r = &style.get_border().border_top_left_radius.0.width;
    r.0.to_length().map_or(0.0, |l| l.px() as f64)
}

fn paint_borders(
    style: &ComputedValues,
    rect: Rect,
    radius: f64,
    border: taffy::Rect<f32>,
    builder: &mut DisplayListBuilder,
) {
    let b = style.get_border();
    let uniform = (border.top - border.right).abs() < 0.01
        && (border.top - border.bottom).abs() < 0.01
        && (border.top - border.left).abs() < 0.01
        && border.top > 0.0;

    if uniform {
        let col = computed_color_to_peniko(style, &b.border_top_color);
        let inset = border.top as f64 * 0.5;
        let stroke_r = rect.inset(-inset);
        builder.stroke_rect(stroke_r, radius, border.top as f64, col);
        return;
    }

    if border.top > 0.0 {
        let col = computed_color_to_peniko(style, &b.border_top_color);
        let y = rect.y0 + border.top as f64 * 0.5;
        builder.line(
            Point::new(rect.x0, y),
            Point::new(rect.x1, y),
            border.top as f64,
            col,
        );
    }
    if border.bottom > 0.0 {
        let col = computed_color_to_peniko(style, &b.border_bottom_color);
        let y = rect.y1 - border.bottom as f64 * 0.5;
        builder.line(
            Point::new(rect.x0, y),
            Point::new(rect.x1, y),
            border.bottom as f64,
            col,
        );
    }
    if border.left > 0.0 {
        let col = computed_color_to_peniko(style, &b.border_left_color);
        let x = rect.x0 + border.left as f64 * 0.5;
        builder.line(
            Point::new(x, rect.y0),
            Point::new(x, rect.y1),
            border.left as f64,
            col,
        );
    }
    if border.right > 0.0 {
        let col = computed_color_to_peniko(style, &b.border_right_color);
        let x = rect.x1 - border.right as f64 * 0.5;
        builder.line(
            Point::new(x, rect.y0),
            Point::new(x, rect.y1),
            border.right as f64,
            col,
        );
    }
}

fn paint_inline_cache(
    cache: &InlineBlockCache,
    origin_x: f32,
    origin_y: f32,
    builder: &mut DisplayListBuilder,
    hit_regions: &mut Vec<HitRegion>,
    selectable_lines: &mut Vec<SelectableLine>,
) {
    let Some(res) = &cache.solved_result else {
        return;
    };

    let lh = cache.line_height;
    let leading_half = ((lh - cache.max_ascent * 1.25) * 0.5).max(0.0);

    let mut previous_end = None;
    for (line_idx, line) in res.lines.iter().enumerate() {
        let line_top = origin_y + (line_idx as f32) * lh;
        let baseline_y = line_top + leading_half + cache.max_ascent;
        let line_bottom = line_top + lh;

        struct ActiveRun {
            font: FontData,
            font_size: f32,
            normalized_coords: Vec<i16>,
            color: AlphaColor<Srgb>,
            glyphs: Vec<PositionedGlyph>,
        }
        let mut active_run: Option<ActiveRun> = None;

        let flush_run = |run_opt: &mut Option<ActiveRun>, builder: &mut DisplayListBuilder| {
            if let Some(r) = run_opt.take() {
                builder.glyph_run(
                    line_top,
                    line_bottom,
                    r.font,
                    r.font_size,
                    r.normalized_coords,
                    r.color,
                    r.glyphs,
                );
            }
        };

        let mut sel_chars = Vec::with_capacity(line.placements.len());

        let mut text = String::new();
        let mut offsets = Vec::with_capacity(line.placements.len() + 1);
        let mut separator_before = String::new();
        for p in &line.placements {
            let Some(meta) = cache.atom_meta.get(p.atom_idx) else {
                continue;
            };
            let gx = origin_x + p.x;
            if sel_chars.is_empty() {
                // A soft wrap may have discarded a space, or split a word
                // without consuming anything. Only source breaks add newlines.
                let gap = previous_end
                    .and_then(|end| cache.text.get(end..meta.text_range.start))
                    .unwrap_or("\n");
                separator_before.push_str(gap);
            }
            previous_end = Some(meta.text_range.end);
            offsets.push(text.len());
            if let Some(svg) = &meta.inline_svg {
                text.push('$');
                text.push_str(&svg.latex);
                text.push('$');
            } else {
                text.push_str(&cache.text[meta.text_range.clone()]);
            }
            sel_chars.push((gx, gx + p.width, meta.ch));

            if let Some(bg) = meta.background {
                let bg_rect = Rect::new(
                    gx as f64 - 1.0,
                    (baseline_y - meta.ascent - 1.5) as f64,
                    (gx + p.width) as f64 + 1.0,
                    (baseline_y + meta.descent + 1.5) as f64,
                );
                builder.fill_rect(bg_rect, 3.0, bg);
            }

            if let Some(ref dest) = meta.link_dest {
                let link_rect = Rect::new(
                    gx as f64,
                    line_top as f64,
                    (gx + p.width) as f64,
                    line_bottom as f64,
                );
                if let Some(HitRegion::Link {
                    dest: prev_dest,
                    rect: prev_rect,
                }) = hit_regions.last_mut()
                {
                    if prev_dest == dest && (prev_rect.y0 - link_rect.y0).abs() < 1.0 {
                        prev_rect.x1 = prev_rect.x1.max(link_rect.x1);
                    } else {
                        hit_regions.push(HitRegion::Link {
                            dest: dest.clone(),
                            rect: link_rect,
                        });
                    }
                } else {
                    hit_regions.push(HitRegion::Link {
                        dest: dest.clone(),
                        rect: link_rect,
                    });
                }
            }

            if meta.underline {
                let uy = (baseline_y + 2.5) as f64;
                builder.line(
                    Point::new(gx as f64, uy),
                    Point::new((gx + p.width) as f64, uy),
                    1.0,
                    meta.color,
                );
            }
            if meta.strikethrough {
                let sy = (baseline_y - meta.ascent * 0.35) as f64;
                builder.line(
                    Point::new(gx as f64, sy),
                    Point::new((gx + p.width) as f64, sy),
                    1.2,
                    meta.color,
                );
            }

            // Inline Math vector SVG aligned to the exact mathematical baseline!
            if let Some(ref isvg) = meta.inline_svg {
                flush_run(&mut active_run, builder);
                let top = (baseline_y - isvg.baseline) as f64;
                let r = Rect::new(
                    gx as f64,
                    top,
                    (gx + isvg.width) as f64,
                    top + isvg.height as f64,
                );
                let tint = isvg.tint_with_text_color.then_some(meta.color);
                builder.svg(isvg.tree.clone(), r, tint);
            }

            if let Some(first_g) = meta.first_glyph {
                let same_run = active_run.as_ref().is_some_and(|r| {
                    r.font.data.id() == meta.font.data.id()
                        && r.font.index == meta.font.index
                        && (r.font_size - meta.font_size).abs() < 0.01
                        && r.color == meta.color
                        && r.normalized_coords.as_slice() == &*meta.normalized_coords
                });
                if !same_run {
                    flush_run(&mut active_run, builder);
                    active_run = Some(ActiveRun {
                        font: meta.font.clone(),
                        font_size: meta.font_size,
                        normalized_coords: meta.normalized_coords.to_vec(),
                        color: meta.color,
                        glyphs: Vec::new(),
                    });
                }
                if let Some(run) = active_run.as_mut() {
                    run.glyphs.push(PositionedGlyph {
                        id: first_g.id,
                        x: gx + first_g.x_offset,
                        y: baseline_y + meta.baseline_shift - first_g.y_offset,
                    });
                    if let Some(ref extras) = meta.extra_glyphs {
                        for g in extras.iter() {
                            run.glyphs.push(PositionedGlyph {
                                id: g.id,
                                x: gx + g.x_offset,
                                y: baseline_y + meta.baseline_shift - g.y_offset,
                            });
                        }
                    }
                }
            }

            if p.trailing_hyphen {
                if let Some(ref hm) = cache.hyphen_meta {
                    flush_run(&mut active_run, builder);
                    builder.glyph_run(
                        line_top,
                        line_bottom,
                        hm.font.clone(),
                        hm.font_size,
                        hm.normalized_coords.to_vec(),
                        meta.color,
                        vec![PositionedGlyph {
                            id: hm.glyph_id,
                            x: gx + p.width,
                            y: baseline_y,
                        }],
                    );
                }
            }
        }

        flush_run(&mut active_run, builder);
        if !sel_chars.is_empty() {
            offsets.push(text.len());
            selectable_lines.push(SelectableLine {
                text,
                offsets,
                separator_before,
                y0: line_top,
                y1: line_bottom,
                chars: sel_chars,
            });
        }
    }
}
