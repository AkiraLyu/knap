---
title: mdpreview Phase 3 — 原生公式、Mermaid 与 Vault 转嵌样张
tags: [obsidian/vault, latex, mermaid, knuth-plass]
---

# mdpreview 阶段三全原生富内容样张

![[pipeline_badge.svg|620]]

本笔记位于演示 Vault 根目录，自动加载 `.obsidian/snippets/vault_polish.css`，并通过纯 Rust 管线在**零浏览器进程**下一次性完成行内/块级 LaTeX 公式、Mermaid 矢量流程图以及 Vault 递归转嵌预排版。点击 [[Architecture|渲染管线笔记]]（或别名 [[PipelineSpec]]）即可跳转并按 `Backspace` / `[` 返回；缺失链接如 [[不存在的笔记]] 自动呈现 `.is-unresolved` 样式。

## 原生 LaTeX 数学排版（STIX Two Math 矢量轮廓）

行内公式与正文共享精确数学基线并参与 Knuth-Plass 断行，例如质能方程 $E = mc^2$、欧拉恒等式 $e^{i\pi} + 1 = 0$、高斯积分 $\int_{-\infty}^{\infty} e^{-x^2}\,dx = \sqrt{\pi}$ 以及范数 $\newcommand{\norm}[1]{\left\|#1\right\|}\norm{v}_2 = \sqrt{\sum_{i=1}^n v_i^2}$ 均可平滑融入中英文段落。

$$
\mathcal{L}(\theta) = -\frac{1}{N}\sum_{i=1}^{N} \left[ y_i \log \hat{y}_i + (1 - y_i) \log(1 - \hat{y}_i) \right] + \lambda \norm{\theta}_2^2
$$

## 原生 Mermaid 矢量流程图

```mermaid
flowchart LR
    A["OFM 语义树"] --> B["Vault 递归转嵌"]
    B --> C["latex-rust 公式"]
    B --> D["mermaid-rs 图表"]
    C --> E["Stylo + Taffy + K-P"]
    D --> E
    E --> F["vello_cpu 瓦片渲染"]
```

## Vault 标题级与块级递归转嵌

下方内容直接通过 `![[Architecture#显示列表]]` 与 `![[Architecture#^kp-formula]]` 经最短路径索引抽取并嵌入：

![[Architecture#显示列表]]

![[Architecture#^kp-formula]]

## 循环嵌入安全截断验证

![[CycleA]]
