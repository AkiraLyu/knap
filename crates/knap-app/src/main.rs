use std::collections::HashSet;
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use clap::{Parser, ValueEnum};
use knap_dom::{
    DocumentScene, HitRegion, PreviewEngine, RenderOptions, TocHitTarget, ViewportConfig,
    discover_vault_snippets,
};
use knap_ofm::{Frontmatter, OfmBlock, OfmDocument, ParseOptions};
use knap_render::{
    DisplayList, OverlayRect, TileCache, composite_with_sidebar_to_png, render_to_png,
};
use knap_vault::{
    EmbedStats, VaultIndex, detect_vault_root, evaluate_base_yaml, expand_document_embeds,
    find_obsidian_vault_root,
};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, Modifiers, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

const TOC_SIDEBAR_WIDTH: f32 = 248.0;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ThemeArg {
    Dark,
    Light,
}

#[derive(Parser, Debug)]
#[command(
    name = "knap",
    version,
    about = "Ultra-lightweight native Obsidian-flavored Markdown previewer with CJK+Latin Knuth-Plass line breaking"
)]
struct Cli {
    /// Path to the Markdown file to preview
    file: PathBuf,

    /// Explicit Obsidian vault root directory (auto-detects `.obsidian` if omitted)
    #[arg(long)]
    vault: Option<PathBuf>,

    /// Additional CSS stylesheets or Obsidian CSS snippets (repeatable)
    #[arg(long = "css")]
    css_files: Vec<PathBuf>,

    /// Disable automatic loading of enabled `.obsidian/snippets/*.css` from enclosing vault
    #[arg(long, default_value_t = false)]
    no_snippets: bool,

    /// Color theme
    #[arg(long, value_enum, default_value = "dark")]
    theme: ThemeArg,

    /// Open with Table of Contents outline sidebar visible
    #[arg(long, default_value_t = false)]
    toc: bool,

    /// Initial logical window width in pixels
    #[arg(long, default_value_t = 1040)]
    width: u32,

    /// Initial logical window height in pixels
    #[arg(long, default_value_t = 780)]
    height: u32,

    /// Override DPR scale factor (used for headless PNG export)
    #[arg(long, default_value_t = 1.0)]
    scale: f32,

    /// Initial UI zoom multiplier (0.6..=2.5)
    #[arg(long, default_value_t = 1.0)]
    zoom: f32,

    /// Disable Knuth-Plass optimal line breaking and use baseline greedy wrapping
    #[arg(long, default_value_t = false)]
    greedy: bool,

    /// Use CommonMark strict line breaks instead of Obsidian's default single-newline breaks
    #[arg(long, default_value_t = false)]
    strict_line_breaks: bool,

    /// Headless mode: pre-render and export PNG to this path instead of opening a window
    #[arg(long)]
    render_png: Option<PathBuf>,

    /// When exporting PNG, render full document height (clamped to 8192px)
    #[arg(long, default_value_t = false)]
    png_full: bool,

    /// Print detailed pipeline phase timings to stderr
    #[arg(long, default_value_t = false)]
    bench: bool,
}

#[derive(Debug)]
enum AppEvent {
    FileReload,
}

fn collect_css_paths(file: &PathBuf, cli_css: &[PathBuf], no_snippets: bool) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if !no_snippets {
        paths.extend(discover_vault_snippets(file));
    }
    paths.extend(cli_css.iter().cloned());
    paths
}

fn load_css_files(paths: &[PathBuf]) -> Vec<String> {
    let mut sheets = Vec::with_capacity(paths.len());
    for p in paths {
        match std::fs::read_to_string(p) {
            Ok(s) => sheets.push(s),
            Err(e) => eprintln!("warning: failed to read CSS {}: {e}", p.display()),
        }
    }
    sheets
}

fn load_any_document(
    path: &std::path::Path,
    engine: &PreviewEngine,
    vault: &VaultIndex,
    strict_line_breaks: bool,
) -> Result<(OfmDocument, EmbedStats), Box<dyn std::error::Error>> {
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let title = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Document")
        .to_string();

    let empty_doc = |blocks: Vec<OfmBlock>| OfmDocument {
        frontmatter: Frontmatter {
            title: Some(title.clone()),
            ..Default::default()
        },
        blocks,
        footnotes: Vec::new(),
        toc: Vec::new(),
        anchors: Default::default(),
    };

    match ext.as_str() {
        "canvas" => Ok((
            empty_doc(vec![OfmBlock::CanvasEmbed {
                path: path.display().to_string(),
                title: Some(title.clone()),
                width: None,
                height: None,
                span: 0..0,
            }]),
            EmbedStats::default(),
        )),
        "pdf" => Ok((
            empty_doc(vec![OfmBlock::PdfEmbed {
                path: path.display().to_string(),
                title: Some(title.clone()),
                subpath: None,
                width: None,
                height: None,
                all_pages: true,
                span: 0..0,
            }]),
            EmbedStats::default(),
        )),
        "base" => {
            let yaml = std::fs::read_to_string(path)?;
            let views = evaluate_base_yaml(&yaml, vault, None, true, 0..yaml.len());
            let blocks = views.into_iter().map(OfmBlock::BaseView).collect();
            Ok((empty_doc(blocks), EmbedStats::default()))
        }
        _ => {
            let markdown = std::fs::read_to_string(path)?;
            let raw_doc = engine.parse_document(&markdown, strict_line_breaks);
            let parse_opts = ParseOptions { strict_line_breaks };
            Ok(expand_document_embeds(
                &raw_doc,
                Some(path),
                vault,
                &parse_opts,
            ))
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let total_t0 = Instant::now();
    let cli = Cli::parse();

    let css_paths = collect_css_paths(&cli.file, &cli.css_files, cli.no_snippets);
    let user_css = load_css_files(&css_paths);

    let t_engine0 = Instant::now();
    let engine = PreviewEngine::new();
    let font_init_ms = t_engine0.elapsed().as_secs_f64() * 1000.0;

    let t_vault0 = Instant::now();
    let vault = if let Some(explicit) = cli.vault.clone() {
        VaultIndex::build(explicit)
    } else if let Some(obs_root) = find_obsidian_vault_root(&cli.file) {
        VaultIndex::build(obs_root)
    } else {
        // Standalone file outside any `.obsidian` vault: only index parent dir if file uses vault features
        let needs_dir_index = cli
            .file
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("base"))
            || std::fs::read_to_string(&cli.file)
                .is_ok_and(|s| s.contains("[[") || s.contains("```base") || s.contains("```query"));
        let parent = detect_vault_root(&cli.file);
        if needs_dir_index {
            VaultIndex::build(parent)
        } else {
            VaultIndex::empty(parent)
        }
    };
    let vault_ms = t_vault0.elapsed().as_secs_f64() * 1000.0;

    let t_parse0 = Instant::now();
    let (doc, embed_stats) = load_any_document(&cli.file, &engine, &vault, cli.strict_line_breaks)?;
    let parse_ms = t_parse0.elapsed().as_secs_f64() * 1000.0;

    let zoom = cli.zoom.clamp(0.6, 2.5);
    let eff_scale = (cli.scale.max(0.5)) * zoom;
    let sidebar_w = if cli.toc { TOC_SIDEBAR_WIDTH } else { 0.0 };
    let doc_logical_w = ((cli.width as f32) / zoom - sidebar_w).max(240.0);
    let doc_logical_h = ((cli.height as f32) / zoom).max(120.0);

    let opts = RenderOptions {
        viewport: ViewportConfig {
            width: doc_logical_w,
            height: doc_logical_h,
            scale: eff_scale,
            dark_mode: matches!(cli.theme, ThemeArg::Dark),
        },
        user_css,
        use_knuth_plass: !cli.greedy,
        strict_line_breaks: cli.strict_line_breaks,
        collapsed_callouts: HashSet::new(),
    };

    // Complete pre-layout BEFORE opening any window or writing output
    let scene = engine.render_document(&doc, &opts);

    if let Some(ref png_path) = cli.render_png {
        let t_rast0 = Instant::now();
        let h_logical = if cli.png_full {
            scene
                .display_list
                .total_height
                .ceil()
                .clamp(120.0, 8192.0 / eff_scale)
        } else {
            doc_logical_h
        };
        let h_px = (h_logical * eff_scale).round().clamp(1.0, 8192.0) as u16;

        if cli.toc {
            let sw_px = (TOC_SIDEBAR_WIDTH * eff_scale).round().clamp(1.0, 1024.0) as u16;
            let dw_px = (doc_logical_w * eff_scale).round().clamp(1.0, 4096.0) as u16;
            let (toc_dl, _) = engine.render_toc_sidebar(
                &scene.toc_items,
                0.0,
                TOC_SIDEBAR_WIDTH,
                h_logical,
                opts.viewport.dark_mode,
            );
            composite_with_sidebar_to_png(
                &toc_dl,
                sw_px,
                &scene.display_list,
                dw_px,
                h_px,
                0.0,
                eff_scale,
                png_path,
            )?;
        } else {
            let w_px = (doc_logical_w * eff_scale).round().clamp(1.0, 4096.0) as u16;
            render_to_png(&scene.display_list, w_px, h_px, 0.0, eff_scale, png_path)?;
        }

        let rast_ms = t_rast0.elapsed().as_secs_f64() * 1000.0;
        if cli.bench {
            print_bench(
                &scene,
                font_init_ms,
                vault_ms,
                parse_ms,
                rast_ms,
                total_t0.elapsed().as_secs_f64() * 1000.0,
                vault.len(),
                embed_stats.note_embeds_expanded,
            );
        }
        return Ok(());
    }

    if cli.bench {
        print_bench(
            &scene,
            font_init_ms,
            vault_ms,
            parse_ms,
            0.0,
            total_t0.elapsed().as_secs_f64() * 1000.0,
            vault.len(),
            embed_stats.note_embeds_expanded,
        );
    }

    let event_loop = EventLoop::<AppEvent>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    let watcher = start_file_watcher(&cli.file, &css_paths, proxy.clone());

    let mut app = PreviewApp {
        file_path: cli.file,
        cli_css_paths: cli.css_files,
        no_snippets: cli.no_snippets,
        vault,
        nav_back: Vec::new(),
        nav_forward: Vec::new(),
        proxy,
        _watcher: watcher,
        reload_at: None,
        engine,
        doc,
        opts,
        scene,
        generation: 1,
        scroll_y: 0.0,
        zoom,
        show_toc: cli.toc,
        toc_display: None,
        toc_hits: Vec::new(),
        cursor_win_logical: (0.0, 0.0),
        modifiers: Modifiers::default(),
        mouse_down: false,
        drag_start_doc: None,
        selection: None,
        last_click_time: Instant::now() - Duration::from_secs(5),
        last_click_pos: (0.0, 0.0),
        click_streak: 0,
        clipboard: arboard::Clipboard::new().ok(),
        status_flash: None,
        tile_cache: TileCache::new(),
        window: None,
        surface: None,
        shown: false,
    };

    event_loop.run_app(&mut app)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn print_bench(
    scene: &DocumentScene,
    font_init_ms: f64,
    vault_ms: f64,
    parse_ms: f64,
    raster_ms: f64,
    wall_ms: f64,
    vault_files: usize,
    embeds_expanded: usize,
) {
    let s = &scene.stats;
    eprintln!(
        "[knap bench] mode={} | font_init={:.2}ms vault={:.2}ms({}f) parse+embed={:.2}ms({}e) dom+math+mermaid={:.2}ms stylo={:.2}ms layout+kp={:.2}ms display_list={:.2}ms raster={:.2}ms | wall={:.2}ms | paras={} lines={} hyphens={} items={}",
        if s.use_knuth_plass {
            "knuth-plass"
        } else {
            "greedy"
        },
        font_init_ms,
        vault_ms,
        vault_files,
        parse_ms,
        embeds_expanded,
        s.dom_ms,
        s.style_ms,
        s.layout_kp_ms,
        s.display_list_ms,
        raster_ms,
        wall_ms,
        s.paragraph_count,
        s.total_lines,
        s.hyphen_count,
        s.display_items,
    );
}

fn start_file_watcher(
    md_path: &Path,
    css_paths: &[PathBuf],
    proxy: EventLoopProxy<AppEvent>,
) -> Option<RecommendedWatcher> {
    watch_files(md_path, css_paths, move || {
        let _ = proxy.send_event(AppEvent::FileReload);
    })
    .map_err(|err| eprintln!("warning: failed to start file watcher: {err}"))
    .ok()
}

fn watch_files(
    md_path: &Path,
    css_paths: &[PathBuf],
    on_change: impl Fn() + Send + 'static,
) -> notify::Result<RecommendedWatcher> {
    // Watch directories, since atomic saves replace the inode being watched.
    let mut files = HashSet::new();
    for path in std::iter::once(md_path).chain(css_paths.iter().map(PathBuf::as_path)) {
        let absolute = std::path::absolute(path)?;
        if let (Some(parent), Some(name)) = (absolute.parent(), absolute.file_name()) {
            files.insert(
                parent
                    .canonicalize()
                    .unwrap_or_else(|_| parent.to_owned())
                    .join(name),
            );
        }
        if let Ok(target) = path.canonicalize() {
            files.insert(target);
        }
    }
    let dirs: HashSet<_> = files
        .iter()
        .filter_map(|p| p.parent().map(Path::to_owned))
        .collect();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
        if let Ok(event) = res
            && (event.kind.is_modify() || event.kind.is_create() || event.kind.is_remove())
            && event.paths.iter().any(|path| files.contains(path))
        {
            on_change();
        }
    })?;
    for dir in dirs {
        if let Err(err) = watcher.watch(&dir, RecursiveMode::NonRecursive) {
            eprintln!("warning: failed to watch {}: {err}", dir.display());
        }
    }
    Ok(watcher)
}

#[derive(Debug, Clone)]
struct NavEntry {
    path: PathBuf,
    scroll_y: f32,
}

struct PreviewApp {
    file_path: PathBuf,
    cli_css_paths: Vec<PathBuf>,
    no_snippets: bool,
    vault: VaultIndex,
    nav_back: Vec<NavEntry>,
    nav_forward: Vec<NavEntry>,
    proxy: EventLoopProxy<AppEvent>,
    _watcher: Option<RecommendedWatcher>,
    reload_at: Option<Instant>,
    engine: PreviewEngine,
    doc: OfmDocument,
    opts: RenderOptions,
    scene: DocumentScene,
    generation: u64,
    scroll_y: f32,
    zoom: f32,
    show_toc: bool,
    toc_display: Option<DisplayList>,
    toc_hits: Vec<TocHitTarget>,
    /// Cursor position in zoomed logical coordinates relative to top-left of the window.
    cursor_win_logical: (f32, f32),
    modifiers: Modifiers,
    mouse_down: bool,
    drag_start_doc: Option<(f32, f32)>,
    selection: Option<((f32, f32), (f32, f32))>,
    last_click_time: Instant,
    last_click_pos: (f32, f32),
    click_streak: u8,
    clipboard: Option<arboard::Clipboard>,
    status_flash: Option<String>,
    tile_cache: TileCache,
    window: Option<Rc<Window>>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    shown: bool,
}

impl PreviewApp {
    fn sidebar_logical_w(&self) -> f32 {
        if self.show_toc {
            TOC_SIDEBAR_WIDTH
        } else {
            0.0
        }
    }

    fn window_title(&self) -> String {
        let fname = self
            .file_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("knap");
        let mode = if self.opts.use_knuth_plass {
            "K-P"
        } else {
            "Greedy"
        };
        let theme = if self.opts.viewport.dark_mode {
            "Dark"
        } else {
            "Light"
        };
        let zoom_pct = (self.zoom * 100.0).round() as u32;
        if let Some(ref msg) = self.status_flash {
            format!("{fname} — knap [{mode} | {theme} | {zoom_pct}% | {msg}]")
        } else {
            format!(
                "{fname} — knap [{mode} | {theme} | {zoom_pct}% | {:.1}ms]",
                self.scene.stats.total_ms
            )
        }
    }

    fn max_scroll(&self) -> f32 {
        (self.scene.display_list.total_height - self.opts.viewport.height).max(0.0)
    }

    fn clamp_scroll(&mut self) {
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll());
    }

    fn rebuild_toc_panel(&mut self) {
        if self.show_toc {
            let (dl, hits) = self.engine.render_toc_sidebar(
                &self.scene.toc_items,
                self.scroll_y,
                TOC_SIDEBAR_WIDTH,
                self.opts.viewport.height,
                self.opts.viewport.dark_mode,
            );
            self.toc_display = Some(dl);
            self.toc_hits = hits;
        } else {
            self.toc_display = None;
            self.toc_hits.clear();
        }
    }

    fn sync_viewport_and_relayout(&mut self, force: bool) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let phys = window.inner_size();
        if phys.width == 0 || phys.height == 0 {
            return;
        }
        let dpr = window.scale_factor() as f32;
        let eff_scale = dpr * self.zoom;
        let total_logical_w = phys.width as f32 / eff_scale;
        let total_logical_h = phys.height as f32 / eff_scale;
        let doc_w = (total_logical_w - self.sidebar_logical_w()).max(200.0);

        let changed = force
            || (doc_w - self.opts.viewport.width).abs() > 1.0
            || (total_logical_h - self.opts.viewport.height).abs() > 1.0
            || (eff_scale - self.opts.viewport.scale).abs() > 0.01;

        if changed {
            self.opts.viewport.width = doc_w;
            self.opts.viewport.height = total_logical_h;
            self.opts.viewport.scale = eff_scale;
            self.scene = self.engine.render_document(&self.doc, &self.opts);
            self.generation = self.generation.wrapping_add(1);
            self.selection = None;
            self.clamp_scroll();
            self.rebuild_toc_panel();
            if let Some(ref w) = self.window {
                w.set_title(&self.window_title());
            }
        }
    }

    fn relayout(&mut self) {
        self.status_flash = None;
        self.sync_viewport_and_relayout(true);
        if let Some(ref w) = self.window {
            w.request_redraw();
        }
    }

    fn reload_from_disk(&mut self) {
        if let Ok((expanded, _)) = load_any_document(
            &self.file_path,
            &self.engine,
            &self.vault,
            self.opts.strict_line_breaks,
        ) {
            self.doc = expanded;
        }
        let css_paths = collect_css_paths(&self.file_path, &self.cli_css_paths, self.no_snippets);
        self.opts.user_css = load_css_files(&css_paths);
        self.relayout();
    }

    fn open_note(
        &mut self,
        target_path: PathBuf,
        anchor: Option<&str>,
        restore_scroll: Option<f32>,
    ) {
        let Ok((expanded, _)) = load_any_document(
            &target_path,
            &self.engine,
            &self.vault,
            self.opts.strict_line_breaks,
        ) else {
            return;
        };

        self.reload_at = None;
        self.file_path = target_path;
        self.doc = expanded;
        self.opts.collapsed_callouts.clear();
        let css_paths = collect_css_paths(&self.file_path, &self.cli_css_paths, self.no_snippets);
        self.opts.user_css = load_css_files(&css_paths);
        self._watcher = start_file_watcher(&self.file_path, &css_paths, self.proxy.clone());
        self.sync_viewport_and_relayout(true);

        if let Some(y) = restore_scroll {
            self.scroll_y = y;
        } else if let Some(anch) = anchor {
            self.scroll_y = self.find_anchor_y(anch).unwrap_or(0.0);
        } else {
            self.scroll_y = 0.0;
        }
        self.clamp_scroll();
        self.rebuild_toc_panel();
        if let Some(ref w) = self.window {
            w.set_title(&self.window_title());
            w.request_redraw();
        }
    }

    fn find_anchor_y(&self, raw_anchor: &str) -> Option<f32> {
        let key = raw_anchor.trim();
        if let Some(&y) = self.scene.anchors.get(key) {
            return Some(y);
        }
        let lower = key.to_lowercase();
        self.scene
            .anchors
            .iter()
            .find(|(k, _)| k.to_lowercase() == lower)
            .map(|(_, &y)| y)
            .or_else(|| {
                self.scene
                    .toc_items
                    .iter()
                    .find(|t| t.title.to_lowercase() == lower)
                    .map(|t| t.y)
            })
    }

    fn navigate_back(&mut self) {
        let Some(prev) = self.nav_back.pop() else {
            return;
        };
        self.nav_forward.push(NavEntry {
            path: self.file_path.clone(),
            scroll_y: self.scroll_y,
        });
        self.open_note(prev.path, None, Some(prev.scroll_y));
    }

    fn navigate_forward(&mut self) {
        let Some(next) = self.nav_forward.pop() else {
            return;
        };
        self.nav_back.push(NavEntry {
            path: self.file_path.clone(),
            scroll_y: self.scroll_y,
        });
        self.open_note(next.path, None, Some(next.scroll_y));
    }

    fn copy_selection_to_clipboard(&mut self) {
        let Some((p0, p1)) = self.selection else {
            return;
        };
        let text = self.scene.extract_selection(p0, p1);
        if text.is_empty() {
            return;
        }
        if let Some(ref mut cb) = self.clipboard {
            if cb.set_text(text.clone()).is_ok() {
                self.status_flash = Some(format!("Copied {} chars", text.chars().count()));
                if let Some(ref w) = self.window {
                    w.set_title(&self.window_title());
                }
            }
        }
    }

    fn redraw(&mut self) {
        let Some(window) = self.window.as_ref().cloned() else {
            return;
        };
        let phys = window.inner_size();
        if phys.width == 0 || phys.height == 0 {
            return;
        }

        self.sync_viewport_and_relayout(false);
        if self.show_toc {
            self.rebuild_toc_panel();
        }

        let Some(surface) = self.surface.as_mut() else {
            return;
        };
        let (Some(nw), Some(nh)) = (NonZeroU32::new(phys.width), NonZeroU32::new(phys.height))
        else {
            return;
        };
        let _ = surface.resize(nw, nh);

        let eff_scale = self.opts.viewport.scale;
        let sidebar_px = if self.show_toc {
            ((TOC_SIDEBAR_WIDTH * eff_scale).round() as u32).min(phys.width.saturating_sub(64))
                as u16
        } else {
            0
        };
        let doc_px = phys
            .width
            .saturating_sub(sidebar_px as u32)
            .min(u16::MAX as u32) as u16;
        let height_px = phys.height.min(u16::MAX as u32) as u16;
        let fb_stride = phys.width as usize;

        let overlays: Vec<OverlayRect> = if let Some((p0, p1)) = self.selection {
            let (r, g, b, alpha) = if self.opts.viewport.dark_mode {
                (122, 162, 247, 84)
            } else {
                (47, 95, 208, 64)
            };
            self.scene
                .selection_rects(p0, p1)
                .into_iter()
                .map(|rect| OverlayRect {
                    rect,
                    r,
                    g,
                    b,
                    alpha,
                })
                .collect()
        } else {
            Vec::new()
        };

        if let Ok(mut buffer) = surface.buffer_mut() {
            if sidebar_px > 0 {
                if let Some(ref toc_dl) = self.toc_display {
                    self.tile_cache.render_panel_rgb32(
                        toc_dl,
                        sidebar_px,
                        height_px,
                        0.0,
                        fb_stride,
                        eff_scale,
                        &mut buffer,
                    );
                }
            }
            self.tile_cache.render_region_rgb32(
                &self.scene.display_list,
                self.generation,
                self.scroll_y,
                doc_px,
                height_px,
                sidebar_px as usize,
                fb_stride,
                eff_scale,
                &overlays,
                &mut buffer,
            );
            let _ = buffer.present();
        }
        if !self.shown {
            window.set_visible(true);
            self.shown = true;
        }
    }

    fn cursor_in_doc(&self) -> Option<(f32, f32)> {
        let sw = self.sidebar_logical_w();
        if self.cursor_win_logical.0 < sw {
            return None;
        }
        Some((
            self.cursor_win_logical.0 - sw,
            self.cursor_win_logical.1 + self.scroll_y,
        ))
    }

    fn handle_mouse_press(&mut self) {
        let now = Instant::now();
        let dx = self.cursor_win_logical.0 - self.last_click_pos.0;
        let dy = self.cursor_win_logical.1 - self.last_click_pos.1;
        if now.duration_since(self.last_click_time) < Duration::from_millis(360)
            && (dx * dx + dy * dy) < 36.0
        {
            self.click_streak = (self.click_streak % 3) + 1;
        } else {
            self.click_streak = 1;
        }
        self.last_click_time = now;
        self.last_click_pos = self.cursor_win_logical;

        // Check TOC sidebar click first
        let sw = self.sidebar_logical_w();
        if self.show_toc && self.cursor_win_logical.0 < sw {
            let pt = (
                self.cursor_win_logical.0 as f64,
                self.cursor_win_logical.1 as f64,
            );
            for hit in &self.toc_hits {
                if hit.rect.contains(pt) {
                    self.scroll_y = hit.target_y;
                    self.clamp_scroll();
                    if let Some(ref w) = self.window {
                        w.request_redraw();
                    }
                    return;
                }
            }
            return;
        }

        if let Some(doc_pt) = self.cursor_in_doc() {
            if self.click_streak == 2 {
                if let Some(bounds) = self.scene.word_bounds_at(doc_pt) {
                    self.selection = Some(bounds);
                    if let Some(ref w) = self.window {
                        w.request_redraw();
                    }
                    return;
                }
            } else if self.click_streak == 3 {
                if let Some(bounds) = self.scene.line_bounds_at(doc_pt) {
                    self.selection = Some(bounds);
                    if let Some(ref w) = self.window {
                        w.request_redraw();
                    }
                    return;
                }
            }

            self.mouse_down = true;
            self.drag_start_doc = Some(doc_pt);
            self.selection = None;
        }
    }

    fn handle_mouse_release(&mut self) {
        if !self.mouse_down {
            return;
        }
        self.mouse_down = false;
        let Some(start) = self.drag_start_doc.take() else {
            return;
        };
        let Some(end) = self.cursor_in_doc() else {
            return;
        };
        let dist_sq = (end.0 - start.0).powi(2) + (end.1 - start.1).powi(2);
        if dist_sq < 16.0 {
            self.selection = None;
            self.handle_doc_click(end);
            if let Some(ref w) = self.window {
                w.request_redraw();
            }
        }
    }

    fn handle_doc_click(&mut self, doc_pt: (f32, f32)) {
        let pt = (doc_pt.0 as f64, doc_pt.1 as f64);
        for hit in self.scene.hit_regions.clone() {
            match hit {
                HitRegion::CalloutToggle { callout_id, rect } => {
                    if rect.contains(pt) {
                        if !self.opts.collapsed_callouts.remove(&callout_id) {
                            self.opts.collapsed_callouts.insert(callout_id);
                        }
                        self.relayout();
                        return;
                    }
                }
                HitRegion::Link { dest, rect } => {
                    if rect.contains(pt) {
                        if let Some(anchor) = dest.strip_prefix('#') {
                            if let Some(target_y) = self.find_anchor_y(anchor) {
                                self.scroll_y = target_y;
                                self.clamp_scroll();
                                if let Some(ref w) = self.window {
                                    w.request_redraw();
                                }
                            }
                        } else if let Some(wiki) = dest.strip_prefix("wikilink:") {
                            let (target, subpath) = match wiki.split_once('#') {
                                Some((t, s)) => (t, Some(s)),
                                None => (wiki, None),
                            };
                            if target.is_empty() {
                                if let Some(sp) = subpath {
                                    if let Some(target_y) = self.find_anchor_y(sp) {
                                        self.scroll_y = target_y;
                                        self.clamp_scroll();
                                        if let Some(ref w) = self.window {
                                            w.request_redraw();
                                        }
                                    }
                                }
                            } else if let Some(resolved) =
                                self.vault.resolve_target(target, Some(&self.file_path))
                            {
                                self.nav_back.push(NavEntry {
                                    path: self.file_path.clone(),
                                    scroll_y: self.scroll_y,
                                });
                                self.nav_forward.clear();
                                self.open_note(resolved, subpath, None);
                            }
                        }
                        return;
                    }
                }
            }
        }
    }
}

impl ApplicationHandler<AppEvent> for PreviewApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let init_w = (self.opts.viewport.width + self.sidebar_logical_w()) * self.zoom;
        let init_h = self.opts.viewport.height * self.zoom;
        let attrs = Window::default_attributes()
            .with_title(self.window_title())
            .with_inner_size(LogicalSize::new(init_w as f64, init_h as f64))
            .with_visible(false);

        let window = Rc::new(event_loop.create_window(attrs).expect("create window"));
        let context = softbuffer::Context::new(window.clone()).expect("softbuffer context");
        let surface =
            softbuffer::Surface::new(&context, window.clone()).expect("softbuffer surface");

        self.window = Some(window);
        self.surface = Some(surface);
        self.redraw();
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::FileReload => {
                self.reload_at = Some(Instant::now() + Duration::from_millis(60));
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Debounce on the trailing edge so a burst ending in a rename or
        // a final write never leaves the preview on an intermediate file.
        if let Some(deadline) = self.reload_at {
            if Instant::now() < deadline {
                event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
                return;
            }
            self.reload_at = None;
            self.reload_from_disk();
        }
        event_loop.set_control_flow(ControlFlow::Wait);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m;
            }
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::Resized(_) => {
                if let Some(ref w) = self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let eff_scale = self.opts.viewport.scale.max(0.5);
                self.cursor_win_logical =
                    (position.x as f32 / eff_scale, position.y as f32 / eff_scale);
                if self.mouse_down {
                    if let (Some(start), Some(cur)) = (self.drag_start_doc, self.cursor_in_doc()) {
                        let dist_sq = (cur.0 - start.0).powi(2) + (cur.1 - start.1).powi(2);
                        if dist_sq >= 16.0 {
                            self.selection = Some((start, cur));
                            if let Some(ref w) = self.window {
                                w.request_redraw();
                            }
                        }
                    }
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                self.handle_mouse_press();
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                self.handle_mouse_release();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::PixelDelta(p) => -p.y as f32 / self.zoom,
                    MouseScrollDelta::LineDelta(_, y) => -y * 48.0,
                };
                self.scroll_y += dy;
                self.clamp_scroll();
                if let Some(ref w) = self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let ctrl = self.modifiers.state().control_key();
                let alt = self.modifiers.state().alt_key();
                let page = self.opts.viewport.height * 0.85;
                let mut need_redraw = false;
                let mut need_relayout = false;

                match event.logical_key.as_ref() {
                    Key::Named(NamedKey::ArrowLeft) if alt => {
                        self.navigate_back();
                    }
                    Key::Named(NamedKey::ArrowRight) if alt => {
                        self.navigate_forward();
                    }
                    Key::Named(NamedKey::Backspace) | Key::Character("[") if !ctrl => {
                        self.navigate_back();
                    }
                    Key::Character("]") if !ctrl => {
                        self.navigate_forward();
                    }
                    Key::Named(NamedKey::Escape) => {
                        if self.selection.is_some() {
                            self.selection = None;
                            need_redraw = true;
                        } else {
                            event_loop.exit();
                        }
                    }
                    Key::Character("q") if !ctrl => event_loop.exit(),
                    Key::Character("r") if !ctrl => {
                        self.reload_at = None;
                        self.reload_from_disk();
                    }
                    Key::Character("c") | Key::Character("C") if ctrl => {
                        self.copy_selection_to_clipboard();
                    }
                    Key::Character("y") if !ctrl => {
                        self.copy_selection_to_clipboard();
                    }
                    Key::Character("=") | Key::Character("+") if ctrl => {
                        self.zoom = (self.zoom + 0.1).min(2.5);
                        need_relayout = true;
                    }
                    Key::Character("-") | Key::Character("_") if ctrl => {
                        self.zoom = (self.zoom - 0.1).max(0.6);
                        need_relayout = true;
                    }
                    Key::Character("0") if ctrl => {
                        self.zoom = 1.0;
                        need_relayout = true;
                    }
                    Key::Character("o") if !ctrl => {
                        self.show_toc = !self.show_toc;
                        need_relayout = true;
                    }
                    Key::Named(NamedKey::ArrowDown) | Key::Character("j") => {
                        self.scroll_y += 64.0;
                        need_redraw = true;
                    }
                    Key::Named(NamedKey::ArrowUp) | Key::Character("k") => {
                        self.scroll_y -= 64.0;
                        need_redraw = true;
                    }
                    Key::Named(NamedKey::PageDown) | Key::Named(NamedKey::Space) => {
                        self.scroll_y += page;
                        need_redraw = true;
                    }
                    Key::Named(NamedKey::PageUp) | Key::Character("b") => {
                        self.scroll_y -= page;
                        need_redraw = true;
                    }
                    Key::Named(NamedKey::Home) | Key::Character("g") => {
                        self.scroll_y = 0.0;
                        need_redraw = true;
                    }
                    Key::Named(NamedKey::End) | Key::Character("G") => {
                        self.scroll_y = self.max_scroll();
                        need_redraw = true;
                    }
                    Key::Character("t") => {
                        self.opts.viewport.dark_mode = !self.opts.viewport.dark_mode;
                        need_relayout = true;
                    }
                    Key::Character("p") => {
                        self.opts.use_knuth_plass = !self.opts.use_knuth_plass;
                        need_relayout = true;
                    }
                    _ => {}
                }

                if need_relayout {
                    self.relayout();
                } else if need_redraw {
                    self.clamp_scroll();
                    if let Some(ref w) = self.window {
                        w.request_redraw();
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{fs, sync::mpsc};

    #[test]
    fn watches_repeated_atomic_saves_and_ignores_siblings() {
        let dir = std::env::temp_dir().join(format!("knap-watch-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let note = dir.join("note.md");
        let css = dir.join("note.css");
        let tmp = dir.join("editor.tmp");
        fs::write(&note, "original").unwrap();
        fs::write(&css, "").unwrap();
        let (tx, rx) = mpsc::channel();
        let watcher = watch_files(&note, std::slice::from_ref(&css), move || {
            let _ = tx.send(());
        })
        .unwrap();
        fs::write(&tmp, "unrelated").unwrap();
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        for target in [&note, &note, &css, &css] {
            fs::write(&tmp, "replacement").unwrap();
            fs::rename(&tmp, target).unwrap();
            rx.recv_timeout(Duration::from_secs(3)).unwrap();
            while rx.recv_timeout(Duration::from_millis(80)).is_ok() {}
        }
        fs::write(&note, "direct").unwrap();
        rx.recv_timeout(Duration::from_secs(3)).unwrap();
        drop(watcher);
        fs::remove_dir_all(dir).unwrap();
    }
}
