use std::ops::Range;

use crate::classify::{
    CharClass, classify_char, consecutive_punct_compression_em, forbid_line_end, forbid_line_start,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KpAlign {
    Justify,
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone)]
pub struct KpConfig {
    pub align: KpAlign,
    /// Enable English/Latin Liang hyphenation via `hypher`.
    pub hyphenate: bool,
    /// Hyphen glyph advance width in pixels (fallback `0.35 * em` if None).
    pub hyphen_width: Option<f32>,
    /// Enable CJK-Latin automatic elastic spacing (盘古之白, ~0.25em).
    pub cjk_autospace: bool,
    /// Enable CLReq consecutive punctuation compression (连续标点挤压).
    pub cjk_punct_trim: bool,
    /// Enable optical hanging punctuation at line ends (标点悬挂).
    pub hanging_punctuation: bool,
    /// Inter-CJK character elastic stretch fraction of em (default `0.08`).
    pub cjk_stretch_em: f32,
    /// Inter-CJK character elastic shrink fraction of em (default `0.02`).
    pub cjk_shrink_em: f32,
    /// Pass-1 strict tolerance (no hyphens).
    pub pretolerance: f32,
    /// Pass-2 standard tolerance (with hyphens).
    pub tolerance: f32,
    /// Penalty for breaking a word with a hyphen.
    pub hyphen_penalty: f32,
    /// Extra demerit for consecutive hyphenated lines.
    pub flagged_demerit: f32,
    /// Extra demerit when adjacent lines jump > 1 fitness class.
    pub fitness_demerit: f32,
    /// Baseline line penalty `l` in TeX `(l + b)^2`.
    pub line_penalty: f32,
    /// Minimum ratio of line width for the final line of a multi-line paragraph before applying orphan penalty.
    pub orphan_min_ratio: f32,
    /// Extra demerit for short orphan final lines (e.g., single Chinese character + period).
    pub orphan_demerit: f32,
}

impl Default for KpConfig {
    fn default() -> Self {
        Self {
            align: KpAlign::Justify,
            hyphenate: true,
            hyphen_width: None,
            cjk_autospace: true,
            cjk_punct_trim: true,
            hanging_punctuation: true,
            cjk_stretch_em: 0.08,
            cjk_shrink_em: 0.02,
            pretolerance: 1.0,
            tolerance: 2.0,
            hyphen_penalty: 50.0,
            flagged_demerit: 3000.0,
            fitness_demerit: 1000.0,
            line_penalty: 1.0,
            orphan_min_ratio: 0.14,
            orphan_demerit: 8000.0,
        }
    }
}

#[derive(Debug, Clone)]
pub enum AtomKind {
    GlyphCluster {
        ch: char,
        class: CharClass,
        em_size: f32,
        no_hyphenate: bool,
        text_range: Range<usize>,
        cluster_idx: usize,
    },
    Space {
        em_size: f32,
        text_range: Range<usize>,
        cluster_idx: usize,
    },
    HardBreak {
        text_range: Range<usize>,
        cluster_idx: usize,
    },
    InlineBox {
        id: u64,
        em_size: f32,
        cluster_idx: usize,
    },
}

#[derive(Debug, Clone)]
pub struct InputAtom {
    pub width: f32,
    pub kind: AtomKind,
}

impl InputAtom {
    pub fn glyph(
        ch: char,
        width: f32,
        em_size: f32,
        text_range: Range<usize>,
        cluster_idx: usize,
    ) -> Self {
        Self::glyph_ex(ch, width, em_size, false, text_range, cluster_idx)
    }

    pub fn glyph_ex(
        ch: char,
        width: f32,
        em_size: f32,
        no_hyphenate: bool,
        text_range: Range<usize>,
        cluster_idx: usize,
    ) -> Self {
        let class = classify_char(ch);
        if class == CharClass::Space {
            Self {
                width,
                kind: AtomKind::Space {
                    em_size,
                    text_range,
                    cluster_idx,
                },
            }
        } else {
            Self {
                width,
                kind: AtomKind::GlyphCluster {
                    ch,
                    class,
                    em_size,
                    no_hyphenate,
                    text_range,
                    cluster_idx,
                },
            }
        }
    }

    pub fn class(&self) -> CharClass {
        match &self.kind {
            AtomKind::GlyphCluster { class, .. } => *class,
            AtomKind::Space { .. } | AtomKind::HardBreak { .. } => CharClass::Space,
            AtomKind::InlineBox { .. } => CharClass::WesternWord,
        }
    }

    pub fn em_size(&self) -> f32 {
        match &self.kind {
            AtomKind::GlyphCluster { em_size, .. }
            | AtomKind::Space { em_size, .. }
            | AtomKind::InlineBox { em_size, .. } => *em_size,
            AtomKind::HardBreak { .. } => 16.0,
        }
    }
}

pub const INF_PENALTY: f32 = 10_000.0;
pub const NEG_INF_PENALTY: f32 = -10_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlueKind {
    WordSpace,
    CjkInterChar,
    CjkLatinAutospace,
    PunctCompression,
    Finishing,
}

#[derive(Debug, Clone)]
pub enum KpItem {
    Box {
        width: f32,
        atom_idx: usize,
        class: CharClass,
        em_size: f32,
    },
    Glue {
        width: f32,
        stretch: f32,
        shrink: f32,
        kind: GlueKind,
        /// Optional backing space atom index for selection/positioning.
        atom_idx: Option<usize>,
    },
    Penalty {
        width: f32,
        penalty: f32,
        flagged: bool,
        /// If a hyphen is inserted here, attach it after this atom index.
        hyphen_after_atom: Option<usize>,
    },
}

/// Convert shaped `InputAtom`s into a Knuth-Plass Box/Glue/Penalty item list with:
/// - CLReq kinsoku (避头尾禁则)
/// - Consecutive CJK punctuation compression (连续标点挤压)
/// - CJK-Latin automatic elastic spacing (盘古之白)
/// - Liang English hyphenation via `hypher`
pub fn build_kp_items(atoms: &[InputAtom], config: &KpConfig, allow_hyphens: bool) -> Vec<KpItem> {
    let mut items = Vec::with_capacity(atoms.len() * 2 + 4);
    let n = atoms.len();

    // Precompute hyphenation break positions for ASCII Latin words >= 5 letters
    let mut hyphen_breaks = vec![false; n];
    if allow_hyphens && config.hyphenate {
        mark_latin_hyphen_points(atoms, &mut hyphen_breaks);
    }

    for i in 0..n {
        let atom = &atoms[i];
        match &atom.kind {
            AtomKind::HardBreak { .. } => {
                // Flush current line with infinite stretch + forced break
                items.push(KpItem::Glue {
                    width: 0.0,
                    stretch: 1e6,
                    shrink: 0.0,
                    kind: GlueKind::Finishing,
                    atom_idx: None,
                });
                items.push(KpItem::Penalty {
                    width: 0.0,
                    penalty: NEG_INF_PENALTY,
                    flagged: false,
                    hyphen_after_atom: None,
                });
            }
            AtomKind::Space { .. } => {
                let w = atom.width;
                let (stretch, shrink) = if config.align == KpAlign::Justify {
                    (w * 0.55, w * 0.35)
                } else {
                    (w * 0.10, 0.0)
                };
                items.push(KpItem::Glue {
                    width: w,
                    stretch,
                    shrink,
                    kind: GlueKind::WordSpace,
                    atom_idx: Some(i),
                });
            }
            AtomKind::GlyphCluster { class, em_size, .. } => {
                items.push(KpItem::Box {
                    width: atom.width,
                    atom_idx: i,
                    class: *class,
                    em_size: *em_size,
                });

                // Look ahead to next atom to insert inter-atom glue/penalties
                if i + 1 < n {
                    let next = &atoms[i + 1];
                    if matches!(
                        next.kind,
                        AtomKind::Space { .. } | AtomKind::HardBreak { .. }
                    ) {
                        continue;
                    }
                    let next_class = next.class();
                    if *class == CharClass::NonBreakingSpace
                        || next_class == CharClass::NonBreakingSpace
                    {
                        continue;
                    }
                    let em = (*em_size).max(next.em_size());

                    // 1. Inseparable pairs (—— / ……) cannot break
                    if *class == CharClass::Inseparable && next_class == CharClass::Inseparable {
                        continue;
                    }

                    // 2. Consecutive CJK punctuation compression (e.g. 》， 》《 。』)
                    let compress_em = if config.cjk_punct_trim {
                        consecutive_punct_compression_em(*class, next_class)
                    } else {
                        0.0
                    };
                    if compress_em > 0.0 {
                        let natural_compress = -em * compress_em;
                        let forbidden = forbid_line_end(*class) || forbid_line_start(next_class);
                        if forbidden {
                            items.push(KpItem::Penalty {
                                width: 0.0,
                                penalty: INF_PENALTY,
                                flagged: false,
                                hyphen_after_atom: None,
                            });
                        }
                        items.push(KpItem::Glue {
                            width: natural_compress,
                            stretch: em * 0.20,
                            shrink: em * 0.05,
                            kind: GlueKind::PunctCompression,
                            atom_idx: None,
                        });
                        continue;
                    }

                    // 3. CJK <-> Western/InlineBox boundary (盘古之白)
                    let cur_is_cjk_body = matches!(class, CharClass::Ideograph);
                    let next_is_cjk_body = matches!(next_class, CharClass::Ideograph);
                    let cur_is_west = matches!(class, CharClass::WesternWord);
                    let next_is_west = matches!(next_class, CharClass::WesternWord);

                    if (cur_is_cjk_body && next_is_west) || (cur_is_west && next_is_cjk_body) {
                        let (w, st, sh) = if config.cjk_autospace {
                            (em * 0.22, em * 0.14, em * 0.08)
                        } else {
                            (0.0, em * 0.08, 0.0)
                        };
                        items.push(KpItem::Glue {
                            width: w,
                            stretch: st,
                            shrink: sh,
                            kind: GlueKind::CjkLatinAutospace,
                            atom_idx: None,
                        });
                        continue;
                    }

                    // 4. Inside Latin word: Liang hyphenation point or ASCII dash break
                    if cur_is_west && next_is_west {
                        if hyphen_breaks[i] {
                            let hw = config.hyphen_width.unwrap_or(em * 0.33);
                            items.push(KpItem::Penalty {
                                width: hw,
                                penalty: config.hyphen_penalty,
                                flagged: true,
                                hyphen_after_atom: Some(i),
                            });
                        }
                        continue;
                    }

                    // Break after ASCII hyphen/slash inside Western text
                    if matches!(atom.kind, AtomKind::GlyphCluster { ch: '-' | '/', .. })
                        && !forbid_line_start(next_class)
                    {
                        items.push(KpItem::Penalty {
                            width: 0.0,
                            penalty: config.hyphen_penalty * 0.8,
                            flagged: true,
                            hyphen_after_atom: None,
                        });
                        continue;
                    }

                    // 5. General CJK inter-character break opportunities respecting CLReq kinsoku
                    let either_cjk = crate::classify::is_cjk_class(*class)
                        || crate::classify::is_cjk_class(next_class);
                    if either_cjk {
                        let forbidden = forbid_line_end(*class) || forbid_line_start(next_class);
                        if forbidden {
                            // Still permit tiny elastic glue without allowing a line break
                            if config.align == KpAlign::Justify {
                                items.push(KpItem::Penalty {
                                    width: 0.0,
                                    penalty: INF_PENALTY,
                                    flagged: false,
                                    hyphen_after_atom: None,
                                });
                                items.push(KpItem::Glue {
                                    width: 0.0,
                                    stretch: em * config.cjk_stretch_em * 0.5,
                                    shrink: em * config.cjk_shrink_em * 0.5,
                                    kind: GlueKind::CjkInterChar,
                                    atom_idx: None,
                                });
                            }
                        } else {
                            // Mild preference for breaking after CJK punctuation over mid-clause
                            let bonus = match class {
                                CharClass::CommaPeriod | CharClass::StopPunct => -12.0,
                                CharClass::ClosePunct => -6.0,
                                _ => 0.0,
                            };
                            if bonus != 0.0 {
                                items.push(KpItem::Penalty {
                                    width: 0.0,
                                    penalty: bonus,
                                    flagged: false,
                                    hyphen_after_atom: None,
                                });
                                items.push(KpItem::Penalty {
                                    width: 0.0,
                                    penalty: INF_PENALTY,
                                    flagged: false,
                                    hyphen_after_atom: None,
                                });
                            }
                            let (stretch, shrink) = if config.align == KpAlign::Justify {
                                (em * config.cjk_stretch_em, em * config.cjk_shrink_em)
                            } else {
                                (0.0, 0.0)
                            };
                            items.push(KpItem::Glue {
                                width: 0.0,
                                stretch,
                                shrink,
                                kind: GlueKind::CjkInterChar,
                                atom_idx: None,
                            });
                        }
                    }
                }
            }
            AtomKind::InlineBox { em_size, .. } => {
                items.push(KpItem::Box {
                    width: atom.width,
                    atom_idx: i,
                    class: CharClass::WesternWord,
                    em_size: *em_size,
                });
                if i + 1 < n {
                    let next = &atoms[i + 1];
                    if matches!(
                        next.kind,
                        AtomKind::GlyphCluster {
                            class: CharClass::Ideograph,
                            ..
                        }
                    ) {
                        let em = (*em_size).max(next.em_size());
                        let (w, st, sh) = if config.cjk_autospace {
                            (em * 0.22, em * 0.14, em * 0.08)
                        } else {
                            (0.0, em * 0.08, 0.0)
                        };
                        items.push(KpItem::Glue {
                            width: w,
                            stretch: st,
                            shrink: sh,
                            kind: GlueKind::CjkLatinAutospace,
                            atom_idx: None,
                        });
                    }
                }
            }
        }
    }

    // Standard TeX paragraph-finishing glue + forced final break
    items.push(KpItem::Penalty {
        width: 0.0,
        penalty: INF_PENALTY,
        flagged: false,
        hyphen_after_atom: None,
    });
    items.push(KpItem::Glue {
        width: 0.0,
        stretch: 1e6,
        shrink: 0.0,
        kind: GlueKind::Finishing,
        atom_idx: None,
    });
    items.push(KpItem::Penalty {
        width: 0.0,
        penalty: NEG_INF_PENALTY,
        flagged: false,
        hyphen_after_atom: None,
    });

    items
}

fn mark_latin_hyphen_points(atoms: &[InputAtom], hyphen_breaks: &mut [bool]) {
    let mut i = 0;
    let n = atoms.len();
    let mut word = String::new();
    let mut word_indices = Vec::new();

    while i < n {
        if let AtomKind::GlyphCluster {
            ch,
            no_hyphenate: false,
            ..
        } = atoms[i].kind
            && ch.is_ascii_alphabetic()
        {
            word.clear();
            word_indices.clear();
            while i < n {
                if let AtomKind::GlyphCluster {
                    ch: c,
                    no_hyphenate: false,
                    ..
                } = atoms[i].kind
                    && c.is_ascii_alphabetic()
                {
                    word.push(c);
                    word_indices.push(i);
                    i += 1;
                    continue;
                }
                break;
            }
            if word.len() >= 5 {
                let mut byte_pos = 0usize;
                let syllables: Vec<&str> =
                    hypher::hyphenate(&word, hypher::Lang::English).collect();
                if syllables.len() > 1 {
                    for syl in &syllables[..syllables.len() - 1] {
                        byte_pos += syl.len();
                        if byte_pos >= 2 && word.len() - byte_pos >= 3 {
                            let atom_idx = word_indices[byte_pos - 1];
                            hyphen_breaks[atom_idx] = true;
                        }
                    }
                }
            }
            continue;
        }
        i += 1;
    }
}
