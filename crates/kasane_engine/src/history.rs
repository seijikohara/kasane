//! 確定した変換の学習。
//!
//! 学習は 2 つの目的に使う。文節の学習は、同じ読みの変換結果を変える。文の学習は、
//! 入力の途中で続きを予測する。
//!
//! 記録は [`Converter::learn`](crate::converter::Converter::learn) が作る。[`History`] は、記録の保存と
//! 削除を扱う。
//!
//! ```
//! use kasane_engine::history::History;
//!
//! let saved = r#"{"reading":"かんじ","surface":"感じ","count":1,"last_used":0,"is_selected":true,"is_phrase":false}"#;
//! let mut history = History::from_json_lines(saved);
//! assert_eq!(history.len(), 1);
//! assert_eq!(history.to_json_lines().trim_end(), saved);
//!
//! history.remove("かんじ", "感じ");
//! assert!(history.is_empty());
//! ```

use std::{
    collections::{HashMap, HashSet},
    sync::OnceLock,
};

use serde::{Deserialize, Serialize};

use crate::{dictionary::PosId, lattice::ExtraWord};

/// 記録する件数の上限。超えた場合は、最後に使った時刻の古いものから削除する。
const MAX_ENTRIES: usize = 10_000;
/// 上限を超えた時に残す件数。削除の処理を毎回行わないため、上限より少なくする。
const RETAINED_ENTRIES: usize = 9_000;

/// ユーザーが候補から選んだ表記を優先する度合い。Mozc のコストでは、約 400 倍の
/// 生起確率の差に相当する。
const SELECTION_BONUS: i32 = 3_000;
/// 変更せずに確定した表記を、1 回ごとに優先する度合い。
const REPETITION_BONUS: i32 = 150;
/// 優先の度合いに数える確定の回数の上限。
const MAX_REPETITIONS: u32 = 5;
/// 優先の度合いが半分になる期間(秒)。
const HALF_LIFE: u64 = 60 * 24 * 60 * 60;
/// 文の学習で記録する読みの最大の文字数。
const MAX_PHRASE_LENGTH: usize = 40;
/// 1 文字の読みは助詞などと区別できないため、文節として学習しない。
const MIN_SEGMENT_LENGTH: usize = 2;

/// 辞書を使って求めた、学習した表記の接続の情報。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Analysis {
    pub(crate) left: PosId,
    pub(crate) right: PosId,
    pub(crate) cost: i32,
}

/// 学習した 1 件の変換。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    reading: String,
    surface: String,
    count: u32,
    last_used: u64,
    is_selected: bool,
    is_phrase: bool,
    /// 接続の情報。辞書の更新で変わるため、保存しない。最初に変換で使う時に求める。
    #[serde(skip)]
    analysis: OnceLock<Analysis>,
    /// ファイルに保存済みかどうか。
    #[serde(skip)]
    is_saved: bool,
}

/// 学習した変換の一覧。
#[derive(Clone, Debug, Default)]
pub struct History {
    entries: HashMap<String, Vec<HistoryEntry>>,
    max_reading_length: usize,
    /// 削除した記録のうち、ファイルに残っている記録の読みと表記。
    removed: HashSet<(String, String)>,
}

/// 1 回の学習の前の記録。[`Converter::unlearn`](crate::converter::Converter::unlearn) で、
/// 学習を取り消す時に使う。
#[derive(Clone, Debug, Default)]
pub struct Learned {
    /// 学習した読みと、学習の前にあった記録。
    before: HashMap<String, Vec<HistoryEntry>>,
}

impl Learned {
    /// 学習の前に、同じ読みの記録を控える。
    pub(crate) fn remember(&mut self, history: &History, reading: &str) {
        self.before
            .entry(reading.to_owned())
            .or_insert_with(|| history.entries.get(reading).cloned().unwrap_or_default());
    }
}

/// 学習する変換。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Observation<'a> {
    pub(crate) reading: &'a str,
    pub(crate) surface: &'a str,
    pub(crate) is_selected: bool,
    pub(crate) is_phrase: bool,
}

impl History {
    /// 記録のない学習履歴を作る。
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 保存した内容を読む。各行は 1 件の JSON である。読み取れない行と、変換に使えない記録を
    /// 無視する。
    #[must_use]
    pub fn from_json_lines(text: &str) -> Self {
        let mut history = Self::default();
        for (index, line) in text.lines().enumerate() {
            match serde_json::from_str::<HistoryEntry>(line) {
                Ok(entry) if entry.is_usable() => history.insert(HistoryEntry {
                    is_saved: true,
                    ..entry
                }),
                // エラーの説明は、入力した文字列を含むことがある。
                _ => log::warn!("学習履歴の {} 行目を読み取れない", index + 1),
            }
        }
        history
    }

    /// 保存する内容を返す。
    #[must_use]
    pub fn to_json_lines(&self) -> String {
        let mut text = String::new();
        for entry in self.iter() {
            // 文字列と整数だけの構造体であるため、変換は失敗しない。
            if let Ok(line) = serde_json::to_string(entry) {
                text.push_str(&line);
                text.push('\n');
            }
        }
        text
    }

    /// 記録した件数を返す。
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.values().map(Vec::len).sum()
    }

    /// 記録がない場合に `true` を返す。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 学習した変換を、順序を定めずに返す。
    pub fn iter(&self) -> impl Iterator<Item = &HistoryEntry> {
        self.entries.values().flatten()
    }

    /// 1 件を削除し、削除した記録を返す。
    pub fn remove(&mut self, reading: &str, surface: &str) -> Option<HistoryEntry> {
        let entries = self.entries.get_mut(reading)?;
        let removed = entries
            .extract_if(.., |entry| entry.surface == surface)
            .last();
        if removed.as_ref().is_some_and(|entry| entry.is_saved) {
            self.removed
                .insert((reading.to_owned(), surface.to_owned()));
        }
        if entries.is_empty() {
            self.entries.remove(reading);
        }
        removed
    }

    /// 削除した記録を元に戻す。同じ読みと表記の記録がある場合と、変換に使えない記録を渡した
    /// 場合は、変更しない。
    pub fn restore(&mut self, entry: HistoryEntry) {
        if !entry.is_usable() || self.find_mut(&entry.reading, &entry.surface).is_some() {
            return;
        }
        let key = (entry.reading.clone(), entry.surface.clone());
        // 削除をファイルに書き込む前は、記録がファイルに残っている。
        let is_saved = self.removed.remove(&key);
        self.insert(HistoryEntry { is_saved, ..entry });
    }

    fn find_mut(&mut self, reading: &str, surface: &str) -> Option<&mut HistoryEntry> {
        self.entries
            .get_mut(reading)?
            .iter_mut()
            .find(|entry| entry.surface == surface)
    }

    /// ファイルから読んだ内容を統合する。
    ///
    /// 保存していない追加と削除は、変更せずに残す。保存済みの記録が `saved` にない場合は、
    /// 別のプロセスが削除したと判断し、記録を削除する。
    pub(crate) fn merge(&mut self, mut saved: Self) {
        let mut merged = Self {
            removed: std::mem::take(&mut self.removed),
            ..Self::default()
        };
        for mut entry in std::mem::take(&mut self.entries).into_values().flatten() {
            let is_in_file = saved.find_mut(&entry.reading, &entry.surface).is_some();
            if is_in_file || !entry.is_saved {
                entry.is_saved = is_in_file;
                merged.insert(entry);
            }
        }
        for entry in saved.entries.into_values().flatten() {
            let key = (entry.reading.clone(), entry.surface.clone());
            if !merged.removed.contains(&key) && merged.find_mut(&key.0, &key.1).is_none() {
                merged.insert(entry);
            }
        }
        *self = merged;
    }

    /// `saved` の内容をファイルに保存したことを記録する。
    pub(crate) fn mark_saved(&mut self, saved: &Self) {
        self.removed.retain(|key| !saved.removed.contains(key));
        for entry in saved.iter() {
            if let Some(entry) = self.find_mut(&entry.reading, &entry.surface) {
                entry.is_saved = true;
            } else {
                // 書き込みの間に削除した記録は、ファイルに残っている。
                self.removed
                    .insert((entry.reading.clone(), entry.surface.clone()));
            }
        }
    }

    fn insert(&mut self, entry: HistoryEntry) {
        self.max_reading_length = self.max_reading_length.max(entry.reading.chars().count());
        self.entries
            .entry(entry.reading.clone())
            .or_default()
            .push(entry);
    }

    /// 確定した変換を記録する。
    pub(crate) fn observe(&mut self, observation: &Observation<'_>, now: u64) {
        let length = observation.reading.chars().count();
        if !(MIN_SEGMENT_LENGTH..=MAX_PHRASE_LENGTH).contains(&length) {
            return;
        }
        let entries = self
            .entries
            .entry(observation.reading.to_owned())
            .or_default();
        if observation.is_selected {
            // 別の表記を選んだため、以前の選択を優先しない。
            for entry in entries.iter_mut() {
                entry.is_selected = false;
                entry.count = entry.count.div_ceil(2);
            }
        }
        if let Some(entry) = entries
            .iter_mut()
            .find(|entry| entry.surface == observation.surface)
        {
            entry.count = entry.count.saturating_add(1);
            entry.last_used = now;
            entry.is_selected |= observation.is_selected;
            entry.is_phrase &= observation.is_phrase;
            return;
        }
        self.insert(HistoryEntry {
            reading: observation.reading.to_owned(),
            surface: observation.surface.to_owned(),
            count: 1,
            last_used: now,
            is_selected: observation.is_selected,
            is_phrase: observation.is_phrase,
            analysis: OnceLock::new(),
            is_saved: false,
        });
        if self.len() > MAX_ENTRIES {
            self.discard_old_entries();
        }
    }

    /// 学習を取り消し、記録を学習の前の内容に戻す。学習の後に削除した記録は、元に戻さない。
    pub(crate) fn unlearn(&mut self, learned: &Learned) {
        for (reading, before) in &learned.before {
            let surfaces: Vec<String> = self
                .entries
                .get(reading)
                .into_iter()
                .flatten()
                .map(|entry| entry.surface.clone())
                .collect();
            for surface in surfaces {
                let Some(previous) = before.iter().find(|entry| entry.surface == surface) else {
                    self.remove(reading, &surface);
                    continue;
                };
                if let Some(entry) = self.find_mut(reading, &surface) {
                    *entry = HistoryEntry {
                        // 学習の後に、ファイルに保存したことがある。
                        is_saved: entry.is_saved,
                        ..previous.clone()
                    };
                }
            }
        }
    }

    fn discard_old_entries(&mut self) {
        let mut times: Vec<u64> = self.iter().map(|entry| entry.last_used).collect();
        times.sort_unstable_by(|a, b| b.cmp(a));
        let oldest = times.get(RETAINED_ENTRIES).copied().unwrap_or(0);
        for entries in self.entries.values_mut() {
            for entry in entries.extract_if(.., |entry| entry.last_used <= oldest) {
                if entry.is_saved {
                    self.removed.insert((entry.reading, entry.surface));
                }
            }
        }
        self.entries.retain(|_, entries| !entries.is_empty());
    }

    pub(crate) const fn max_reading_length(&self) -> usize {
        self.max_reading_length
    }

    /// 読みが完全に一致する文節の学習を、ラティスの単語として返す。
    ///
    /// 文の学習を含めない。文の全体が 1 つの文節になり、一部を直せなくなるためである。
    pub(crate) fn lookup(
        &self,
        reading: &str,
        now: u64,
        analyze: impl Fn(&HistoryEntry) -> Analysis,
    ) -> impl Iterator<Item = ExtraWord> {
        self.entries
            .get(reading)
            .into_iter()
            .flatten()
            .filter(|entry| !entry.is_phrase)
            .map(move |entry| {
                let analysis = entry.analysis.get_or_init(|| analyze(entry));
                ExtraWord {
                    left: analysis.left,
                    right: analysis.right,
                    cost: analysis.cost - entry.bonus(now),
                    surface: entry.surface.clone(),
                    is_preferred: entry.is_selected,
                }
            })
    }

    /// 読みの全体について、ユーザーが最後に選んだ表記を返す。
    pub(crate) fn selection(&self, reading: &str) -> Option<&HistoryEntry> {
        self.entries
            .get(reading)?
            .iter()
            .filter(|entry| entry.is_selected)
            .max_by_key(|entry| entry.last_used)
    }

    /// `prefix` で始まり、`prefix` より長い読みの学習を、優先する順に返す。
    pub(crate) fn predict(&self, prefix: &str, now: u64, limit: usize) -> Vec<&HistoryEntry> {
        let mut entries: Vec<&HistoryEntry> = self
            .iter()
            .filter(|entry| entry.reading.len() > prefix.len() && entry.reading.starts_with(prefix))
            .collect();
        entries.sort_by(|a, b| {
            (b.bonus(now), b.last_used, &b.surface).cmp(&(a.bonus(now), a.last_used, &a.surface))
        });
        entries.truncate(limit);
        entries
    }
}

impl HistoryEntry {
    /// 読みを返す。
    #[must_use]
    pub fn reading(&self) -> &str {
        &self.reading
    }

    /// 確定した表記を返す。
    #[must_use]
    pub fn surface(&self) -> &str {
        &self.surface
    }

    /// 確定した回数を返す。
    #[must_use]
    pub const fn count(&self) -> u32 {
        self.count
    }

    /// 最後に確定した時刻(UNIX 時間の秒)を返す。
    #[must_use]
    pub const fn last_used(&self) -> u64 {
        self.last_used
    }

    /// ユーザーが候補から選んだかどうかを返す。
    #[must_use]
    pub const fn is_selected(&self) -> bool {
        self.is_selected
    }

    /// 複数の文節を含む文かどうかを返す。
    #[must_use]
    pub const fn is_phrase(&self) -> bool {
        self.is_phrase
    }

    /// 変換に使えるかどうかを返す。空の表記を使うと、入力した文字列が消える。
    fn is_usable(&self) -> bool {
        [&self.reading, &self.surface]
            .into_iter()
            .all(|text| !text.is_empty() && !text.chars().any(char::is_control))
    }

    /// 優先する度合いを返す。最後の確定から時間が経つと小さくなる。
    fn bonus(&self, now: u64) -> i32 {
        let repetitions = i32::try_from(self.count.min(MAX_REPETITIONS)).unwrap_or(0);
        let selection = if self.is_selected { SELECTION_BONUS } else { 0 };
        let half_lives = now.saturating_sub(self.last_used) / HALF_LIFE;
        let shift = u32::try_from(half_lives)
            .unwrap_or(u32::MAX)
            .min(i32::BITS - 1);
        (selection + repetitions * REPETITION_BONUS) >> shift
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn observation<'a>(reading: &'a str, surface: &'a str, is_selected: bool) -> Observation<'a> {
        Observation {
            reading,
            surface,
            is_selected,
            is_phrase: false,
        }
    }

    fn analyze(_: &HistoryEntry) -> Analysis {
        Analysis {
            left: PosId::new(1),
            right: PosId::new(1),
            cost: 5_000,
        }
    }

    fn cost(history: &History, reading: &str, surface: &str, now: u64) -> i32 {
        history
            .lookup(reading, now, analyze)
            .find(|word| word.surface == surface)
            .unwrap()
            .cost
    }

    #[test]
    fn prefers_the_latest_selection() {
        let mut history = History::default();
        history.observe(&observation("こうえん", "講演", true), NOW);
        assert_eq!(cost(&history, "こうえん", "講演", NOW), 1_850);

        history.observe(&observation("こうえん", "公園", true), NOW + 1);
        assert_eq!(history.selection("こうえん").unwrap().surface, "公園");
        let [lecture, park] =
            ["講演", "公園"].map(|surface| cost(&history, "こうえん", surface, NOW + 1));
        assert!(park < lecture);
    }

    #[test]
    fn does_not_restore_an_unusable_entry() {
        let entry: HistoryEntry = serde_json::from_str(
            r#"{"reading":"あい","surface":"","count":1,"last_used":0,"is_selected":true,"is_phrase":false}"#,
        )
        .unwrap();
        let mut history = History::new();
        history.restore(entry);
        assert!(history.is_empty());
    }

    #[test]
    fn restores_a_removed_entry() {
        let mut saved = History::default();
        saved.observe(&observation("こうえん", "講演", true), NOW);
        let text = saved.to_json_lines();
        let mut history = History::from_json_lines(&text);
        let entry = history.remove("こうえん", "講演").unwrap();
        assert_eq!(history.remove("こうえん", "講演"), None);

        history.restore(entry.clone());
        history.restore(entry);
        assert_eq!(history.to_json_lines(), text);
        // 復元した記録は、ファイルの内容を統合しても消えない。
        history.merge(History::from_json_lines(&text));
        assert_eq!(history.len(), 1);
    }

    #[test]
    fn returns_to_the_entries_before_learning() {
        let mut history = History::new();
        history.observe(&observation("こうえん", "公園", true), NOW);
        history.observe(&observation("こうえん", "後援", false), NOW);
        let before = history.clone();

        let mut learned = Learned::default();
        learned.remember(&history, "こうえん");
        history.observe(&observation("こうえん", "公演", true), NOW + 1);
        assert_eq!(history.selection("こうえん").unwrap().surface(), "公演");
        // 学習をファイルに保存した後と、学習の後に別の記録を削除した後も取り消せる。
        history.mark_saved(&history.clone());
        history.remove("こうえん", "後援");
        history.unlearn(&learned);

        let selection = history.selection("こうえん").unwrap();
        assert_eq!(selection.surface(), "公園");
        assert_eq!(
            selection.count(),
            before.selection("こうえん").unwrap().count()
        );
        assert_eq!(history.len(), 1);
        // 保存した学習を、ファイルからも取り除く。
        history.merge(History::from_json_lines(
            r#"{"reading":"こうえん","surface":"公演","count":1,"last_used":1,"is_selected":true,"is_phrase":false}"#,
        ));
        assert!(history.iter().all(|entry| entry.surface() != "公演"));
    }

    #[test]
    fn restores_an_entry_after_saving_the_removal() {
        let mut saved = History::default();
        saved.observe(&observation("こうえん", "講演", true), NOW);
        let mut history = History::from_json_lines(&saved.to_json_lines());
        let entry = history.remove("こうえん", "講演").unwrap();
        history.mark_saved(&history.clone());

        // ファイルに記録がないため、復元した記録は、保存していない追加として残る。
        history.restore(entry);
        history.merge(History::default());
        assert_eq!(history.len(), 1);
    }

    #[test]
    fn forgets_with_time() {
        let mut history = History::default();
        history.observe(&observation("こうえん", "講演", true), NOW);
        let later = cost(&history, "こうえん", "講演", NOW + HALF_LIFE);
        assert_eq!(
            later,
            5_000 - i32::midpoint(SELECTION_BONUS, REPETITION_BONUS)
        );
        assert_eq!(
            cost(&history, "こうえん", "講演", NOW + 100 * HALF_LIFE),
            5_000
        );
    }

    #[test]
    fn restores_saved_entries() {
        let mut history = History::default();
        history.observe(&observation("こうえん", "講演", true), NOW);
        let restored = History::from_json_lines(&format!("壊れた行\n{}", history.to_json_lines()));
        assert_eq!(restored.len(), 1);
        assert_eq!(cost(&restored, "こうえん", "講演", NOW), 1_850);
        assert_eq!(restored.selection("こうえん").unwrap().surface, "講演");
    }

    #[test]
    fn ignores_saved_entries_that_would_erase_the_input() {
        let line = |reading: &str, surface: &str| {
            let entry = serde_json::json!({
                "reading": reading,
                "surface": surface,
                "count": 1,
                "last_used": NOW,
                "is_selected": true,
                "is_phrase": false,
            });
            format!("{entry}\n")
        };
        assert_eq!(History::from_json_lines(&line("きょう", "今日")).len(), 1);
        for (reading, surface) in [
            ("きょう", ""),
            ("", "今日"),
            ("きょう", "\n"),
            ("きょう", "\0"),
        ] {
            let history = History::from_json_lines(&line(reading, surface));
            assert!(history.is_empty(), "{reading:?} {surface:?}");
        }
    }

    #[test]
    fn uses_sentences_only_for_predictions() {
        let mut history = History::default();
        let sentence = Observation {
            is_phrase: true,
            ..observation("きょうははれ", "今日は晴れ", false)
        };
        history.observe(&sentence, NOW);
        assert_eq!(history.lookup("きょうははれ", NOW, analyze).count(), 0);
        assert_eq!(history.predict("きょう", NOW, 1).len(), 1);
    }

    #[test]
    fn predicts_from_a_prefix() {
        let mut history = History::default();
        history.observe(
            &observation("おせわになります", "お世話になります", false),
            NOW,
        );
        history.observe(
            &observation("おせわになっております", "お世話になっております", true),
            NOW,
        );
        let surfaces: Vec<&str> = history
            .predict("おせわ", NOW, 5)
            .iter()
            .map(|entry| entry.surface.as_str())
            .collect();
        assert_eq!(surfaces, ["お世話になっております", "お世話になります"]);
        assert!(history.predict("おせわになります", NOW, 5).is_empty());
    }

    #[test]
    fn limits_the_number_of_entries() {
        let mut history = History::default();
        for index in 0..=MAX_ENTRIES {
            let reading = format!("あい{index}");
            history.observe(&observation(&reading, "表記", false), NOW + index as u64);
        }
        assert_eq!(history.len(), RETAINED_ENTRIES);
        assert!(history.selection("あい0").is_none());
        history.remove(&format!("あい{MAX_ENTRIES}"), "表記");
        assert_eq!(history.len(), RETAINED_ENTRIES - 1);
    }

    #[test]
    fn removes_discarded_entries_from_the_file() {
        let mut history = History::default();
        for index in 0..MAX_ENTRIES {
            let reading = format!("あい{index}");
            history.observe(&observation(&reading, "表記", false), NOW + index as u64);
        }
        history.mark_saved(&history.clone());
        let file = History::from_json_lines(&history.to_json_lines());
        history.observe(&observation("さいご", "最後", false), NOW * 2);
        history.merge(file);
        assert_eq!(history.len(), RETAINED_ENTRIES);
    }

    /// ファイルへの保存と、別のプロセスによる削除の後の、統合の結果を確かめる。
    #[test]
    fn merges_changes_of_another_process() {
        let surfaces = |history: &History| {
            let mut surfaces: Vec<String> =
                history.iter().map(|entry| entry.surface.clone()).collect();
            surfaces.sort();
            surfaces
        };
        let mut history = History::default();
        for surface in ["会う", "合う", "遭う"] {
            history.observe(&observation("あう", surface, false), NOW);
        }
        history.mark_saved(&history.clone());
        let mut file = History::from_json_lines(&history.to_json_lines());

        // 別のプロセスが 1 件を削除する間に、別の 1 件を追加し、さらに 1 件を削除する。
        file.remove("あう", "会う");
        history.observe(&observation("あい", "藍", false), NOW);
        history.remove("あう", "合う");
        let file = History::from_json_lines(&file.to_json_lines());
        history.merge(file.clone());
        assert_eq!(surfaces(&history), ["藍", "遭う"]);

        // 保存するまでは、同じ内容を読み直しても結果が変わらない。
        history.merge(file);
        assert_eq!(surfaces(&history), ["藍", "遭う"]);
    }

    #[test]
    fn keeps_a_removal_made_while_saving() {
        let mut history = History::default();
        history.observe(&observation("あい", "藍", false), NOW);
        let saved = history.clone();
        history.remove("あい", "藍");
        history.mark_saved(&saved);
        history.merge(History::from_json_lines(&saved.to_json_lines()));
        assert!(history.is_empty());
    }

    #[test]
    fn ignores_short_and_long_readings() {
        let mut history = History::default();
        history.observe(&observation("は", "葉", true), NOW);
        history.observe(&observation(&"あ".repeat(41), "長い", true), NOW);
        assert!(history.is_empty());
    }
}
