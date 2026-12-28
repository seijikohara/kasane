//! 確定した変換の学習。
//!
//! 学習は 2 つの目的に使う。文節の学習は、同じ読みの変換結果を変える。文の学習は、
//! 入力の途中で続きを予測する。

use std::collections::HashMap;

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
    /// 読み。
    pub reading: String,
    /// 確定した表記。
    pub surface: String,
    /// 確定した回数。
    pub count: u32,
    /// 最後に確定した時刻(UNIX 時間の秒)。
    pub last_used: u64,
    /// ユーザーが候補から選んだかどうか。
    pub is_selected: bool,
    /// 複数の文節を含む文かどうか。
    pub is_phrase: bool,
    /// 接続の情報。辞書の更新で変わるため、保存しない。
    #[serde(skip)]
    pub(crate) analysis: Option<Analysis>,
}

/// 学習した変換の一覧。
#[derive(Clone, Debug, Default)]
pub struct History {
    entries: HashMap<String, Vec<HistoryEntry>>,
    max_reading_length: usize,
}

/// 学習する変換。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Observation<'a> {
    pub(crate) reading: &'a str,
    pub(crate) surface: &'a str,
    pub(crate) is_selected: bool,
    pub(crate) is_phrase: bool,
    pub(crate) analysis: Option<Analysis>,
}

impl History {
    /// 保存した内容を読む。各行は 1 件の JSON である。読み取れない行を無視する。
    #[must_use]
    pub fn from_json_lines(text: &str) -> Self {
        let mut history = Self::default();
        for (index, line) in text.lines().enumerate() {
            match serde_json::from_str::<HistoryEntry>(line) {
                Ok(entry) => history.insert(entry),
                // エラーの説明は、入力した文字列を含むことがある。
                Err(_) => log::warn!("学習履歴の {} 行目を読み取れない", index + 1),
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

    pub(crate) fn iter_mut(&mut self) -> impl Iterator<Item = &mut HistoryEntry> {
        self.entries.values_mut().flatten()
    }

    /// 1 件を削除する。
    pub fn remove(&mut self, reading: &str, surface: &str) {
        if let Some(entries) = self.entries.get_mut(reading) {
            entries.retain(|entry| entry.surface != surface);
            if entries.is_empty() {
                self.entries.remove(reading);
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
            entry.analysis = observation.analysis.or(entry.analysis);
            return;
        }
        self.insert(HistoryEntry {
            reading: observation.reading.to_owned(),
            surface: observation.surface.to_owned(),
            count: 1,
            last_used: now,
            is_selected: observation.is_selected,
            is_phrase: observation.is_phrase,
            analysis: observation.analysis,
        });
        if self.len() > MAX_ENTRIES {
            self.discard_old_entries();
        }
    }

    fn discard_old_entries(&mut self) {
        let mut times: Vec<u64> = self.iter().map(|entry| entry.last_used).collect();
        times.sort_unstable_by(|a, b| b.cmp(a));
        let oldest = times.get(RETAINED_ENTRIES).copied().unwrap_or(0);
        for entries in self.entries.values_mut() {
            entries.retain(|entry| entry.last_used > oldest);
        }
        self.entries.retain(|_, entries| !entries.is_empty());
    }

    pub(crate) fn max_reading_length(&self) -> usize {
        self.max_reading_length
    }

    /// 読みが完全に一致する学習を、ラティスの単語として返す。
    pub(crate) fn lookup(&self, reading: &str, now: u64) -> impl Iterator<Item = ExtraWord> {
        self.entries
            .get(reading)
            .into_iter()
            .flatten()
            .filter_map(move |entry| {
                let analysis = entry.analysis?;
                Some(ExtraWord {
                    left: analysis.left,
                    right: analysis.right,
                    cost: analysis.cost - entry.bonus(now),
                    surface: entry.surface.clone(),
                    is_preferred: entry.is_selected,
                })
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
            analysis: Some(Analysis {
                left: 1,
                right: 1,
                cost: 5_000,
            }),
        }
    }

    fn cost(history: &History, reading: &str, surface: &str, now: u64) -> i32 {
        history
            .lookup(reading, now)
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
    fn restores_saved_entries_without_the_analysis() {
        let mut history = History::default();
        history.observe(&observation("こうえん", "講演", true), NOW);
        let restored = History::from_json_lines(&format!("壊れた行\n{}", history.to_json_lines()));
        assert_eq!(restored.len(), 1);
        assert_eq!(restored.lookup("こうえん", NOW).count(), 0);
        assert_eq!(restored.selection("こうえん").unwrap().surface, "講演");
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
    fn ignores_short_and_long_readings() {
        let mut history = History::default();
        history.observe(&observation("は", "葉", true), NOW);
        history.observe(&observation(&"あ".repeat(41), "長い", true), NOW);
        assert!(history.is_empty());
    }
}
