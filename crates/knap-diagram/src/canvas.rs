use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

use knap_i18n::Locale;
use serde::Deserialize;

use crate::DiagramSvg;
use crate::font_resolver::svg_font_resolver;

/// JSON Canvas 1.0 document (https://jsoncanvas.org/spec/1.0/).
#[derive(Debug, Clone, Deserialize, Default)]
pub struct CanvasDocument {
    #[serde(default)]
    pub nodes: Vec<CanvasNode>,
    #[serde(default)]
    pub edges: Vec<CanvasEdge>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CanvasNode {
    pub id: String,
    #[serde(rename = "type")]
    pub node_type: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub file: Option<String>,
    #[serde(default)]
    pub subpath: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CanvasEdge {
    pub id: String,
    #[serde(rename = "fromNode")]
    pub from_node: String,
    #[serde(rename = "fromSide", default)]
    pub from_side: Option<String>,
    #[serde(rename = "fromEnd", default)]
    pub from_end: Option<String>,
    #[serde(rename = "toNode")]
    pub to_node: String,
    #[serde(rename = "toSide", default)]
    pub to_side: Option<String>,
    #[serde(rename = "toEnd", default)]
    pub to_end: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
}

struct CanvasPalette {
    bg: &'static str,
    grid: &'static str,
    card_bg: &'static str,
    card_border: &'static str,
    group_bg: &'static str,
    group_border: &'static str,
    text: &'static str,
    muted: &'static str,
    edge: &'static str,
    label_bg: &'static str,
    accent: &'static str,
}

fn palette(dark: bool) -> CanvasPalette {
    if dark {
        CanvasPalette {
            bg: "#151820",
            grid: "#232836",
            card_bg: "#1e2330",
            card_border: "#363e52",
            group_bg: "#1a1f2b",
            group_border: "#3d465c",
            text: "#dcdfe6",
            muted: "#959db0",
            edge: "#7c8599",
            label_bg: "#181c26",
            accent: "#7aa2f7",
        }
    } else {
        CanvasPalette {
            bg: "#f8f7f3",
            grid: "#e3e0d6",
            card_bg: "#ffffff",
            card_border: "#d0cdc3",
            group_bg: "#f0eee7",
            group_border: "#bab6aa",
            text: "#1e2024",
            muted: "#626773",
            edge: "#6e7482",
            label_bg: "#ffffff",
            accent: "#2f5fd0",
        }
    }
}

/// Resolve JSON Canvas 1.0 preset colors (`"1"`–`"6"`) or CSS `#hex` colors.
fn resolve_canvas_color(spec: Option<&str>, dark: bool) -> Option<(String, String)> {
    let raw = spec?.trim();
    if raw.is_empty() {
        return None;
    }
    let (stroke, fill) = match raw {
        "1" => {
            if dark {
                ("#e06c75", "#2b1d22")
            } else {
                ("#d93848", "#fdf0f1")
            }
        }
        "2" => {
            if dark {
                ("#e09b52", "#2b231b")
            } else {
                ("#d97706", "#fef6eb")
            }
        }
        "3" => {
            if dark {
                ("#e5c07b", "#2a271c")
            } else {
                ("#ca8a04", "#fefae8")
            }
        }
        "4" => {
            if dark {
                ("#56b682", "#1a2923")
            } else {
                ("#16a34a", "#eefbf3")
            }
        }
        "5" => {
            if dark {
                ("#56b6c2", "#1a282c")
            } else {
                ("#0891b2", "#ecfafd")
            }
        }
        "6" => {
            if dark {
                ("#b48ead", "#261f2b")
            } else {
                ("#7c3aed", "#f5f1fe")
            }
        }
        hex if hex.starts_with('#') => {
            return Some((
                hex.to_string(),
                if dark {
                    "#1e2330".to_string()
                } else {
                    "#ffffff".to_string()
                },
            ));
        }
        _ => return None,
    };
    Some((stroke.to_string(), fill.to_string()))
}

pub fn load_canvas_file(path: &Path, dark_mode: bool) -> Result<DiagramSvg, String> {
    load_canvas_file_with_locale(path, dark_mode, Locale::default())
}

pub fn load_canvas_file_with_locale(
    path: &Path,
    dark_mode: bool,
    locale: Locale,
) -> Result<DiagramSvg, String> {
    let json = std::fs::read_to_string(path)
        .map_err(|e| locale.file_error(locale.read_canvas(), path, e))?;
    render_canvas_svg_with_locale(&json, dark_mode, locale)
}

/// Render a JSON Canvas 1.0 document natively into an outlined `usvg::Tree`.
pub fn render_canvas_svg(json: &str, dark_mode: bool) -> Result<DiagramSvg, String> {
    render_canvas_svg_with_locale(json, dark_mode, Locale::default())
}

pub fn render_canvas_svg_with_locale(
    json: &str,
    dark_mode: bool,
    locale: Locale,
) -> Result<DiagramSvg, String> {
    let doc: CanvasDocument =
        serde_json::from_str(json).map_err(|e| locale.field(locale.parse_canvas(), e))?;
    let pal = palette(dark_mode);

    if doc.nodes.is_empty() {
        let empty = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="360" height="80" viewBox="0 0 360 80">
              <rect x="1" y="1" width="358" height="78" rx="10" fill="{}" stroke="{}" stroke-width="1.5"/>
              <text x="180" y="45" text-anchor="middle" font-family="Noto Sans CJK SC, sans-serif" font-size="13" fill="{}">{}</text>
            </svg>"##,
            pal.bg,
            pal.card_border,
            pal.muted,
            locale.empty_canvas()
        );
        return parse_svg_str(&empty, locale);
    }

    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for n in &doc.nodes {
        let extra_top = if n.node_type == "group" && n.label.is_some() {
            28.0
        } else {
            0.0
        };
        min_x = min_x.min(n.x);
        min_y = min_y.min(n.y - extra_top);
        max_x = max_x.max(n.x + n.width);
        max_y = max_y.max(n.y + n.height);
    }

    let pad = 32.0;
    let ox = min_x - pad;
    let oy = min_y - pad;
    let vb_w = (max_x - min_x + pad * 2.0).max(160.0);
    let vb_h = (max_y - min_y + pad * 2.0).max(100.0);

    let mut svg = String::with_capacity(4096);
    let _ = writeln!(
        svg,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{vb_w:.1}" height="{vb_h:.1}" viewBox="0 0 {vb_w:.1} {vb_h:.1}">"#
    );

    // Background + subtle dot grid
    let _ = writeln!(
        svg,
        r#"<rect x="0" y="0" width="{vb_w:.1}" height="{vb_h:.1}" rx="12" fill="{}" stroke="{}" stroke-width="1.2"/>"#,
        pal.bg, pal.card_border
    );
    let step = 28.0;
    let mut gx = step;
    while gx < vb_w - 8.0 {
        let mut gy = step;
        while gy < vb_h - 8.0 {
            let _ = writeln!(
                svg,
                r#"<circle cx="{gx:.1}" cy="{gy:.1}" r="1.1" fill="{}"/>"#,
                pal.grid
            );
            gy += step;
        }
        gx += step;
    }

    // Index nodes by id
    let node_map: HashMap<&str, &CanvasNode> =
        doc.nodes.iter().map(|n| (n.id.as_str(), n)).collect();

    // 1. Groups (sorted largest area first so nested groups sit above outer groups)
    let mut groups: Vec<&CanvasNode> = doc
        .nodes
        .iter()
        .filter(|n| n.node_type == "group")
        .collect();
    groups.sort_by(|a, b| {
        (b.width * b.height)
            .partial_cmp(&(a.width * a.height))
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    for g in groups {
        let x = g.x - ox;
        let y = g.y - oy;
        let (stroke, fill) = resolve_canvas_color(g.color.as_deref(), dark_mode)
            .unwrap_or_else(|| (pal.group_border.to_string(), pal.group_bg.to_string()));
        let _ = writeln!(
            svg,
            r#"<rect x="{x:.1}" y="{y:.1}" width="{:.1}" height="{:.1}" rx="12" fill="{fill}" fill-opacity="0.65" stroke="{stroke}" stroke-width="1.6" stroke-dasharray="6 4"/>"#,
            g.width, g.height
        );
        if let Some(ref label) = g.label {
            if !label.trim().is_empty() {
                let lw = (estimate_text_width(label, 12.5) + 18.0).min(g.width.max(120.0));
                let ly = (y - 24.0).max(4.0);
                let _ = writeln!(
                    svg,
                    r#"<rect x="{x:.1}" y="{ly:.1}" width="{lw:.1}" height="21" rx="6" fill="{stroke}"/>"#
                );
                let _ = writeln!(
                    svg,
                    r#"<text x="{:.1}" y="{:.1}" font-family="Noto Sans CJK SC, sans-serif" font-size="12" font-weight="700" fill="{}">{}</text>"#,
                    x + 9.0,
                    ly + 14.5,
                    if dark_mode { "#12151c" } else { "#ffffff" },
                    escape_xml(label.trim())
                );
            }
        }
    }

    // 2. Edges (cubic Bezier curves + arrowheads; labels deferred to top z-layer!)
    let mut deferred_labels: Vec<(f64, f64, String, String)> = Vec::new();
    for edge in &doc.edges {
        let (Some(from_n), Some(to_n)) = (
            node_map.get(edge.from_node.as_str()),
            node_map.get(edge.to_node.as_str()),
        ) else {
            continue;
        };
        let (from_side, to_side) = infer_sides(
            from_n,
            to_n,
            edge.from_side.as_deref(),
            edge.to_side.as_deref(),
        );
        let (x1, y1, dx1, dy1) = anchor_point(from_n, from_side, ox, oy);
        let (x2, y2, dx2, dy2) = anchor_point(to_n, to_side, ox, oy);

        let dist = ((x2 - x1).powi(2) + (y2 - y1).powi(2)).sqrt();
        let ctrl = (dist * 0.36).clamp(32.0, 140.0);
        let cx1 = x1 + dx1 * ctrl;
        let cy1 = y1 + dy1 * ctrl;
        let cx2 = x2 + dx2 * ctrl;
        let cy2 = y2 + dy2 * ctrl;

        let edge_color = resolve_canvas_color(edge.color.as_deref(), dark_mode)
            .map(|(s, _)| s)
            .unwrap_or_else(|| pal.edge.to_string());

        let _ = writeln!(
            svg,
            r#"<path d="M {x1:.1} {y1:.1} C {cx1:.1} {cy1:.1}, {cx2:.1} {cy2:.1}, {x2:.1} {y2:.1}" fill="none" stroke="{edge_color}" stroke-width="2" stroke-linecap="round"/>"#
        );

        // JSON Canvas 1.0 default: fromEnd = "none", toEnd = "arrow"
        let draw_to_arrow = edge.to_end.as_deref().unwrap_or("arrow") == "arrow";
        let draw_from_arrow = edge.from_end.as_deref().unwrap_or("none") == "arrow";

        if draw_to_arrow {
            let tx = x2 - cx2;
            let ty = y2 - cy2;
            emit_arrowhead(&mut svg, x2, y2, tx, ty, &edge_color);
        }
        if draw_from_arrow {
            let tx = x1 - cx1;
            let ty = y1 - cy1;
            emit_arrowhead(&mut svg, x1, y1, tx, ty, &edge_color);
        }

        if let Some(ref lbl) = edge.label {
            let trimmed = lbl.trim();
            if !trimmed.is_empty() {
                // Midpoint at t = 0.5 on cubic Bezier
                let mx = 0.125 * x1 + 0.375 * cx1 + 0.375 * cx2 + 0.125 * x2;
                let my = 0.125 * y1 + 0.375 * cy1 + 0.375 * cy2 + 0.125 * y2;
                deferred_labels.push((mx, my, trimmed.to_string(), edge_color));
            }
        }
    }

    // 3. Content nodes (`text`, `file`, `link`)
    for n in &doc.nodes {
        if n.node_type == "group" {
            continue;
        }
        let x = n.x - ox;
        let y = n.y - oy;
        let w = n.width.max(48.0);
        let h = n.height.max(36.0);
        let (stroke, fill) = resolve_canvas_color(n.color.as_deref(), dark_mode)
            .unwrap_or_else(|| (pal.card_border.to_string(), pal.card_bg.to_string()));
        let has_custom_color = n.color.is_some();

        let _ = writeln!(
            svg,
            r#"<rect x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" rx="10" fill="{fill}" stroke="{stroke}" stroke-width="{}"/>"#,
            if has_custom_color { "2" } else { "1.4" }
        );

        // Top color stripe for colored cards
        if has_custom_color {
            let _ = writeln!(
                svg,
                r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="4" rx="2" fill="{stroke}"/>"#,
                x + 10.0,
                y + 1.0,
                (w - 20.0).max(8.0)
            );
        }

        let inner_x = x + 14.0;
        let inner_w = (w - 28.0).max(32.0);
        let mut cursor_y = y + 26.0;
        let max_y_line = y + h - 10.0;

        match n.node_type.as_str() {
            "file" => {
                let file_name = n.file.as_deref().unwrap_or(locale.untitled());
                let badge = locale.file_badge();
                let _ = writeln!(
                    svg,
                    r#"<rect x="{inner_x:.1}" y="{:.1}" width="38" height="16" rx="4" fill="{}" fill-opacity="0.18"/>"#,
                    cursor_y - 12.0,
                    pal.accent
                );
                let _ = writeln!(
                    svg,
                    r#"<text x="{:.1}" y="{:.1}" font-family="JetBrains Mono, Noto Sans CJK SC, monospace" font-size="9.5" font-weight="700" fill="{}">{badge}</text>"#,
                    inner_x + 6.0,
                    cursor_y - 1.0,
                    pal.accent
                );
                cursor_y += 18.0;
                for line in wrap_text_lines(file_name, inner_w, 13.5) {
                    if cursor_y > max_y_line {
                        break;
                    }
                    let _ = writeln!(
                        svg,
                        r#"<text x="{inner_x:.1}" y="{cursor_y:.1}" font-family="Noto Sans CJK SC, sans-serif" font-size="13.5" font-weight="700" fill="{}">{}</text>"#,
                        pal.text,
                        escape_xml(&line)
                    );
                    cursor_y += 19.0;
                }
                if let Some(ref sp) = n.subpath {
                    if cursor_y <= max_y_line {
                        let _ = writeln!(
                            svg,
                            r#"<text x="{inner_x:.1}" y="{cursor_y:.1}" font-family="JetBrains Mono, monospace" font-size="11.5" fill="{}">{}</text>"#,
                            pal.muted,
                            escape_xml(sp)
                        );
                    }
                }
            }
            "link" => {
                let badge = locale.link_badge();
                let url = n.url.as_deref().unwrap_or("");
                let _ = writeln!(
                    svg,
                    r#"<rect x="{inner_x:.1}" y="{:.1}" width="38" height="16" rx="4" fill="{}" fill-opacity="0.18"/>"#,
                    cursor_y - 12.0,
                    pal.accent
                );
                let _ = writeln!(
                    svg,
                    r#"<text x="{:.1}" y="{:.1}" font-family="JetBrains Mono, Noto Sans CJK SC, monospace" font-size="9.5" font-weight="700" fill="{}">{badge}</text>"#,
                    inner_x + 6.0,
                    cursor_y - 1.0,
                    pal.accent
                );
                cursor_y += 18.0;
                for line in wrap_text_lines(url, inner_w, 12.0) {
                    if cursor_y > max_y_line {
                        break;
                    }
                    let _ = writeln!(
                        svg,
                        r#"<text x="{inner_x:.1}" y="{cursor_y:.1}" font-family="JetBrains Mono, monospace" font-size="11.5" fill="{}">{}</text>"#,
                        pal.accent,
                        escape_xml(&line)
                    );
                    cursor_y += 17.0;
                }
            }
            _ => {
                let raw_text = n.text.as_deref().unwrap_or("");
                for raw_line in raw_text.lines() {
                    if cursor_y > max_y_line {
                        break;
                    }
                    let trimmed = raw_line.trim();
                    if trimmed.is_empty() {
                        cursor_y += 8.0;
                        continue;
                    }
                    let (font_size, weight, clean) = if let Some(h1) = trimmed.strip_prefix("# ") {
                        (15.0, "700", h1.trim())
                    } else if let Some(h2) = trimmed.strip_prefix("## ") {
                        (14.0, "700", h2.trim())
                    } else if let Some(h3) = trimmed.strip_prefix("### ") {
                        (13.5, "700", h3.trim())
                    } else {
                        (12.5, "400", trimmed)
                    };
                    let stripped = clean.replace("**", "").replace('`', "");
                    let line_h = font_size * 1.42;
                    for wrapped in wrap_text_lines(&stripped, inner_w, font_size) {
                        if cursor_y > max_y_line {
                            break;
                        }
                        let _ = writeln!(
                            svg,
                            r#"<text x="{inner_x:.1}" y="{cursor_y:.1}" font-family="Noto Sans CJK SC, sans-serif" font-size="{font_size:.1}" font-weight="{weight}" fill="{}">{}</text>"#,
                            pal.text,
                            escape_xml(&wrapped)
                        );
                        cursor_y += line_h;
                    }
                }
            }
        }
    }

    // 4. Edge label pills on top z-layer so they are never obscured by card borders
    for (mx, my, trimmed, edge_color) in deferred_labels {
        let bw = estimate_text_width(&trimmed, 11.5) + 16.0;
        let bh = 21.0;
        let _ = writeln!(
            svg,
            r#"<rect x="{:.1}" y="{:.1}" width="{bw:.1}" height="{bh:.1}" rx="6" fill="{}" stroke="{edge_color}" stroke-width="1"/>"#,
            mx - bw * 0.5,
            my - bh * 0.5,
            pal.label_bg
        );
        let _ = writeln!(
            svg,
            r#"<text x="{mx:.1}" y="{:.1}" text-anchor="middle" font-family="Noto Sans CJK SC, sans-serif" font-size="11.5" fill="{}">{}</text>"#,
            my + 4.0,
            pal.text,
            escape_xml(&trimmed)
        );
    }

    svg.push_str("</svg>");
    parse_svg_str(&svg, locale)
}

fn parse_svg_str(svg: &str, locale: Locale) -> Result<DiagramSvg, String> {
    let mut usvg_opts = usvg::Options::default();
    usvg_opts.font_family = "Noto Sans CJK SC".to_string();
    usvg_opts.font_size = 13.0;
    let resolvers = usvg::Resolvers {
        font: svg_font_resolver(),
        ..Default::default()
    };
    let tree = usvg::Tree::from_str(svg, &usvg_opts, &resolvers)
        .map_err(|e| locale.field(locale.render_canvas(), e))?;
    let sz = tree.size();
    Ok(DiagramSvg {
        tree: Arc::new(tree),
        width: sz.width().max(1.0),
        height: sz.height().max(1.0),
    })
}

fn infer_sides<'a>(
    from: &CanvasNode,
    to: &CanvasNode,
    from_side: Option<&'a str>,
    to_side: Option<&'a str>,
) -> (&'a str, &'a str) {
    let fcx = from.x + from.width * 0.5;
    let fcy = from.y + from.height * 0.5;
    let tcx = to.x + to.width * 0.5;
    let tcy = to.y + to.height * 0.5;
    let dx = tcx - fcx;
    let dy = tcy - fcy;

    let (auto_from, auto_to) = if dx.abs() >= dy.abs() {
        if dx >= 0.0 {
            ("right", "left")
        } else {
            ("left", "right")
        }
    } else if dy >= 0.0 {
        ("bottom", "top")
    } else {
        ("top", "bottom")
    };

    (from_side.unwrap_or(auto_from), to_side.unwrap_or(auto_to))
}

fn anchor_point(node: &CanvasNode, side: &str, ox: f64, oy: f64) -> (f64, f64, f64, f64) {
    let x = node.x - ox;
    let y = node.y - oy;
    match side {
        "top" => (x + node.width * 0.5, y, 0.0, -1.0),
        "bottom" => (x + node.width * 0.5, y + node.height, 0.0, 1.0),
        "left" => (x, y + node.height * 0.5, -1.0, 0.0),
        _ => (x + node.width, y + node.height * 0.5, 1.0, 0.0),
    }
}

fn emit_arrowhead(svg: &mut String, tip_x: f64, tip_y: f64, dir_x: f64, dir_y: f64, color: &str) {
    let len = (dir_x * dir_x + dir_y * dir_y).sqrt();
    if len < 1e-4 {
        return;
    }
    let ux = dir_x / len;
    let uy = dir_y / len;
    let px = -uy;
    let py = ux;
    let ah = 9.0;
    let aw = 4.6;
    let bx = tip_x - ux * ah;
    let by = tip_y - uy * ah;
    let p1x = bx + px * aw;
    let p1y = by + py * aw;
    let p2x = bx - px * aw;
    let p2y = by - py * aw;
    let _ = writeln!(
        svg,
        r#"<polygon points="{tip_x:.1},{tip_y:.1} {p1x:.1},{p1y:.1} {p2x:.1},{p2y:.1}" fill="{color}"/>"#
    );
}

fn char_width_em(c: char) -> f64 {
    let cp = c as u32;
    if (0x2E80..=0x9FFF).contains(&cp)
        || (0xAC00..=0xD7AF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0xFF00..=0xFFEF).contains(&cp)
    {
        1.0
    } else if c.is_ascii_whitespace() {
        0.32
    } else if c.is_ascii_uppercase() {
        0.65
    } else {
        0.54
    }
}

fn estimate_text_width(s: &str, font_size: f64) -> f64 {
    s.chars().map(char_width_em).sum::<f64>() * font_size
}

fn wrap_text_lines(text: &str, max_width: f64, font_size: f64) -> Vec<String> {
    // Split into indivisible Latin/ASCII runs and individual CJK/whitespace tokens
    let mut tokens: Vec<String> = Vec::new();
    let mut word = String::new();
    for ch in text.chars() {
        let is_latin_word = ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | ':');
        if is_latin_word {
            word.push(ch);
        } else {
            if !word.is_empty() {
                tokens.push(std::mem::take(&mut word));
            }
            tokens.push(ch.to_string());
        }
    }
    if !word.is_empty() {
        tokens.push(word);
    }

    let mut lines = Vec::new();
    let mut current = String::new();
    let mut cur_w = 0.0;

    for tok in tokens {
        let tw = estimate_text_width(&tok, font_size);
        if cur_w + tw > max_width && !current.is_empty() {
            lines.push(current.trim_end().to_string());
            current.clear();
            cur_w = 0.0;
            if tok.chars().all(char::is_whitespace) {
                continue;
            }
        }
        // If a single token itself exceeds max_width, break it char-by-char
        if tw > max_width && current.is_empty() {
            for ch in tok.chars() {
                let cw = char_width_em(ch) * font_size;
                if cur_w + cw > max_width && !current.is_empty() {
                    lines.push(current.trim_end().to_string());
                    current.clear();
                    cur_w = 0.0;
                }
                current.push(ch);
                cur_w += cw;
            }
        } else {
            current.push_str(&tok);
            cur_w += tw;
        }
    }
    if !current.is_empty() {
        lines.push(current.trim_end().to_string());
    }
    lines
}

fn escape_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}
