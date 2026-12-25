use std::path::{Path, PathBuf};

/// Walk upward from `md_file` looking for an Obsidian `.obsidian` directory.
pub fn find_vault_root(md_file: &Path) -> Option<PathBuf> {
    let abs = std::fs::canonicalize(md_file).ok()?;
    let mut cur = if abs.is_dir() {
        abs.as_path()
    } else {
        abs.parent()?
    };
    loop {
        if cur.join(".obsidian").is_dir() {
            return Some(cur.to_path_buf());
        }
        cur = cur.parent()?;
    }
}

/// Discover enabled Obsidian CSS snippets inside `<vault>/.obsidian/snippets/*.css`
/// respecting `.obsidian/appearance.json`'s `enabledCssSnippets` order when present.
pub fn discover_vault_snippets(md_file: &Path) -> Vec<PathBuf> {
    let Some(vault) = find_vault_root(md_file) else {
        return Vec::new();
    };
    let obs_dir = vault.join(".obsidian");
    let snippets_dir = obs_dir.join("snippets");
    if !snippets_dir.is_dir() {
        return Vec::new();
    }

    // Respect `appearance.json` -> `enabledCssSnippets` if present
    let appearance_path = obs_dir.join("appearance.json");
    if let Ok(raw) = std::fs::read_to_string(&appearance_path) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
            if let Some(arr) = val.get("enabledCssSnippets").and_then(|v| v.as_array()) {
                let mut out = Vec::new();
                for item in arr {
                    if let Some(name) = item.as_str() {
                        let fname = if name.ends_with(".css") {
                            name.to_string()
                        } else {
                            format!("{name}.css")
                        };
                        let p = snippets_dir.join(fname);
                        if p.is_file() {
                            out.push(p);
                        }
                    }
                }
                return out;
            }
        }
    }

    Vec::new()
}
