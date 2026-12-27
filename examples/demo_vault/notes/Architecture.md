---
title: 渲染管线与数学模型
aliases: [PipelineSpec]
module: knap-render
status: done
priority: 5
tags: [rust/render, display-list]
---

# 渲染管线设计

在笔记库首页，`[[Architecture]]` 通过文件名指向本页，`[[PipelineSpec]]` 则通过 YAML 属性 `aliases` 中的别名指向本页。

## 关键公式

采用两端对齐时，设 $r$ 为行内空白的伸缩比例，$l$ 为基础行惩罚，$p$ 为断点惩罚。对于断点惩罚非负且未强制换行的情况，单行坏度 $b$ 和基础代价 $d$ 按下式计算。求解器还会考虑相邻行的松紧差异、连续断词和过短的末行。

$$
b = \min\left(10000, 100 |r|^3\right), \quad d = (l + b)^2 + p^2
$$ ^kp-formula

## 显示列表

显示列表按纵坐标为绘制指令建立索引。滚动时，渲染器筛选与视口相交的指令，按原始绘制顺序绘制内容，并复用已缓存的图像块。每个图像块高 512 像素。
