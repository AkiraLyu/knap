use std::collections::HashMap;
use std::ops::Range;

#[derive(Debug, Clone, PartialEq)]
pub struct OfmDocument {
    pub frontmatter: Frontmatter,
    pub blocks: Vec<OfmBlock>,
    pub footnotes: Vec<FootnoteDef>,
    pub toc: Vec<TocEntry>,
    pub anchors: HashMap<String, AnchorTarget>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frontmatter {
    pub title: Option<String>,
    pub cssclasses: Vec<String>,
    pub tags: Vec<String>,
    pub aliases: Vec<String>,
    pub properties: Vec<(String, PropertyValue)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PropertyValue {
    Text(String),
    Number(f64),
    Bool(bool),
    List(Vec<String>),
    Null,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TocEntry {
    pub level: u8,
    pub title: String,
    pub slug: String,
    pub span: Range<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AnchorTarget {
    Heading { slug: String, span: Range<usize> },
    BlockId { id: String, span: Range<usize> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct FootnoteDef {
    pub label: String,
    pub number: usize,
    pub blocks: Vec<OfmBlock>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalloutFold {
    None,
    Expanded,
    Collapsed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableAlign {
    None,
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ListItem {
    pub task: Option<char>,
    pub blocks: Vec<OfmBlock>,
    pub block_id: Option<String>,
    pub span: Range<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OfmBlock {
    Heading {
        level: u8,
        slug: String,
        content: Vec<OfmInline>,
        block_id: Option<String>,
        span: Range<usize>,
    },
    Paragraph {
        content: Vec<OfmInline>,
        block_id: Option<String>,
        span: Range<usize>,
    },
    BlockQuote {
        children: Vec<OfmBlock>,
        block_id: Option<String>,
        span: Range<usize>,
    },
    Callout {
        callout_type: String,
        fold: CalloutFold,
        title: Vec<OfmInline>,
        children: Vec<OfmBlock>,
        span: Range<usize>,
    },
    List {
        ordered_start: Option<u64>,
        items: Vec<ListItem>,
        span: Range<usize>,
    },
    CodeBlock {
        lang: Option<String>,
        code: String,
        block_id: Option<String>,
        span: Range<usize>,
    },
    DisplayMath {
        latex: String,
        block_id: Option<String>,
        span: Range<usize>,
    },
    Table {
        alignments: Vec<TableAlign>,
        header: Vec<Vec<OfmInline>>,
        rows: Vec<Vec<Vec<OfmInline>>>,
        block_id: Option<String>,
        span: Range<usize>,
    },
    ThematicBreak {
        span: Range<usize>,
    },
    HtmlBlock {
        html: String,
        span: Range<usize>,
    },
    /// Resolved Markdown note, heading, or block transclusion `![[Target]]`.
    Embed {
        target: String,
        subpath: Option<String>,
        title: String,
        resolved_path: Option<String>,
        error: Option<String>,
        children: Vec<OfmBlock>,
        span: Range<usize>,
    },
    /// Embedded or directly opened JSON Canvas 1.0 document (`![[diagram.canvas]]`).
    CanvasEmbed {
        path: String,
        title: Option<String>,
        width: Option<u32>,
        height: Option<u32>,
        span: Range<usize>,
    },
    /// Embedded or directly opened PDF document (`![[paper.pdf#page=2]]`).
    PdfEmbed {
        path: String,
        title: Option<String>,
        subpath: Option<String>,
        width: Option<u32>,
        height: Option<u32>,
        all_pages: bool,
        span: Range<usize>,
    },
    /// Evaluated Obsidian Bases view (`.base` file embed or fenced ` ```base ` block).
    BaseView(BaseViewData),
    /// Evaluated Obsidian ` ```query ` embedded search block.
    QueryResults(QueryBlockData),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaseViewType {
    Table,
    Cards,
    List,
    Kanban,
}

impl BaseViewType {
    pub fn label(self, locale: knap_i18n::Locale) -> &'static str {
        match self {
            Self::Table => locale.table(),
            Self::Cards => locale.cards(),
            Self::List => locale.list(),
            Self::Kanban => locale.kanban(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct BaseColumnSpec {
    pub key: String,
    pub display_name: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BaseRowData {
    /// Vault-relative path (used for wikilink click navigation).
    pub note_path: String,
    pub note_title: String,
    /// Values aligned 1:1 with `BaseViewData::columns`.
    pub cells: Vec<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BaseGroupData {
    pub group_label: Option<String>,
    pub rows: Vec<BaseRowData>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BaseViewData {
    pub view_name: String,
    pub view_type: BaseViewType,
    pub columns: Vec<BaseColumnSpec>,
    pub groups: Vec<BaseGroupData>,
    /// Optional summary footer text aligned 1:1 with `columns`.
    pub summaries: Vec<Option<String>>,
    pub total_rows: usize,
    pub error: Option<String>,
    pub span: Range<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QueryMatchItem {
    pub note_path: String,
    pub note_title: String,
    pub snippets: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QueryBlockData {
    pub query: String,
    pub matches: Vec<QueryMatchItem>,
    pub total_matches: usize,
    pub span: Range<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum OfmInline {
    Text(String),
    SoftBreak,
    HardBreak,
    Emphasis(Vec<OfmInline>),
    Strong(Vec<OfmInline>),
    Strikethrough(Vec<OfmInline>),
    Highlight(Vec<OfmInline>),
    Code(String),
    InlineMath(String),
    Link {
        dest: String,
        title: String,
        children: Vec<OfmInline>,
    },
    Image {
        dest: String,
        alt: String,
        width: Option<u32>,
        height: Option<u32>,
    },
    Wikilink {
        target: String,
        subpath: Option<String>,
        alias: Option<String>,
        embed: bool,
        width: Option<u32>,
        height: Option<u32>,
        resolved: bool,
    },
    Tag(String),
    InlineHtml(String),
    FootnoteRef {
        label: String,
        number: usize,
    },
}

impl OfmInline {
    pub fn plain_text(inlines: &[OfmInline]) -> String {
        let mut out = String::new();
        for item in inlines {
            match item {
                OfmInline::Text(s) | OfmInline::Code(s) | OfmInline::InlineMath(s) => {
                    out.push_str(s);
                }
                OfmInline::SoftBreak | OfmInline::HardBreak => out.push(' '),
                OfmInline::Emphasis(c)
                | OfmInline::Strong(c)
                | OfmInline::Strikethrough(c)
                | OfmInline::Highlight(c)
                | OfmInline::Link { children: c, .. } => {
                    out.push_str(&Self::plain_text(c));
                }
                OfmInline::Image { alt, .. } => out.push_str(alt),
                OfmInline::Wikilink { target, alias, .. } => {
                    out.push_str(alias.as_deref().unwrap_or(target));
                }
                OfmInline::Tag(t) => {
                    out.push('#');
                    out.push_str(t);
                }
                OfmInline::InlineHtml(_) | OfmInline::FootnoteRef { .. } => {}
            }
        }
        out
    }
}
