# knap

`knap` 是使用纯 Rust 编写的轻量级原生 Markdown 预览器，无需 Electron、Chromium 或系统 WebView。引擎在窗口显示前一次性完成解析、样式级联、盒模型布局与中西文 Knuth-Plass 最优断行，产出按纵坐标索引的矢量显示列表并经由分块瓦片缓存驱动高刷新率阅读，完整覆盖 Obsidian Flavored Markdown（OFM）核心与扩展方言，支持通过标准 CSS 及 Obsidian CSS 片段定制外观。

## 核心特性

- **书籍级中西文排版（`knap-kp`）**：采用动态规划求解全局最小坏度断行路径，内建 CLReq 避头尾禁则、连续全角标点挤压、中西文盘古之白弹性间距、行尾标点光学悬挂与 `hypher` 英文连字符断字，并在窄栏场景自动切换三阶段回退策略。
- **完整 CSS 级联与 Obsidian 样式兼容（`knap-dom`）**：底层直接组合 `Stylo 0.26`、`stylo_taffy`、`Taffy 0.17` 与 `Parley 0.14`，原生输出与 Obsidian 阅读视图一致的 DOM 结构、CSS 变量与类名；自动向上探测 `.obsidian/appearance.json` 加载启用的 `.obsidian/snippets/*.css` 片段，并支持命令行 `--css` 叠加与热重载。
- **完整 Obsidian 文档方言（`knap-ofm`、`knap-dom`）**：支持 YAML Frontmatter 属性面板与 `cssclasses`、可交互折叠的 13 类内置 Lucide 矢量图标 Callouts、高亮 `==`、隐藏注释 `%%`、嵌套标签、块标识符 `^block-id`、行内脚注 `^[...]`、自定义任务复选框（`[ ]` / `[/]` / `[-]` / `[x]` / `[?]`）、`html5ever` 原始 HTML（含 `<details>` 交互折叠）以及基于纯 Rust `two-face` 的语义 CSS 代码高亮。
- **零浏览器原生富内容（`knap-math`、`knap-diagram`）**：内置 STIX Two Math 字形数据的 `latex-rust` 数学排版引擎（支持跨段落 `\newcommand` / `\def` 宏共享与行内精确基线对齐）、纯 Rust `mermaid-rs-renderer` 矢量图表、JSON Canvas 1.0 矢量渲染、基于 `hayro` 的多页与指定页码 PDF 嵌入渲染，以及本地 PNG / JPEG / WebP / GIF / SVG 嵌入；全部 SVG 文本通过持久化磁盘缓存的统一 `fontique` 解析器轮廓化。
- **Vault 索引、Bases 视图与检索（`knap-vault`）**：并行建立最短路径、相对路径与 `aliases` 索引，支持笔记、标题与块级递归转嵌及循环引用安全截断；内置纯 Rust Obsidian Bases YAML 查询与表达式引擎（支持 `filters`、`formulas`、`sort`、`groupBy`、`summaries` 与 `table` / `cards` / `list` / `kanban` 四类视图投影）以及 `query` 嵌入式全文检索块。
- **原生桌面交互（`knap-render`、`knap-app`）**：基于 `winit`、`softbuffer` 与 `vello_cpu` 提供无闪烁预排版启动、512 px 水平条带瓦片缓存、鼠标拖选与双击/三击选词选行、Wayland/X11 剪贴板复制、实时缩放重排、目录大纲侧栏、内部双链跳转与历史前进后退以及 `notify` 文件热重载。

## 架构拓扑

| Crate | 核心职责 |
| :--- | :--- |
| `crates/knap-ofm` | CommonMark / GFM / OFM 偏移保留解析器与语义 AST |
| `crates/knap-kp` | 中西文 Box-Glue-Penalty 模型、CLReq 禁则挤压、`hypher` 断字与 K-P 求解器 |
| `crates/knap-vault` | Vault 最短路径索引、递归转嵌展开、Obsidian Bases 求值器与 `query` 检索 |
| `crates/knap-math` | LaTeX 宏预处理与纯 Rust STIX Two Math 矢量排版 |
| `crates/knap-diagram` | Mermaid 矢量渲染、JSON Canvas 1.0 渲染、`hayro` PDF 渲染与磁盘缓存 `fontique` 解析器 |
| `crates/knap-dom` | OFM / `html5ever` DOM 构建、`Stylo` 级联、`Taffy` 布局、`Parley` 塑形与 TOC 面板 |
| `crates/knap-render` | Y 轴区间索引 `DisplayList`、512 px `TileCache`、`vello_cpu` 栅格化与 PNG 导出 |
| `crates/knap-app` | CLI 入口、`winit` + `softbuffer` 窗口事件循环、选区复制、内链历史与热重载 |

## 构建与运行

需要 Rust 工具链（Edition 2024）与 Linux `fontconfig` 开发库。

```bash
# 运行全工作区单元测试与集成测试
cargo test --workspace

# 编译体积优化后的单二进制 Release 版本
cargo build --release --bin knap

# 打开 Markdown 笔记并显示左侧目录大纲
./target/release/knap examples/demo_vault/Index.md --toc

# 直接打开独立 .base / .canvas / .pdf 文件
./target/release/knap examples/demo_vault/Roadmap.base
./target/release/knap examples/demo_vault/assets/engine_architecture.canvas
./target/release/knap examples/demo_vault/assets/typography_spec.pdf

# 叠加自定义 CSS 样式表并采用亮色主题导出 2x 高分屏全长 PNG
./target/release/knap examples/showcase.md --theme light --css examples/custom_editorial.css --scale 2.0 --png-full --render-png out.png
```

## 常用选项与快捷键

| 命令行参数 | 说明 |
| :--- | :--- |
| `--vault <DIR>` | 显式指定 Obsidian Vault 根目录（省略时自动向上探测 `.obsidian`） |
| `--css <FILE>` | 叠加额外 CSS 样式表或 Obsidian CSS 片段（可重复指定） |
| `--no-snippets` | 禁用自动加载 Vault 下 `.obsidian/snippets/*.css` |
| `--theme <dark\|light>` | 切换内置暗色或亮色主题（默认 `dark`） |
| `--toc` | 启动时显示左侧目录大纲侧栏 |
| `--greedy` | 切换至基线贪心断行算法以对比 Knuth-Plass 排版差异 |
| `--strict-line-breaks` | 使用 CommonMark 严格换行替代 Obsidian 默认单换行 |
| `--render-png <FILE>` | 无头预排版并直接导出 PNG（配合 `--png-full` 与 `--scale` 使用） |
| `--bench` | 向标准错误输出各管线阶段精确耗时与排版统计 |

窗口快捷键：`j` / `k` / 滚轮 / `PageUp` / `PageDown` / `g` / `G` 滚动阅读，`o` 切换目录大纲侧栏，`t` 切换暗亮主题，`Ctrl+=` / `Ctrl+-` / `Ctrl+0` 调整缩放倍率，鼠标左键拖选（双击选词、三击选行）后按 `Ctrl+C` 或 `y` 复制，左键点击 Callout / `<details>` 标题折叠展开，点击 `[[Wikilink]]` 跳转笔记并按 `Alt+Left` / `Backspace` / `[` 返回、`Alt+Right` / `]` 前进，`r` 强制重载，`Esc` 清除选区或退出。
