---
title: mdpreview 原生排版与 Obsidian 方言测试样张
cssclasses:
  - showcase-doc
tags: [typography/knuth-plass, rust/native, obsidian]
author: Akira
---

# mdpreview 排版与 Obsidian 方言样张

本样张用于检验纯 Rust 原生渲染管线在中西文混排、Knuth-Plass 最优断行、CSS 自定义样式以及 Obsidian Flavored Markdown（OFM）扩展语法上的综合表现。%%这段隐藏注释在预览视图中应当完全不可见。%%

## 中西文混排与 Knuth-Plass 断行

在中文长段落排版中，传统贪心断行算法仅依据当前行剩余宽度做局部决策，往往在遇到长英文术语或连续全角标点时产生剧烈的字距波动与孤字寡行。依据《中文排版需求》（CLReq）规范，《标点挤压》、避头尾禁则与中西文自动弹性间距（例如在Rust引擎中接入Stylo与Taffy布局树）应当统一建模于动态规划目标函数中，使整段文字在视觉灰度上均匀协调。 ^kp-intro

Typography is the art and technique of arranging type to make written language legible, readable, and aesthetically balanced when displayed. By evaluating every legal breakpoint across the entire paragraph simultaneously—including Liang hyphenation for extraordinarily long internationalized technical terminology—the Knuth-Plass dynamic programming solver minimizes global spacing distortion and avoids isolated trailing orphan lines.

这段示例还包含 ==重点高亮文本==、**粗体强调**、*斜体文字*、~~删除线标记~~、`inline_code()`、快捷键 <kbd>Ctrl</kbd>+<kbd>C</kbd>、化学式 H<sub>2</sub>O 与 2<sup>10</sup>、<span style="color: #f7768e; font-weight: 700;">内联 HTML 样式</span>、数学表达式 $E = mc^2$、内部链接 [[渲染管线设计#显示列表|架构文档]]、嵌入引用 ![[benchmark.png|320x180]]、嵌套标签 #project/mdpreview/v2 以及一段行内脚注^[这是 Obsidian 专有的行内脚注语法，无需在文末手动编号。]。

> [!tip] Knuth-Plass 排版提示
> 在原生窗口中按 `p` 键可实时切换 Knuth-Plass 最优断行与传统贪心断行，按 `t` 键可即时切换暗色与亮色主题，按 `o` 键展开或收起目录大纲侧栏，拖选文字后按 `Ctrl+C` 可直接复制至剪贴板。

> [!warning]- 折叠 Callout 测试（默认收起）
> 展开后可见的嵌套说明内容：窗口在首帧呈现前即完成全量预排版并生成 Y 轴有序矢量显示列表。

<details open>
<summary>原生 html5ever 折叠块（点击可切换收起）</summary>
<p>此处内容直接由 <code>html5ever</code> 解析为真实 DOM 节点，并经由 <strong>Stylo</strong> 样式引擎完成级联计算与排版。</p>
</details>

## 任务列表与表格布局

- [ ] 阶段三：接入 `RaTeX` 原生公式与 `Merman` Mermaid 矢量渲染
- [/] 阶段二：验证 `two-face` 语法高亮、SVG 图标与社区 CSS 片段
- [-] 放弃高开销多进程 WebView 路线
- [x] 阶段一：打通 `Parley` 塑形与中西文 K-P 最优断行闭环

| 核心模块 | 底层依赖 | 核心职责 | 目标指标 |
| :--- | :---: | :--- | ---: |
| `mdpreview-ofm` | `pulldown-cmark` | OFM 偏移解析与语义 AST | < 2 ms |
| `mdpreview-kp` | `hypher` | 中西文 K-P 最优断行与标点挤压 | < 3 ms |
| `mdpreview-dom` | `stylo` + `taffy` + `parley` | CSS 级联、盒布局与文本塑形 | < 15 ms |
| `mdpreview-render` | `vello_cpu` + `usvg` | Y 轴显示列表、矢量 SVG 与瓦片缓存 | 120 Hz |

## 代码语法高亮与公式块

```rust
use mdpreview_kp::{InputAtom, KpConfig, KpResult};

/// 3-stage TeX fallback: pretolerance -> tolerance -> emergencystretch
pub fn solve_knuth_plass(atoms: &[InputAtom], width: f32, cfg: &KpConfig) -> KpResult {
    let items = build_kp_items(atoms, cfg, false);
    let label = "knuth-plass";
    run_dp(atoms, &items, width.max(1.0), cfg, cfg.pretolerance, 0.0, 1)
}
```

$$
d = (l + b)^2 + p^2, \quad b = \min\left(10000,\ \lfloor 100 |r|^3 + 0.5 \rfloor\right)
$$
