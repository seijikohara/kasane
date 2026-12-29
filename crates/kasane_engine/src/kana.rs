//! かなの文字種の変換。
//!
//! ```
//! use kasane_engine::kana;
//!
//! assert_eq!(kana::to_katakana("かさね"), "カサネ");
//! assert_eq!(kana::to_hiragana("カサネ"), "かさね");
//! assert_eq!(kana::to_half_width_katakana("がっこう"), "ｶﾞｯｺｳ");
//! assert!(kana::is_hiragana('か'));
//! ```

/// ひらがなとカタカナの符号位置の差。
const KATAKANA_OFFSET: u32 = 0x60;

/// 濁点と半濁点を分離しない、全角カタカナと半角カタカナの対応。
const HALF_WIDTH_KATAKANA: &[(char, &str)] = &[
    ('。', "｡"),
    ('「', "｢"),
    ('」', "｣"),
    ('、', "､"),
    ('・', "･"),
    ('ー', "ｰ"),
    ('ァ', "ｧ"),
    ('ィ', "ｨ"),
    ('ゥ', "ｩ"),
    ('ェ', "ｪ"),
    ('ォ', "ｫ"),
    ('ャ', "ｬ"),
    ('ュ', "ｭ"),
    ('ョ', "ｮ"),
    ('ッ', "ｯ"),
    ('ア', "ｱ"),
    ('イ', "ｲ"),
    ('ウ', "ｳ"),
    ('エ', "ｴ"),
    ('オ', "ｵ"),
    ('カ', "ｶ"),
    ('キ', "ｷ"),
    ('ク', "ｸ"),
    ('ケ', "ｹ"),
    ('コ', "ｺ"),
    ('サ', "ｻ"),
    ('シ', "ｼ"),
    ('ス', "ｽ"),
    ('セ', "ｾ"),
    ('ソ', "ｿ"),
    ('タ', "ﾀ"),
    ('チ', "ﾁ"),
    ('ツ', "ﾂ"),
    ('テ', "ﾃ"),
    ('ト', "ﾄ"),
    ('ナ', "ﾅ"),
    ('ニ', "ﾆ"),
    ('ヌ', "ﾇ"),
    ('ネ', "ﾈ"),
    ('ノ', "ﾉ"),
    ('ハ', "ﾊ"),
    ('ヒ', "ﾋ"),
    ('フ', "ﾌ"),
    ('ヘ', "ﾍ"),
    ('ホ', "ﾎ"),
    ('マ', "ﾏ"),
    ('ミ', "ﾐ"),
    ('ム', "ﾑ"),
    ('メ', "ﾒ"),
    ('モ', "ﾓ"),
    ('ヤ', "ﾔ"),
    ('ユ', "ﾕ"),
    ('ヨ', "ﾖ"),
    ('ラ', "ﾗ"),
    ('リ', "ﾘ"),
    ('ル', "ﾙ"),
    ('レ', "ﾚ"),
    ('ロ', "ﾛ"),
    ('ワ', "ﾜ"),
    ('ヲ', "ｦ"),
    ('ン', "ﾝ"),
    ('ヴ', "ｳﾞ"),
    ('ガ', "ｶﾞ"),
    ('ギ', "ｷﾞ"),
    ('グ', "ｸﾞ"),
    ('ゲ', "ｹﾞ"),
    ('ゴ', "ｺﾞ"),
    ('ザ', "ｻﾞ"),
    ('ジ', "ｼﾞ"),
    ('ズ', "ｽﾞ"),
    ('ゼ', "ｾﾞ"),
    ('ゾ', "ｿﾞ"),
    ('ダ', "ﾀﾞ"),
    ('ヂ', "ﾁﾞ"),
    ('ヅ', "ﾂﾞ"),
    ('デ', "ﾃﾞ"),
    ('ド', "ﾄﾞ"),
    ('バ', "ﾊﾞ"),
    ('ビ', "ﾋﾞ"),
    ('ブ', "ﾌﾞ"),
    ('ベ', "ﾍﾞ"),
    ('ボ', "ﾎﾞ"),
    ('パ', "ﾊﾟ"),
    ('ピ', "ﾋﾟ"),
    ('プ', "ﾌﾟ"),
    ('ペ', "ﾍﾟ"),
    ('ポ', "ﾎﾟ"),
];

/// 漢字かどうかを返す。「々」「〆」「〇」を含む。
///
/// ```
/// use kasane_engine::kana::is_kanji;
///
/// assert!("重々".chars().all(is_kanji));
/// assert!(!"かさねー2a".chars().any(is_kanji));
/// ```
#[must_use]
pub const fn is_kanji(character: char) -> bool {
    matches!(
        character,
        '々'..='〇'
            // 拡張 A と、基本の範囲。
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            // 互換漢字。
            | '\u{F900}'..='\u{FAFF}'
            // 拡張 B 以降。
            | '\u{20000}'..='\u{3FFFF}'
    )
}

/// ひらがなをカタカナへ変換する。他の文字は変わらない。
///
/// ```
/// assert_eq!(kasane_engine::kana::to_katakana("かさね"), "カサネ");
/// ```
#[must_use]
pub fn to_katakana(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            'ぁ'..='ゖ' | 'ゝ' | 'ゞ' => {
                char::from_u32(u32::from(character) + KATAKANA_OFFSET).unwrap_or(character)
            }
            _ => character,
        })
        .collect()
}

/// カタカナをひらがなへ変換する。他の文字は変わらない。
///
/// ```
/// assert_eq!(kasane_engine::kana::to_hiragana("カサネ"), "かさね");
/// ```
#[must_use]
pub fn to_hiragana(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            'ァ'..='ヶ' | 'ヽ' | 'ヾ' => {
                char::from_u32(u32::from(character) - KATAKANA_OFFSET).unwrap_or(character)
            }
            _ => character,
        })
        .collect()
}

/// ひらがなとカタカナを半角カタカナへ変換する。他の文字は変わらない。
///
/// ```
/// assert_eq!(kasane_engine::kana::to_half_width_katakana("がくせい"), "ｶﾞｸｾｲ");
/// ```
#[must_use]
pub fn to_half_width_katakana(text: &str) -> String {
    let mut converted = String::new();
    for character in to_katakana(text).chars() {
        match HALF_WIDTH_KATAKANA
            .iter()
            .find(|(full, _)| *full == character)
        {
            Some((_, half)) => converted.push_str(half),
            None => converted.push(character),
        }
    }
    converted
}

/// ひらがなまたは長音記号かどうかを返す。
#[must_use]
pub const fn is_hiragana(character: char) -> bool {
    matches!(character, 'ぁ'..='ゖ' | 'ー')
}
