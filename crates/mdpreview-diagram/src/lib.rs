use std::sync::{Arc, OnceLock};

use mermaid_rs_renderer::{LayoutConfig, RenderOptions, Theme, render_with_options};

static SVG_FONT_RESOLVER: OnceLock<usvg::FontdbResolver> = OnceLock::new();

fn svg_font_resolver() -> &'static usvg::FontdbResolver {
    SVG_FONT_RESOLVER.get_or_init(|| {
        usvg::FontdbResolver::new(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            db.set_sans_serif_family("Noto Sans CJK SC");
            db.set_serif_family("Noto Serif CJK SC");
            db.set_monospace_family("JetBrains Mono");
            db
        })
    })
}

#[derive(Debug, Clone)]
pub struct DiagramSvg {
    pub tree: Arc<usvg::Tree>,
    pub width: f32,
    pub height: f32,
}

fn mdpreview_mermaid_theme(dark_mode: bool) -> Theme {
    let mut theme = Theme::modern();
    theme.font_family = "Noto Sans CJK SC, Inter, DejaVu Sans, sans-serif".to_string();
    theme.font_size = 13.5;

    if dark_mode {
        theme.background = "transparent".to_string();
        theme.primary_color = "#1e2433".to_string();
        theme.primary_text_color = "#dcdfe6".to_string();
        theme.primary_border_color = "#7aa2f7".to_string();
        theme.secondary_color = "#232a3b".to_string();
        theme.tertiary_color = "#181c24".to_string();
        theme.line_color = "#8b93a6".to_string();
        theme.text_color = "#dcdfe6".to_string();
        theme.edge_label_background = "#181b22".to_string();
        theme.cluster_background = "#171b24".to_string();
        theme.cluster_border = "#3a4256".to_string();
        theme.sequence_actor_fill = "#1e2433".to_string();
        theme.sequence_actor_border = "#7aa2f7".to_string();
        theme.sequence_actor_line = "#525b70".to_string();
        theme.sequence_note_fill = "#262b38".to_string();
        theme.sequence_note_border = "#e0af68".to_string();
    } else {
        theme.background = "transparent".to_string();
        theme.primary_color = "#eef3fc".to_string();
        theme.primary_text_color = "#1e2024".to_string();
        theme.primary_border_color = "#2f5fd0".to_string();
        theme.secondary_color = "#f2f1ec".to_string();
        theme.tertiary_color = "#fafaf7".to_string();
        theme.line_color = "#5c616c".to_string();
        theme.text_color = "#1e2024".to_string();
        theme.edge_label_background = "#fafaf7".to_string();
        theme.cluster_background = "#f5f4ef".to_string();
        theme.cluster_border = "#c8c5ba".to_string();
    }
    theme
}

/// Render a Mermaid diagram natively in pure Rust to an outlined `usvg::Tree`
/// (with system fontdb outlining CJK & Latin labels into vector paths).
pub fn render_mermaid_svg(source: &str, dark_mode: bool) -> Result<DiagramSvg, String> {
    let opts = RenderOptions {
        theme: mdpreview_mermaid_theme(dark_mode),
        layout: LayoutConfig::default(),
    };
    let svg_str = render_with_options(source, opts).map_err(|e| format!("mermaid error: {e}"))?;

    let mut usvg_opts = usvg::Options::default();
    usvg_opts.font_family = "Noto Sans CJK SC".to_string();
    usvg_opts.font_size = 13.5;

    let resolvers = usvg::Resolvers {
        font: svg_font_resolver(),
        ..Default::default()
    };

    let tree = usvg::Tree::from_str(&svg_str, &usvg_opts, &resolvers)
        .map_err(|e| format!("mermaid usvg parse error: {e}"))?;

    let sz = tree.size();
    Ok(DiagramSvg {
        tree: Arc::new(tree),
        width: sz.width().max(1.0),
        height: sz.height().max(1.0),
    })
}

/// Parse a local `.svg` file into an outlined `usvg::Tree`.
pub fn load_svg_file(path: &std::path::Path) -> Result<DiagramSvg, String> {
    let svg_str = std::fs::read_to_string(path).map_err(|e| format!("read svg error: {e}"))?;
    let mut usvg_opts = usvg::Options::default();
    usvg_opts.font_family = "Noto Sans CJK SC".to_string();
    let resolvers = usvg::Resolvers {
        font: svg_font_resolver(),
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(&svg_str, &usvg_opts, &resolvers)
        .map_err(|e| format!("svg parse error: {e}"))?;
    let sz = tree.size();
    Ok(DiagramSvg {
        tree: Arc::new(tree),
        width: sz.width().max(1.0),
        height: sz.height().max(1.0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_cjk_mermaid_flowchart_natively_to_vector_tree() {
        let src = r#"
flowchart LR
    A["Markdown 源码"] --> B["Stylo CSS 级联"]
    B --> C["K-P 最优断行"]
    C --> D["vello_cpu 渲染"]
"#;
        let diag = render_mermaid_svg(src, true).expect("mermaid svg");
        assert!(diag.width > 100.0 && diag.height > 30.0);
    }
}
