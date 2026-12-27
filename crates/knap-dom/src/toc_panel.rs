use std::sync::{Arc, Mutex};

use knap_i18n::Locale;
use knap_render::{DisplayList, DisplayListBuilder, PositionedGlyph};
use kurbo::{Point, Rect};
use parley::{FontContext, FontFamily, FontWeight, LayoutContext, StyleProperty};
use peniko::color::{AlphaColor, Srgb};

use crate::paint::TocItem;

#[derive(Debug, Clone)]
pub struct TocHitTarget {
    pub rect: Rect,
    pub target_y: f32,
}

/// Build a native, theme-aware Table of Contents sidebar `DisplayList` using `Parley` + `vello_cpu`.
pub fn build_toc_sidebar(
    font_ctx: &Arc<Mutex<FontContext>>,
    items: &[TocItem],
    active_scroll_y: f32,
    width: f32,
    height: f32,
    dark_mode: bool,
) -> (DisplayList, Vec<TocHitTarget>) {
    build_toc_sidebar_with_locale(
        font_ctx,
        items,
        active_scroll_y,
        width,
        height,
        dark_mode,
        Locale::default(),
    )
}

pub fn build_toc_sidebar_with_locale(
    font_ctx: &Arc<Mutex<FontContext>>,
    items: &[TocItem],
    active_scroll_y: f32,
    width: f32,
    height: f32,
    dark_mode: bool,
    locale: Locale,
) -> (DisplayList, Vec<TocHitTarget>) {
    let (bg, border, heading_col, text_col, active_col, active_bg) = if dark_mode {
        (
            AlphaColor::<Srgb>::new([0.095, 0.105, 0.128, 1.0]),
            AlphaColor::<Srgb>::new([0.172, 0.192, 0.235, 1.0]),
            AlphaColor::<Srgb>::new([0.545, 0.576, 0.650, 1.0]),
            AlphaColor::<Srgb>::new([0.78, 0.80, 0.85, 1.0]),
            AlphaColor::<Srgb>::new([0.478, 0.635, 0.968, 1.0]),
            AlphaColor::<Srgb>::new([0.145, 0.184, 0.270, 1.0]),
        )
    } else {
        (
            AlphaColor::<Srgb>::new([0.945, 0.938, 0.918, 1.0]),
            AlphaColor::<Srgb>::new([0.85, 0.84, 0.80, 1.0]),
            AlphaColor::<Srgb>::new([0.38, 0.40, 0.44, 1.0]),
            AlphaColor::<Srgb>::new([0.18, 0.20, 0.24, 1.0]),
            AlphaColor::<Srgb>::new([0.184, 0.372, 0.815, 1.0]),
            AlphaColor::<Srgb>::new([0.88, 0.91, 0.97, 1.0]),
        )
    };

    let mut builder = DisplayListBuilder::new(bg);
    builder.line(
        Point::new(width as f64 - 0.5, 0.0),
        Point::new(width as f64 - 0.5, height as f64),
        1.0,
        border,
    );

    let mut fctx = font_ctx.lock().unwrap();
    let mut lcx: LayoutContext<[u8; 4]> = LayoutContext::new();

    // Header label
    let mut y = 20.0f32;
    draw_single_line(
        &mut fctx,
        &mut lcx,
        &mut builder,
        locale.outline(),
        16.0,
        y,
        width - 32.0,
        11.5,
        FontWeight::BOLD,
        heading_col,
    );
    y += 28.0;

    // Determine currently active heading (last heading with y <= active_scroll_y + 32)
    let active_idx = items
        .iter()
        .enumerate()
        .rev()
        .find(|(_, item)| item.y <= active_scroll_y + 36.0)
        .map(|(i, _)| i)
        .or_else(|| (!items.is_empty()).then_some(0));

    let mut hits = Vec::with_capacity(items.len());
    let row_h = 28.0f32;

    for (idx, item) in items.iter().enumerate() {
        let indent = 14.0 + (item.level.saturating_sub(1).min(4) as f32) * 12.0;
        let is_active = active_idx == Some(idx);
        let row_rect = Rect::new(8.0, y as f64, (width - 8.0) as f64, (y + row_h) as f64);

        if is_active {
            builder.fill_rect(row_rect, 5.0, active_bg);
            builder.fill_rect(
                Rect::new(8.0, (y + 5.0) as f64, 11.0, (y + row_h - 5.0) as f64),
                1.5,
                active_col,
            );
        }

        let max_w = (width - indent - 14.0).max(40.0);
        let weight = if item.level == 1 || is_active {
            FontWeight::SEMI_BOLD
        } else {
            FontWeight::NORMAL
        };
        draw_single_line(
            &mut fctx,
            &mut lcx,
            &mut builder,
            &item.title,
            indent,
            y + 5.0,
            max_w,
            13.0,
            weight,
            if is_active { active_col } else { text_col },
        );

        hits.push(TocHitTarget {
            rect: row_rect,
            target_y: item.y,
        });
        y += row_h + 2.0;
    }

    builder.set_dimensions(width, height.max(y + 16.0));
    (builder.finish(), hits)
}

#[allow(clippy::too_many_arguments)]
fn draw_single_line(
    fctx: &mut FontContext,
    lcx: &mut LayoutContext<[u8; 4]>,
    builder: &mut DisplayListBuilder,
    text: &str,
    x: f32,
    y_top: f32,
    max_width: f32,
    font_size: f32,
    weight: FontWeight,
    color: AlphaColor<Srgb>,
) {
    let mut b = lcx.ranged_builder(fctx, text, 1.0, false);
    b.push_default(StyleProperty::FontSize(font_size));
    b.push_default(StyleProperty::FontWeight(weight));
    b.push_default(StyleProperty::FontFamily(FontFamily::from(
        "'Noto Sans CJK SC', 'Inter', sans-serif",
    )));
    let mut layout = b.build(text);
    layout.break_all_lines(None);

    let Some(line) = layout.lines().next() else {
        return;
    };
    let mut cx = x;
    let baseline = y_top + font_size * 1.1;

    for run in line.runs() {
        let font = run.font().clone();
        let fsize = run.font_size();
        let coords: Vec<i16> = run
            .normalized_coords()
            .iter()
            .map(|c| c.to_bits())
            .collect();
        let mut glyphs = Vec::new();
        for cluster in run.clusters() {
            if cx + cluster.advance() > x + max_width {
                break;
            }
            let mut gx = 0.0f32;
            for g in cluster.glyphs() {
                glyphs.push(PositionedGlyph {
                    id: g.id as u32,
                    x: cx + gx + g.x,
                    y: baseline - g.y,
                });
                gx += g.advance;
            }
            cx += cluster.advance();
        }
        builder.glyph_run(
            y_top,
            y_top + font_size * 1.5,
            font,
            fsize,
            coords,
            color,
            glyphs,
        );
    }
}
