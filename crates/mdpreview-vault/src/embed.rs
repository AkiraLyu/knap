use std::collections::HashSet;
use std::path::{Path, PathBuf};

use mdpreview_ofm::{ListItem, OfmBlock, OfmDocument, OfmInline, ParseOptions, parse_ofm};

use crate::index::VaultIndex;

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
        opts,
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
    opts: &ParseOptions,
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
                // Check if paragraph contains block-level note transclusions `![[Note...]]`
                let has_note_embed = content.iter().any(|i| is_note_embed(i, source_file, vault));
                if !has_note_embed {
                    let resolved_inlines =
                        resolve_inlines(content, source_file, vault, stats);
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
                            ..
                        } = item
                        {
                            if is_note_embed(item, source_file, vault) {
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
                                let embed_block = build_note_embed(
                                    target,
                                    subpath.as_deref(),
                                    alias.as_deref(),
                                    cur_doc,
                                    source_file,
                                    vault,
                                    opts,
                                    visited,
                                    depth,
                                    span.clone(),
                                    stats,
                                );
                                out.push(embed_block);
                                continue;
                            }
                        }
                        pending_inlines.push(item.clone());
                    }
                    if !pending_inlines.is_empty() {
                        let resolved =
                            resolve_inlines(&pending_inlines, source_file, vault, stats);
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
            other => out.push(other.clone()),
        }
    }

    out
}

fn is_note_embed(item: &OfmInline, source_file: Option<&Path>, vault: &VaultIndex) -> bool {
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
    if let Some(path) = vault.resolve_target(target, source_file) {
        return path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("md"));
    }
    // Unresolved non-media embeds default to note embed card (showing unresolved notice)
    !target.contains('.')
}

#[allow(clippy::too_many_arguments)]
fn build_note_embed(
    target: &str,
    subpath: Option<&str>,
    alias: Option<&str>,
    cur_doc: &OfmDocument,
    source_file: Option<&Path>,
    vault: &VaultIndex,
    opts: &ParseOptions,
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
            error: Some(format!("Embed depth limit ({MAX_EMBED_DEPTH}) reached")),
            children: Vec::new(),
            span,
        };
    }

    let (resolved_path, target_doc) = if target.is_empty() {
        (source_file.map(Path::to_path_buf), Some(cur_doc.clone()))
    } else if let Some(path) = vault.resolve_target(target, source_file) {
        let parsed = std::fs::read_to_string(&path)
            .ok()
            .map(|src| parse_ofm(&src, opts));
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
            error: Some(format!("Unresolved note embed: ![[{target}]]")),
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
            error: Some(format!("Circular embed detected: {target}")),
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
            error: Some(format!(
                "Target section not found: {}",
                subpath.unwrap_or(target)
            )),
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
                let resolved = target.is_empty()
                    || vault.resolve_target(target, source_file).is_some();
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
            OfmInline::Emphasis(c) => {
                out.push(OfmInline::Emphasis(resolve_inlines(c, source_file, vault, stats)))
            }
            OfmInline::Strong(c) => {
                out.push(OfmInline::Strong(resolve_inlines(c, source_file, vault, stats)))
            }
            OfmInline::Strikethrough(c) => out.push(OfmInline::Strikethrough(resolve_inlines(
                c,
                source_file,
                vault,
                stats,
            ))),
            OfmInline::Highlight(c) => {
                out.push(OfmInline::Highlight(resolve_inlines(c, source_file, vault, stats)))
            }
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
    use std::fs;

    #[test]
    fn resolves_shortest_path_embeds_blocks_and_breaks_cycles() {
        let dir = std::env::temp_dir().join(format!("mdpreview_vault_test_{}", std::process::id()));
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
        assert!(vault.resolve_target("Target", Some(&dir.join("Main.md"))).is_some());
        assert!(vault.resolve_target("TgtAlias", Some(&dir.join("Main.md"))).is_some());

        let main_src = fs::read_to_string(dir.join("Main.md")).unwrap();
        let doc = parse_ofm(&main_src, &ParseOptions::default());
        let (expanded, stats) =
            expand_document_embeds(&doc, Some(&dir.join("Main.md")), &vault, &ParseOptions::default());

        assert!(stats.note_embeds_expanded >= 2);
        assert!(stats.cycles_broken >= 1, "circular embed Main -> Target -> Main must be caught");
        assert!(stats.unresolved_links >= 1, "[[MissingNote]] should be flagged unresolved");
        assert!(expanded
            .blocks
            .iter()
            .any(|b| matches!(b, OfmBlock::Embed { target, error: None, .. } if target == "Target")));

        let _ = fs::remove_dir_all(&dir);
    }
}
