use std::collections::HashMap;
use std::path::Path;

use kurbo::{Affine, BezPath, Line, Rect, RoundedRect, Shape, Stroke};
use vello_cpu::{
    Glyph, Level, Pixmap, RenderContext, RenderSettings, Resources,
};

use crate::display_list::{DisplayCommand, DisplayList};

pub const TILE_HEIGHT_PX: u16 = 512;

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

    // Fill background across the entire tile/region
    ctx.set_transform(Affine::IDENTITY);
    ctx.set_paint(list.background);
    ctx.fill_rect(&Rect::new(0.0, 0.0, width_px as f64, height_px as f64));

    let y_start = y_offset_logical;
    let y_end = y_offset_logical + (height_px as f32 / scale.max(0.1));
    let visible = list.query_visible(y_start - 4.0, y_end + 4.0);

    let transform = Affine::scale(scale as f64) * Affine::translate((0.0, -(y_offset_logical as f64)));
    ctx.set_transform(transform);

    for entry in visible {
        match &entry.cmd {
            DisplayCommand::FillRect {
                rect,
                radius,
                color,
            } => {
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
                ctx.set_paint(*color);
                ctx.set_stroke(Stroke::new(*width));
                let path: BezPath = Line::new(*p0, *p1).to_path(0.1);
                ctx.stroke_path(&path);
            }
            DisplayCommand::GlyphRun {
                font,
                font_size,
                normalized_coords,
                color,
                glyphs,
            } => {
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

/// Export a viewport or full document slice to a PNG file on disk (used for headless rendering & visual tests).
pub fn render_to_png(
    list: &DisplayList,
    width_px: u16,
    height_px: u16,
    y_offset_logical: f32,
    scale: f32,
    path: &Path,
) -> std::io::Result<()> {
    let mut resources = Resources::new();
    let pixmap = render_region_to_pixmap(list, width_px, height_px, y_offset_logical, scale, &mut resources);
    let bytes = pixmap
        .into_png()
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, format!("PNG encode failed: {e}")))?;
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

    /// Blit visible viewport at `scroll_y_logical` into a `softbuffer`-compatible `0x00RRGGBB` `u32` buffer.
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
        if width_px == 0 || height_px == 0 {
            return;
        }
        let scale_bits = scale.to_bits();
        if self.cached_width != width_px
            || self.cached_scale_bits != scale_bits
            || self.cached_generation != generation
        {
            self.tiles.clear();
            self.cached_width = width_px;
            self.cached_scale_bits = scale_bits;
            self.cached_generation = generation;
        }

        let scroll_px = (scroll_y_logical.max(0.0) * scale).round() as u32;
        let tile_h = TILE_HEIGHT_PX as u32;
        let first_tile = scroll_px / tile_h;
        let last_tile = (scroll_px + height_px as u32).saturating_sub(1) / tile_h;

        // Ensure visible tiles are rasterized
        for tid in first_tile..=last_tile {
            if !self.tiles.contains_key(&tid) {
                let tile_y_logical = (tid * tile_h) as f32 / scale.max(0.1);
                let pm = render_region_to_pixmap(
                    list,
                    width_px,
                    TILE_HEIGHT_PX,
                    tile_y_logical,
                    scale,
                    &mut self.resources,
                );
                self.tiles.insert(tid, pm);
            }
        }

        // Evict tiles far from current viewport to keep memory strictly bounded
        if self.tiles.len() > self.max_tiles {
            let keep_lo = first_tile.saturating_sub(3);
            let keep_hi = last_tile + 3;
            self.tiles.retain(|&tid, _| tid >= keep_lo && tid <= keep_hi);
        }

        // Fast row-by-row blit from premultiplied RGBA8 tiles into softbuffer 0x00RRGGBB
        let stride = width_px as usize;
        let mut dst_y = 0u32;
        while dst_y < height_px as u32 {
            let doc_y = scroll_px + dst_y;
            let tid = doc_y / tile_h;
            let tile_row = (doc_y % tile_h) as usize;
            let rows_avail = (tile_h as usize - tile_row).min((height_px as u32 - dst_y) as usize);

            if let Some(tile) = self.tiles.get(&tid) {
                let src_pixels = tile.data();
                for r in 0..rows_avail {
                    let s_off = (tile_row + r) * stride;
                    let d_off = (dst_y as usize + r) * stride;
                    let s_row = &src_pixels[s_off..s_off + stride];
                    let d_row = &mut dst[d_off..d_off + stride];
                    for (dp, sp) in d_row.iter_mut().zip(s_row.iter()) {
                        *dp = ((sp.r as u32) << 16) | ((sp.g as u32) << 8) | (sp.b as u32);
                    }
                }
            }
            dst_y += rows_avail as u32;
        }
    }
}
