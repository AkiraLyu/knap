use std::path::Path;
use std::sync::Arc;

use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings};
use knap_i18n::Locale;

#[derive(Debug, Clone)]
pub struct RenderedPdfPage {
    /// 1-indexed page number.
    pub page_number: usize,
    pub total_pages: usize,
    pub logical_width: f32,
    pub logical_height: f32,
    pub pixmap: Arc<vello_cpu::Pixmap>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfEmbedSpec {
    /// 1-indexed inclusive start page (None => page 1, or all pages when `all_pages` is true).
    pub start_page: usize,
    /// 1-indexed inclusive end page.
    pub end_page: usize,
    pub height_hint: Option<u32>,
}

/// Parse Obsidian PDF embed subpath syntax (`page=2`, `page=1-3`, `page=2&height=480`, `height=500`).
pub fn parse_pdf_subpath(
    subpath: Option<&str>,
    total_pages: usize,
    default_all: bool,
) -> PdfEmbedSpec {
    let max_p = total_pages.max(1);
    let mut start = 1usize;
    let mut end = if default_all { max_p.min(12) } else { 1usize };
    let mut height_hint = None;

    if let Some(sp) = subpath {
        let cleaned = sp.trim().trim_start_matches('#');
        for part in cleaned.split('&') {
            if let Some(val) = part
                .strip_prefix("page=")
                .or_else(|| part.strip_prefix("p="))
            {
                if let Some((a, b)) = val.split_once('-') {
                    if let (Ok(s), Ok(e)) = (a.trim().parse::<usize>(), b.trim().parse::<usize>()) {
                        start = s.clamp(1, max_p);
                        end = e.clamp(start, max_p);
                    }
                } else if let Ok(p) = val.trim().parse::<usize>() {
                    start = p.clamp(1, max_p);
                    end = start;
                }
            } else if let Some(val) = part.strip_prefix("height=") {
                if let Ok(h) = val.trim().parse::<u32>() {
                    if h >= 80 {
                        height_hint = Some(h);
                    }
                }
            }
        }
    }

    PdfEmbedSpec {
        start_page: start,
        end_page: end,
        height_hint,
    }
}

/// Render selected pages of a local PDF file natively in pure Rust using `hayro`.
pub fn render_pdf_file(
    path: &Path,
    subpath: Option<&str>,
    dpi_scale: f32,
    default_all: bool,
) -> Result<(Vec<RenderedPdfPage>, PdfEmbedSpec), String> {
    render_pdf_file_with_locale(path, subpath, dpi_scale, default_all, Locale::default())
}

pub fn render_pdf_file_with_locale(
    path: &Path,
    subpath: Option<&str>,
    dpi_scale: f32,
    default_all: bool,
    locale: Locale,
) -> Result<(Vec<RenderedPdfPage>, PdfEmbedSpec), String> {
    let bytes = std::fs::read(path).map_err(|e| locale.file_error(locale.read_pdf(), path, e))?;
    render_pdf_bytes_with_locale(&bytes, subpath, dpi_scale, default_all, locale)
}

pub fn render_pdf_bytes(
    bytes: &[u8],
    subpath: Option<&str>,
    dpi_scale: f32,
    default_all: bool,
) -> Result<(Vec<RenderedPdfPage>, PdfEmbedSpec), String> {
    render_pdf_bytes_with_locale(bytes, subpath, dpi_scale, default_all, Locale::default())
}

pub fn render_pdf_bytes_with_locale(
    bytes: &[u8],
    subpath: Option<&str>,
    dpi_scale: f32,
    default_all: bool,
    locale: Locale,
) -> Result<(Vec<RenderedPdfPage>, PdfEmbedSpec), String> {
    let pdf = Pdf::new(Arc::new(bytes.to_vec()))
        .map_err(|e| locale.field(locale.parse_pdf(), format_args!("{e:?}")))?;
    let pages = pdf.pages();
    let total_pages = pages.len();
    if total_pages == 0 {
        return Err(locale.empty_pdf().to_string());
    }

    let spec = parse_pdf_subpath(subpath, total_pages, default_all);
    let cache = RenderCache::new();
    let interp_settings = InterpreterSettings::default();
    let render_settings = RenderSettings::default();

    let mut out = Vec::new();
    for page_num in spec.start_page..=spec.end_page {
        let Some(page) = pages.get(page_num - 1) else {
            continue;
        };
        let (pt_w, pt_h) = page.render_dimensions();
        let pt_w = pt_w.max(1.0);
        let pt_h = pt_h.max(1.0);

        // Clamp rasterization scale so massive pages stay memory-safe while standard A4/Letter stays crisp 2x
        let max_side_px = 2048.0_f32;
        let clamped_scale = dpi_scale.clamp(1.0, 2.5).min(max_side_px / pt_w.max(pt_h));

        let hayro_pix = hayro::render(
            page,
            &cache,
            &interp_settings,
            &render_settings,
            &PixmapSettings {
                x_scale: clamped_scale,
                y_scale: clamped_scale,
                bg_color: WHITE,
            },
        );

        let pw = hayro_pix.width();
        let ph = hayro_pix.height();
        let mut dst = vello_cpu::Pixmap::new(pw, ph);
        let src_bytes = hayro_pix.data_as_u8_slice();
        let dst_bytes = dst.data_as_u8_slice_mut();
        if src_bytes.len() == dst_bytes.len() {
            dst_bytes.copy_from_slice(src_bytes);
        }

        out.push(RenderedPdfPage {
            page_number: page_num,
            total_pages,
            logical_width: pt_w,
            logical_height: pt_h,
            pixmap: Arc::new(dst),
        });
    }

    Ok((out, spec))
}
