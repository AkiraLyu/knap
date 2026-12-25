---
title: mdpreview Phase 4 — Canvas、PDF、Bases 与磁盘字体缓存样张
tags: [obsidian/bases, json-canvas, pdf, rust/typography]
---

# mdpreview 阶段四高级方言与性能样张

本页展示零浏览器内核下的全量高级 Obsidian 方言：原生 JSON Canvas 1.0 矢量图、基于 `hayro` 的指定页码 PDF 嵌入、Obsidian Bases YAML 查询与多视图（表格、看板、卡片）以及 `query` 嵌入式全文检索，同时全程由统一 `fontique` 与磁盘字体缓存加速。

## 原生 JSON Canvas 1.0 矢量渲染

![[engine_architecture.canvas]]

## 原生 `hayro` PDF 指定页码嵌入（Page 2）

通过 `![[typography_spec.pdf#page=2|640]]` 精确提取并 2x 光栅化多页 PDF 的第 2 页：

![[typography_spec.pdf#page=2|640]]

## Obsidian Bases 表格视图（含公式与列汇总）

![[Roadmap.base#研发总览表]]

## Obsidian Bases 看板视图（按 `status` 分组）

![[Roadmap.base#状态看板]]

## 内联 `base` 代码块卡片视图

```base
filters:
  and:
    - file.inFolder("notes")
    - priority >= 3
views:
  - type: cards
    name: 高优先级核心模块
    order:
      - file.name
      - module
      - status
      - priority
    sort:
      - property: priority
        direction: DESC
```

## Obsidian `query` 嵌入式检索块

```query
tag:#rust path:notes -Cycle
```
