//! Mozc のデータファイルの読み取り。

use std::{collections::HashSet, fs, path::Path};

use anyhow::{Context as _, Result, bail, ensure};
use kasane_engine::{
    dictionary::{
        PosId, SpecialPos,
        builder::{BuildError, DictionaryBuilder},
    },
    kana,
};

use crate::pos::{BoundaryRules, PenaltyRules, PosList};

/// 主辞書のファイルの数。
const DICTIONARY_FILES: usize = 10;
/// 主辞書の行のうち、入力の誤りを訂正するための単語を表す印。
const SPELLING_CORRECTION: &str = "SPELLING_CORRECTION";

/// 手動で追加された単語のコスト。主辞書の固有名詞の代表的な値である。
const MANUAL_WORD_COST: i16 = 6_000;
/// 記号のコスト。通常の単語より後ろの候補になる。
const SYMBOL_COST: i16 = 12_000;
const EMOJI_COST: i16 = 13_000;
const EMOTICON_COST: i16 = 14_000;
/// 単漢字のコスト。読みごとに、一覧の順で大きくなる。
const SINGLE_KANJI_COST: i16 = 15_000;
const SINGLE_KANJI_COST_STEP: i16 = 10;

/// `src/data` の内容から、辞書の作成に必要な情報を読む。形式で表せずに除外した単語の
/// 数も返す。
pub(crate) fn read(source: &Path) -> Result<(DictionaryBuilder, usize)> {
    let text = |name: &str| {
        let path = source.join(name);
        fs::read_to_string(&path).with_context(|| format!("{} を読み取れない", path.display()))
    };
    let list = PosList::parse(&text("dictionary_oss/id.def")?)?;
    let special = list.special()?;
    let mut words = Words::new(DictionaryBuilder::new(list.len()));
    words.builder.set_special_pos(special)?;

    add_connections(
        &mut words.builder,
        &text("dictionary_oss/connection_single_column.txt")?,
        list.len(),
    )?;
    add_pos_rules(
        &mut words.builder,
        &list,
        &BoundaryRules::parse(&text("rules/segmenter.def")?, &list)?,
        &PenaltyRules::parse(&text("rules/boundary.def")?)?,
    )?;
    for index in 0..DICTIONARY_FILES {
        words.add_dictionary(&text(&format!("dictionary_oss/dictionary{index:02}.txt"))?)?;
    }
    for name in ["words", "places"] {
        words.add_manual(&text(&format!("dictionary_manual/{name}.tsv"))?, special)?;
    }
    words.add_symbols(&text("symbol/symbol.tsv")?, special.symbol)?;
    words.add_emoji(&text("emoji/emoji_data.tsv")?, special.symbol)?;
    words.add_emoticons(&text("emoticon/emoticon.tsv")?, special.symbol)?;
    words.add_single_kanji(&text("single_kanji/single_kanji.tsv")?, special.noun)?;
    Ok((words.builder, words.skipped))
}

fn add_connections(builder: &mut DictionaryBuilder, text: &str, dimension: usize) -> Result<()> {
    let mut lines = text.lines();
    let size: usize = lines.next().context("接続コストが空である")?.parse()?;
    ensure!(size == dimension, "接続コストと品詞の数が異なる");
    let ids = || (0..size).map(|id| u16::try_from(id).map(PosId::new));
    let mut costs = lines.map(str::parse::<i16>);
    for left_word in ids() {
        let left_word = left_word?;
        for right_word in ids() {
            let right_word = right_word?;
            let cost = costs.next().context("接続コストが足りない")??;
            // Mozc は、文頭と文末の接続コストを、ファイルの値によらず 0 とする。
            let cost = if (left_word, right_word) == (PosId::BOUNDARY, PosId::BOUNDARY) {
                0
            } else {
                cost
            };
            builder.set_connection_cost(left_word, right_word, cost)?;
        }
    }
    ensure!(costs.next().is_none(), "接続コストが多すぎる");
    Ok(())
}

fn add_pos_rules(
    builder: &mut DictionaryBuilder,
    list: &PosList,
    boundaries: &BoundaryRules,
    penalties: &PenaltyRules,
) -> Result<(), BuildError> {
    for (id, name) in list.iter() {
        let (prefix, suffix) = penalties.costs(name);
        builder.set_penalties(id, prefix, suffix)?;
        for (right_word, _) in list.iter() {
            // 文頭と文末は、必ず境界になる。
            if id == PosId::BOUNDARY
                || right_word == PosId::BOUNDARY
                || boundaries.is_boundary(id, right_word)
            {
                builder.set_boundary(id, right_word)?;
            }
        }
    }
    Ok(())
}

/// 辞書に追加する単語。
struct Words {
    builder: DictionaryBuilder,
    /// 追加した読みと表記の組。補助データの重複を除くために使う。
    known: HashSet<(String, String)>,
    skipped: usize,
}

impl Words {
    fn new(builder: DictionaryBuilder) -> Self {
        Self {
            builder,
            known: HashSet::new(),
            skipped: 0,
        }
    }

    fn add(
        &mut self,
        reading: &str,
        left: PosId,
        right: PosId,
        cost: i16,
        surface: &str,
    ) -> Result<()> {
        match self.builder.add_word(reading, left, right, cost, surface) {
            Ok(()) => {
                self.known.insert((reading.to_owned(), surface.to_owned()));
            }
            // 一部の記号の読みと、長い顔文字が該当する。
            Err(BuildError::UnsupportedReading(_) | BuildError::LongSurface(_)) => {
                self.skipped += 1;
            }
            Err(error) => return Err(error.into()),
        }
        Ok(())
    }

    /// 主辞書にない組だけを追加する。
    fn add_new(&mut self, reading: &str, id: PosId, cost: i16, surface: &str) -> Result<()> {
        let reading = kana::to_hiragana(reading);
        if self.known.contains(&(reading.clone(), surface.to_owned())) {
            return Ok(());
        }
        self.add(&reading, id, id, cost, surface)
    }

    /// 各行は、読み、左文脈 ID、右文脈 ID、コスト、表記の順に並ぶ。
    fn add_dictionary(&mut self, text: &str) -> Result<()> {
        for line in text.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields.as_slice() {
                [reading, left, right, cost, surface] => {
                    self.add(
                        reading,
                        PosId::new(left.parse()?),
                        PosId::new(right.parse()?),
                        cost.parse()?,
                        surface,
                    )?;
                }
                [_, _, _, _, _, SPELLING_CORRECTION] => {}
                _ => bail!("辞書の行を読み取れない: {line}"),
            }
        }
        Ok(())
    }

    /// 各行は、読み、表記、品詞名の順に並ぶ。
    fn add_manual(&mut self, text: &str, special: SpecialPos) -> Result<()> {
        for line in data_lines(text) {
            let fields: Vec<&str> = line.split('\t').collect();
            let [reading, surface, pos, ..] = fields.as_slice() else {
                bail!("手動で追加された単語を読み取れない: {line}");
            };
            let id = match *pos {
                "名詞" => special.noun,
                "名詞サ変" => special.verbal_noun,
                "副詞" => special.adverb,
                "地名" => special.place,
                "組織" => special.organization,
                "姓" => special.family_name,
                "名" => special.given_name,
                _ => special.proper_noun,
            };
            self.add_new(reading, id, MANUAL_WORD_COST, surface)?;
        }
        Ok(())
    }

    /// 2 列目が記号、3 列目が空白区切りの読みである。1 行目は見出しである。
    fn add_symbols(&mut self, text: &str, id: PosId) -> Result<()> {
        for line in data_lines(text).skip(1) {
            let mut fields = line.split('\t').skip(1);
            let (Some(symbol), Some(readings)) = (fields.next(), fields.next()) else {
                continue;
            };
            self.add_readings(readings, id, SYMBOL_COST, symbol)?;
        }
        Ok(())
    }

    /// 2 列目が絵文字、3 列目が空白区切りの読みである。
    fn add_emoji(&mut self, text: &str, id: PosId) -> Result<()> {
        for line in data_lines(text) {
            let mut fields = line.split('\t').skip(1);
            let (Some(emoji), Some(readings)) = (fields.next(), fields.next()) else {
                continue;
            };
            self.add_readings(readings, id, EMOJI_COST, emoji)?;
        }
        Ok(())
    }

    /// 1 列目が顔文字、2 列目が空白区切りの読みである。1 行目は見出しである。
    fn add_emoticons(&mut self, text: &str, id: PosId) -> Result<()> {
        for line in data_lines(text).skip(1) {
            if let Some((emoticon, rest)) = line.split_once('\t') {
                let readings = rest.split('\t').next().unwrap_or_default();
                self.add_readings(readings, id, EMOTICON_COST, emoticon)?;
            }
        }
        Ok(())
    }

    /// 各行は、読みと、続けて並べた漢字の組である。
    fn add_single_kanji(&mut self, text: &str, id: PosId) -> Result<()> {
        for line in data_lines(text) {
            let Some((reading, kanji)) = line.split_once('\t') else {
                bail!("単漢字の行を読み取れない: {line}");
            };
            let mut cost = SINGLE_KANJI_COST;
            for character in kanji
                .chars()
                .filter(|&character| !is_variation_selector(character))
            {
                self.add_new(reading, id, cost, &character.to_string())?;
                cost = cost.saturating_add(SINGLE_KANJI_COST_STEP);
            }
        }
        Ok(())
    }

    fn add_readings(&mut self, readings: &str, id: PosId, cost: i16, surface: &str) -> Result<()> {
        for reading in readings.split_whitespace() {
            // 記号だけの読みは、入力した記号が別の記号に変わる原因になる。
            if reading.chars().any(kana::is_hiragana) {
                self.add_new(reading, id, cost, surface)?;
            }
        }
        Ok(())
    }
}

fn data_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with("# "))
}

/// 直前の漢字の字形を指定する符号かどうかを返す。
const fn is_variation_selector(character: char) -> bool {
    matches!(character, '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}
