use std::sync::Arc;

use kurbo::{Point, Rect};
use peniko::FontData;
use peniko::color::{AlphaColor, Srgb};
use vello_cpu::Pixmap;

#[derive(Debug, Clone, Copy)]
pub struct PositionedGlyph {
    pub id: u32,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone)]
pub enum DisplayCommand {
    FillRect {
        rect: Rect,
        radius: f64,
        color: AlphaColor<Srgb>,
    },
    StrokeRect {
        rect: Rect,
        radius: f64,
        width: f64,
        color: AlphaColor<Srgb>,
    },
    Line {
        p0: Point,
        p1: Point,
        width: f64,
        color: AlphaColor<Srgb>,
    },
    Svg {
        tree: Arc<usvg::Tree>,
        rect: Rect,
        /// Optional monochrome tint override (used for CSS `--callout-color` icons & math).
        tint: Option<AlphaColor<Srgb>>,
    },
    Image {
        pixmap: Arc<Pixmap>,
        rect: Rect,
        radius: f64,
    },
    GlyphRun {
        font: FontData,
        font_size: f32,
        normalized_coords: Vec<i16>,
        color: AlphaColor<Srgb>,
        glyphs: Vec<PositionedGlyph>,
    },
}

#[derive(Debug, Clone)]
pub struct DisplayEntry {
    pub y_min: f32,
    pub y_max: f32,
    pub order: u32,
    pub cmd: DisplayCommand,
}

/// Immutable, Y-interval indexed flat vector display list built during pre-layout.
#[derive(Debug, Clone)]
pub struct DisplayList {
    pub total_width: f32,
    pub total_height: f32,
    pub background: AlphaColor<Srgb>,
    /// Entries sorted by `y_min` ascending for binary-search viewport culling.
    entries: Vec<DisplayEntry>,
    /// Prefix maximum of `y_max` across `entries[0..=i]` for fast early pruning.
    prefix_max_y: Vec<f32>,
}

impl DisplayList {
    pub fn empty(background: AlphaColor<Srgb>) -> Self {
        Self {
            total_width: 0.0,
            total_height: 0.0,
            background,
            entries: Vec::new(),
            prefix_max_y: Vec::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Collect references to all entries intersecting `[y_start, y_end]` in exact original paint order.
    pub fn query_visible(&self, y_start: f32, y_end: f32) -> Vec<&DisplayEntry> {
        if self.entries.is_empty() || y_end < y_start {
            return Vec::new();
        }
        let hi = self.entries.partition_point(|e| e.y_min <= y_end);
        let lo = self.prefix_max_y[..hi].partition_point(|&m| m < y_start);

        let mut visible: Vec<&DisplayEntry> = self.entries[lo..hi]
            .iter()
            .filter(|e| e.y_max >= y_start && e.y_min <= y_end)
            .collect();
        visible.sort_unstable_by_key(|e| e.order);
        visible
    }
}

pub struct DisplayListBuilder {
    background: AlphaColor<Srgb>,
    total_width: f32,
    total_height: f32,
    entries: Vec<DisplayEntry>,
}

impl DisplayListBuilder {
    pub fn new(background: AlphaColor<Srgb>) -> Self {
        Self {
            background,
            total_width: 0.0,
            total_height: 0.0,
            entries: Vec::new(),
        }
    }

    pub fn set_dimensions(&mut self, width: f32, height: f32) {
        self.total_width = width;
        self.total_height = height;
    }

    pub fn push(&mut self, y_min: f32, y_max: f32, cmd: DisplayCommand) {
        let order = self.entries.len() as u32;
        if y_max > self.total_height {
            self.total_height = y_max;
        }
        self.entries.push(DisplayEntry {
            y_min,
            y_max,
            order,
            cmd,
        });
    }

    pub fn fill_rect(&mut self, rect: Rect, radius: f64, color: AlphaColor<Srgb>) {
        if color.components[3] <= 0.0 || rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        self.push(
            rect.y0 as f32,
            rect.y1 as f32,
            DisplayCommand::FillRect {
                rect,
                radius,
                color,
            },
        );
    }

    pub fn stroke_rect(&mut self, rect: Rect, radius: f64, width: f64, color: AlphaColor<Srgb>) {
        if color.components[3] <= 0.0 || width <= 0.0 {
            return;
        }
        let pad = (width * 0.5) as f32;
        self.push(
            rect.y0 as f32 - pad,
            rect.y1 as f32 + pad,
            DisplayCommand::StrokeRect {
                rect,
                radius,
                width,
                color,
            },
        );
    }

    pub fn line(&mut self, p0: Point, p1: Point, width: f64, color: AlphaColor<Srgb>) {
        if color.components[3] <= 0.0 || width <= 0.0 {
            return;
        }
        let pad = (width * 0.5) as f32;
        let y_min = (p0.y.min(p1.y) as f32) - pad;
        let y_max = (p0.y.max(p1.y) as f32) + pad;
        self.push(
            y_min,
            y_max,
            DisplayCommand::Line {
                p0,
                p1,
                width,
                color,
            },
        );
    }

    pub fn svg(&mut self, tree: Arc<usvg::Tree>, rect: Rect, tint: Option<AlphaColor<Srgb>>) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        self.push(
            rect.y0 as f32,
            rect.y1 as f32,
            DisplayCommand::Svg { tree, rect, tint },
        );
    }

    pub fn image(&mut self, pixmap: Arc<Pixmap>, rect: Rect, radius: f64) {
        if rect.width() <= 0.0 || rect.height() <= 0.0 {
            return;
        }
        self.push(
            rect.y0 as f32,
            rect.y1 as f32,
            DisplayCommand::Image {
                pixmap,
                rect,
                radius,
            },
        );
    }

    pub fn glyph_run(
        &mut self,
        y_min: f32,
        y_max: f32,
        font: FontData,
        font_size: f32,
        normalized_coords: Vec<i16>,
        color: AlphaColor<Srgb>,
        glyphs: Vec<PositionedGlyph>,
    ) {
        if glyphs.is_empty() || color.components[3] <= 0.0 {
            return;
        }
        self.push(
            y_min,
            y_max,
            DisplayCommand::GlyphRun {
                font,
                font_size,
                normalized_coords,
                color,
                glyphs,
            },
        );
    }

    pub fn finish(mut self) -> DisplayList {
        self.entries.sort_unstable_by(|a, b| {
            a.y_min
                .total_cmp(&b.y_min)
                .then_with(|| a.order.cmp(&b.order))
        });
        let mut prefix_max_y = Vec::with_capacity(self.entries.len());
        let mut running_max = f32::NEG_INFINITY;
        for entry in &self.entries {
            if entry.y_max > running_max {
                running_max = entry.y_max;
            }
            prefix_max_y.push(running_max);
        }
        DisplayList {
            total_width: self.total_width,
            total_height: self.total_height,
            background: self.background,
            entries: self.entries,
            prefix_max_y,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use peniko::color::palette::css;

    #[test]
    fn interval_query_returns_exact_visible_items_in_paint_order() {
        let mut b = DisplayListBuilder::new(css::WHITE);
        b.fill_rect(Rect::new(0.0, 0.0, 100.0, 50.0), 0.0, css::RED);
        b.fill_rect(Rect::new(0.0, 100.0, 100.0, 300.0), 0.0, css::GREEN);
        b.fill_rect(Rect::new(0.0, 200.0, 100.0, 250.0), 0.0, css::BLUE);
        b.fill_rect(Rect::new(0.0, 500.0, 100.0, 600.0), 0.0, css::BLACK);
        let list = b.finish();

        let vis = list.query_visible(180.0, 220.0);
        assert_eq!(vis.len(), 2);
        assert_eq!(vis[0].order, 1);
        assert_eq!(vis[1].order, 2);
    }
}
