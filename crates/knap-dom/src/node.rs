use std::cell::Cell;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use knap_kp::{InputAtom, KpConfig, KpResult};
use markup5ever::{LocalName, QualName, ns};
use peniko::FontData;
use peniko::color::{AlphaColor, Srgb};
use selectors::matching::ElementSelectorFlags;
use style::data::ElementDataWrapper;
use style::properties::PropertyDeclarationBlock;
use style::servo_arc::Arc as ServoArc;
use style::shared_lock::{Locked, SharedRwLock};
use style::stylesheets::UrlExtraData;
use style_dom::ElementState;
use url::Url;
use vello_cpu::Pixmap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NodeId(pub usize);

#[derive(Debug, Clone, Copy)]
pub struct ViewportConfig {
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub dark_mode: bool,
}

impl Default for ViewportConfig {
    fn default() -> Self {
        Self {
            width: 960.0,
            height: 760.0,
            scale: 1.0,
            dark_mode: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DomAttr {
    pub name: QualName,
    pub value: String,
}

#[derive(Debug, Clone)]
pub enum ReplacedKind {
    Svg {
        tree: Arc<usvg::Tree>,
        tint_with_text_color: bool,
        center: bool,
    },
    Image {
        pixmap: Arc<Pixmap>,
        center: bool,
    },
}

#[derive(Debug, Clone)]
pub struct ReplacedBox {
    pub kind: ReplacedKind,
    pub intrinsic_w: f32,
    pub intrinsic_h: f32,
    pub explicit_w: Option<f32>,
    pub explicit_h: Option<f32>,
}

#[derive(Debug, Clone)]
pub struct InlineSvgAtom {
    pub latex: String,
    pub tree: Arc<usvg::Tree>,
    pub width: f32,
    pub height: f32,
    pub baseline: f32,
    pub tint_with_text_color: bool,
}

#[derive(Debug)]
pub struct ElementData {
    pub name: QualName,
    pub id: Option<style::Atom>,
    pub classes: Vec<style::Atom>,
    pub attrs: Vec<DomAttr>,
    pub style_attr: Option<ServoArc<Locked<PropertyDeclarationBlock>>>,
    /// Optional Callout or `<details>` index for interactive collapse toggle.
    pub callout_toggle_id: Option<usize>,
    /// Optional Lucide callout icon key rendered in the title left gutter.
    pub callout_icon: Option<String>,
    /// Optional fold chevron state (`Some(true)` = collapsed `▸`, `Some(false)` = expanded `▾`).
    pub fold_chevron_collapsed: Option<bool>,
    /// Optional heading slug or block-id anchor.
    pub anchor_id: Option<String>,
    /// Optional link destination URL or internal wikilink target.
    pub link_dest: Option<String>,
    /// Optional block-level replaced vector/image content (Display Math, Mermaid, local Image).
    pub replaced: Option<ReplacedBox>,
    /// Optional inline LaTeX source on `<span class="math-inline">`.
    pub inline_math_latex: Option<String>,
}

impl ElementData {
    pub fn new(local: &str) -> Self {
        Self {
            name: QualName::new(None, ns!(html), LocalName::from(local)),
            id: None,
            classes: Vec::new(),
            attrs: Vec::new(),
            style_attr: None,
            callout_toggle_id: None,
            callout_icon: None,
            fold_chevron_collapsed: None,
            anchor_id: None,
            link_dest: None,
            replaced: None,
            inline_math_latex: None,
        }
    }

    pub fn set_attr(
        &mut self,
        name: &str,
        value: impl Into<String>,
        guard: &SharedRwLock,
        url_data: &UrlExtraData,
    ) {
        let val = value.into();
        if name == "id" {
            self.id = if val.is_empty() {
                None
            } else {
                Some(style::Atom::from(val.as_str()))
            };
        } else if name == "class" {
            self.classes = val.split_whitespace().map(style::Atom::from).collect();
        } else if name == "style" {
            let block = style::properties::parse_style_attribute(
                &val,
                url_data,
                None,
                selectors::matching::QuirksMode::NoQuirks,
                style::stylesheets::CssRuleType::Style,
            );
            self.style_attr = Some(ServoArc::new(guard.wrap(block)));
        }

        let qname = QualName::new(None, ns!(), LocalName::from(name));
        if let Some(existing) = self.attrs.iter_mut().find(|a| a.name.local == qname.local) {
            existing.value = val;
        } else {
            self.attrs.push(DomAttr {
                name: qname,
                value: val,
            });
        }
    }

    pub fn add_class(&mut self, class_name: &str) {
        let atom = style::Atom::from(class_name);
        if !self.classes.contains(&atom) {
            self.classes.push(atom);
        }
    }
}

#[derive(Debug)]
pub enum NodeData {
    Document,
    Element(ElementData),
    Text(String),
}

#[derive(Debug, Clone, Copy)]
pub struct ShapedGlyph {
    pub id: u32,
    pub x_offset: f32,
    pub y_offset: f32,
}

#[derive(Debug, Clone)]
pub struct AtomRenderMeta {
    pub font: FontData,
    pub font_size: f32,
    pub normalized_coords: Arc<[i16]>,
    pub color: AlphaColor<Srgb>,
    pub background: Option<AlphaColor<Srgb>>,
    pub underline: bool,
    pub strikethrough: bool,
    pub baseline_shift: f32,
    pub ascent: f32,
    pub descent: f32,
    /// Fast inline storage for the common 1-glyph cluster (avoids per-char heap `Vec`).
    pub first_glyph: Option<ShapedGlyph>,
    pub extra_glyphs: Option<Box<[ShapedGlyph]>>,
    pub inline_svg: Option<InlineSvgAtom>,
    pub ch: char,
    pub text_range: Range<usize>,
    pub link_dest: Option<String>,
}

#[derive(Debug, Clone)]
pub struct HyphenGlyphMeta {
    pub font: FontData,
    pub font_size: f32,
    pub normalized_coords: Arc<[i16]>,
    pub glyph_id: u32,
    pub advance: f32,
}

#[derive(Debug, Clone)]
pub struct InlineBlockCache {
    pub text: String,
    pub atoms: Vec<InputAtom>,
    pub atom_meta: Vec<AtomRenderMeta>,
    pub hyphen_meta: Option<HyphenGlyphMeta>,
    pub line_height: f32,
    pub max_ascent: f32,
    pub preserve_newlines: bool,
    pub kp_config: KpConfig,
    /// Last solved width & mode cache
    pub solved_width: f32,
    pub solved_result: Option<KpResult>,
}

pub struct DomNode {
    pub id: NodeId,
    /// Pointer to owning `DomTree`, bound right before Stylo traversal while `DomTree` is pinned in place.
    pub(crate) tree_ptr: *const DomTree,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub prev_sibling: Option<NodeId>,
    pub next_sibling: Option<NodeId>,
    pub data: NodeData,
    pub stylo_data: ElementDataWrapper,
    pub has_stylo_data: AtomicBool,
    pub element_state: ElementState,
    pub selector_flags: Cell<ElementSelectorFlags>,
    pub dirty_descendants: AtomicBool,
    pub taffy_layout: taffy::Layout,
    pub taffy_cache: taffy::Cache,
    pub inline_cache: Option<InlineBlockCache>,
    pub is_inline_root: bool,
    /// Cached layout children list (filters out text nodes inside inline roots and `display: none`).
    pub layout_children: Vec<NodeId>,
}

// Stylo's parallel traversal requires `Sync` on node wrappers when traversing via `rayon`.
// In `knap`, Stylo only mutates `stylo_data` on disjoint nodes during traversal
// and `selector_flags` is only mutated on the element being matched or its ancestors before layout.
unsafe impl Sync for DomNode {}

impl DomNode {
    pub fn is_element(&self) -> bool {
        matches!(self.data, NodeData::Element(_))
    }

    pub fn is_text(&self) -> bool {
        matches!(self.data, NodeData::Text(_))
    }

    pub fn as_element(&self) -> Option<&ElementData> {
        match &self.data {
            NodeData::Element(e) => Some(e),
            _ => None,
        }
    }

    pub fn as_element_mut(&mut self) -> Option<&mut ElementData> {
        match &mut self.data {
            NodeData::Element(e) => Some(e),
            _ => None,
        }
    }

    pub fn primary_style(&self) -> Option<ServoArc<style::properties::ComputedValues>> {
        if !self.has_stylo_data.load(Ordering::Relaxed) {
            return None;
        }
        self.stylo_data.borrow().styles.get_primary().cloned()
    }

    pub fn has_dirty_descendants(&self) -> bool {
        self.dirty_descendants.load(Ordering::Relaxed)
    }

    pub fn set_dirty_descendants(&self) {
        self.dirty_descendants.store(true, Ordering::Relaxed);
    }

    pub fn unset_dirty_descendants(&self) {
        self.dirty_descendants.store(false, Ordering::Relaxed);
    }
}

pub struct DomTree {
    pub locale: knap_i18n::Locale,
    pub nodes: Vec<DomNode>,
    pub doc_id: NodeId,
    pub html_id: NodeId,
    pub body_id: NodeId,
    pub guard: SharedRwLock,
    pub url_extra_data: UrlExtraData,
}

impl DomTree {
    pub fn new() -> Self {
        let guard = SharedRwLock::new();
        let url = Url::parse("about:blank").expect("valid about:blank url");
        let url_extra_data = UrlExtraData::from(url);

        let mut tree = Self {
            locale: Default::default(),
            nodes: Vec::with_capacity(256),
            doc_id: NodeId(0),
            html_id: NodeId(1),
            body_id: NodeId(2),
            guard,
            url_extra_data,
        };

        let doc_id = tree.alloc_node(NodeData::Document);
        let html_id = tree.alloc_element("html");
        let body_id = tree.alloc_element("body");
        tree.append_child(doc_id, html_id);
        tree.append_child(html_id, body_id);
        tree.doc_id = doc_id;
        tree.html_id = html_id;
        tree.body_id = body_id;
        tree
    }

    pub fn alloc_node(&mut self, data: NodeData) -> NodeId {
        let id = NodeId(self.nodes.len());
        self.nodes.push(DomNode {
            id,
            tree_ptr: std::ptr::null(),
            parent: None,
            children: Vec::new(),
            prev_sibling: None,
            next_sibling: None,
            data,
            stylo_data: ElementDataWrapper::default(),
            has_stylo_data: AtomicBool::new(false),
            element_state: ElementState::empty(),
            selector_flags: Cell::new(ElementSelectorFlags::empty()),
            dirty_descendants: AtomicBool::new(true),
            taffy_layout: taffy::Layout::new(),
            taffy_cache: taffy::Cache::new(),
            inline_cache: None,
            is_inline_root: false,
            layout_children: Vec::new(),
        });
        id
    }

    pub fn alloc_element(&mut self, tag: &str) -> NodeId {
        let el = ElementData::new(tag);
        let id = self.alloc_node(NodeData::Element(el));
        if tag == "a" {
            self.nodes[id.0]
                .element_state
                .insert(ElementState::UNVISITED);
        }
        id
    }

    pub fn alloc_text(&mut self, text: impl Into<String>) -> NodeId {
        self.alloc_node(NodeData::Text(text.into()))
    }

    pub fn append_child(&mut self, parent: NodeId, child: NodeId) {
        let prev = self.nodes[parent.0].children.last().copied();
        if let Some(prev_id) = prev {
            self.nodes[prev_id.0].next_sibling = Some(child);
        }
        self.nodes[child.0].parent = Some(parent);
        self.nodes[child.0].prev_sibling = prev;
        self.nodes[child.0].next_sibling = None;
        self.nodes[parent.0].children.push(child);
    }

    pub fn set_attr(&mut self, id: NodeId, name: &str, value: impl Into<String>) {
        let guard = self.guard.clone();
        let url_data = self.url_extra_data.clone();
        if let Some(el) = self.nodes[id.0].as_element_mut() {
            el.set_attr(name, value, &guard, &url_data);
        }
    }

    pub fn add_class(&mut self, id: NodeId, class: &str) {
        if let Some(el) = self.nodes[id.0].as_element_mut() {
            el.add_class(class);
        }
    }

    pub fn node(&self, id: NodeId) -> &DomNode {
        &self.nodes[id.0]
    }

    pub fn node_mut(&mut self, id: NodeId) -> &mut DomNode {
        &mut self.nodes[id.0]
    }

    /// Bind internal `tree_ptr` on every node prior to Stylo traversal (so `StyloNode<'a>(&'a DomNode)` is strictly pointer-sized).
    pub(crate) fn bind_tree_ptrs(&mut self) {
        let ptr: *const DomTree = self as *const DomTree;
        for node in &mut self.nodes {
            node.tree_ptr = ptr;
        }
    }
}

impl Default for DomTree {
    fn default() -> Self {
        Self::new()
    }
}
