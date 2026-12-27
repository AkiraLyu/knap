---
title: knap 画布、PDF 与笔记库查询
tags: [obsidian/bases, json-canvas, pdf, rust/typography]
---

# 画布、PDF 与笔记库查询

画布和 PDF 来自笔记库的 `assets/` 目录。表格和看板共用 `Roadmap.base` 中的视图定义，卡片和检索结果则由本页的 `base` 和 `query` 代码块生成。

## JSON Canvas 画布

![[engine_architecture.canvas]]

## PDF 指定页码

`![[typography_spec.pdf#page=2|640]]` 指定第 2 页，显示宽度为 640 逻辑像素。PDF 中的耗时图表属于示例文件的内容。要查看本机的排版耗时，请在启动时添加 `--bench`。

![[typography_spec.pdf#page=2|640]]

## 表格与列汇总

![[Roadmap.base#研发总览表]]

## 按状态分组的看板

![[Roadmap.base#状态看板]]

## 高优先级卡片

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

## 笔记检索

```query
tag:#rust path:notes -Cycle
```
