use std::ffi::OsString;
use std::path::PathBuf;

use clap::error::{ContextKind, ErrorKind};
use clap::{Arg, ArgAction, Command, CommandFactory, FromArgMatches, Parser, ValueEnum};
use knap_i18n::Locale;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ThemeArg {
    Dark,
    Light,
}

#[derive(Parser, Debug)]
#[command(
    name = "knap",
    version,
    about = "Preview Markdown, Obsidian Bases, JSON Canvas and PDF files in a native window or export a PNG",
    after_help = "Examples\n  knap note.md --toc\n  knap note.md --theme light --png-full --render-png note.png"
)]
pub struct Cli {
    /// Local .md, .base, .canvas or .pdf file
    pub file: PathBuf,

    /// Language for help and preview labels (en or zh-CN). Defaults to KNAP_LANG or the system locale
    #[arg(long, value_parser = parse_language)]
    lang: Option<Locale>,

    /// Index this vault instead of looking for an enclosing .obsidian directory
    #[arg(long, value_name = "DIR")]
    pub vault: Option<PathBuf>,

    /// Apply a stylesheet after vault snippets. Repeat to load more files in order
    #[arg(long = "css", value_name = "FILE")]
    pub css_files: Vec<PathBuf>,

    /// Skip the CSS snippets enabled in the vault
    #[arg(long)]
    pub no_snippets: bool,

    /// Color theme
    #[arg(long, value_enum, default_value = "dark")]
    pub theme: ThemeArg,

    /// Show the outline sidebar in the window or PNG
    #[arg(long)]
    pub toc: bool,

    /// Initial viewport width in logical pixels
    #[arg(long, default_value_t = 1040)]
    pub width: u32,

    /// Initial viewport height in logical pixels
    #[arg(long, default_value_t = 780)]
    pub height: u32,

    /// PNG pixel scale (minimum 0.5)
    #[arg(long, value_parser = parse_factor, default_value_t = 1.0)]
    pub scale: f32,

    /// Content zoom, clamped to 0.6–2.5
    #[arg(long, value_parser = parse_factor, default_value_t = 1.0)]
    pub zoom: f32,

    /// Use greedy wrapping instead of Knuth–Plass line breaking
    #[arg(long)]
    pub greedy: bool,

    /// Treat single newlines as CommonMark soft breaks
    #[arg(long)]
    pub strict_line_breaks: bool,

    /// Write a PNG without opening a window
    #[arg(long, value_name = "FILE")]
    pub render_png: Option<PathBuf>,

    /// Export the document height instead of the viewport, up to 8192 output pixels
    #[arg(long)]
    pub png_full: bool,

    /// Print startup timings and layout statistics to stderr
    #[arg(long)]
    pub bench: bool,
}

fn parse_factor(value: &str) -> Result<f32, &'static str> {
    value
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or("expected a finite number")
}

fn parse_language(tag: &str) -> Result<Locale, &'static str> {
    match tag.to_ascii_lowercase().replace('_', "-").as_str() {
        "en" | "en-us" | "en-gb" => Ok(Locale::En),
        "zh" | "zh-cn" | "zh-hans" => Ok(Locale::ZhCn),
        _ => Err("choose en or zh-CN"),
    }
}

fn environment_locale() -> Locale {
    let tag = ["KNAP_LANG", "LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|value| !value.trim().is_empty())
        .unwrap_or_default();
    match tag.trim().split(['-', '_', '.', '@']).next() {
        Some(lang) if lang.eq_ignore_ascii_case("zh") => Locale::ZhCn,
        _ => Locale::En,
    }
}

// clap can exit on --help before returning matches, even if --lang comes later.
// Leave validation, non-UTF-8 paths and everything after '--' to clap.
fn help_locale(args: &[OsString]) -> Locale {
    let mut args = args.iter().skip(1).take_while(|arg| *arg != "--");
    while let Some(arg) = args.next() {
        let value = if arg == "--lang" {
            args.next().and_then(|s| s.to_str())
        } else {
            arg.to_str().and_then(|s| s.strip_prefix("--lang="))
        };
        if let Some(lang) = value.and_then(|v| parse_language(v).ok()) {
            return lang;
        }
    }
    environment_locale()
}

fn localized_command(locale: Locale) -> Command {
    let command = Cli::command();
    if locale == Locale::En {
        return command;
    }

    command
        .about("在原生窗口中预览 Markdown、Obsidian Bases、JSON Canvas 和 PDF 文件，或导出 PNG 图片")
        .override_usage("knap [选项] <FILE>")
        .help_template("{about}\n\n用法\n  {usage}\n\n参数\n{positionals}\n\n选项\n{options}{after-help}\n")
        .after_help("示例\n  knap note.md --toc\n  knap note.md --theme light --png-full --render-png note.png")
        .disable_help_flag(true)
        .disable_version_flag(true)
        .hide_possible_values(true)
        .mut_args(|arg| {
            let help = match arg.get_id().as_str() {
                "file" => "本地 .md、.base、.canvas 或 .pdf 文件",
                "lang" => "指定帮助和预览标签的语言（en 或 zh-CN），默认使用 KNAP_LANG 或系统语言",
                "vault" => "指定笔记库的索引根目录，默认向上查找 .obsidian 目录",
                "css_files" => "在笔记库样式片段之后加载样式表，可重复指定，按顺序生效",
                "no_snippets" => "跳过笔记库中启用的 CSS 片段",
                "theme" => "选择深色主题 dark（默认）或浅色主题 light",
                "toc" => "在窗口或 PNG 中显示大纲侧栏",
                "width" => "初始视口宽度，单位为逻辑像素，默认 1040",
                "height" => "初始视口高度，单位为逻辑像素，默认 780",
                "scale" => "PNG 像素倍率，最小为 0.5，默认 1",
                "zoom" => "内容缩放倍数，范围为 0.6–2.5，默认 1",
                "greedy" => "使用贪心断行，默认使用 Knuth–Plass 断行",
                "strict_line_breaks" => "按 CommonMark 规则将单个换行符视为软换行",
                "render_png" => "直接导出 PNG，不打开窗口",
                "png_full" => "按文档高度导出 PNG，输出高度最多为 8192 像素",
                "bench" => "向标准错误输出启动耗时和排版统计",
                _ => return arg,
            };
            let takes_values = arg.get_action().takes_values();
            arg.help(help).hide_default_value(takes_values)
        })
        .arg(Arg::new("help").short('h').long("help").action(ArgAction::Help).help("显示帮助"))
        .arg(Arg::new("version").short('V').long("version").action(ArgAction::Version).help("显示版本号"))
}

fn chinese_error(err: &clap::Error) -> String {
    let context = |key| err.get(key).map(ToString::to_string).unwrap_or_default();
    let arg = context(ContextKind::InvalidArg);
    let value = context(ContextKind::InvalidValue);
    let mut message = match err.kind() {
        ErrorKind::MissingRequiredArgument => format!("缺少必填参数 {arg}"),
        ErrorKind::UnknownArgument => format!("无法识别参数 {arg}"),
        ErrorKind::ArgumentConflict => format!("参数 {arg} 重复或与其他参数冲突"),
        ErrorKind::InvalidValue if value.is_empty() => format!("请为 {arg} 指定一个值"),
        ErrorKind::InvalidValue | ErrorKind::ValueValidation => {
            format!("{arg} 的值无效（{value}）")
        }
        ErrorKind::TooManyValues => format!("{arg} 的值过多（{value}）"),
        _ => return err.to_string(),
    };
    if matches!(
        err.kind(),
        ErrorKind::InvalidValue | ErrorKind::ValueValidation
    ) {
        let valid = context(ContextKind::ValidValue);
        if arg.starts_with("--lang") {
            message.push_str("，可选值为 en、zh-CN");
        } else if err.kind() == ErrorKind::ValueValidation
            && (arg.starts_with("--scale") || arg.starts_with("--zoom"))
        {
            message.push_str("，请输入有限数值");
        } else if !valid.is_empty() {
            message.push_str(&format!("，可选值为 {valid}"));
        }
    }
    if let Some(suggestion) = err.get(ContextKind::SuggestedArg) {
        message.push_str(&format!("，请尝试 {suggestion}"));
    }
    format!("错误：{message}\n\n用法\n  knap [选项] <FILE>\n\n运行 knap --help 查看帮助。")
}

pub fn parse() -> (Cli, Locale) {
    let args: Vec<_> = std::env::args_os().collect();
    let locale = help_locale(&args);
    let cli = localized_command(locale)
        .try_get_matches_from(args)
        .and_then(|matches| Cli::from_arg_matches(&matches))
        .unwrap_or_else(|err| {
            if locale == Locale::ZhCn && err.use_stderr() {
                eprintln!("{}", chinese_error(&err));
                std::process::exit(err.exit_code());
            }
            err.exit()
        });
    let locale = cli.lang.unwrap_or(locale);
    (cli, locale)
}
