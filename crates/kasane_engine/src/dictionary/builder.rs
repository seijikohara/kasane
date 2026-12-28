//! 変換辞書の作成。
//!
//! 辞書のバイト列は、次の順序で並ぶ。数値はリトルエンディアンである。
//!
//! 1. 形式を識別する 8 バイト
//! 2. 各節の位置と長さの表
//! 3. 各節の内容

use std::{collections::HashMap, ops::Range};

use thiserror::Error;

use super::{
    COUNT_MASK, MAGIC, OFFSET_SIZE, PosId, SECTION_COUNT, SURFACE_IS_KATAKANA, SURFACE_IS_READING,
    SpecialPos, WORD_SIZE, encode, pack_words,
};
use crate::kana;

/// 辞書を作成できない理由。
#[derive(Debug, Error)]
pub enum BuildError {
    /// 読みに、索引で表せない文字が含まれる。
    #[error("読み「{0}」に、索引で表せない文字が含まれる")]
    UnsupportedReading(String),
    /// 表記が 255 バイトより長い。
    #[error("表記「{0}」が長すぎる")]
    LongSurface(String),
    /// 品詞の番号が範囲の外にある。
    #[error("品詞の番号 {0} が範囲の外にある")]
    UnknownPos(PosId),
    /// 1 つの読みが持つ単語が多すぎる。
    #[error("1 つの読みが持つ単語が {COUNT_MASK} 件を超えた")]
    TooManyWords,
    /// 表記の合計が 4 GiB を超えた。
    #[error("表記の合計が長すぎる")]
    TooManySurfaces,
    /// 読みの索引を作成できない。
    #[error("読みの索引を作成できない")]
    Index(#[from] fst::Error),
}

#[derive(Debug)]
struct Entry {
    reading: Vec<u8>,
    left: PosId,
    right: PosId,
    cost: i16,
    surface: u32,
}

/// 変換辞書のバイト列を作る。
#[derive(Debug)]
pub struct DictionaryBuilder {
    dimension: usize,
    entries: Vec<Entry>,
    surfaces: Vec<u8>,
    surface_offsets: HashMap<String, u32>,
    connections: Vec<i16>,
    boundaries: Vec<u8>,
    penalties: Vec<i16>,
    special: SpecialPos,
}

impl DictionaryBuilder {
    /// `dimension` 種類の品詞を持つ、空の辞書の作成を始める。
    #[must_use]
    pub fn new(dimension: usize) -> Self {
        Self {
            dimension,
            entries: Vec::new(),
            surfaces: Vec::new(),
            surface_offsets: HashMap::new(),
            connections: vec![0; dimension * dimension],
            boundaries: vec![0; dimension * dimension.div_ceil(8)],
            penalties: vec![0; dimension * 2],
            special: SpecialPos::default(),
        }
    }

    /// 単語を追加する。
    ///
    /// # Errors
    ///
    /// 読み、表記、または品詞を辞書の形式で表せない場合にエラーを返す。
    pub fn add_word(
        &mut self,
        reading: &str,
        left: PosId,
        right: PosId,
        cost: i16,
        surface: &str,
    ) -> Result<(), BuildError> {
        let encoded = reading
            .chars()
            .map(encode)
            .collect::<Option<Vec<u8>>>()
            .filter(|bytes| !bytes.is_empty())
            .ok_or_else(|| BuildError::UnsupportedReading(reading.to_owned()))?;
        self.check([left, right])?;
        let surface = self.surface_offset(reading, surface)?;
        self.entries.push(Entry {
            reading: encoded,
            left,
            right,
            cost,
            surface,
        });
        Ok(())
    }

    /// 2 つの単語の接続コストを設定する。
    ///
    /// # Errors
    ///
    /// 品詞の番号が範囲の外にある場合にエラーを返す。
    pub fn set_connection_cost(
        &mut self,
        left_word: PosId,
        right_word: PosId,
        cost: i16,
    ) -> Result<(), BuildError> {
        self.check([left_word, right_word])?;
        self.connections[usize::from(right_word) * self.dimension + usize::from(left_word)] = cost;
        Ok(())
    }

    /// 2 つの単語の間を文節の境界にする。
    ///
    /// # Errors
    ///
    /// 品詞の番号が範囲の外にある場合にエラーを返す。
    pub fn set_boundary(&mut self, left_word: PosId, right_word: PosId) -> Result<(), BuildError> {
        self.check([left_word, right_word])?;
        let row = self.dimension.div_ceil(8);
        let column = usize::from(left_word);
        self.boundaries[usize::from(right_word) * row + column / 8] |= 1 << (column % 8);
        Ok(())
    }

    /// 単語を文節の先頭と末尾に置く時のコストを設定する。
    ///
    /// # Errors
    ///
    /// 品詞の番号が範囲の外にある場合にエラーを返す。
    pub fn set_penalties(&mut self, id: PosId, prefix: i16, suffix: i16) -> Result<(), BuildError> {
        self.check([id])?;
        let index = usize::from(id) * 2;
        self.penalties[index] = prefix;
        self.penalties[index + 1] = suffix;
        Ok(())
    }

    /// 辞書にない単語へ割り当てる品詞を設定する。
    ///
    /// # Errors
    ///
    /// 品詞の番号が範囲の外にある場合にエラーを返す。
    pub fn set_special_pos(&mut self, special: SpecialPos) -> Result<(), BuildError> {
        self.check(special.to_array())?;
        self.special = special;
        Ok(())
    }

    fn check(&self, ids: impl IntoIterator<Item = PosId>) -> Result<(), BuildError> {
        ids.into_iter()
            .find(|&id| usize::from(id) >= self.dimension)
            .map_or(Ok(()), |id| Err(BuildError::UnknownPos(id)))
    }

    /// 辞書のバイト列を返す。
    ///
    /// # Errors
    ///
    /// 1 つの読みが持つ単語が多すぎる場合と、索引を作成できない場合にエラーを返す。
    pub fn build(mut self) -> Result<Vec<u8>, BuildError> {
        self.entries
            .sort_by(|a, b| (&a.reading, a.cost).cmp(&(&b.reading, b.cost)));

        let mut index = fst::raw::Builder::memory();
        let mut start = 0;
        for group in self.entries.chunk_by(|a, b| a.reading == b.reading) {
            let range = start..start + group.len();
            let value = pack_words(&range).ok_or(BuildError::TooManyWords)?;
            index.insert(&group[0].reading, value)?;
            start = range.end;
        }

        let mut words = Vec::with_capacity(self.entries.len() * WORD_SIZE);
        for entry in &self.entries {
            words.extend(entry.left.to_le_bytes());
            words.extend(entry.right.to_le_bytes());
            words.extend(entry.cost.to_le_bytes());
            words.extend(entry.surface.to_le_bytes());
        }
        let special = self.special.to_array();
        let sections: [Vec<u8>; SECTION_COUNT] = [
            index.into_inner()?,
            words,
            self.surfaces,
            little_endian(&self.connections),
            self.boundaries,
            little_endian(&self.penalties),
            special.into_iter().flat_map(u16::to_le_bytes).collect(),
        ];
        Ok(join_sections(&sections))
    }

    fn surface_offset(&mut self, reading: &str, surface: &str) -> Result<u32, BuildError> {
        if surface == reading {
            return Ok(SURFACE_IS_READING);
        }
        if surface == kana::to_katakana(reading) {
            return Ok(SURFACE_IS_KATAKANA);
        }
        if let Some(&offset) = self.surface_offsets.get(surface) {
            return Ok(offset);
        }
        let length =
            u8::try_from(surface.len()).map_err(|_| BuildError::LongSurface(surface.to_owned()))?;
        let offset = u32::try_from(self.surfaces.len())
            .ok()
            .filter(|&offset| offset < SURFACE_IS_KATAKANA)
            .ok_or(BuildError::TooManySurfaces)?;
        self.surfaces.push(length);
        self.surfaces.extend(surface.as_bytes());
        self.surface_offsets.insert(surface.to_owned(), offset);
        Ok(offset)
    }
}

fn little_endian(values: &[i16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn join_sections(sections: &[Vec<u8>; SECTION_COUNT]) -> Vec<u8> {
    let header = MAGIC.len() + SECTION_COUNT * 2 * OFFSET_SIZE;
    let mut position = header;
    let ranges: Vec<Range<usize>> = sections
        .iter()
        .map(|section| {
            let range = position..position + section.len();
            position = range.end;
            range
        })
        .collect();
    let mut bytes = Vec::with_capacity(position);
    bytes.extend(MAGIC);
    for range in ranges {
        for value in [range.start, range.len()] {
            bytes.extend((value as u64).to_le_bytes());
        }
    }
    for section in sections {
        bytes.extend(section);
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_words_that_the_format_cannot_represent() {
        let mut builder = DictionaryBuilder::new(2);
        assert!(matches!(
            builder.add_word("漢", 0, 0, 0, "漢"),
            Err(BuildError::UnsupportedReading(_))
        ));
        assert!(matches!(
            builder.add_word("", 0, 0, 0, "空"),
            Err(BuildError::UnsupportedReading(_))
        ));
        assert!(matches!(
            builder.add_word("あ", 2, 0, 0, "亜"),
            Err(BuildError::UnknownPos(2))
        ));
        assert!(matches!(
            builder.add_word("あ", 0, 0, 0, &"亜".repeat(86)),
            Err(BuildError::LongSurface(_))
        ));
    }

    #[test]
    fn rejects_unknown_parts_of_speech() {
        let mut builder = DictionaryBuilder::new(2);
        let special = SpecialPos {
            noun: 2,
            ..SpecialPos::default()
        };
        for result in [
            builder.set_connection_cost(2, 0, 1),
            builder.set_connection_cost(0, 2, 1),
            builder.set_boundary(2, 0),
            builder.set_penalties(2, 1, 1),
            builder.set_special_pos(special),
        ] {
            assert!(matches!(result, Err(BuildError::UnknownPos(2))));
        }
    }
}
