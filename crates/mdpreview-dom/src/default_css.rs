/// Minimal HTML5 User-Agent stylesheet providing structural display defaults.
pub const UA_CSS: &str = r#"
html, body, article, section, header, footer, aside, nav, main, div, p,
h1, h2, h3, h4, h5, h6, ul, ol, li, blockquote, pre, hr, figure, figcaption,
table, thead, tbody, tfoot, tr, th, td, details, summary, center {
    display: block;
    margin: 0;
    padding: 0;
    box-sizing: border-box;
}

center { text-align: center; }
strong, b { font-weight: 700; display: inline; }
em, i { font-style: italic; display: inline; }
u { text-decoration: underline; display: inline; }
del, s { text-decoration: line-through; display: inline; }
mark, code, a, span, sup, sub, kbd, font { display: inline; }

table {
    display: block;
    width: 100%;
}
thead, tbody, tfoot {
    display: block;
    width: 100%;
}
tr {
    display: flex;
    flex-direction: row;
    width: 100%;
}
th, td {
    display: block;
    flex: 1 1 0;
    min-width: 0;
}

[data-collapsed="true"] {
    display: none;
}
"#;

/// Built-in Obsidian-compatible editorial Light & Dark theme using standard CSS Custom Properties.
pub const DEFAULT_THEME_CSS: &str = r#"
:root {
    --font-text: "Noto Serif CJK SC", "Source Han Serif SC", "Noto Sans CJK SC", "Inter", "DejaVu Sans", sans-serif;
    --font-heading: "Noto Sans CJK SC", "Source Han Sans SC", "Inter", "DejaVu Sans", sans-serif;
    --font-monospace: "JetBrains Mono", "Fira Code", "Noto Sans Mono", "DejaVu Sans Mono", monospace;

    --kp-tolerance: 2.0;
    --kp-cjk-stretch: 0.08em;
    --kp-hyphenate: auto;
    --kp-cjk-autospace: auto;
    --kp-cjk-punct-trim: trim-adjacent;
    --kp-hanging-punctuation: last;

    --background-primary: #fafaf7;
    --background-secondary: #f2f1ec;
    --background-modifier-border: #dfddd5;
    --text-normal: #1e2024;
    --text-muted: #5c616c;
    --text-accent: #2f5fd0;
    --code-background: #eeece4;
    --code-normal: #24292e;
    --text-highlight-bg: #fce68d;
    --tag-background: #e6ecf8;
    --tag-color: #2c4fa3;
    --blockquote-border: #3a6be0;
    --callout-bg: #eef3fc;
    --callout-color: #2f5fd0;

    --hl-keyword: #8839ef;
    --hl-string: #2c7a4b;
    --hl-comment: #7c828f;
    --hl-function: #1e66f5;
    --hl-type: #b56c0d;
    --hl-number: #c6531c;
    --hl-constant: #b5456c;
    --hl-operator: #0b7285;
    --hl-macro: #b5456c;
    --hl-attribute: #2f5fd0;
    --hl-punctuation: #5c616c;
}

body.theme-dark {
    --background-primary: #14161a;
    --background-secondary: #1b1e24;
    --background-modifier-border: #2c313c;
    --text-normal: #dcdfe6;
    --text-muted: #8b93a6;
    --text-accent: #7aa2f7;
    --code-background: #1e222a;
    --code-normal: #cdd6f4;
    --text-highlight-bg: #5a4b18;
    --tag-background: #232d42;
    --tag-color: #8ab4f8;
    --blockquote-border: #6c8ef5;
    --callout-bg: #1a2130;
    --callout-color: #7aa2f7;

    --hl-keyword: #bb9af7;
    --hl-string: #9ece6a;
    --hl-comment: #6b738f;
    --hl-function: #7aa2f7;
    --hl-type: #e0af68;
    --hl-number: #ff9e64;
    --hl-constant: #f7768e;
    --hl-operator: #89ddff;
    --hl-macro: #7dcfff;
    --hl-attribute: #e0af68;
    --hl-punctuation: #9aa5ce;
}

html, body {
    background-color: var(--background-primary);
    color: var(--text-normal);
    font-family: var(--font-text);
    font-size: 16px;
    line-height: 1.75;
    width: 100%;
}

.markdown-preview-view {
    max-width: 760px;
    margin-left: auto;
    margin-right: auto;
    padding-top: 40px;
    padding-bottom: 72px;
    padding-left: 36px;
    padding-right: 36px;
}

.frontmatter-panel {
    background-color: var(--background-secondary);
    border-width: 1px;
    border-style: solid;
    border-color: var(--background-modifier-border);
    border-radius: 8px;
    padding: 12px 16px;
    margin-bottom: 24px;
    font-size: 13px;
    color: var(--text-muted);
}

.frontmatter-row {
    margin-bottom: 4px;
    line-height: 1.5;
}

h1, h2, h3, h4, h5, h6 {
    font-family: var(--font-heading);
    font-weight: 700;
    color: var(--text-normal);
    text-align: left;
    line-height: 1.35;
}

h1 {
    font-size: 30px;
    margin-top: 8px;
    margin-bottom: 18px;
    padding-bottom: 10px;
    border-bottom-width: 1px;
    border-bottom-style: solid;
    border-bottom-color: var(--background-modifier-border);
}

h2 {
    font-size: 23px;
    margin-top: 30px;
    margin-bottom: 12px;
}

h3 {
    font-size: 19px;
    margin-top: 24px;
    margin-bottom: 10px;
}

h4 {
    font-size: 16px;
    margin-top: 18px;
    margin-bottom: 8px;
}

p {
    margin-bottom: 14px;
    text-align: justify;
}

ul, ol {
    margin-bottom: 14px;
    padding-left: 24px;
}

li {
    margin-bottom: 6px;
    text-align: justify;
}

li.task-list-item {
    list-style-type: none;
}

li.task-list-item[data-task="x"],
li.task-list-item[data-task="X"],
li.task-list-item[data-task="-"] {
    color: var(--text-muted);
}

blockquote {
    background-color: var(--background-secondary);
    border-left-width: 4px;
    border-left-style: solid;
    border-left-color: var(--blockquote-border);
    border-radius: 4px;
    padding: 12px 16px;
    margin-top: 12px;
    margin-bottom: 16px;
    color: var(--text-muted);
}

blockquote p {
    margin-bottom: 6px;
}

.callout {
    background-color: var(--callout-bg);
    border-left-width: 4px;
    border-left-style: solid;
    border-left-color: var(--callout-color);
    border-radius: 6px;
    padding: 12px 16px;
    margin-top: 14px;
    margin-bottom: 16px;
}

.callout-title {
    font-family: var(--font-heading);
    font-weight: 700;
    font-size: 15px;
    color: var(--callout-color);
    text-align: left;
    padding-left: 22px;
    margin-bottom: 6px;
}

.callout-title[data-foldable="true"] {
    padding-left: 40px;
}

.callout-content p {
    margin-bottom: 6px;
}

details {
    background-color: var(--background-secondary);
    border-width: 1px;
    border-style: solid;
    border-color: var(--background-modifier-border);
    border-radius: 6px;
    padding: 10px 14px;
    margin-top: 12px;
    margin-bottom: 14px;
}

summary {
    font-family: var(--font-heading);
    font-weight: 700;
    font-size: 14.5px;
    color: var(--text-normal);
    padding-left: 20px;
    text-align: left;
}

.details-content {
    margin-top: 8px;
}

kbd {
    font-family: var(--font-monospace);
    font-size: 12.5px;
    background-color: var(--background-secondary);
    color: var(--text-normal);
}

sub, sup {
    font-size: 12px;
}

.hl-keyword { color: var(--hl-keyword); font-weight: 600; }
.hl-string { color: var(--hl-string); }
.hl-comment { color: var(--hl-comment); font-style: italic; }
.hl-function { color: var(--hl-function); }
.hl-type { color: var(--hl-type); }
.hl-number { color: var(--hl-number); }
.hl-constant { color: var(--hl-constant); }
.hl-operator { color: var(--hl-operator); }
.hl-macro { color: var(--hl-macro); }
.hl-attribute { color: var(--hl-attribute); }
.hl-punctuation { color: var(--hl-punctuation); }

.callout[data-callout="tip"] { --callout-color: #2da482; --callout-bg: #162825; }
.callout[data-callout="success"] { --callout-color: #3fb950; --callout-bg: #17271d; }
.callout[data-callout="warning"] { --callout-color: #e09f3e; --callout-bg: #2a2417; }
.callout[data-callout="danger"],
.callout[data-callout="failure"],
.callout[data-callout="bug"] { --callout-color: #e05a6d; --callout-bg: #2b1a1f; }
.callout[data-callout="example"] { --callout-color: #9e77ed; --callout-bg: #211c30; }
.callout[data-callout="question"] { --callout-color: #d29922; --callout-bg: #282317; }
.callout[data-callout="quote"] { --callout-color: #8b93a6; --callout-bg: #1d2026; }

body.theme-light .callout[data-callout="tip"] { --callout-color: #168265; --callout-bg: #eaf7f3; }
body.theme-light .callout[data-callout="success"] { --callout-color: #1f7a38; --callout-bg: #ecf8ef; }
body.theme-light .callout[data-callout="warning"] { --callout-color: #b56c0d; --callout-bg: #fdf5e7; }
body.theme-light .callout[data-callout="danger"],
body.theme-light .callout[data-callout="failure"],
body.theme-light .callout[data-callout="bug"] { --callout-color: #c4364a; --callout-bg: #fdedef; }
body.theme-light .callout[data-callout="example"] { --callout-color: #6b45c4; --callout-bg: #f2edfc; }
body.theme-light .callout[data-callout="question"] { --callout-color: #9c6a09; --callout-bg: #fcf6e8; }
body.theme-light .callout[data-callout="quote"] { --callout-color: #5c616c; --callout-bg: #f1f1ee; }

pre.code-block {
    background-color: var(--code-background);
    border-width: 1px;
    border-style: solid;
    border-color: var(--background-modifier-border);
    border-radius: 6px;
    padding: 14px 16px;
    margin-top: 12px;
    margin-bottom: 16px;
    font-family: var(--font-monospace);
    font-size: 12.5px;
    line-height: 1.55;
    color: var(--code-normal);
    text-align: left;
}

code {
    font-family: var(--font-monospace);
    font-size: 13.5px;
    background-color: var(--code-background);
    color: var(--code-normal);
}

pre.code-block code {
    background-color: transparent;
    font-size: 12.5px;
}

mark {
    background-color: var(--text-highlight-bg);
    color: var(--text-normal);
}

a, a.internal-link {
    color: var(--text-accent);
    text-decoration: underline;
}

a.internal-link.is-unresolved {
    color: var(--text-muted);
    text-decoration: none;
}

.internal-embed.markdown-embed {
    background-color: var(--background-secondary);
    border-left-width: 3px;
    border-left-style: solid;
    border-left-color: var(--text-accent);
    border-radius: 6px;
    padding: 12px 16px;
    margin-top: 14px;
    margin-bottom: 16px;
}

.embed-title {
    font-family: var(--font-heading);
    font-weight: 700;
    font-size: 13.5px;
    color: var(--text-muted);
    margin-bottom: 8px;
    text-align: left;
}

.embed-error {
    font-size: 13.5px;
    color: #e05a6d;
    font-style: italic;
}

.mermaid-block {
    background-color: var(--background-secondary);
    border-width: 1px;
    border-style: solid;
    border-color: var(--background-modifier-border);
    border-radius: 8px;
    padding: 16px;
    margin-top: 14px;
    margin-bottom: 18px;
}

.image-embed {
    margin-top: 14px;
    margin-bottom: 18px;
    border-radius: 6px;
}

.canvas-embed, .pdf-embed {
    background-color: var(--background-secondary);
    border-width: 1px;
    border-style: solid;
    border-color: var(--background-modifier-border);
    border-radius: 8px;
    padding: 12px 14px;
    margin-top: 14px;
    margin-bottom: 18px;
}

.embed-meta-header {
    font-family: var(--font-monospace);
    font-size: 12px;
    font-weight: 700;
    color: var(--text-muted);
    margin-bottom: 10px;
    text-align: left;
}

.canvas-figure, .pdf-page {
    margin-top: 6px;
    margin-bottom: 6px;
    border-radius: 6px;
}

.pdf-page {
    border-width: 1px;
    border-style: solid;
    border-color: var(--background-modifier-border);
}

.bases-view, .internal-query {
    background-color: var(--background-secondary);
    border-width: 1px;
    border-style: solid;
    border-color: var(--background-modifier-border);
    border-radius: 8px;
    padding: 12px 14px;
    margin-top: 14px;
    margin-bottom: 18px;
}

.bases-header, .internal-query-header {
    display: flex;
    flex-direction: row;
    justify-content: space-between;
    align-items: center;
    padding-bottom: 8px;
    margin-bottom: 10px;
    border-bottom-width: 1px;
    border-bottom-style: solid;
    border-bottom-color: var(--background-modifier-border);
}

.bases-title, .internal-query-title {
    font-family: var(--font-heading);
    font-size: 14px;
    font-weight: 700;
    color: var(--text-normal);
    text-align: left;
}

.bases-count {
    font-family: var(--font-monospace);
    font-size: 12px;
    color: var(--text-muted);
    text-align: right;
}

table.bases-table {
    margin-top: 4px;
    margin-bottom: 4px;
    background-color: var(--background-primary);
}

table.bases-table th:first-child,
table.bases-table td:first-child {
    flex: 1.55 1 0;
}

table.bases-table th:nth-child(2),
table.bases-table td:nth-child(2) {
    flex: 1.35 1 0;
}

tr.bases-group-row td {
    background-color: var(--background-secondary);
    font-weight: 700;
    color: var(--text-accent);
    font-size: 13px;
}

tr.bases-summary-row td {
    background-color: var(--background-secondary);
    font-family: var(--font-monospace);
    font-weight: 700;
    font-size: 12.5px;
    color: var(--text-accent);
    border-top-width: 1px;
    border-top-style: solid;
    border-top-color: var(--background-modifier-border);
}

.bases-group-heading {
    font-family: var(--font-heading);
    font-size: 13px;
    font-weight: 700;
    color: var(--text-accent);
    margin-top: 8px;
    margin-bottom: 6px;
    text-align: left;
}

.bases-cards-grid {
    display: flex;
    flex-direction: row;
    flex-wrap: wrap;
    gap: 10px;
}

.bases-kanban-board {
    display: flex;
    flex-direction: row;
    align-items: flex-start;
    gap: 12px;
}

.bases-kanban-col {
    flex-grow: 1;
    flex-basis: 180px;
    background-color: var(--background-primary);
    border-width: 1px;
    border-style: solid;
    border-color: var(--background-modifier-border);
    border-radius: 6px;
    padding: 8px;
}

.bases-kanban-col-header {
    font-family: var(--font-heading);
    font-size: 13px;
    font-weight: 700;
    color: var(--text-accent);
    padding-bottom: 6px;
    margin-bottom: 8px;
    border-bottom-width: 1px;
    border-bottom-style: solid;
    border-bottom-color: var(--background-modifier-border);
    text-align: left;
}

.bases-card {
    flex-grow: 1;
    flex-basis: 200px;
    background-color: var(--background-primary);
    border-width: 1px;
    border-style: solid;
    border-color: var(--background-modifier-border);
    border-radius: 6px;
    padding: 10px 12px;
    margin-bottom: 8px;
}

.bases-card-title {
    font-family: var(--font-heading);
    font-size: 14px;
    font-weight: 700;
    margin-bottom: 6px;
    text-align: left;
}

.bases-card-prop {
    font-size: 12.5px;
    line-height: 1.45;
    color: var(--text-muted);
    margin-bottom: 2px;
    text-align: left;
}

.bases-card-tags {
    margin-top: 6px;
    font-size: 12px;
    text-align: left;
}

.bases-list-item {
    padding: 4px 2px;
    font-size: 14px;
    line-height: 1.5;
    text-align: left;
}

.bases-list-meta {
    font-size: 12.5px;
    color: var(--text-muted);
}

.internal-query-item {
    background-color: var(--background-primary);
    border-width: 1px;
    border-style: solid;
    border-color: var(--background-modifier-border);
    border-radius: 6px;
    padding: 8px 12px;
    margin-bottom: 8px;
}

.internal-query-match-title {
    font-family: var(--font-heading);
    font-size: 13.5px;
    font-weight: 700;
    margin-bottom: 4px;
    text-align: left;
}

.internal-query-snippet {
    font-size: 13px;
    line-height: 1.5;
    color: var(--text-muted);
    text-align: left;
}

.tag {
    background-color: var(--tag-background);
    color: var(--tag-color);
    font-size: 13.5px;
}

.math-block {
    background-color: var(--background-secondary);
    border-width: 1px;
    border-style: solid;
    border-color: var(--background-modifier-border);
    border-radius: 6px;
    padding: 12px 16px;
    margin-top: 12px;
    margin-bottom: 16px;
    font-family: var(--font-monospace);
    font-size: 14px;
    text-align: center;
    color: var(--text-accent);
}

.math-inline {
    font-family: var(--font-monospace);
    color: var(--text-accent);
}

table {
    margin-top: 14px;
    margin-bottom: 18px;
    border-width: 1px;
    border-style: solid;
    border-color: var(--background-modifier-border);
    border-radius: 6px;
}

thead tr {
    background-color: var(--background-secondary);
    font-weight: 700;
}

th, td {
    padding: 8px 12px;
    border-bottom-width: 1px;
    border-bottom-style: solid;
    border-bottom-color: var(--background-modifier-border);
    border-right-width: 1px;
    border-right-style: solid;
    border-right-color: var(--background-modifier-border);
    font-size: 14.5px;
    line-height: 1.55;
    text-align: left;
}

th:last-child, td:last-child {
    border-right-width: 0px;
}

tbody tr:last-child td {
    border-bottom-width: 0px;
}

hr {
    height: 1px;
    background-color: var(--background-modifier-border);
    margin-top: 24px;
    margin-bottom: 24px;
}

.footnotes {
    margin-top: 32px;
    padding-top: 16px;
    border-top-width: 1px;
    border-top-style: solid;
    border-top-color: var(--background-modifier-border);
    font-size: 14px;
    color: var(--text-muted);
}

sup.footnote-ref {
    color: var(--text-accent);
    font-size: 12px;
}
"#;
