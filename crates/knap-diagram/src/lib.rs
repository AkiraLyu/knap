use std::sync::Arc;

use mermaid_rs_renderer::{LayoutConfig, RenderOptions, Theme, render_with_options};

pub mod canvas;
pub mod font_resolver;
pub mod pdf;

pub use canvas::{
    CanvasDocument, load_canvas_file, load_canvas_file_with_locale, render_canvas_svg,
    render_canvas_svg_with_locale,
};
pub use font_resolver::svg_font_resolver;
pub use pdf::{
    PdfEmbedSpec, RenderedPdfPage, parse_pdf_subpath, render_pdf_bytes,
    render_pdf_bytes_with_locale, render_pdf_file, render_pdf_file_with_locale,
};

#[derive(Debug, Clone)]
pub struct DiagramSvg {
    pub tree: Arc<usvg::Tree>,
    pub width: f32,
    pub height: f32,
}

fn knap_mermaid_theme(dark_mode: bool) -> Theme {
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
/// using our unified disk-cached `fontique` SVG font resolver.
pub fn render_mermaid_svg(source: &str, dark_mode: bool) -> Result<DiagramSvg, String> {
    let opts = RenderOptions {
        theme: knap_mermaid_theme(dark_mode),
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

    #[test]
    fn renders_json_canvas_1_0_with_groups_cards_and_edges() {
        let json = r###"{
            "nodes": [
                {"id": "g1", "type": "group", "x": -20, "y": -20, "width": 520, "height": 220, "color": "5", "label": "排版核心"},
                {"id": "n1", "type": "text", "x": 0, "y": 20, "width": 200, "height": 120, "color": "4", "text": "## K-P 断行\n中西文混排标点挤压与最优行宽平衡"},
                {"id": "n2", "type": "file", "x": 280, "y": 20, "width": 190, "height": 110, "color": "6", "file": "notes/Architecture.md", "subpath": "#显示列表"}
            ],
            "edges": [
                {"id": "e1", "fromNode": "n1", "fromSide": "right", "toNode": "n2", "toSide": "left", "label": "输出 DisplayList", "color": "2"}
            ]
        }"###;
        let diag = render_canvas_svg(json, true).expect("canvas svg");
        assert!(diag.width > 500.0 && diag.height > 200.0);
    }

    #[test]
    fn renders_minimal_pdf_page_via_hayro() {
        // Minimal valid 1-page PDF with Helvetica text and a stroked colored box
        let pdf = build_minimal_test_pdf();
        let (pages, spec) = render_pdf_bytes(&pdf, Some("page=1"), 1.5, false).expect("hayro pdf");
        assert_eq!(spec.start_page, 1);
        assert_eq!(pages.len(), 1);
        assert!(pages[0].pixmap.width() > 200);
        assert!(pages[0].pixmap.height() > 100);
    }

    fn build_minimal_test_pdf() -> Vec<u8> {
        let stream = "0.15 0.35 0.78 rg 24 24 252 132 re f 1 1 1 rg BT /F1 18 Tf 44 100 Td (knap hayro PDF) Tj ET";
        let mut pdf = Vec::new();
        let mut offsets = Vec::new();
        pdf.extend_from_slice(b"%PDF-1.4\n");

        let objs = vec![
            "1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n".to_string(),
            "2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n".to_string(),
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 180] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>\nendobj\n".to_string(),
            "4 0 obj\n<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\nendobj\n".to_string(),
            format!(
                "5 0 obj\n<< /Length {} >>\nstream\n{}\nendstream\nendobj\n",
                stream.len(),
                stream
            ),
        ];

        for obj in objs {
            offsets.push(pdf.len());
            pdf.extend_from_slice(obj.as_bytes());
        }
        let xref_pos = pdf.len();
        pdf.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1).as_bytes(),
        );
        for off in offsets {
            pdf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        pdf.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
                6, xref_pos
            )
            .as_bytes(),
        );
        pdf
    }
}
