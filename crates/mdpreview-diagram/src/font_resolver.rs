use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::UNIX_EPOCH;

use fontique::{
    Attributes, Collection, FallbackKey, FontStyle, FontWeight, FontWidth, GenericFamily,
    QueryFamily, QueryStatus, Script, SourceCache, SourceKind,
};
use serde::{Deserialize, Serialize};
use usvg::{Font, FontData, FontFamily, FontKey, FontResolver, FontStretch, FontStyle as UsvgStyle};

static FONT_RESOLVER: OnceLock<FontiqueUsvgResolver> = OnceLock::new();

pub fn svg_font_resolver() -> &'static dyn FontResolver {
    FONT_RESOLVER.get_or_init(FontiqueUsvgResolver::new)
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct DiskFontCache {
    version: u32,
    fingerprint: u64,
    /// Maps normalized SVG font query signature -> (font file path, face index).
    entries: HashMap<String, (String, u32)>,
}

struct FaceEntry {
    path: Option<PathBuf>,
    index: u32,
    bytes: Option<Arc<Vec<u8>>>,
}

struct FontiqueBackend {
    collection: Collection,
    source_cache: SourceCache,
}

struct ResolverState {
    cache_path: Option<PathBuf>,
    fingerprint: u64,
    disk_entries: HashMap<String, (String, u32)>,
    dirty: bool,
    faces: Vec<FaceEntry>,
    /// Deduplicates `(path, index)` -> `FontKey`.
    by_path_index: HashMap<(PathBuf, u32), FontKey>,
    /// Deduplicates in-memory `(family_id_raw, font_idx)` -> `FontKey`.
    by_fontique_id: HashMap<(u64, usize), FontKey>,
    /// Lazily initialized `fontique` backend (only booted on disk cache miss or char fallback).
    fontique: Option<FontiqueBackend>,
}

/// Unified `usvg::FontResolver` backed by a persistent disk font resolution cache
/// and lazy `fontique` (system `fontconfig`) resolution — eliminating `fontdb`'s
/// full-directory cold scan while supporting full CJK + Latin SVG outlining.
pub struct FontiqueUsvgResolver {
    state: Mutex<ResolverState>,
}

impl FontiqueUsvgResolver {
    pub fn new() -> Self {
        let cache_path = resolve_cache_path();
        let fingerprint = compute_system_font_fingerprint();
        let disk_entries = cache_path
            .as_deref()
            .and_then(|p| load_disk_cache(p, fingerprint))
            .unwrap_or_default();

        Self {
            state: Mutex::new(ResolverState {
                cache_path,
                fingerprint,
                disk_entries,
                dirty: false,
                faces: Vec::new(),
                by_path_index: HashMap::new(),
                by_fontique_id: HashMap::new(),
                fontique: None,
            }),
        }
    }
}

impl Default for FontiqueUsvgResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl ResolverState {
    fn ensure_fontique(&mut self) -> &mut FontiqueBackend {
        self.fontique.get_or_insert_with(|| FontiqueBackend {
            collection: Collection::new(Default::default()),
            source_cache: SourceCache::new(Default::default()),
        })
    }

    fn register_path_face(&mut self, path: PathBuf, index: u32) -> FontKey {
        let key_pair = (path.clone(), index);
        if let Some(&existing) = self.by_path_index.get(&key_pair) {
            return existing;
        }
        let key = FontKey(self.faces.len() as u64);
        self.faces.push(FaceEntry {
            path: Some(path),
            index,
            bytes: None,
        });
        self.by_path_index.insert(key_pair, key);
        key
    }

    fn register_memory_face(&mut self, bytes: Vec<u8>, index: u32) -> FontKey {
        let key = FontKey(self.faces.len() as u64);
        self.faces.push(FaceEntry {
            path: None,
            index,
            bytes: Some(Arc::new(bytes)),
        });
        key
    }

    fn load_face_bytes(&mut self, key: FontKey) -> Option<(Arc<Vec<u8>>, u32)> {
        let idx = usize::try_from(key.0).ok()?;
        let face = self.faces.get_mut(idx)?;
        if let Some(ref b) = face.bytes {
            return Some((Arc::clone(b), face.index));
        }
        let path = face.path.as_ref()?;
        let data = std::fs::read(path).ok()?;
        let arc = Arc::new(data);
        face.bytes = Some(Arc::clone(&arc));
        Some((arc, face.index))
    }

    fn face_has_char(&mut self, key: FontKey, c: char) -> bool {
        let Some((bytes, index)) = self.load_face_bytes(key) else {
            return false;
        };
        let Ok(font_ref) = skrifa::FontRef::from_index(bytes.as_slice(), index) else {
            return false;
        };
        skrifa::charmap::Charmap::new(&font_ref).map(c).is_some()
    }

    fn persist_disk_cache_if_dirty(&mut self) {
        if !self.dirty {
            return;
        }
        let Some(ref path) = self.cache_path else {
            return;
        };
        let cache = DiskFontCache {
            version: 1,
            fingerprint: self.fingerprint,
            entries: self.disk_entries.clone(),
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_vec(&cache) {
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, path);
                self.dirty = false;
            }
        }
    }
}

impl FontResolver for FontiqueUsvgResolver {
    fn select_font(&self, font: &Font) -> Option<FontKey> {
        let sig = font_query_signature(font);
        let mut st = self.state.lock().ok()?;

        // 1. Fast path: hit persistent disk cache without starting fontique/fontconfig
        if let Some((cached_path, cached_idx)) = st.disk_entries.get(&sig).cloned() {
            let p = PathBuf::from(cached_path);
            if p.is_file() {
                return Some(st.register_path_face(p, cached_idx));
            }
        }

        // 2. Slow path: resolve via fontique (fontconfig) and update disk cache
        let attrs = to_fontique_attrs(font);
        let families = to_fontique_families(font);

        let matched = {
            let backend = st.ensure_fontique();
            let mut query = backend.collection.query(&mut backend.source_cache);
            query.set_attributes(attrs);
            query.set_families(families.iter().map(OwnedQueryFamily::as_query_family));
            query.set_fallbacks(FallbackKey::new(Script::from_bytes(*b"Hani"), None));
            let mut found = None;
            query.matches_with(|qf| {
                found = Some(qf.clone());
                QueryStatus::Stop
            });
            found
        }?;

        let fontique_id = (matched.family.0.to_u64(), matched.family.1);
        if let Some(&existing) = st.by_fontique_id.get(&fontique_id) {
            return Some(existing);
        }

        // Extract backing file path if available for disk cache persistence
        let disk_path = st
            .fontique
            .as_mut()
            .and_then(|b| b.collection.family(matched.family.0))
            .and_then(|fam| fam.fonts().get(matched.family.1).cloned())
            .and_then(|fi| match fi.source().kind() {
                SourceKind::Path(p) => Some(p.to_path_buf()),
                SourceKind::Memory(_) => None,
            });

        let key = if let Some(path) = disk_path {
            let path_str = path.to_string_lossy().to_string();
            st.disk_entries.insert(sig, (path_str, matched.index));
            st.dirty = true;
            st.persist_disk_cache_if_dirty();
            let k = st.register_path_face(path, matched.index);
            if let Some(face) = st.faces.get_mut(k.0 as usize) {
                if face.bytes.is_none() {
                    face.bytes = Some(Arc::new(matched.blob.as_ref().to_vec()));
                }
            }
            k
        } else {
            st.register_memory_face(matched.blob.as_ref().to_vec(), matched.index)
        };

        st.by_fontique_id.insert(fontique_id, key);
        Some(key)
    }

    fn select_fallback(&self, c: char, font: &Font, used: &[FontKey]) -> Option<FontKey> {
        let mut st = self.state.lock().ok()?;

        // 1. Check disk-cached CJK/fallback entries before booting fontique
        let fallback_sig = format!("__fallback__|{}", fallback_bucket_for_char(c));
        if let Some((cached_path, cached_idx)) = st.disk_entries.get(&fallback_sig).cloned() {
            let p = PathBuf::from(cached_path);
            if p.is_file() {
                let key = st.register_path_face(p, cached_idx);
                if !used.contains(&key) && st.face_has_char(key, c) {
                    return Some(key);
                }
            }
        }

        // 2. Check already loaded faces in memory
        let num_faces = st.faces.len();
        for i in 0..num_faces {
            let key = FontKey(i as u64);
            if !used.contains(&key) && st.face_has_char(key, c) {
                return Some(key);
            }
        }

        // 3. Query fontique fallback chains for script + Han + generic sans
        let attrs = to_fontique_attrs(font);
        let mut families = to_fontique_families(font);
        families.push(OwnedQueryFamily::Named("Noto Sans CJK SC".to_string()));
        families.push(OwnedQueryFamily::Named("Noto Sans CJK JP".to_string()));
        families.push(OwnedQueryFamily::Named("DejaVu Sans".to_string()));
        families.push(OwnedQueryFamily::Generic(GenericFamily::SansSerif));

        let script = script_for_char(c);
        let candidate = {
            let backend = st.ensure_fontique();
            let mut query = backend.collection.query(&mut backend.source_cache);
            query.set_attributes(attrs);
            query.set_families(families.iter().map(OwnedQueryFamily::as_query_family));
            query.set_fallbacks(FallbackKey::new(script, None));
            let mut found = None;
            query.matches_with(|qf| {
                if qf.charmap().and_then(|cm| cm.map(c)).is_some() {
                    found = Some(qf.clone());
                    return QueryStatus::Stop;
                }
                QueryStatus::Continue
            });
            found
        }?;

        let disk_path = st
            .fontique
            .as_mut()
            .and_then(|b| b.collection.family(candidate.family.0))
            .and_then(|fam| fam.fonts().get(candidate.family.1).cloned())
            .and_then(|fi| match fi.source().kind() {
                SourceKind::Path(p) => Some(p.to_path_buf()),
                SourceKind::Memory(_) => None,
            });

        let key = if let Some(path) = disk_path {
            let path_str = path.to_string_lossy().to_string();
            st.disk_entries
                .insert(fallback_sig, (path_str, candidate.index));
            st.dirty = true;
            st.persist_disk_cache_if_dirty();
            let k = st.register_path_face(path, candidate.index);
            if let Some(face) = st.faces.get_mut(k.0 as usize) {
                if face.bytes.is_none() {
                    face.bytes = Some(Arc::new(candidate.blob.as_ref().to_vec()));
                }
            }
            k
        } else {
            st.register_memory_face(candidate.blob.as_ref().to_vec(), candidate.index)
        };

        if used.contains(&key) {
            None
        } else {
            Some(key)
        }
    }

    fn load(&self, key: FontKey) -> Option<FontData> {
        let mut st = self.state.lock().ok()?;
        let (bytes, index) = st.load_face_bytes(key)?;
        Some(FontData {
            data: bytes,
            index,
        })
    }
}

enum OwnedQueryFamily {
    Named(String),
    Generic(GenericFamily),
}

impl OwnedQueryFamily {
    fn as_query_family(&self) -> QueryFamily<'_> {
        match self {
            Self::Named(s) => QueryFamily::Named(s.as_str()),
            Self::Generic(g) => QueryFamily::Generic(*g),
        }
    }
}

fn to_fontique_families(font: &Font) -> Vec<OwnedQueryFamily> {
    let mut out = Vec::with_capacity(font.families().len() + 2);
    for fam in font.families() {
        match fam {
            FontFamily::Serif => out.push(OwnedQueryFamily::Generic(GenericFamily::Serif)),
            FontFamily::SansSerif => out.push(OwnedQueryFamily::Generic(GenericFamily::SansSerif)),
            FontFamily::Cursive => out.push(OwnedQueryFamily::Generic(GenericFamily::Cursive)),
            FontFamily::Fantasy => out.push(OwnedQueryFamily::Generic(GenericFamily::Fantasy)),
            FontFamily::Monospace => out.push(OwnedQueryFamily::Generic(GenericFamily::Monospace)),
            FontFamily::Named(name) => out.push(OwnedQueryFamily::Named(name.clone())),
        }
    }
    out.push(OwnedQueryFamily::Named("Noto Sans CJK SC".to_string()));
    out.push(OwnedQueryFamily::Generic(GenericFamily::SansSerif));
    out
}

fn to_fontique_attrs(font: &Font) -> Attributes {
    let style = match font.style() {
        UsvgStyle::Normal => FontStyle::Normal,
        UsvgStyle::Italic => FontStyle::Italic,
        UsvgStyle::Oblique => FontStyle::Oblique(None),
    };
    let width = match font.stretch() {
        FontStretch::UltraCondensed => FontWidth::ULTRA_CONDENSED,
        FontStretch::ExtraCondensed => FontWidth::EXTRA_CONDENSED,
        FontStretch::Condensed => FontWidth::CONDENSED,
        FontStretch::SemiCondensed => FontWidth::SEMI_CONDENSED,
        FontStretch::Normal => FontWidth::NORMAL,
        FontStretch::SemiExpanded => FontWidth::SEMI_EXPANDED,
        FontStretch::Expanded => FontWidth::EXPANDED,
        FontStretch::ExtraExpanded => FontWidth::EXTRA_EXPANDED,
        FontStretch::UltraExpanded => FontWidth::ULTRA_EXPANDED,
    };
    Attributes {
        width,
        style,
        weight: FontWeight::new(font.weight() as f32),
    }
}

fn font_query_signature(font: &Font) -> String {
    let mut s = String::new();
    for (i, fam) in font.families().iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        match fam {
            FontFamily::Serif => s.push_str("@serif"),
            FontFamily::SansSerif => s.push_str("@sans"),
            FontFamily::Cursive => s.push_str("@cursive"),
            FontFamily::Fantasy => s.push_str("@fantasy"),
            FontFamily::Monospace => s.push_str("@mono"),
            FontFamily::Named(n) => s.push_str(n),
        }
    }
    let st = match font.style() {
        UsvgStyle::Normal => 'n',
        UsvgStyle::Italic => 'i',
        UsvgStyle::Oblique => 'o',
    };
    s.push_str(&format!("|{}|{}|{:?}", font.weight(), st, font.stretch()));
    s
}

fn fallback_bucket_for_char(c: char) -> &'static str {
    let cp = c as u32;
    if (0x4E00..=0x9FFF).contains(&cp)
        || (0x3400..=0x4DBF).contains(&cp)
        || (0x3000..=0x30FF).contains(&cp)
        || (0xFF00..=0xFFEF).contains(&cp)
    {
        "cjk"
    } else if cp >= 0x1F300 {
        "emoji"
    } else if (0x2190..=0x2BFF).contains(&cp) {
        "symbol"
    } else {
        "latin"
    }
}

fn script_for_char(c: char) -> Script {
    let cp = c as u32;
    if (0x4E00..=0x9FFF).contains(&cp)
        || (0x3400..=0x4DBF).contains(&cp)
        || (0x3000..=0x303F).contains(&cp)
        || (0xFF00..=0xFFEF).contains(&cp)
    {
        Script::from_bytes(*b"Hani")
    } else if (0x3040..=0x309F).contains(&cp) {
        Script::from_bytes(*b"Hira")
    } else if (0x30A0..=0x30FF).contains(&cp) {
        Script::from_bytes(*b"Kana")
    } else if (0xAC00..=0xD7AF).contains(&cp) {
        Script::from_bytes(*b"Hang")
    } else {
        Script::from_bytes(*b"Latn")
    }
}

fn resolve_cache_path() -> Option<PathBuf> {
    if let Ok(xdg) = std::env::var("XDG_CACHE_HOME") {
        if !xdg.is_empty() {
            return Some(PathBuf::from(xdg).join("mdpreview").join("svg_font_cache_v1.json"));
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.is_empty() {
            return Some(
                PathBuf::from(home)
                    .join(".cache")
                    .join("mdpreview")
                    .join("svg_font_cache_v1.json"),
            );
        }
    }
    None
}

fn compute_system_font_fingerprint() -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    let mut mix = |v: u64| {
        hash ^= v;
        hash = hash.wrapping_mul(0x100000001b3);
    };

    let mut dirs: Vec<PathBuf> = vec![
        PathBuf::from("/var/cache/fontconfig"),
        PathBuf::from("/usr/share/fonts"),
        PathBuf::from("/usr/local/share/fonts"),
    ];
    if let Ok(home) = std::env::var("HOME") {
        dirs.push(PathBuf::from(&home).join(".cache/fontconfig"));
        dirs.push(PathBuf::from(&home).join(".local/share/fonts"));
        dirs.push(PathBuf::from(&home).join(".fonts"));
    }

    for dir in dirs {
        if let Ok(meta) = std::fs::metadata(&dir) {
            if let Ok(mtime) = meta.modified() {
                if let Ok(dur) = mtime.duration_since(UNIX_EPOCH) {
                    mix(dur.as_secs());
                    mix(dur.subsec_nanos() as u64);
                }
            }
        }
    }
    hash
}

fn load_disk_cache(path: &Path, expected_fp: u64) -> Option<HashMap<String, (String, u32)>> {
    let bytes = std::fs::read(path).ok()?;
    let cache: DiskFontCache = serde_json::from_slice(&bytes).ok()?;
    if cache.version == 1 && cache.fingerprint == expected_fp {
        Some(cache.entries)
    } else {
        None
    }
}
