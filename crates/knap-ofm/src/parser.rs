use std::collections::HashMap;
use std::ops::Range;

use knap_i18n::Locale;
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use yaml_rust2::{Yaml, YamlLoader};

use crate::ast::{
    AnchorTarget, CalloutFold, FootnoteDef, Frontmatter, ListItem, OfmBlock, OfmDocument,
    OfmInline, PropertyValue, TableAlign, TocEntry,
};
use crate::inline::{InlineContext, expand_ofm_inlines, parse_image_dimensions};

#[derive(Debug, Clone, Default)]
pub struct ParseOptions {
    /// Obsidian default is `false` (single newline breaks line).
    /// When `true`, follows CommonMark strict line breaks.
    pub strict_line_breaks: bool,
}

pub fn parse_ofm(input: &str, opts: &ParseOptions) -> OfmDocument {
    parse_ofm_with_locale(input, opts, Locale::default())
}

pub fn parse_ofm_with_locale(input: &str, opts: &ParseOptions, locale: Locale) -> OfmDocument {
    let (frontmatter, body_offset) = extract_frontmatter(input);
    let body = &input[body_offset..];
    let mut cmark_opts = Options::empty();
    cmark_opts.insert(Options::ENABLE_TABLES);
    cmark_opts.insert(Options::ENABLE_FOOTNOTES);
    cmark_opts.insert(Options::ENABLE_STRIKETHROUGH);
    cmark_opts.insert(Options::ENABLE_TASKLISTS);
    cmark_opts.insert(Options::ENABLE_MATH);

    let filtered = CommentFilter::new(body, cmark_opts);
    let parser = Parser::new_ext(&filtered.text, cmark_opts).into_offset_iter();

    let mut builder = AstBuilder::new(body, body_offset, opts.strict_line_breaks, locale);
    for (event, range) in parser {
        builder.handle_event(event, filtered.original_range(range));
    }

    builder.finish(frontmatter)
}

fn extract_frontmatter(input: &str) -> (Frontmatter, usize) {
    let Some(rest) = input
        .strip_prefix("---\n")
        .or_else(|| input.strip_prefix("---\r\n"))
    else {
        return (Frontmatter::default(), 0);
    };
    let prefix_len = input.len() - rest.len();

    let mut pos = 0;
    let mut end_yaml = None;
    let mut body_start = 0;
    for line in rest.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed == "---" || trimmed == "..." {
            end_yaml = Some(pos);
            body_start = prefix_len + pos + line.len();
            break;
        }
        pos += line.len();
    }

    let Some(yaml_end) = end_yaml else {
        return (Frontmatter::default(), 0);
    };

    let yaml_src = &rest[..yaml_end];
    let mut fm = Frontmatter::default();
    if let Ok(docs) = YamlLoader::load_from_str(yaml_src)
        && let Some(Yaml::Hash(map)) = docs.first()
    {
        for (k, v) in map {
            let Some(key) = k.as_str() else { continue };
            let prop = yaml_to_prop(v);
            match key {
                "title" => {
                    if let PropertyValue::Text(s) = &prop {
                        fm.title = Some(s.clone());
                    }
                }
                "cssclasses" | "cssclass" => match &prop {
                    PropertyValue::Text(s) => {
                        for cls in s.split(|c: char| c.is_whitespace() || c == ',') {
                            if !cls.is_empty() {
                                fm.cssclasses.push(cls.to_string());
                            }
                        }
                    }
                    PropertyValue::List(items) => {
                        fm.cssclasses.extend(items.iter().cloned());
                    }
                    _ => {}
                },
                "tags" | "tag" => match &prop {
                    PropertyValue::Text(s) => {
                        for t in s.split(|c: char| c.is_whitespace() || c == ',') {
                            let t = t.trim_start_matches('#');
                            if !t.is_empty() {
                                fm.tags.push(t.to_string());
                            }
                        }
                    }
                    PropertyValue::List(items) => {
                        for item in items {
                            let t = item.trim_start_matches('#');
                            if !t.is_empty() {
                                fm.tags.push(t.to_string());
                            }
                        }
                    }
                    _ => {}
                },
                "aliases" | "alias" => match &prop {
                    PropertyValue::Text(s) => fm.aliases.push(s.clone()),
                    PropertyValue::List(items) => fm.aliases.extend(items.iter().cloned()),
                    _ => {}
                },
                _ => {}
            }
            fm.properties.push((key.to_string(), prop));
        }
    }

    (fm, body_start)
}

fn yaml_to_prop(v: &Yaml) -> PropertyValue {
    match v {
        Yaml::String(s) => PropertyValue::Text(s.clone()),
        Yaml::Integer(i) => PropertyValue::Number(*i as f64),
        Yaml::Real(s) => s
            .parse::<f64>()
            .map(PropertyValue::Number)
            .unwrap_or_else(|_| PropertyValue::Text(s.clone())),
        Yaml::Boolean(b) => PropertyValue::Bool(*b),
        Yaml::Array(arr) => PropertyValue::List(
            arr.iter()
                .filter_map(|item| match item {
                    Yaml::String(s) => Some(s.clone()),
                    Yaml::Integer(i) => Some(i.to_string()),
                    Yaml::Real(r) => Some(r.clone()),
                    Yaml::Boolean(b) => Some(b.to_string()),
                    _ => None,
                })
                .collect(),
        ),
        _ => PropertyValue::Null,
    }
}

/// Remove comments before Markdown can split their delimiters across inline
/// nodes. Keep a sparse offset map so spans still address the original note.
struct CommentFilter<'a> {
    text: std::borrow::Cow<'a, str>,
    // (offset in filtered text, cumulative bytes removed)
    cuts: Vec<(usize, usize)>,
}

impl<'a> CommentFilter<'a> {
    fn new(src: &'a str, options: Options) -> Self {
        if !src.contains("%%") {
            return Self {
                text: src.into(),
                cuts: Vec::new(),
            };
        }
        // Use the same Markdown rules for indented/fenced code, code spans
        // and math as the document parser, including nested containers.
        let mut literals = Parser::new_ext(src, options)
            .into_offset_iter()
            .filter_map(|(event, range)| {
                matches!(
                    event,
                    Event::Start(Tag::CodeBlock(_))
                        | Event::Code(_)
                        | Event::InlineMath(_)
                        | Event::DisplayMath(_)
                )
                .then_some(range)
            })
            .peekable();
        let mut text = String::with_capacity(src.len());
        let mut cuts = Vec::new();
        let mut start = None;
        let mut copied = 0;
        for (pos, _) in src.match_indices("%%") {
            while literals.peek().is_some_and(|r| r.end <= pos) {
                literals.next();
            }
            if literals.peek().is_some_and(|r| r.contains(&pos))
                || src.as_bytes()[..pos]
                    .iter()
                    .rev()
                    .take_while(|&&b| b == b'\\')
                    .count()
                    % 2
                    == 1
            {
                continue;
            }
            if let Some(open) = start.take() {
                text.push_str(&src[copied..open]);
                copied = pos + 2;
                cuts.push((text.len(), copied - text.len()));
            } else {
                start = Some(pos);
            }
        }
        text.push_str(&src[copied..]);
        Self {
            text: text.into(),
            cuts,
        }
    }

    fn original_range(&self, range: Range<usize>) -> Range<usize> {
        let shift = |n: usize| n.checked_sub(1).map_or(0, |i| self.cuts[i].1);
        let start = range.start + shift(self.cuts.partition_point(|&(at, _)| at <= range.start));
        let end = range.end + shift(self.cuts.partition_point(|&(at, _)| at < range.end));
        start..end.max(start)
    }
}

enum BlockFrame {
    Root(Vec<OfmBlock>),
    Heading {
        level: u8,
        inlines: Vec<OfmInline>,
        span: Range<usize>,
    },
    Paragraph {
        inlines: Vec<OfmInline>,
        display_math_only: Option<String>,
        span: Range<usize>,
    },
    BlockQuote {
        children: Vec<OfmBlock>,
        span: Range<usize>,
    },
    List {
        ordered_start: Option<u64>,
        items: Vec<ListItem>,
        span: Range<usize>,
    },
    ListItem {
        task: Option<char>,
        blocks: Vec<OfmBlock>,
        pending_inlines: Vec<OfmInline>,
        span: Range<usize>,
    },
    CodeBlock {
        lang: Option<String>,
        code: String,
        span: Range<usize>,
    },
    HtmlBlock {
        html: String,
        span: Range<usize>,
    },
    Table {
        alignments: Vec<TableAlign>,
        header: Vec<Vec<OfmInline>>,
        rows: Vec<Vec<Vec<OfmInline>>>,
        in_head: bool,
        current_row: Vec<Vec<OfmInline>>,
        current_cell: Vec<OfmInline>,
        span: Range<usize>,
    },
    FootnoteDef {
        label: String,
        blocks: Vec<OfmBlock>,
    },
}

enum InlineFrame {
    Emphasis(Vec<OfmInline>),
    Strong(Vec<OfmInline>),
    Strikethrough(Vec<OfmInline>),
    Link {
        dest: String,
        title: String,
        children: Vec<OfmInline>,
    },
    Image {
        dest: String,
        alt: String,
    },
}

struct AstBuilder<'a> {
    body: &'a str,
    base_offset: usize,
    strict_line_breaks: bool,
    locale: Locale,
    block_stack: Vec<BlockFrame>,
    inline_stack: Vec<InlineFrame>,
    inline_ctx: InlineContext,
    raw_footnotes: Vec<(String, Vec<OfmBlock>)>,
    toc: Vec<TocEntry>,
    anchors: HashMap<String, AnchorTarget>,
    slug_counts: HashMap<String, usize>,
}

impl<'a> AstBuilder<'a> {
    fn new(body: &'a str, base_offset: usize, strict_line_breaks: bool, locale: Locale) -> Self {
        Self {
            body,
            base_offset,
            strict_line_breaks,
            locale,
            block_stack: vec![BlockFrame::Root(Vec::new())],
            inline_stack: Vec::new(),
            inline_ctx: InlineContext::default(),
            raw_footnotes: Vec::new(),
            toc: Vec::new(),
            anchors: HashMap::new(),
            slug_counts: HashMap::new(),
        }
    }

    fn abs_span(&self, r: Range<usize>) -> Range<usize> {
        (r.start + self.base_offset)..(r.end + self.base_offset)
    }

    fn push_inline(&mut self, inline: OfmInline) {
        fn append_inline(v: &mut Vec<OfmInline>, inline: OfmInline) {
            if let OfmInline::Text(s) = inline {
                if let Some(OfmInline::Text(prev)) = v.last_mut() {
                    prev.push_str(&s);
                    return;
                }
                v.push(OfmInline::Text(s));
            } else {
                v.push(inline);
            }
        }

        if let Some(frame) = self.inline_stack.last_mut() {
            match frame {
                InlineFrame::Emphasis(v)
                | InlineFrame::Strong(v)
                | InlineFrame::Strikethrough(v)
                | InlineFrame::Link { children: v, .. } => append_inline(v, inline),
                InlineFrame::Image { alt, .. } => {
                    alt.push_str(&OfmInline::plain_text(&[inline]));
                }
            }
            return;
        }
        if let Some(frame) = self.block_stack.last_mut() {
            match frame {
                BlockFrame::Heading { inlines, .. } | BlockFrame::Paragraph { inlines, .. } => {
                    append_inline(inlines, inline);
                }
                BlockFrame::ListItem {
                    pending_inlines, ..
                } => {
                    append_inline(pending_inlines, inline);
                }
                BlockFrame::Table { current_cell, .. } => {
                    append_inline(current_cell, inline);
                }
                _ => {}
            }
        }
    }

    fn push_block(&mut self, block: OfmBlock) {
        if let Some(frame) = self.block_stack.last_mut() {
            match frame {
                BlockFrame::Root(v)
                | BlockFrame::BlockQuote { children: v, .. }
                | BlockFrame::FootnoteDef { blocks: v, .. } => v.push(block),
                BlockFrame::ListItem {
                    blocks,
                    pending_inlines,
                    ..
                } => {
                    if !pending_inlines.is_empty() {
                        let inlines = std::mem::take(pending_inlines);
                        let expanded = expand_ofm_inlines(inlines, &mut self.inline_ctx);
                        let (content, bid) = extract_trailing_block_id(expanded);
                        blocks.push(OfmBlock::Paragraph {
                            content,
                            block_id: bid,
                            span: 0..0,
                        });
                    }
                    blocks.push(block);
                }
                _ => {}
            }
        }
    }

    fn handle_event(&mut self, event: Event<'_>, range: Range<usize>) {
        let abs = self.abs_span(range.clone());
        match event {
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    let lvl = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        HeadingLevel::H3 => 3,
                        HeadingLevel::H4 => 4,
                        HeadingLevel::H5 => 5,
                        HeadingLevel::H6 => 6,
                    };
                    self.block_stack.push(BlockFrame::Heading {
                        level: lvl,
                        inlines: Vec::new(),
                        span: abs,
                    });
                }
                Tag::Paragraph => {
                    self.block_stack.push(BlockFrame::Paragraph {
                        inlines: Vec::new(),
                        display_math_only: None,
                        span: abs,
                    });
                }
                Tag::BlockQuote(_) => {
                    self.block_stack.push(BlockFrame::BlockQuote {
                        children: Vec::new(),
                        span: abs,
                    });
                }
                Tag::List(start) => {
                    self.block_stack.push(BlockFrame::List {
                        ordered_start: start,
                        items: Vec::new(),
                        span: abs,
                    });
                }
                Tag::Item => {
                    // Check raw slice for Obsidian custom task checkbox `- [/]`, `- [-]`, `- [?]`, etc.
                    let custom_task = detect_custom_task_marker(&self.body[range.clone()]);
                    self.block_stack.push(BlockFrame::ListItem {
                        task: custom_task,
                        blocks: Vec::new(),
                        pending_inlines: Vec::new(),
                        span: abs,
                    });
                }
                Tag::CodeBlock(kind) => {
                    let lang = match kind {
                        CodeBlockKind::Fenced(info) => {
                            let first = info.split_whitespace().next().unwrap_or("");
                            if first.is_empty() {
                                None
                            } else {
                                Some(first.to_string())
                            }
                        }
                        CodeBlockKind::Indented => None,
                    };
                    self.block_stack.push(BlockFrame::CodeBlock {
                        lang,
                        code: String::new(),
                        span: abs,
                    });
                }
                Tag::HtmlBlock => {
                    self.block_stack.push(BlockFrame::HtmlBlock {
                        html: String::new(),
                        span: abs,
                    });
                }
                Tag::Table(aligns) => {
                    let alignments = aligns
                        .into_iter()
                        .map(|a| match a {
                            Alignment::None => TableAlign::None,
                            Alignment::Left => TableAlign::Left,
                            Alignment::Center => TableAlign::Center,
                            Alignment::Right => TableAlign::Right,
                        })
                        .collect();
                    self.block_stack.push(BlockFrame::Table {
                        alignments,
                        header: Vec::new(),
                        rows: Vec::new(),
                        in_head: false,
                        current_row: Vec::new(),
                        current_cell: Vec::new(),
                        span: abs,
                    });
                }
                Tag::TableHead => {
                    if let Some(BlockFrame::Table {
                        in_head,
                        current_row,
                        ..
                    }) = self.block_stack.last_mut()
                    {
                        *in_head = true;
                        current_row.clear();
                    }
                }
                Tag::TableRow => {
                    if let Some(BlockFrame::Table { current_row, .. }) = self.block_stack.last_mut()
                    {
                        current_row.clear();
                    }
                }
                Tag::TableCell => {
                    if let Some(BlockFrame::Table { current_cell, .. }) =
                        self.block_stack.last_mut()
                    {
                        current_cell.clear();
                    }
                }
                Tag::FootnoteDefinition(label) => {
                    self.block_stack.push(BlockFrame::FootnoteDef {
                        label: label.to_string(),
                        blocks: Vec::new(),
                    });
                }
                Tag::Emphasis => self.inline_stack.push(InlineFrame::Emphasis(Vec::new())),
                Tag::Strong => self.inline_stack.push(InlineFrame::Strong(Vec::new())),
                Tag::Strikethrough => self
                    .inline_stack
                    .push(InlineFrame::Strikethrough(Vec::new())),
                Tag::Link {
                    dest_url, title, ..
                } => self.inline_stack.push(InlineFrame::Link {
                    dest: dest_url.to_string(),
                    title: title.to_string(),
                    children: Vec::new(),
                }),
                Tag::Image { dest_url, .. } => self.inline_stack.push(InlineFrame::Image {
                    dest: dest_url.to_string(),
                    alt: String::new(),
                }),
                _ => {}
            },
            Event::End(tag_end) => match tag_end {
                TagEnd::Heading(_) => {
                    if let Some(BlockFrame::Heading {
                        level,
                        inlines,
                        span,
                    }) = self.block_stack.pop()
                    {
                        let expanded = expand_ofm_inlines(inlines, &mut self.inline_ctx);
                        let (content, block_id) = extract_trailing_block_id(expanded);
                        let title_plain = OfmInline::plain_text(&content);
                        let slug = self.unique_slug(&title_plain);
                        self.toc.push(TocEntry {
                            level,
                            title: title_plain,
                            slug: slug.clone(),
                            span: span.clone(),
                        });
                        self.anchors.insert(
                            slug.clone(),
                            AnchorTarget::Heading {
                                slug: slug.clone(),
                                span: span.clone(),
                            },
                        );
                        if let Some(ref bid) = block_id {
                            self.anchors.insert(
                                format!("^{bid}"),
                                AnchorTarget::BlockId {
                                    id: bid.clone(),
                                    span: span.clone(),
                                },
                            );
                        }
                        self.push_block(OfmBlock::Heading {
                            level,
                            slug,
                            content,
                            block_id,
                            span,
                        });
                    }
                }
                TagEnd::Paragraph => {
                    if let Some(BlockFrame::Paragraph {
                        inlines,
                        display_math_only,
                        span,
                    }) = self.block_stack.pop()
                    {
                        if let Some(latex) = display_math_only {
                            let (rem_inlines, mut block_id) = extract_trailing_block_id(inlines);
                            let mut rem_non_break: Vec<OfmInline> = rem_inlines
                                .into_iter()
                                .filter(|i| {
                                    !matches!(i, OfmInline::SoftBreak | OfmInline::HardBreak)
                                        && !matches!(i, OfmInline::Text(t) if t.trim().is_empty())
                                })
                                .collect();
                            if block_id.is_none()
                                && let Some(id) = is_standalone_block_id(&rem_non_break)
                            {
                                block_id = Some(id);
                                rem_non_break.clear();
                            }
                            if rem_non_break.is_empty() {
                                if let Some(ref bid) = block_id {
                                    self.anchors.insert(
                                        format!("^{bid}"),
                                        AnchorTarget::BlockId {
                                            id: bid.clone(),
                                            span: span.clone(),
                                        },
                                    );
                                }
                                self.push_block(OfmBlock::DisplayMath {
                                    latex,
                                    block_id,
                                    span,
                                });
                                return;
                            }
                            // Mixed inline + display math fallback
                            let mut combined = vec![OfmInline::InlineMath(latex)];
                            combined.extend(rem_non_break);
                            let expanded = expand_ofm_inlines(combined, &mut self.inline_ctx);
                            self.push_block(OfmBlock::Paragraph {
                                content: expanded,
                                block_id,
                                span,
                            });
                            return;
                        }
                        let expanded = expand_ofm_inlines(inlines, &mut self.inline_ctx);
                        // Check if paragraph is a standalone block-id line `^id` attaching to preceding block
                        if let Some(standalone_id) = is_standalone_block_id(&expanded)
                            && self.attach_block_id_to_prev(&standalone_id, span.clone())
                        {
                            return;
                        }
                        let (content, block_id) = extract_trailing_block_id(expanded);
                        if let Some(ref bid) = block_id {
                            self.anchors.insert(
                                format!("^{bid}"),
                                AnchorTarget::BlockId {
                                    id: bid.clone(),
                                    span: span.clone(),
                                },
                            );
                        }
                        // Skip completely empty paragraphs left behind after stripping %%comments%%
                        if content.is_empty() && block_id.is_none() {
                            return;
                        }
                        self.push_block(OfmBlock::Paragraph {
                            content,
                            block_id,
                            span,
                        });
                    }
                }
                TagEnd::BlockQuote(_) => {
                    if let Some(BlockFrame::BlockQuote { children, span }) = self.block_stack.pop()
                    {
                        let block = promote_callout_or_blockquote(children, span, self.locale);
                        self.push_block(block);
                    }
                }
                TagEnd::List(_) => {
                    if let Some(BlockFrame::List {
                        ordered_start,
                        items,
                        span,
                    }) = self.block_stack.pop()
                    {
                        self.push_block(OfmBlock::List {
                            ordered_start,
                            items,
                            span,
                        });
                    }
                }
                TagEnd::Item => {
                    if let Some(BlockFrame::ListItem {
                        task,
                        mut blocks,
                        pending_inlines,
                        span,
                    }) = self.block_stack.pop()
                    {
                        if !pending_inlines.is_empty() {
                            let expanded =
                                expand_ofm_inlines(pending_inlines, &mut self.inline_ctx);
                            let (mut content, bid) = extract_trailing_block_id(expanded);
                            if task.is_some() {
                                strip_leading_custom_checkbox_text(&mut content);
                            }
                            blocks.push(OfmBlock::Paragraph {
                                content,
                                block_id: bid,
                                span: span.clone(),
                            });
                        } else if task.is_some()
                            && let Some(OfmBlock::Paragraph { content, .. }) = blocks.first_mut()
                        {
                            strip_leading_custom_checkbox_text(content);
                        }
                        let block_id = blocks.last().and_then(block_id_of).map(str::to_string);
                        if let Some(BlockFrame::List { items, .. }) = self.block_stack.last_mut() {
                            items.push(ListItem {
                                task,
                                blocks,
                                block_id,
                                span,
                            });
                        }
                    }
                }
                TagEnd::CodeBlock => {
                    if let Some(BlockFrame::CodeBlock { lang, code, span }) = self.block_stack.pop()
                    {
                        self.push_block(OfmBlock::CodeBlock {
                            lang,
                            code,
                            block_id: None,
                            span,
                        });
                    }
                }
                TagEnd::HtmlBlock => {
                    if let Some(BlockFrame::HtmlBlock { html, span }) = self.block_stack.pop() {
                        self.push_block(OfmBlock::HtmlBlock { html, span });
                    }
                }
                TagEnd::TableHead => {
                    if let Some(BlockFrame::Table {
                        header,
                        current_row,
                        in_head,
                        ..
                    }) = self.block_stack.last_mut()
                    {
                        *header = std::mem::take(current_row);
                        *in_head = false;
                    }
                }
                TagEnd::TableRow => {
                    if let Some(BlockFrame::Table {
                        rows,
                        current_row,
                        in_head,
                        ..
                    }) = self.block_stack.last_mut()
                        && !*in_head
                    {
                        rows.push(std::mem::take(current_row));
                    }
                }
                TagEnd::TableCell => {
                    if let Some(BlockFrame::Table {
                        current_row,
                        current_cell,
                        ..
                    }) = self.block_stack.last_mut()
                    {
                        let cell = std::mem::take(current_cell);
                        let expanded = expand_ofm_inlines(cell, &mut self.inline_ctx);
                        current_row.push(expanded);
                    }
                }
                TagEnd::Table => {
                    if let Some(BlockFrame::Table {
                        alignments,
                        header,
                        rows,
                        span,
                        ..
                    }) = self.block_stack.pop()
                    {
                        self.push_block(OfmBlock::Table {
                            alignments,
                            header,
                            rows,
                            block_id: None,
                            span,
                        });
                    }
                }
                TagEnd::FootnoteDefinition => {
                    if let Some(BlockFrame::FootnoteDef { label, blocks }) = self.block_stack.pop()
                    {
                        self.raw_footnotes.push((label, blocks));
                    }
                }
                TagEnd::Emphasis => {
                    if let Some(InlineFrame::Emphasis(v)) = self.inline_stack.pop() {
                        self.push_inline(OfmInline::Emphasis(v));
                    }
                }
                TagEnd::Strong => {
                    if let Some(InlineFrame::Strong(v)) = self.inline_stack.pop() {
                        self.push_inline(OfmInline::Strong(v));
                    }
                }
                TagEnd::Strikethrough => {
                    if let Some(InlineFrame::Strikethrough(v)) = self.inline_stack.pop() {
                        self.push_inline(OfmInline::Strikethrough(v));
                    }
                }
                TagEnd::Link => {
                    if let Some(InlineFrame::Link {
                        dest,
                        title,
                        children,
                    }) = self.inline_stack.pop()
                    {
                        self.push_inline(OfmInline::Link {
                            dest,
                            title,
                            children,
                        });
                    }
                }
                TagEnd::Image => {
                    if let Some(InlineFrame::Image { dest, alt }) = self.inline_stack.pop() {
                        let (clean_alt, width, height) = split_image_alt_dims(&alt);
                        self.push_inline(OfmInline::Image {
                            dest,
                            alt: clean_alt,
                            width,
                            height,
                        });
                    }
                }
                _ => {}
            },
            Event::Text(t) => {
                if let Some(BlockFrame::CodeBlock { code, .. }) = self.block_stack.last_mut() {
                    code.push_str(&t);
                } else {
                    self.push_inline(OfmInline::Text(t.to_string()));
                }
            }
            Event::Code(c) => {
                self.push_inline(OfmInline::Code(c.to_string()));
            }
            Event::InlineMath(m) => {
                self.push_inline(OfmInline::InlineMath(m.to_string()));
            }
            Event::DisplayMath(m) => {
                if let Some(BlockFrame::Paragraph {
                    inlines,
                    display_math_only,
                    ..
                }) = self.block_stack.last_mut()
                {
                    if inlines.is_empty() && display_math_only.is_none() {
                        *display_math_only = Some(m.to_string());
                    } else {
                        self.push_inline(OfmInline::InlineMath(m.to_string()));
                    }
                } else {
                    self.push_block(OfmBlock::DisplayMath {
                        latex: m.to_string(),
                        block_id: None,
                        span: abs,
                    });
                }
            }
            Event::SoftBreak => {
                if self.strict_line_breaks {
                    self.push_inline(OfmInline::SoftBreak);
                } else {
                    self.push_inline(OfmInline::HardBreak);
                }
            }
            Event::HardBreak => self.push_inline(OfmInline::HardBreak),
            Event::Rule => self.push_block(OfmBlock::ThematicBreak { span: abs }),
            Event::TaskListMarker(checked) => {
                if let Some(BlockFrame::ListItem { task, .. }) = self.block_stack.last_mut()
                    && task.is_none()
                {
                    *task = Some(if checked { 'x' } else { ' ' });
                }
            }
            Event::FootnoteReference(label) => {
                let num = self.inline_ctx.assign_number(&label);
                self.push_inline(OfmInline::FootnoteRef {
                    label: label.to_string(),
                    number: num,
                });
            }
            Event::Html(html) => {
                if let Some(BlockFrame::HtmlBlock { html: buf, .. }) = self.block_stack.last_mut() {
                    buf.push_str(&html);
                } else {
                    self.push_block(OfmBlock::HtmlBlock {
                        html: html.to_string(),
                        span: abs,
                    });
                }
            }
            Event::InlineHtml(html) => {
                self.push_inline(OfmInline::InlineHtml(html.to_string()));
            }
        }
    }

    fn unique_slug(&mut self, title: &str) -> String {
        let base = slugify(title);
        let entry = self.slug_counts.entry(base.clone()).or_insert(0);
        *entry += 1;
        if *entry == 1 {
            base
        } else {
            format!("{base}-{}", *entry - 1)
        }
    }

    fn attach_block_id_to_prev(&mut self, id: &str, span: Range<usize>) -> bool {
        let siblings = match self.block_stack.last_mut() {
            Some(BlockFrame::Root(v))
            | Some(BlockFrame::BlockQuote { children: v, .. })
            | Some(BlockFrame::ListItem { blocks: v, .. })
            | Some(BlockFrame::FootnoteDef { blocks: v, .. }) => v,
            _ => return false,
        };
        let Some(last) = siblings.last_mut() else {
            return false;
        };
        match last {
            OfmBlock::Heading { block_id, .. }
            | OfmBlock::Paragraph { block_id, .. }
            | OfmBlock::BlockQuote { block_id, .. }
            | OfmBlock::CodeBlock { block_id, .. }
            | OfmBlock::DisplayMath { block_id, .. }
            | OfmBlock::Table { block_id, .. } => {
                *block_id = Some(id.to_string());
                self.anchors.insert(
                    format!("^{id}"),
                    AnchorTarget::BlockId {
                        id: id.to_string(),
                        span,
                    },
                );
                true
            }
            _ => false,
        }
    }

    fn finish(mut self, frontmatter: Frontmatter) -> OfmDocument {
        let blocks = match self.block_stack.pop() {
            Some(BlockFrame::Root(v)) => v,
            _ => Vec::new(),
        };

        let mut footnotes = Vec::new();
        for (label, fn_blocks) in self.raw_footnotes {
            let number = self.inline_ctx.assign_number(&label);
            footnotes.push(FootnoteDef {
                label,
                number,
                blocks: fn_blocks,
            });
        }
        footnotes.extend(self.inline_ctx.inline_footnotes);
        footnotes.sort_by_key(|f| f.number);

        OfmDocument {
            frontmatter,
            blocks,
            footnotes,
            toc: self.toc,
            anchors: self.anchors,
        }
    }
}

fn block_id_of(block: &OfmBlock) -> Option<&str> {
    match block {
        OfmBlock::Heading { block_id, .. }
        | OfmBlock::Paragraph { block_id, .. }
        | OfmBlock::BlockQuote { block_id, .. }
        | OfmBlock::CodeBlock { block_id, .. }
        | OfmBlock::DisplayMath { block_id, .. }
        | OfmBlock::Table { block_id, .. } => block_id.as_deref(),
        _ => None,
    }
}

/// Detect Obsidian custom task checkboxes such as `- [/]`, `- [-]`, `- [?]`, `* [>]`.
fn detect_custom_task_marker(raw_item: &str) -> Option<char> {
    let trimmed = raw_item.trim_start();
    let after_bullet = if let Some(rest) = trimmed
        .strip_prefix("- ")
        .or_else(|| trimmed.strip_prefix("* "))
        .or_else(|| trimmed.strip_prefix("+ "))
    {
        rest
    } else {
        // Ordered list item: digits + `. ` or `) `
        let digits = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits == 0 {
            return None;
        }
        let after_num = &trimmed[digits..];
        after_num
            .strip_prefix(". ")
            .or_else(|| after_num.strip_prefix(") "))?
    };

    let after_bullet = after_bullet.trim_start();
    let bytes = after_bullet.as_bytes();
    if bytes.len() >= 4 && bytes[0] == b'[' && bytes[2] == b']' && bytes[3].is_ascii_whitespace() {
        let marker = bytes[1] as char;
        // Standard `[ ]`/`[x]`/`[X]` are already consumed by pulldown-cmark, custom chars remain in text
        return Some(marker);
    }
    None
}

fn strip_leading_custom_checkbox_text(content: &mut [OfmInline]) {
    if let Some(OfmInline::Text(first)) = content.first_mut() {
        let bytes = first.as_bytes();
        if bytes.len() >= 4 && bytes[0] == b'[' && bytes[2] == b']' && bytes[3] == b' ' {
            *first = first[4..].to_string();
        }
    }
}

/// Promote a blockquote whose first paragraph begins with `[!type][+-]? Optional title` into a `Callout`.
fn promote_callout_or_blockquote(
    mut children: Vec<OfmBlock>,
    span: Range<usize>,
    locale: Locale,
) -> OfmBlock {
    let header_match = if let Some(OfmBlock::Paragraph { content, .. }) = children.first() {
        parse_callout_header(content, locale)
    } else {
        None
    };

    let Some((callout_type, fold, title, remainder_first_para)) = header_match else {
        return OfmBlock::BlockQuote {
            children,
            block_id: None,
            span,
        };
    };

    if remainder_first_para.is_empty() {
        children.remove(0);
    } else if let Some(OfmBlock::Paragraph { content, .. }) = children.first_mut() {
        *content = remainder_first_para;
    }

    OfmBlock::Callout {
        callout_type,
        fold,
        title,
        children,
        span,
    }
}

fn parse_callout_header(
    inlines: &[OfmInline],
    locale: Locale,
) -> Option<(String, CalloutFold, Vec<OfmInline>, Vec<OfmInline>)> {
    let Some(OfmInline::Text(first_text)) = inlines.first() else {
        return None;
    };
    let rest = first_text.strip_prefix("[!")?;
    let close_bracket = rest.find(']')?;
    let raw_type = &rest[..close_bracket];
    if raw_type.is_empty()
        || !raw_type
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return None;
    }
    let after_bracket = &rest[close_bracket + 1..];
    let (fold, title_tail) = if let Some(r) = after_bracket.strip_prefix('+') {
        (CalloutFold::Expanded, r)
    } else if let Some(r) = after_bracket.strip_prefix('-') {
        (CalloutFold::Collapsed, r)
    } else {
        (CalloutFold::None, after_bracket)
    };

    if !title_tail.is_empty() && !title_tail.starts_with(char::is_whitespace) {
        return None;
    }

    // Split inlines at the first line break (HardBreak or SoftBreak)
    let mut title_inlines = Vec::new();
    let trimmed_tail = title_tail.trim_start_matches(' ');
    if !trimmed_tail.is_empty() {
        title_inlines.push(OfmInline::Text(trimmed_tail.to_string()));
    }

    let mut split_idx = inlines.len();
    for (idx, item) in inlines.iter().enumerate().skip(1) {
        if matches!(item, OfmInline::HardBreak | OfmInline::SoftBreak) {
            split_idx = idx;
            break;
        }
        title_inlines.push(item.clone());
    }

    let remainder = if split_idx + 1 < inlines.len() {
        inlines[split_idx + 1..].to_vec()
    } else {
        Vec::new()
    };

    let canonical = canonical_callout_type(raw_type);
    if title_inlines.is_empty() {
        title_inlines.push(OfmInline::Text(locale.callout_title(raw_type)));
    }

    Some((canonical, fold, title_inlines, remainder))
}

pub fn canonical_callout_type(raw: &str) -> String {
    match raw.to_ascii_lowercase().as_str() {
        "abstract" | "summary" | "tldr" => "abstract".to_string(),
        "tip" | "hint" | "important" => "tip".to_string(),
        "success" | "check" | "done" => "success".to_string(),
        "question" | "help" | "faq" => "question".to_string(),
        "warning" | "caution" | "attention" => "warning".to_string(),
        "failure" | "fail" | "missing" => "failure".to_string(),
        "danger" | "error" => "danger".to_string(),
        "quote" | "cite" => "quote".to_string(),
        other => other.to_string(),
    }
}

fn is_valid_block_id(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

fn is_standalone_block_id(inlines: &[OfmInline]) -> Option<String> {
    if inlines.len() != 1 {
        return None;
    }
    if let OfmInline::Text(t) = &inlines[0] {
        let trimmed = t.trim();
        if let Some(id) = trimmed.strip_prefix('^')
            && is_valid_block_id(id)
        {
            return Some(id.to_string());
        }
    }
    None
}

fn extract_trailing_block_id(mut inlines: Vec<OfmInline>) -> (Vec<OfmInline>, Option<String>) {
    let mut found = None;
    if let Some(OfmInline::Text(last)) = inlines.last_mut() {
        let trimmed_end = last.trim_end();
        if let Some(pos) = trimmed_end.rfind(" ^") {
            let candidate = &trimmed_end[pos + 2..];
            if is_valid_block_id(candidate) {
                found = Some(candidate.to_string());
                last.truncate(pos);
            }
        }
    }
    if matches!(inlines.last(), Some(OfmInline::Text(s)) if s.is_empty()) {
        inlines.pop();
    }
    (inlines, found)
}

fn split_image_alt_dims(alt: &str) -> (String, Option<u32>, Option<u32>) {
    if let Some((clean, spec)) = alt.rsplit_once('|')
        && let Some((w, h)) = parse_image_dimensions(spec.trim())
    {
        return (clean.trim().to_string(), Some(w), h);
    }
    (alt.to_string(), None, None)
}

fn slugify(title: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in title.trim().chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_dash = false;
        } else if (ch.is_whitespace() || ch == '-' || ch == '_') && !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comments_cross_formatted_nodes_without_changing_source_spans() {
        let src = "前%%**隐私** [链接](url) `code`%%后%%另一个%%。\n\n%%跨行\n注释%%\n# 标题\n";
        let doc = parse_ofm(src, &ParseOptions::default());
        assert_eq!(doc.blocks.len(), 2);
        let OfmBlock::Paragraph { content, .. } = &doc.blocks[0] else {
            panic!()
        };
        assert_eq!(OfmInline::plain_text(content), "前后。");
        assert_eq!(doc.toc[0].span.start, src.find("# 标题").unwrap());
        assert_eq!(doc.toc[0].span.end, src.len());
    }

    #[test]
    fn comments_preserve_code_and_escaped_or_unmatched_markers() {
        let src = "`%%inline%%` %%**hidden**%% \\%%visible%%\n\n```rust\n%%block%%\n```\n";
        let doc = parse_ofm(src, &ParseOptions::default());
        let OfmBlock::Paragraph { content, .. } = &doc.blocks[0] else {
            panic!()
        };
        assert_eq!(OfmInline::plain_text(content), "%%inline%%  %%visible%%");
        let OfmBlock::CodeBlock { code, .. } = &doc.blocks[1] else {
            panic!()
        };
        assert_eq!(code, "%%block%%\n");
    }

    #[test]
    fn callout_labels_preserve_alias_meaning_and_explicit_titles() {
        let src = "> [!FAQ]\n> Body\n\n> [!warning] Warning\n> Body\n\n> [!custom-tag]\n> Body";
        let titles = |locale| {
            let doc = parse_ofm_with_locale(src, &ParseOptions::default(), locale);
            doc.blocks
                .iter()
                .map(|block| {
                    let OfmBlock::Callout {
                        callout_type,
                        title,
                        ..
                    } = block
                    else {
                        panic!("expected callout, got {block:?}");
                    };
                    (callout_type.clone(), OfmInline::plain_text(title))
                })
                .collect::<Vec<_>>()
        };
        let en = titles(Locale::En);
        let zh = titles(Locale::ZhCn);
        assert_eq!(en[0], ("question".into(), "FAQ".into()));
        assert_eq!(zh[0], ("question".into(), "常见问题".into()));
        assert_eq!(en[1..], zh[1..]);
        assert_eq!(zh[1].1, "Warning");
        assert_eq!(zh[2].1, "Custom-tag");
    }

    #[test]
    fn parses_frontmatter_and_core_ofm_constructs() {
        let md = r#"---
title: Obsidian 测试笔记
cssclasses:
  - academic-paper
  - wide-table
tags: [research/typography, rust]
---

# 标题一

这里包含 ==高亮文本==、%%这是一段隐藏注释%%、[[目标笔记#小节|别名]]、![[配图.png|320x180]]、#嵌套/标签 以及行内脚注^[这是行内脚注]。 ^intro-para

> [!tip]- 折叠提示标题
> 第一行内容
> > [!warning] 嵌套警告
> > 内部细节

- [ ] 待办
- [/] 进行中
- [-] 已取消
- [x] 已完成
"#;
        let doc = parse_ofm(md, &ParseOptions::default());
        assert_eq!(doc.frontmatter.title.as_deref(), Some("Obsidian 测试笔记"));
        assert_eq!(
            doc.frontmatter.cssclasses,
            vec!["academic-paper", "wide-table"]
        );
        assert_eq!(doc.frontmatter.tags, vec!["research/typography", "rust"]);
        assert!(doc.anchors.contains_key("^intro-para"));
        assert_eq!(doc.toc.len(), 1);
        assert_eq!(doc.footnotes.len(), 1);

        // Verify paragraph inline constructs and comment stripping
        let para = match &doc.blocks[1] {
            OfmBlock::Paragraph {
                content, block_id, ..
            } => {
                assert_eq!(block_id.as_deref(), Some("intro-para"));
                content
            }
            other => panic!("expected paragraph, got {other:?}"),
        };
        assert!(para.iter().any(|i| matches!(i, OfmInline::Highlight(_))));
        assert!(para.iter().any(|i| matches!(
            i,
            OfmInline::Wikilink { target, subpath: Some(sp), alias: Some(al), embed: false, .. }
            if target == "目标笔记" && sp == "小节" && al == "别名"
        )));
        assert!(para.iter().any(|i| matches!(
            i,
            OfmInline::Wikilink { target, embed: true, width: Some(320), height: Some(180), .. }
            if target == "配图.png"
        )));
        assert!(
            para.iter()
                .any(|i| matches!(i, OfmInline::Tag(t) if t == "嵌套/标签"))
        );
        assert!(!OfmInline::plain_text(para).contains("隐藏注释"));

        // Verify nested callout
        match &doc.blocks[2] {
            OfmBlock::Callout {
                callout_type,
                fold,
                children,
                ..
            } => {
                assert_eq!(callout_type, "tip");
                assert_eq!(*fold, CalloutFold::Collapsed);
                assert!(children.iter().any(|b| matches!(
                    b,
                    OfmBlock::Callout { callout_type, .. } if callout_type == "warning"
                )));
            }
            other => panic!("expected callout, got {other:?}"),
        }

        // Verify custom task checkbox markers
        match &doc.blocks[3] {
            OfmBlock::List { items, .. } => {
                let markers: Vec<Option<char>> = items.iter().map(|i| i.task).collect();
                assert_eq!(markers, vec![Some(' '), Some('/'), Some('-'), Some('x')]);
            }
            other => panic!("expected list, got {other:?}"),
        }
    }

    #[test]
    fn parses_display_math_with_trailing_or_nextline_block_id() {
        let md = r#"
$$
d = (l + b)^2 + p^2
$$ ^same-line

$$
E = mc^2
$$
^next-line
"#;
        let doc = parse_ofm(md, &ParseOptions::default());
        assert_eq!(doc.blocks.len(), 2);
        match &doc.blocks[0] {
            OfmBlock::DisplayMath {
                latex, block_id, ..
            } => {
                assert!(latex.contains("d = (l + b)^2"));
                assert_eq!(block_id.as_deref(), Some("same-line"));
            }
            other => panic!("expected DisplayMath, got {other:?}"),
        }
        match &doc.blocks[1] {
            OfmBlock::DisplayMath {
                latex, block_id, ..
            } => {
                assert!(latex.contains("E = mc^2"));
                assert_eq!(block_id.as_deref(), Some("next-line"));
            }
            other => panic!("expected DisplayMath, got {other:?}"),
        }
        assert!(doc.anchors.contains_key("^same-line"));
        assert!(doc.anchors.contains_key("^next-line"));
    }
}
