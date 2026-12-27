use std::collections::{HashMap, HashSet};
use std::ops::Range;

use knap_i18n::Locale;
use knap_ofm::{
    BaseColumnSpec, BaseGroupData, BaseRowData, BaseViewData, BaseViewType, PropertyValue,
};
use yaml_rust2::{Yaml, YamlLoader};

use crate::index::{VaultEntry, VaultIndex};

#[derive(Debug, Clone)]
enum FilterNode {
    Expr(String),
    And(Vec<FilterNode>),
    Or(Vec<FilterNode>),
    Not(Box<FilterNode>),
}

#[derive(Debug, Clone)]
struct SortSpec {
    property: String,
    desc: bool,
}

#[derive(Debug, Clone)]
struct GroupBySpec {
    property: String,
    desc: bool,
}

#[derive(Debug, Clone)]
struct ViewConfig {
    view_type: BaseViewType,
    name: Option<String>,
    filters: Option<FilterNode>,
    order: Vec<String>,
    sort: Vec<SortSpec>,
    group_by: Option<GroupBySpec>,
    limit: Option<usize>,
    summaries: HashMap<String, String>,
}

#[derive(Debug, Clone)]
struct BaseConfig {
    filters: Option<FilterNode>,
    formulas: HashMap<String, String>,
    display_names: HashMap<String, String>,
    views: Vec<ViewConfig>,
}

/// Evaluate an Obsidian Bases YAML specification (`.base` file or fenced ` ```base ` block)
/// against a `VaultIndex`. When `selected_view` is `Some(name)`, renders that matching view;
/// when `all_views` is `true` (standalone `.base` open), renders every defined view.
pub fn evaluate_base_yaml(
    yaml_src: &str,
    vault: &VaultIndex,
    selected_view: Option<&str>,
    all_views: bool,
    span: Range<usize>,
) -> Vec<BaseViewData> {
    evaluate_base_yaml_with_locale(
        yaml_src,
        vault,
        selected_view,
        all_views,
        span,
        Locale::default(),
    )
}

pub fn evaluate_base_yaml_with_locale(
    yaml_src: &str,
    vault: &VaultIndex,
    selected_view: Option<&str>,
    all_views: bool,
    span: Range<usize>,
    locale: Locale,
) -> Vec<BaseViewData> {
    let config = match parse_base_yaml(yaml_src, locale) {
        Ok(c) => c,
        Err(err) => {
            return vec![BaseViewData {
                view_name: selected_view.unwrap_or(locale.base()).to_string(),
                view_type: BaseViewType::Table,
                columns: Vec::new(),
                groups: Vec::new(),
                summaries: Vec::new(),
                total_rows: 0,
                error: Some(err),
                span,
            }];
        }
    };

    let target_views: Vec<&ViewConfig> = if let Some(want) = selected_view {
        let want_lower = want.trim().to_lowercase();
        let matched: Vec<&ViewConfig> = config
            .views
            .iter()
            // Keep links to unnamed views stable across UI languages.
            .filter(|v| {
                v.name
                    .as_deref()
                    .unwrap_or(v.view_type.label(Locale::En))
                    .to_lowercase()
                    == want_lower
            })
            .collect();
        if matched.is_empty() {
            config.views.iter().take(1).collect()
        } else {
            matched
        }
    } else if all_views {
        config.views.iter().collect()
    } else {
        config.views.iter().take(1).collect()
    };

    target_views
        .into_iter()
        .map(|view| eval_single_view(&config, view, vault, span.clone(), locale))
        .collect()
}

fn parse_base_yaml(src: &str, locale: Locale) -> Result<BaseConfig, String> {
    let docs = YamlLoader::load_from_str(src).map_err(|e| locale.field(locale.parse_base(), e))?;
    let Some(root) = docs.first() else {
        return Err(locale.empty_base().to_string());
    };
    let Some(map) = root.as_hash() else {
        return Err(locale.invalid_base_root().to_string());
    };

    let filters = map
        .get(&Yaml::String("filters".to_string()))
        .and_then(parse_filter_node);

    let mut formulas = HashMap::new();
    if let Some(fmap) = map
        .get(&Yaml::String("formulas".to_string()))
        .and_then(Yaml::as_hash)
    {
        for (k, v) in fmap {
            if let (Some(ks), Some(vs)) = (k.as_str(), v.as_str()) {
                formulas.insert(ks.to_string(), vs.to_string());
            }
        }
    }

    let mut display_names = HashMap::new();
    if let Some(pmap) = map
        .get(&Yaml::String("properties".to_string()))
        .and_then(Yaml::as_hash)
    {
        for (k, v) in pmap {
            if let Some(ks) = k.as_str() {
                if let Some(dn) = v
                    .as_hash()
                    .and_then(|h| h.get(&Yaml::String("displayName".to_string())))
                    .and_then(Yaml::as_str)
                {
                    display_names.insert(ks.to_string(), dn.to_string());
                }
            }
        }
    }

    let mut views = Vec::new();
    if let Some(vlist) = map
        .get(&Yaml::String("views".to_string()))
        .and_then(Yaml::as_vec)
    {
        for item in vlist {
            if let Some(vh) = item.as_hash() {
                let vtype_str = vh
                    .get(&Yaml::String("type".to_string()))
                    .and_then(Yaml::as_str)
                    .unwrap_or("table");
                let view_type = match vtype_str.to_ascii_lowercase().as_str() {
                    "cards" | "card" | "gallery" => BaseViewType::Cards,
                    "list" => BaseViewType::List,
                    "kanban" | "board" => BaseViewType::Kanban,
                    _ => BaseViewType::Table,
                };
                let name = vh
                    .get(&Yaml::String("name".to_string()))
                    .and_then(Yaml::as_str)
                    .map(str::to_string);

                let vfilters = vh
                    .get(&Yaml::String("filters".to_string()))
                    .and_then(parse_filter_node);

                let order: Vec<String> = vh
                    .get(&Yaml::String("order".to_string()))
                    .and_then(Yaml::as_vec)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Yaml::as_str)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();

                let mut sort = Vec::new();
                if let Some(sarr) = vh
                    .get(&Yaml::String("sort".to_string()))
                    .and_then(Yaml::as_vec)
                {
                    for sitem in sarr {
                        if let Some(sh) = sitem.as_hash() {
                            if let Some(prop) = sh
                                .get(&Yaml::String("property".to_string()))
                                .or_else(|| sh.get(&Yaml::String("column".to_string())))
                                .and_then(Yaml::as_str)
                            {
                                let dir = sh
                                    .get(&Yaml::String("direction".to_string()))
                                    .and_then(Yaml::as_str)
                                    .unwrap_or("ASC");
                                sort.push(SortSpec {
                                    property: prop.to_string(),
                                    desc: dir.eq_ignore_ascii_case("DESC"),
                                });
                            }
                        } else if let Some(prop) = sitem.as_str() {
                            sort.push(SortSpec {
                                property: prop.to_string(),
                                desc: false,
                            });
                        }
                    }
                }

                let group_by = vh.get(&Yaml::String("groupBy".to_string())).and_then(|gb| {
                    if let Some(gh) = gb.as_hash() {
                        let prop = gh
                            .get(&Yaml::String("property".to_string()))
                            .and_then(Yaml::as_str)?;
                        let dir = gh
                            .get(&Yaml::String("direction".to_string()))
                            .and_then(Yaml::as_str)
                            .unwrap_or("ASC");
                        Some(GroupBySpec {
                            property: prop.to_string(),
                            desc: dir.eq_ignore_ascii_case("DESC"),
                        })
                    } else {
                        gb.as_str().map(|p| GroupBySpec {
                            property: p.to_string(),
                            desc: false,
                        })
                    }
                });

                let limit = vh
                    .get(&Yaml::String("limit".to_string()))
                    .and_then(Yaml::as_i64)
                    .and_then(|n| usize::try_from(n).ok());

                let mut summaries = HashMap::new();
                if let Some(smap) = vh
                    .get(&Yaml::String("summaries".to_string()))
                    .and_then(Yaml::as_hash)
                {
                    for (k, v) in smap {
                        if let (Some(ks), Some(vs)) = (k.as_str(), v.as_str()) {
                            summaries.insert(ks.to_string(), vs.to_string());
                        }
                    }
                }

                views.push(ViewConfig {
                    view_type,
                    name,
                    filters: vfilters,
                    order,
                    sort,
                    group_by,
                    limit,
                    summaries,
                });
            }
        }
    }

    if views.is_empty() {
        views.push(ViewConfig {
            view_type: BaseViewType::Table,
            name: None,
            filters: None,
            order: vec!["file.name".to_string(), "file.folder".to_string()],
            sort: Vec::new(),
            group_by: None,
            limit: None,
            summaries: HashMap::new(),
        });
    }

    Ok(BaseConfig {
        filters,
        formulas,
        display_names,
        views,
    })
}

fn parse_filter_node(y: &Yaml) -> Option<FilterNode> {
    if let Some(s) = y.as_str() {
        return Some(FilterNode::Expr(s.to_string()));
    }
    if let Some(arr) = y.as_vec() {
        let children: Vec<FilterNode> = arr.iter().filter_map(parse_filter_node).collect();
        return if children.is_empty() {
            None
        } else {
            Some(FilterNode::And(children))
        };
    }
    if let Some(h) = y.as_hash() {
        if let Some(and_v) = h.get(&Yaml::String("and".to_string())) {
            let children = and_v
                .as_vec()
                .map(|a| a.iter().filter_map(parse_filter_node).collect())
                .unwrap_or_default();
            return Some(FilterNode::And(children));
        }
        if let Some(or_v) = h.get(&Yaml::String("or".to_string())) {
            let children = or_v
                .as_vec()
                .map(|a| a.iter().filter_map(parse_filter_node).collect())
                .unwrap_or_default();
            return Some(FilterNode::Or(children));
        }
        if let Some(not_v) = h.get(&Yaml::String("not".to_string())) {
            if let Some(inner) = parse_filter_node(not_v) {
                return Some(FilterNode::Not(Box::new(inner)));
            }
        }
    }
    None
}

fn eval_single_view(
    config: &BaseConfig,
    view: &ViewConfig,
    vault: &VaultIndex,
    span: Range<usize>,
    locale: Locale,
) -> BaseViewData {
    // 1. Collect matching markdown notes + compute formulas per note
    struct EvaluatedEntry<'a> {
        entry: &'a VaultEntry,
        formulas: HashMap<String, Value>,
    }

    let mut matched: Vec<EvaluatedEntry<'_>> = Vec::new();
    for entry in vault.markdown_entries() {
        let mut fvals = HashMap::new();
        for (fname, fexpr) in &config.formulas {
            let v = eval_expression(fexpr, entry, &fvals);
            fvals.insert(fname.clone(), v);
        }
        // Second pass allows formula A to reference formula B regardless of map order
        if config.formulas.len() > 1 {
            let snapshot = fvals.clone();
            for (fname, fexpr) in &config.formulas {
                let v = eval_expression(fexpr, entry, &snapshot);
                fvals.insert(fname.clone(), v);
            }
        }

        let pass_global = config
            .filters
            .as_ref()
            .is_none_or(|f| eval_filter(f, entry, &fvals));
        if !pass_global {
            continue;
        }
        let pass_view = view
            .filters
            .as_ref()
            .is_none_or(|f| eval_filter(f, entry, &fvals));
        if !pass_view {
            continue;
        }
        matched.push(EvaluatedEntry {
            entry,
            formulas: fvals,
        });
    }

    // 2. Sort rows
    if !view.sort.is_empty() {
        matched.sort_by(|a, b| {
            for s in &view.sort {
                let va = resolve_property(&s.property, a.entry, &a.formulas);
                let vb = resolve_property(&s.property, b.entry, &b.formulas);
                let ord = compare_values(&va, &vb);
                if ord != std::cmp::Ordering::Equal {
                    return if s.desc { ord.reverse() } else { ord };
                }
            }
            a.entry.rel_path.cmp(&b.entry.rel_path)
        });
    } else {
        matched.sort_by(|a, b| a.entry.rel_path.cmp(&b.entry.rel_path));
    }

    if let Some(lim) = view.limit {
        matched.truncate(lim);
    }

    // 3. Determine columns
    let col_keys: Vec<String> = if !view.order.is_empty() {
        view.order.clone()
    } else {
        let mut cols = vec!["file.name".to_string()];
        let mut seen = HashSet::new();
        for m in &matched {
            let mut keys: Vec<&String> = m.entry.properties.keys().collect();
            keys.sort();
            for k in keys {
                if !matches!(k.as_str(), "cssclasses" | "aliases" | "title")
                    && seen.insert(k.clone())
                {
                    cols.push(k.clone());
                }
            }
        }
        cols.truncate(6);
        cols
    };

    let columns: Vec<BaseColumnSpec> = col_keys
        .iter()
        .map(|k| {
            let display = config
                .display_names
                .get(k)
                .cloned()
                .unwrap_or_else(|| default_display_name(k, locale));
            BaseColumnSpec {
                key: k.clone(),
                display_name: display,
            }
        })
        .collect();

    // 4. Compute column summaries over matched entries
    let summaries: Vec<Option<String>> = col_keys
        .iter()
        .map(|col| {
            let spec = view.summaries.get(col)?;
            let vals: Vec<Value> = matched
                .iter()
                .map(|m| resolve_property(col, m.entry, &m.formulas))
                .collect();
            compute_summary(spec, &vals, locale)
        })
        .collect();

    let total_rows = matched.len();

    // 5. Group rows (or keep single ungrouped group)
    let groups: Vec<BaseGroupData> = if let Some(ref gb) = view.group_by {
        let mut by_key: HashMap<String, Vec<&EvaluatedEntry<'_>>> = HashMap::new();
        for m in &matched {
            // Group and sort on the original value, including the empty string.
            let label = resolve_property(&gb.property, m.entry, &m.formulas).to_display_string();
            by_key.entry(label).or_default().push(m);
        }
        let mut keys: Vec<String> = by_key.keys().cloned().collect();
        keys.sort();
        if gb.desc {
            keys.reverse();
        }
        keys.into_iter()
            .map(|k| {
                let rows = by_key
                    .remove(&k)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|m| make_row(m.entry, &m.formulas, &col_keys))
                    .collect();
                BaseGroupData {
                    group_label: Some(if k.is_empty() {
                        locale.empty_group().to_string()
                    } else {
                        k
                    }),
                    rows,
                }
            })
            .collect()
    } else {
        let rows = matched
            .iter()
            .map(|m| make_row(m.entry, &m.formulas, &col_keys))
            .collect();
        vec![BaseGroupData {
            group_label: None,
            rows,
        }]
    };

    BaseViewData {
        view_name: view
            .name
            .as_deref()
            .unwrap_or(view.view_type.label(locale))
            .to_string(),
        view_type: view.view_type,
        columns,
        groups,
        summaries,
        total_rows,
        error: None,
        span,
    }
}

fn make_row(
    entry: &VaultEntry,
    formulas: &HashMap<String, Value>,
    col_keys: &[String],
) -> BaseRowData {
    let cells = col_keys
        .iter()
        .map(|col| resolve_property(col, entry, formulas).to_display_string())
        .collect();
    BaseRowData {
        note_path: entry.rel_path.clone(),
        note_title: entry.title.clone(),
        cells,
        tags: entry.tags.clone(),
    }
}

fn default_display_name(key: &str, locale: Locale) -> String {
    match key {
        "file.name" | "file.basename" => locale.file().to_string(),
        "file.folder" => locale.folder().to_string(),
        "file.path" => locale.path().to_string(),
        "file.tags" => locale.tags().to_string(),
        "file.size" => locale.size().to_string(),
        "file.mtime" => locale.modified().to_string(),
        other => other
            .strip_prefix("formula.")
            .or_else(|| other.strip_prefix("note."))
            .unwrap_or(other)
            .to_string(),
    }
}

fn compute_summary(kind: &str, vals: &[Value], locale: Locale) -> Option<String> {
    let nums: Vec<f64> = vals.iter().filter_map(Value::as_number).collect();
    match kind.to_ascii_lowercase().as_str() {
        "sum" => {
            let s: f64 = nums.iter().sum();
            Some(locale.field(locale.sum(), format_number(s)))
        }
        "average" | "avg" => {
            if nums.is_empty() {
                Some(locale.field(locale.average(), "—"))
            } else {
                let a = nums.iter().sum::<f64>() / nums.len() as f64;
                Some(locale.field(locale.average(), format_args!("{a:.1}")))
            }
        }
        "min" => nums
            .iter()
            .copied()
            .reduce(f64::min)
            .map(|m| locale.field(locale.min(), format_number(m))),
        "max" => nums
            .iter()
            .copied()
            .reduce(f64::max)
            .map(|m| locale.field(locale.max(), format_number(m))),
        "count" => Some(locale.field(locale.count(), vals.len())),
        "filled" => {
            let n = vals.iter().filter(|v| !v.is_empty()).count();
            Some(locale.field(locale.filled(), n))
        }
        "empty" => {
            let n = vals.iter().filter(|v| v.is_empty()).count();
            Some(locale.field(locale.empty(), n))
        }
        "unique" => {
            let set: HashSet<String> = vals
                .iter()
                .filter(|v| !v.is_empty())
                .map(Value::to_display_string)
                .collect();
            Some(locale.field(locale.unique(), set.len()))
        }
        "checked" => {
            let n = vals
                .iter()
                .filter(|v| matches!(v, Value::Bool(true)))
                .count();
            Some(locale.field(locale.checked(), n))
        }
        "unchecked" => {
            let n = vals
                .iter()
                .filter(|v| matches!(v, Value::Bool(false)))
                .count();
            Some(locale.field(locale.unchecked(), n))
        }
        _ => None,
    }
}

fn eval_filter(node: &FilterNode, entry: &VaultEntry, formulas: &HashMap<String, Value>) -> bool {
    match node {
        FilterNode::Expr(s) => eval_expression(s, entry, formulas).is_truthy(),
        FilterNode::And(items) => items.iter().all(|c| eval_filter(c, entry, formulas)),
        FilterNode::Or(items) => items.iter().any(|c| eval_filter(c, entry, formulas)),
        FilterNode::Not(inner) => !eval_filter(inner, entry, formulas),
    }
}

// ============================================================================
// Pure-Rust Obsidian Bases Expression Engine (Tokenizer + Parser + Evaluator)
// ============================================================================

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Value>),
    /// Virtual `file` namespace object for `file.hasTag(...)`, `file.inFolder(...)`, etc.
    FileObj,
}

impl Value {
    fn from_prop(p: &PropertyValue) -> Self {
        match p {
            PropertyValue::Text(s) => Value::Text(s.clone()),
            PropertyValue::Number(n) => Value::Number(*n),
            PropertyValue::Bool(b) => Value::Bool(*b),
            PropertyValue::List(items) => {
                Value::List(items.iter().map(|s| Value::Text(s.clone())).collect())
            }
            PropertyValue::Null => Value::Null,
        }
    }

    fn is_truthy(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Number(n) => *n != 0.0 && !n.is_nan(),
            Value::Text(s) => !s.is_empty(),
            Value::List(v) => !v.is_empty(),
            Value::FileObj => true,
        }
    }

    fn is_empty(&self) -> bool {
        match self {
            Value::Null => true,
            Value::Text(s) => s.trim().is_empty(),
            Value::List(v) => v.is_empty(),
            _ => false,
        }
    }

    fn as_number(&self) -> Option<f64> {
        match self {
            Value::Number(n) => Some(*n),
            Value::Text(s) => s.trim().parse::<f64>().ok(),
            Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }

    fn to_display_string(&self) -> String {
        match self {
            Value::Null => String::new(),
            Value::Bool(true) => "true".to_string(),
            Value::Bool(false) => "false".to_string(),
            Value::Number(n) => format_number(*n),
            Value::Text(s) => s.clone(),
            Value::List(items) => items
                .iter()
                .map(Value::to_display_string)
                .collect::<Vec<_>>()
                .join(", "),
            Value::FileObj => "[file]".to_string(),
        }
    }
}

fn format_number(n: f64) -> String {
    if (n - n.round()).abs() < 1e-9 && n.abs() < 1e15 {
        format!("{}", n.round() as i64)
    } else {
        let s = format!("{n:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

fn compare_values(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (a.as_number(), b.as_number()) {
        (Some(na), Some(nb)) => na.partial_cmp(&nb).unwrap_or(std::cmp::Ordering::Equal),
        _ => a
            .to_display_string()
            .to_lowercase()
            .cmp(&b.to_display_string().to_lowercase()),
    }
}

fn resolve_property(key: &str, entry: &VaultEntry, formulas: &HashMap<String, Value>) -> Value {
    if let Some(fname) = key.strip_prefix("formula.") {
        return formulas.get(fname).cloned().unwrap_or(Value::Null);
    }
    if let Some(fprop) = key.strip_prefix("file.") {
        return resolve_file_member(fprop, entry);
    }
    let prop_key = key.strip_prefix("note.").unwrap_or(key);
    if let Some(val) = entry.properties.get(prop_key) {
        return Value::from_prop(val);
    }
    // Case-insensitive fallback on frontmatter property names
    let lower = prop_key.to_lowercase();
    for (k, v) in &entry.properties {
        if k.to_lowercase() == lower {
            return Value::from_prop(v);
        }
    }
    Value::Null
}

fn resolve_file_member(member: &str, entry: &VaultEntry) -> Value {
    match member {
        "name" => Value::Text(entry.file_name.clone()),
        "basename" => Value::Text(entry.basename.clone()),
        "path" => Value::Text(entry.rel_path.clone()),
        "folder" => Value::Text(entry.folder.clone()),
        "ext" => Value::Text(entry.ext.clone()),
        "size" => Value::Number(entry.file_size as f64),
        "mtime" | "ctime" => Value::Number(entry.mtime_secs as f64),
        "tags" => Value::List(
            entry
                .tags
                .iter()
                .map(|t| Value::Text(format!("#{t}")))
                .collect(),
        ),
        "links" => Value::List(entry.links.iter().map(|l| Value::Text(l.clone())).collect()),
        "title" => Value::Text(entry.title.clone()),
        _ => Value::Null,
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Ident(String),
    Str(String),
    Num(f64),
    LParen,
    RParen,
    LBracket,
    RBracket,
    Dot,
    Comma,
    Question,
    Colon,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Bang,
    EqEq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    AndAnd,
    OrOr,
}

fn tokenize(src: &str) -> Vec<Tok> {
    let mut out = Vec::new();
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0;

    while i < len {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        match b {
            b'(' => {
                out.push(Tok::LParen);
                i += 1;
            }
            b')' => {
                out.push(Tok::RParen);
                i += 1;
            }
            b'[' => {
                out.push(Tok::LBracket);
                i += 1;
            }
            b']' => {
                out.push(Tok::RBracket);
                i += 1;
            }
            b'.' => {
                out.push(Tok::Dot);
                i += 1;
            }
            b',' => {
                out.push(Tok::Comma);
                i += 1;
            }
            b'?' => {
                out.push(Tok::Question);
                i += 1;
            }
            b':' => {
                out.push(Tok::Colon);
                i += 1;
            }
            b'+' => {
                out.push(Tok::Plus);
                i += 1;
            }
            b'-' => {
                out.push(Tok::Minus);
                i += 1;
            }
            b'*' => {
                out.push(Tok::Star);
                i += 1;
            }
            b'/' => {
                out.push(Tok::Slash);
                i += 1;
            }
            b'%' => {
                out.push(Tok::Percent);
                i += 1;
            }
            b'!' => {
                if i + 1 < len && bytes[i + 1] == b'=' {
                    out.push(Tok::NotEq);
                    i += 2;
                } else {
                    out.push(Tok::Bang);
                    i += 1;
                }
            }
            b'=' => {
                if i + 1 < len && bytes[i + 1] == b'=' {
                    out.push(Tok::EqEq);
                    i += 2;
                } else {
                    out.push(Tok::EqEq);
                    i += 1;
                }
            }
            b'<' => {
                if i + 1 < len && bytes[i + 1] == b'=' {
                    out.push(Tok::LtEq);
                    i += 2;
                } else {
                    out.push(Tok::Lt);
                    i += 1;
                }
            }
            b'>' => {
                if i + 1 < len && bytes[i + 1] == b'=' {
                    out.push(Tok::GtEq);
                    i += 2;
                } else {
                    out.push(Tok::Gt);
                    i += 1;
                }
            }
            b'&' if i + 1 < len && bytes[i + 1] == b'&' => {
                out.push(Tok::AndAnd);
                i += 2;
            }
            b'|' if i + 1 < len && bytes[i + 1] == b'|' => {
                out.push(Tok::OrOr);
                i += 2;
            }
            b'"' | b'\'' => {
                let quote = b;
                i += 1;
                let mut s = String::new();
                while i < len {
                    if bytes[i] == b'\\' && i + 1 < len {
                        i += 1;
                        match bytes[i] {
                            b'n' => s.push('\n'),
                            b't' => s.push('\t'),
                            other => s.push(other as char),
                        }
                        i += 1;
                    } else if bytes[i] == quote {
                        i += 1;
                        break;
                    } else {
                        let ch = src[i..].chars().next().unwrap();
                        s.push(ch);
                        i += ch.len_utf8();
                    }
                }
                out.push(Tok::Str(s));
            }
            b'0'..=b'9' => {
                let start = i;
                while i < len && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                    i += 1;
                }
                let n = src[start..i].parse::<f64>().unwrap_or(0.0);
                out.push(Tok::Num(n));
            }
            _ => {
                let start = i;
                while i < len {
                    let ch = src[i..].chars().next().unwrap();
                    if ch.is_alphanumeric() || ch == '_' || ch == '-' {
                        // Avoid swallowing `-` when it's a binary minus next to spaces
                        if ch == '-' && i > start {
                            // Keep hyphenated YAML identifiers like `due-date` only if followed by alpha
                            let next_is_alpha = src[i + 1..]
                                .chars()
                                .next()
                                .is_some_and(|c| c.is_alphabetic());
                            if !next_is_alpha {
                                break;
                            }
                        }
                        i += ch.len_utf8();
                    } else {
                        break;
                    }
                }
                if i == start {
                    i += src[i..].chars().next().map_or(1, char::len_utf8);
                } else {
                    out.push(Tok::Ident(src[start..i].to_string()));
                }
            }
        }
    }
    out
}

struct ExprEval<'a> {
    toks: Vec<Tok>,
    pos: usize,
    entry: &'a VaultEntry,
    formulas: &'a HashMap<String, Value>,
}

fn eval_expression(src: &str, entry: &VaultEntry, formulas: &HashMap<String, Value>) -> Value {
    let toks = tokenize(src);
    if toks.is_empty() {
        return Value::Null;
    }
    let mut ev = ExprEval {
        toks,
        pos: 0,
        entry,
        formulas,
    };
    ev.parse_ternary()
}

impl<'a> ExprEval<'a> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn parse_ternary(&mut self) -> Value {
        let cond = self.parse_or();
        if matches!(self.peek(), Some(Tok::Question)) {
            self.next();
            let t_val = self.parse_ternary();
            let f_val = if matches!(self.peek(), Some(Tok::Colon)) {
                self.next();
                self.parse_ternary()
            } else {
                Value::Null
            };
            if cond.is_truthy() { t_val } else { f_val }
        } else {
            cond
        }
    }

    fn parse_or(&mut self) -> Value {
        let mut left = self.parse_and();
        while matches!(self.peek(), Some(Tok::OrOr)) {
            self.next();
            let right = self.parse_and();
            left = Value::Bool(left.is_truthy() || right.is_truthy());
        }
        left
    }

    fn parse_and(&mut self) -> Value {
        let mut left = self.parse_equality();
        while matches!(self.peek(), Some(Tok::AndAnd)) {
            self.next();
            let right = self.parse_equality();
            left = Value::Bool(left.is_truthy() && right.is_truthy());
        }
        left
    }

    fn parse_equality(&mut self) -> Value {
        let mut left = self.parse_comparison();
        while let Some(op @ (Tok::EqEq | Tok::NotEq)) = self.peek().cloned() {
            self.next();
            let right = self.parse_comparison();
            let eq = values_equal(&left, &right);
            left = Value::Bool(if op == Tok::EqEq { eq } else { !eq });
        }
        left
    }

    fn parse_comparison(&mut self) -> Value {
        let mut left = self.parse_add();
        while let Some(op @ (Tok::Lt | Tok::LtEq | Tok::Gt | Tok::GtEq)) = self.peek().cloned() {
            self.next();
            let right = self.parse_add();
            let ord = compare_values(&left, &right);
            let res = match op {
                Tok::Lt => ord == std::cmp::Ordering::Less,
                Tok::LtEq => ord != std::cmp::Ordering::Greater,
                Tok::Gt => ord == std::cmp::Ordering::Greater,
                Tok::GtEq => ord != std::cmp::Ordering::Less,
                _ => false,
            };
            left = Value::Bool(res);
        }
        left
    }

    fn parse_add(&mut self) -> Value {
        let mut left = self.parse_mul();
        while let Some(op @ (Tok::Plus | Tok::Minus)) = self.peek().cloned() {
            self.next();
            let right = self.parse_mul();
            left = match op {
                Tok::Plus => match (&left, &right) {
                    (Value::Number(a), Value::Number(b)) => Value::Number(a + b),
                    (Value::Text(_), _) | (_, Value::Text(_)) => Value::Text(format!(
                        "{}{}",
                        left.to_display_string(),
                        right.to_display_string()
                    )),
                    _ => Value::Number(
                        left.as_number().unwrap_or(0.0) + right.as_number().unwrap_or(0.0),
                    ),
                },
                Tok::Minus => Value::Number(
                    left.as_number().unwrap_or(0.0) - right.as_number().unwrap_or(0.0),
                ),
                _ => left,
            };
        }
        left
    }

    fn parse_mul(&mut self) -> Value {
        let mut left = self.parse_unary();
        while let Some(op @ (Tok::Star | Tok::Slash | Tok::Percent)) = self.peek().cloned() {
            self.next();
            let right = self.parse_unary();
            let a = left.as_number().unwrap_or(0.0);
            let b = right.as_number().unwrap_or(0.0);
            left = Value::Number(match op {
                Tok::Star => a * b,
                Tok::Slash => {
                    if b.abs() < 1e-12 {
                        0.0
                    } else {
                        a / b
                    }
                }
                Tok::Percent => {
                    if b.abs() < 1e-12 {
                        0.0
                    } else {
                        a % b
                    }
                }
                _ => a,
            });
        }
        left
    }

    fn parse_unary(&mut self) -> Value {
        if matches!(self.peek(), Some(Tok::Bang)) {
            self.next();
            return Value::Bool(!self.parse_unary().is_truthy());
        }
        if matches!(self.peek(), Some(Tok::Minus)) {
            self.next();
            return Value::Number(-self.parse_unary().as_number().unwrap_or(0.0));
        }
        self.parse_postfix()
    }

    fn parse_postfix(&mut self) -> Value {
        let mut cur = self.parse_primary();
        while matches!(self.peek(), Some(Tok::Dot)) {
            self.next();
            let Some(Tok::Ident(member)) = self.next() else {
                break;
            };
            if matches!(self.peek(), Some(Tok::LParen)) {
                let args = self.parse_arg_list();
                cur = self.call_method(cur, &member, args);
            } else {
                cur = self.access_member(cur, &member);
            }
        }
        cur
    }

    fn parse_primary(&mut self) -> Value {
        match self.next() {
            Some(Tok::Num(n)) => Value::Number(n),
            Some(Tok::Str(s)) => Value::Text(s),
            Some(Tok::LParen) => {
                let v = self.parse_ternary();
                if matches!(self.peek(), Some(Tok::RParen)) {
                    self.next();
                }
                v
            }
            Some(Tok::LBracket) => {
                let mut items = Vec::new();
                while !matches!(self.peek(), Some(Tok::RBracket) | None) {
                    items.push(self.parse_ternary());
                    if matches!(self.peek(), Some(Tok::Comma)) {
                        self.next();
                    } else {
                        break;
                    }
                }
                if matches!(self.peek(), Some(Tok::RBracket)) {
                    self.next();
                }
                Value::List(items)
            }
            Some(Tok::Ident(id)) => {
                if matches!(self.peek(), Some(Tok::LParen)) {
                    let args = self.parse_arg_list();
                    return self.call_function(&id, args);
                }
                match id.as_str() {
                    "true" => Value::Bool(true),
                    "false" => Value::Bool(false),
                    "null" => Value::Null,
                    "file" => Value::FileObj,
                    "formula" => {
                        if matches!(self.peek(), Some(Tok::Dot)) {
                            self.next();
                            if let Some(Tok::Ident(fname)) = self.next() {
                                return self.formulas.get(&fname).cloned().unwrap_or(Value::Null);
                            }
                        }
                        Value::Null
                    }
                    "note" => {
                        if matches!(self.peek(), Some(Tok::Dot)) {
                            self.next();
                            if let Some(Tok::Ident(pname)) = self.next() {
                                return resolve_property(&pname, self.entry, self.formulas);
                            }
                        }
                        Value::Null
                    }
                    other => resolve_property(other, self.entry, self.formulas),
                }
            }
            _ => Value::Null,
        }
    }

    fn parse_arg_list(&mut self) -> Vec<Value> {
        let mut args = Vec::new();
        if !matches!(self.peek(), Some(Tok::LParen)) {
            return args;
        }
        self.next(); // consume '('
        while !matches!(self.peek(), Some(Tok::RParen) | None) {
            args.push(self.parse_ternary());
            if matches!(self.peek(), Some(Tok::Comma)) {
                self.next();
            } else {
                break;
            }
        }
        if matches!(self.peek(), Some(Tok::RParen)) {
            self.next();
        }
        args
    }

    fn access_member(&self, recv: Value, member: &str) -> Value {
        match recv {
            Value::FileObj => resolve_file_member(member, self.entry),
            Value::Text(s) => match member {
                "length" => Value::Number(s.chars().count() as f64),
                _ => Value::Null,
            },
            Value::List(items) => match member {
                "length" => Value::Number(items.len() as f64),
                _ => Value::Null,
            },
            _ => Value::Null,
        }
    }

    fn call_method(&self, recv: Value, method: &str, args: Vec<Value>) -> Value {
        match recv {
            Value::FileObj => match method {
                "hasTag" => {
                    let want = args
                        .first()
                        .map(Value::to_display_string)
                        .unwrap_or_default();
                    let want = want.trim_start_matches('#').to_lowercase();
                    let ok = self.entry.tags.iter().any(|t| {
                        let tl = t.to_lowercase();
                        tl == want || tl.starts_with(&format!("{want}/"))
                    });
                    Value::Bool(ok)
                }
                "inFolder" => {
                    let want = args
                        .first()
                        .map(Value::to_display_string)
                        .unwrap_or_default()
                        .trim_matches('/')
                        .to_lowercase();
                    let fl = self.entry.folder.to_lowercase();
                    let ok = if want.is_empty() {
                        true
                    } else {
                        fl == want || fl.starts_with(&format!("{want}/"))
                    };
                    Value::Bool(ok)
                }
                "hasLink" => {
                    let want = args
                        .first()
                        .map(Value::to_display_string)
                        .unwrap_or_default()
                        .to_lowercase();
                    let ok = self.entry.links.iter().any(|l| {
                        l.to_lowercase() == want || l.to_lowercase().ends_with(&format!("/{want}"))
                    });
                    Value::Bool(ok)
                }
                _ => Value::Null,
            },
            Value::Text(s) => match method {
                "contains" => {
                    let needle = args
                        .first()
                        .map(Value::to_display_string)
                        .unwrap_or_default();
                    Value::Bool(s.to_lowercase().contains(&needle.to_lowercase()))
                }
                "startsWith" => {
                    let p = args
                        .first()
                        .map(Value::to_display_string)
                        .unwrap_or_default();
                    Value::Bool(s.to_lowercase().starts_with(&p.to_lowercase()))
                }
                "endsWith" => {
                    let p = args
                        .first()
                        .map(Value::to_display_string)
                        .unwrap_or_default();
                    Value::Bool(s.to_lowercase().ends_with(&p.to_lowercase()))
                }
                "lower" => Value::Text(s.to_lowercase()),
                "upper" => Value::Text(s.to_uppercase()),
                "isEmpty" => Value::Bool(s.trim().is_empty()),
                _ => Value::Null,
            },
            Value::List(items) => match method {
                "contains" => {
                    let want = args.first().cloned().unwrap_or(Value::Null);
                    Value::Bool(items.iter().any(|x| values_equal(x, &want)))
                }
                "containsAny" => Value::Bool(
                    args.iter()
                        .any(|a| items.iter().any(|x| values_equal(x, a))),
                ),
                "isEmpty" => Value::Bool(items.is_empty()),
                "join" => {
                    let sep = args
                        .first()
                        .map(Value::to_display_string)
                        .unwrap_or_else(|| ", ".to_string());
                    Value::Text(
                        items
                            .iter()
                            .map(Value::to_display_string)
                            .collect::<Vec<_>>()
                            .join(&sep),
                    )
                }
                _ => Value::Null,
            },
            Value::Number(n) => match method {
                "round" => {
                    let d = args.first().and_then(Value::as_number).unwrap_or(0.0) as i32;
                    let factor = 10_f64.powi(d.clamp(0, 6));
                    Value::Number((n * factor).round() / factor)
                }
                _ => Value::Null,
            },
            Value::Null => match method {
                "isEmpty" => Value::Bool(true),
                "contains" => Value::Bool(false),
                _ => Value::Null,
            },
            _ => Value::Null,
        }
    }

    fn call_function(&self, name: &str, args: Vec<Value>) -> Value {
        match name {
            "if" => {
                if args.first().is_some_and(Value::is_truthy) {
                    args.get(1).cloned().unwrap_or(Value::Null)
                } else {
                    args.get(2).cloned().unwrap_or(Value::Null)
                }
            }
            "min" => args
                .iter()
                .filter_map(Value::as_number)
                .reduce(f64::min)
                .map_or(Value::Null, Value::Number),
            "max" => args
                .iter()
                .filter_map(Value::as_number)
                .reduce(f64::max)
                .map_or(Value::Null, Value::Number),
            "round" => {
                let n = args.first().and_then(Value::as_number).unwrap_or(0.0);
                let d = args.get(1).and_then(Value::as_number).unwrap_or(0.0) as i32;
                let factor = 10_f64.powi(d.clamp(0, 6));
                Value::Number((n * factor).round() / factor)
            }
            "number" => args
                .first()
                .and_then(Value::as_number)
                .map_or(Value::Null, Value::Number),
            "toString" => Value::Text(
                args.first()
                    .map(Value::to_display_string)
                    .unwrap_or_default(),
            ),
            "empty" => Value::Bool(args.first().is_none_or(Value::is_empty)),
            "list" => Value::List(args),
            _ => Value::Null,
        }
    }
}

fn values_equal(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Number(x), Value::Number(y)) => (x - y).abs() < 1e-9,
        (Value::Text(x), Value::Text(y)) => x.eq_ignore_ascii_case(y),
        (Value::Number(x), Value::Text(y)) | (Value::Text(y), Value::Number(x)) => y
            .trim()
            .parse::<f64>()
            .is_ok_and(|ny| (x - ny).abs() < 1e-9),
        _ => false,
    }
}
