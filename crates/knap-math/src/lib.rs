pub mod macros;

use std::sync::{Arc, OnceLock};

use latex_rust::{
    Color, Dim, MathFont, MathStyle, SvgOptions, layout, parse, render_svg_with_metrics,
};

pub use macros::MacroEnv;

static MATH_FONT: OnceLock<MathFont> = OnceLock::new();

fn stix_font() -> &'static MathFont {
    MATH_FONT.get_or_init(|| MathFont::stix_two_math().expect("embedded STIX Two Math font"))
}

#[derive(Debug, Clone)]
pub struct MathSvg {
    pub tree: Arc<usvg::Tree>,
    pub width_px: f32,
    pub height_px: f32,
    /// Distance from top of SVG box to mathematical baseline in CSS pixels.
    pub baseline_px: f32,
}

/// Render a LaTeX math expression into a pure `<path>` vector `usvg::Tree` with exact
/// width, height, and mathematical baseline metrics (zero JavaScript, zero browser).
pub fn render_math_svg(
    latex: &str,
    display_mode: bool,
    font_size_px: f32,
    macros: &mut MacroEnv,
) -> Result<MathSvg, String> {
    let expanded = macros.process_and_expand(latex);
    let trimmed = expanded.trim();
    if trimmed.is_empty() {
        return Err("empty math expression".to_string());
    }

    let ast = parse(trimmed).map_err(|e| format!("math parse error: {e}"))?;
    let font = stix_font();
    let style = if display_mode {
        MathStyle::Display
    } else {
        MathStyle::Text
    };
    let boxed = layout(&ast, font, style).map_err(|e| format!("math layout error: {e}"))?;

    // 1 CSS px = 0.75 pt; use exact integer/rational pt matching font_size_px
    let pt_hundredths = ((font_size_px.clamp(8.0, 72.0) * 0.75) * 100.0).round() as i64;
    let mut opt = SvgOptions::new();
    opt.font_size_pt = Dim::ratio(pt_hundredths, 100);
    opt.color = Color::rgb(255, 255, 255);
    opt.display = display_mode;

    let image = render_svg_with_metrics(&boxed, font, &opt)
        .map_err(|e| format!("math svg render error: {e}"))?;

    let usvg_opts = usvg::Options::default();
    let resolvers = usvg::Resolvers::default();
    let tree = usvg::Tree::from_str(&image.svg, &usvg_opts, &resolvers)
        .map_err(|e| format!("usvg parse error: {e}"))?;

    let pt_to_px = 96.0 / 72.0;
    let width_pt = image
        .width_pt
        .to_svg_string()
        .parse::<f32>()
        .unwrap_or_else(|_| tree.size().width() / pt_to_px);
    let height_pt = image
        .height_pt
        .to_svg_string()
        .parse::<f32>()
        .unwrap_or_else(|_| tree.size().height() / pt_to_px);
    let baseline_pt = image
        .baseline_pt
        .to_svg_string()
        .parse::<f32>()
        .unwrap_or(height_pt * 0.78);

    Ok(MathSvg {
        tree: Arc::new(tree),
        width_px: (width_pt * pt_to_px).max(1.0),
        height_px: (height_pt * pt_to_px).max(1.0),
        baseline_px: (baseline_pt * pt_to_px).clamp(0.0, height_pt * pt_to_px),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_inline_and_display_latex_with_macros_to_vector_paths() {
        let mut macros = MacroEnv::new();
        let inline = render_math_svg(r"E = mc^2", false, 16.0, &mut macros).expect("inline math");
        assert!(inline.width_px > 10.0 && inline.height_px > 8.0);
        assert!(inline.baseline_px > 0.0 && inline.baseline_px <= inline.height_px);

        let macro_expr =
            r"\newcommand{\norm}[1]{\left\|#1\right\|}\norm{x}_2 = \sqrt{\sum_{i=1}^n x_i^2}";
        let display = render_math_svg(macro_expr, true, 18.0, &mut macros).expect("display math");
        assert!(display.width_px > 40.0 && display.height_px > 20.0);
    }
}
