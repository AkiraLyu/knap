use std::collections::HashMap;
use std::path::{Path, PathBuf};

use ignore::WalkBuilder;
use mdpreview_ofm::{ParseOptions, parse_ofm};
use rayon::prelude::*;

#[derive(Debug, Clone)]
pub struct VaultEntry {
    pub abs_path: PathBuf,
    /// Path relative to vault root using forward slashes (`folder/sub/Note.md`).
    pub rel_path: String,
    pub rel_lower: String,
    pub stem_lower: String,
    pub file_name_lower: String,
    pub is_markdown: bool,
    pub aliases: Vec<String>,
}

/// Parallel-built Obsidian vault index supporting shortest-path matching,
/// relative paths, suffix paths, attachment lookup, and frontmatter aliases.
#[derive(Debug, Clone)]
pub struct VaultIndex {
    pub root: PathBuf,
    entries: Vec<VaultEntry>,
    by_stem: HashMap<String, Vec<usize>>,
    by_filename: HashMap<String, Vec<usize>>,
    by_alias: HashMap<String, Vec<usize>>,
}

/// Detect the enclosing Obsidian vault root by walking upward for `.obsidian/`.
/// Falls back to the file's parent directory if not inside a vault.
pub fn detect_vault_root(file_path: &Path) -> PathBuf {
    let abs = std::fs::canonicalize(file_path).unwrap_or_else(|_| file_path.to_path_buf());
    let start_dir = if abs.is_dir() {
        abs.clone()
    } else {
        abs.parent().unwrap_or_else(|| Path::new(".")).to_path_buf()
    };

    let mut cur = start_dir.as_path();
    loop {
        if cur.join(".obsidian").is_dir() {
            return cur.to_path_buf();
        }
        match cur.parent() {
            Some(p) => cur = p,
            None => return start_dir,
        }
    }
}

impl VaultIndex {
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
                let file_name_lower = abs_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                let stem_lower = abs_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_lowercase();
                let is_markdown = abs_path
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("md"));

                let aliases = if is_markdown {
                    extract_frontmatter_aliases_fast(&abs_path)
                } else {
                    Vec::new()
                };

                Some(VaultEntry {
                    abs_path,
                    rel_path,
                    rel_lower,
                    stem_lower,
                    file_name_lower,
                    is_markdown,
                    aliases,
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

        // 4. Exact filename match (handles attachments like `diagram.png` and `Note.md`)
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

/// Fast frontmatter-only alias scan (reads at most the leading 4 KB of a markdown file).
fn extract_frontmatter_aliases_fast(path: &Path) -> Vec<String> {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut buf = [0u8; 4096];
    let Ok(n) = f.read(&mut buf) else {
        return Vec::new();
    };
    let Ok(head) = std::str::from_utf8(&buf[..n]) else {
        return Vec::new();
    };
    if !head.starts_with("---\n") && !head.starts_with("---\r\n") {
        return Vec::new();
    }
    if !head.contains("alias") {
        return Vec::new();
    }
    let doc = parse_ofm(head, &ParseOptions::default());
    doc.frontmatter.aliases
}
