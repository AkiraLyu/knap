use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashSet;

use html5ever::interface::{ElemName, ElementFlags, NodeOrText, QuirksMode, TreeSink};
use html5ever::tendril::{StrTendril, TendrilSink};
use html5ever::{Attribute, LocalName, Namespace, ParseOpts, QualName, ns};

use crate::node::{DomTree, NodeId};

#[derive(Debug, Clone)]
enum HtmlTempData {
    Document,
    Element {
        name: QualName,
        attrs: Vec<(String, String)>,
    },
    Text(String),
    Comment,
}

#[derive(Debug, Clone)]
struct HtmlTempNode {
    data: HtmlTempData,
    parent: Option<usize>,
    children: Vec<usize>,
}

struct FragmentSink {
    nodes: RefCell<Vec<HtmlTempNode>>,
}

impl FragmentSink {
    fn new() -> Self {
        Self {
            nodes: RefCell::new(vec![HtmlTempNode {
                data: HtmlTempData::Document,
                parent: None,
                children: Vec::new(),
            }]),
        }
    }

    fn alloc(&self, data: HtmlTempData) -> usize {
        let mut nodes = self.nodes.borrow_mut();
        let id = nodes.len();
        nodes.push(HtmlTempNode {
            data,
            parent: None,
            children: Vec::new(),
        });
        id
    }
}

impl TreeSink for FragmentSink {
    type Handle = usize;
    type Output = Vec<HtmlTempNode>;
    type ElemName<'a>
        = ExpandedElemName
    where
        Self: 'a;

    fn finish(self) -> Self::Output {
        self.nodes.into_inner()
    }

    fn parse_error(&self, _msg: Cow<'static, str>) {}

    fn get_document(&self) -> Self::Handle {
        0
    }

    fn elem_name<'a>(&'a self, target: &'a Self::Handle) -> Self::ElemName<'a> {
        let nodes = self.nodes.borrow();
        match &nodes[*target].data {
            HtmlTempData::Element { name, .. } => ExpandedElemName(name.clone()),
            _ => ExpandedElemName(QualName::new(None, ns!(html), LocalName::from("div"))),
        }
    }

    fn create_element(
        &self,
        name: QualName,
        attrs: Vec<Attribute>,
        _flags: ElementFlags,
    ) -> Self::Handle {
        let pairs = attrs
            .into_iter()
            .map(|a| (a.name.local.to_string(), a.value.to_string()))
            .collect();
        self.alloc(HtmlTempData::Element { name, attrs: pairs })
    }

    fn create_comment(&self, _text: StrTendril) -> Self::Handle {
        self.alloc(HtmlTempData::Comment)
    }

    fn create_pi(&self, _target: StrTendril, _data: StrTendril) -> Self::Handle {
        self.alloc(HtmlTempData::Comment)
    }

    fn append(&self, parent: &Self::Handle, child: NodeOrText<Self::Handle>) {
        let mut nodes = self.nodes.borrow_mut();
        match child {
            NodeOrText::AppendText(text) => {
                if let Some(&last_id) = nodes[*parent].children.last() {
                    if let HtmlTempData::Text(ref mut prev) = nodes[last_id].data {
                        prev.push_str(&text);
                        return;
                    }
                }
                let tid = nodes.len();
                nodes.push(HtmlTempNode {
                    data: HtmlTempData::Text(text.to_string()),
                    parent: Some(*parent),
                    children: Vec::new(),
                });
                nodes[*parent].children.push(tid);
            }
            NodeOrText::AppendNode(cid) => {
                nodes[cid].parent = Some(*parent);
                nodes[*parent].children.push(cid);
            }
        }
    }

    fn append_based_on_parent_node(
        &self,
        element: &Self::Handle,
        prev_element: &Self::Handle,
        child: NodeOrText<Self::Handle>,
    ) {
        let has_parent = self.nodes.borrow()[*element].parent.is_some();
        if has_parent {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(
        &self,
        _name: StrTendril,
        _public_id: StrTendril,
        _system_id: StrTendril,
    ) {
    }

    fn get_template_contents(&self, target: &Self::Handle) -> Self::Handle {
        *target
    }

    fn same_node(&self, x: &Self::Handle, y: &Self::Handle) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, _mode: QuirksMode) {}

    fn append_before_sibling(&self, sibling: &Self::Handle, new_node: NodeOrText<Self::Handle>) {
        let mut nodes = self.nodes.borrow_mut();
        let Some(parent) = nodes[*sibling].parent else {
            return;
        };
        let pos = nodes[parent]
            .children
            .iter()
            .position(|c| c == sibling)
            .unwrap_or(nodes[parent].children.len());
        match new_node {
            NodeOrText::AppendText(text) => {
                let tid = nodes.len();
                nodes.push(HtmlTempNode {
                    data: HtmlTempData::Text(text.to_string()),
                    parent: Some(parent),
                    children: Vec::new(),
                });
                nodes[parent].children.insert(pos, tid);
            }
            NodeOrText::AppendNode(cid) => {
                if let Some(old_p) = nodes[cid].parent {
                    nodes[old_p].children.retain(|&c| c != cid);
                }
                nodes[cid].parent = Some(parent);
                nodes[parent].children.insert(pos, cid);
            }
        }
    }

    fn add_attrs_if_missing(&self, target: &Self::Handle, attrs: Vec<Attribute>) {
        let mut nodes = self.nodes.borrow_mut();
        if let HtmlTempData::Element {
            attrs: ref mut existing,
            ..
        } = nodes[*target].data
        {
            for a in attrs {
                let k = a.name.local.to_string();
                if !existing.iter().any(|(ek, _)| ek == &k) {
                    existing.push((k, a.value.to_string()));
                }
            }
        }
    }

    fn remove_from_parent(&self, target: &Self::Handle) {
        let mut nodes = self.nodes.borrow_mut();
        if let Some(p) = nodes[*target].parent.take() {
            nodes[p].children.retain(|&c| c != *target);
        }
    }

    fn reparent_children(&self, node: &Self::Handle, new_parent: &Self::Handle) {
        let mut nodes = self.nodes.borrow_mut();
        let children = std::mem::take(&mut nodes[*node].children);
        for cid in children {
            nodes[cid].parent = Some(*new_parent);
            nodes[*new_parent].children.push(cid);
        }
    }
}

#[derive(Debug)]
struct ExpandedElemName(QualName);

impl ElemName for ExpandedElemName {
    fn ns(&self) -> &Namespace {
        &self.0.ns
    }
    fn local_name(&self) -> &LocalName {
        &self.0.local
    }
}

/// Parse a raw HTML block using `html5ever` and graft all safe nodes into `DomTree`,
/// wiring interactive `<details><summary>` folding alongside Callout folding.
pub fn ingest_html_block(
    tree: &mut DomTree,
    parent: NodeId,
    raw_html: &str,
    fold_counter: &mut usize,
    toggled_folds: &HashSet<usize>,
) {
    let sink = FragmentSink::new();
    let ctx_name = QualName::new(None, ns!(html), LocalName::from("div"));
    let nodes = html5ever::parse_fragment(sink, ParseOpts::default(), ctx_name, Vec::new(), false)
        .one(raw_html);

    // html5ever wraps fragment content under synthetic `<html>` (child of Document 0)
    let root_children = if let Some(&first) = nodes[0].children.first() {
        if matches!(nodes[first].data, HtmlTempData::Element { ref name, .. } if &*name.local == "html")
        {
            nodes[first].children.clone()
        } else {
            nodes[0].children.clone()
        }
    } else {
        return;
    };

    for child_idx in root_children {
        graft_node(tree, parent, &nodes, child_idx, fold_counter, toggled_folds);
    }
}

fn graft_node(
    tree: &mut DomTree,
    parent: NodeId,
    nodes: &[HtmlTempNode],
    idx: usize,
    fold_counter: &mut usize,
    toggled_folds: &HashSet<usize>,
) {
    match &nodes[idx].data {
        HtmlTempData::Document | HtmlTempData::Comment => {}
        HtmlTempData::Text(t) => {
            if !t.trim().is_empty()
                || tree.node(parent).as_element().is_some_and(|e| {
                    matches!(
                        &*e.name.local,
                        "span"
                            | "p"
                            | "a"
                            | "strong"
                            | "em"
                            | "code"
                            | "kbd"
                            | "summary"
                            | "td"
                            | "th"
                            | "li"
                    )
                })
            {
                let tid = tree.alloc_text(t.clone());
                tree.append_child(parent, tid);
            }
        }
        HtmlTempData::Element { name, attrs } => {
            let tag: &str = &*name.local;
            // Drop script/style/iframe for safety in static native preview
            if matches!(tag, "script" | "style" | "iframe" | "object" | "embed") {
                return;
            }

            if tag == "details" {
                let fold_id = *fold_counter;
                *fold_counter += 1;
                let default_open = attrs.iter().any(|(k, _)| k == "open");
                let is_open = default_open ^ toggled_folds.contains(&fold_id);

                let details_el = tree.alloc_element("details");
                for (k, v) in attrs {
                    tree.set_attr(details_el, k, v.as_str());
                }
                if is_open {
                    tree.set_attr(details_el, "data-open", "true");
                }

                // Separate <summary> from body children
                let mut summary_idx = None;
                let mut body_children = Vec::new();
                for &cid in &nodes[idx].children {
                    if summary_idx.is_none()
                        && matches!(nodes[cid].data, HtmlTempData::Element { ref name, .. } if &*name.local == "summary")
                    {
                        summary_idx = Some(cid);
                    } else {
                        body_children.push(cid);
                    }
                }

                let summary_el = tree.alloc_element("summary");
                if let Some(el) = tree.node_mut(summary_el).as_element_mut() {
                    el.callout_toggle_id = Some(fold_id);
                    el.fold_chevron_collapsed = Some(!is_open);
                }
                if let Some(sidx) = summary_idx {
                    if let HtmlTempData::Element { attrs: sattrs, .. } = &nodes[sidx].data {
                        for (k, v) in sattrs {
                            tree.set_attr(summary_el, k, v.as_str());
                        }
                    }
                    for &scid in &nodes[sidx].children {
                        graft_node(tree, summary_el, nodes, scid, fold_counter, toggled_folds);
                    }
                } else {
                    let t = tree.alloc_text(tree.locale.details());
                    tree.append_child(summary_el, t);
                }
                tree.append_child(details_el, summary_el);

                let body_wrap = tree.alloc_element("div");
                tree.add_class(body_wrap, "details-content");
                if !is_open {
                    tree.set_attr(body_wrap, "data-collapsed", "true");
                }
                for bcid in body_children {
                    graft_node(tree, body_wrap, nodes, bcid, fold_counter, toggled_folds);
                }
                tree.append_child(details_el, body_wrap);
                tree.append_child(parent, details_el);
                return;
            }

            let el = tree.alloc_element(tag);
            for (k, v) in attrs {
                if k == "href" {
                    if let Some(ed) = tree.node_mut(el).as_element_mut() {
                        ed.link_dest = Some(v.clone());
                    }
                }
                tree.set_attr(el, k, v.as_str());
            }
            // Translate legacy HTML `<font color="...">` / `<center>` gracefully into inline styles
            if tag == "font" {
                if let Some((_, color)) = attrs.iter().find(|(k, _)| k == "color") {
                    tree.set_attr(el, "style", format!("color: {color}"));
                }
            }
            for &cid in &nodes[idx].children {
                graft_node(tree, el, nodes, cid, fold_counter, toggled_folds);
            }
            tree.append_child(parent, el);
        }
    }
}

/// Lightweight parsed inline HTML tag for pairing `pulldown-cmark` `Event::InlineHtml` tokens.
#[derive(Debug, Clone)]
pub enum InlineHtmlToken {
    Open {
        tag: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    Close {
        tag: String,
    },
    Ignore,
}

pub fn parse_inline_html_tag(raw: &str) -> InlineHtmlToken {
    let trimmed = raw.trim();
    if trimmed.starts_with("<!--") || !trimmed.starts_with('<') || !trimmed.ends_with('>') {
        return InlineHtmlToken::Ignore;
    }
    let inner = trimmed[1..trimmed.len() - 1].trim();
    if let Some(close_name) = inner.strip_prefix('/') {
        let tag = close_name
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if tag.is_empty() {
            return InlineHtmlToken::Ignore;
        }
        return InlineHtmlToken::Close { tag };
    }

    let self_closing = inner.ends_with('/');
    let body = inner.trim_end_matches('/').trim();
    let tag_end = body.find(|c: char| c.is_whitespace()).unwrap_or(body.len());
    let tag = body[..tag_end].to_ascii_lowercase();
    if tag.is_empty() || matches!(tag.as_str(), "script" | "style" | "iframe") {
        return InlineHtmlToken::Ignore;
    }

    let is_void = self_closing || matches!(tag.as_str(), "br" | "hr" | "img" | "wbr");
    let attr_src = body[tag_end..].trim();
    let attrs = parse_html_attrs(attr_src);

    InlineHtmlToken::Open {
        tag,
        attrs,
        self_closing: is_void,
    }
}

fn parse_html_attrs(src: &str) -> Vec<(String, String)> {
    let mut attrs = Vec::new();
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }
        let name_start = i;
        while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        let name = src[name_start..i].to_ascii_lowercase();
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let value = if i < len && bytes[i] == b'=' {
            i += 1;
            while i < len && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < len && (bytes[i] == b'"' || bytes[i] == b'\'') {
                let quote = bytes[i];
                i += 1;
                let vstart = i;
                while i < len && bytes[i] != quote {
                    i += 1;
                }
                let v = src[vstart..i].to_string();
                if i < len {
                    i += 1;
                }
                v
            } else {
                let vstart = i;
                while i < len && !bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                src[vstart..i].to_string()
            }
        } else {
            String::new()
        };
        if !name.is_empty() {
            attrs.push((name, value));
        }
    }
    attrs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_inline_span_and_kbd_tags() {
        match parse_inline_html_tag(r#"<span class="badge" style="color: #e05a6d;">"#) {
            InlineHtmlToken::Open {
                tag,
                attrs,
                self_closing,
            } => {
                assert_eq!(tag, "span");
                assert!(!self_closing);
                assert_eq!(attrs[0], ("class".into(), "badge".into()));
                assert_eq!(attrs[1], ("style".into(), "color: #e05a6d;".into()));
            }
            other => panic!("unexpected token: {other:?}"),
        }
    }
}
