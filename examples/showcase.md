---
title: knap 中英文排版与 Obsidian 语法样例
cssclasses:
  - showcase-doc
tags: [typography/knuth-plass, rust/native, obsidian]
author: Akira
---

# knap 中英文排版与 Obsidian 语法样例

在窗口中按 `p` 切换 Knuth–Plass 断行与贪心断行。保持窗口宽度和缩放倍数不变，比较下方段落的英文断词位置、中文标点和末行长度。%%这段隐藏注释在预览中不可见。%%

## 中英文混排

在Rust项目中使用Markdown时，中英文之间即使没有手动输入空格，排版引擎也会根据字符类型调整间距。缩小窗口后，可以观察《中文排版需求》（CLReq）中的书名号和括号在行首、行尾的位置，以及连续全角标点之间的距离。 ^kp-intro

When a long word such as internationalization falls near the end of a line, a paragraph can wrap in several ways. The available width, the selected font, and the spacing between words all influence the final arrangement.

这段文字包含 ==高亮==、**粗体**、*斜体*、~~删除线~~、行内代码 `inline_code()`、快捷键 <kbd>Ctrl</kbd>+<kbd>C</kbd>、化学式 H<sub>2</sub>O、幂运算 2<sup>10</sup>、<span style="color: #f7768e; font-weight: 700;">自定义颜色</span>、行内公式 $E = mc^2$ 和嵌套标签 #project/knap/v2。点击 [[demo_vault/notes/Architecture#显示列表|显示列表]] 可以跳转到另一篇笔记的指定章节。^[按 Backspace 返回本页。]

> [!tip]
> 按 `o` 切换大纲侧栏，按 `t` 切换深色和浅色主题。拖动鼠标选择跨行文字后按 `Ctrl+C` 复制，排版时自动插入的换行和连字符不会进入剪贴板。

> [!warning]- 可折叠提示框
> 类型标记 `[!warning]` 后的减号使提示框默认收起。点击提示框标题可以展开或收起正文。

<details open>
<summary>HTML 折叠内容</summary>
<p>这个块使用 <code>details</code> 和 <code>summary</code> 元素，<code>open</code> 属性让它在打开文档时展开。</p>
</details>

## 本地图片

![[demo_vault/assets/pipeline_badge.svg|620]]

## 任务状态与表格

- [ ] 在窄窗口中查看英文断词
- [/] 对比两种断行算法
- [-] 手动插入断词连字符
- [x] 加载中英文混排样例

| 模块 | 依赖库 | 职责 |
| :--- | :---: | ---: |
| `knap-ofm` | `pulldown-cmark` | 解析 Markdown |
| `knap-kp` | `hypher` | 计算断行位置和英文断词点 |
| `knap-dom` | `stylo`、`taffy`、`parley` | 计算样式、布局和字形位置 |
| `knap-render` | `vello_cpu`、`usvg` | 渲染显示列表并缓存分块图像 |

## 代码高亮与公式

```rust
use knap_kp::{InputAtom, KpConfig, solve_knuth_plass};

pub fn line_count(atoms: &[InputAtom], width: f32) -> usize {
    let result = solve_knuth_plass(atoms, width, &KpConfig::default());
    result.lines.len()
}
```

$$
\int_{-\infty}^{\infty} e^{-x^2}\,dx = \sqrt{\pi}
$$
