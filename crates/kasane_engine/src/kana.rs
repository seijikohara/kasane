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

/// 半角カタカナを全角カタカナへ変換する。他の文字は変わらない。
///
/// ```
/// assert_eq!(kasane_engine::kana::to_full_width_katakana("ｶﾞｸｾｲ"), "ガクセイ");
/// ```
#[must_use]
pub fn to_full_width_katakana(text: &str) -> String {
    let mut converted = String::new();
    let mut rest = text;
    while let Some(character) = rest.chars().next() {
        // 濁点と半濁点を含む対応を優先する。
        let (full, length) = HALF_WIDTH_KATAKANA
            .iter()
            .filter(|(_, half)| rest.starts_with(half))
            .max_by_key(|(_, half)| half.len())
            .map_or_else(
                || (character, character.len_utf8()),
                |(full, half)| (*full, half.len()),
            );
        converted.push(full);
        rest = &rest[length..];
    }
    converted
}

/// 濁点を付けたひらがなを返す。濁点の付かない文字では `None` を返す。
pub(crate) const fn with_dakuten(character: char) -> Option<char> {
    Some(match character {
        'う' => 'ゔ',
        'か' => 'が',
        'き' => 'ぎ',
        'く' => 'ぐ',
        'け' => 'げ',
        'こ' => 'ご',
        'さ' => 'ざ',
        'し' => 'じ',
        'す' => 'ず',
        'せ' => 'ぜ',
        'そ' => 'ぞ',
        'た' => 'だ',
        'ち' => 'ぢ',
        'つ' => 'づ',
        'て' => 'で',
        'と' => 'ど',
        'は' => 'ば',
        'ひ' => 'び',
        'ふ' => 'ぶ',
        'へ' => 'べ',
        'ほ' => 'ぼ',
        _ => return None,
    })
}

/// 半濁点を付けたひらがなを返す。半濁点の付かない文字では `None` を返す。
pub(crate) const fn with_handakuten(character: char) -> Option<char> {
    Some(match character {
        'は' => 'ぱ',
        'ひ' => 'ぴ',
        'ふ' => 'ぷ',
        'へ' => 'ぺ',
        'ほ' => 'ぽ',
        _ => return None,
    })
}

/// ひらがなまたは長音記号かどうかを返す。
#[must_use]
pub const fn is_hiragana(character: char) -> bool {
    matches!(character, 'ぁ'..='ゖ' | 'ー')
}

/// ひらがな、カタカナ、漢字のいずれかを 1 文字でも含む場合に `true` を返す。長音記号と句読点は、
/// 文字として数えない。
pub(crate) fn contains_japanese(text: &str) -> bool {
    text.chars().any(|character| {
        matches!(
            character,
            'ぁ'..='ゖ' | 'ァ'..='ヺ' | 'ｦ'..='ｯ' | 'ｱ'..='ﾝ'
            // 漢字。拡張した範囲と、互換漢字を含む。
            | '々' | '〇' | '㐀'..='䶿' | '一'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}'
            | '\u{20000}'..='\u{3FFFF}'
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_japanese_characters() {
        for text in ["か", "ヴ", "ｶ", "漢", "𠮷", "getの", "々"] {
            assert!(contains_japanese(text), "{text}");
        }
        for text in ["", "get", "Ａ１", "ー", "ｰ", "・、。「」", "é", "😀"] {
            assert!(!contains_japanese(text), "{text}");
        }
    }
}
