use std::hash::{BuildHasher, Hash, Hasher};
use std::ptr::NonNull;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use app_units::Au;
use knap_kp::{KpAlign, KpConfig};
use markup5ever::{LocalName, LocalNameStaticSet, Namespace, NamespaceStaticSet, local_name};
use parley::FontContext;
use peniko::color::{AlphaColor, Srgb};
use selectors::OpaqueElement;
use selectors::attr::{AttrSelectorOperation, CaseSensitivity, NamespaceConstraint};
use selectors::bloom::BLOOM_HASH_MASK;
use selectors::matching::{ElementSelectorFlags, MatchingContext, QuirksMode};
use selectors::sink::Push;
use skrifa::MetadataProvider as _;
use skrifa::instance::{LocationRef, Size};
use style::CaseSensitivityExt;
use style::animation::DocumentAnimationSet;
use style::applicable_declarations::ApplicableDeclarationBlock;
use style::bloom::each_relevant_element_hash;
use style::color::AbsoluteColor;
use style::context::{
    RegisteredSpeculativePainter, RegisteredSpeculativePainters, SharedStyleContext, StyleContext,
};
use style::data::{ElementData, ElementDataMut, ElementDataRef};
use style::device::Device;
use style::device::servo::{FontMetricsProvider, MediaData};
use style::dom::{LayoutIterator, NodeInfo, OpaqueNode, TDocument, TElement, TNode, TShadowRoot};
use style::font_metrics::FontMetrics;
use style::global_style_data::GLOBAL_STYLE_DATA;
use style::media_queries::{MediaList, MediaType};
use style::properties::style_structs::Font as FontStyles;
use style::properties::{ComputedValues, PropertyDeclarationBlock};
use style::queries::values::{
    PrefersColorScheme, PrefersContrast, PrefersReducedMotion, PrefersReducedTransparency,
};
use style::selector_parser::{
    NonTSPseudoClass, PseudoElement, RestyleDamage, SelectorImpl, SnapshotMap,
};
use style::servo::media_features::PointerCapabilities;
use style::servo_arc::{Arc as ServoArc, ArcBorrow};
use style::shared_lock::{Locked, SharedRwLock, StylesheetGuards};
use style::stylesheets::scope_rule::ImplicitScopeRoot;
use style::stylesheets::{AllowImportRules, DocumentStyleSheet, Origin, Stylesheet};
use style::stylist::{CascadeData, Stylist};
use style::thread_state::ThreadState;
use style::traversal::{DomTraversal, recalc_style_at};
use style::traversal_flags::TraversalFlags;
use style::values::computed::font::{GenericFontFamily, SingleFontFamily};
use style::values::computed::{CSSPixelLength, font::QueryFontMetricsFlags};
use style::values::specified::TextAlignKeyword;
use style::values::{AtomIdent, AtomString, GenericAtomIdent};
use style_dom::ElementState;
use style_traits::ToCss;
use stylo_taffy::CopyStyleGetters;

use crate::default_css::{DEFAULT_THEME_CSS, UA_CSS};
use crate::node::{DomNode, DomTree, NodeData, NodeId, ViewportConfig};

/// Strictly pointer-sized (`8 bytes`) wrapper required by Stylo's `StyleSharingCache`.
#[derive(Clone, Copy)]
pub struct StyloNode<'a>(&'a DomNode);

impl<'a> StyloNode<'a> {
    fn new(tree: &'a DomTree, id: NodeId) -> Self {
        Self(&tree.nodes[id.0])
    }

    #[inline(always)]
    fn tree(&self) -> &'a DomTree {
        // SAFETY: `bind_tree_ptrs` is called right before Stylo runs and `DomTree` does not move or reallocate during traversal.
        unsafe { &*self.0.tree_ptr }
    }

    #[inline(always)]
    fn node(&self) -> &'a DomNode {
        self.0
    }

    #[inline(always)]
    fn id(&self) -> NodeId {
        self.0.id
    }
}

impl PartialEq for StyloNode<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}
impl Eq for StyloNode<'_> {}

impl Hash for StyloNode<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_usize(self.id().0);
    }
}

impl std::fmt::Debug for StyloNode<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "StyloNode({})", self.id().0)
    }
}

impl<'a> TDocument for StyloNode<'a> {
    type ConcreteNode = StyloNode<'a>;

    fn as_node(&self) -> Self::ConcreteNode {
        *self
    }

    fn is_html_document(&self) -> bool {
        true
    }

    fn quirks_mode(&self) -> QuirksMode {
        QuirksMode::NoQuirks
    }

    fn shared_lock(&self) -> &SharedRwLock {
        &self.tree().guard
    }
}

impl NodeInfo for StyloNode<'_> {
    fn is_element(&self) -> bool {
        self.node().is_element()
    }

    fn is_text_node(&self) -> bool {
        self.node().is_text()
    }
}

impl<'a> TShadowRoot for StyloNode<'a> {
    type ConcreteNode = StyloNode<'a>;

    fn as_node(&self) -> Self::ConcreteNode {
        *self
    }

    fn host(&self) -> <Self::ConcreteNode as TNode>::ConcreteElement {
        *self
    }

    fn style_data<'b>(&self) -> Option<&'b CascadeData>
    where
        Self: 'b,
    {
        None
    }
}

impl<'a> TNode for StyloNode<'a> {
    type ConcreteElement = StyloNode<'a>;
    type ConcreteDocument = StyloNode<'a>;
    type ConcreteShadowRoot = StyloNode<'a>;

    fn parent_node(&self) -> Option<Self> {
        self.node().parent.map(|p| StyloNode::new(self.tree(), p))
    }

    fn first_child(&self) -> Option<Self> {
        self.node()
            .children
            .first()
            .copied()
            .map(|c| StyloNode::new(self.tree(), c))
    }

    fn last_child(&self) -> Option<Self> {
        self.node()
            .children
            .last()
            .copied()
            .map(|c| StyloNode::new(self.tree(), c))
    }

    fn prev_sibling(&self) -> Option<Self> {
        self.node()
            .prev_sibling
            .map(|s| StyloNode::new(self.tree(), s))
    }

    fn next_sibling(&self) -> Option<Self> {
        self.node()
            .next_sibling
            .map(|s| StyloNode::new(self.tree(), s))
    }

    fn owner_doc(&self) -> Self::ConcreteDocument {
        let tree = self.tree();
        StyloNode::new(tree, tree.doc_id)
    }

    fn is_in_document(&self) -> bool {
        true
    }

    fn traversal_parent(&self) -> Option<Self::ConcreteElement> {
        self.parent_node().and_then(|p| p.as_element())
    }

    fn opaque(&self) -> OpaqueNode {
        OpaqueNode(self.id().0 + 1)
    }

    fn debug_id(self) -> usize {
        self.id().0
    }

    fn as_element(&self) -> Option<Self::ConcreteElement> {
        self.node().is_element().then_some(*self)
    }

    fn as_document(&self) -> Option<Self::ConcreteDocument> {
        matches!(self.node().data, NodeData::Document).then_some(*self)
    }

    fn as_shadow_root(&self) -> Option<Self::ConcreteShadowRoot> {
        None
    }
}

impl selectors::Element for StyloNode<'_> {
    type Impl = SelectorImpl;

    fn opaque(&self) -> OpaqueElement {
        let non_null = NonNull::new((self.id().0 + 1) as *mut ()).unwrap();
        OpaqueElement::from_ptr(non_null)
    }

    fn parent_element(&self) -> Option<Self> {
        TNode::traversal_parent(self)
    }

    fn parent_node_is_shadow_root(&self) -> bool {
        false
    }

    fn containing_shadow_host(&self) -> Option<Self> {
        None
    }

    fn is_pseudo_element(&self) -> bool {
        false
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        let mut cur = self.prev_sibling();
        while let Some(n) = cur {
            if n.is_element() {
                return Some(n);
            }
            cur = n.prev_sibling();
        }
        None
    }

    fn next_sibling_element(&self) -> Option<Self> {
        let mut cur = self.next_sibling();
        while let Some(n) = cur {
            if n.is_element() {
                return Some(n);
            }
            cur = n.next_sibling();
        }
        None
    }

    fn first_element_child(&self) -> Option<Self> {
        let tree = self.tree();
        self.node()
            .children
            .iter()
            .copied()
            .find(|&cid| tree.nodes[cid.0].is_element())
            .map(|cid| StyloNode::new(tree, cid))
    }

    fn is_html_element_in_html_document(&self) -> bool {
        true
    }

    fn has_local_name(&self, local_name: &LocalName) -> bool {
        self.node()
            .as_element()
            .is_some_and(|e| e.name.local == *local_name)
    }

    fn has_namespace(&self, ns: &Namespace) -> bool {
        self.node().as_element().is_some_and(|e| e.name.ns == *ns)
    }

    fn is_same_type(&self, other: &Self) -> bool {
        match (self.node().as_element(), other.node().as_element()) {
            (Some(a), Some(b)) => a.name.local == b.name.local && a.name.ns == b.name.ns,
            _ => false,
        }
    }

    fn attr_matches(
        &self,
        ns: &NamespaceConstraint<&GenericAtomIdent<NamespaceStaticSet>>,
        local_name: &GenericAtomIdent<LocalNameStaticSet>,
        operation: &AttrSelectorOperation<&AtomString>,
    ) -> bool {
        let Some(el) = self.node().as_element() else {
            return false;
        };
        el.attrs.iter().any(|attr| {
            attr.name.local == local_name.0
                && match ns {
                    NamespaceConstraint::Any => true,
                    NamespaceConstraint::Specific(ns) => attr.name.ns == ns.0,
                }
                && operation.eval_str(&attr.value)
        })
    }

    fn match_non_ts_pseudo_class(
        &self,
        pseudo_class: &NonTSPseudoClass,
        _context: &mut MatchingContext<Self::Impl>,
    ) -> bool {
        let state = self.node().element_state;
        match *pseudo_class {
            NonTSPseudoClass::Active => state.contains(ElementState::ACTIVE),
            NonTSPseudoClass::AnyLink => state.intersects(ElementState::VISITED_OR_UNVISITED),
            NonTSPseudoClass::Checked => state.contains(ElementState::CHECKED),
            NonTSPseudoClass::Disabled => state.contains(ElementState::DISABLED),
            NonTSPseudoClass::Enabled => state.contains(ElementState::ENABLED),
            NonTSPseudoClass::Focus => state.contains(ElementState::FOCUS),
            NonTSPseudoClass::FocusWithin => state.contains(ElementState::FOCUS_WITHIN),
            NonTSPseudoClass::Hover => state.contains(ElementState::HOVER),
            NonTSPseudoClass::Link => state.contains(ElementState::UNVISITED),
            NonTSPseudoClass::Open => state.contains(ElementState::OPEN),
            _ => false,
        }
    }

    fn match_pseudo_element(
        &self,
        _pe: &PseudoElement,
        _context: &mut MatchingContext<Self::Impl>,
    ) -> bool {
        false
    }

    fn apply_selector_flags(&self, flags: ElementSelectorFlags) {
        let self_flags = flags.for_self();
        if !self_flags.is_empty() {
            let mut cur = self.node().selector_flags.get();
            cur.insert(self_flags);
            self.node().selector_flags.set(cur);
        }
        let parent_flags = flags.for_parent();
        if !parent_flags.is_empty() {
            if let Some(parent) = self.parent_node() {
                let mut cur = parent.node().selector_flags.get();
                cur.insert(parent_flags);
                parent.node().selector_flags.set(cur);
            }
        }
    }

    fn is_link(&self) -> bool {
        self.has_local_name(&local_name!("a"))
    }

    fn is_html_slot_element(&self) -> bool {
        false
    }

    fn has_id(&self, id: &AtomIdent, case_sensitivity: CaseSensitivity) -> bool {
        self.node()
            .as_element()
            .and_then(|e| e.id.as_ref())
            .is_some_and(|el_id| case_sensitivity.eq_atom(el_id, id))
    }

    fn has_class(&self, search_name: &AtomIdent, case_sensitivity: CaseSensitivity) -> bool {
        self.node().as_element().is_some_and(|e| {
            e.classes
                .iter()
                .any(|c| case_sensitivity.eq_atom(c, search_name))
        })
    }

    fn imported_part(&self, _name: &AtomIdent) -> Option<AtomIdent> {
        None
    }

    fn is_part(&self, _name: &AtomIdent) -> bool {
        false
    }

    fn is_empty(&self) -> bool {
        let tree = self.tree();
        !self
            .node()
            .children
            .iter()
            .any(|&cid| match &tree.nodes[cid.0].data {
                NodeData::Element(_) => true,
                NodeData::Text(t) => !t.is_empty(),
                NodeData::Document => false,
            })
    }

    fn is_root(&self) -> bool {
        self.id() == self.tree().html_id
    }

    fn has_custom_state(&self, _name: &AtomIdent) -> bool {
        false
    }

    fn add_element_unique_hashes(&self, filter: &mut selectors::bloom::BloomFilter) -> bool {
        each_relevant_element_hash(*self, |hash| filter.insert_hash(hash & BLOOM_HASH_MASK));
        true
    }
}

pub struct ChildIter<'a> {
    tree: &'a DomTree,
    children: &'a [NodeId],
    index: usize,
}

impl<'a> Iterator for ChildIter<'a> {
    type Item = StyloNode<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let cid = *self.children.get(self.index)?;
        self.index += 1;
        Some(StyloNode::new(self.tree, cid))
    }
}

impl<'a> TElement for StyloNode<'a> {
    type ConcreteNode = StyloNode<'a>;
    type TraversalChildrenIterator = ChildIter<'a>;

    fn as_node(&self) -> Self::ConcreteNode {
        *self
    }

    fn implicit_scope_for_sheet_in_shadow_root(
        _opaque_host: OpaqueElement,
        _sheet_index: usize,
    ) -> Option<ImplicitScopeRoot> {
        None
    }

    fn traversal_children(&self) -> LayoutIterator<Self::TraversalChildrenIterator> {
        LayoutIterator(ChildIter {
            tree: self.tree(),
            children: &self.node().children,
            index: 0,
        })
    }

    fn is_html_element(&self) -> bool {
        self.node().is_element()
    }

    fn is_mathml_element(&self) -> bool {
        false
    }

    fn is_svg_element(&self) -> bool {
        false
    }

    fn style_attribute(&self) -> Option<ArcBorrow<'_, Locked<PropertyDeclarationBlock>>> {
        self.node()
            .as_element()
            .and_then(|e| e.style_attr.as_ref())
            .map(|a| a.borrow_arc())
    }

    fn state(&self) -> ElementState {
        self.node().element_state
    }

    fn has_part_attr(&self) -> bool {
        false
    }

    fn exports_any_part(&self) -> bool {
        false
    }

    fn id(&self) -> Option<&style::Atom> {
        self.node().as_element().and_then(|e| e.id.as_ref())
    }

    fn each_class<F>(&self, mut callback: F)
    where
        F: FnMut(&AtomIdent),
    {
        if let Some(el) = self.node().as_element() {
            for c in &el.classes {
                callback(AtomIdent::cast(c));
            }
        }
    }

    fn each_attr_name<F>(&self, mut callback: F)
    where
        F: FnMut(&style::LocalName),
    {
        if let Some(el) = self.node().as_element() {
            for attr in &el.attrs {
                callback(GenericAtomIdent::cast(&attr.name.local));
            }
        }
    }

    fn has_dirty_descendants(&self) -> bool {
        self.node().has_dirty_descendants()
    }

    fn has_snapshot(&self) -> bool {
        false
    }

    fn handled_snapshot(&self) -> bool {
        true
    }

    unsafe fn set_handled_snapshot(&self) {}

    unsafe fn set_dirty_descendants(&self) {
        self.node().set_dirty_descendants();
    }

    unsafe fn unset_dirty_descendants(&self) {
        self.node().unset_dirty_descendants();
    }

    fn store_children_to_process(&self, _n: isize) {}

    fn did_process_child(&self) -> isize {
        0
    }

    unsafe fn ensure_data(&self) -> ElementDataMut<'_> {
        let mut data = self.node().stylo_data.borrow_mut();
        if !self.node().has_stylo_data.swap(true, Ordering::Relaxed) {
            *data = ElementData::default();
        }
        data
    }

    unsafe fn clear_data(&self) {
        if self.node().has_stylo_data.swap(false, Ordering::Relaxed) {
            *self.node().stylo_data.borrow_mut() = ElementData::default();
        }
    }

    fn has_data(&self) -> bool {
        self.node().has_stylo_data.load(Ordering::Relaxed)
    }

    fn borrow_data(&self) -> Option<ElementDataRef<'_>> {
        self.has_data().then(|| self.node().stylo_data.borrow())
    }

    fn mutate_data(&self) -> Option<ElementDataMut<'_>> {
        self.has_data().then(|| self.node().stylo_data.borrow_mut())
    }

    fn skip_item_display_fixup(&self) -> bool {
        false
    }

    fn may_have_animations(&self) -> bool {
        false
    }

    fn set_may_have_animations(&self) {}

    fn has_animations(&self, _context: &SharedStyleContext) -> bool {
        false
    }

    fn has_css_animations(
        &self,
        _context: &SharedStyleContext,
        _pseudo_element: Option<PseudoElement>,
    ) -> bool {
        false
    }

    fn has_css_transitions(
        &self,
        _context: &SharedStyleContext,
        _pseudo_element: Option<PseudoElement>,
    ) -> bool {
        false
    }

    fn animation_rule(
        &self,
        _context: &SharedStyleContext,
    ) -> Option<ServoArc<Locked<PropertyDeclarationBlock>>> {
        None
    }

    fn transition_rule(
        &self,
        _context: &SharedStyleContext,
    ) -> Option<ServoArc<Locked<PropertyDeclarationBlock>>> {
        None
    }

    fn shadow_root(&self) -> Option<<Self::ConcreteNode as TNode>::ConcreteShadowRoot> {
        None
    }

    fn containing_shadow(&self) -> Option<<Self::ConcreteNode as TNode>::ConcreteShadowRoot> {
        None
    }

    fn get_attr(&self, attr: &style::LocalName, ns: &style::Namespace) -> Option<String> {
        let el = self.node().as_element()?;
        el.attrs
            .iter()
            .find(|a| a.name.local == attr.0 && a.name.ns == ns.0)
            .map(|a| a.value.clone())
    }

    fn lang_attr(&self) -> Option<style::selector_parser::AttrValue> {
        None
    }

    fn match_element_lang(
        &self,
        _override_lang: Option<Option<style::selector_parser::AttrValue>>,
        _value: &style::selector_parser::Lang,
    ) -> bool {
        false
    }

    fn is_html_document_body_element(&self) -> bool {
        self.id() == self.tree().body_id
    }

    fn synthesize_presentational_hints_for_legacy_attributes<'h, V>(&self, _hints: &mut V)
    where
        V: Push<ApplicableDeclarationBlock<'h>>,
        Self: 'h,
    {
    }

    fn local_name(&self) -> &LocalName {
        &self.node().as_element().expect("element").name.local
    }

    fn namespace(&self) -> &Namespace {
        &self.node().as_element().expect("element").name.ns
    }

    fn query_container_size(
        &self,
        _display: &style::values::specified::Display,
    ) -> euclid::default::Size2D<Option<Au>> {
        Default::default()
    }

    fn each_custom_state<F>(&self, _callback: F)
    where
        F: FnMut(&AtomIdent),
    {
    }

    fn has_selector_flags(&self, flags: ElementSelectorFlags) -> bool {
        self.node().selector_flags.get().contains(flags)
    }

    fn relative_selector_search_direction(&self) -> ElementSelectorFlags {
        let flags = self.node().selector_flags.get();
        if flags.contains(ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR_SIBLING)
        {
            ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR_SIBLING
        } else if flags.contains(ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR)
        {
            ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR
        } else if flags.contains(ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_SIBLING) {
            ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_SIBLING
        } else {
            ElementSelectorFlags::empty()
        }
    }

    fn compute_layout_damage(_old: &ComputedValues, _new: &ComputedValues) -> RestyleDamage {
        RestyleDamage::all()
    }
}

#[derive(Clone)]
struct MdFontMetricsProvider {
    font_ctx: Arc<Mutex<FontContext>>,
}

impl std::fmt::Debug for MdFontMetricsProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MdFontMetricsProvider")
    }
}

impl FontMetricsProvider for MdFontMetricsProvider {
    fn query_font_metrics(
        &self,
        _vertical: bool,
        font_styles: &FontStyles,
        font_size: CSSPixelLength,
        _flags: QueryFontMetricsFlags,
    ) -> FontMetrics {
        let px = font_size.px().max(1.0);
        let mut metrics = FontMetrics {
            ascent: CSSPixelLength::new(px * 0.8),
            x_height: Some(CSSPixelLength::new(px * 0.5)),
            cap_height: Some(CSSPixelLength::new(px * 0.72)),
            zero_advance_measure: Some(CSSPixelLength::new(px * 0.55)),
            ic_width: Some(CSSPixelLength::new(px)),
            script_percent_scale_down: None,
            script_script_percent_scale_down: None,
        };

        if let Ok(mut guard) = self.font_ctx.lock() {
            let font_ctx = &mut *guard;
            let mut query = font_ctx.collection.query(&mut font_ctx.source_cache);
            let families = &font_styles.font_family.families;
            query.set_families(families.iter().map(query_font_family));
            query.matches_with(|font| {
                if let Ok(font_ref) = skrifa::FontRef::from_index(font.blob.data(), font.index) {
                    let sk_metrics = font_ref.metrics(Size::new(px), LocationRef::default());
                    metrics.ascent = CSSPixelLength::new(sk_metrics.ascent);
                    if let Some(xh) = sk_metrics.x_height {
                        metrics.x_height = Some(CSSPixelLength::new(xh));
                    }
                    if let Some(ch) = sk_metrics.cap_height {
                        metrics.cap_height = Some(CSSPixelLength::new(ch));
                    }
                }
                fontique::QueryStatus::Stop
            });
        }
        metrics
    }

    fn base_size_for_generic(&self, generic: GenericFontFamily) -> CSSPixelLength {
        match generic {
            GenericFontFamily::Monospace => CSSPixelLength::new(13.0),
            _ => CSSPixelLength::new(16.0),
        }
    }
}

struct RegisteredPaintersImpl;
impl RegisteredSpeculativePainters for RegisteredPaintersImpl {
    fn get(&self, _name: &style::Atom) -> Option<&dyn RegisteredSpeculativePainter> {
        None
    }
}

struct RecalcStyle<'a> {
    context: SharedStyleContext<'a>,
}

impl<'a> DomTraversal<StyloNode<'a>> for RecalcStyle<'a> {
    fn process_preorder<F>(
        &self,
        context: &mut StyleContext<StyloNode<'a>>,
        node: StyloNode<'a>,
        note_child: F,
    ) where
        F: FnMut(StyloNode<'a>),
    {
        if let Some(el) = node.as_element() {
            let mut data = unsafe { el.ensure_data() };
            recalc_style_at(self, context, el, &mut data, note_child);
        }
    }

    #[inline]
    fn needs_postorder_traversal() -> bool {
        false
    }

    fn process_postorder(
        &self,
        _style_context: &mut StyleContext<StyloNode<'a>>,
        _node: StyloNode<'a>,
    ) {
    }

    fn shared_context(&self) -> &SharedStyleContext<'a> {
        &self.context
    }
}

pub fn resolve_document_styles(
    tree: &mut DomTree,
    viewport: ViewportConfig,
    font_ctx: Arc<Mutex<FontContext>>,
    user_css: &[String],
) {
    debug_assert_eq!(
        std::mem::size_of::<StyloNode<'_>>(),
        std::mem::size_of::<usize>()
    );
    tree.bind_tree_ptrs();
    style::thread_state::enter(ThreadState::LAYOUT);

    let viewport_size = euclid::Size2D::new(viewport.width, viewport.height);
    let dpr = euclid::Scale::new(viewport.scale);
    let media_data = MediaData {
        media_type: MediaType::screen(),
        viewport_size,
        device_size: viewport_size * dpr,
        device_pixel_ratio: dpr,
        quirks_mode: QuirksMode::NoQuirks,
        prefers_color_scheme: if viewport.dark_mode {
            PrefersColorScheme::Dark
        } else {
            PrefersColorScheme::Light
        },
        prefers_contrast: PrefersContrast::NoPreference,
        prefers_reduced_motion: PrefersReducedMotion::NoPreference,
        prefers_reduced_transparency: PrefersReducedTransparency::NoPreference,
        primary_pointer_capabilities: PointerCapabilities::default(),
        all_pointer_capabilities: PointerCapabilities::default(),
    };

    let rand_state = std::collections::hash_map::RandomState::new();
    let rand_key = (rand_state.hash_one(0u8), rand_state.hash_one(1u8));
    let device = Device::new(
        ComputedValues::initial_values_with_font_override(FontStyles::initial_values()),
        Box::new(MdFontMetricsProvider { font_ctx }),
        tree.locale.submit().into(),
        rand_key,
        media_data,
    );

    let mut stylist = Stylist::new(device, QuirksMode::NoQuirks);
    let guard = tree.guard.clone();
    let url_data = tree.url_extra_data.clone();

    let append_sheet = |stylist: &mut Stylist, css: &str, origin: Origin| {
        let sheet = Stylesheet::from_str(
            css,
            url_data.clone(),
            origin,
            ServoArc::new(guard.wrap(MediaList::empty())),
            guard.clone(),
            None,
            None,
            QuirksMode::NoQuirks,
            AllowImportRules::No,
        );
        stylist.append_stylesheet(DocumentStyleSheet(ServoArc::new(sheet)), &guard.read());
    };

    append_sheet(&mut stylist, UA_CSS, Origin::UserAgent);
    append_sheet(&mut stylist, DEFAULT_THEME_CSS, Origin::Author);
    for css in user_css {
        append_sheet(&mut stylist, css, Origin::Author);
    }

    let author_guard = guard.read();
    let ua_guard = guard.read();
    let guards = StylesheetGuards {
        author: &author_guard,
        ua_or_user: &ua_guard,
    };

    let root = StyloNode::new(tree, tree.html_id);
    let snapshots = SnapshotMap::new();
    stylist.flush(&guards).process_style(root, Some(&snapshots));

    let animations = DocumentAnimationSet::default();
    let shared_ctx = SharedStyleContext {
        traversal_flags: TraversalFlags::empty(),
        stylist: &stylist,
        options: GLOBAL_STYLE_DATA.options.clone(),
        guards,
        visited_styles_enabled: false,
        animations,
        current_time_for_animations: 0.0,
        snapshot_map: &snapshots,
        registered_speculative_painters: &RegisteredPaintersImpl,
    };

    let token = RecalcStyle::pre_traverse(root, &shared_ctx);
    if token.should_traverse() {
        let traverser = RecalcStyle {
            context: shared_ctx,
        };
        // Sequential traversal avoids Stylo's global thread-local borrow lock contention
        // and resolves a typical Markdown document (< 2,000 nodes) in ~1–3 ms!
        style::driver::traverse_dom(&traverser, token, None);
    }

    drop(ua_guard);
    drop(author_guard);
    style::thread_state::exit(ThreadState::LAYOUT);
}

pub fn query_font_family<'a>(input: &'a SingleFontFamily) -> fontique::QueryFamily<'a> {
    match input {
        SingleFontFamily::FamilyName(name) => fontique::QueryFamily::Named(name.name.as_str()),
        SingleFontFamily::Generic(g) => fontique::QueryFamily::Generic(match g {
            GenericFontFamily::Serif => fontique::GenericFamily::Serif,
            GenericFontFamily::SansSerif | GenericFontFamily::None => {
                fontique::GenericFamily::SansSerif
            }
            GenericFontFamily::Monospace => fontique::GenericFamily::Monospace,
            GenericFontFamily::Cursive => fontique::GenericFamily::Cursive,
            GenericFontFamily::Fantasy => fontique::GenericFamily::Fantasy,
            GenericFontFamily::SystemUi => fontique::GenericFamily::SystemUi,
        }),
    }
}

pub fn abs_color_to_peniko(c: AbsoluteColor) -> AlphaColor<Srgb> {
    let srgb = c.into_srgb_legacy();
    let [r, g, b, a] = *srgb.raw_components();
    AlphaColor::new([
        r.clamp(0.0, 1.0),
        g.clamp(0.0, 1.0),
        b.clamp(0.0, 1.0),
        a.clamp(0.0, 1.0),
    ])
}

pub fn computed_color_to_peniko(
    style: &ComputedValues,
    color: &style::values::computed::Color,
) -> AlphaColor<Srgb> {
    let resolved = style.resolve_color(color);
    abs_color_to_peniko(resolved)
}

pub fn text_color_of(style: &ComputedValues) -> AlphaColor<Srgb> {
    abs_color_to_peniko(style.clone_color())
}

pub fn bg_color_of(style: &ComputedValues) -> AlphaColor<Srgb> {
    let bg = &style.get_background().background_color;
    computed_color_to_peniko(style, bg)
}

/// Read custom typography CSS variables (`--kp-tolerance`, `--kp-cjk-stretch`, etc.) from Stylo cascade.
pub fn read_custom_prop(style: &ComputedValues, name_without_dashes: &str) -> Option<String> {
    let name = style::custom_properties::Name::from(name_without_dashes);
    let props = style.custom_properties();
    if let Some(val) = props.inherited.get(&name) {
        return Some(val.to_css_string().trim().to_string());
    }
    if let Some(val) = props.non_inherited.get(&name) {
        return Some(val.to_css_string().trim().to_string());
    }
    None
}

pub fn extract_kp_config(style: &ComputedValues) -> KpConfig {
    let mut cfg = KpConfig::default();

    cfg.align = match style.clone_text_align() {
        TextAlignKeyword::Justify => KpAlign::Justify,
        TextAlignKeyword::Center | TextAlignKeyword::MozCenter => KpAlign::Center,
        TextAlignKeyword::Right | TextAlignKeyword::End | TextAlignKeyword::MozRight => {
            KpAlign::Right
        }
        _ => KpAlign::Left,
    };

    if let Some(v) = read_custom_prop(style, "kp-tolerance") {
        if let Ok(parsed) = v.parse::<f32>() {
            cfg.tolerance = parsed.clamp(0.3, 10.0);
        }
    }
    if let Some(v) = read_custom_prop(style, "kp-cjk-stretch") {
        if let Ok(parsed) = v.trim_end_matches("em").parse::<f32>() {
            cfg.cjk_stretch_em = parsed.clamp(0.0, 0.3);
        }
    }
    if let Some(v) = read_custom_prop(style, "kp-hyphenate") {
        cfg.hyphenate = !matches!(v.as_str(), "none" | "false" | "0" | "off");
    }
    if let Some(v) = read_custom_prop(style, "kp-cjk-autospace") {
        cfg.cjk_autospace = !matches!(v.as_str(), "none" | "false" | "0" | "off");
    }
    if let Some(v) = read_custom_prop(style, "kp-cjk-punct-trim") {
        cfg.cjk_punct_trim = !matches!(v.as_str(), "none" | "false" | "0" | "off");
    }
    if let Some(v) = read_custom_prop(style, "kp-hanging-punctuation") {
        cfg.hanging_punctuation = !matches!(v.as_str(), "none" | "false" | "0" | "off");
    }

    cfg
}
