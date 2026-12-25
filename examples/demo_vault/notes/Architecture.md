---
title: 渲染管线与数学模型
aliases: [PipelineSpec]
module: mdpreview-render
status: done
priority: 5
tags: [rust/render, display-list]
---

# 渲染管线设计

本笔记通过 Obsidian 最短路径解析并被主笔记递归转嵌。

## 关键公式

Knuth-Plass 单行坏度与总坏度模型如下：

$$
d = (l + b)^2 + p^2, \quad b = \min\!\left(10000,\ \lfloor 100 |r|^3 + 0.5 \rfloor\right)
$$ ^kp-formula

## 显示列表

矢量显示列表按纵坐标区间排序，在视口查询阶段以 $O(\log N + K)$ 复杂度提取可见图元，结合 512 px 水平瓦片缓存稳定维持 120 Hz 滚动帧率。
