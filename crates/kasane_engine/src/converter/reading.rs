//! 確定した文字列からの、読みの推定。
//!
//! 文字列に含まれる単語を、辞書、ユーザー辞書、学習履歴から集め、変換と同じコストで最良の列を
//! 選ぶ。変換とは、読みと表記の役割が逆になる。

use std::ops::Range;

use super::{Conversion, Converter, PersonalWords};
use crate::{
    composition::half_width,
    kana,
    lattice::{
        Constraint, ExtraWord, ExtraWords as _, Lattice, Path, PathWord, Surroundings,
        UNKNOWN_CHARACTER_COST,
    },
    user_dictionary::is_typed,
};

impl Converter {
    /// 確定した文字列を、読みのある変換結果に戻す。表記は `text` と一致する。
    ///
    /// 辞書にない部分の読みは、`read` で求める。`read` は、読みが分からない場合に `None` を
    /// 返す。読みが分からない部分が残る場合と、`text` が空白、改行、またはキーで入力できない
    /// 記号を含む場合は、`None` を返す。
    ///
    /// 辞書のすべての単語を調べるため、キー入力のたびに呼び出さない。
    ///
    /// # Examples
    ///
    /// ```
    /// use kasane_engine::converter::Converter;
    /// # use kasane_engine::dictionary::{Dictionary, PosId, builder::DictionaryBuilder};
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let noun = PosId::new(1);
    /// # let mut builder = DictionaryBuilder::new(2);
    /// # for (reading, cost, surface) in [("かんじ", 100, "漢字"), ("は", 100, "は")] {
    /// #     builder.add_word(reading, noun, noun, cost, surface)?;
    /// # }
    /// # let converter = Converter::new(Dictionary::new(builder.build()?)?);
    /// let unknown = |_: &str| None;
    /// let conversion = converter.restore("漢字は", &unknown).ok_or("読みがない")?;
    /// assert_eq!(conversion.reading(), "かんじは");
    /// assert_eq!(conversion.surface(), "漢字は");
    ///
    /// assert_eq!(converter.restore("鱻", &unknown), None);
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn restore(&self, text: &str, read: &dyn Fn(&str) -> Option<String>) -> Option<Conversion> {
        // 空白と改行を失わないように、読みを調べる前に除く。
        if text.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return None;
        }
        let words = self.words_in(text);
        let path = Lattice::from_words(&self.dictionary, text, words)
            .best_path(Surroundings::SENTENCE, Constraint::default())?;
        let (path, reading) = exchange(&path, text, read)?;
        Some(self.split_into_segments(&path, &reading))
    }

    /// `text` の中の範囲と、表記が範囲に一致する単語を返す。単語の表記には、読みを入れる。
    fn words_in(&self, text: &str) -> Vec<(Range<usize>, ExtraWord)> {
        let mut words: Vec<_> = self
            .dictionary
            .words_in(text)
            .into_iter()
            .map(|(range, reading, word)| {
                let word = ExtraWord {
                    left: word.left,
                    right: word.right,
                    cost: i32::from(word.cost),
                    surface: reading,
                    is_preferred: false,
                };
                (range, word)
            })
            .collect();
        words.extend(personal_words_in(&self.personal_words(), text));
        let noun = self.dictionary.special_pos().noun;
        words.extend(unknown_words_in(text).map(|(range, reading)| {
            let word = ExtraWord {
                left: noun,
                right: noun,
                cost: UNKNOWN_CHARACTER_COST,
                surface: reading,
                is_preferred: false,
            };
            (range, word)
        }));
        words
    }
}

/// ユーザー辞書と学習履歴にある単語を返す。
fn personal_words_in(words: &PersonalWords<'_>, text: &str) -> Vec<(Range<usize>, ExtraWord)> {
    let registered = words.user_dictionary.words().iter();
    let learned = words.history.iter().filter(|entry| !entry.is_phrase());
    registered
        .map(|word| (word.reading(), word.surface()))
        .chain(learned.map(|entry| (entry.reading(), entry.surface())))
        .filter(|(reading, surface)| text.contains(surface) && reading.chars().all(is_typed))
        .flat_map(|(reading, surface)| {
            let found = words.lookup(reading).into_iter();
            found
                .filter(move |word| word.surface == surface)
                .flat_map(move |word| {
                    text.match_indices(surface).map(move |(start, _)| {
                        let word = ExtraWord {
                            surface: reading.to_owned(),
                            ..word.clone()
                        };
                        (start..start + surface.len(), word)
                    })
                })
        })
        .collect()
}

/// 辞書にない文字列の範囲と読みを返す。かなの読みは文字から決まる。ほかの文字の読みは、分からない
/// ことを表す空の文字列にする。キーで入力できる記号、数字、英字を含めない。
fn unknown_words_in(text: &str) -> impl Iterator<Item = (Range<usize>, String)> {
    let is_katakana = |character: char| matches!(character, 'ァ'..='ヶ' | 'ー' | 'ｦ'..='ﾟ');
    text.char_indices().flat_map(move |(start, first)| {
        let rest = &text[start..];
        let mut lengths = Vec::new();
        if kana::is_hiragana(first) || !is_typed(first) {
            lengths.push(first.len_utf8());
        }
        // 「クラウド」の途中から始まる単語を作らない。
        if is_katakana(first) && !text[..start].ends_with(is_katakana) {
            let run = rest.find(|character| !is_katakana(character));
            lengths.push(run.unwrap_or(rest.len()));
        }
        lengths.into_iter().map(move |length| {
            let reading = kana::to_hiragana(&kana::to_full_width_katakana(&rest[..length]));
            let is_known = reading.chars().all(kana::is_hiragana);
            let reading = if is_known { reading } else { String::new() };
            (start..start + length, reading)
        })
    })
}

/// 表記の列を読みの列に変え、読みの全体と共に返す。読みの分からない部分がある場合は `None` を
/// 返す。
fn exchange(
    path: &Path,
    text: &str,
    read: &dyn Fn(&str) -> Option<String>,
) -> Option<(Path, String)> {
    let is_unknown = |word: &PathWord| word.surface.is_empty();
    let mut reading = String::new();
    let mut words = Vec::new();
    // 続けて読みの分からない文字は、合わせて 1 つの単語として調べる。
    for group in path
        .words
        .chunk_by(|left, right| is_unknown(left) && is_unknown(right))
    {
        let (first, last) = (group.first()?, group.last()?);
        let surface = &text[first.range.start..last.range.end];
        let start = reading.len();
        if is_unknown(first) {
            reading.push_str(&kana::to_hiragana(&read(surface)?));
        } else {
            reading.extend(first.surface.chars().map(typed_character));
        }
        if start == reading.len() || !reading[start..].chars().all(is_typed) {
            return None;
        }
        words.push(PathWord {
            range: start..reading.len(),
            left: first.left,
            right: last.right,
            surface: surface.to_owned(),
            is_preferred: first.is_preferred,
        });
    }
    let path = Path {
        words,
        cost: path.cost,
    };
    Some((path, reading))
}

/// 全角の英字と数字を、キーで入力する文字に直す。
fn typed_character(character: char) -> char {
    let typed = half_width(character);
    if typed.is_ascii_alphanumeric() {
        typed
    } else {
        character
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        converter::Segment,
        dictionary::{Dictionary, PosId, SpecialPos, builder::DictionaryBuilder},
        user_dictionary::{UserDictionary, UserWord, WordClass},
    };

    const NOUN: PosId = PosId::new(1);
    const PARTICLE: PosId = PosId::new(2);

    fn converter() -> Converter {
        let mut builder = DictionaryBuilder::new(3);
        for (reading, id, cost, surface) in [
            ("きょう", NOUN, 1_000, "今日"),
            ("こんにち", NOUN, 3_000, "今日"),
            ("いま", NOUN, 2_000, "今"),
            ("ひ", NOUN, 2_000, "日"),
            ("は", PARTICLE, 100, "は"),
            ("ねん", NOUN, 1_000, "年"),
            ("ぱん", NOUN, 1_000, "パン"),
        ] {
            builder.add_word(reading, id, id, cost, surface).unwrap();
        }
        builder.set_boundary(PARTICLE, NOUN).unwrap();
        builder
            .set_special_pos(SpecialPos {
                noun: NOUN,
                number: NOUN,
                symbol: NOUN,
                ..SpecialPos::default()
            })
            .unwrap();
        Converter::new(Dictionary::new(builder.build().unwrap()).unwrap())
    }

    fn read(text: &str) -> Option<String> {
        (text == "鱻鱻").then(|| "センセン".to_owned())
    }

    #[track_caller]
    fn assert_restored(converter: &Converter, text: &str, reading: &str) {
        let conversion = converter.restore(text, &read).unwrap();
        assert_eq!(conversion.reading(), reading);
        assert_eq!(conversion.surface(), text);
    }

    #[test]
    fn chooses_the_most_likely_reading() {
        let converter = converter();
        assert_restored(&converter, "今日は", "きょうは");
        assert_restored(&converter, "パンは今", "ぱんはいま");
        let segments = converter.restore("今日はパン", &read).unwrap().segments;
        let surfaces: Vec<&str> = segments.iter().map(|s| s.surface.as_str()).collect();
        assert_eq!(surfaces, ["今日は", "パン"]);
    }

    #[test]
    fn reads_characters_outside_the_dictionary() {
        let converter = converter();
        assert_restored(&converter, "クラウドは", "くらうどは");
        assert_restored(&converter, "ｶﾞｸは", "がくは");
        assert_restored(&converter, "２０２６年", "2026ねん");
        assert_restored(&converter, "「Rust」は、", "「Rust」は、");
        // 辞書にない漢字の読みは、続けて調べる。
        assert_restored(&converter, "今日は鱻鱻", "きょうはせんせん");
        assert_eq!(converter.restore("鱻", &read), None);
    }

    #[test]
    fn prefers_the_words_of_the_user() {
        let converter = converter();
        converter.learn(&[Segment::chosen("こんにち", "今日")]);
        assert_restored(&converter, "今日は", "こんにちは");

        let mut dictionary = UserDictionary::new();
        dictionary.add(UserWord::new("さかな", "鱻", WordClass::Noun).unwrap());
        converter.set_user_dictionary(dictionary);
        assert_restored(&converter, "鱻は鱻", "さかなはさかな");
    }
}
