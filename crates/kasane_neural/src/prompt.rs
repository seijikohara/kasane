//! zenz に渡す文字列の作成。
//!
//! zenz v3 は、私用領域の文字を区切りに使う。形式は次のとおりである。
//!
//! ```text
//! <左文脈の印>左文脈<入力の印>カタカナの読み<出力の印>表記
//! ```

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
    text.chars()
        .filter(|character| !matches!(character, '\n' | '\r' | '\u{EE00}'..='\u{EE0F}'))
        .map(|character| {
            if character == ' ' {
                '\u{3000}'
            } else {
                character
            }
        })
        .collect()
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
    fn removes_separators_from_the_text() {
        assert_eq!(normalize("a b\u{EE01}\nc"), "a\u{3000}bc");
    }
}
