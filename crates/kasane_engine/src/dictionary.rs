//! 変換辞書の読み取り。
//!
//! 辞書は 1 つのバイト列であり、メモリへ展開せずに参照する。呼び出し側がファイルを
//! メモリマップすると、参照した部分だけが物理メモリを使う。
//!
//! バイト列の構成は [`builder`] に定義する。
//!
//! ```
//! use kasane_engine::dictionary::{Dictionary, PosId, builder::DictionaryBuilder};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let noun = PosId::new(1);
//! let mut builder = DictionaryBuilder::new(2);
//! builder.add_word("きょう", noun, noun, 100, "今日")?;
//! builder.add_word("きょうと", noun, noun, 200, "京都")?;
//! let dictionary = Dictionary::new(builder.build()?)?;
//!
//! let word = dictionary.lookup("きょう").next().ok_or("単語がない")?;
//! assert_eq!(dictionary.surface(word, "きょう"), "今日");
//! assert_eq!(dictionary.predict("きょ", 5).len(), 2);
//! # Ok(())
//! # }
//! ```

use std::{borrow::Cow, fmt, ops::Range, sync::Arc};

use fst::raw::{CompiledAddr, Fst};
use thiserror::Error;

use crate::kana;

pub mod builder;

/// 形式を識別する先頭の文字列。形式を変える時は、末尾の数字を増やす。
const MAGIC: [u8; 8] = *b"KASANED1";
/// 節の位置と長さを表す整数の長さ。
const OFFSET_SIZE: usize = size_of::<u64>();
/// 単語 1 件の長さ。左文脈 ID、右文脈 ID、コスト、表記の位置がこの順序で並ぶ。
const WORD_SIZE: usize = 10;
/// 1 つの読みが持つ単語の数の上限を表すビット数。
const COUNT_BITS: u32 = 12;
const COUNT_MASK: u64 = (1 << COUNT_BITS) - 1;

/// 読みと同じ表記を表す位置。
const SURFACE_IS_READING: u32 = u32::MAX;
/// 読みのカタカナと同じ表記を表す位置。
const SURFACE_IS_KATAKANA: u32 = u32::MAX - 1;

/// ひらがな 1 文字を 1 バイトで表す時の、最初の値。
const FIRST_KANA_BYTE: u8 = 0x80;
const FIRST_KANA: u32 = 'ぁ' as u32;
const LAST_KANA: u32 = 'ゖ' as u32;
const PROLONGED_SOUND_BYTE: u8 = 0xD6;
const MIDDLE_DOT_BYTE: u8 = 0xD7;

/// 品詞を表す番号。値は辞書ごとに異なる。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PosId(u16);

impl PosId {
    /// 文頭と文末を表す番号。すべての辞書に共通する。
    pub const BOUNDARY: Self = Self(0);
    /// バイト列での長さ。
    const SIZE: usize = size_of::<u16>();

    /// 番号から作る。
    #[must_use]
    pub const fn new(id: u16) -> Self {
        Self(id)
    }

    /// 番号を返す。
    #[must_use]
    pub const fn get(self) -> u16 {
        self.0
    }

    /// 品詞ごとの値を並べた表の中の位置を返す。
    #[must_use]
    pub const fn index(self) -> usize {
        self.0 as usize
    }

    const fn read(bytes: &[u8], position: usize) -> Self {
        Self(u16::from_le_bytes([bytes[position], bytes[position + 1]]))
    }
}

impl fmt::Display for PosId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// 辞書を読み取れない理由。
#[derive(Debug, Error)]
pub enum DictionaryError {
    /// 先頭の識別子が一致しない。
    #[error("辞書の形式が異なる")]
    UnknownFormat,
    /// 節の位置または長さが、バイト列の範囲にない。
    #[error("辞書が途中で切れている")]
    Truncated,
    /// 読みの索引が壊れている。
    #[error("読みの索引を読み取れない")]
    InvalidIndex(#[from] fst::Error),
}

/// 辞書に含まれる節。値は、先頭の表における順序である。
#[derive(Clone, Copy, Debug)]
#[repr(usize)]
enum SectionKind {
    /// 読みから単語の範囲への索引。
    Readings,
    /// 単語の配列。
    Words,
    /// 表記の文字列。長さ 1 バイトと UTF-8 の組が並ぶ。
    Surfaces,
    /// 接続コスト。右側の単語の左文脈 ID を行、左側の単語の右文脈 ID を列とする。
    Connections,
    /// 文節の境界かどうかを表すビット列。行と列は接続コストと同じである。
    Boundaries,
    /// 文節の先頭と末尾に置く時のコスト。品詞ごとに 2 つの値が並ぶ。
    Penalties,
    /// [`SpecialPos`] の値。
    SpecialPos,
}

const SECTION_COUNT: usize = SectionKind::SpecialPos as usize + 1;

/// 辞書にない単語へ割り当てる品詞。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SpecialPos {
    /// 一般名詞。
    pub noun: PosId,
    /// 固有名詞。
    pub proper_noun: PosId,
    /// 人名の姓。
    pub family_name: PosId,
    /// 人名の名。
    pub given_name: PosId,
    /// 地名。
    pub place: PosId,
    /// 組織名。
    pub organization: PosId,
    /// サ変接続の名詞。
    pub verbal_noun: PosId,
    /// 副詞。
    pub adverb: PosId,
    /// 数字。
    pub number: PosId,
    /// 一般の記号。
    pub symbol: PosId,
    /// 句点。
    pub period: PosId,
    /// 読点。
    pub comma: PosId,
    /// 開き括弧。
    pub open_bracket: PosId,
    /// 閉じ括弧。
    pub close_bracket: PosId,
}

impl SpecialPos {
    const COUNT: usize = 14;

    const fn to_array(self) -> [PosId; Self::COUNT] {
        [
            self.noun,
            self.proper_noun,
            self.family_name,
            self.given_name,
            self.place,
            self.organization,
            self.verbal_noun,
            self.adverb,
            self.number,
            self.symbol,
            self.period,
            self.comma,
            self.open_bracket,
            self.close_bracket,
        ]
    }

    const fn from_array(ids: [PosId; Self::COUNT]) -> Self {
        let [
            noun,
            proper_noun,
            family_name,
            given_name,
            place,
            organization,
            verbal_noun,
            adverb,
            number,
            symbol,
            period,
            comma,
            open_bracket,
            close_bracket,
        ] = ids;
        Self {
            noun,
            proper_noun,
            family_name,
            given_name,
            place,
            organization,
            verbal_noun,
            adverb,
            number,
            symbol,
            period,
            comma,
            open_bracket,
            close_bracket,
        }
    }
}

type SharedBytes = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// 辞書のバイト列の一部。
#[derive(Clone)]
struct Section {
    bytes: SharedBytes,
    range: Range<usize>,
}

impl AsRef<[u8]> for Section {
    fn as_ref(&self) -> &[u8] {
        &(*self.bytes).as_ref()[self.range.clone()]
    }
}

/// 辞書の中の単語。検索した辞書だけで使う。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Word {
    /// 左文脈 ID。直前の単語との接続コストを決める。
    pub left: PosId,
    /// 右文脈 ID。直後の単語との接続コストを決める。
    pub right: PosId,
    /// 単語の生起コスト。小さいほど出現しやすい。
    pub cost: i16,
    /// 表記の位置。
    surface: u32,
}

/// 読みの索引の途中の位置。1 文字ずつ進めると、共通の接頭辞を持つ読みを列挙できる。
///
/// 作成した辞書だけで使う。
///
/// # Examples
///
/// 文の先頭にあるすべての単語を、短い順に調べる。
///
/// ```
/// # use kasane_engine::dictionary::{Dictionary, PosId, builder::DictionaryBuilder};
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// # let noun = PosId::new(1);
/// # let mut builder = DictionaryBuilder::new(2);
/// # builder.add_word("きょう", noun, noun, 100, "今日")?;
/// # builder.add_word("きょうと", noun, noun, 200, "京都")?;
/// # let dictionary = Dictionary::new(builder.build()?)?;
/// let mut found = Vec::new();
/// let mut reading = String::new();
/// let mut cursor = dictionary.start();
/// for character in "きょうとは".chars() {
///     let Some(next) = dictionary.advance(cursor, character) else {
///         break;
///     };
///     cursor = next;
///     reading.push(character);
///     for word in dictionary.words(cursor) {
///         found.push(dictionary.surface(word, &reading).into_owned());
///     }
/// }
/// assert_eq!(found, ["今日", "京都"]);
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Cursor {
    node: CompiledAddr,
    output: u64,
}

/// 予測検索の結果。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Prediction {
    /// 全体の読み。
    pub reading: String,
    /// 単語。
    pub word: Word,
}

/// 変換辞書。
#[derive(Clone)]
pub struct Dictionary {
    readings: Arc<Fst<Section>>,
    words: Section,
    surfaces: Section,
    connections: Section,
    boundaries: Section,
    penalties: Section,
    special: SpecialPos,
    /// 品詞の数。
    dimension: usize,
}

impl fmt::Debug for Dictionary {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Dictionary")
            .field("readings", &self.readings.len())
            .field("words", &self.word_count())
            .field("dimension", &self.dimension)
            .finish_non_exhaustive()
    }
}

impl Dictionary {
    /// バイト列を辞書として開く。
    ///
    /// 節の位置と長さだけを調べる。単語を 1 件ずつ調べると、辞書の全体をメモリに読み込むため
    /// である。[`builder`] で作っていないバイト列では、後の検索と変換が panic することがある。
    ///
    /// # Errors
    ///
    /// 形式が異なる場合と、バイト列が途中で切れている場合にエラーを返す。
    pub fn new(bytes: impl AsRef<[u8]> + Send + Sync + 'static) -> Result<Self, DictionaryError> {
        let bytes: SharedBytes = Arc::new(bytes);
        let sections = read_sections(&bytes)?;
        let section = |kind: SectionKind| sections[kind as usize].clone();

        let penalties = section(SectionKind::Penalties);
        let dimension = penalties.range.len() / (2 * size_of::<i16>());
        let connections = section(SectionKind::Connections);
        let boundaries = section(SectionKind::Boundaries);
        let special = section(SectionKind::SpecialPos);
        if connections.range.len() != dimension * dimension * size_of::<i16>()
            || boundaries.range.len() != dimension * dimension.div_ceil(8)
            || special.range.len() != SpecialPos::COUNT * PosId::SIZE
        {
            return Err(DictionaryError::Truncated);
        }
        let special = SpecialPos::from_array(std::array::from_fn(|index| {
            PosId::read(special.as_ref(), index * PosId::SIZE)
        }));
        Ok(Self {
            readings: Arc::new(Fst::new(section(SectionKind::Readings))?),
            words: section(SectionKind::Words),
            surfaces: section(SectionKind::Surfaces),
            connections,
            boundaries,
            penalties,
            special,
            dimension,
        })
    }

    /// 単語の数を返す。
    #[must_use]
    pub fn word_count(&self) -> usize {
        self.words.range.len() / WORD_SIZE
    }

    /// 辞書にない単語へ割り当てる品詞を返す。
    #[must_use]
    pub const fn special_pos(&self) -> SpecialPos {
        self.special
    }

    /// 索引の先頭を返す。
    #[must_use]
    pub fn start(&self) -> Cursor {
        Cursor {
            node: self.readings.root().addr(),
            output: 0,
        }
    }

    /// 索引を 1 文字進める。続きの読みがない場合は `None` を返す。
    ///
    /// # Panics
    ///
    /// 別の辞書の位置を渡すと、panic することがある。
    #[must_use]
    pub fn advance(&self, cursor: Cursor, character: char) -> Option<Cursor> {
        let node = self.readings.node(cursor.node);
        let transition = node.transition(node.find_input(encode(character)?)?);
        Some(Cursor {
            node: transition.addr,
            output: cursor.output + transition.out.value(),
        })
    }

    /// 索引の位置で終わる読みを持つ単語を返す。
    ///
    /// # Panics
    ///
    /// 別の辞書の位置を渡すと、panic することがある。
    pub fn words(&self, cursor: Cursor) -> impl Iterator<Item = Word> {
        let node = self.readings.node(cursor.node);
        let range = if node.is_final() {
            unpack_words(cursor.output + node.final_output().value())
        } else {
            0..0
        };
        self.word_range(range)
    }

    /// 読みが完全に一致する単語を返す。
    pub fn lookup(&self, reading: &str) -> impl Iterator<Item = Word> {
        let cursor = reading.chars().try_fold(self.start(), |cursor, character| {
            self.advance(cursor, character)
        });
        cursor
            .into_iter()
            .flat_map(|cursor| self.words(cursor).collect::<Vec<_>>())
    }

    /// `prefix` で始まり、`prefix` より長い読みを持つ単語のうち、コストの小さい順に
    /// 最大 `limit` 件を返す。最も小さいコストとの差が大きい単語を除く。
    #[must_use]
    pub fn predict(&self, prefix: &str, limit: usize) -> Vec<Prediction> {
        /// 最も小さいコストとの差の上限。頻度の高い続きがある時に、まれな固有名詞を除く。
        const MAX_COST_GAP: i32 = 4_000;
        /// 短い接頭辞で候補が膨大になる場合に、調べる読みの数を抑える上限。
        const MAX_READINGS: usize = 4_096;

        let Some(cursor) = prefix.chars().try_fold(self.start(), |cursor, character| {
            self.advance(cursor, character)
        }) else {
            return Vec::new();
        };
        let mut predictions: Vec<Prediction> = Vec::new();
        let mut visited = 0;
        // 短い読みを先に調べるため、幅優先で進む。
        let mut queue = std::collections::VecDeque::from([(cursor, prefix.to_owned())]);
        while let Some((cursor, reading)) = queue.pop_front() {
            if visited == MAX_READINGS {
                break;
            }
            visited += 1;
            if reading.len() > prefix.len()
                && let Some(word) = self.words(cursor).min_by_key(|word| word.cost)
            {
                predictions.push(Prediction {
                    reading: reading.clone(),
                    word,
                });
            }
            for transition in self.readings.node(cursor.node).transitions() {
                let Some(character) = decode(transition.inp) else {
                    continue;
                };
                let next = Cursor {
                    node: transition.addr,
                    output: cursor.output + transition.out.value(),
                };
                queue.push_back((next, format!("{reading}{character}")));
            }
        }
        predictions.sort_by_key(|prediction| prediction.word.cost);
        if let Some(best) = predictions.first().map(|prediction| prediction.word.cost) {
            let limit = i32::from(best) + MAX_COST_GAP;
            predictions.retain(|prediction| i32::from(prediction.word.cost) <= limit);
        }
        predictions.truncate(limit);
        predictions
    }

    /// `text` に含まれる表記を持つ単語を、`text` の中の範囲(バイト)と読みと共に返す。
    ///
    /// 表記の索引がないため、辞書のすべての単語を調べる。索引を加えると、使う機会の少ない機能の
    /// ために、辞書のファイルが大きくなる。
    pub(crate) fn words_in(&self, text: &str) -> Vec<(Range<usize>, String, Word)> {
        let mut found = self.kana_words_in(text);
        let ranges = self.surfaces_in(text);
        for (index, word) in self.word_range(0..self.word_count()).enumerate() {
            let first = ranges.partition_point(|&(offset, _)| offset < word.surface);
            let matched = ranges[first..]
                .iter()
                .take_while(|&&(offset, _)| offset == word.surface);
            for (_, range) in matched {
                found.push((range.clone(), self.reading_at(index), word));
            }
        }
        found
    }

    /// `text` に含まれる、読みから表記が決まる単語を返す。
    fn kana_words_in(&self, text: &str) -> Vec<(Range<usize>, String, Word)> {
        // かなの種類を変えても、文字の位置は変わらない。
        let readings = kana::to_hiragana(text);
        let mut found = Vec::new();
        for (start, _) in readings.char_indices() {
            let mut cursor = self.start();
            for (index, character) in readings[start..].char_indices() {
                let Some(next) = self.advance(cursor, character) else {
                    break;
                };
                cursor = next;
                let range = start..start + index + character.len_utf8();
                let (reading, surface) = (&readings[range.clone()], &text[range.clone()]);
                let words = self.words(cursor).filter(|&word| {
                    matches!(word.surface, SURFACE_IS_READING | SURFACE_IS_KATAKANA)
                        && self.surface(word, reading) == surface
                });
                found.extend(words.map(|word| (range.clone(), reading.to_owned(), word)));
            }
        }
        found
    }

    /// `text` に含まれる表記の位置と、`text` の中の範囲を、位置の順に返す。
    fn surfaces_in(&self, text: &str) -> Vec<(u32, Range<usize>)> {
        let starts: Vec<usize> = text.char_indices().map(|(start, _)| start).collect();
        let surfaces = self.surfaces.as_ref();
        let mut found = Vec::new();
        let mut position = 0;
        while let Some(&length) = surfaces.get(position) {
            let end = position + 1 + usize::from(length);
            let surface = &surfaces[position + 1..end];
            // 表記の位置は、単語の記録では 32 ビットである。
            if let Ok(offset) = u32::try_from(position) {
                found.extend(
                    starts
                        .iter()
                        .filter(|&&start| text.as_bytes()[start..].starts_with(surface))
                        .map(|&start| (offset, start..start + surface.len())),
                );
            }
            position = end;
        }
        found
    }

    /// `index` 番目の単語の読みを返す。
    fn reading_at(&self, index: usize) -> String {
        let mut reading = String::new();
        let mut cursor = self.start();
        loop {
            let node = self.readings.node(cursor.node);
            if node.is_final()
                && unpack_words(cursor.output + node.final_output().value()).contains(&index)
            {
                return reading;
            }
            // 単語は読みの順に並ぶため、`index` 以前から始まる最後の枝に、単語の読みがある。
            let next = node
                .transitions()
                .take_while(|transition| {
                    unpack_words(cursor.output + transition.out.value()).start <= index
                })
                .last();
            let Some(transition) = next else {
                return reading;
            };
            reading.extend(decode(transition.inp));
            cursor = Cursor {
                node: transition.addr,
                output: cursor.output + transition.out.value(),
            };
        }
    }

    /// 単語の表記を返す。`reading` には、単語の検索に使った読みを渡す。
    ///
    /// # Panics
    ///
    /// 別の辞書の単語を渡すと、panic することがある。
    #[must_use]
    pub fn surface<'a>(&'a self, word: Word, reading: &'a str) -> Cow<'a, str> {
        match word.surface {
            SURFACE_IS_READING => Cow::Borrowed(reading),
            SURFACE_IS_KATAKANA => Cow::Owned(kana::to_katakana(reading)),
            offset => {
                let bytes = &self.surfaces.as_ref()[offset as usize..];
                let length = usize::from(bytes[0]);
                String::from_utf8_lossy(&bytes[1..=length])
            }
        }
    }

    /// 2 つの単語の接続コストを返す。
    ///
    /// # Panics
    ///
    /// 品詞が辞書にない場合に panic する。
    #[must_use]
    pub fn connection_cost(&self, left_word: PosId, right_word: PosId) -> i32 {
        self.connections_to(right_word).cost(left_word)
    }

    /// `right_word` を右側に置く時の、接続コストの表を返す。
    ///
    /// # Panics
    ///
    /// 品詞が辞書にない場合に panic する。
    #[must_use]
    pub fn connections_to(&self, right_word: PosId) -> Connections<'_> {
        let row = self.dimension * size_of::<i16>();
        let start = right_word.index() * row;
        Connections(&self.connections.as_ref()[start..start + row])
    }

    /// 2 つの単語の間が文節の境界である場合に `true` を返す。
    ///
    /// # Panics
    ///
    /// 品詞が辞書にない場合に panic する。
    #[must_use]
    pub fn is_boundary(&self, left_word: PosId, right_word: PosId) -> bool {
        let row = self.dimension.div_ceil(8);
        let column = left_word.index();
        // 検査しない場合は、隣の行の値を返す。
        assert!(column < self.dimension, "辞書にない品詞である: {left_word}");
        let byte = self.boundaries.as_ref()[right_word.index() * row + column / 8];
        byte & (1 << (column % 8)) != 0
    }

    /// 単語を文節の先頭に置く時のコストを返す。
    ///
    /// # Panics
    ///
    /// 品詞が辞書にない場合に panic する。
    #[must_use]
    pub fn prefix_penalty(&self, left: PosId) -> i32 {
        i32::from(self.penalty(left.index() * 2))
    }

    /// 単語を文節の末尾に置く時のコストを返す。
    ///
    /// # Panics
    ///
    /// 品詞が辞書にない場合に panic する。
    #[must_use]
    pub fn suffix_penalty(&self, right: PosId) -> i32 {
        i32::from(self.penalty(right.index() * 2 + 1))
    }

    fn penalty(&self, index: usize) -> i16 {
        read_i16(self.penalties.as_ref(), index * size_of::<i16>())
    }

    fn word_range(&self, range: Range<usize>) -> impl Iterator<Item = Word> {
        self.words.as_ref()[range.start * WORD_SIZE..range.end * WORD_SIZE]
            .as_chunks::<WORD_SIZE>()
            .0
            .iter()
            .map(|bytes| Word {
                left: PosId::read(bytes, 0),
                right: PosId::read(bytes, PosId::SIZE),
                cost: read_i16(bytes, 4),
                surface: u32::from_le_bytes([bytes[6], bytes[7], bytes[8], bytes[9]]),
            })
    }
}

/// ある単語を右側に置く時の、接続コストの表。
#[derive(Clone, Copy, Debug)]
pub struct Connections<'a>(&'a [u8]);

impl Connections<'_> {
    /// `left_word` を左側に置く時の接続コストを返す。
    ///
    /// # Panics
    ///
    /// 品詞が辞書にない場合に panic する。
    #[must_use]
    pub fn cost(self, left_word: PosId) -> i32 {
        i32::from(read_i16(self.0, left_word.index() * size_of::<i16>()))
    }
}

fn read_sections(bytes: &SharedBytes) -> Result<Vec<Section>, DictionaryError> {
    let data = (**bytes).as_ref();
    if data.get(..MAGIC.len()) != Some(&MAGIC) {
        return Err(DictionaryError::UnknownFormat);
    }
    (0..SECTION_COUNT)
        .map(|index| {
            let entry = MAGIC.len() + index * 2 * OFFSET_SIZE;
            let start = read_offset(data, entry)?;
            let end = start
                .checked_add(read_offset(data, entry + OFFSET_SIZE)?)
                .filter(|&end| end <= data.len())
                .ok_or(DictionaryError::Truncated)?;
            Ok(Section {
                bytes: Arc::clone(bytes),
                range: start..end,
            })
        })
        .collect()
}

fn read_offset(data: &[u8], position: usize) -> Result<usize, DictionaryError> {
    data.get(position..position + OFFSET_SIZE)
        .and_then(|bytes| bytes.try_into().ok())
        .and_then(|bytes| usize::try_from(u64::from_le_bytes(bytes)).ok())
        .ok_or(DictionaryError::Truncated)
}

const fn read_i16(bytes: &[u8], position: usize) -> i16 {
    i16::from_le_bytes([bytes[position], bytes[position + 1]])
}

/// 単語の範囲を、索引の値に変換する。
fn pack_words(range: &Range<usize>) -> Option<u64> {
    let count = u64::try_from(range.len()).ok()?;
    let start = u64::try_from(range.start).ok()?;
    (count <= COUNT_MASK).then_some(start << COUNT_BITS | count)
}

fn unpack_words(value: u64) -> Range<usize> {
    // 索引の値は `pack_words` が作るため、64 ビットの環境では必ず変換できる。
    let start = usize::try_from(value >> COUNT_BITS).unwrap_or(usize::MAX);
    let count = usize::try_from(value & COUNT_MASK).unwrap_or(0);
    start..start + count
}

/// 読みの 1 文字を 1 バイトで表す。索引を小さくし、検索の段数を減らす。
fn encode(character: char) -> Option<u8> {
    match character {
        '!'..='~' => u8::try_from(character).ok(),
        'ー' => Some(PROLONGED_SOUND_BYTE),
        '・' => Some(MIDDLE_DOT_BYTE),
        'ぁ'..='ゖ' => u8::try_from(u32::from(character) - FIRST_KANA)
            .ok()
            .map(|index| FIRST_KANA_BYTE + index),
        _ => None,
    }
}

fn decode(byte: u8) -> Option<char> {
    match byte {
        PROLONGED_SOUND_BYTE => Some('ー'),
        MIDDLE_DOT_BYTE => Some('・'),
        FIRST_KANA_BYTE.. => char::from_u32(FIRST_KANA + u32::from(byte - FIRST_KANA_BYTE))
            .filter(|&character| u32::from(character) <= LAST_KANA),
        _ => Some(char::from(byte)),
    }
}

#[cfg(test)]
mod tests {
    use super::{builder::DictionaryBuilder, *};

    const NOUN: PosId = PosId::new(1);
    const PARTICLE: PosId = PosId::new(2);

    fn dictionary() -> Dictionary {
        let mut builder = DictionaryBuilder::new(3);
        builder.add_word("きょう", NOUN, NOUN, 100, "今日").unwrap();
        builder.add_word("きょう", NOUN, NOUN, 200, "京").unwrap();
        builder
            .add_word("きょうと", NOUN, PARTICLE, 300, "京都")
            .unwrap();
        builder
            .add_word("は", PARTICLE, PARTICLE, 10, "は")
            .unwrap();
        builder.add_word("ぱん", NOUN, NOUN, 50, "パン").unwrap();
        builder.set_connection_cost(NOUN, PARTICLE, -30).unwrap();
        builder.set_boundary(PARTICLE, NOUN).unwrap();
        builder.set_penalties(PARTICLE, 7, 9).unwrap();
        Dictionary::new(builder.build().unwrap()).unwrap()
    }

    fn surfaces(dictionary: &Dictionary, reading: &str) -> Vec<String> {
        dictionary
            .lookup(reading)
            .map(|word| dictionary.surface(word, reading).into_owned())
            .collect()
    }

    #[test]
    fn finds_words_by_surface() {
        let dictionary = dictionary();
        let mut found: Vec<_> = dictionary
            .words_in("京都はパン")
            .into_iter()
            .map(|(range, reading, word)| (range, reading, word.cost))
            .collect();
        found.sort_by_key(|(range, _, _)| (range.start, range.end));
        assert_eq!(
            found,
            [
                (0..3, "きょう".to_owned(), 200),
                (0..6, "きょうと".to_owned(), 300),
                (6..9, "は".to_owned(), 10),
                (9..15, "ぱん".to_owned(), 50),
            ]
        );
    }

    #[test]
    fn finds_words_by_reading() {
        let dictionary = dictionary();
        assert_eq!(surfaces(&dictionary, "きょう"), ["今日", "京"]);
        assert_eq!(surfaces(&dictionary, "は"), ["は"]);
        assert_eq!(surfaces(&dictionary, "ぱん"), ["パン"]);
        assert!(surfaces(&dictionary, "きょ").is_empty());
        assert!(surfaces(&dictionary, "漢").is_empty());
        assert_eq!(dictionary.word_count(), 5);
    }

    #[test]
    fn predicts_longer_readings() {
        let predictions = dictionary().predict("きょ", 1);
        assert_eq!(predictions.len(), 1);
        assert_eq!(predictions[0].reading, "きょう");
        let predictions = dictionary().predict("きょう", 5);
        assert_eq!(predictions.len(), 1);
        assert_eq!(predictions[0].reading, "きょうと");
    }

    #[test]
    fn omits_rare_predictions() {
        let mut builder = DictionaryBuilder::new(1);
        builder
            .add_word(
                "かさねる",
                PosId::BOUNDARY,
                PosId::BOUNDARY,
                1_000,
                "重ねる",
            )
            .unwrap();
        builder
            .add_word(
                "かさねて",
                PosId::BOUNDARY,
                PosId::BOUNDARY,
                4_000,
                "重ねて",
            )
            .unwrap();
        builder
            .add_word(
                "かさねぎ",
                PosId::BOUNDARY,
                PosId::BOUNDARY,
                6_000,
                "重ね着",
            )
            .unwrap();
        let dictionary = Dictionary::new(builder.build().unwrap()).unwrap();
        let readings: Vec<String> = dictionary
            .predict("かさね", 5)
            .into_iter()
            .map(|prediction| prediction.reading)
            .collect();
        assert_eq!(readings, ["かさねる", "かさねて"]);
    }

    #[test]
    fn reads_connections_boundaries_and_penalties() {
        let dictionary = dictionary();
        assert_eq!(dictionary.connection_cost(NOUN, PARTICLE), -30);
        assert_eq!(dictionary.connection_cost(PARTICLE, NOUN), 0);
        assert!(dictionary.is_boundary(PARTICLE, NOUN));
        assert!(!dictionary.is_boundary(NOUN, PARTICLE));
        assert_eq!(dictionary.prefix_penalty(PARTICLE), 7);
        assert_eq!(dictionary.suffix_penalty(PARTICLE), 9);
    }

    #[test]
    #[should_panic(expected = "辞書にない品詞")]
    fn does_not_read_the_boundary_of_another_word() {
        // 品詞の数より大きい番号は、隣の行の値に対応する。
        let _ = dictionary().is_boundary(PosId::new(8), PosId::BOUNDARY);
    }

    #[test]
    fn rejects_other_data() {
        assert!(matches!(
            Dictionary::new(b"other".to_vec()),
            Err(DictionaryError::UnknownFormat)
        ));
        assert!(matches!(
            Dictionary::new(MAGIC.to_vec()),
            Err(DictionaryError::Truncated)
        ));
    }

    #[test]
    fn encodes_every_kana_once() {
        for character in ('ぁ'..='ゖ').chain(['ー', '・', 'a', '1']) {
            assert_eq!(encode(character).and_then(decode), Some(character));
        }
        assert_eq!(encode('漢'), None);
    }
}
