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

这段示例还包含 ==重点高亮文本==、**粗体强调**、*斜体文字*、~~删除线标记~~、`inline_code()`、数学表达式 $E = mc^2$、内部链接 [[渲染管线设计#显示列表|架构文档]]、嵌入引用 ![[benchmark.png|320x180]]、嵌套标签 #project/mdpreview/v1 以及一段行内脚注^[这是 Obsidian 专有的行内脚注语法，无需在文末手动编号。]。

> [!tip] Knuth-Plass 排版提示
> 在原生窗口中按 `p` 键可实时切换 Knuth-Plass 最优断行与传统贪心断行，按 `t` 键可即时切换暗色与亮色主题，点击下方折叠提示框标题可直接展开或收起内容。

> [!warning]- 折叠 Callout 测试（默认收起）
> 展开后可见的嵌套说明内容：窗口在首帧呈现前即完成全量预排版并生成 Y 轴有序矢量显示列表。

## 任务列表与表格布局

- [ ] 实现 Phase 2 完整 `html5ever` 原始 HTML 树注入
- [/] 验证 `Stylo` CSS 变量与社区 Obsidian 片段兼容性
- [-] 放弃高开销多进程 WebView 路线
- [x] 打通 `Parley` 塑形与中西文 K-P 最优断行闭环

| 核心模块 | 底层依赖 | 核心职责 | 目标指标 |
| :--- | :---: | :--- | ---: |
| `mdpreview-ofm` | `pulldown-cmark` | OFM 偏移解析与语义 AST | < 2 ms |
| `mdpreview-kp` | `hypher` | 中西文 K-P 最优断行与标点挤压 | < 3 ms |
| `mdpreview-dom` | `stylo` + `taffy` + `parley` | CSS 级联、盒布局与文本塑形 | < 15 ms |
| `mdpreview-render` | `vello_cpu` | Y 轴显示列表与瓦片分块栅格化 | 120 Hz |

## 代码块与公式块

```rust
pub fn solve_knuth_plass(atoms: &[InputAtom], line_width: f32, config: &KpConfig) -> KpResult {
    // 3-stage TeX fallback: pretolerance -> tolerance -> emergencystretch
    let items = build_kp_items(atoms, config, false);
    run_dp(atoms, &items, line_width, config, config.pretolerance, 0.0, 1)
}
```

$$
d = (l + b)^2 + p^2, \quad b = \min\left(10000,\ \lfloor 100 |r|^3 + 0.5 \rfloor\right)
$$
