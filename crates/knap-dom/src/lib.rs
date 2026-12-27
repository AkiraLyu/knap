pub mod default_css;
pub mod highlight;
pub mod html_ingest;
pub mod icons;
pub mod layout;
pub mod node;
pub mod ofm_to_dom;
pub mod paint;
pub mod snippets;
pub mod stylo_glue;
pub mod toc_panel;

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use knap_i18n::Locale;
use knap_ofm::{OfmDocument, ParseOptions, parse_ofm_with_locale};
use knap_render::DisplayList;
use parley::FontContext;

pub use node::{DomTree, ViewportConfig};
pub use paint::{DocumentScene, HitRegion, RenderStats, SelectableLine, TocItem};
pub use snippets::{discover_vault_snippets, find_vault_root};
pub use toc_panel::TocHitTarget;

#[derive(Debug, Clone)]
pub struct RenderOptions {
    pub viewport: ViewportConfig,
    pub user_css: Vec<String>,
    pub use_knuth_plass: bool,
    pub strict_line_breaks: bool,
    pub collapsed_callouts: HashSet<usize>,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            viewport: ViewportConfig::default(),
            user_css: Vec::new(),
            use_knuth_plass: true,
            strict_line_breaks: false,
            collapsed_callouts: HashSet::new(),
        }
    }
}

/// Top-level native document engine holding persistent font database across renders/resizes.
pub struct PreviewEngine {
    font_ctx: Arc<Mutex<FontContext>>,
    locale: Locale,
}

impl Default for PreviewEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl PreviewEngine {
    pub fn new() -> Self {
        Self::with_locale(Locale::default())
    }

    pub fn with_locale(locale: Locale) -> Self {
        Self {
            font_ctx: Arc::new(Mutex::new(FontContext::new())),
            locale,
        }
    }

    pub fn locale(&self) -> Locale {
        self.locale
    }

    pub fn parse_document(&self, markdown: &str, strict_line_breaks: bool) -> OfmDocument {
        parse_ofm_with_locale(markdown, &ParseOptions { strict_line_breaks }, self.locale)
    }

    /// Execute the complete pre-layout pipeline:
    /// OFM AST -> Obsidian Semantic DOM (with html5ever + syntax highlighting + SVG icons) ->
    /// Stylo CSS Cascade -> Parley Shaping -> Taffy Box Layout + Knuth-Plass -> DisplayList.
    pub fn render_document(&self, doc: &OfmDocument, opts: &RenderOptions) -> DocumentScene {
        let t0 = Instant::now();

        let (mut tree, mut macros) = ofm_to_dom::build_dom_from_ofm_with_locale(
            doc,
            opts.viewport.dark_mode,
            &opts.collapsed_callouts,
            self.locale,
        );
        let t_dom = t0.elapsed();

        stylo_glue::resolve_document_styles(
            &mut tree,
            opts.viewport,
            Arc::clone(&self.font_ctx),
            &opts.user_css,
        );
        let t_style = t0.elapsed() - t_dom;

        let kp_stats = layout::compute_document_layout(
            &mut tree,
            opts.viewport,
            Arc::clone(&self.font_ctx),
            opts.use_knuth_plass,
            &mut macros,
        );
        let t_layout = t0.elapsed() - t_dom - t_style;

        let mut scene = paint::paint_document(&tree, opts.viewport.width, &doc.toc);
        let t_paint = t0.elapsed() - t_dom - t_style - t_layout;

        scene.stats = RenderStats {
            dom_ms: t_dom.as_secs_f64() * 1000.0,
            style_ms: t_style.as_secs_f64() * 1000.0,
            layout_kp_ms: t_layout.as_secs_f64() * 1000.0,
            display_list_ms: t_paint.as_secs_f64() * 1000.0,
            total_ms: t0.elapsed().as_secs_f64() * 1000.0,
            paragraph_count: kp_stats.paragraph_count,
            total_lines: kp_stats.total_lines,
            hyphen_count: kp_stats.hyphen_count,
            display_items: scene.display_list.len(),
            use_knuth_plass: opts.use_knuth_plass,
        };
        scene
    }

    pub fn render_toc_sidebar(
        &self,
        items: &[TocItem],
        active_scroll_y: f32,
        width: f32,
        height: f32,
        dark_mode: bool,
    ) -> (DisplayList, Vec<TocHitTarget>) {
        toc_panel::build_toc_sidebar_with_locale(
            &self.font_ctx,
            items,
            active_scroll_y,
            width,
            height,
            dark_mode,
            self.locale,
        )
    }

    pub fn render_markdown(
        &self,
        markdown: &str,
        opts: &RenderOptions,
    ) -> (OfmDocument, DocumentScene) {
        let doc = self.parse_document(markdown, opts.strict_line_breaks);
        let scene = self.render_document(&doc, opts);
        (doc, scene)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn end_to_end_stylo_taffy_kp_display_list() {
        let md = r#"---
title: E2E Test
cssclasses: [custom-note]
---

# 标题测试

这是一段用于端到端验证《Stylo 样式级联》、Taffy 盒布局、Parley 字体塑形以及 Knuth-Plass 最优断行引擎的测试段落。按 <kbd>Ctrl</kbd>+<kbd>C</kbd> 复制，水分子 H<sub>2</sub>O 与 <span style="color: #e05a6d;">自定义内联颜色</span>。

> [!warning]- 可折叠警告
> 展开后应该增加文档整体高度。

<details>
<summary>HTML 折叠块</summary>
<p>这是通过 html5ever 解析的原生折叠内容。</p>
</details>

```rust
pub fn answer() -> usize {
    // syntax highlighted via two-face
    42
}
```
"#;
        let engine = PreviewEngine::new();
        let mut opts = RenderOptions::default();
        opts.user_css.push(
            ".custom-note { --kp-tolerance: 1.5; } body.theme-dark { --background-primary: #101218; }"
                .to_string(),
        );
        let (doc, scene_collapsed) = engine.render_markdown(md, &opts);
        assert!(scene_collapsed.display_list.len() > 10);
        assert!(scene_collapsed.stats.paragraph_count >= 3);
        assert!(scene_collapsed.anchors.contains_key("标题测试"));
        assert_eq!(scene_collapsed.toc_items.len(), 1);

        // Expand Callout #0 and verify height grows
        opts.collapsed_callouts.insert(0);
        let scene_callout_open = engine.render_document(&doc, &opts);
        assert!(
            scene_callout_open.display_list.total_height
                > scene_collapsed.display_list.total_height
        );

        // Also expand HTML <details> #1 and verify height grows further
        opts.collapsed_callouts.insert(1);
        let scene_both_open = engine.render_document(&doc, &opts);
        assert!(
            scene_both_open.display_list.total_height
                > scene_callout_open.display_list.total_height
        );

        // Verify selection text extraction works on first selectable line
        let first_line = &scene_both_open.selectable_lines[0];
        let mid_y = (first_line.y0 + first_line.y1) * 0.5;
        let extracted = scene_both_open.extract_selection((0.0, mid_y), (900.0, mid_y));
        assert!(!extracted.is_empty());
    }

    #[test]
    fn community_obsidian_css_snippets_apply_cleanly() {
        let md = r#"---
cssclasses: [wide-table, custom-callout-doc]
---

> [!custom-accent] 自定义 Callout 片段
> 测试社区 CSS 片段通过 `[data-callout]` 与自定义属性生效。

- [/] 自定义任务状态
- [x] 已完成任务
"#;
        let snippets = vec![
            // Snippet 1: Custom Callout color & border
            r#".callout[data-callout="custom-accent"] { --callout-color: #ff5588; border-left-width: 8px; }"#.to_string(),
            // Snippet 2: Custom checkbox styling
            r#"li.task-list-item[data-task="/"] { color: #f5a623; font-weight: 700; }"#.to_string(),
            // Snippet 3: Wide layout via frontmatter cssclasses
            r#".markdown-preview-view.wide-table { max-width: 1100px; --kp-tolerance: 1.4; }"#.to_string(),
        ];
        let engine = PreviewEngine::new();
        let mut opts = RenderOptions::default();
        opts.user_css = snippets;
        let (_doc, scene) = engine.render_markdown(md, &opts);
        assert!(scene.display_list.len() > 5);
    }

    #[test]
    fn shares_latex_macros_between_inline_and_display_math_and_renders_svg() {
        let md = r#"
行内定义宏：$\newcommand{\norm}[1]{\left\|#1\right\|}\norm{v}_2 = 1$。

$$
\mathcal{L}(\theta) = \lambda \norm{\theta}_2^2
$$
"#;
        let engine = PreviewEngine::new();
        let (_doc, scene) = engine.render_markdown(md, &RenderOptions::default());
        let all_cmds = scene
            .display_list
            .query_visible(0.0, scene.display_list.total_height);
        let svg_count = all_cmds
            .iter()
            .filter(|e| matches!(e.cmd, knap_render::DisplayCommand::Svg { .. }))
            .count();
        assert!(
            svg_count >= 2,
            "expected both inline and display math to emit vector SVG commands, got {svg_count}"
        );
        // Verify display math did NOT fall back to raw LaTeX text containing `\norm`
        for line in &scene.selectable_lines {
            let line_text: String = line.chars.iter().map(|c| c.2).collect();
            assert!(
                !line_text.contains("\\norm"),
                "display math fell back to raw text: {line_text}"
            );
        }
    }

    #[test]
    fn renders_local_raster_png_embed_as_display_image() {
        use std::io::Write;
        let tmp_png = std::env::temp_dir().join("knap_phase3_test_pixel.png");
        // Standard minimal 1x1 red PNG
        const TINY_PNG: &[u8] = &[
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48,
            0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08,
            0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D,
            0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        {
            let mut f = std::fs::File::create(&tmp_png).unwrap();
            f.write_all(TINY_PNG).unwrap();
        }
        let md = format!("![test-img|120x60]({})", tmp_png.display());
        let engine = PreviewEngine::new();
        let (_doc, scene) = engine.render_markdown(&md, &RenderOptions::default());
        let _ = std::fs::remove_file(&tmp_png);
        let all_cmds = scene
            .display_list
            .query_visible(0.0, scene.display_list.total_height);
        let has_image = all_cmds.iter().any(|e| {
            matches!(
                e.cmd,
                knap_render::DisplayCommand::Image { rect, .. }
                if (rect.width() - 120.0).abs() < 1.0 && (rect.height() - 60.0).abs() < 1.0
            )
        });
        assert!(
            has_image,
            "expected 120x60 DisplayCommand::Image in display list"
        );
    }

    #[test]
    fn renders_bases_all_four_views_and_query_block_cleanly() {
        use knap_ofm::{
            BaseColumnSpec, BaseGroupData, BaseRowData, BaseViewData, BaseViewType, Frontmatter,
            OfmBlock, OfmDocument, QueryBlockData, QueryMatchItem,
        };
        let make_base = |view_type: BaseViewType, name: &str| {
            OfmBlock::BaseView(BaseViewData {
                view_name: name.to_string(),
                view_type,
                columns: vec![
                    BaseColumnSpec {
                        key: "file.name".to_string(),
                        display_name: "笔记".to_string(),
                    },
                    BaseColumnSpec {
                        key: "status".to_string(),
                        display_name: "状态".to_string(),
                    },
                ],
                groups: vec![
                    BaseGroupData {
                        group_label: Some("done".to_string()),
                        rows: vec![BaseRowData {
                            note_path: "notes/A.md".to_string(),
                            note_title: "笔记 A".to_string(),
                            cells: vec!["A.md".to_string(), "done".to_string()],
                            tags: vec!["rust".to_string()],
                        }],
                    },
                    BaseGroupData {
                        group_label: Some("review".to_string()),
                        rows: vec![BaseRowData {
                            note_path: "notes/B.md".to_string(),
                            note_title: "笔记 B".to_string(),
                            cells: vec!["B.md".to_string(), "review".to_string()],
                            tags: vec!["vault".to_string()],
                        }],
                    },
                ],
                summaries: vec![None, Some("Count: 2".to_string())],
                total_rows: 2,
                error: None,
                span: 0..1,
            })
        };

        let doc = OfmDocument {
            frontmatter: Frontmatter::default(),
            blocks: vec![
                make_base(BaseViewType::Table, "TableView"),
                make_base(BaseViewType::Cards, "CardsView"),
                make_base(BaseViewType::List, "ListView"),
                make_base(BaseViewType::Kanban, "KanbanView"),
                OfmBlock::QueryResults(QueryBlockData {
                    query: "tag:#rust".to_string(),
                    matches: vec![QueryMatchItem {
                        note_path: "notes/A.md".to_string(),
                        note_title: "笔记 A".to_string(),
                        snippets: vec!["匹配片段示例".to_string()],
                    }],
                    total_matches: 1,
                    span: 0..1,
                }),
            ],
            footnotes: Vec::new(),
            toc: Vec::new(),
            anchors: Default::default(),
        };

        let engine = PreviewEngine::new();
        let scene = engine.render_document(&doc, &RenderOptions::default());
        assert!(scene.display_list.total_height > 400.0);
        assert!(scene.hit_regions.iter().any(|h| matches!(
            h,
            HitRegion::Link { dest, .. } if dest == "wikilink:notes/A.md"
        )));
    }
}

#[cfg(test)]
mod regression_tests {
    use super::*;

    fn copy_all(scene: &DocumentScene) -> String {
        scene.extract_selection(
            (0., 0.),
            (
                scene.display_list.total_width,
                scene.display_list.total_height,
            ),
        )
    }

    #[test]
    fn preview_language_only_changes_generated_text() {
        use knap_ofm::{OfmBlock, QueryBlockData};
        let md = "# Notes 笔记\n\n> [!warning]\n> Body\n\n> [!hint] Custom 提示\n> Body\n\n<details>Hidden</details>";
        let render = |engine: &PreviewEngine| {
            let mut doc = engine.parse_document(md, false);
            doc.blocks.push(OfmBlock::QueryResults(QueryBlockData {
                query: "tag:#example".to_string(),
                matches: Vec::new(),
                total_matches: 0,
                span: 0..0,
            }));
            let scene = engine.render_document(&doc, &RenderOptions::default());
            assert_eq!(scene.toc_items[0].title, "Notes 笔记");
            let text = copy_all(&scene);
            assert!(
                text.contains("Custom 提示") && text.contains("tag:#example"),
                "{text}"
            );
            text
        };
        let eng = PreviewEngine::new();
        let english = render(&eng);
        assert!(
            english.contains("Warning")
                && english.contains("Details")
                && english.contains("0 matches"),
            "{english}"
        );
        let chinese = render(&PreviewEngine::with_locale(Locale::ZhCn));
        assert!(
            chinese.contains("警告")
                && chinese.contains("详细信息")
                && chinese.contains("0 条匹配结果"),
            "{chinese}"
        );
        assert_eq!(render(&eng), english);
    }

    #[test]
    fn code_preserves_indentation_tabs_blank_lines_and_wrapped_spaces() {
        let code = "if ready:\n    if active:\n        run()\n\n\tdone()\n    print('some long string here   including spaces')";
        let engine = PreviewEngine::new();
        let mut opts = RenderOptions::default();
        opts.viewport.width = 300.;
        for mode in [true, false] {
            opts.use_knuth_plass = mode;
            let (_, scene) = engine.render_markdown(&format!("```python\n{code}\n```"), &opts);
            assert_eq!(copy_all(&scene), code);
            let first_ink = |idx: usize| {
                scene.selectable_lines[idx]
                    .chars
                    .iter()
                    .find(|c| !c.2.is_whitespace())
                    .unwrap()
                    .0
            };
            assert!(first_ink(0) < first_ink(1) && first_ink(1) < first_ink(2));
            assert!((first_ink(1) - first_ink(3)).abs() < 0.1);
        }
    }

    #[test]
    fn copy_preserves_clusters_formulas_and_only_source_line_breaks() {
        let md = "e\u{301}cole 🧑‍💻 和 $E=mc^2$\nInternationalization and extraordinarily comprehensive typographic specifications require sophisticated hyphenation. 中文混排自动换行后复制原文。";
        let mut opts = RenderOptions::default();
        opts.viewport.width = 270.;
        let (_, scene) = PreviewEngine::new().render_markdown(md, &opts);
        assert!(scene.selectable_lines.len() > 2);
        assert_eq!(copy_all(&scene), md);
        let first = &scene.selectable_lines[0];
        let y = (first.y0 + first.y1) * 0.5;
        assert_eq!(
            scene.extract_selection((265., y), (0., y + 1.)),
            md.lines().next().unwrap()
        );
        assert_eq!(scene.selection_rects((265., y), (0., y + 1.)).len(), 1);
    }

    #[test]
    fn html_keeps_mixed_content_in_order_and_skips_hidden_spans() {
        let md = "<div>开始<b>加粗</b><p>中<span style=\"display:none\">隐藏</span>段</p>结束</div>\n\n前 <span style=\"display:none\">隐藏</span>后";
        let (_, scene) = PreviewEngine::new().render_markdown(md, &RenderOptions::default());
        assert_eq!(copy_all(&scene), "开始加粗\n中段\n结束\n前 后");
    }
}
