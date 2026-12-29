//! zenz に渡す文字列の作成。
//!
//! zenz v3 は、私用領域の文字を区切りに使う。形式は次のとおりである。
//!
//! ```text
//! <左文脈の印>左文脈<入力の印>カタカナの読み<出力の印>表記
//! ```

use std::ops::Range;

use kasane_engine::kana;

const INPUT: char = '\u{EE00}';
const OUTPUT: char = '\u{EE01}';
const LEFT_CONTEXT: char = '\u{EE02}';
/// モデルに渡す左文脈の最大の文字数。
const MAX_CONTEXT_LENGTH: usize = 40;

/// 出力の印までの文字列を作る。
pub(crate) fn build(reading: &str, left_context: &str) -> String {
    let mut prompt = String::new();
    let context = normalize(left_context);
    let excess = context.chars().count().saturating_sub(MAX_CONTEXT_LENGTH);
    if !context.is_empty() {
        prompt.push(LEFT_CONTEXT);
        prompt.extend(context.chars().skip(excess));
    }
    prompt.push(INPUT);
    prompt.push_str(&normalize(&kana::to_katakana(reading)));
    prompt.push(OUTPUT);
    prompt
}

/// モデルが学習していない空白と、形式の区切りに使う文字を取り除く。
pub(crate) fn normalize(text: &str) -> String {
    text.chars().filter_map(normalize_character).collect()
}

/// モデルに渡す文字を返す。取り除く文字では `None` を返す。
const fn normalize_character(character: char) -> Option<char> {
    match character {
        '\n' | '\r' | '\u{EE00}'..='\u{EE0F}' => None,
        ' ' => Some('\u{3000}'),
        _ => Some(character),
    }
}

/// `text` の中の範囲(バイト)を、[`normalize`] の結果の中の範囲に変える。
pub(crate) fn normalized_range(text: &str, range: &Range<usize>) -> Range<usize> {
    let position = |end: usize| normalize(&text[..end]).len();
    position(range.start)..position(range.end)
}

/// モデルが返した `prefix` のうち、`candidate` と一致する部分を元の文字に戻す。
///
/// 変換器は、辞書の表記と比べて経路を探すためである。
pub(crate) fn restore(prefix: &str, candidate: &str) -> String {
    let mut restored = String::new();
    let mut rest = prefix.chars().peekable();
    for character in candidate.chars() {
        if rest.peek().is_none() {
            break;
        }
        if let Some(normalized) = normalize_character(character)
            && rest.next_if_eq(&normalized).is_none()
        {
            break;
        }
        restored.push(character);
    }
    restored.extend(rest);
    restored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omits_an_empty_context() {
        assert_eq!(build("きょう", ""), "\u{EE00}キョウ\u{EE01}");
        assert_eq!(build("きょう", "\n"), "\u{EE00}キョウ\u{EE01}");
    }

    #[test]
    fn keeps_the_end_of_a_long_context() {
        let context = format!("最初{}", "あ".repeat(MAX_CONTEXT_LENGTH));
        assert_eq!(
            build("a", &context),
            format!(
                "\u{EE02}{}\u{EE00}a\u{EE01}",
                "あ".repeat(MAX_CONTEXT_LENGTH)
            )
        );
    }

    #[test]
    fn restores_the_characters_of_the_candidate() {
        let candidate = "Kasane IMEの漢字";
        assert_eq!(normalize(candidate), "Kasane\u{3000}IMEの漢字");
        let prefix = "Kasane\u{3000}IMEの感";
        assert_eq!(restore(prefix, candidate), "Kasane IMEの感");
        assert_eq!(restore("Kasane", candidate), "Kasane");
        assert_eq!(restore("別", candidate), "別");
        assert_eq!(restore("", candidate), "");
    }

    #[test]
    fn moves_a_range_to_the_normalized_text() {
        let candidate = "a b漢";
        assert_eq!(normalized_range(candidate, &(2..6)), 4..8);
    }

    #[test]
    fn removes_separators_from_the_text() {
        assert_eq!(normalize("a b\u{EE01}\nc"), "a\u{3000}bc");
    }
}
