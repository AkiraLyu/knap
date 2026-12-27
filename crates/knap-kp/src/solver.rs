use crate::classify::{can_hang_at_line_end, can_trim_at_line_start};
use crate::model::{
    GlueKind, INF_PENALTY, InputAtom, KpAlign, KpConfig, KpItem, NEG_INF_PENALTY, build_kp_items,
};

#[derive(Debug, Clone, PartialEq)]
pub struct AtomPlacement {
    pub atom_idx: usize,
    pub x: f32,
    pub width: f32,
    /// True if a hyphen glyph should be drawn immediately following this atom.
    pub trailing_hyphen: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct KpLine {
    pub placements: Vec<AtomPlacement>,
    pub natural_width: f32,
    pub rendered_width: f32,
    pub adjustment_ratio: f32,
    pub badness: f32,
    pub is_last_line: bool,
}

#[derive(Debug, Clone, Default)]
pub struct KpMetrics {
    pub total_demerits: f64,
    pub pass_used: u8,
    pub hyphen_count: usize,
    pub max_abs_ratio: f32,
}

#[derive(Debug, Clone)]
pub struct KpResult {
    pub lines: Vec<KpLine>,
    pub metrics: KpMetrics,
}

#[derive(Debug, Clone)]
struct ActiveNode {
    /// Breakpoint index in `items` (`0` = synthetic start before item 0).
    position: usize,
    line_num: usize,
    fitness: u8,
    total_demerits: f64,
    /// Cumulative totals AFTER skipping discardable glue following `position`.
    after_w: f32,
    after_y: f32,
    after_z: f32,
    /// Leading trim credit if first visible box on the new line is an opening full-width bracket.
    leading_trim: f32,
    prev_active_idx: Option<usize>,
    flagged_break: bool,
    last_ratio: f32,
    last_badness: f32,
}

/// Solve optimal paragraph line breaking using a CJK + Latin Knuth-Plass DP algorithm
/// with 3-stage TeX fallback (`pretolerance` -> `tolerance` -> `emergencystretch` -> forced greedy).
pub fn solve_knuth_plass(atoms: &[InputAtom], line_width: f32, config: &KpConfig) -> KpResult {
    if atoms.is_empty() {
        return KpResult {
            lines: Vec::new(),
            metrics: KpMetrics::default(),
        };
    }

    let width = line_width.max(1.0);

    // Pass 1: Strict pretolerance without hyphenation (fastest, cleanest typography)
    let items_no_hyph = build_kp_items(atoms, config, false);
    if let Some(res) = run_dp(
        atoms,
        &items_no_hyph,
        width,
        config,
        config.pretolerance,
        0.0,
        1,
    ) {
        return res;
    }

    // Pass 2: Standard tolerance with Liang hyphenation enabled
    let items_hyph = if config.hyphenate {
        build_kp_items(atoms, config, true)
    } else {
        items_no_hyph.clone()
    };
    if let Some(res) = run_dp(atoms, &items_hyph, width, config, config.tolerance, 0.0, 2) {
        return res;
    }

    // Pass 3: Relaxed tolerance with TeX emergency stretch
    let emergency = width * 0.25;
    if let Some(res) = run_dp(
        atoms,
        &items_hyph,
        width,
        config,
        (config.tolerance * 4.0).max(8.0),
        emergency,
        3,
    ) {
        return res;
    }

    // Pass 4: Guaranteed-safe greedy fallback (handles unbreakable ultra-long URLs / narrow boxes)
    let mut fallback = solve_greedy(atoms, width, config);
    fallback.metrics.pass_used = 4;
    fallback
}

/// Prefix sums of (width, stretch, shrink) up to index `i` (exclusive).
struct PrefixSums {
    w: Vec<f32>,
    y: Vec<f32>,
    z: Vec<f32>,
}

impl PrefixSums {
    fn build(items: &[KpItem]) -> Self {
        let n = items.len();
        let mut w = Vec::with_capacity(n + 1);
        let mut y = Vec::with_capacity(n + 1);
        let mut z = Vec::with_capacity(n + 1);
        w.push(0.0);
        y.push(0.0);
        z.push(0.0);
        let (mut sw, mut sy, mut sz) = (0.0f32, 0.0f32, 0.0f32);
        for item in items {
            match item {
                KpItem::Box { width, .. } => sw += width,
                KpItem::Glue {
                    width,
                    stretch,
                    shrink,
                    ..
                } => {
                    sw += width;
                    sy += stretch;
                    sz += shrink;
                }
                KpItem::Penalty { .. } => {}
            }
            w.push(sw);
            y.push(sy);
            z.push(sz);
        }
        Self { w, y, z }
    }
}

/// Find the index of the first non-discardable item after a break at `break_idx`,
/// and any leading bracket half-em trim if enabled.
fn first_visible_after(items: &[KpItem], start_from: usize, config: &KpConfig) -> (usize, f32) {
    let mut k = start_from;
    while k < items.len() {
        match &items[k] {
            KpItem::Glue { .. } => k += 1,
            KpItem::Penalty { penalty, .. } if *penalty > NEG_INF_PENALTY => k += 1,
            KpItem::Box { class, em_size, .. } => {
                let trim = if config.cjk_punct_trim && can_trim_at_line_start(*class) {
                    em_size * 0.45
                } else {
                    0.0
                };
                return (k, trim);
            }
            _ => return (k, 0.0),
        }
    }
    (k, 0.0)
}

/// Compute optical hanging protrusion credit (in pixels) for the last visible box before `break_idx`.
fn trailing_hang_credit(items: &[KpItem], break_idx: usize, config: &KpConfig) -> f32 {
    if !config.hanging_punctuation || break_idx == 0 {
        return 0.0;
    }
    let mut k = break_idx;
    while k > 0 {
        k -= 1;
        match &items[k] {
            KpItem::Box { class, em_size, .. } => {
                return if can_hang_at_line_end(*class) {
                    em_size * 0.45
                } else {
                    0.0
                };
            }
            KpItem::Glue { .. } | KpItem::Penalty { .. } => continue,
        }
    }
    0.0
}

fn is_legal_break(items: &[KpItem], idx: usize) -> bool {
    match &items[idx] {
        KpItem::Penalty { penalty, .. } => *penalty < INF_PENALTY,
        KpItem::Glue { kind, .. } => {
            if *kind == GlueKind::Finishing {
                return false;
            }
            idx > 0 && matches!(items[idx - 1], KpItem::Box { .. })
        }
        KpItem::Box { .. } => false,
    }
}

fn run_dp(
    atoms: &[InputAtom],
    items: &[KpItem],
    line_width: f32,
    config: &KpConfig,
    threshold: f32,
    emergency_stretch: f32,
    pass_used: u8,
) -> Option<KpResult> {
    let prefix = PrefixSums::build(items);
    let n = items.len();
    let final_break_idx = n.saturating_sub(1);

    let (first_vis, first_trim) = first_visible_after(items, 0, config);
    let mut all_nodes: Vec<ActiveNode> = vec![ActiveNode {
        position: 0,
        line_num: 0,
        fitness: 1,
        total_demerits: 0.0,
        after_w: prefix.w[first_vis],
        after_y: prefix.y[first_vis],
        after_z: prefix.z[first_vis],
        leading_trim: first_trim,
        prev_active_idx: None,
        flagged_break: false,
        last_ratio: 0.0,
        last_badness: 0.0,
    }];

    // Indices into `all_nodes` currently active
    let mut active: Vec<usize> = vec![0];

    for b in 0..n {
        if !is_legal_break(items, b) {
            continue;
        }

        let (pen_w, penalty, flagged) = match &items[b] {
            KpItem::Penalty {
                width,
                penalty,
                flagged,
                ..
            } => (*width, *penalty, *flagged),
            _ => (0.0, 0.0, false),
        };
        let is_forced = penalty <= NEG_INF_PENALTY;
        let is_paragraph_end = b == final_break_idx;
        let hang_credit = if is_forced {
            0.0
        } else {
            trailing_hang_credit(items, b, config)
        };

        // Best candidate per fitness class (0..4) at breakpoint `b`
        let mut best_by_class: [Option<(f64, usize, f32, f32)>; 4] = [None, None, None, None];
        let mut next_active = Vec::with_capacity(active.len());

        for &a_idx in &active {
            let node = &all_nodes[a_idx];
            // Natural width of content from after node.position up to breakpoint b
            let raw_w = (prefix.w[b] - node.after_w) + pen_w;
            let actual_w = (raw_w - node.leading_trim - hang_credit).max(0.0);
            let stretch = prefix.y[b] - node.after_y;
            let shrink = prefix.z[b] - node.after_z;

            let ratio = compute_ratio(
                actual_w,
                line_width,
                stretch + emergency_stretch,
                shrink,
                is_forced,
            );

            // Prune active nodes whose lines are already overfull (cannot shrink enough) or after forced break
            let deactivate = ratio < -1.0 || is_forced;
            if !deactivate {
                next_active.push(a_idx);
            }

            // Evaluate feasibility
            let feasible = if is_forced {
                ratio >= -1.0 || (raw_w <= line_width * 1.001)
            } else {
                ratio >= -1.0 && ratio <= threshold
            };

            if !feasible {
                continue;
            }

            // Compute badness & demerits
            let (badness, mut demerits, fitness) = match config.align {
                KpAlign::Justify => {
                    let bad = if is_forced && ratio >= 0.0 {
                        0.0
                    } else {
                        (100.0 * ratio.abs().powi(3)).min(10_000.0)
                    };
                    let base = (config.line_penalty + bad) as f64;
                    let mut dem = if penalty >= 0.0 {
                        base * base + (penalty as f64) * (penalty as f64)
                    } else if !is_forced {
                        (base * base - (penalty as f64) * (penalty as f64)).max(0.0)
                    } else {
                        base * base
                    };
                    let fit = fitness_class(ratio);
                    if node.line_num > 0 && node.fitness.abs_diff(fit) > 1 {
                        dem += config.fitness_demerit as f64;
                    }
                    (bad, dem, fit)
                }
                KpAlign::Left | KpAlign::Center | KpAlign::Right => {
                    // Knuth-Plass ragged-right objective: penalize quadratic leftover slack on non-final lines
                    let slack = (line_width - actual_w).max(0.0) / line_width;
                    let bad = if is_forced {
                        0.0
                    } else {
                        (100.0 * (slack * 2.4).powi(3)).min(10_000.0)
                    };
                    let base = (config.line_penalty + bad) as f64;
                    let dem = if penalty >= 0.0 {
                        base * base + (penalty as f64) * (penalty as f64)
                    } else if !is_forced {
                        (base * base - (penalty as f64) * (penalty as f64)).max(0.0)
                    } else {
                        base * base
                    };
                    (bad, dem, 1u8)
                }
            };

            // Consecutive flagged hyphenation demerit
            if flagged && node.flagged_break {
                demerits += config.flagged_demerit as f64;
            }

            // Widow/orphan last-line penalty on multi-line paragraphs (eliminates lone CJK char + period)
            if is_paragraph_end && node.line_num >= 1 {
                let fill_ratio = actual_w / line_width;
                if fill_ratio > 0.0 && fill_ratio < config.orphan_min_ratio {
                    let severity = (config.orphan_min_ratio - fill_ratio) / config.orphan_min_ratio;
                    demerits += (config.orphan_demerit as f64) * (1.0 + severity as f64);
                }
            }

            let total = node.total_demerits + demerits;
            let slot = &mut best_by_class[fitness as usize];
            if slot.is_none_or(|(best_d, _, _, _)| total < best_d) {
                // Emergency stretch relaxes the search only. Distribute the actual
                // slack over real glue, subject to the rendering cap below.
                let render_ratio = if emergency_stretch > 0.0 && ratio > 0.0 {
                    if stretch > 1e-4 {
                        (line_width - actual_w) / stretch
                    } else {
                        0.0
                    }
                } else {
                    ratio
                };
                *slot = Some((total, a_idx, render_ratio, badness));
            }
        }

        // Insert winning new active nodes for breakpoint `b`
        let (vis_after, trim_after) = first_visible_after(items, b + 1, config);
        let aw = prefix.w[vis_after];
        let ay = prefix.y[vis_after];
        let az = prefix.z[vis_after];

        for (fit, cand) in best_by_class.into_iter().enumerate() {
            if let Some((total, prev_idx, ratio, badness)) = cand {
                let prev_line_num = all_nodes[prev_idx].line_num;
                let new_idx = all_nodes.len();
                all_nodes.push(ActiveNode {
                    position: b,
                    line_num: prev_line_num + 1,
                    fitness: fit as u8,
                    total_demerits: total,
                    after_w: aw,
                    after_y: ay,
                    after_z: az,
                    leading_trim: trim_after,
                    prev_active_idx: Some(prev_idx),
                    flagged_break: flagged,
                    last_ratio: ratio,
                    last_badness: badness,
                });
                next_active.push(new_idx);
            }
        }

        active = next_active;
        if active.is_empty() {
            return None;
        }
    }

    // Pick lowest-demerit node reaching the final paragraph break
    let best_final_idx = active
        .into_iter()
        .filter(|&idx| all_nodes[idx].position == final_break_idx)
        .min_by(|&a, &b| {
            all_nodes[a]
                .total_demerits
                .total_cmp(&all_nodes[b].total_demerits)
        })?;

    // Backtrack breakpoints
    let mut chain = Vec::new();
    let mut cur = Some(best_final_idx);
    while let Some(idx) = cur {
        chain.push(idx);
        cur = all_nodes[idx].prev_active_idx;
    }
    chain.reverse();

    let total_demerits = all_nodes[best_final_idx].total_demerits;
    let mut lines = Vec::with_capacity(chain.len().saturating_sub(1));
    let mut hyphen_count = 0usize;
    let mut max_abs_ratio = 0.0f32;

    for pair in chain.windows(2) {
        let start_node = &all_nodes[pair[0]];
        let end_node = &all_nodes[pair[1]];
        let start_from = if pair[0] == 0 {
            0
        } else {
            start_node.position + 1
        };
        let end_break = end_node.position;
        let is_forced = matches!(
            items.get(end_break),
            Some(KpItem::Penalty { penalty, .. }) if *penalty <= NEG_INF_PENALTY
        );
        let is_last_line = end_break == final_break_idx || is_forced;

        let line = materialize_line(
            atoms,
            items,
            start_from,
            end_break,
            line_width,
            config,
            end_node.last_ratio,
            end_node.last_badness,
            is_last_line,
            &mut hyphen_count,
        );
        if !is_last_line {
            max_abs_ratio = max_abs_ratio.max(line.adjustment_ratio.abs());
        }
        lines.push(line);
    }

    Some(KpResult {
        lines,
        metrics: KpMetrics {
            total_demerits,
            pass_used,
            hyphen_count,
            max_abs_ratio,
        },
    })
}

fn compute_ratio(actual_w: f32, target_w: f32, stretch: f32, shrink: f32, is_forced: bool) -> f32 {
    let diff = target_w - actual_w;
    if diff.abs() < 1e-4 {
        0.0
    } else if diff > 0.0 {
        if is_forced {
            0.0
        } else if stretch > 1e-4 {
            diff / stretch
        } else {
            10_000.0
        }
    } else if shrink > 1e-4 {
        diff / shrink
    } else {
        -10_000.0
    }
}

fn fitness_class(r: f32) -> u8 {
    if r < -0.5 {
        0 // Tight
    } else if r <= 0.5 {
        1 // Normal
    } else if r <= 1.0 {
        2 // Loose
    } else {
        3 // VeryLoose
    }
}

#[allow(clippy::too_many_arguments)]
fn materialize_line(
    atoms: &[InputAtom],
    items: &[KpItem],
    start_from: usize,
    end_break: usize,
    line_width: f32,
    config: &KpConfig,
    ratio: f32,
    badness: f32,
    is_last_line: bool,
    hyphen_count: &mut usize,
) -> KpLine {
    let (first_vis, leading_trim) = first_visible_after(items, start_from, config);
    let hyphen_atom = match items.get(end_break) {
        Some(KpItem::Penalty {
            hyphen_after_atom, ..
        }) => *hyphen_after_atom,
        _ => None,
    };
    if hyphen_atom.is_some() {
        *hyphen_count += 1;
    }

    // A short final line stays ragged, but an overfull one still needs the
    // shrink that made the chosen break feasible.
    let effective_ratio = if config.align == KpAlign::Justify && (!is_last_line || ratio < 0.0) {
        ratio.clamp(-1.0, 4.0)
    } else {
        0.0
    };

    // Trim trailing discardable glues before end_break
    let mut last_vis = end_break;
    while last_vis > first_vis {
        match items[last_vis - 1] {
            KpItem::Glue {
                kind:
                    GlueKind::WordSpace
                    | GlueKind::Finishing
                    | GlueKind::CjkInterChar
                    | GlueKind::CjkLatinAutospace,
                ..
            } => last_vis -= 1,
            KpItem::Penalty { .. } => last_vis -= 1,
            _ => break,
        }
    }

    let mut placements = Vec::new();
    let mut x = -leading_trim;
    let mut natural_w = -leading_trim;

    for item in &items[first_vis..last_vis] {
        match item {
            KpItem::Box {
                width, atom_idx, ..
            } => {
                let trailing_hyphen = hyphen_atom == Some(*atom_idx);
                placements.push(AtomPlacement {
                    atom_idx: *atom_idx,
                    x,
                    width: *width,
                    trailing_hyphen,
                });
                x += width;
                natural_w += width;
                if trailing_hyphen {
                    let hw = config
                        .hyphen_width
                        .unwrap_or(atoms[*atom_idx].em_size() * 0.33);
                    x += hw;
                    natural_w += hw;
                }
            }
            KpItem::Glue {
                width,
                stretch,
                shrink,
                kind,
                atom_idx,
            } => {
                if *kind == GlueKind::Finishing {
                    continue;
                }
                let adj = if effective_ratio >= 0.0 {
                    stretch * effective_ratio
                } else {
                    shrink * effective_ratio
                };
                let eff_w = width + adj;
                if let Some(aidx) = atom_idx {
                    placements.push(AtomPlacement {
                        atom_idx: *aidx,
                        x,
                        width: eff_w.max(0.0),
                        trailing_hyphen: false,
                    });
                }
                x += eff_w;
                natural_w += width;
            }
            KpItem::Penalty { .. } => {}
        }
    }

    let rendered_width = x.max(0.0);

    // Apply Center / Right alignment offset
    let align_offset = match config.align {
        KpAlign::Center => ((line_width - rendered_width) * 0.5).max(0.0),
        KpAlign::Right => (line_width - rendered_width).max(0.0),
        KpAlign::Left | KpAlign::Justify => 0.0,
    };
    if align_offset > 0.0 {
        for p in &mut placements {
            p.x += align_offset;
        }
    }

    KpLine {
        placements,
        natural_width: natural_w.max(0.0),
        rendered_width,
        adjustment_ratio: effective_ratio,
        badness,
        is_last_line,
    }
}

/// Baseline greedy line breaker over the same `InputAtom` representation (for fallback and live A/B comparison).
pub fn solve_greedy(atoms: &[InputAtom], line_width: f32, config: &KpConfig) -> KpResult {
    let width = line_width.max(1.0);
    let items = build_kp_items(atoms, config, false);
    let n = items.len();
    let final_idx = n.saturating_sub(1);

    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut dummy_hyph = 0usize;

    while start < n {
        let (first_vis, leading_trim) = first_visible_after(&items, start, config);
        if first_vis >= final_idx {
            break;
        }

        let mut cur_w = -leading_trim;
        let mut last_legal_break: Option<usize> = None;
        let mut break_at = final_idx;

        for idx in first_vis..n {
            if is_legal_break(&items, idx) {
                let is_forced = matches!(
                    items[idx],
                    KpItem::Penalty { penalty, .. } if penalty <= NEG_INF_PENALTY
                );
                if is_forced {
                    break_at = idx;
                    break;
                }
                let hang = trailing_hang_credit(&items, idx, config);
                if cur_w - hang <= width {
                    last_legal_break = Some(idx);
                } else if let Some(prev_b) = last_legal_break {
                    break_at = prev_b;
                    break;
                } else {
                    break_at = idx;
                    break;
                }
            }

            match &items[idx] {
                KpItem::Box { width: bw, .. } => {
                    if cur_w + bw > width
                        && let Some(prev) = last_legal_break
                    {
                        break_at = prev;
                        break;
                    }
                    // Emergency mid-token break if single unbreakable token exceeds line width
                    if cur_w + bw > width && cur_w > 0.0 && last_legal_break.is_none() {
                        break_at = idx;
                        break;
                    }
                    cur_w += bw;
                }
                KpItem::Glue {
                    width: gw, kind, ..
                } if *kind != GlueKind::Finishing => {
                    cur_w += gw;
                }
                _ => {}
            }
        }

        let is_last = break_at == final_idx
            || matches!(items.get(break_at), Some(KpItem::Penalty { penalty, .. }) if *penalty <= NEG_INF_PENALTY);
        let line = materialize_line(
            atoms,
            &items,
            start,
            break_at,
            width,
            config,
            0.0,
            0.0,
            is_last,
            &mut dummy_hyph,
        );
        lines.push(line);

        if break_at >= final_idx {
            break;
        }
        start = if matches!(items[break_at], KpItem::Box { .. }) {
            break_at
        } else {
            break_at + 1
        };
    }

    KpResult {
        lines,
        metrics: KpMetrics {
            total_demerits: 0.0,
            pass_used: 0,
            hyphen_count: 0,
            max_abs_ratio: 0.0,
        },
    }
}

/// Wrap preformatted text at cluster boundaries without discarding spaces
/// at either edge. Tabs have already been measured by the shaper.
pub fn solve_preformatted(atoms: &[InputAtom], line_width: f32) -> KpResult {
    let width = line_width.max(1.0);
    let mut lines = Vec::new();
    let mut placements = Vec::new();
    let mut x = 0.0;
    let mut finish = |placements: &mut Vec<AtomPlacement>, width, is_last_line| {
        lines.push(KpLine {
            placements: std::mem::take(placements),
            natural_width: width,
            rendered_width: width,
            adjustment_ratio: 0.0,
            badness: 0.0,
            is_last_line,
        });
    };
    for (atom_idx, atom) in atoms.iter().enumerate() {
        let hard = matches!(atom.kind, crate::model::AtomKind::HardBreak { .. });
        if hard || (!placements.is_empty() && x + atom.width > width) {
            finish(&mut placements, x, hard);
            x = 0.0;
        }
        if !hard {
            placements.push(AtomPlacement {
                atom_idx,
                x,
                width: atom.width,
                trailing_hyphen: false,
            });
            x += atom.width;
        }
    }
    if !atoms.is_empty() {
        finish(&mut placements, x, true);
    }
    KpResult {
        lines,
        metrics: KpMetrics::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::classify::{CharClass, forbid_line_start};
    use crate::model::AtomKind;

    fn make_atoms(text: &str, em: f32) -> Vec<InputAtom> {
        let mut out = Vec::new();
        for (idx, (byte_pos, ch)) in text.char_indices().enumerate() {
            let class = crate::classify::classify_char(ch);
            let w = match class {
                CharClass::Space => em * 0.30,
                CharClass::Ideograph
                | CharClass::OpenPunct
                | CharClass::ClosePunct
                | CharClass::CommaPeriod
                | CharClass::StopPunct
                | CharClass::Inseparable => em,
                _ => em * 0.52,
            };
            out.push(InputAtom::glyph(
                ch,
                w,
                em,
                byte_pos..(byte_pos + ch.len_utf8()),
                idx,
            ));
        }
        out
    }

    #[test]
    fn kp_produces_more_balanced_rag_than_greedy() {
        let text = "Typography is the art and technique of arranging type to make written language legible, readable, and appealing when displayed. Optimal paragraph line breaking considers the entire paragraph simultaneously so that no individual line suffers from extreme stretching or awkward orphans.";
        let atoms = make_atoms(text, 16.0);
        let cfg = KpConfig {
            align: KpAlign::Left,
            hyphenate: false,
            ..KpConfig::default()
        };
        let kp = solve_knuth_plass(&atoms, 340.0, &cfg);
        let gr = solve_greedy(&atoms, 340.0, &cfg);

        assert!(kp.lines.len() >= 3);
        let rag_score = |lines: &[KpLine]| -> f32 {
            lines[..lines.len().saturating_sub(1)]
                .iter()
                .map(|l| (340.0 - l.rendered_width).max(0.0).powi(2))
                .sum()
        };
        assert!(
            rag_score(&kp.lines) <= rag_score(&gr.lines),
            "K-P rag {} should be <= greedy rag {}",
            rag_score(&kp.lines),
            rag_score(&gr.lines)
        );
    }

    #[test]
    fn cjk_respects_kinsoku_and_compresses_consecutive_punctuation() {
        let text = "中文排版规范（CLReq）指出：《关于连续标点挤压》，应当避免行首出现句号、逗号或右括号，并在中英混排的Rust引擎中自然插入弹性间距。";
        let atoms = make_atoms(text, 16.0);
        let cfg = KpConfig::default();
        let kp = solve_knuth_plass(&atoms, 240.0, &cfg);

        assert!(kp.lines.len() >= 3);
        // No line may begin with a line-start forbidden punctuation mark
        for (line_idx, line) in kp.lines.iter().enumerate() {
            if let Some(first) = line.placements.first() {
                let class = atoms[first.atom_idx].class();
                assert!(
                    !forbid_line_start(class),
                    "Line {line_idx} illegally starts with forbidden punctuation {:?}",
                    atoms[first.atom_idx].kind
                );
            }
        }

        // Verify consecutive punctuation `》，` is compressed (< 16.0px apart)
        for line in &kp.lines {
            for pair in line.placements.windows(2) {
                let a0 = &atoms[pair[0].atom_idx];
                let a1 = &atoms[pair[1].atom_idx];
                if matches!(a0.kind, AtomKind::GlyphCluster { ch: '》', .. })
                    && matches!(a1.kind, AtomKind::GlyphCluster { ch: '，', .. })
                {
                    let delta = pair[1].x - pair[0].x;
                    assert!(
                        delta < 14.0,
                        "Expected compressed distance between 》 and ，, got {delta}"
                    );
                }
            }
        }
    }

    #[test]
    fn latin_hyphenation_activates_for_narrow_columns() {
        let text = "Internationalization and extraordinarily comprehensive typographic specifications require sophisticated hyphenation.";
        let atoms = make_atoms(text, 16.0);
        let cfg = KpConfig {
            align: KpAlign::Justify,
            hyphenate: true,
            ..KpConfig::default()
        };
        let kp = solve_knuth_plass(&atoms, 180.0, &cfg);
        assert!(
            kp.metrics.hyphen_count > 0,
            "Expected Liang hyphenation in narrow column, got 0 hyphens"
        );
    }

    #[test]
    fn final_line_can_shrink_but_does_not_expand() {
        let atoms = make_atoms(&"一二三四五六七八九十".repeat(4), 16.0);
        for w in 300..=640 {
            let result = solve_knuth_plass(&atoms, w as f32, &KpConfig::default());
            for line in result.lines {
                assert!(line.rendered_width <= w as f32 + 0.01, "width {w}");
                if line.is_last_line {
                    assert!(line.adjustment_ratio <= 0.0);
                }
            }
        }
    }

    #[test]
    fn emergency_search_distributes_only_real_glue() {
        let atoms = make_atoms("abcd efgh ijkl mnop", 16.0);
        for width in [80.0, 90.0] {
            let res = solve_knuth_plass(&atoms, width, &KpConfig::default());
            assert_eq!(res.metrics.pass_used, 3);
            let first = &res.lines[0];
            assert!(first.adjustment_ratio <= 4.0);
            let max_width = first.natural_width + 4.0 * 0.55 * 4.8;
            assert!((first.rendered_width - width.min(max_width)).abs() < 0.01);
        }
    }

    #[test]
    fn non_breaking_spaces_bind_words_and_ideographs() {
        for space in ['\u{a0}', '\u{2007}', '\u{202f}'] {
            for s in [format!("abc def{space}ghi"), format!("甲乙{space}丙")] {
                let atoms = make_atoms(&s, 16.0);
                let sep = s.chars().position(|c| c == space).unwrap();
                let cfg = KpConfig::default();
                for result in [
                    solve_knuth_plass(&atoms, 60.0, &cfg),
                    solve_greedy(&atoms, 60.0, &cfg),
                ] {
                    assert!(
                        result
                            .lines
                            .iter()
                            .any(|l| l.placements.windows(3).any(|a| a[1].atom_idx == sep))
                    );
                }
            }
        }
    }

    #[test]
    fn handles_unbreakable_long_url_without_panic() {
        let text = "Check https://example.com/very/long/unbreakable/url/segment/that/exceeds/viewport/width/easily today.";
        let atoms = make_atoms(text, 16.0);
        let kp = solve_knuth_plass(&atoms, 160.0, &KpConfig::default());
        assert!(!kp.lines.is_empty());
    }
}
