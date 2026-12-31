//! macOS の単語の解析による、読みの推定。
//!
//! 変換し直す文字列のうち、Kasane の辞書にない部分に使う。解析は Mac の中で終わる。

use kasane_engine::kana::is_hiragana;
use objc2_core_foundation::{
    CFLocale, CFRange, CFString, CFStringTokenizer, CFStringTokenizerTokenType,
    kCFStringTokenizerAttributeLatinTranscription, kCFStringTokenizerUnitWordBoundary,
};
use objc2_foundation::{NSString, NSStringTransformLatinToHiragana};

use super::client::to_text;

/// 解析に使う言語。指定しない場合、漢字だけの文字列を中国語と判断することがある。
const LANGUAGE: &str = "ja";

/// 漢字などの文字列の、ひらがなの読みを返す。読みの分からない部分がある場合は `None` を返す。
pub(super) fn read(text: &str) -> Option<String> {
    let string = CFString::from_str(text);
    let locale = CFLocale::new(None, Some(&CFString::from_str(LANGUAGE)));
    let range = CFRange {
        location: 0,
        length: string.length(),
    };
    // 文字を漏らさずに調べるため、記号も単語として返す単位を使う。
    let options =
        kCFStringTokenizerUnitWordBoundary | kCFStringTokenizerAttributeLatinTranscription;
    // SAFETY: 範囲は文字列の全体である。割り当ての方法と言語は、`None` を指定できる。
    let tokenizer =
        unsafe { CFStringTokenizer::new(None, Some(&string), range, options, locale.as_deref()) }?;
    let mut reading = String::new();
    while tokenizer.advance_to_next_token() != CFStringTokenizerTokenType::None {
        let spelling = tokenizer
            .current_token_attribute(kCFStringTokenizerAttributeLatinTranscription)?
            .downcast::<CFString>()
            .ok()?;
        reading.push_str(&hiragana(&spelling.to_string())?);
    }
    // 記号と絵文字は、読みのない文字のまま残る。
    Some(reading).filter(|reading| !reading.is_empty() && reading.chars().all(is_hiragana))
}

/// ローマ字の綴りを、ひらがなに変える。
fn hiragana(spelling: &str) -> Option<String> {
    // SAFETY: Foundation が定義する定数である。
    let transform = unsafe { NSStringTransformLatinToHiragana };
    NSString::from_str(spelling)
        .stringByApplyingTransform_reverse(transform, false)
        .map(|text| to_text(&text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_kanji() {
        for (text, reading) in [
            ("東京", "とうきょう"),
            ("学校", "がっこう"),
            ("新聞", "しんぶん"),
        ] {
            assert_eq!(read(text).as_deref(), Some(reading), "{text}");
        }
    }

    #[test]
    fn reports_a_text_without_a_reading() {
        for text in ["", "😀", "鱻", "東京😀", "※"] {
            assert_eq!(read(text), None, "{text}");
        }
    }
}
