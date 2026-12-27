/// W3C CLReq / JLReq inspired character classification for CJK + Latin optimal line breaking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharClass {
    /// CJK ideographs, Hiragana, Katakana, Hangul syllables.
    Ideograph,
    /// Full-width opening brackets & quotes: 《（【「『〈〔〝‘“
    OpenPunct,
    /// Full-width closing brackets & quotes: 》）】」』〉〕〞’”
    ClosePunct,
    /// Full-width commas and periods: ，。、
    CommaPeriod,
    /// Full-width stops / exclamation / question: ；：！？
    StopPunct,
    /// Middle dots: · ・ •
    MiddleDot,
    /// Inseparable dashes and ellipses: —— ……
    Inseparable,
    /// Latin letters, digits, Greek, Cyrillic.
    WesternWord,
    /// Visible spaces that bind the adjacent characters together.
    NonBreakingSpace,
    /// ASCII / Unicode whitespace.
    Space,
    /// Other symbols / Western punctuation.
    Other,
}

pub fn classify_char(ch: char) -> CharClass {
    match ch {
        '\u{00A0}' | '\u{2007}' | '\u{202F}' => CharClass::NonBreakingSpace,
        ' ' | '\t' | '\u{2000}'..='\u{200A}' | '\u{3000}' => CharClass::Space,
        '（' | '【' | '《' | '「' | '『' | '〈' | '〔' | '〝' | '‘' | '“' | '［' | '｛' => {
            CharClass::OpenPunct
        }
        '）' | '】' | '》' | '」' | '』' | '〉' | '〕' | '〞' | '’' | '”' | '］' | '｝' => {
            CharClass::ClosePunct
        }
        '，' | '。' | '、' | '．' | '｡' | '､' => CharClass::CommaPeriod,
        '；' | '：' | '！' | '？' => CharClass::StopPunct,
        '·' | '・' | '•' => CharClass::MiddleDot,
        '—' | '…' | '―' | '‥' => CharClass::Inseparable,
        c if is_cjk_ideograph_or_kana(c) => CharClass::Ideograph,
        c if c.is_alphanumeric() => CharClass::WesternWord,
        _ => CharClass::Other,
    }
}

pub fn is_cjk_ideograph_or_kana(ch: char) -> bool {
    let cp = ch as u32;
    matches!(
        cp,
        0x3040..=0x309F // Hiragana
        | 0x30A0..=0x30FF // Katakana
        | 0x31F0..=0x31FF // Katakana Phonetic Extensions
        | 0x3400..=0x4DBF // CJK Unified Ideographs Extension A
        | 0x4E00..=0x9FFF // CJK Unified Ideographs
        | 0xAC00..=0xD7AF // Hangul Syllables
        | 0xF900..=0xFAFF // CJK Compatibility Ideographs
        | 0x20000..=0x2EBEF // CJK Extensions B-F
    )
}

pub fn is_cjk_class(class: CharClass) -> bool {
    matches!(
        class,
        CharClass::Ideograph
            | CharClass::OpenPunct
            | CharClass::ClosePunct
            | CharClass::CommaPeriod
            | CharClass::StopPunct
            | CharClass::MiddleDot
            | CharClass::Inseparable
    )
}

/// CLReq 避头禁则 (prohibited at the start of a line).
pub fn forbid_line_start(class: CharClass) -> bool {
    matches!(
        class,
        CharClass::ClosePunct
            | CharClass::CommaPeriod
            | CharClass::StopPunct
            | CharClass::MiddleDot
    )
}

/// CLReq 避尾禁则 (prohibited at the end of a line).
pub fn forbid_line_end(class: CharClass) -> bool {
    matches!(class, CharClass::OpenPunct)
}

/// Punctuation eligible for optical hanging into the right margin (`hanging-punctuation: last`).
pub fn can_hang_at_line_end(class: CharClass) -> bool {
    matches!(class, CharClass::CommaPeriod | CharClass::ClosePunct)
}

/// Punctuation whose leading half-em blank can be trimmed at line start.
pub fn can_trim_at_line_start(class: CharClass) -> bool {
    matches!(class, CharClass::OpenPunct)
}

/// Consecutive CJK punctuation compression factor (fraction of 1em to compress) per CLReq / `text-spacing-trim: trim-adjacent`.
pub fn consecutive_punct_compression_em(prev: CharClass, next: CharClass) -> f32 {
    match (prev, next) {
        // 》， ”。 』、
        (CharClass::ClosePunct, CharClass::CommaPeriod | CharClass::StopPunct) => 0.45,
        // ，《 。「 、（
        (CharClass::CommaPeriod | CharClass::StopPunct, CharClass::OpenPunct) => 0.45,
        // 》《 ）（ 』「
        (CharClass::ClosePunct, CharClass::OpenPunct) => 0.45,
        // 《（ 「『
        (CharClass::OpenPunct, CharClass::OpenPunct) => 0.42,
        // 》） 』」
        (CharClass::ClosePunct, CharClass::ClosePunct) => 0.42,
        // ！？ followed by closing bracket
        (CharClass::StopPunct, CharClass::ClosePunct) => 0.35,
        // Middle dot next to brackets
        (CharClass::MiddleDot, CharClass::OpenPunct)
        | (CharClass::ClosePunct, CharClass::MiddleDot) => 0.25,
        _ => 0.0,
    }
}
