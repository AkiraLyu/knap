# knap

[English](../README.md) · 简体中文

knap 是用 Rust 编写的原生 Markdown 预览器。你可以在桌面窗口中阅读本地笔记，也可以在没有图形界面的环境中将笔记导出为 PNG。窗口预览和图片导出共用同一套排版引擎，支持 Obsidian 扩展 Markdown 语法（Obsidian Flavored Markdown，简称 OFM）、英文断词和中英文混排，无需安装 Electron、Chromium 或系统 WebView。

## 快速开始

从 [GitHub Releases](https://github.com/AkiraLyu/knap/releases) 下载 Linux x86-64 压缩包，解压后在包内根目录运行以下命令。第一条命令打开[英文排版样例](typography.md)并显示大纲，第二条命令为[中文样例](../examples/showcase.md)加载自定义样式表并导出 PNG。

```bash
./knap docs/typography.md --lang en --toc
./knap examples/showcase.md --lang zh-CN --theme light \
  --css examples/custom_editorial.css --png-full --render-png sample.png
```

在窗口中按 `p` 可以对比 Knuth–Plass 断行和贪心断行的效果，按 `t` 切换主题，按 `q` 退出。阅读中文笔记时，可以安装 Noto Serif CJK SC 或 Noto Sans CJK SC 等中文字体。

## 界面语言

使用 `--lang zh-CN` 或 `--lang en` 指定命令行帮助、窗口状态、大纲和预览中自动生成的标签所用的语言。`zh` 是 `zh-CN` 的简写。PNG 导出沿用相同设置，笔记正文、自定义提示框标题、视图名称、链接目标和查询语句均保留原文。

```bash
./knap --lang en --help
./knap --lang zh-CN --help
KNAP_LANG=en ./knap examples/demo_vault/Index.md --toc
```

省略 `--lang` 时，knap 依次读取 `KNAP_LANG`、`LC_ALL`、`LC_MESSAGES` 和 `LANG`，采用第一个非空值。`zh_CN.UTF-8` 等中文区域设置对应简体中文，其他区域设置对应英文。四个变量均未设置时也使用英文。`--bench` 输出的字段名固定为英文，便于脚本读取。

## 笔记与笔记库

[示例笔记库](../examples/demo_vault/Index.md)包含数学公式、Mermaid 图表、笔记嵌入和一组用于演示循环检测的引用。点击 `[[PipelineSpec]]` 可以通过别名打开笔记，按 `Backspace` 返回原位置。[画布、PDF 和 Bases 样例](../examples/demo_vault/Phase4Showcase.md)还包含用于检索笔记的 `query` 代码块。

```bash
./knap examples/demo_vault/Phase4Showcase.md --toc
./knap examples/demo_vault/Roadmap.base
./knap examples/demo_vault/assets/engine_architecture.canvas
./knap examples/demo_vault/assets/typography_spec.pdf
```

knap 从当前文件所在的目录向上查找 `.obsidian`。文件位于笔记库之外时，knap 会根据双链、Bases 和查询等内容决定是否为文件所在的目录建立索引。如果笔记和附件分布在多个目录中，可以用 `--vault DIR` 指定它们的共同上级目录。`![[Architecture#显示列表]]` 按标题嵌入章节，`![[Architecture#^kp-formula]]` 按块标识符嵌入公式。笔记嵌入最多展开六层，遇到循环引用时停止展开。

| 内容 | 预览方式 |
| --- | --- |
| Markdown | 支持表格、`[/]` 和 `[x]` 等任务状态、删除线、脚注、代码高亮和可折叠的 HTML `<details>` |
| Obsidian 笔记 | 支持 YAML 属性、`cssclasses`、嵌套标签、`==高亮==`、`%%隐藏注释%%`、行内脚注、可折叠提示框、双链和嵌入 |
| 公式与图表 | 支持行内和独立成段的 LaTeX 公式、跨段落共享的 `\newcommand` 和 `\def` 宏、Mermaid 代码块及 JSON Canvas |
| 图片 | 支持本地 PNG、JPEG、WebP、GIF 和 SVG。将图片单独放在一个段落中即可显示图像 |
| PDF | 直接打开文件时最多显示前 12 页。嵌入时默认显示第 1 页，可用 `![[typography_spec.pdf#page=1-2]]` 指定页码范围 |
| Bases | 支持表格、卡片、列表和看板。直接打开 `.base` 文件时显示全部视图，`base` 代码块显示第一个视图。使用 `![[Roadmap.base#状态看板]]` 可以按名称选择视图 |
| 检索 | `query` 代码块会检索已建立索引的笔记。示例笔记库中的查询语句为 `tag:#rust path:notes -Cycle` |

## 样式与导出

knap 读取当前文件所属笔记库的 `.obsidian/appearance.json`，按 `enabledCssSnippets` 列表中的顺序加载 `.obsidian/snippets/` 下的样式片段，再按命令行中的顺序加载 `--css` 指定的样式表。`--vault` 只指定索引根目录，样式片段的查找起点始终是当前文件所在的目录。窗口会监视当前文档和已加载的样式表，文件变更后自动刷新预览。

```bash
./knap docs/typography.md --theme light --width 900 --scale 2 \
  --css examples/custom_editorial.css --png-full --render-png typography.png
```

`--zoom` 会改变文字可用的排版宽度，因而可能改变断行位置。`--scale` 控制 PNG 的像素倍率。默认只导出首屏，加上 `--png-full` 后按文档高度导出。输出高度上限为 8192 像素，正文宽度上限为 4096 像素，大纲侧栏最多另占 1024 像素。如果长笔记的底部被截断，可以降低 `--scale` 后重新导出。

[示例样式表](../examples/custom_editorial.css)通过笔记的 `cssclasses` 属性匹配 `.markdown-preview-view.showcase-doc`。在样式表中加入 `.showcase-doc { --kp-hyphenate: none; }` 可以关闭该笔记的英文断词。同一选择器下还可以用 `--kp-cjk-autospace` 控制中英文间距，用 `--kp-cjk-punct-trim` 控制标点挤压，用 `--kp-hanging-punctuation` 控制行尾标点悬挂。

## 命令行选项

| 选项 | 作用 |
| --- | --- |
| `--lang LANG` | 指定界面语言，可选 `en` 或 `zh-CN` |
| `--vault DIR` | 指定笔记和附件的索引根目录 |
| `--css FILE` | 加载额外的样式表，可重复指定 |
| `--no-snippets` | 跳过自动加载的样式片段，保留 `--css` 指定的样式表 |
| `--theme THEME` | 选择深色主题 `dark`（默认）或浅色主题 `light` |
| `--toc` | 在窗口或 PNG 中显示大纲侧栏 |
| `--width N`、`--height N` | 设置初始视口宽高，默认为 1040 × 780 逻辑像素 |
| `--zoom N` | 设置内容缩放倍数，默认为 1，超出 0.6–2.5 的值会调整至最近的边界值 |
| `--scale N` | 设置 PNG 像素倍率，默认为 1，最小为 0.5 |
| `--greedy` | 启动时使用贪心断行 |
| `--strict-line-breaks` | 将段落中的单个换行符显示为空格。默认在该处换行 |
| `--render-png FILE` | 写入 PNG 后退出，不打开窗口 |
| `--png-full` | 按文档高度导出 PNG，受输出尺寸上限约束 |
| `--bench` | 向标准错误输出启动耗时和排版统计。窗口模式下，计时截至事件循环启动前 |
| `-h`、`--help` / `-V`、`--version` | 显示帮助或版本号 |

## 窗口操作

| 操作 | 按键或手势 |
| --- | --- |
| 向下或向上滚动 | 滚轮、`↓` / `↑` 或 `j` / `k` |
| 向下或向上翻页 | `PageDown` / `PageUp` 或 `Space` / `b` |
| 跳到文首或文末 | `Home` / `End` 或 `g` / `G` |
| 切换大纲或跳到标题 | 按 `o` 切换大纲，点击大纲中的标题跳转 |
| 切换主题或断行算法 | `t` 切换主题，`p` 切换断行算法 |
| 放大、缩小或重置缩放 | `Ctrl+=`、`Ctrl+-`、`Ctrl+0` |
| 选择文本、词或行 | 拖动鼠标、双击或三击 |
| 复制选区 | `Ctrl+C` 或 `y` |
| 打开双链或切换折叠状态 | 点击双链、可折叠提示框的标题或 `<details>` 的摘要 |
| 在笔记间后退或前进 | `Alt+Left` / `Alt+Right` 或 `[` / `]`，`Backspace` 也能后退 |
| 重新加载当前文件和样式 | `r` |
| 清除选区或退出 | `Esc` 清除选区，无选区时退出。`q` 直接退出 |

## Linux 构建

使用支持 Edition 2024 的 Rust 稳定版工具链，在仓库根目录运行构建命令。项目的 Linux 持续集成环境在 Ubuntu 上安装以下软件包，其中包含示例所需的拉丁文字体和中日韩字体。

```bash
sudo apt-get update
sudo apt-get install -y clang lld pkg-config libfontconfig1-dev \
  libwayland-dev libxkbcommon-dev libx11-dev libxcb-shape0-dev \
  libxcb-xfixes0-dev fonts-dejavu-core fonts-noto-cjk
cargo test --workspace --locked
cargo build --release --locked --bin knap
./target/release/knap docs/typography.md --toc
```

从源码构建后，将示例命令中的 `./knap` 换成 `./target/release/knap`。测试构建时可以设置 `CARGO_PROFILE_DEV_DEBUG=0`，减少调试文件占用的磁盘空间。

## 工作区模块

| Crate | 职责 |
| --- | --- |
| `knap-app` | 命令行、原生窗口、导航历史、剪贴板与文件监视 |
| `knap-i18n` | 英文与简体中文标签、数量格式和诊断信息 |
| `knap-ofm` | 解析 Markdown，保留源文件偏移量并构建 Obsidian 语法树 |
| `knap-vault` | 解析路径和别名，展开递归嵌入，计算 Bases 视图并检索笔记 |
| `knap-math` | 展开 LaTeX 宏，使用 STIX Two Math 排版公式 |
| `knap-diagram` | 渲染 Mermaid、JSON Canvas 和 PDF 页面，为 SVG 查找字体 |
| `knap-dom` | 构建 DOM 和大纲，通过 Stylo 计算 CSS 级联，通过 Taffy 排列元素，通过 Parley 选择并定位字形 |
| `knap-kp` | Knuth–Plass 断行、贪心断行、中文标点禁则与英文断词 |
| `knap-render` | 显示列表、512 像素高的分块缓存、CPU 栅格化和 PNG 导出 |
