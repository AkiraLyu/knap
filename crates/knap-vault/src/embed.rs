use std::collections::HashSet;
use std::path::{Path, PathBuf};

use knap_i18n::Locale;
use knap_ofm::{
    BaseViewData, BaseViewType, ListItem, OfmBlock, OfmDocument, OfmInline, ParseOptions,
    parse_ofm_with_locale,
};

use crate::bases::evaluate_base_yaml_with_locale;
use crate::index::VaultIndex;
use crate::query::evaluate_query_block;

const MAX_EMBED_DEPTH: usize = 6;

#[derive(Debug, Default, Clone, Copy)]
pub struct EmbedStats {
    pub note_embeds_expanded: usize,
    pub image_embeds_resolved: usize,
    pub cycles_broken: usize,
    pub unresolved_links: usize,
}

pub fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|s| s.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg"
            )
        })
}

pub fn resolve_media_path(
    dest: &str,
    from_file: Option<&Path>,
    vault: Option<&VaultIndex>,
) -> Option<PathBuf> {
    if dest.starts_with("http://") || dest.starts_with("https://") {
        return None;
    }
    let p = Path::new(dest);
    if p.is_absolute() && p.is_file() {
        return Some(p.to_path_buf());
    }
    if let Some(base) = from_file.and_then(Path::parent) {
        let joined = base.join(dest);
        if joined.is_file() {
            return Some(joined);
        }
    }
    if let Some(v) = vault {
        return v.resolve_target(dest, from_file);
    }
    None
}

/// Recursively expand Obsidian `![[...]]` note/heading/block embeds and image embeds,
/// mark unresolved `[[...]]` wikilinks, and break circular references safely.
pub fn expand_document_embeds(
    doc: &OfmDocument,
    source_file: Option<&Path>,
    vault: &VaultIndex,
    opts: &ParseOptions,
) -> (OfmDocument, EmbedStats) {
    expand_document_embeds_with_locale(doc, source_file, vault, opts, Locale::default())
}

struct ExpandOptions<'a> {
    parse: &'a ParseOptions,
    locale: Locale,
}

pub fn expand_document_embeds_with_locale(
    doc: &OfmDocument,
    source_file: Option<&Path>,
    vault: &VaultIndex,
    parse: &ParseOptions,
    locale: Locale,
) -> (OfmDocument, EmbedStats) {
    let mut visited = HashSet::new();
    if let Some(src) = source_file {
        let canon = std::fs::canonicalize(src).unwrap_or_else(|_| src.to_path_buf());
        visited.insert(format!("{}#", canon.display()));
    }
    let mut stats = EmbedStats::default();

    let blocks = expand_blocks(
        &doc.blocks,
        doc,
        source_file,
        vault,
        &ExpandOptions { parse, locale },
        &mut visited,
        0,
        &mut stats,
    );

    let mut out = doc.clone();
    out.blocks = blocks;
    (out, stats)
}

#[allow(clippy::too_many_arguments)]
fn expand_blocks(
    blocks: &[OfmBlock],
    cur_doc: &OfmDocument,
    source_file: Option<&Path>,
    vault: &VaultIndex,
    opts: &ExpandOptions<'_>,
    visited: &mut HashSet<String>,
    depth: usize,
    stats: &mut EmbedStats,
) -> Vec<OfmBlock> {
    let mut out = Vec::with_capacity(blocks.len());

    for block in blocks {
        match block {
            OfmBlock::Paragraph {
                content,
                block_id,
                span,
            } => {
                // Check if paragraph contains block-level transclusions (`![[Note]]`, `.canvas`, `.pdf`, `.base`)
                let has_block_embed = content
                    .iter()
                    .any(|i| is_block_embed(i, source_file, vault));
                if !has_block_embed {
                    let resolved_inlines = resolve_inlines(content, source_file, vault, stats);
                    out.push(OfmBlock::Paragraph {
                        content: resolved_inlines,
                        block_id: block_id.clone(),
                        span: span.clone(),
                    });
                } else {
                    let mut pending_inlines = Vec::new();
                    for item in content {
                        if let OfmInline::Wikilink {
                            target,
                            subpath,
                            alias,
                            embed: true,
                            width,
                            height,
                            ..
                        } = item
                        {
                            if is_block_embed(item, source_file, vault) {
                                if !pending_inlines.is_empty() {
                                    let resolved = resolve_inlines(
                                        &pending_inlines,
                                        source_file,
                                        vault,
                                        stats,
                                    );
                                    out.push(OfmBlock::Paragraph {
                                        content: resolved,
                                        block_id: None,
                                        span: span.clone(),
                                    });
                                    pending_inlines.clear();
                                }
                                let embed_blocks = build_block_embed(
                                    target,
                                    subpath.as_deref(),
                                    alias.as_deref(),
                                    *width,
                                    *height,
                                    cur_doc,
                                    source_file,
                                    vault,
                                    opts,
                                    visited,
                                    depth,
                                    span.clone(),
                                    stats,
                                );
                                out.extend(embed_blocks);
                                continue;
                            }
                        }
                        pending_inlines.push(item.clone());
                    }
                    if !pending_inlines.is_empty() {
                        let resolved = resolve_inlines(&pending_inlines, source_file, vault, stats);
                        out.push(OfmBlock::Paragraph {
                            content: resolved,
                            block_id: block_id.clone(),
                            span: span.clone(),
                        });
                    }
                }
            }
            OfmBlock::Heading {
                level,
                slug,
                content,
                block_id,
                span,
            } => {
                out.push(OfmBlock::Heading {
                    level: *level,
                    slug: slug.clone(),
                    content: resolve_inlines(content, source_file, vault, stats),
                    block_id: block_id.clone(),
                    span: span.clone(),
                });
            }
            OfmBlock::BlockQuote {
                children,
                block_id,
                span,
            } => {
                out.push(OfmBlock::BlockQuote {
                    children: expand_blocks(
                        children,
                        cur_doc,
                        source_file,
                        vault,
                        opts,
                        visited,
                        depth,
                        stats,
                    ),
                    block_id: block_id.clone(),
                    span: span.clone(),
                });
            }
            OfmBlock::Callout {
                callout_type,
                fold,
                title,
                children,
                span,
            } => {
                out.push(OfmBlock::Callout {
                    callout_type: callout_type.clone(),
                    fold: *fold,
                    title: resolve_inlines(title, source_file, vault, stats),
                    children: expand_blocks(
                        children,
                        cur_doc,
                        source_file,
                        vault,
                        opts,
                        visited,
                        depth,
                        stats,
                    ),
                    span: span.clone(),
                });
            }
            OfmBlock::List {
                ordered_start,
                items,
                span,
            } => {
                let new_items = items
                    .iter()
                    .map(|item| ListItem {
                        task: item.task,
                        blocks: expand_blocks(
                            &item.blocks,
                            cur_doc,
                            source_file,
                            vault,
                            opts,
                            visited,
                            depth,
                            stats,
                        ),
                        block_id: item.block_id.clone(),
                        span: item.span.clone(),
                    })
                    .collect();
                out.push(OfmBlock::List {
                    ordered_start: *ordered_start,
                    items: new_items,
                    span: span.clone(),
                });
            }
            OfmBlock::Table {
                alignments,
                header,
                rows,
                block_id,
                span,
            } => {
                let new_header = header
                    .iter()
                    .map(|cell| resolve_inlines(cell, source_file, vault, stats))
                    .collect();
                let new_rows = rows
                    .iter()
                    .map(|row| {
                        row.iter()
                            .map(|cell| resolve_inlines(cell, source_file, vault, stats))
                            .collect()
                    })
                    .collect();
                out.push(OfmBlock::Table {
                    alignments: alignments.clone(),
                    header: new_header,
                    rows: new_rows,
                    block_id: block_id.clone(),
                    span: span.clone(),
                });
            }
            OfmBlock::CodeBlock {
                lang, code, span, ..
            } => {
                if lang
                    .as_deref()
                    .is_some_and(|l| l.eq_ignore_ascii_case("base"))
                {
                    let views = evaluate_base_yaml_with_locale(
                        code,
                        vault,
                        None,
                        false,
                        span.clone(),
                        opts.locale,
                    );
                    for v in views {
                        out.push(OfmBlock::BaseView(v));
                    }
                } else if lang
                    .as_deref()
                    .is_some_and(|l| l.eq_ignore_ascii_case("query"))
                {
                    let qres = evaluate_query_block(code, vault, span.clone());
                    out.push(OfmBlock::QueryResults(qres));
                } else {
                    out.push(block.clone());
                }
            }
            other => out.push(other.clone()),
        }
    }

    out
}

fn is_special_embed_ext(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "canvas" => Some("canvas"),
        "pdf" => Some("pdf"),
        "base" => Some("base"),
        _ => None,
    }
}

fn is_block_embed(item: &OfmInline, source_file: Option<&Path>, vault: &VaultIndex) -> bool {
    let OfmInline::Wikilink {
        target,
        embed: true,
        ..
    } = item
    else {
        return false;
    };
    if target.is_empty() {
        return true; // Self-embed `![[#Heading]]` or `![[#^block-id]]`
    }
    if is_image_path(Path::new(target)) {
        return false;
    }
    if is_special_embed_ext(Path::new(target)).is_some() {
        return true;
    }
    if let Some(path) = vault.resolve_target(target, source_file) {
        if is_special_embed_ext(&path).is_some() {
            return true;
        }
        return path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("md"));
    }
    // Unresolved non-media embeds default to note embed card (showing unresolved notice)
    !target.contains('.')
}

#[allow(clippy::too_many_arguments)]
fn build_block_embed(
    target: &str,
    subpath: Option<&str>,
    alias: Option<&str>,
    width: Option<u32>,
    height: Option<u32>,
    cur_doc: &OfmDocument,
    source_file: Option<&Path>,
    vault: &VaultIndex,
    opts: &ExpandOptions<'_>,
    visited: &mut HashSet<String>,
    depth: usize,
    span: std::ops::Range<usize>,
    stats: &mut EmbedStats,
) -> Vec<OfmBlock> {
    let resolved_opt = if target.is_empty() {
        None
    } else {
        vault.resolve_target(target, source_file)
    };
    let special = resolved_opt
        .as_deref()
        .and_then(is_special_embed_ext)
        .or_else(|| is_special_embed_ext(Path::new(target)));

    if let Some(kind) = special {
        let Some(path) = resolved_opt else {
            stats.unresolved_links += 1;
            return vec![OfmBlock::Embed {
                target: target.to_string(),
                subpath: subpath.map(str::to_string),
                title: alias.unwrap_or(target).to_string(),
                resolved_path: None,
                error: Some(opts.locale.unresolved_embed(kind, target)),
                children: Vec::new(),
                span,
            }];
        };
        let title = alias
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                path.file_name()
                    .and_then(|s| s.to_str())
                    .map(str::to_string)
            });

        return match kind {
            "canvas" => {
                stats.note_embeds_expanded += 1;
                vec![OfmBlock::CanvasEmbed {
                    path: path.display().to_string(),
                    title,
                    width,
                    height,
                    span,
                }]
            }
            "pdf" => {
                stats.note_embeds_expanded += 1;
                vec![OfmBlock::PdfEmbed {
                    path: path.display().to_string(),
                    title,
                    subpath: subpath.map(str::to_string),
                    width,
                    height,
                    all_pages: false,
                    span,
                }]
            }
            "base" => {
                stats.note_embeds_expanded += 1;
                match std::fs::read_to_string(&path) {
                    Ok(yaml) => evaluate_base_yaml_with_locale(
                        &yaml,
                        vault,
                        subpath,
                        false,
                        span,
                        opts.locale,
                    )
                    .into_iter()
                    .map(OfmBlock::BaseView)
                    .collect(),
                    Err(e) => vec![OfmBlock::BaseView(BaseViewData {
                        view_name: title.unwrap_or_else(|| target.to_string()),
                        view_type: BaseViewType::Table,
                        columns: Vec::new(),
                        groups: Vec::new(),
                        summaries: Vec::new(),
                        total_rows: 0,
                        error: Some(opts.locale.file_error(opts.locale.read_base(), &path, e)),
                        span,
                    })],
                }
            }
            _ => Vec::new(),
        };
    }

    vec![build_note_embed(
        target,
        subpath,
        alias,
        cur_doc,
        source_file,
        vault,
        opts,
        visited,
        depth,
        span,
        stats,
    )]
}

#[allow(clippy::too_many_arguments)]
fn build_note_embed(
    target: &str,
    subpath: Option<&str>,
    alias: Option<&str>,
    cur_doc: &OfmDocument,
    source_file: Option<&Path>,
    vault: &VaultIndex,
    opts: &ExpandOptions<'_>,
    visited: &mut HashSet<String>,
    depth: usize,
    span: std::ops::Range<usize>,
    stats: &mut EmbedStats,
) -> OfmBlock {
    let title = alias
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| match subpath {
            Some(sp) if !target.is_empty() => format!("{target} > {sp}"),
            Some(sp) => sp.to_string(),
            None => target.to_string(),
        });

    if depth >= MAX_EMBED_DEPTH {
        stats.cycles_broken += 1;
        return OfmBlock::Embed {
            target: target.to_string(),
            subpath: subpath.map(str::to_string),
            title,
            resolved_path: None,
            error: Some(opts.locale.embed_limit(MAX_EMBED_DEPTH)),
            children: Vec::new(),
            span,
        };
    }

    let (resolved_path, target_doc) = if target.is_empty() {
        (source_file.map(Path::to_path_buf), Some(cur_doc.clone()))
    } else if let Some(path) = vault.resolve_target(target, source_file) {
        let parsed = std::fs::read_to_string(&path)
            .ok()
            .map(|src| parse_ofm_with_locale(&src, opts.parse, opts.locale));
        (Some(path), parsed)
    } else {
        (None, None)
    };

    let Some(doc) = target_doc else {
        stats.unresolved_links += 1;
        return OfmBlock::Embed {
            target: target.to_string(),
            subpath: subpath.map(str::to_string),
            title,
            resolved_path: None,
            error: Some(opts.locale.unresolved_embed("note", target)),
            children: Vec::new(),
            span,
        };
    };

    let canon_key = match &resolved_path {
        Some(p) => {
            let c = std::fs::canonicalize(p).unwrap_or_else(|_| p.clone());
            format!("{}#{}", c.display(), subpath.unwrap_or(""))
        }
        None => format!("self#{}", subpath.unwrap_or("")),
    };

    if visited.contains(&canon_key) {
        stats.cycles_broken += 1;
        return OfmBlock::Embed {
            target: target.to_string(),
            subpath: subpath.map(str::to_string),
            title,
            resolved_path: resolved_path.map(|p| p.display().to_string()),
            error: Some(opts.locale.field(opts.locale.circular_embed(), target)),
            children: Vec::new(),
            span,
        };
    }

    let extracted = match subpath {
        Some(sp) if sp.starts_with('^') => {
            let bid = sp.trim_start_matches('^');
            extract_block_by_id(&doc.blocks, bid)
        }
        Some(heading) => extract_heading_section(&doc.blocks, heading),
        None => doc.blocks.clone(),
    };

    if extracted.is_empty() {
        return OfmBlock::Embed {
            target: target.to_string(),
            subpath: subpath.map(str::to_string),
            title,
            resolved_path: resolved_path.map(|p| p.display().to_string()),
            error: Some(
                opts.locale
                    .field(opts.locale.missing_section(), subpath.unwrap_or(target)),
            ),
            children: Vec::new(),
            span,
        };
    }

    visited.insert(canon_key.clone());
    stats.note_embeds_expanded += 1;
    let expanded_children = expand_blocks(
        &extracted,
        &doc,
        resolved_path.as_deref(),
        vault,
        opts,
        visited,
        depth + 1,
        stats,
    );
    visited.remove(&canon_key);

    OfmBlock::Embed {
        target: target.to_string(),
        subpath: subpath.map(str::to_string),
        title,
        resolved_path: resolved_path.map(|p| p.display().to_string()),
        error: None,
        children: expanded_children,
        span,
    }
}

fn extract_heading_section(blocks: &[OfmBlock], target_heading: &str) -> Vec<OfmBlock> {
    let want = target_heading.trim().to_lowercase();
    let mut start_idx = None;
    let mut start_level = 0u8;

    for (idx, b) in blocks.iter().enumerate() {
        if let OfmBlock::Heading {
            level,
            slug,
            content,
            ..
        } = b
        {
            let plain = OfmInline::plain_text(content).trim().to_lowercase();
            if plain == want || slug.to_lowercase() == want {
                start_idx = Some(idx);
                start_level = *level;
                break;
            }
        }
    }

    let Some(sidx) = start_idx else {
        return Vec::new();
    };

    let mut result = vec![blocks[sidx].clone()];
    for b in &blocks[sidx + 1..] {
        if let OfmBlock::Heading { level, .. } = b {
            if *level <= start_level {
                break;
            }
        }
        result.push(b.clone());
    }
    result
}

fn extract_block_by_id(blocks: &[OfmBlock], want_id: &str) -> Vec<OfmBlock> {
    for b in blocks {
        let matched = match b {
            OfmBlock::Heading { block_id, .. }
            | OfmBlock::Paragraph { block_id, .. }
            | OfmBlock::BlockQuote { block_id, .. }
            | OfmBlock::CodeBlock { block_id, .. }
            | OfmBlock::DisplayMath { block_id, .. }
            | OfmBlock::Table { block_id, .. } => block_id.as_deref() == Some(want_id),
            _ => false,
        };
        if matched {
            return vec![b.clone()];
        }
        match b {
            OfmBlock::BlockQuote { children, .. } | OfmBlock::Callout { children, .. } => {
                let sub = extract_block_by_id(children, want_id);
                if !sub.is_empty() {
                    return sub;
                }
            }
            OfmBlock::List { items, .. } => {
                for item in items {
                    if item.block_id.as_deref() == Some(want_id) {
                        return item.blocks.clone();
                    }
                    let sub = extract_block_by_id(&item.blocks, want_id);
                    if !sub.is_empty() {
                        return sub;
                    }
                }
            }
            _ => {}
        }
    }
    Vec::new()
}

fn resolve_inlines(
    inlines: &[OfmInline],
    source_file: Option<&Path>,
    vault: &VaultIndex,
    stats: &mut EmbedStats,
) -> Vec<OfmInline> {
    let mut out = Vec::with_capacity(inlines.len());
    for item in inlines {
        match item {
            OfmInline::Wikilink {
                target,
                subpath,
                alias,
                embed,
                width,
                height,
                ..
            } => {
                if *embed && is_image_path(Path::new(target)) {
                    if let Some(resolved) = vault.resolve_target(target, source_file) {
                        stats.image_embeds_resolved += 1;
                        out.push(OfmInline::Image {
                            dest: resolved.display().to_string(),
                            alt: alias.clone().unwrap_or_else(|| target.clone()),
                            width: *width,
                            height: *height,
                        });
                        continue;
                    }
                }
                let resolved =
                    target.is_empty() || vault.resolve_target(target, source_file).is_some();
                if !resolved {
                    stats.unresolved_links += 1;
                }
                out.push(OfmInline::Wikilink {
                    target: target.clone(),
                    subpath: subpath.clone(),
                    alias: alias.clone(),
                    embed: *embed,
                    width: *width,
                    height: *height,
                    resolved,
                });
            }
            OfmInline::Image {
                dest,
                alt,
                width,
                height,
            } => {
                let resolved_dest = resolve_media_path(dest, source_file, Some(vault))
                    .map(|p| {
                        stats.image_embeds_resolved += 1;
                        p.display().to_string()
                    })
                    .unwrap_or_else(|| dest.clone());
                out.push(OfmInline::Image {
                    dest: resolved_dest,
                    alt: alt.clone(),
                    width: *width,
                    height: *height,
                });
            }
            OfmInline::Emphasis(c) => out.push(OfmInline::Emphasis(resolve_inlines(
                c,
                source_file,
                vault,
                stats,
            ))),
            OfmInline::Strong(c) => out.push(OfmInline::Strong(resolve_inlines(
                c,
                source_file,
                vault,
                stats,
            ))),
            OfmInline::Strikethrough(c) => out.push(OfmInline::Strikethrough(resolve_inlines(
                c,
                source_file,
                vault,
                stats,
            ))),
            OfmInline::Highlight(c) => out.push(OfmInline::Highlight(resolve_inlines(
                c,
                source_file,
                vault,
                stats,
            ))),
            OfmInline::Link {
                dest,
                title,
                children,
            } => out.push(OfmInline::Link {
                dest: dest.clone(),
                title: title.clone(),
                children: resolve_inlines(children, source_file, vault, stats),
            }),
            other => out.push(other.clone()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bases::evaluate_base_yaml;
    use knap_ofm::parse_ofm;
    use std::fs;

    #[test]
    fn unnamed_view_links_and_nested_embeds_keep_their_targets() {
        let vault = VaultIndex::empty(PathBuf::new());
        let yaml = "views:\n  - type: table\n  - type: cards";
        let views =
            evaluate_base_yaml_with_locale(yaml, &vault, Some("Cards"), false, 0..0, Locale::ZhCn);
        assert_eq!(views[0].view_type, BaseViewType::Cards);
        assert_eq!(views[0].view_name, "卡片");

        let opts = ParseOptions::default();
        let doc = parse_ofm("![[#Section]]\n\n# Section\n\n![[MissingNote]]", &opts);
        let (expanded, _) =
            expand_document_embeds_with_locale(&doc, None, &vault, &opts, Locale::ZhCn);
        let OfmBlock::Embed { children, .. } = &expanded.blocks[0] else {
            panic!()
        };
        let OfmBlock::Embed {
            target,
            error: Some(error),
            ..
        } = children.last().unwrap()
        else {
            panic!()
        };
        assert_eq!(target, "MissingNote");
        assert_eq!(error, "无法解析嵌入内容 ![[MissingNote]]");
    }

    #[test]
    fn resolves_shortest_path_embeds_blocks_and_breaks_cycles() {
        let dir = std::env::temp_dir().join(format!("knap_vault_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".obsidian")).unwrap();
        fs::create_dir_all(dir.join("notes/deep")).unwrap();

        fs::write(
            dir.join("notes/deep/Target.md"),
            "---\naliases: [TgtAlias]\n---\n# Section A\n\nEmbedded paragraph content. ^key-block\n\n## Next\n\nLoop back: ![[Main]]\n",
        )
        .unwrap();
        fs::write(
            dir.join("Main.md"),
            "# Main\n\nSee [[Target]] and [[TgtAlias]] and [[MissingNote]].\n\n![[Target#^key-block]]\n\n![[Target#Next]]\n",
        )
        .unwrap();

        let vault = VaultIndex::build(dir.clone());
        assert_eq!(vault.len(), 2);
        assert!(
            vault
                .resolve_target("Target", Some(&dir.join("Main.md")))
                .is_some()
        );
        assert!(
            vault
                .resolve_target("TgtAlias", Some(&dir.join("Main.md")))
                .is_some()
        );

        let main_src = fs::read_to_string(dir.join("Main.md")).unwrap();
        let doc = parse_ofm(&main_src, &ParseOptions::default());
        let (expanded, stats) = expand_document_embeds(
            &doc,
            Some(&dir.join("Main.md")),
            &vault,
            &ParseOptions::default(),
        );

        assert!(stats.note_embeds_expanded >= 2);
        assert!(
            stats.cycles_broken >= 1,
            "circular embed Main -> Target -> Main must be caught"
        );
        assert!(
            stats.unresolved_links >= 1,
            "[[MissingNote]] should be flagged unresolved"
        );
        assert!(expanded.blocks.iter().any(
            |b| matches!(b, OfmBlock::Embed { target, error: None, .. } if target == "Target")
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn evaluates_obsidian_bases_formulas_filters_summaries_and_query_blocks() {
        let dir = std::env::temp_dir().join(format!("knap_bases_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".obsidian")).unwrap();
        fs::create_dir_all(dir.join("tasks")).unwrap();

        fs::write(
            dir.join("tasks/Engine.md"),
            "---\ntitle: 排版引擎\nstatus: done\npriority: 3\ntags: [rust/core, typography]\n---\n实现 Knuth-Plass 最优断行。\n",
        )
        .unwrap();
        fs::write(
            dir.join("tasks/Pdf.md"),
            "---\ntitle: PDF 支持\nstatus: active\npriority: 2\ntags: [rust/pdf]\n---\n接入 hayro 原生 PDF 栅格化。\n",
        )
        .unwrap();
        fs::write(
            dir.join("tasks/Old.md"),
            "---\ntitle: 归档草稿\nstatus: archived\npriority: 1\ntags: [draft]\n---\n旧方案草稿。\n",
        )
        .unwrap();
        fs::write(
            dir.join("Roadmap.base"),
            r#"
filters:
  and:
    - file.inFolder("tasks")
    - status != "archived"
formulas:
  score: 'priority * 10 + (status == "done" ? 50 : 0)'
properties:
  formula.score:
    displayName: 综合分
views:
  - type: table
    name: 活跃任务表
    order:
      - file.name
      - status
      - priority
      - formula.score
    sort:
      - property: formula.score
        direction: DESC
    summaries:
      priority: Average
      formula.score: Sum
  - type: kanban
    name: 看板视图
    groupBy:
      property: status
      direction: ASC
    order:
      - file.name
      - priority
"#,
        )
        .unwrap();

        let vault = VaultIndex::build(dir.clone());
        let yaml = fs::read_to_string(dir.join("Roadmap.base")).unwrap();

        // Table view: 2 non-archived tasks sorted by formula.score DESC (80 then 20)
        let views = evaluate_base_yaml(&yaml, &vault, Some("活跃任务表"), false, 0..1);
        assert_eq!(views.len(), 1);
        let tv = &views[0];
        assert_eq!(tv.view_type, BaseViewType::Table);
        assert_eq!(tv.total_rows, 2);
        assert_eq!(tv.groups[0].rows[0].cells[3], "80");
        assert_eq!(tv.groups[0].rows[1].cells[3], "20");
        assert_eq!(tv.summaries[2].as_deref(), Some("Avg: 2.5"));
        assert_eq!(tv.summaries[3].as_deref(), Some("Sum: 100"));

        let translated = evaluate_base_yaml_with_locale(
            &yaml,
            &vault,
            Some("活跃任务表"),
            false,
            0..1,
            Locale::ZhCn,
        );
        let zh = &translated[0];
        assert_eq!(zh.view_name, tv.view_name);
        assert_eq!(zh.groups, tv.groups);
        assert_eq!(zh.columns[0].display_name, "文件");
        assert_eq!(zh.columns[3].display_name, "综合分");
        assert_eq!(zh.summaries[2].as_deref(), Some("平均值：2.5"));

        // Kanban view: grouped into `active` and `done`
        let kviews = evaluate_base_yaml(&yaml, &vault, Some("看板视图"), false, 0..1);
        assert_eq!(kviews[0].view_type, BaseViewType::Kanban);
        assert_eq!(kviews[0].groups.len(), 2);

        // Query block: tag:#rust -status archived
        let q = evaluate_query_block("tag:#rust path:tasks -归档", &vault, 0..1);
        assert_eq!(q.total_matches, 2);

        let _ = fs::remove_dir_all(&dir);
    }
}
