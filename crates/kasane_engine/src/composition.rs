//! 入力中の文字列の編集。
//!
//! [`Composition`] は、入力したキーと、対応するかなの両方を保持する。両方を保持する
//! ため、入力の後からでも英字表記へ変換できる。
//!
//! ```
//! use kasane_engine::composition::{Composition, TextStyle};
//!
//! let mut composition = Composition::new();
//! for key in "kasane".chars() {
//!     composition.insert(key);
//! }
//! assert_eq!(composition.text(TextStyle::default()), "かさね");
//! assert_eq!(composition.spelling(), "kasane");
//!
//! composition.delete_backward();
//! assert_eq!(composition.text(TextStyle::default()), "かさ");
//! ```

use std::{borrow::Cow, ops::Range};

use serde::{Deserialize, Serialize};

use crate::{
    kana,
    romaji::{self, Converted, Table},
};

/// 句点と読点の組み合わせ。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Punctuation {
    /// 「、」と「。」
    #[default]
    ToutenKuten,
    /// 「，」と「．」
    CommaPeriod,
    /// 「，」と「。」
    CommaKuten,
    /// 「、」と「．」
    ToutenPeriod,
}

impl Punctuation {
    const fn comma(self) -> char {
        match self {
            Self::ToutenKuten | Self::ToutenPeriod => '、',
            Self::CommaPeriod | Self::CommaKuten => '，',
        }
    }

    const fn period(self) -> char {
        match self {
            Self::ToutenKuten | Self::CommaKuten => '。',
            Self::CommaPeriod | Self::ToutenPeriod => '．',
        }
    }
}

/// 数字または記号の文字幅。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Width {
    /// 半角
    #[default]
    Half,
    /// 全角
    Full,
}

/// 記号と数字の表記。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyle {
    /// 句読点。
    pub punctuation: Punctuation,
    /// 数字の幅。
    pub digits: Width,
    /// 句読点とかぎ括弧を除く記号の幅。
    pub symbols: Width,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            punctuation: Punctuation::default(),
            digits: Width::Half,
            symbols: Width::Full,
        }
    }
}

impl TextStyle {
    /// ASCII の記号または数字を、設定に従う表記へ変換する。
    pub(crate) fn apply(self, character: char) -> char {
        match character {
            ',' => self.punctuation.comma(),
            '.' => self.punctuation.period(),
            '-' => 'ー',
            '/' => '・',
            '[' => '「',
            ']' => '」',
            '0'..='9' => match self.digits {
                Width::Half => character,
                Width::Full => full_width(character),
            },
            '~' if self.symbols == Width::Full => '〜',
            '"' if self.symbols == Width::Full => '”',
            '\'' if self.symbols == Width::Full => '’',
            '\\' | '¥' if self.symbols == Width::Full => '￥',
            '!'..='~' if self.symbols == Width::Full => full_width(character),
            _ => character,
        }
    }
}

/// 全角形のブロックと ASCII の符号位置の差。
const FULL_WIDTH_OFFSET: u32 = 0xFEE0;

/// ASCII の図形文字と円記号を全角へ変換する。他の文字は変わらない。
#[must_use]
pub fn full_width(character: char) -> char {
    match character {
        ' ' => '\u{3000}',
        '¥' => '￥',
        '!'..='~' => char::from_u32(u32::from(character) + FULL_WIDTH_OFFSET).unwrap_or(character),
        _ => character,
    }
}

/// 全角形の記号、数字、英字を ASCII へ変換する。他の文字は変わらない。
pub(crate) fn half_width(character: char) -> char {
    match character {
        '！'..='～' => {
            char::from_u32(u32::from(character) - FULL_WIDTH_OFFSET).unwrap_or(character)
        }
        _ => character,
    }
}

/// [`TextStyle`] による表記の違いを取り除く。文字数は変わらない。
///
/// 設定を変えた後の入力と、変える前に登録した読みを照合するために使う。
pub(crate) fn without_style(text: &str) -> Cow<'_, str> {
    let fold = |character| match character {
        '、' => ',',
        '。' => '.',
        '〜' => '~',
        '”' => '"',
        '’' => '\'',
        '¥' | '￥' => '\\',
        _ => half_width(character),
    };
    if text.chars().all(|character| fold(character) == character) {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(text.chars().map(fold).collect())
    }
}

/// 濁点のキーが入力する文字。
const DAKUTEN: char = '゛';
/// 半濁点のキーが入力する文字。
const HANDAKUTEN: char = '゜';

/// 数字の間で区切りとして働く記号かどうかを返す。
const fn is_number_separator(character: char) -> bool {
    matches!(character, ',' | '.' | '-' | '/' | ':')
}

/// 文字の表記の決め方。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Notation {
    /// [`TextStyle`] に従う。
    Styled,
    /// 入力したとおりの表記に固定する。
    Fixed,
    /// 続いている英字入力の文字である。入力したとおりの表記に固定する。
    Latin,
}

/// 表示する 1 文字。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Element {
    character: char,
    /// 文字の入力に使った綴り。拗音のように複数の文字が 1 つの綴りに対応する場合は、
    /// 最初の文字が綴り全体を持つ。
    spelling: String,
    /// 直前の文字と同じ綴りから生じた文字かどうか。
    continues: bool,
    notation: Notation,
}

/// 1 回の変換の対象になる、入力中の文字列。
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Composition {
    elements: Vec<Element>,
    /// 挿入位置。`elements` の添字である。
    cursor: usize,
    /// 挿入位置にある、かなに変換できていない綴り。
    pending: String,
    /// 英字入力が続いているかどうか。
    is_latin: bool,
    /// ローマ字の割り当て。
    table: Table,
}

impl Composition {
    /// 空の文字列を作る。既定のローマ字の割り当てを使う。
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// ローマ字の割り当てを変える。入力済みのかなは変えない。
    pub fn set_table(&mut self, table: Table) {
        self.table = table;
    }

    /// `reading` を入力した状態を作る。かなには代表的な綴りを付ける。記号、数字、英字の表記は、
    /// 設定に関係なく `reading` と同じにする。
    ///
    /// 同じ読みになる入力がない場合は `None` を返す。
    pub(crate) fn from_reading(reading: &str) -> Option<Self> {
        let mut composition = Self::new();
        let is_kana = |character| kana::is_hiragana(character) && character != 'ー';
        for run in reading
            .chars()
            .collect::<Vec<_>>()
            .chunk_by(|&left, &right| is_kana(left) && is_kana(right))
        {
            let text: String = run.iter().collect();
            if run.iter().copied().all(is_kana) {
                composition.insert_kana(&text);
            } else if text == "ー" {
                composition.insert_elements("-", "-", Notation::Styled);
            } else {
                composition.insert_elements(&text, &without_style(&text), Notation::Fixed);
            }
        }
        (composition.reading(TextStyle::default()) == reading).then_some(composition)
    }

    /// 末尾に、ひらがなの文字列を入力する。
    fn insert_kana(&mut self, kana: &str) {
        let mut typed = Self::new();
        for key in romaji::spell(kana).chars() {
            typed.insert(key);
        }
        typed.resolve_pending();
        if typed.reading(TextStyle::default()) == kana {
            self.elements.append(&mut typed.elements);
            self.cursor = self.elements.len();
            return;
        }
        // 「っっ」のように、続けて入力すると別の文字になる綴りがある。
        for character in kana.chars().map(String::from) {
            self.insert_elements(&character, &romaji::spell(&character), Notation::Styled);
        }
    }

    /// 入力した文字が 1 つもない場合に `true` を返す。
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.elements.is_empty() && self.pending.is_empty()
    }

    /// 挿入位置が末尾にある場合に `true` を返す。
    #[must_use]
    pub const fn is_cursor_at_end(&self) -> bool {
        self.cursor == self.elements.len()
    }

    /// 英字入力が続いている場合に `true` を返す。
    #[must_use]
    pub const fn is_latin(&self) -> bool {
        self.is_latin
    }

    /// 挿入位置に 1 文字を入力する。
    ///
    /// 大文字は英字入力を開始する。英字入力は、[`Self::end_latin`] の呼び出しまで続く。
    pub fn insert(&mut self, character: char) {
        if character.is_ascii_uppercase() && !self.is_latin {
            self.resolve_pending();
            self.is_latin = true;
        }
        if self.is_latin {
            let text = character.to_string();
            self.insert_elements(&text, &text, Notation::Latin);
            return;
        }
        let step = self.table.advance(&self.pending, character);
        self.pending.clear();
        self.insert_converted(step.converted);
        self.pending = step.pending;
    }

    /// ローマ字から変換したかなを入力する。利用者が追加した割り当ての記号は、表記を固定する。
    fn insert_converted(&mut self, converted: Vec<Converted>) {
        for converted in converted {
            let notation = if converted.is_custom {
                Notation::Fixed
            } else {
                Notation::Styled
            };
            self.insert_elements(&converted.kana, &converted.spelling, notation);
        }
    }

    /// 挿入位置に、かな入力のキーが表す 1 文字を入力する。`key` は、キーが英字の配列で表す文字で
    /// あり、入力したキーの列に加える。
    ///
    /// `kana` の記号は、[`Self::insert`] と同じく ASCII で表す。濁点と半濁点は、直前の文字に
    /// 付ける。付かない場合は、1 文字として入力する。
    ///
    /// ```
    /// use kasane_engine::composition::{Composition, TextStyle};
    ///
    /// let mut composition = Composition::new();
    /// for (kana, key) in [('か', 't'), ('゛', '['), (',', '<')] {
    ///     composition.insert_kana_key(kana, key);
    /// }
    /// assert_eq!(composition.text(TextStyle::default()), "が、");
    /// assert_eq!(composition.spelling(), "t[<");
    /// ```
    pub fn insert_kana_key(&mut self, kana: char, key: char) {
        self.resolve_pending();
        self.end_latin();
        if !self.combine_mark(kana, key) {
            self.insert_elements(&kana.to_string(), &key.to_string(), Notation::Styled);
        }
    }

    /// 濁点または半濁点を直前の文字に付ける。付かない場合は、何もせずに `false` を返す。
    fn combine_mark(&mut self, mark: char, key: char) -> bool {
        let combine = match mark {
            DAKUTEN => kana::with_dakuten,
            HANDAKUTEN => kana::with_handakuten,
            _ => return false,
        };
        let Some(index) = self.cursor.checked_sub(1) else {
            return false;
        };
        let Some(combined) = combine(self.elements[index].character) else {
            return false;
        };
        self.split_group(index);
        let element = &mut self.elements[index];
        element.character = combined;
        element.spelling.push(key);
        true
    }

    /// 英字入力を終える。次の小文字は、ローマ字として扱う。
    pub fn end_latin(&mut self) {
        self.is_latin = false;
        // 次の英字入力をすべて削除した時に、終えた英字入力の続きとみなさない。
        for element in &mut self.elements {
            if element.notation == Notation::Latin {
                element.notation = Notation::Fixed;
            }
        }
    }

    /// 挿入位置の直前の 1 文字を削除する。
    pub fn delete_backward(&mut self) {
        if self.pending.pop().is_none() && self.cursor > 0 {
            self.split_group(self.cursor - 1);
            self.cursor -= 1;
            self.elements.remove(self.cursor);
        }
        // 英字をすべて削除した場合は、かなの入力に戻る。
        if self.cursor == 0 || self.elements[self.cursor - 1].notation != Notation::Latin {
            self.end_latin();
        }
    }

    /// 挿入位置の直後の 1 文字を削除する。
    pub fn delete_forward(&mut self) {
        self.resolve_pending();
        if self.cursor < self.elements.len() {
            self.split_group(self.cursor);
            self.elements.remove(self.cursor);
        }
        self.end_latin_if_empty();
    }

    /// 挿入位置を 1 文字前へ移動する。
    pub fn move_backward(&mut self) {
        self.resolve_pending();
        self.cursor = self.cursor.saturating_sub(1);
    }

    /// 挿入位置を 1 文字後ろへ移動する。
    pub fn move_forward(&mut self) {
        self.resolve_pending();
        self.cursor = (self.cursor + 1).min(self.elements.len());
    }

    /// 挿入位置を先頭へ移動する。
    pub fn move_to_start(&mut self) {
        self.resolve_pending();
        self.cursor = 0;
    }

    /// 挿入位置を末尾へ移動する。
    pub fn move_to_end(&mut self) {
        self.resolve_pending();
        self.cursor = self.elements.len();
    }

    /// かなに変換できていない綴りを確定する。末尾の `n` は「ん」になる。
    pub fn resolve_pending(&mut self) {
        let pending = std::mem::take(&mut self.pending);
        self.insert_converted(self.table.finish(&pending));
    }

    /// かなに変換できていない綴りを返す。
    #[must_use]
    pub fn pending(&self) -> &str {
        &self.pending
    }

    /// かなに変換できていない綴りを除く、全体の読みを返す。
    #[must_use]
    pub fn reading(&self, style: TextStyle) -> String {
        self.characters(style).collect()
    }

    /// 画面に表示する文字列を返す。
    #[must_use]
    pub fn text(&self, style: TextStyle) -> String {
        let mut text: String = self.characters(style).take(self.cursor).collect();
        text.push_str(&self.pending);
        text.extend(self.characters(style).skip(self.cursor));
        text
    }

    /// 入力したキーの列を返す。
    #[must_use]
    pub fn spelling(&self) -> String {
        format!(
            "{}{}{}",
            self.spelling_of(0..self.cursor),
            self.pending,
            self.spelling_of(self.cursor..self.elements.len())
        )
    }

    /// 読みの `range`(文字数)に対応する、入力したキーの列を返す。
    ///
    /// 1 つの綴りから生じた文字の一部だけを含む場合は、その文字を個別に入力する時の綴りを
    /// 使う。
    #[must_use]
    pub fn spelling_of(&self, range: Range<usize>) -> String {
        let is_cut = self
            .elements
            .get(range.end)
            .is_some_and(|next| next.continues);
        let elements = self.elements.get(range).unwrap_or_default();
        let is_start = |element: &Element| !element.continues;
        // `start..end` の文字は、綴りの全体が範囲に含まれる。
        let start = elements.iter().position(is_start).unwrap_or(elements.len());
        let end = if is_cut {
            elements.iter().rposition(is_start).unwrap_or(0)
        } else {
            elements.len()
        };
        elements
            .iter()
            .enumerate()
            .map(|(index, element)| {
                if (start..end).contains(&index) {
                    element.spelling.clone()
                } else {
                    romaji::spell(&element.character.to_string())
                }
            })
            .collect()
    }

    /// 読みの文字数を返す。かなに変換できていない綴りを含まない。
    #[must_use]
    pub const fn len(&self) -> usize {
        self.elements.len()
    }

    /// [`Self::text`] の中での挿入位置を、文字数で返す。
    #[must_use]
    pub fn cursor(&self) -> usize {
        self.cursor + self.pending.chars().count()
    }

    /// 先頭の `count` 文字を取り除く。挿入位置は同じ文字の間に留まる。
    pub fn remove_front(&mut self, count: usize) {
        let count = count.min(self.elements.len());
        if count < self.elements.len() {
            self.split_group(count);
            // 前の数字を取り除いた後も、区切りの記号の表記を変えない。
            if self.separates_digits(count) && self.elements[count].notation == Notation::Styled {
                self.elements[count].notation = Notation::Fixed;
            }
        }
        self.elements.drain(..count);
        self.cursor = self.cursor.saturating_sub(count);
        self.end_latin_if_empty();
    }

    const fn end_latin_if_empty(&mut self) {
        if self.is_empty() {
            self.is_latin = false;
        }
    }

    fn insert_elements(&mut self, text: &str, spelling: &str, notation: Notation) {
        if self
            .elements
            .get(self.cursor)
            .is_some_and(|next| next.continues)
        {
            self.split_group(self.cursor);
        }
        for (index, character) in text.chars().enumerate() {
            let element = Element {
                character,
                spelling: if index == 0 {
                    spelling.to_owned()
                } else {
                    String::new()
                },
                continues: index > 0,
                notation,
            };
            self.elements.insert(self.cursor, element);
            self.cursor += 1;
        }
    }

    /// `index` の文字と同じ綴りから生じた文字に、それぞれ独立した綴りを与える。
    fn split_group(&mut self, index: usize) {
        let start = (0..=index)
            .rev()
            .find(|&index| !self.elements[index].continues)
            .unwrap_or(0);
        let length = 1 + self.elements[start + 1..]
            .iter()
            .take_while(|element| element.continues)
            .count();
        if length == 1 {
            return;
        }
        for element in &mut self.elements[start..start + length] {
            element.spelling = romaji::spell(&element.character.to_string());
            element.continues = false;
        }
    }

    fn characters(&self, style: TextStyle) -> impl Iterator<Item = char> {
        self.elements
            .iter()
            .enumerate()
            .map(move |(index, element)| {
                if element.notation != Notation::Styled || self.separates_digits(index) {
                    element.character
                } else {
                    style.apply(element.character)
                }
            })
    }

    /// 小数点や桁区切りのように、数字の間にある記号かどうかを返す。
    fn separates_digits(&self, index: usize) -> bool {
        let is_digit = |index: usize| {
            self.elements
                .get(index)
                .is_some_and(|element| element.character.is_ascii_digit())
        };
        is_number_separator(self.elements[index].character)
            && index.checked_sub(1).is_some_and(is_digit)
            && is_digit(index + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::romaji::CustomRules;

    const STYLE: TextStyle = TextStyle {
        punctuation: Punctuation::ToutenKuten,
        digits: Width::Half,
        symbols: Width::Full,
    };

    fn typed(text: &str) -> Composition {
        let mut composition = Composition::new();
        for character in text.chars() {
            composition.insert(character);
        }
        composition
    }

    #[test]
    fn shows_kana_and_the_pending_spelling() {
        let composition = typed("kyouh");
        assert_eq!(composition.text(STYLE), "きょうh");
        assert_eq!(composition.reading(STYLE), "きょう");
        assert_eq!(composition.pending(), "h");
        assert_eq!(composition.spelling(), "kyouh");
        assert_eq!(composition.cursor(), 4);
    }

    #[test]
    fn restores_the_spelling_of_a_reading() {
        for (reading, spelling) in [
            ("きょうはがっこう", "kyouhagakkou"),
            ("かんい、「らーめん」2.5こ", "kanni,「ra-menn」2.5ko"),
            ("Rustの本！", "Rustno本!"),
            ("あっっか", "altultuka"),
        ] {
            let composition = Composition::from_reading(reading).unwrap();
            assert_eq!(composition.spelling(), spelling);
            // 記号の表記の設定に影響されない。
            let style = TextStyle {
                punctuation: Punctuation::CommaPeriod,
                digits: Width::Full,
                symbols: Width::Half,
            };
            assert_eq!(composition.reading(style), reading);
            assert!(composition.is_cursor_at_end());
        }
        // 数字の間の長音記号は、キーで入力すると「-」になる。
        assert_eq!(Composition::from_reading("1ー2"), None);
    }

    #[test]
    fn resolves_a_trailing_n() {
        let mut composition = typed("hon");
        composition.resolve_pending();
        assert_eq!(composition.text(STYLE), "ほん");
        assert_eq!(composition.spelling(), "hon");
    }

    #[test]
    fn keeps_the_symbols_of_added_rules() {
        let mut rules = CustomRules::default();
        assert_eq!(rules.import(",\t，\n!\t!\nqz\tくっ\n").added, 3);
        let mut composition = Composition::new();
        composition.set_table(rules.table());
        for character in "a,!?qzn".chars() {
            composition.insert(character);
        }
        composition.resolve_pending();
        assert_eq!(composition.text(STYLE), "あ，!？くっん");
        assert_eq!(composition.spelling(), "a,!?qzn");
        composition.delete_backward();
        composition.delete_backward();
        assert_eq!(composition.text(STYLE), "あ，!？く");
        // 追加した割り当ては、英字入力を始めない。
        composition.insert('a');
        assert_eq!(composition.text(STYLE), "あ，!？くあ");
    }

    #[test]
    fn does_not_resume_the_latin_input_that_has_ended() {
        let mut composition = typed("Rust");
        composition.end_latin();
        for character in "Go".chars() {
            composition.insert(character);
        }
        composition.delete_backward();
        assert!(composition.is_latin());
        composition.delete_backward();
        assert!(!composition.is_latin());
        for character in "ka".chars() {
            composition.insert(character);
        }
        assert_eq!(composition.text(STYLE), "Rustか");
    }

    #[test]
    fn returns_to_kana_after_deleting_the_latin_letters() {
        let mut rules = CustomRules::default();
        assert_eq!(rules.import("la\tら\n").added, 1);
        let mut added = Composition::new();
        added.set_table(rules.table());
        for character in "la".chars() {
            added.insert(character);
        }
        // 数字を取り除いた後の区切りの記号も、表記だけを固定する。
        let mut separated = typed("2026/1");
        separated.remove_front(4);
        separated.move_to_start();
        separated.move_forward();
        for (mut composition, expected) in [
            (added, "らか"),
            (Composition::from_reading("1！").unwrap(), "1！か"),
            (separated, "/か1"),
        ] {
            for character in "Rust".chars() {
                composition.insert(character);
            }
            for _ in 0..4 {
                composition.delete_backward();
            }
            for character in "ka".chars() {
                composition.insert(character);
            }
            assert_eq!(composition.text(STYLE), expected);
        }
    }

    /// かな入力のキーを順に押す。
    fn typed_kana(keys: &[(char, char)]) -> Composition {
        let mut composition = Composition::new();
        for &(kana, key) in keys {
            composition.insert_kana_key(kana, key);
        }
        composition
    }

    #[test]
    fn combines_voicing_marks_with_the_previous_kana() {
        for (base, marks, expected) in [
            ("うかきくけこさしすせそ", '゛', "ゔがぎぐげござじずぜぞ"),
            ("たちつてとはひふへほ", '゛', "だぢづでどばびぶべぼ"),
            ("はひふへほ", '゜', "ぱぴぷぺぽ"),
            // 付かない文字の後では、1 文字として入力する。
            ("あがっ", '゛', "あ゛が゛っ゛"),
            ("かば", '゜', "か゜ば゜"),
        ] {
            let mut composition = Composition::new();
            for character in base.chars() {
                composition.insert_kana_key(character, 'x');
                composition.insert_kana_key(marks, '[');
            }
            assert_eq!(composition.text(STYLE), expected);
            assert_eq!(composition.spelling(), "x[".repeat(base.chars().count()));
        }
        assert_eq!(typed_kana(&[('゛', '[')]).text(STYLE), "゛");
    }

    #[test]
    fn combines_a_voicing_mark_at_the_cursor() {
        let mut composition = typed_kana(&[('か', 't'), ('く', 'h')]);
        composition.move_backward();
        composition.insert_kana_key('゛', '[');
        assert_eq!(composition.text(STYLE), "がく");
        assert_eq!(composition.cursor(), 1);
        composition.delete_backward();
        assert_eq!(composition.text(STYLE), "く");

        // 1 つの綴りから生じた文字は、個別の綴りに分ける。
        let mut composition = typed("sho");
        composition.move_backward();
        composition.insert_kana_key('゛', '[');
        assert_eq!(composition.text(STYLE), "じょ");
        assert_eq!(composition.spelling(), "si[lyo");
    }

    #[test]
    fn applies_the_style_to_the_symbols_of_kana_keys() {
        let composition = typed_kana(&[(',', '<'), ('.', '>'), ('[', '{'), (']', '|'), ('/', '?')]);
        assert_eq!(composition.text(STYLE), "、。「」・");
        let style = TextStyle {
            punctuation: Punctuation::CommaPeriod,
            ..STYLE
        };
        assert_eq!(composition.text(style), "，．「」・");
    }

    #[test]
    fn deletes_one_displayed_character() {
        let mut composition = typed("kya");
        composition.delete_backward();
        assert_eq!(composition.text(STYLE), "き");
        assert_eq!(composition.spelling(), "ki");
        composition.delete_backward();
        assert!(composition.is_empty());
        composition.delete_backward();
        assert!(composition.is_empty());
    }

    #[test]
    fn deletes_the_pending_spelling_first() {
        let mut composition = typed("aky");
        composition.delete_backward();
        assert_eq!(composition.text(STYLE), "あk");
        composition.insert('a');
        assert_eq!(composition.text(STYLE), "あか");
    }

    #[test]
    fn inserts_at_the_cursor() {
        let mut composition = typed("asa");
        composition.move_backward();
        composition.insert('k');
        assert_eq!(composition.text(STYLE), "あkさ");
        assert_eq!(composition.cursor(), 2);
        composition.insert('i');
        assert_eq!(composition.text(STYLE), "あきさ");
        assert_eq!(composition.spelling(), "akisa");
        assert!(!composition.is_cursor_at_end());
    }

    #[test]
    fn inserts_inside_a_contracted_syllable() {
        let mut composition = typed("kya");
        composition.move_backward();
        composition.insert('i');
        assert_eq!(composition.text(STYLE), "きいゃ");
        assert_eq!(composition.spelling(), "kiilya");
    }

    #[test]
    fn deletes_forward() {
        let mut composition = typed("kyou");
        composition.move_to_start();
        composition.delete_forward();
        assert_eq!(composition.text(STYLE), "ょう");
        composition.move_to_end();
        composition.delete_forward();
        assert_eq!(composition.text(STYLE), "ょう");
    }

    #[test]
    fn starts_latin_input_with_a_capital_letter() {
        let mut composition = typed("Rust,");
        assert!(composition.is_latin());
        assert_eq!(composition.text(STYLE), "Rust,");
        composition.end_latin();
        for character in "wo".chars() {
            composition.insert(character);
        }
        assert_eq!(composition.text(STYLE), "Rust,を");
    }

    #[test]
    fn applies_the_style_of_symbols() {
        assert_eq!(typed("a,i.").text(STYLE), "あ、い。");
        assert_eq!(typed("[a]!").text(STYLE), "「あ」！");
        assert_eq!(typed("ra-menn").text(STYLE), "らーめん");
        let style = TextStyle {
            punctuation: Punctuation::CommaPeriod,
            digits: Width::Full,
            symbols: Width::Half,
        };
        assert_eq!(typed("a,1.!").text(style), "あ，１．!");
    }

    #[test]
    fn keeps_separators_between_digits() {
        assert_eq!(typed("3.").text(STYLE), "3。");
        assert_eq!(typed("3.14").text(STYLE), "3.14");
        assert_eq!(typed("1,000").text(STYLE), "1,000");
        assert_eq!(typed("2026-12-28").text(STYLE), "2026-12-28");
    }

    #[test]
    fn removes_a_committed_front_part() {
        let mut composition = typed("kyouha");
        composition.remove_front(3);
        assert_eq!(composition.text(STYLE), "は");
        assert_eq!(composition.spelling(), "ha");
        assert_eq!(composition.cursor(), 1);
    }

    #[test]
    fn spells_a_part_of_a_syllable() {
        let composition = typed("kyoka");
        assert_eq!(composition.spelling_of(0..3), "kyoka");
        assert_eq!(composition.spelling_of(0..1), "ki");
        assert_eq!(composition.spelling_of(1..3), romaji::spell("ょ") + "ka");
        assert_eq!(composition.spelling_of(1..2), romaji::spell("ょ"));
    }

    #[test]
    fn keeps_a_number_separator_after_removing_the_digits() {
        let mut composition = typed("2026/12/28");
        composition.remove_front(4);
        assert_eq!(composition.reading(STYLE), "/12/28");
    }
}
