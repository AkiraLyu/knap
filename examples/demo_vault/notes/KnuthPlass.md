---
title: Knuth-Plass 中西文断行引擎
module: knap-kp
status: done
priority: 5
tags: [rust/typography, knuth-plass, clreq]
---

# Knuth-Plass 中西文最优断行

Knuth–Plass 算法用动态规划选择整段文字的断行位置。排版中文时，引擎会限制部分标点在行首或行尾出现，并调整相邻标点和中英文之间的间距。排版英文时，如果整词断行无法满足行宽要求，引擎可以使用 `hypher` 提供的英文断词点。
