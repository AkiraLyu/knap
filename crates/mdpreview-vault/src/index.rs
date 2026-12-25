use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use ignore::WalkBuilder;
use mdpreview_ofm::{OfmBlock, OfmInline, ParseOptions, PropertyValue, parse_ofm};
use rayon::prelude::*;

#[derive(Debug, Clone)]
pub struct VaultEntry {
    pub abs_path: PathBuf,
    /// Path relative to vault root using forward slashes (`folder/sub/Note.md`).
    pub rel_path: String,
    pub rel_lower: String,
    pub folder: String,
    pub file_name: String,
    pub basename: String,
    pub ext: String,
    pub stem_lower: String,
    pub file_name_lower: String,
    pub is_markdown: bool,
    pub file_size: u64,
    pub mtime_secs: u64,
    pub title: String,
    pub aliases: Vec<String>,
    pub tags: Vec<String>,
    pub links: Vec<String>,
    pub properties: HashMap<String, PropertyValue>,
    pub body_text: Option<String>,
}

/// Parallel-built Obsidian vault index supporting shortest-path matching,
/// relative paths, suffix paths, attachment lookup, frontmatter properties,
/// Bases evaluation, and `query` search blocks.
#[derive(Debug, Clone)]
pub struct VaultIndex {
    pub root: PathBuf,
    entries: Vec<VaultEntry>,
    by_stem: HashMap<String, Vec<usize>>,
    by_filename: HashMap<String, Vec<usize>>,
    by_alias: HashMap<String, Vec<usize>>,
}

/// Detect an enclosing `.obsidian` vault root if present.
pub fn find_obsidian_vault_root(file_path: &Path) -> Option<PathBuf> {
    let abs = std::fs::canonicalize(file_path).unwrap_or_else(|_| file_path.to_path_buf());
    let start_dir = if abs.is_dir() {
        abs
    } else {
        abs.parent().unwrap_or_else(|| Path::new(".")).to_path_buf()
    };

    let mut cur = start_dir.as_path();
    loop {
        if cur.join(".obsidian").is_dir() {
            return Some(cur.to_path_buf());
        }
        cur = cur.parent()?;
    }
}

/// Detect the enclosing Obsidian vault root by walking upward for `.obsidian/`.
/// Falls back to the file's parent directory if not inside a vault.
pub fn detect_vault_root(file_path: &Path) -> PathBuf {
    if let Some(v) = find_obsidian_vault_root(file_path) {
        return v;
    }
    let abs = std::fs::canonicalize(file_path).unwrap_or_else(|_| file_path.to_path_buf());
    if abs.is_dir() {
        abs
    } else {
        abs.parent().unwrap_or_else(|| Path::new(".")).to_path_buf()
    }
}

impl VaultIndex {
    /// Lightweight empty index anchored at `root` for standalone files outside `.obsidian` vaults
    /// that contain no wikilinks, embeds, Bases, or `query` blocks.
    pub fn empty(root: PathBuf) -> Self {
        Self {
            root,
            entries: Vec::new(),
            by_stem: HashMap::new(),
            by_filename: HashMap::new(),
            by_alias: HashMap::new(),
        }
    }

    pub fn build(root: PathBuf) -> Self {
        let root = std::fs::canonicalize(&root).unwrap_or(root);
        let mut raw_paths = Vec::new();

        let walker = WalkBuilder::new(&root)
            .hidden(true)
            .git_ignore(false)
            .git_global(false)
            .git_exclude(false)
            .max_depth(Some(12))
            .build();

        for dent in walker.flatten() {
            if dent.file_type().is_some_and(|ft| ft.is_file()) {
                let path = dent.into_path();
                if is_indexed_extension(&path) {
                    raw_paths.push(path);
                }
            }
        }

        let entries: Vec<VaultEntry> = raw_paths
            .into_par_iter()
            .filter_map(|abs_path| {
                let rel = abs_path.strip_prefix(&root).ok()?;
                let rel_path = rel.to_string_lossy().replace('\\', "/");
                let rel_lower = rel_path.to_lowercase();
                let folder = rel
                    .parent()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                let file_name = abs_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let basename = abs_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let ext = abs_path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let file_name_lower = file_name.to_lowercase();
                let stem_lower = basename.to_lowercase();
                let is_markdown = ext == "md";

                let meta = std::fs::metadata(&abs_path).ok();
                let file_size = meta.as_ref().map_or(0, |m| m.len());
                let mtime_secs = meta
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_secs());

                let (title, aliases, tags, links, properties, body_text) = if is_markdown {
                    extract_markdown_metadata(&abs_path, &basename)
                } else {
                    (
                        basename.clone(),
                        Vec::new(),
                        Vec::new(),
                        Vec::new(),
                        HashMap::new(),
                        None,
                    )
                };

                Some(VaultEntry {
                    abs_path,
                    rel_path,
                    rel_lower,
                    folder,
                    file_name,
                    basename,
                    ext,
                    stem_lower,
                    file_name_lower,
                    is_markdown,
                    file_size,
                    mtime_secs,
                    title,
                    aliases,
                    tags,
                    links,
                    properties,
                    body_text,
                })
            })
            .collect();

        let mut by_stem: HashMap<String, Vec<usize>> = HashMap::new();
        let mut by_filename: HashMap<String, Vec<usize>> = HashMap::new();
        let mut by_alias: HashMap<String, Vec<usize>> = HashMap::new();

        for (idx, e) in entries.iter().enumerate() {
            if e.is_markdown {
                by_stem.entry(e.stem_lower.clone()).or_default().push(idx);
                for al in &e.aliases {
                    by_alias.entry(al.to_lowercase()).or_default().push(idx);
                }
            }
            by_filename
                .entry(e.file_name_lower.clone())
                .or_default()
                .push(idx);
        }

        Self {
            root,
            entries,
            by_stem,
            by_filename,
            by_alias,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entries(&self) -> &[VaultEntry] {
        &self.entries
    }

    pub fn markdown_entries(&self) -> impl Iterator<Item = &VaultEntry> {
        self.entries.iter().filter(|e| e.is_markdown)
    }

    /// Resolve a wikilink target (`Note`, `folder/Note`, `Note.md`, `image.png`, `./sub/a.png`)
    /// following Obsidian's shortest-path & relative-path rules.
    pub fn resolve_target(&self, raw_target: &str, from_file: Option<&Path>) -> Option<PathBuf> {
        let target = raw_target.trim().replace('\\', "/");
        if target.is_empty() {
            return from_file.map(Path::to_path_buf);
        }

        // 1. Direct relative path from current file's directory
        if let Some(base_dir) = from_file.and_then(Path::parent) {
            let direct = base_dir.join(&target);
            if direct.is_file() {
                return Some(direct);
            }
            if !target.ends_with(".md") {
                let with_md = base_dir.join(format!("{target}.md"));
                if with_md.is_file() {
                    return Some(with_md);
                }
            }
        }

        // 2. Direct path from vault root
        let clean = target.trim_start_matches('/');
        let from_root = self.root.join(clean);
        if from_root.is_file() {
            return Some(from_root);
        }
        if !clean.ends_with(".md") {
            let from_root_md = self.root.join(format!("{clean}.md"));
            if from_root_md.is_file() {
                return Some(from_root_md);
            }
        }

        let lower = clean.to_lowercase();
        let lower_md = if lower.ends_with(".md") {
            lower.clone()
        } else {
            format!("{lower}.md")
        };

        // 3. Path-qualified suffix match (e.g., `sub/Note` matches `a/sub/Note.md`)
        if lower.contains('/') {
            let suffix = format!("/{lower}");
            let suffix_md = format!("/{lower_md}");
            let mut best: Option<&VaultEntry> = None;
            for e in &self.entries {
                if e.rel_lower == lower
                    || e.rel_lower == lower_md
                    || e.rel_lower.ends_with(&suffix)
                    || e.rel_lower.ends_with(&suffix_md)
                {
                    if best.is_none_or(|b| e.rel_path.len() < b.rel_path.len()) {
                        best = Some(e);
                    }
                }
            }
            if let Some(found) = best {
                return Some(found.abs_path.clone());
            }
        }

        // 4. Exact filename match (handles attachments like `diagram.png`, `a.canvas`, `b.pdf`, `c.base`)
        if let Some(cands) = self.by_filename.get(&lower) {
            if let Some(best) = pick_shortest(&self.entries, cands, from_file) {
                return Some(best.abs_path.clone());
            }
        }

        // 5. Markdown stem match (`[[Note]]` -> `Note.md`)
        let stem_key = lower.strip_suffix(".md").unwrap_or(&lower);
        if let Some(cands) = self.by_stem.get(stem_key) {
            if let Some(best) = pick_shortest(&self.entries, cands, from_file) {
                return Some(best.abs_path.clone());
            }
        }

        // 6. Frontmatter alias match
        if let Some(cands) = self.by_alias.get(stem_key) {
            if let Some(best) = pick_shortest(&self.entries, cands, from_file) {
                return Some(best.abs_path.clone());
            }
        }

        None
    }
}

fn pick_shortest<'a>(
    entries: &'a [VaultEntry],
    indices: &[usize],
    from_file: Option<&Path>,
) -> Option<&'a VaultEntry> {
    let from_dir = from_file.and_then(Path::parent);
    indices
        .iter()
        .map(|&i| &entries[i])
        .min_by_key(|e| {
            let same_dir_bonus = usize::from(from_dir != e.abs_path.parent());
            let depth = e.rel_path.matches('/').count();
            (same_dir_bonus, depth, e.rel_path.len())
        })
}

fn is_indexed_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "md" | "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "pdf" | "canvas" | "base"
    )
}

#[allow(clippy::type_complexity)]
fn extract_markdown_metadata(
    path: &Path,
    default_title: &str,
) -> (
    String,
    Vec<String>,
    Vec<String>,
    Vec<String>,
    HashMap<String, PropertyValue>,
    Option<String>,
) {
    let Ok(src) = std::fs::read_to_string(path) else {
        return (
            default_title.to_string(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            HashMap::new(),
            None,
        );
    };

    // Parse full document metadata in parallel (fast: ~0.05ms per note)
    let doc = parse_ofm(&src, &ParseOptions::default());
    let title = doc
        .frontmatter
        .title
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| default_title.to_string());
    let aliases = doc.frontmatter.aliases.clone();

    let mut tag_set: HashSet<String> = HashSet::new();
    let mut tags: Vec<String> = Vec::new();
    for t in &doc.frontmatter.tags {
        let clean = t.trim_start_matches('#').to_string();
        if !clean.is_empty() && tag_set.insert(clean.to_lowercase()) {
            tags.push(clean);
        }
    }

    let mut link_set: HashSet<String> = HashSet::new();
    let mut links: Vec<String> = Vec::new();
    collect_inline_tags_and_links(&doc.blocks, &mut tag_set, &mut tags, &mut link_set, &mut links);

    let mut properties = HashMap::new();
    for (k, v) in doc.frontmatter.properties {
        properties.insert(k, v);
    }

    (title, aliases, tags, links, properties, Some(src))
}

fn collect_inline_tags_and_links(
    blocks: &[OfmBlock],
    tag_set: &mut HashSet<String>,
    tags: &mut Vec<String>,
    link_set: &mut HashSet<String>,
    links: &mut Vec<String>,
) {
    for b in blocks {
        match b {
            OfmBlock::Paragraph { content, .. } | OfmBlock::Heading { content, .. } => {
                scan_inlines(content, tag_set, tags, link_set, links);
            }
            OfmBlock::BlockQuote { children, .. }
            | OfmBlock::Callout { children, .. }
            | OfmBlock::Embed { children, .. } => {
                collect_inline_tags_and_links(children, tag_set, tags, link_set, links);
            }
            OfmBlock::List { items, .. } => {
                for item in items {
                    collect_inline_tags_and_links(&item.blocks, tag_set, tags, link_set, links);
                }
            }
            OfmBlock::Table { header, rows, .. } => {
                for c in header {
                    scan_inlines(c, tag_set, tags, link_set, links);
                }
                for row in rows {
                    for c in row {
                        scan_inlines(c, tag_set, tags, link_set, links);
                    }
                }
            }
            _ => {}
        }
    }
}

fn scan_inlines(
    inlines: &[OfmInline],
    tag_set: &mut HashSet<String>,
    tags: &mut Vec<String>,
    link_set: &mut HashSet<String>,
    links: &mut Vec<String>,
) {
    for item in inlines {
        match item {
            OfmInline::Tag(t) => {
                let clean = t.trim_start_matches('#').to_string();
                if !clean.is_empty() && tag_set.insert(clean.to_lowercase()) {
                    tags.push(clean);
                }
            }
            OfmInline::Wikilink { target, .. } => {
                let clean = target.trim().to_string();
                if !clean.is_empty() && link_set.insert(clean.to_lowercase()) {
                    links.push(clean);
                }
            }
            OfmInline::Emphasis(c)
            | OfmInline::Strong(c)
            | OfmInline::Strikethrough(c)
            | OfmInline::Highlight(c)
            | OfmInline::Link { children: c, .. } => {
                scan_inlines(c, tag_set, tags, link_set, links);
            }
            _ => {}
        }
    }
}
