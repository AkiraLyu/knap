---
title: knap 公式、图表与笔记嵌入
tags: [obsidian/vault, latex, mermaid, knuth-plass]
---

# 公式、图表与笔记嵌入

![[pipeline_badge.svg|620]]

点击 [[Architecture|渲染管线笔记]] 或别名 [[PipelineSpec]] 可以打开同一篇笔记，按 `Backspace` 或 `[` 返回原位置。knap 会为 [[不存在的笔记]] 这类找不到目标的链接添加 `.is-unresolved` 样式类。

当前笔记库启用了 `.obsidian/snippets/vault_polish.css`。加上 `--no-snippets` 重新打开本页，可以对比嵌入笔记左侧边框的宽度。

## LaTeX 公式

行内公式会与正文一起断行。质能方程 $E = mc^2$、欧拉恒等式 $e^{i\pi} + 1 = 0$、高斯积分 $\int_{-\infty}^{\infty} e^{-x^2}\,dx = \sqrt{\pi}$ 都可以放在段落中。范数 $\newcommand{\norm}[1]{\left\|#1\right\|}\norm{v}_2 = \sqrt{\sum_{i=1}^n v_i^2}$ 定义了宏 `\norm`，下方的独立公式也可以使用这个宏。

$$
\mathcal{L}(\theta) = -\frac{1}{N}\sum_{i=1}^{N} \left[ y_i \log \hat{y}_i + (1 - y_i) \log(1 - \hat{y}_i) \right] + \lambda \norm{\theta}_2^2
$$

## Mermaid 流程图

```mermaid
flowchart LR
    A["OFM 语义树"] --> B["展开嵌入笔记"]
    B --> C["latex-rust 公式"]
    B --> D["Mermaid 图表"]
    C --> E["Stylo + Taffy + K-P"]
    D --> E
    E --> F["vello_cpu 瓦片渲染"]
```

## 章节与块引用

`![[Architecture#显示列表]]` 按标题引用章节，`![[Architecture#^kp-formula]]` 按块标识符引用同一篇笔记中的公式。

![[Architecture#显示列表]]

![[Architecture#^kp-formula]]

## 循环引用

`CycleA` 和 `CycleB` 相互引用。knap 检测到同一条嵌入路径再次出现时，会停止展开并在嵌入位置显示提示。

![[CycleA]]
