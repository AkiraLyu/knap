# knap

English · [简体中文](docs/README.zh-CN.md)

knap is a native Markdown previewer written in Rust. Open a local note in a desktop window or export it to a PNG without a display server. Both modes support Obsidian Flavored Markdown (OFM), English hyphenation, and mixed Chinese and Latin text. It runs without Electron, Chromium, or a system WebView.

## Quick start

Unpack the Linux x86-64 archive from [GitHub Releases](https://github.com/AkiraLyu/knap/releases) and run the following commands from the extracted directory. The first command opens the [English typography sample](docs/typography.md) with an outline. The second exports the [Chinese sample](examples/showcase.md) with a custom stylesheet.

```bash
./knap docs/typography.md --lang en --toc
./knap examples/showcase.md --lang zh-CN --theme light \
  --css examples/custom_editorial.css --png-full --render-png sample.png
```

Press `p` to compare Knuth–Plass line breaking with greedy wrapping, `t` to change themes, and `q` to quit. For Chinese text, install a font such as Noto Serif CJK SC or Noto Sans CJK SC.

## Interface language

Use `--lang en` or `--lang zh-CN` to set the language of command-line help, window status, the outline, and labels generated in the preview and PNG. `zh` is a shorthand for `zh-CN`. Note text, custom callout titles, view names, links, and queries keep their original spelling.

```bash
./knap --lang en --help
./knap --lang zh-CN --help
KNAP_LANG=en ./knap examples/demo_vault/Index.md --toc
```

Without `--lang`, knap uses the first nonempty value of `KNAP_LANG`, `LC_ALL`, `LC_MESSAGES`, and `LANG`, in that order. Chinese locales such as `zh_CN.UTF-8` select Simplified Chinese. knap uses English for other locales or when all four variables are unset. The keys in `--bench` output stay in English in both languages.

## Notes and vaults

The [demo vault](examples/demo_vault/Index.md) includes formulas, Mermaid diagrams, note embeds, and an intentional circular reference. Follow `[[PipelineSpec]]` to open a note by its alias, then press `Backspace` to return. The [Canvas, PDF, and Bases sample](examples/demo_vault/Phase4Showcase.md) also includes a fenced `query` block.

```bash
./knap examples/demo_vault/Phase4Showcase.md --toc
./knap examples/demo_vault/Roadmap.base
./knap examples/demo_vault/assets/engine_architecture.canvas
./knap examples/demo_vault/assets/typography_spec.pdf
```

knap searches parent directories for `.obsidian`. Outside a vault, it can index the document’s directory for wikilinks, Bases, and queries. Use `--vault DIR` to include notes and attachments in other folders under a common root. Note embeds can target a heading or block, as in `![[Architecture#显示列表]]` and `![[Architecture#^kp-formula]]`. Expansion stops at a cycle or six nested note embeds.

| Content | Preview behavior |
| --- | --- |
| Markdown | Tables, task states such as `[/]` and `[x]`, strikethrough, footnotes, syntax highlighting, and collapsible HTML `<details>` |
| Obsidian notes | YAML properties, `cssclasses`, nested tags, `==highlights==`, `%%comments%%`, inline footnotes, foldable callouts, wikilinks, and embeds |
| Math and diagrams | Inline and display LaTeX, shared `\newcommand` and `\def` macros, Mermaid blocks, and JSON Canvas |
| Images | Local PNG, JPEG, WebP, GIF, and SVG files. Place an image in its own paragraph to render it as a figure |
| PDFs | Opening a PDF directly shows up to 12 pages, starting at page 1. An embed defaults to page 1 and accepts a range such as `![[typography_spec.pdf#page=1-2]]` |
| Bases | Open a `.base` file to see all table, card, list, and kanban views. A fenced `base` block shows the first view. Use `![[Roadmap.base#状态看板]]` to select a named view |
| Search | A fenced `query` block searches indexed notes. Try `tag:#rust path:notes -Cycle` in the demo vault |

## Styles and export

knap reads `enabledCssSnippets` from the enclosing vault’s `.obsidian/appearance.json` and loads the files from `.obsidian/snippets/` in the listed order. It then applies each `--css` file in command-line order. Snippet discovery starts at the open file even when `--vault` points elsewhere. The window reloads the current document and its stylesheets when they change.

```bash
./knap docs/typography.md --theme light --width 900 --scale 2 \
  --css examples/custom_editorial.css --png-full --render-png typography.png
```

`--zoom` changes the space available for text and can change line breaks. `--scale` changes the pixel density of the PNG. Without `--png-full`, the export shows the first viewport. The output is limited to 8192 pixels in height, 4096 pixels for the document width, and 1024 additional pixels for the outline. Reduce `--scale` if the bottom of a long note is clipped.

The [sample stylesheet](examples/custom_editorial.css) targets `.markdown-preview-view.showcase-doc` through the note’s `cssclasses` property. To disable English hyphenation for that note, add `.showcase-doc { --kp-hyphenate: none; }` to the stylesheet. The same selector can control mixed-script spacing with `--kp-cjk-autospace`, punctuation compression with `--kp-cjk-punct-trim`, and hanging punctuation with `--kp-hanging-punctuation`.

## Command-line options

| Option | Effect |
| --- | --- |
| `--lang LANG` | Set the interface language to `en` or `zh-CN` |
| `--vault DIR` | Set the root for indexing notes and attachments |
| `--css FILE` | Load an additional stylesheet. Repeat for more files |
| `--no-snippets` | Skip automatic snippet loading and keep explicit `--css` files |
| `--theme THEME` | Choose `dark` (default) or `light` |
| `--toc` | Include the outline in the window or PNG |
| `--width N`, `--height N` | Set the initial viewport in logical pixels. Defaults to 1040 × 780 |
| `--zoom N` | Set content zoom. Defaults to 1 and is clamped to 0.6–2.5 |
| `--scale N` | Set PNG pixel density. Defaults to 1 with a minimum of 0.5 |
| `--greedy` | Start with greedy line wrapping |
| `--strict-line-breaks` | Render a single newline within a paragraph as a space. The default starts a new line |
| `--render-png FILE` | Write the PNG and exit without opening a window |
| `--png-full` | Use the document height for PNG export, subject to the output limits |
| `--bench` | Print startup timings and layout counts to stderr. Window timings end before the event loop starts |
| `-h`, `--help` / `-V`, `--version` | Print help or the version number |

## Window controls

| Action | Keys or gesture |
| --- | --- |
| Scroll down or up | Mouse wheel, `↓` / `↑`, or `j` / `k` |
| Page down or up | `PageDown` / `PageUp` or `Space` / `b` |
| Jump to the top or bottom | `Home` / `End` or `g` / `G` |
| Toggle the outline and jump to a heading | Press `o` to toggle the outline. Click a heading to jump to it |
| Change theme or line breaking | `t` for theme, `p` for line breaking |
| Zoom in, out, or reset | `Ctrl+=`, `Ctrl+-`, `Ctrl+0` |
| Select text, a word, or a line | Drag, double-click, or triple-click |
| Copy the selection | `Ctrl+C` or `y` |
| Follow a wikilink or toggle a fold | Click the link, foldable callout title, or `<details>` summary |
| Go back or forward between notes | `Alt+Left` / `Alt+Right` or `[` / `]`. `Backspace` also goes back |
| Reload the current file and styles | `r` |
| Clear the selection or quit | `Esc` clears a selection and quits when none is active. `q` always quits |

## Linux build

Use a current stable Rust toolchain with Edition 2024 support. Run the build commands from the repository root. The Linux CI build uses the following packages on Ubuntu. The fonts cover Latin and CJK text in the samples.

```bash
sudo apt-get update
sudo apt-get install -y clang lld pkg-config libfontconfig1-dev \
  libwayland-dev libxkbcommon-dev libx11-dev libxcb-shape0-dev \
  libxcb-xfixes0-dev fonts-dejavu-core fonts-noto-cjk
cargo test --workspace --locked
cargo build --release --locked --bin knap
./target/release/knap docs/typography.md --toc
```

For a source build, use `./target/release/knap` in place of `./knap` in the examples above. Set `CARGO_PROFILE_DEV_DEBUG=0` for the test build to reduce the size of debug artifacts.

## Workspace

| Crate | Responsibility |
| --- | --- |
| `knap-app` | Command line, native window, navigation history, clipboard, and file watching |
| `knap-i18n` | English and Simplified Chinese labels, counts, and diagnostics |
| `knap-ofm` | Markdown parsing, source offsets, and the Obsidian syntax tree |
| `knap-vault` | Path and alias lookup, recursive note embeds, Bases evaluation, and search |
| `knap-math` | LaTeX macro expansion and STIX Two Math typesetting |
| `knap-diagram` | Mermaid, JSON Canvas, PDF pages, and SVG font lookup |
| `knap-dom` | DOM construction, Stylo CSS cascade, Taffy layout, Parley text shaping, and outline |
| `knap-kp` | Knuth–Plass and greedy line breaking, CJK punctuation rules, and English hyphenation |
| `knap-render` | Display list, 512-pixel tile cache, CPU rasterization, and PNG export |
