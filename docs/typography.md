---
title: Paragraph layout in knap
cssclasses: [showcase-doc]
tags: [typography, markdown]
---

# Paragraph layout in knap

Open this note in knap, narrow the window, and press `p` to switch between Knuth–Plass and greedy wrapping. The title bar shows `K-P` or `Greedy` in English. Keep the window width and zoom fixed while comparing the results.

## English line breaks

A narrow column leaves little room for a long word near the end of a line. Moving that word to the next line changes the space available for everything that follows. In a paragraph about internationalization, typography, and accessibility, a different break in the opening sentence can change the length of the final line.

Greedy wrapping fits text one line at a time. Knuth–Plass considers combinations of breaks across the paragraph. It first tries to fit the text without hyphenation. If that fails, it can use English hyphenation patterns and then allow more space between words. The selected breaks depend on font metrics and available width.

> [!tip]
> Select a sentence that wraps across lines and press `Ctrl+C`. Line breaks and hyphens added by the layout engine are omitted from the copied text.

## Mixed scripts

The phrase 在Rust项目中使用Markdown places Latin letters next to Chinese characters without spaces in the source. knap can add flexible spacing at those boundaries. Resize the window to see how the punctuation in 中文排版（标点与间距） affects the available line breaks.

The interface language controls the title of the tip above. The phrase, the section headings, and the English title of the following callout come from this note.

> [!note]- Nonbreaking spaces
> The space in 512 px is a nonbreaking space (U+00A0). It keeps the number and unit together at a line break.

## Source line breaks

These two sentences occupy separate source lines.
With `--strict-line-breaks`, the newline between them becomes a space.

A blank line starts another paragraph in both modes. Inline math such as $w = W / z$ participates in the surrounding line layout. In a window without a sidebar, the available logical width before margins and minimum-width constraints is the viewport width $W$ divided by the zoom factor $z$.

## Layout statistics

Run both commands from the extracted release directory. They use the same page width, fonts, and content. Each command writes a PNG and sends its measurements to standard error.

```bash
./knap docs/typography.md --width 540 --bench \
  --png-full --render-png kp.png
./knap docs/typography.md --width 540 --greedy --bench \
  --png-full --render-png greedy.png
```

| Field | Meaning |
| --- | --- |
| `mode` | Selected line-breaking algorithm |
| `lines` | Lines counted during document layout |
| `hyphens` | Hyphens inserted by the line breaker |
| `layout+kp` | Time spent on box layout and line breaking |
| `raster` | Time spent rendering and writing the PNG |
