//! かな漢字変換。
//!
//! [`Converter::convert`] は、読みを文節に分けて変換する。[`Converter::learn`] に確定した文節を
//! 渡すと、以後の変換に反映する。
//!
//! ```
//! use kasane_engine::converter::{Converter, Request, Segment};
//! # use kasane_engine::dictionary::{Dictionary, PosId, builder::DictionaryBuilder};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # let noun = PosId::new(1);
//! # let mut builder = DictionaryBuilder::new(2);
//! # for (reading, cost, surface) in [("かんじ", 100, "漢字"), ("かんじ", 200, "感じ")] {
//! #     builder.add_word(reading, noun, noun, cost, surface)?;
//! # }
//! # let dictionary = Dictionary::new(builder.build()?)?;
//! let converter = Converter::new(dictionary);
//! let request = Request {
//!     reading: "かんじ",
//!     ..Request::default()
//! };
//! assert_eq!(converter.convert(request).surface(), "漢字");
//!
//! converter.learn(&[Segment::chosen("かんじ", "感じ")]);
//! assert_eq!(converter.convert(request).surface(), "感じ");
//! # Ok(())
//! # }
//! ```

use std::{
    collections::HashSet,
    sync::{
        PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
        atomic::{AtomicU64, Ordering},
    },
};

use jiff::civil::DateTime;

use crate::{
    dictionary::{Dictionary, PosId},
    history::{Analysis, History, Learned, Observation},
    lattice::{Constraint, ExtraWord, ExtraWords, Lattice, NoExtraWords, Path, Surroundings},
    model::{LanguageModel, Review, ReviewRequest},
    rewriter::{self, Variant},
    user_dictionary::UserDictionary,
};

mod reading;

/// 1 つの文節の候補として列挙する経路の数の上限。
const MAX_CANDIDATE_PATHS: usize = 80;
/// 続きの入力で変わりやすい、末尾の文節の数。
const UNSTABLE_SEGMENTS: usize = 2;
/// 学習していない表記のコスト。辞書にない候補を学習する時に使う。
const UNKNOWN_SURFACE_COST: i32 = 8_000;
/// 辞書を使って予測する、最小の読みの文字数。
const MIN_PREDICTION_LENGTH: usize = 3;

/// 変換結果の文節。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Segment {
    /// 読み。
    pub reading: String,
    /// 表記。
    pub surface: String,
    /// 最初の単語の左文脈 ID。
    left: PosId,
    /// 最後の単語の右文脈 ID。
    right: PosId,
    /// ユーザーが候補から選んだかどうか。
    pub(crate) is_selected: bool,
}

impl Segment {
    /// 変換していない文節を作る。
    #[must_use]
    pub fn unconverted(reading: impl Into<String>) -> Self {
        let reading = reading.into();
        Self {
            surface: reading.clone(),
            reading,
            left: PosId::BOUNDARY,
            right: PosId::BOUNDARY,
            is_selected: false,
        }
    }

    /// 変換候補と同じ文節を作る。
    #[must_use]
    pub fn chosen(reading: impl Into<String>, surface: impl Into<String>) -> Self {
        Self {
            surface: surface.into(),
            is_selected: true,
            ..Self::unconverted(reading)
        }
    }

    /// ユーザーが選んだ候補を反映する。
    pub fn select(&mut self, candidate: &Candidate) {
        self.surface.clone_from(&candidate.surface);
        if let Some((left, right)) = candidate.pos {
            (self.left, self.right) = (left, right);
        }
        self.is_selected = true;
    }
}

/// 読みの全体の変換結果。
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Conversion {
    /// 文節の列。
    pub segments: Vec<Segment>,
}

impl Conversion {
    /// 全体の読みを返す。
    #[must_use]
    pub fn reading(&self) -> String {
        self.segments
            .iter()
            .map(|segment| segment.reading.as_str())
            .collect()
    }

    /// 全体の表記を返す。
    #[must_use]
    pub fn surface(&self) -> String {
        self.segments
            .iter()
            .map(|segment| segment.surface.as_str())
            .collect()
    }
}

/// 文節の候補。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Candidate {
    /// 表記。
    pub surface: String,
    /// 表記の種類。通常の候補では `None` である。
    pub note: Option<&'static str>,
    pos: Option<(PosId, PosId)>,
}

impl Candidate {
    /// 品詞の情報を持たない候補を作る。
    pub fn new(surface: impl Into<String>) -> Self {
        Self {
            surface: surface.into(),
            note: None,
            pos: None,
        }
    }

    /// 表記の種類を加えた候補を返す。
    #[must_use]
    pub const fn with_note(mut self, note: &'static str) -> Self {
        self.note = Some(note);
        self
    }
}

/// 続きの予測。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Suggestion {
    /// 全体の読み。
    pub reading: String,
    /// 全体の表記。
    pub surface: String,
}

/// 変換の条件。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Request<'a> {
    /// ひらがなの読み。
    pub reading: &'a str,
    /// 挿入位置の前にある、確定済みの文字列。
    pub left_context: &'a str,
}

/// モデルを使う変換の制限。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Effort {
    /// 1 回の変換で、モデルを呼び出す回数の上限。
    pub max_reviews: usize,
}

/// 変換器。複数のスレッドから同時に使える。
#[derive(Debug)]
pub struct Converter {
    dictionary: Dictionary,
    user_dictionary: RwLock<UserDictionary>,
    history: RwLock<History>,
    /// 学習履歴を変更した回数。
    history_changes: AtomicU64,
}

/// ユーザー辞書と学習履歴にある単語。
struct PersonalWords<'a> {
    dictionary: &'a Dictionary,
    user_dictionary: RwLockReadGuard<'a, UserDictionary>,
    history: RwLockReadGuard<'a, History>,
    now: u64,
}

impl ExtraWords for PersonalWords<'_> {
    fn max_reading_length(&self) -> usize {
        self.user_dictionary
            .max_reading_length()
            .max(self.history.max_reading_length())
    }

    fn lookup(&self, reading: &str) -> Vec<ExtraWord> {
        self.user_dictionary
            .lookup(reading, self.dictionary.special_pos())
            .chain(self.history.lookup(reading, self.now, |entry| {
                analyze(self.dictionary, entry.reading(), entry.surface())
            }))
            .collect()
    }
}

impl Converter {
    /// 辞書だけを使う変換器を作る。
    #[must_use]
    pub fn new(dictionary: Dictionary) -> Self {
        Self {
            dictionary,
            user_dictionary: RwLock::default(),
            history: RwLock::default(),
            history_changes: AtomicU64::new(0),
        }
    }

    /// ユーザー辞書を置き換える。
    pub fn set_user_dictionary(&self, user_dictionary: UserDictionary) {
        *write(&self.user_dictionary) = user_dictionary;
    }

    /// ファイルから読んだ学習履歴を統合する。保存していない追加と削除は、変更せずに残す。
    pub fn merge_history(&self, saved: History) {
        write(&self.history).merge(saved);
    }

    /// `saved` の内容をファイルに保存したことを記録する。
    pub fn mark_history_saved(&self, saved: &History) {
        write(&self.history).mark_saved(saved);
    }

    /// 学習または削除で、学習履歴を変更した回数を返す。保存の要否を調べるために使う。
    #[must_use]
    pub fn history_changes(&self) -> u64 {
        self.history_changes.load(Ordering::Relaxed)
    }

    /// 学習履歴の複製を返す。
    #[must_use]
    pub fn history(&self) -> History {
        read(&self.history).clone()
    }

    fn personal_words(&self) -> PersonalWords<'_> {
        PersonalWords {
            dictionary: &self.dictionary,
            user_dictionary: read(&self.user_dictionary),
            history: read(&self.history),
            now: unix_time(),
        }
    }

    /// 辞書とコストだけを使って変換する。
    #[must_use]
    pub fn convert(&self, request: Request<'_>) -> Conversion {
        let words = self.personal_words();
        Lattice::new(&self.dictionary, &words, request.reading)
            .best_path(sentence(request.left_context), Constraint::default())
            .map_or_else(Conversion::default, |path| {
                self.split_into_segments(&path, request.reading)
            })
    }

    /// 検証済みの変換結果を保ちながら、文字を追加した読みを変換する。
    ///
    /// `reviewed` の末尾の文節を除く表記を固定する。固定すると、言語モデルの結果を待つ間に
    /// 前の文節の表記が元に戻る現象を防げる。固定できない場合は、全体を変換し直す。
    ///
    /// # Examples
    ///
    /// ```
    /// use kasane_engine::converter::{Conversion, Segment};
    /// # use kasane_engine::converter::{Converter, Request};
    /// # use kasane_engine::dictionary::{Dictionary, PosId, builder::DictionaryBuilder};
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let noun = PosId::new(1);
    /// # let mut builder = DictionaryBuilder::new(2);
    /// # for (reading, cost, surface) in [("かんじ", 100, "漢字"), ("かんじ", 200, "感じ")] {
    /// #     builder.add_word(reading, noun, noun, cost, surface)?;
    /// # }
    /// # let converter = Converter::new(Dictionary::new(builder.build()?)?);
    /// let request = Request {
    ///     reading: "かんじはいいね",
    ///     ..Request::default()
    /// };
    /// assert_eq!(converter.convert(request).surface(), "漢字はいいね");
    ///
    /// let reviewed = Conversion {
    ///     segments: vec![
    ///         Segment::chosen("かんじ", "感じ"),
    ///         Segment::unconverted("は"),
    ///         Segment::unconverted("いい"),
    ///     ],
    /// };
    /// let conversion = converter.convert_continuing(request, &reviewed);
    /// assert_eq!(conversion.surface(), "感じはいいね");
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn convert_continuing(&self, request: Request<'_>, reviewed: &Conversion) -> Conversion {
        let count = reviewed.segments.len().saturating_sub(UNSTABLE_SEGMENTS);
        let fixed = &reviewed.segments[..count];
        let join = |field: fn(&Segment) -> &str| fixed.iter().map(field).collect::<String>();
        let reading = join(|segment| &segment.reading);
        if reading.is_empty() || !request.reading.starts_with(&reading) {
            return self.convert(request);
        }
        let surface = join(|segment| &segment.surface);
        let constraint = Constraint {
            prefix: &surface,
            is_complete: false,
        };
        let path = {
            let words = self.personal_words();
            Lattice::new(&self.dictionary, &words, request.reading)
                .best_path(sentence(request.left_context), constraint)
        };
        path.map_or_else(
            || self.convert(request),
            |path| self.split_into_segments(&path, request.reading),
        )
    }

    /// 言語モデルで検証しながら変換する。
    ///
    /// モデルが候補の途中までを認めた場合は、認めた部分とモデルの提案を先頭に持つ
    /// 経路を探し直す。`is_cancelled` が `true` を返した場合と、モデルがエラーを返した
    /// 場合は、その時点の結果を返す。
    pub fn convert_with_model(
        &self,
        request: Request<'_>,
        model: &mut dyn LanguageModel,
        effort: Effort,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Conversion {
        let words = self.personal_words();
        if let Some(selection) = words.history.selection(request.reading) {
            // 同じ読みに対するユーザーの選択は、モデルの判断より優先する。
            let surface = selection.surface().to_owned();
            let constraint = Constraint {
                prefix: &surface,
                is_complete: true,
            };
            if let Some(path) = Lattice::new(&self.dictionary, &words, request.reading)
                .best_path(sentence(request.left_context), constraint)
            {
                return self.split_into_segments(&path, request.reading);
            }
        }
        let lattice = Lattice::new(&self.dictionary, &words, request.reading);
        // モデルの実行中に、確定した変換を学習できるようにする。
        drop(words);
        let surroundings = sentence(request.left_context);
        let Some(mut path) = lattice.best_path(surroundings, Constraint::default()) else {
            return Conversion::default();
        };
        for _ in 0..effort.max_reviews {
            if is_cancelled() {
                break;
            }
            let surface = path.surface();
            let review = model.review(ReviewRequest {
                reading: request.reading,
                left_context: request.left_context,
                candidate: &surface,
                preferred: &path.preferred_ranges(),
            });
            let (prefix, is_complete) = match review {
                Ok(Review::Accepted) => break,
                Ok(Review::Revise {
                    prefix,
                    is_complete,
                }) => (prefix, is_complete),
                Err(error) => {
                    log::warn!("言語モデルを使えない: {error}");
                    break;
                }
            };
            let constraint = Constraint {
                prefix: &prefix,
                is_complete,
            };
            match lattice.best_path(surroundings, constraint) {
                Some(revised) if revised.surface() != surface => path = revised,
                _ => break,
            }
        }
        self.split_into_segments(&path, request.reading)
    }

    /// 文節の候補を、優先する順に返す。
    ///
    /// 最初の候補は、現在の表記である。`spelling` には、文節に対応するキーの列を渡す。
    ///
    /// # Examples
    ///
    /// ```
    /// # use kasane_engine::converter::{Converter, Request};
    /// # use kasane_engine::dictionary::{Dictionary, PosId, builder::DictionaryBuilder};
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let noun = PosId::new(1);
    /// # let mut builder = DictionaryBuilder::new(2);
    /// # for (reading, cost, surface) in [("かんじ", 100, "漢字"), ("かんじ", 200, "感じ")] {
    /// #     builder.add_word(reading, noun, noun, cost, surface)?;
    /// # }
    /// # let converter = Converter::new(Dictionary::new(builder.build()?)?);
    /// let request = Request {
    ///     reading: "かんじ",
    ///     ..Request::default()
    /// };
    /// let segments = converter.convert(request).segments;
    /// let now = jiff::civil::date(2026, 1, 1).at(9, 0, 0, 0);
    /// let candidates = converter.candidates(&segments, 0, "kanji", now);
    /// assert_eq!(candidates[0].surface, "漢字");
    /// assert_eq!(candidates[1].surface, "感じ");
    /// // 文字の種類を変えた候補には、種類の名前が付く。
    /// let katakana = candidates.iter().find(|candidate| candidate.surface == "カンジ");
    /// assert!(katakana.is_some_and(|candidate| candidate.note.is_some()));
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn candidates(
        &self,
        segments: &[Segment],
        index: usize,
        spelling: &str,
        now: DateTime,
    ) -> Vec<Candidate> {
        let Some(segment) = segments.get(index) else {
            return Vec::new();
        };
        let surroundings = Surroundings {
            before: index
                .checked_sub(1)
                .map_or(PosId::BOUNDARY, |index| segments[index].right),
            after: segments
                .get(index + 1)
                .map_or(PosId::BOUNDARY, |next| next.left),
            continues: index > 0,
        };
        let paths = {
            let words = self.personal_words();
            Lattice::new(&self.dictionary, &words, &segment.reading)
                .best_paths(surroundings, MAX_CANDIDATE_PATHS)
        };

        let mut list = CandidateList::default();
        list.add(Candidate {
            surface: segment.surface.clone(),
            note: None,
            pos: Some((segment.left, segment.right)),
        });
        list.add_variants(rewriter::numbers(&segment.reading));
        for path in &paths {
            // 複数の文節にまたがる経路は、文節の候補として不自然である。
            if self.boundaries(path).next().is_none() {
                list.add(candidate(path));
            }
        }
        list.insert_after_first(rewriter::dates(&segment.reading, now));
        for word in self.dictionary.lookup(&segment.reading) {
            list.add(Candidate {
                surface: self.dictionary.surface(word, &segment.reading).into_owned(),
                note: None,
                pos: Some((word.left, word.right)),
            });
        }
        list.add_variants(rewriter::character_types(&segment.reading, spelling));
        list.candidates
    }

    /// `index` 番目の文節の読みを `length` 文字に変え、後ろの文節を変換し直す。
    ///
    /// 長さを変えられない場合は `None` を返す。
    ///
    /// # Examples
    ///
    /// ```
    /// # use kasane_engine::converter::{Converter, Request};
    /// # use kasane_engine::dictionary::{Dictionary, PosId, builder::DictionaryBuilder};
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let noun = PosId::new(1);
    /// # let mut builder = DictionaryBuilder::new(2);
    /// # for (reading, cost, surface) in [("きょう", 100, "今日"), ("うは", 100, "右派"), ("きょ", 100, "虚")] {
    /// #     builder.add_word(reading, noun, noun, cost, surface)?;
    /// # }
    /// # let converter = Converter::new(Dictionary::new(builder.build()?)?);
    /// let request = Request {
    ///     reading: "きょうは",
    ///     ..Request::default()
    /// };
    /// let segments = converter.convert(request).segments;
    /// let resized = converter.resize(&segments, 0, 2).ok_or("長さを変えられない")?;
    /// assert_eq!(resized.segments[0].surface, "虚");
    /// assert_eq!(resized.segments[1].surface, "右派");
    ///
    /// assert_eq!(converter.resize(&segments, 0, 0), None);
    /// # Ok(())
    /// # }
    /// ```
    #[must_use]
    pub fn resize(&self, segments: &[Segment], index: usize, length: usize) -> Option<Conversion> {
        let (fixed, rest) = segments.split_at_checked(index)?;
        let reading: String = rest
            .iter()
            .map(|segment| segment.reading.as_str())
            .collect();
        if length == 0 || length > reading.chars().count() {
            return None;
        }
        let end = reading
            .char_indices()
            .nth(length)
            .map_or(reading.len(), |(end, _)| end);
        let (target, following) = reading.split_at(end);

        let words = self.personal_words();
        let convert = |reading: &str, before: &[Segment]| {
            let surroundings = Surroundings {
                before: before
                    .last()
                    .map_or(PosId::BOUNDARY, |segment| segment.right),
                after: PosId::BOUNDARY,
                continues: !before.is_empty(),
            };
            Lattice::new(&self.dictionary, &words, reading)
                .best_path(surroundings, Constraint::default())
        };
        let mut resized = fixed.to_vec();
        let path = convert(target, &resized)?;
        resized.push(whole_segment(&path, target));
        if let Some(path) = convert(following, &resized) {
            resized.extend(self.split_into_segments(&path, following).segments);
        }
        Some(Conversion { segments: resized })
    }

    /// 入力の途中の読みから、続きを含む表記を予測する。
    #[must_use]
    pub fn suggest(&self, reading: &str, limit: usize) -> Vec<Suggestion> {
        let mut suggestions: Vec<Suggestion> = read(&self.history)
            .predict(reading, unix_time(), limit)
            .into_iter()
            .map(|entry| Suggestion {
                reading: entry.reading().to_owned(),
                surface: entry.surface().to_owned(),
            })
            .collect();
        if reading.chars().count() < MIN_PREDICTION_LENGTH {
            return suggestions;
        }
        for prediction in self.dictionary.predict(reading, limit) {
            let surface = self
                .dictionary
                .surface(prediction.word, &prediction.reading)
                .into_owned();
            if suggestions.len() < limit && suggestions.iter().all(|other| other.surface != surface)
            {
                suggestions.push(Suggestion {
                    reading: prediction.reading,
                    surface,
                });
            }
        }
        suggestions
    }

    /// 確定した変換を学習する。戻り値を [`Self::unlearn`] に渡すと、学習を取り消せる。
    pub fn learn(&self, segments: &[Segment]) -> Learned {
        let now = unix_time();
        self.history_changes.fetch_add(1, Ordering::Relaxed);
        let mut learned = Learned::default();
        let mut history = write(&self.history);
        let mut observe = |observation: &Observation<'_>| {
            learned.remember(&history, observation.reading);
            history.observe(observation, now);
        };
        for segment in segments {
            observe(&Observation {
                reading: &segment.reading,
                surface: &segment.surface,
                is_selected: segment.is_selected,
                is_phrase: false,
            });
        }
        if segments.len() > 1 {
            let join = |field: fn(&Segment) -> &str| segments.iter().map(field).collect::<String>();
            observe(&Observation {
                reading: &join(|segment| &segment.reading),
                surface: &join(|segment| &segment.surface),
                is_selected: segments.iter().any(|segment| segment.is_selected),
                is_phrase: true,
            });
        }
        drop(history);
        learned
    }

    /// 学習を取り消す。続けて行った学習は、新しいものから順に取り消す。
    ///
    /// ```
    /// # use kasane_engine::{
    /// #     converter::{Converter, Segment},
    /// #     dictionary::{Dictionary, builder::DictionaryBuilder},
    /// # };
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let dictionary = Dictionary::new(DictionaryBuilder::new(1).build()?)?;
    /// # let converter = Converter::new(dictionary);
    /// let learned = converter.learn(&[Segment::chosen("かんじ", "感じ")]);
    /// assert_eq!(converter.history().len(), 1);
    ///
    /// converter.unlearn(&learned);
    /// assert!(converter.history().is_empty());
    /// # Ok(())
    /// # }
    /// ```
    pub fn unlearn(&self, learned: &Learned) {
        self.history_changes.fetch_add(1, Ordering::Relaxed);
        write(&self.history).unlearn(learned);
    }

    /// 1 件の学習を削除する。学習していなかった場合は `false` を返す。
    pub fn forget(&self, reading: &str, surface: &str) -> bool {
        let is_removed = write(&self.history).remove(reading, surface).is_some();
        if is_removed {
            self.history_changes.fetch_add(1, Ordering::Relaxed);
        }
        is_removed
    }

    /// 文節の先頭になる単語の添字を返す。最初の単語を除く。
    fn boundaries<'a>(&'a self, path: &'a Path) -> impl Iterator<Item = usize> {
        path.words
            .windows(2)
            .enumerate()
            .filter(|(_, pair)| self.dictionary.is_boundary(pair[0].right, pair[1].left))
            .map(|(index, _)| index + 1)
    }

    fn split_into_segments(&self, path: &Path, reading: &str) -> Conversion {
        let mut segments = Vec::new();
        let mut start = 0;
        for end in self.boundaries(path).chain([path.words.len()]) {
            let words = &path.words[start..end];
            if let (Some(first), Some(last)) = (words.first(), words.last()) {
                segments.push(Segment {
                    reading: reading[first.range.start..last.range.end].to_owned(),
                    surface: words.iter().map(|word| word.surface.as_str()).collect(),
                    left: first.left,
                    right: last.right,
                    is_selected: false,
                });
            }
            start = end;
        }
        Conversion { segments }
    }
}

/// 表記を辞書の単語に分け、接続の情報を求める。
fn analyze(dictionary: &Dictionary, reading: &str, surface: &str) -> Analysis {
    let constraint = Constraint {
        prefix: surface,
        is_complete: true,
    };
    let noun = dictionary.special_pos().proper_noun;
    Lattice::new(dictionary, &NoExtraWords, reading)
        .best_path(Surroundings::SENTENCE, constraint)
        .and_then(|path| {
            let (first, last) = (path.words.first()?, path.words.last()?);
            Some(Analysis {
                left: first.left,
                right: last.right,
                cost: path.cost,
            })
        })
        .unwrap_or(Analysis {
            left: noun,
            right: noun,
            cost: UNKNOWN_SURFACE_COST,
        })
}

/// 重複のない候補の一覧。
#[derive(Default)]
struct CandidateList {
    candidates: Vec<Candidate>,
    surfaces: HashSet<String>,
}

impl CandidateList {
    fn add(&mut self, candidate: Candidate) {
        if self.surfaces.insert(candidate.surface.clone()) {
            self.candidates.push(candidate);
        } else if let Some(note) = candidate.note
            && let Some(known) = self
                .candidates
                .iter_mut()
                .find(|known| known.surface == candidate.surface)
        {
            known.note.get_or_insert(note);
        }
    }

    fn add_variants(&mut self, variants: Vec<Variant>) {
        for variant in variants {
            self.add(variant.into());
        }
    }

    /// 最初の候補の直後に加える。
    fn insert_after_first(&mut self, variants: Vec<Variant>) {
        let new: Vec<Candidate> = variants
            .into_iter()
            .map(Candidate::from)
            .filter(|candidate| self.surfaces.insert(candidate.surface.clone()))
            .collect();
        let position = self.candidates.len().min(1);
        self.candidates.splice(position..position, new);
    }
}

impl From<Variant> for Candidate {
    fn from(variant: Variant) -> Self {
        Self::new(variant.surface).with_note(variant.note)
    }
}

fn candidate(path: &Path) -> Candidate {
    Candidate {
        surface: path.surface(),
        note: None,
        pos: path
            .words
            .first()
            .zip(path.words.last())
            .map(|(first, last)| (first.left, last.right)),
    }
}

fn whole_segment(path: &Path, reading: &str) -> Segment {
    let (left, right) = candidate(path)
        .pos
        .unwrap_or((PosId::BOUNDARY, PosId::BOUNDARY));
    Segment {
        reading: reading.to_owned(),
        surface: path.surface(),
        left,
        right,
        is_selected: false,
    }
}

/// 前の文字列に続く文の条件を返す。
fn sentence(left_context: &str) -> Surroundings {
    let continues = left_context
        .chars()
        .next_back()
        .is_some_and(|last| !matches!(last, '。' | '！' | '？' | '\n'));
    Surroundings {
        continues,
        ..Surroundings::SENTENCE
    }
}

/// UNIX 時間を秒で返す。
fn unix_time() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs())
}

/// 他のスレッドの panic の後も、内容を使い続ける。更新の途中で panic する処理はない。
fn read<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(PoisonError::into_inner)
}

fn write<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use super::*;
    use crate::dictionary::builder::DictionaryBuilder;

    /// 実行中に変換を学習するモデル。
    struct Learns<'a>(&'a Converter);

    impl LanguageModel for Learns<'_> {
        fn review(&mut self, _: ReviewRequest<'_>) -> Result<Review, Box<dyn Error + Send + Sync>> {
            // `learn` は書き込みのロックを待つため、先にロックの状態を確かめる。
            assert!(self.0.history.try_write().is_ok());
            self.0.learn(&[Segment::chosen("あい", "藍")]);
            Ok(Review::Accepted)
        }
    }

    #[test]
    fn learns_while_the_model_is_running() {
        let dictionary = DictionaryBuilder::new(1).build().unwrap();
        let converter = Converter::new(Dictionary::new(dictionary).unwrap());
        let request = Request {
            reading: "かさね",
            left_context: "",
        };
        let effort = Effort { max_reviews: 1 };
        converter.convert_with_model(request, &mut Learns(&converter), effort, &|| false);
        assert_eq!(converter.history().len(), 1);
    }
}
