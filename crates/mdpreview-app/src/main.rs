use std::collections::HashSet;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use clap::{Parser, ValueEnum};
use mdpreview_dom::{DocumentScene, HitRegion, PreviewEngine, RenderOptions, ViewportConfig};
use mdpreview_ofm::OfmDocument;
use mdpreview_render::{TileCache, render_to_png};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ThemeArg {
    Dark,
    Light,
}

#[derive(Parser, Debug)]
#[command(name = "mdpreview", about = "Ultra-lightweight native Obsidian-flavored Markdown previewer with CJK+Latin Knuth-Plass line breaking")]
struct Cli {
    /// Path to the Markdown file to preview
    file: PathBuf,

    /// Additional CSS stylesheets or Obsidian CSS snippets (repeatable)
    #[arg(long = "css")]
    css_files: Vec<PathBuf>,

    /// Color theme
    #[arg(long, value_enum, default_value = "dark")]
    theme: ThemeArg,

    /// Initial logical window width in pixels
    #[arg(long, default_value_t = 960)]
    width: u32,

    /// Initial logical window height in pixels
    #[arg(long, default_value_t = 760)]
    height: u32,

    /// Override scale factor (used for headless PNG export)
    #[arg(long, default_value_t = 1.0)]
    scale: f32,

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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let total_t0 = Instant::now();
    let cli = Cli::parse();

    let markdown = std::fs::read_to_string(&cli.file)?;
    let user_css = load_css_files(&cli.css_files);

    let t_engine0 = Instant::now();
    let engine = PreviewEngine::new();
    let font_init_ms = t_engine0.elapsed().as_secs_f64() * 1000.0;

    let t_parse0 = Instant::now();
    let doc = engine.parse_document(&markdown, cli.strict_line_breaks);
    let parse_ms = t_parse0.elapsed().as_secs_f64() * 1000.0;

    let opts = RenderOptions {
        viewport: ViewportConfig {
            width: cli.width as f32,
            height: cli.height as f32,
            scale: cli.scale.max(0.5),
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
        let w_px = ((cli.width as f32) * opts.viewport.scale).round().clamp(1.0, 4096.0) as u16;
        let h_logical = if cli.png_full {
            scene.display_list.total_height.ceil().clamp(100.0, 8192.0 / opts.viewport.scale)
        } else {
            cli.height as f32
        };
        let h_px = (h_logical * opts.viewport.scale).round().clamp(1.0, 8192.0) as u16;
        render_to_png(&scene.display_list, w_px, h_px, 0.0, opts.viewport.scale, png_path)?;
        let rast_ms = t_rast0.elapsed().as_secs_f64() * 1000.0;

        if cli.bench {
            print_bench(&scene, font_init_ms, parse_ms, rast_ms, total_t0.elapsed().as_secs_f64() * 1000.0);
        }
        return Ok(());
    }

    if cli.bench {
        print_bench(&scene, font_init_ms, parse_ms, 0.0, total_t0.elapsed().as_secs_f64() * 1000.0);
    }

    let event_loop = EventLoop::<AppEvent>::with_user_event().build()?;
    let proxy = event_loop.create_proxy();

    // Start live file watcher for Markdown & user CSS files
    let _watcher = start_file_watcher(&cli.file, &cli.css_files, proxy);

    let mut app = PreviewApp {
        file_path: cli.file,
        css_paths: cli.css_files,
        engine,
        doc,
        opts,
        scene,
        generation: 1,
        scroll_y: 0.0,
        cursor_pos: (0.0, 0.0),
        tile_cache: TileCache::new(),
        window: None,
        surface: None,
        shown: false,
    };

    event_loop.run_app(&mut app)?;
    Ok(())
}

fn print_bench(
    scene: &DocumentScene,
    font_init_ms: f64,
    parse_ms: f64,
    raster_ms: f64,
    wall_ms: f64,
) {
    let s = &scene.stats;
    eprintln!(
        "[mdpreview bench] mode={} | font_init={:.2}ms parse={:.2}ms dom={:.2}ms stylo={:.2}ms layout+kp={:.2}ms display_list={:.2}ms raster={:.2}ms | wall={:.2}ms | paras={} lines={} hyphens={} items={}",
        if s.use_knuth_plass { "knuth-plass" } else { "greedy" },
        font_init_ms,
        parse_ms,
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
    md_path: &PathBuf,
    css_paths: &[PathBuf],
    proxy: EventLoopProxy<AppEvent>,
) -> Option<RecommendedWatcher> {
    let last_fire = std::sync::Mutex::new(Instant::now() - Duration::from_secs(1));
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<Event>| {
        if let Ok(ev) = res {
            if ev.kind.is_modify() || ev.kind.is_create() {
                let mut guard = last_fire.lock().unwrap();
                if guard.elapsed() >= Duration::from_millis(60) {
                    *guard = Instant::now();
                    let _ = proxy.send_event(AppEvent::FileReload);
                }
            }
        }
    })
    .ok()?;

    let _ = watcher.watch(md_path, RecursiveMode::NonRecursive);
    for p in css_paths {
        let _ = watcher.watch(p, RecursiveMode::NonRecursive);
    }
    Some(watcher)
}

struct PreviewApp {
    file_path: PathBuf,
    css_paths: Vec<PathBuf>,
    engine: PreviewEngine,
    doc: OfmDocument,
    opts: RenderOptions,
    scene: DocumentScene,
    generation: u64,
    scroll_y: f32,
    cursor_pos: (f32, f32),
    tile_cache: TileCache,
    window: Option<Rc<Window>>,
    surface: Option<softbuffer::Surface<Rc<Window>, Rc<Window>>>,
    shown: bool,
}

impl PreviewApp {
    fn window_title(&self) -> String {
        let fname = self
            .file_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("mdpreview");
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
        format!(
            "{fname} — mdpreview [{mode} | {theme} | {:.1}ms]",
            self.scene.stats.total_ms
        )
    }

    fn max_scroll(&self) -> f32 {
        (self.scene.display_list.total_height - self.opts.viewport.height).max(0.0)
    }

    fn clamp_scroll(&mut self) {
        self.scroll_y = self.scroll_y.clamp(0.0, self.max_scroll());
    }

    fn relayout(&mut self) {
        self.scene = self.engine.render_document(&self.doc, &self.opts);
        self.generation = self.generation.wrapping_add(1);
        self.clamp_scroll();
        if let Some(ref w) = self.window {
            w.set_title(&self.window_title());
            w.request_redraw();
        }
    }

    fn reload_from_disk(&mut self) {
        if let Ok(md) = std::fs::read_to_string(&self.file_path) {
            self.doc = self.engine.parse_document(&md, self.opts.strict_line_breaks);
        }
        self.opts.user_css = load_css_files(&self.css_paths);
        self.relayout();
    }

    fn redraw(&mut self) {
        let Some(window) = self.window.as_ref().cloned() else {
            return;
        };
        let phys = window.inner_size();
        if phys.width == 0 || phys.height == 0 {
            return;
        }
        let scale = window.scale_factor() as f32;
        let logical_w = phys.width as f32 / scale;
        let logical_h = phys.height as f32 / scale;

        if (logical_w - self.opts.viewport.width).abs() > 1.0
            || (logical_h - self.opts.viewport.height).abs() > 1.0
            || (scale - self.opts.viewport.scale).abs() > 0.01
        {
            self.opts.viewport.width = logical_w;
            self.opts.viewport.height = logical_h;
            self.opts.viewport.scale = scale;
            self.scene = self.engine.render_document(&self.doc, &self.opts);
            self.generation = self.generation.wrapping_add(1);
            self.clamp_scroll();
        }

        let Some(surface) = self.surface.as_mut() else {
            return;
        };
        let (Some(nw), Some(nh)) = (NonZeroU32::new(phys.width), NonZeroU32::new(phys.height)) else {
            return;
        };
        let _ = surface.resize(nw, nh);
        if let Ok(mut buffer) = surface.buffer_mut() {
            self.tile_cache.render_viewport_rgb32(
                &self.scene.display_list,
                self.generation,
                self.scroll_y,
                phys.width.min(u16::MAX as u32) as u16,
                phys.height.min(u16::MAX as u32) as u16,
                scale,
                &mut buffer,
            );
            let _ = buffer.present();
        }
        if !self.shown {
            window.set_visible(true);
            self.shown = true;
        }
    }

    fn handle_click(&mut self) {
        let doc_x = self.cursor_pos.0 as f64;
        let doc_y = (self.cursor_pos.1 + self.scroll_y) as f64;
        let pt = (doc_x, doc_y);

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
                            if let Some(&target_y) = self.scene.anchors.get(anchor) {
                                self.scroll_y = target_y;
                                self.clamp_scroll();
                                if let Some(ref w) = self.window {
                                    w.request_redraw();
                                }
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
        let attrs = Window::default_attributes()
            .with_title(self.window_title())
            .with_inner_size(LogicalSize::new(
                self.opts.viewport.width as f64,
                self.opts.viewport.height as f64,
            ))
            // Keep hidden until the first pre-rendered tile buffer has been presented
            .with_visible(false);

        let window = Rc::new(event_loop.create_window(attrs).expect("create window"));
        let context = softbuffer::Context::new(window.clone()).expect("softbuffer context");
        let surface = softbuffer::Surface::new(&context, window.clone()).expect("softbuffer surface");

        self.window = Some(window.clone());
        self.surface = Some(surface);
        // Immediately render first frame before revealing window
        self.redraw();
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::FileReload => self.reload_from_disk(),
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => self.redraw(),
            WindowEvent::Resized(_) => {
                if let Some(ref w) = self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let scale = self
                    .window
                    .as_ref()
                    .map_or(1.0, |w| w.scale_factor() as f32);
                self.cursor_pos = (position.x as f32 / scale, position.y as f32 / scale);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                self.handle_click();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let dy = match delta {
                    MouseScrollDelta::PixelDelta(p) => -p.y as f32,
                    MouseScrollDelta::LineDelta(_, y) => -y * 48.0,
                };
                self.scroll_y += dy;
                self.clamp_scroll();
                if let Some(ref w) = self.window {
                    w.request_redraw();
                }
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                let page = self.opts.viewport.height * 0.85;
                let mut need_redraw = false;
                let mut need_relayout = false;

                match event.logical_key.as_ref() {
                    Key::Named(NamedKey::Escape) | Key::Character("q") => {
                        event_loop.exit();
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
