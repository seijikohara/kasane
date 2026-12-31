//! ユーザーが登録した単語。
//!
//! ファイルは、読み、表記、品詞、注釈の順に並ぶタブ区切りの形式である。Google 日本語
//! 入力と Mozc の書き出しと同じ形式であるため、相互に読み込める。
//!
//! ```
//! use kasane_engine::user_dictionary::{UserDictionary, UserWord, WordClass, WordError};
//!
//! # fn main() -> Result<(), WordError> {
//! let mut dictionary = UserDictionary::new();
//! let word = UserWord::new("カサネ", "Kasane", WordClass::ProperNoun)?;
//! assert_eq!(word.reading(), "かさね");
//! assert!(dictionary.add(word.clone()));
//! // 同じ読みと表記の単語は、1 件だけ登録できる。
//! assert!(!dictionary.add(word));
//!
//! let read: UserDictionary = dictionary.to_string().parse().unwrap_or_default();
//! assert_eq!(read, dictionary);
//! # Ok(())
//! # }
//! ```

use std::{
    collections::{HashMap, HashSet},
    fmt,
    str::FromStr,
};

use thiserror::Error;

use crate::{
    composition::{Composition, TextStyle, half_width, without_style},
    dictionary::{PosId, SpecialPos},
    kana,
    lattice::ExtraWord,
};

/// 登録した単語のコスト。主辞書の同じ読みの単語より優先する大きさである。
const WORD_COST: i32 = 1_500;
/// 短い読みの単語のコスト。文の途中の助詞などに一致するため、優先の度合いを下げる。
const SHORT_WORD_COST: i32 = 5_000;
/// 短い読みとして扱う最大の文字数。
const SHORT_READING_LENGTH: usize = 2;

/// ファイルで注釈の行を表す、行の先頭の記号。
const COMMENT_MARKS: [char; 2] = ['#', '!'];

/// 登録した単語の品詞。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WordClass {
    /// 固有名詞
    #[default]
    ProperNoun,
    /// 名詞
    Noun,
    /// 「する」が続く名詞
    VerbalNoun,
    /// 姓
    FamilyName,
    /// 名
    GivenName,
    /// 地名
    Place,
    /// 組織
    Organization,
    /// 副詞
    Adverb,
    /// 短縮よみ
    Abbreviation,
}

impl WordClass {
    /// 選択できる品詞の一覧。
    pub const ALL: [Self; 9] = [
        Self::ProperNoun,
        Self::Noun,
        Self::VerbalNoun,
        Self::FamilyName,
        Self::GivenName,
        Self::Place,
        Self::Organization,
        Self::Adverb,
        Self::Abbreviation,
    ];

    /// ファイルと画面で使う名前を返す。
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::ProperNoun => "固有名詞",
            Self::Noun => "名詞",
            Self::VerbalNoun => "名詞サ変",
            Self::FamilyName => "姓",
            Self::GivenName => "名",
            Self::Place => "地名",
            Self::Organization => "組織",
            Self::Adverb => "副詞",
            Self::Abbreviation => "短縮よみ",
        }
    }

    /// 他の IME の品詞名を、最も近い品詞へ変換する。
    fn from_label(label: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|class| class.label() == label)
            .unwrap_or(match label {
                "人名" => Self::ProperNoun,
                _ => Self::Noun,
            })
    }

    const fn pos(self, special: SpecialPos) -> PosId {
        match self {
            Self::ProperNoun => special.proper_noun,
            Self::Noun | Self::Abbreviation => special.noun,
            Self::VerbalNoun => special.verbal_noun,
            Self::FamilyName => special.family_name,
            Self::GivenName => special.given_name,
            Self::Place => special.place,
            Self::Organization => special.organization,
            Self::Adverb => special.adverb,
        }
    }
}

/// ユーザーが登録した単語。
///
/// 読みと表記は空にならない。読み、表記、注釈は、ファイルの区切りであるタブと改行を含まない。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct UserWord {
    reading: String,
    surface: String,
    class: WordClass,
    comment: String,
}

/// 登録できない単語の理由。
#[derive(Clone, Copy, Debug, Error, PartialEq, Eq, Hash)]
pub enum WordError {
    /// 読みがない。
    #[error("読みを入力する必要がある")]
    MissingReading,
    /// 読みに、キーで入力できない文字が含まれる。
    #[error("読みに「{0}」を使えない。ひらがなで入力する必要がある")]
    UnusableCharacter(char),
    /// 表記がない。
    #[error("単語を入力する必要がある")]
    MissingSurface,
    /// タブまたは改行が含まれる。
    #[error("タブと改行を使えない")]
    ControlCharacter,
}

impl UserWord {
    /// 単語を作る。
    ///
    /// 読みは、キーで入力した時の文字列に直す。カタカナとローマ字はひらがなに、記号は既定の
    /// 表記に変え、空白は取り除く。
    ///
    /// # Errors
    ///
    /// 次のいずれかに該当する場合にエラーを返す。
    ///
    /// - 読みまたは表記が空である。
    /// - 読みが、漢字などの、キーで入力できない文字を含む。
    /// - 読みまたは表記が制御文字を含む。
    pub fn new(reading: &str, surface: &str, class: WordClass) -> Result<Self, WordError> {
        let word = Self::with_any_reading(&typed(reading), surface, class)?;
        if let Some(character) = word.reading.chars().find(|&character| !is_typed(character)) {
            return Err(WordError::UnusableCharacter(character));
        }
        Ok(word)
    }

    /// 注釈を変えた単語を返す。
    ///
    /// # Errors
    ///
    /// 注釈がタブまたは改行を含む場合にエラーを返す。
    pub fn with_comment(self, comment: impl Into<String>) -> Result<Self, WordError> {
        let comment = comment.into();
        if comment.contains(['\t', '\n']) {
            return Err(WordError::ControlCharacter);
        }
        Ok(Self { comment, ..self })
    }

    /// ひらがなの読みを返す。
    #[must_use]
    pub fn reading(&self) -> &str {
        &self.reading
    }

    /// 表記を返す。
    #[must_use]
    pub fn surface(&self) -> &str {
        &self.surface
    }

    /// 品詞を返す。
    #[must_use]
    pub const fn class(&self) -> WordClass {
        self.class
    }

    /// 注釈を返す。
    #[must_use]
    pub fn comment(&self) -> &str {
        &self.comment
    }

    /// 読みの文字の種類を調べずに、単語を作る。
    fn with_any_reading(reading: &str, surface: &str, class: WordClass) -> Result<Self, WordError> {
        let reading = kana::to_hiragana(reading.trim());
        let surface = surface.trim().to_owned();
        if reading.is_empty() {
            return Err(WordError::MissingReading);
        }
        if surface.is_empty() {
            return Err(WordError::MissingSurface);
        }
        if reading.chars().chain(surface.chars()).any(char::is_control) {
            return Err(WordError::ControlCharacter);
        }
        Ok(Self {
            reading,
            surface,
            class,
            comment: String::new(),
        })
    }

    /// 読みと表記が一致するかどうかを返す。記号と数字の幅の違いは無視する。
    fn matches(&self, reading: &str, surface: &str) -> bool {
        self.surface == surface && without_style(&self.reading) == without_style(reading)
    }
}

/// キーで入力した時の読みを、既定の表記で返す。
fn typed(reading: &str) -> String {
    let reading = kana::to_hiragana(&kana::to_full_width_katakana(reading));
    let mut composition = Composition::new();
    for character in reading.trim().chars().map(half_width) {
        // 制御文字は、使えない文字として後で報告する。
        if character.is_whitespace() && !character.is_control() {
            continue;
        }
        if !character.is_ascii() {
            composition.end_latin();
        }
        composition.insert(character);
    }
    composition.resolve_pending();
    composition.reading(TextStyle::default())
}

/// キーで入力できる文字かどうかを返す。
pub(crate) const fn is_typed(character: char) -> bool {
    kana::is_hiragana(character)
        || character.is_ascii_graphic()
        || matches!(
            character,
            // 記号と数字の表記の設定で変わる文字。
            '！'..='～' | '、' | '。' | '・' | '「' | '」' | '〜' | '’' | '”' | '￥' | '¥'
            // `z` で始まる綴りで入力する文字。
            | '←'..='↓' | '…' | '‥' | '『' | '』'
        )
}

/// ユーザーが登録した単語の一覧。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UserDictionary {
    words: Vec<UserWord>,
    /// 表記の違いを除いた読みと、`words` の添字の対応。
    index: HashMap<String, Vec<usize>>,
    max_reading_length: usize,
}

impl UserDictionary {
    /// 単語のない辞書を作る。
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 登録した単語を返す。
    #[must_use]
    pub fn words(&self) -> &[UserWord] {
        &self.words
    }

    /// 単語を追加する。同じ読みと表記の単語がある場合は `false` を返す。
    pub fn add(&mut self, word: UserWord) -> bool {
        let key = without_style(&word.reading).into_owned();
        let indices = self.index.entry(key).or_default();
        if indices
            .iter()
            .any(|&index| self.words[index].surface == word.surface)
        {
            return false;
        }
        indices.push(self.words.len());
        self.max_reading_length = self.max_reading_length.max(word.reading.chars().count());
        self.words.push(word);
        true
    }

    /// 読みと表記が一致する単語を、同じ位置で `word` に置き換える。一致する単語がない場合は
    /// 追加する。
    ///
    /// 別の単語が `word` と同じ読みと表記を持つ場合は、変更せずに `false` を返す。
    pub fn replace(&mut self, reading: &str, surface: &str, word: UserWord) -> bool {
        let is_target = |word: &UserWord| word.matches(reading, surface);
        let is_duplicate = self
            .words
            .iter()
            .any(|other| !is_target(other) && other.matches(&word.reading, &word.surface));
        if is_duplicate {
            return false;
        }
        let mut words = std::mem::take(&mut self.words);
        match words.iter_mut().find(|word| is_target(word)) {
            Some(target) => *target = word,
            None => words.push(word),
        }
        *self = words.into_iter().collect();
        true
    }

    /// 読みと表記が一致する単語を削除する。
    pub fn remove(&mut self, reading: &str, surface: &str) {
        let mut words = std::mem::take(&mut self.words);
        words.retain(|word| !word.matches(reading, surface));
        *self = words.into_iter().collect();
    }

    fn find(&self, reading: &str, surface: &str) -> Option<&UserWord> {
        self.index
            .get(without_style(reading).as_ref())?
            .iter()
            .map(|&index| &self.words[index])
            .find(|word| word.surface == surface)
    }

    /// 差を適用する。差に含まれない単語は変更しない。
    pub fn apply(&mut self, difference: &Difference) {
        self.exchange(&difference.removed, &difference.added);
    }

    /// 適用した差を元に戻す。差に含まれない単語は変更しない。
    pub fn revert(&mut self, difference: &Difference) {
        self.exchange(&difference.added, &difference.removed);
    }

    fn exchange(&mut self, removed: &[(usize, UserWord)], added: &[(usize, UserWord)]) {
        let removed: HashSet<_> = removed
            .iter()
            .map(|(_, word)| (without_style(&word.reading), word.surface.as_str()))
            .collect();
        let mut words = std::mem::take(&mut self.words);
        words.retain(|word| {
            !removed.contains(&(without_style(&word.reading), word.surface.as_str()))
        });
        for (index, word) in added {
            words.insert((*index).min(words.len()), word.clone());
        }
        *self = words.into_iter().collect();
    }

    pub(crate) const fn max_reading_length(&self) -> usize {
        self.max_reading_length
    }

    pub(crate) fn lookup(
        &self,
        reading: &str,
        special: SpecialPos,
    ) -> impl Iterator<Item = ExtraWord> {
        let cost = if reading.chars().count() <= SHORT_READING_LENGTH {
            SHORT_WORD_COST
        } else {
            WORD_COST
        };
        self.index
            .get(without_style(reading).as_ref())
            .into_iter()
            .flatten()
            .map(move |&index| {
                let word = &self.words[index];
                let id = word.class.pos(special);
                ExtraWord {
                    left: id,
                    right: id,
                    cost,
                    surface: word.surface.clone(),
                    is_preferred: true,
                }
            })
    }
}

/// 2 つの辞書の差。
///
/// 変更を取り消す時に使う。辞書の全体を元に戻す方法と異なり、間に加わった別の変更を残す。
///
/// # Examples
///
/// ```
/// use kasane_engine::user_dictionary::{Difference, UserDictionary, UserWord, WordClass};
///
/// let mut dictionary = UserDictionary::new();
/// let before = dictionary.clone();
/// dictionary.add(UserWord::new("かさね", "襲", WordClass::Noun)?);
/// let difference = Difference::between(&before, &dictionary);
///
/// dictionary.add(UserWord::new("そら", "空", WordClass::Noun)?);
/// dictionary.revert(&difference);
/// assert_eq!(dictionary.words()[0].surface(), "空");
/// assert_eq!(dictionary.words().len(), 1);
/// # Ok::<(), kasane_engine::user_dictionary::WordError>(())
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Difference {
    /// 変更の前にだけある単語と、変更の前の位置。
    removed: Vec<(usize, UserWord)>,
    /// 変更の後にだけある単語と、変更の後の位置。
    added: Vec<(usize, UserWord)>,
}

impl Difference {
    /// `before` を `after` に変える差を求める。
    #[must_use]
    pub fn between(before: &UserDictionary, after: &UserDictionary) -> Self {
        let only_in = |words: &UserDictionary, others: &UserDictionary| {
            words
                .words
                .iter()
                .enumerate()
                .filter(|(_, word)| others.find(&word.reading, &word.surface) != Some(word))
                .map(|(index, word)| (index, word.clone()))
                .collect()
        };
        Self {
            removed: only_in(before, after),
            added: only_in(after, before),
        }
    }

    /// 変更の後にだけある単語の、変更の後の位置を、小さい順に返す。
    pub fn added_positions(&self) -> impl Iterator<Item = usize> + '_ {
        self.added.iter().map(|&(index, _)| index)
    }
}

impl Extend<UserWord> for UserDictionary {
    /// 単語を順に追加する。読みと表記が同じ単語は、最初の 1 件だけを残す。
    fn extend<I: IntoIterator<Item = UserWord>>(&mut self, words: I) {
        for word in words {
            self.add(word);
        }
    }
}

impl FromIterator<UserWord> for UserDictionary {
    /// 単語の一覧から辞書を作る。読みと表記が同じ単語は、最初の 1 件だけを残す。
    fn from_iter<I: IntoIterator<Item = UserWord>>(words: I) -> Self {
        let mut dictionary = Self::default();
        dictionary.extend(words);
        dictionary
    }
}

impl fmt::Display for UserDictionary {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for word in &self.words {
            writeln!(
                formatter,
                "{}\t{}\t{}\t{}",
                word.reading,
                word.surface,
                word.class.label(),
                word.comment
            )?;
        }
        Ok(())
    }
}

impl FromStr for UserDictionary {
    type Err = std::convert::Infallible;

    /// ファイルの内容を読む。読みまたは表記のない行と、注釈の行を無視する。
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Ok(text
            .trim_start_matches('\u{FEFF}')
            .lines()
            .filter(|line| !line.starts_with(COMMENT_MARKS))
            .filter_map(|line| {
                let mut fields = line.split('\t');
                let (reading, surface) = (fields.next()?, fields.next()?);
                let class = fields
                    .next()
                    .map_or_else(WordClass::default, WordClass::from_label);
                let comment = fields.next().unwrap_or_default();
                // 登録済みの単語を失わないように、変換に使えない読みの単語も残す。
                UserWord::with_any_reading(reading, surface, class)
                    .and_then(|word| word.with_comment(comment))
                    .ok()
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use std::iter;

    use super::*;

    #[test]
    fn keeps_one_line_per_word() {
        let word = UserWord::new("うみ", "海", WordClass::Noun).unwrap();
        for comment in ["一行目\n二行目", "うみ\t海"] {
            assert_eq!(
                word.clone().with_comment(comment),
                Err(WordError::ControlCharacter)
            );
        }
        let word = word.with_comment("青い").unwrap();
        let dictionary: UserDictionary = iter::once(word.clone()).collect();
        let read: UserDictionary = dictionary.to_string().parse().unwrap();
        assert_eq!(read.words(), [word]);
    }

    #[test]
    fn reads_and_writes_the_same_words() {
        let text = "かさね\tKasane\t固有名詞\tIME\nおせわ\tお世話になっております\t短縮よみ\t\n";
        let dictionary: UserDictionary = text.parse().unwrap();
        assert_eq!(dictionary.words().len(), 2);
        assert_eq!(dictionary.to_string(), text);
    }

    #[test]
    fn reads_the_export_of_another_input_method() {
        let text = "\u{FEFF}# 注釈\nカサネ\t重\t動詞ワ行五段\n読みだけ\n\t表記だけ\n";
        let dictionary: UserDictionary = text.parse().unwrap();
        assert_eq!(dictionary.words().len(), 1);
        assert_eq!(dictionary.words()[0].reading, "かさね");
        assert_eq!(dictionary.words()[0].class, WordClass::Noun);
    }

    #[test]
    fn ignores_a_repeated_word() {
        let word = UserWord::new("かさね", "重", WordClass::Noun).unwrap();
        let mut dictionary = UserDictionary::from_iter([word.clone()]);
        assert!(!dictionary.add(word));
        dictionary.remove("かさね", "重");
        assert!(dictionary.words().is_empty());
        assert_eq!(dictionary.max_reading_length(), 0);
    }

    #[test]
    fn rejects_incomplete_words() {
        let new = |reading, surface| UserWord::new(reading, surface, WordClass::Noun);
        assert_eq!(new(" ", "重"), Err(WordError::MissingReading));
        assert_eq!(new("かさね", ""), Err(WordError::MissingSurface));
        assert_eq!(new("か\tね", "重"), Err(WordError::ControlCharacter));
    }

    #[test]
    fn rejects_a_reading_that_cannot_be_typed() {
        let new = |reading| UserWord::new(reading, "重", WordClass::Noun);
        for (reading, character) in [
            ("重ね", '重'),
            ("佐々木", '佐'),
            ("さ〆", '〆'),
            ("𠮷だ", '𠮷'),
            ("かさね😀", '😀'),
        ] {
            assert_eq!(new(reading), Err(WordError::UnusableCharacter(character)));
        }
    }

    #[test]
    fn stores_the_reading_as_typed() {
        for (reading, expected) in [
            ("えーぴーあい2ごう", "えーぴーあい2ごう"),
            ("ｶｻﾈ", "かさね"),
            ("か さ　ね", "かさね"),
            ("kasane", "かさね"),
            ("ｋａｓａｎｅ", "かさね"),
            ("ほn", "ほん"),
            ("Ｋａｓａｎｅ", "Kasane"),
            ("USBめもりa", "USBめもりあ"),
            ("btw", "ｂｔｗ"),
            ("ら-めん", "らーめん"),
            ("か,さ/ね!", "か、さ・ね！"),
            ("２ごう", "2ごう"),
            ("1,000えん", "1,000えん"),
        ] {
            let word = UserWord::new(reading, "重", WordClass::Noun)
                .unwrap_or_else(|error| panic!("{reading}: {error}"));
            assert_eq!(word.reading, expected);
        }
    }

    #[test]
    fn finds_a_word_typed_in_any_style() {
        use crate::composition::{Punctuation, Width};
        let special = SpecialPos::default();
        for reading in ["btw", "@@", "かさね!", "か,さ", "2ごう", "~\"'\\"] {
            let word = UserWord::new(reading, "重", WordClass::Noun).unwrap();
            let dictionary = UserDictionary::from_iter([word]);
            let mut composition = Composition::new();
            reading.chars().for_each(|key| composition.insert(key));
            composition.resolve_pending();
            for (punctuation, width) in [
                (Punctuation::ToutenKuten, Width::Half),
                (Punctuation::CommaPeriod, Width::Full),
            ] {
                let typed = composition.reading(TextStyle {
                    punctuation,
                    digits: width,
                    symbols: width,
                });
                let count = dictionary.lookup(&typed, special).count();
                assert_eq!(count, 1, "{reading}: {typed}");
            }
        }
    }

    #[test]
    fn treats_readings_in_different_styles_as_the_same() {
        let text = "ｂｔｗ\tby the way\t短縮よみ\t\n";
        let mut dictionary: UserDictionary = text.parse().unwrap();
        // 読み込んだだけの単語は、書き換えない。
        assert_eq!(dictionary.to_string(), text);
        let word = |surface| UserWord {
            reading: "btw".to_owned(),
            ..UserWord::new("btw", surface, WordClass::Abbreviation).unwrap()
        };
        assert!(!dictionary.add(word("by the way")));
        assert!(dictionary.replace("btw", "by the way", word("By the way")));
        assert_eq!(dictionary.words().len(), 1);
        dictionary.remove("ｂｔｗ", "By the way");
        assert!(dictionary.words().is_empty());
    }

    #[test]
    fn keeps_a_reading_that_starts_with_a_comment_mark() {
        // 半角のまま保存すると、注釈の行になり、次の読み込みで失われる。
        for reading in ["#たぐ", " !びっくり"] {
            let word = UserWord::new(reading, "重", WordClass::Noun).unwrap();
            let dictionary = UserDictionary::from_iter([word]);
            assert_eq!(dictionary.to_string().parse(), Ok(dictionary));
        }
    }

    #[test]
    fn keeps_a_registered_word_with_a_wrong_reading() {
        let text = "重ね\t襲\t名詞\t\n";
        let dictionary: UserDictionary = text.parse().unwrap();
        assert_eq!(dictionary.to_string(), text);
    }

    #[test]
    fn replaces_a_word_in_the_same_position() {
        let word = |reading, surface| UserWord::new(reading, surface, WordClass::Noun).unwrap();
        let mut dictionary = UserDictionary::from_iter([
            word("あい", "藍"),
            word("かさね", "重"),
            word("そら", "空"),
        ]);
        assert!(dictionary.replace("あい", "藍", word("あいいろ", "藍色")));
        assert_eq!(dictionary.words()[0], word("あいいろ", "藍色"));
        assert_eq!(dictionary.max_reading_length(), 4);

        // 別の単語と同じ読みと表記には変えない。
        assert!(!dictionary.replace("かさね", "重", word("そら", "空")));
        assert_eq!(dictionary.words()[1], word("かさね", "重"));

        // 読みと表記を変えずに、品詞だけを変えられる。
        let name = UserWord::new("そら", "空", WordClass::GivenName).unwrap();
        assert!(dictionary.replace("そら", "空", name.clone()));
        assert_eq!(dictionary.words()[2], name);
    }

    #[test]
    fn reverts_a_change_without_losing_other_words() {
        let word = |reading, surface| UserWord::new(reading, surface, WordClass::Noun).unwrap();
        let before = UserDictionary::from_iter([
            word("あい", "藍"),
            word("かさね", "重"),
            word("そら", "空"),
        ]);
        let changes: [fn(&mut UserDictionary); 4] = [
            |words| words.remove("かさね", "重"),
            |words| {
                let name = UserWord::new("かさね", "重", WordClass::GivenName).unwrap();
                assert!(words.replace("かさね", "重", name));
            },
            |words| {
                let new = UserWord::new("かさなり", "重なり", WordClass::Noun).unwrap();
                assert!(words.replace("かさね", "重", new));
            },
            |words| {
                let new = |surface| UserWord::new("うみ", surface, WordClass::Noun).unwrap();
                words.extend(["海", "膿"].map(new));
            },
        ];
        for change in changes {
            let mut after = before.clone();
            change(&mut after);
            let difference = Difference::between(&before, &after);

            let mut words = after.clone();
            words.revert(&difference);
            assert_eq!(words, before);
            words.apply(&difference);
            assert_eq!(words, after);

            // 間に加わった単語を残す。
            words.add(word("やま", "山"));
            words.revert(&difference);
            assert_eq!(words.words().len(), 4);
            assert!(words.words().contains(&word("やま", "山")));
        }
        let unchanged = Difference::between(&before, &before);
        assert_eq!(unchanged, Difference::default());
    }
}
