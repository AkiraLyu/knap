use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use kurbo::{Affine, BezPath, Cap, Join, Line, Rect, RoundedRect, Shape, Stroke};
use peniko::color::{AlphaColor, Srgb};
use usvg::tiny_skia_path::PathSegment;
use vello_cpu::color::PremulRgba8;
use vello_cpu::peniko::{Extend, ImageSampler};
use vello_cpu::{
    Glyph, Image, ImageSource, Level, Pixmap, RenderContext, RenderSettings, Resources,
};

use crate::display_list::{DisplayCommand, DisplayList};

/// Decode a local raster image (PNG, JPEG, WebP, GIF) into a premultiplied `vello_cpu::Pixmap`.
pub fn decode_image_to_pixmap(path: &Path) -> Result<(Arc<Pixmap>, u32, u32), String> {
    let img =
        image::open(path).map_err(|e| format!("image decode error ({}): {e}", path.display()))?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 || w > u16::MAX as u32 || h > u16::MAX as u32 {
        return Err(format!("unsupported image dimensions {w}x{h}"));
    }
    let mut pixmap = Pixmap::new(w as u16, h as u16);
    for (dst, src) in pixmap.data_mut().iter_mut().zip(rgba.pixels()) {
        let [r, g, b, a] = src.0;
        let a_u16 = a as u16;
        *dst = PremulRgba8 {
            r: ((r as u16 * a_u16 + 127) / 255) as u8,
            g: ((g as u16 * a_u16 + 127) / 255) as u8,
            b: ((b as u16 * a_u16 + 127) / 255) as u8,
            a,
        };
    }
    Ok((Arc::new(pixmap), w, h))
}

pub const TILE_HEIGHT_PX: u16 = 512;

/// Translucent UI highlight rectangle (e.g., text selection) composited in document logical coordinates
/// directly over the framebuffer without invalidating cached document tiles.
#[derive(Debug, Clone, Copy)]
pub struct OverlayRect {
    pub rect: Rect,
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub alpha: u8,
}

/// Rasterize a logical vertical slice `[y_offset_logical, y_offset_logical + height_px / scale]`
/// of `list` into a premultiplied RGBA8 `Pixmap`.
pub fn render_region_to_pixmap(
    list: &DisplayList,
    width_px: u16,
    height_px: u16,
    y_offset_logical: f32,
    scale: f32,
    resources: &mut Resources,
) -> Pixmap {
    let mut ctx = RenderContext::new_with(
        width_px,
        height_px,
        RenderSettings {
            level: Level::new(),
            num_threads: 0,
        },
    );

    ctx.set_transform(Affine::IDENTITY);
    ctx.set_paint(list.background);
    ctx.fill_rect(&Rect::new(0.0, 0.0, width_px as f64, height_px as f64));

    let y_start = y_offset_logical;
    let y_end = y_offset_logical + (height_px as f32 / scale.max(0.1));
    let visible = list.query_visible(y_start - 4.0, y_end + 4.0);

    let base_transform =
        Affine::scale(scale as f64) * Affine::translate((0.0, -(y_offset_logical as f64)));
    ctx.set_transform(base_transform);

    for entry in visible {
        match &entry.cmd {
            DisplayCommand::FillRect {
                rect,
                radius,
                color,
            } => {
                ctx.set_transform(base_transform);
                ctx.set_paint(*color);
                if *radius > 0.05 {
                    let rrect = RoundedRect::from_rect(*rect, *radius);
                    let path: BezPath = rrect.to_path(0.1);
                    ctx.fill_path(&path);
                } else {
                    ctx.fill_rect(rect);
                }
            }
            DisplayCommand::StrokeRect {
                rect,
                radius,
                width,
                color,
            } => {
                ctx.set_transform(base_transform);
                ctx.set_paint(*color);
                ctx.set_stroke(Stroke::new(*width));
                if *radius > 0.05 {
                    let rrect = RoundedRect::from_rect(*rect, *radius);
                    let path: BezPath = rrect.to_path(0.1);
                    ctx.stroke_path(&path);
                } else {
                    ctx.stroke_rect(rect);
                }
            }
            DisplayCommand::Line {
                p0,
                p1,
                width,
                color,
            } => {
                ctx.set_transform(base_transform);
                ctx.set_paint(*color);
                ctx.set_stroke(Stroke::new(*width));
                let path: BezPath = Line::new(*p0, *p1).to_path(0.1);
                ctx.stroke_path(&path);
            }
            DisplayCommand::Svg { tree, rect, tint } => {
                let sz = tree.size();
                if sz.width() > 0.0 && sz.height() > 0.0 {
                    let sx = rect.width() / sz.width() as f64;
                    let sy = rect.height() / sz.height() as f64;
                    let svg_xform = base_transform
                        * Affine::translate((rect.x0, rect.y0))
                        * Affine::scale_non_uniform(sx, sy);
                    render_usvg_group(&mut ctx, tree.root(), svg_xform, 1.0, *tint);
                    ctx.set_transform(base_transform);
                }
            }
            DisplayCommand::Image {
                pixmap,
                rect,
                radius,
            } => {
                let pw = pixmap.width().max(1) as f64;
                let ph = pixmap.height().max(1) as f64;
                let sx = rect.width() / pw;
                let sy = rect.height() / ph;
                ctx.set_transform(base_transform);
                ctx.set_paint_transform(
                    Affine::translate((rect.x0, rect.y0)) * Affine::scale_non_uniform(sx, sy),
                );
                ctx.set_paint(Image {
                    image: ImageSource::Pixmap(Arc::clone(pixmap)),
                    sampler: ImageSampler {
                        x_extend: Extend::Pad,
                        y_extend: Extend::Pad,
                        ..Default::default()
                    },
                });
                if *radius > 0.05 {
                    let path: BezPath = RoundedRect::from_rect(*rect, *radius).to_path(0.1);
                    ctx.fill_path(&path);
                } else {
                    ctx.fill_rect(rect);
                }
                ctx.set_paint_transform(Affine::IDENTITY);
            }
            DisplayCommand::GlyphRun {
                font,
                font_size,
                normalized_coords,
                color,
                glyphs,
            } => {
                ctx.set_transform(base_transform);
                ctx.set_paint(*color);
                let iter = glyphs.iter().map(|g| Glyph {
                    id: g.id,
                    x: g.x,
                    y: g.y,
                });
                let _ = ctx
                    .glyph_run(resources, font)
                    .font_size(*font_size)
                    .atlas_cache(true)
                    .normalized_coords(normalized_coords)
                    .fill_glyphs(iter);
            }
        }
    }

    let mut pixmap = Pixmap::new(width_px, height_px);
    ctx.flush();
    ctx.render(&mut pixmap, resources);
    pixmap
}

fn usvg_transform_to_affine(t: usvg::Transform) -> Affine {
    Affine::new([
        t.sx as f64,
        t.ky as f64,
        t.kx as f64,
        t.sy as f64,
        t.tx as f64,
        t.ty as f64,
    ])
}

fn usvg_path_to_bez(path: &usvg::tiny_skia_path::Path) -> BezPath {
    let mut bez = BezPath::new();
    for seg in path.segments() {
        match seg {
            PathSegment::MoveTo(p) => bez.move_to((p.x as f64, p.y as f64)),
            PathSegment::LineTo(p) => bez.line_to((p.x as f64, p.y as f64)),
            PathSegment::QuadTo(p0, p1) => {
                bez.quad_to((p0.x as f64, p0.y as f64), (p1.x as f64, p1.y as f64))
            }
            PathSegment::CubicTo(p0, p1, p2) => bez.curve_to(
                (p0.x as f64, p0.y as f64),
                (p1.x as f64, p1.y as f64),
                (p2.x as f64, p2.y as f64),
            ),
            PathSegment::Close => bez.close_path(),
        }
    }
    bez
}

fn usvg_paint_color(
    paint: &usvg::Paint,
    opacity: f32,
    tint: Option<AlphaColor<Srgb>>,
) -> Option<AlphaColor<Srgb>> {
    if let Some(t) = tint {
        let mut comps = t.components;
        comps[3] *= opacity.clamp(0.0, 1.0);
        return Some(AlphaColor::new(comps));
    }
    match paint {
        usvg::Paint::Color(c) => Some(AlphaColor::new([
            c.red as f32 / 255.0,
            c.green as f32 / 255.0,
            c.blue as f32 / 255.0,
            opacity.clamp(0.0, 1.0),
        ])),
        usvg::Paint::LinearGradient(g) => g.stops().first().map(|s| {
            let c = s.color();
            AlphaColor::new([
                c.red as f32 / 255.0,
                c.green as f32 / 255.0,
                c.blue as f32 / 255.0,
                (opacity * s.opacity().get()).clamp(0.0, 1.0),
            ])
        }),
        usvg::Paint::RadialGradient(g) => g.stops().first().map(|s| {
            let c = s.color();
            AlphaColor::new([
                c.red as f32 / 255.0,
                c.green as f32 / 255.0,
                c.blue as f32 / 255.0,
                (opacity * s.opacity().get()).clamp(0.0, 1.0),
            ])
        }),
        _ => None,
    }
}

fn render_usvg_group(
    ctx: &mut RenderContext,
    group: &usvg::Group,
    parent_xform: Affine,
    parent_opacity: f32,
    tint: Option<AlphaColor<Srgb>>,
) {
    let local_xform = parent_xform * usvg_transform_to_affine(group.transform());
    let opacity = parent_opacity * group.opacity().get();

    for child in group.children() {
        match child {
            usvg::Node::Group(g) => {
                render_usvg_group(ctx, g, local_xform, opacity, tint);
            }
            usvg::Node::Text(t) => {
                render_usvg_group(ctx, t.flattened(), local_xform, opacity, tint);
            }
            usvg::Node::Path(p) => {
                if !p.is_visible() {
                    continue;
                }
                let bez = usvg_path_to_bez(p.data());
                ctx.set_transform(local_xform);

                if let Some(fill) = p.fill() {
                    if let Some(col) =
                        usvg_paint_color(fill.paint(), opacity * fill.opacity().get(), tint)
                    {
                        ctx.set_paint(col);
                        ctx.fill_path(&bez);
                    }
                }
                if let Some(stroke) = p.stroke() {
                    if let Some(col) =
                        usvg_paint_color(stroke.paint(), opacity * stroke.opacity().get(), tint)
                    {
                        let mut st = Stroke::new(stroke.width().get() as f64);
                        st.start_cap = match stroke.linecap() {
                            usvg::LineCap::Butt => Cap::Butt,
                            usvg::LineCap::Round => Cap::Round,
                            usvg::LineCap::Square => Cap::Square,
                        };
                        st.end_cap = st.start_cap;
                        st.join = match stroke.linejoin() {
                            usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => Join::Miter,
                            usvg::LineJoin::Round => Join::Round,
                            usvg::LineJoin::Bevel => Join::Bevel,
                        };
                        ctx.set_stroke(st);
                        ctx.set_paint(col);
                        ctx.stroke_path(&bez);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Export a viewport or full document slice to a PNG file on disk.
pub fn render_to_png(
    list: &DisplayList,
    width_px: u16,
    height_px: u16,
    y_offset_logical: f32,
    scale: f32,
    path: &Path,
) -> std::io::Result<()> {
    let mut resources = Resources::new();
    let pixmap = render_region_to_pixmap(
        list,
        width_px,
        height_px,
        y_offset_logical,
        scale,
        &mut resources,
    );
    let bytes = pixmap.into_png().map_err(|e| {
        std::io::Error::new(std::io::ErrorKind::Other, format!("PNG encode failed: {e}"))
    })?;
    std::fs::write(path, bytes)
}

/// Composite an optional left TOC sidebar and the main document `DisplayList` into a single PNG.
pub fn composite_with_sidebar_to_png(
    sidebar: &DisplayList,
    sidebar_width_px: u16,
    doc: &DisplayList,
    doc_width_px: u16,
    height_px: u16,
    y_offset_logical: f32,
    scale: f32,
    path: &Path,
) -> std::io::Result<()> {
    let mut resources = Resources::new();
    let side_pm = render_region_to_pixmap(
        sidebar,
        sidebar_width_px,
        height_px,
        0.0,
        scale,
        &mut resources,
    );
    let doc_pm = render_region_to_pixmap(
        doc,
        doc_width_px,
        height_px,
        y_offset_logical,
        scale,
        &mut resources,
    );

    let total_w = sidebar_width_px.saturating_add(doc_width_px);
    let mut combined = Pixmap::new(total_w, height_px);
    let dst = combined.data_mut();
    let sw = sidebar_width_px as usize;
    let dw = doc_width_px as usize;
    let tw = total_w as usize;
    let side_data = side_pm.data();
    let doc_data = doc_pm.data();

    for row in 0..(height_px as usize) {
        let d_row = row * tw;
        dst[d_row..d_row + sw].copy_from_slice(&side_data[row * sw..row * sw + sw]);
        dst[d_row + sw..d_row + sw + dw].copy_from_slice(&doc_data[row * dw..row * dw + dw]);
    }

    let bytes = combined.into_png().map_err(|e| {
        std::io::Error::new(std::io::ErrorKind::Other, format!("PNG encode failed: {e}"))
    })?;
    std::fs::write(path, bytes)
}

/// Horizontal band tile cache for locked 120Hz+ scrolling with bounded RAM footprint.
pub struct TileCache {
    resources: Resources,
    tiles: HashMap<u32, Pixmap>,
    cached_width: u16,
    cached_scale_bits: u32,
    cached_generation: u64,
    max_tiles: usize,
}

impl Default for TileCache {
    fn default() -> Self {
        Self::new()
    }
}

impl TileCache {
    pub fn new() -> Self {
        Self {
            resources: Resources::new(),
            tiles: HashMap::new(),
            cached_width: 0,
            cached_scale_bits: 0,
            cached_generation: 0,
            max_tiles: 16,
        }
    }

    pub fn invalidate(&mut self) {
        self.tiles.clear();
    }

    /// Blit visible document region into a sub-rectangle `[dst_x_offset..dst_x_offset + region_width]`
    /// of a `softbuffer`-compatible `0x00RRGGBB` framebuffer of stride `fb_stride`,
    /// then alpha-blend any selection `overlays` without invalidating cached tiles.
    #[allow(clippy::too_many_arguments)]
    pub fn render_region_rgb32(
        &mut self,
        list: &DisplayList,
        generation: u64,
        scroll_y_logical: f32,
        region_width_px: u16,
        height_px: u16,
        dst_x_offset_px: usize,
        fb_stride: usize,
        scale: f32,
        overlays: &[OverlayRect],
        dst: &mut [u32],
    ) {
        if region_width_px == 0 || height_px == 0 {
            return;
        }
        let scale_bits = scale.to_bits();
        if self.cached_width != region_width_px
            || self.cached_scale_bits != scale_bits
            || self.cached_generation != generation
        {
            self.tiles.clear();
            self.cached_width = region_width_px;
            self.cached_scale_bits = scale_bits;
            self.cached_generation = generation;
        }

        let scroll_px = (scroll_y_logical.max(0.0) * scale).round() as u32;
        let tile_h = TILE_HEIGHT_PX as u32;
        let first_tile = scroll_px / tile_h;
        let last_tile = (scroll_px + height_px as u32).saturating_sub(1) / tile_h;

        for tid in first_tile..=last_tile {
            if !self.tiles.contains_key(&tid) {
                let tile_y_logical = (tid * tile_h) as f32 / scale.max(0.1);
                let pm = render_region_to_pixmap(
                    list,
                    region_width_px,
                    TILE_HEIGHT_PX,
                    tile_y_logical,
                    scale,
                    &mut self.resources,
                );
                self.tiles.insert(tid, pm);
            }
        }

        if self.tiles.len() > self.max_tiles {
            let keep_lo = first_tile.saturating_sub(3);
            let keep_hi = last_tile + 3;
            self.tiles
                .retain(|&tid, _| tid >= keep_lo && tid <= keep_hi);
        }

        let r_stride = region_width_px as usize;
        let mut dst_y = 0u32;
        while dst_y < height_px as u32 {
            let doc_y = scroll_px + dst_y;
            let tid = doc_y / tile_h;
            let tile_row = (doc_y % tile_h) as usize;
            let rows_avail = (tile_h as usize - tile_row).min((height_px as u32 - dst_y) as usize);

            if let Some(tile) = self.tiles.get(&tid) {
                let src_pixels = tile.data();
                for r in 0..rows_avail {
                    let s_off = (tile_row + r) * r_stride;
                    let d_off = (dst_y as usize + r) * fb_stride + dst_x_offset_px;
                    let s_row = &src_pixels[s_off..s_off + r_stride];
                    let d_row = &mut dst[d_off..d_off + r_stride];
                    for (dp, sp) in d_row.iter_mut().zip(s_row.iter()) {
                        *dp = ((sp.r as u32) << 16) | ((sp.g as u32) << 8) | (sp.b as u32);
                    }
                }
            }
            dst_y += rows_avail as u32;
        }

        // Fast alpha-blend selection overlay rectangles directly onto framebuffer
        if !overlays.is_empty() {
            let scale_f64 = scale as f64;
            let scroll_f64 = scroll_y_logical as f64;
            for ov in overlays {
                let rx0 = ((ov.rect.x0 * scale_f64).floor() as isize).clamp(0, r_stride as isize)
                    as usize;
                let rx1 =
                    ((ov.rect.x1 * scale_f64).ceil() as isize).clamp(0, r_stride as isize) as usize;
                let ry0 = (((ov.rect.y0 - scroll_f64) * scale_f64).floor() as isize)
                    .clamp(0, height_px as isize) as usize;
                let ry1 = (((ov.rect.y1 - scroll_f64) * scale_f64).ceil() as isize)
                    .clamp(0, height_px as isize) as usize;
                if rx1 <= rx0 || ry1 <= ry0 {
                    continue;
                }
                let a = ov.alpha as u32;
                let inv_a = 255 - a;
                let sr = ov.r as u32 * a;
                let sg = ov.g as u32 * a;
                let sb = ov.b as u32 * a;
                for py in ry0..ry1 {
                    let row_off = py * fb_stride + dst_x_offset_px;
                    for px in rx0..rx1 {
                        let px_val = dst[row_off + px];
                        let dr = (px_val >> 16) & 0xFF;
                        let dg = (px_val >> 8) & 0xFF;
                        let db = px_val & 0xFF;
                        let nr = (sr + dr * inv_a) / 255;
                        let ng = (sg + dg * inv_a) / 255;
                        let nb = (sb + db * inv_a) / 255;
                        dst[row_off + px] = (nr << 16) | (ng << 8) | nb;
                    }
                }
            }
        }
    }

    /// Convenience helper for full-width single-pane presentation.
    #[allow(clippy::too_many_arguments)]
    pub fn render_viewport_rgb32(
        &mut self,
        list: &DisplayList,
        generation: u64,
        scroll_y_logical: f32,
        width_px: u16,
        height_px: u16,
        scale: f32,
        dst: &mut [u32],
    ) {
        self.render_region_rgb32(
            list,
            generation,
            scroll_y_logical,
            width_px,
            height_px,
            0,
            width_px as usize,
            scale,
            &[],
            dst,
        );
    }

    /// Render a non-cached small panel (e.g., TOC sidebar) into `[0..width_px]` of the framebuffer.
    pub fn render_panel_rgb32(
        &mut self,
        list: &DisplayList,
        width_px: u16,
        height_px: u16,
        scroll_y_logical: f32,
        fb_stride: usize,
        scale: f32,
        dst: &mut [u32],
    ) {
        if width_px == 0 || height_px == 0 {
            return;
        }
        let pm = render_region_to_pixmap(
            list,
            width_px,
            height_px,
            scroll_y_logical,
            scale,
            &mut self.resources,
        );
        let src = pm.data();
        let w = width_px as usize;
        for row in 0..(height_px as usize) {
            let s_row = &src[row * w..row * w + w];
            let d_row = &mut dst[row * fb_stride..row * fb_stride + w];
            for (dp, sp) in d_row.iter_mut().zip(s_row.iter()) {
                *dp = ((sp.r as u32) << 16) | ((sp.g as u32) << 8) | (sp.b as u32);
            }
        }
    }
}
