---
title: Knuth-Plass 中西文断行引擎
module: mdpreview-kp
status: done
priority: 5
tags: [rust/typography, knuth-plass, clreq]
---

# Knuth-Plass 中西文最优断行

基于动态规划求解全局最小坏度路径，原生支持 CLReq 避头尾禁则、连续标点挤压、盘古之白弹性间距、行尾标点光学悬挂与 `hypher` 英文连字符断字。
