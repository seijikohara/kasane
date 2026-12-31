//! キー入力から、画面の表示と確定する文字列を決める状態機械。
//!
//! [`Session`] は 1 つの入力欄に対応する。OS の API に依存しないため、すべての操作を
//! テストで再現できる。
//!
//! ```
//! use std::sync::Arc;
//!
//! use kasane_engine::{
//!     converter::Converter,
//!     session::{DictionaryOnly, Key, KeyEvent, Session, Settings},
//! };
//! # use kasane_engine::dictionary::{Dictionary, PosId, builder::DictionaryBuilder};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! # let noun = PosId::new(1);
//! # let mut builder = DictionaryBuilder::new(2);
//! # for (reading, cost, surface) in [("かさね", 100, "重ね")] {
//! #     builder.add_word(reading, noun, noun, cost, surface)?;
//! # }
//! # let dictionary = Dictionary::new(builder.build()?)?;
//! let converter = Arc::new(Converter::new(dictionary));
//! let mut session = Session::new(converter, DictionaryOnly, Settings::default());
//! for key in "kasane".chars() {
//!     session.handle(KeyEvent::new(Key::Character(key)));
//! }
//! // ライブ変換により、入力の途中で変換結果を表示する。
//! assert_eq!(session.view().text(), "重ね");
//!
//! let outcome = session.handle(KeyEvent::new(Key::Enter));
//! assert_eq!(outcome.committed, "重ね");
//! assert!(session.is_idle());
//! # Ok(())
//! # }
//! ```

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::{
    composition::{Composition, TextStyle, Width},
    converter::{Candidate, Conversion, Converter, Request, Segment, Suggestion},
    history::Learned,
    kana, rewriter,
    romaji::Table,
};

/// 1 ページに表示する候補の数。数字キー 1 から 9 で選べる数である。
pub const PAGE_SIZE: usize = 9;
/// 表示する予測の数。
const MAX_SUGGESTIONS: usize = 4;
/// 予測を始める読みの文字数。
const MIN_SUGGESTION_LENGTH: usize = 2;
/// ライブ変換を始める読みの文字数。1 文字の読みは候補が多く、表示が安定しない。
const MIN_LIVE_CONVERSION_LENGTH: usize = 2;
/// 1 回の変換で扱う読みの文字数の上限。超えた場合は、先頭の文節を確定する。
const MAX_READING_LENGTH: usize = 80;
/// 自動確定で残す文節の数。末尾の文節は、続きの入力で変わりやすい。
const MIN_REMAINING_SEGMENTS: usize = 2;
/// 変換の文脈として保持する、確定済みの文字数。
const MAX_CONTEXT_LENGTH: usize = 40;

/// 先頭の文節を自動で確定するまでの、表記が変わらない回数。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoCommit {
    /// 自動で確定しない。
    #[default]
    Off,
    /// 遅く確定する。
    Late,
    /// 早く確定する。
    Early,
}

impl AutoCommit {
    /// 先頭の文節の変換が、何回続けて同じである時に確定するかを返す。
    #[must_use]
    pub const fn threshold(self) -> Option<usize> {
        match self {
            Self::Off => None,
            Self::Late => Some(16),
            Self::Early => Some(10),
        }
    }
}

/// 入力の方式。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputStyle {
    /// ローマ字入力
    #[default]
    Romaji,
    /// かな入力
    Kana,
}

/// 入力の設定。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// 入力の方式。
    pub input_style: InputStyle,
    /// 入力の途中で変換結果を表示する。
    pub live_conversion: bool,
    /// 先頭の文節の自動確定。
    pub auto_commit: AutoCommit,
    /// 入力の途中で続きを予測する。
    pub suggestions: bool,
    /// 確定した変換を学習する。
    pub learning: bool,
    /// 記号と数字の表記。
    #[serde(flatten)]
    pub text_style: TextStyle,
    /// 入力していない時のスペースの幅。
    pub space: Width,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            input_style: InputStyle::Romaji,
            live_conversion: true,
            auto_commit: AutoCommit::Off,
            suggestions: true,
            learning: true,
            text_style: TextStyle::default(),
            space: Width::Full,
        }
    }
}

/// キーの種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// 文字を入力するキー。
    Character(char),
    /// スペース
    Space,
    /// 改行
    Enter,
    /// エスケープ
    Escape,
    /// 直前の文字の削除
    Backspace,
    /// 直後の文字の削除
    Delete,
    /// タブ
    Tab,
    /// 左矢印
    Left,
    /// 右矢印
    Right,
    /// 上矢印
    Up,
    /// 下矢印
    Down,
    /// 先頭への移動
    Home,
    /// 末尾への移動
    End,
    /// 前のページ
    PageUp,
    /// 次のページ
    PageDown,
    /// ファンクションキー。値はキーの番号である。
    Function(u8),
    /// かなキー
    Kana,
}

/// キー入力。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct KeyEvent {
    /// キー。
    pub key: Key,
    /// かな入力で、キーが表す文字。句読点、かぎ括弧、中点、長音記号は、ローマ字入力と同じ ASCII の
    /// 記号で表す。かなの割り当てがないキーでは `None` にする。
    pub kana: Option<char>,
    /// Shift キーが押されているかどうか。
    pub shift: bool,
    /// Control キーが押されているかどうか。
    pub control: bool,
    /// Command キーまたは Option キーが押されているかどうか。
    pub command: bool,
}

impl KeyEvent {
    /// 修飾キーのないキー入力を作る。
    #[must_use]
    pub const fn new(key: Key) -> Self {
        Self {
            key,
            kana: None,
            shift: false,
            control: false,
            command: false,
        }
    }

    /// かな入力で、キーが表す文字を加える。
    #[must_use]
    pub const fn with_kana(self, kana: char) -> Self {
        Self {
            kana: Some(kana),
            ..self
        }
    }

    /// Shift キーを加える。
    #[must_use]
    pub const fn with_shift(self) -> Self {
        Self {
            shift: true,
            ..self
        }
    }

    /// Control キーを加える。
    #[must_use]
    pub const fn with_control(self) -> Self {
        Self {
            control: true,
            ..self
        }
    }

    /// 縦書きの入力欄で押した矢印キーを、同じ役割を持つ横書きの矢印キーに変える。
    ///
    /// 縦書きの文は下へ、行は左へ進む。`↓` を次の文字への移動、`←` を次の候補の選択として
    /// 扱う。ほかのキーは変えない。
    #[must_use]
    pub const fn for_vertical_text(self) -> Self {
        let key = match self.key {
            Key::Down => Key::Right,
            Key::Up => Key::Left,
            Key::Left => Key::Down,
            Key::Right => Key::Up,
            key => key,
        };
        Self { key, ..self }
    }
}

/// 確定した文字列を、未確定の状態に戻す方法。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Reversion {
    /// ひらがなの読みに戻す。
    Reading,
    /// 変換し直し、候補の一覧を開く。
    Candidates,
}

impl Reversion {
    /// macOS 標準の日本語入力で、確定した文字列を戻すキー入力を読む。
    #[must_use]
    pub const fn from_event(event: KeyEvent) -> Option<Self> {
        if !event.control || event.command {
            return None;
        }
        match event.key {
            Key::Backspace => Some(Self::Reading),
            Key::Character('r' | 'R') if event.shift => Some(Self::Candidates),
            _ => None,
        }
    }
}

/// キー入力の結果。
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
#[must_use]
pub struct Outcome {
    /// IME がキーを処理したかどうか。`false` の場合は、アプリがキーを処理する。
    pub is_handled: bool,
    /// 確定した文字列。
    pub committed: String,
}

impl Outcome {
    const fn handled() -> Self {
        Self {
            is_handled: true,
            committed: String::new(),
        }
    }

    const fn commit(committed: String) -> Self {
        Self {
            is_handled: true,
            committed,
        }
    }
}

/// 未確定の文字列の一部。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Clause {
    /// 表示する文字列。
    pub text: String,
    /// 変換の対象として強調するかどうか。
    pub is_focused: bool,
}

/// 候補の学習を削除する操作の結果。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Forgetting {
    /// 学習を削除した。
    Removed,
    /// 候補を学習していなかった。
    NotLearned,
}

/// 候補ウィンドウの内容。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Panel {
    /// 文節の候補。
    Candidates {
        /// すべての候補。
        items: Vec<Candidate>,
        /// 選択している候補の添字。
        selected: usize,
        /// 文節の前にある、未確定の文字数(UTF-16)。
        offset: usize,
        /// 直前の操作で、選択している候補の学習を削除した結果。
        forgetting: Option<Forgetting>,
    },
    /// 続きの予測。
    Suggestions {
        /// 予測。
        items: Vec<Suggestion>,
        /// 選択している予測の添字。
        selected: Option<usize>,
    },
}

/// 画面の表示。
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct View {
    /// 未確定の文字列。
    pub clauses: Vec<Clause>,
    /// 未確定の文字列の中での挿入位置(UTF-16)。
    pub cursor: usize,
    /// 候補ウィンドウ。
    pub panel: Option<Panel>,
}

impl View {
    /// 未確定の文字列の全体を返す。
    #[must_use]
    pub fn text(&self) -> String {
        self.clauses
            .iter()
            .map(|clause| clause.text.as_str())
            .collect()
    }
}

/// 依頼の番号。新しい依頼ほど大きい。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Revision(pub(crate) u64);

impl Revision {
    const fn advance(&mut self) {
        self.0 += 1;
    }
}

/// 時間のかかる変換の依頼。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Job {
    /// 依頼の番号。
    pub revision: Revision,
    /// ひらがなの読み。
    pub reading: String,
    /// 挿入位置の前にある、確定済みの文字列。
    pub left_context: String,
}

/// 変換を待つ理由。待てる時間が異なる。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Purpose {
    /// 入力の途中の表示。
    LiveConversion,
    /// ユーザーが変換を指示した。
    ExplicitConversion,
}

/// 言語モデルを使う変換の実行。
pub trait Backend {
    /// 変換を依頼する。
    ///
    /// 短い時間で終わった場合は結果を返す。終わらない場合は `None` を返し、後から
    /// [`Session::complete`] で結果を渡す。
    fn convert(&mut self, job: Job, purpose: Purpose) -> Option<Conversion>;
}

/// 言語モデルを使わないことを表す。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct DictionaryOnly;

impl Backend for DictionaryOnly {
    fn convert(&mut self, _: Job, _: Purpose) -> Option<Conversion> {
        None
    }
}

/// 入力の段階。
#[derive(Clone, Debug, Default)]
enum Phase {
    /// 読みを入力している。
    #[default]
    Composing,
    /// 文節ごとに候補を選んでいる。
    Converting(Selection),
}

/// 候補の選択の状態。
#[derive(Clone, Debug)]
struct Selection {
    segments: Vec<Segment>,
    /// 変換の対象の文節。
    focus: usize,
    candidates: Vec<Candidate>,
    /// `candidates` の中で選択している候補。
    selected: usize,
    /// 候補ウィンドウを表示しているかどうか。
    is_list_open: bool,
    /// ユーザーが学習を削除した、読みと表記。
    forgotten: Vec<(String, String)>,
    /// 直前の操作で学習を削除した結果。
    forgetting: Option<Forgetting>,
}

/// 直前に確定した入力。確定した文字列を、未確定の状態に戻す時に使う。
#[derive(Clone, Debug)]
struct Commit {
    text: String,
    composition: Composition,
    /// 確定で行った学習。古いものから順に並べる。
    learned: Vec<Learned>,
}

/// 入力の途中の変換結果。
#[derive(Clone, Debug, Default)]
struct Live {
    /// `conversion` の元の読み。
    reading: String,
    conversion: Conversion,
    /// 言語モデルが最後に検証した変換結果。
    reviewed: Conversion,
    /// ユーザーが変換結果の表示を取り消したかどうか。
    is_suspended: bool,
    /// 言語モデルを使う変換の結果を待っているかどうか。
    is_waiting: bool,
    /// 先頭の文節の表記が、続けて同じだった回数。
    stable_count: usize,
}

/// 続きの予測の状態。
#[derive(Clone, Debug, Default)]
struct Suggestions {
    items: Vec<Suggestion>,
    selected: Option<usize>,
}

/// 1 つの入力欄の入力の状態。
#[derive(Debug)]
pub struct Session<B> {
    converter: Arc<Converter>,
    backend: B,
    settings: Settings,
    /// ローマ字の割り当て。
    table: Table,
    composition: Composition,
    phase: Phase,
    live: Live,
    suggestions: Suggestions,
    left_context: String,
    revision: Revision,
    last_commit: Option<Commit>,
    /// 変換し直している、入力先で選択していた文字列。
    original: Option<String>,
}

impl<B: Backend> Session<B> {
    /// 入力を始める前の状態を作る。
    #[must_use]
    pub fn new(converter: Arc<Converter>, backend: B, settings: Settings) -> Self {
        Self {
            converter,
            backend,
            settings,
            table: Table::default(),
            composition: Composition::new(),
            phase: Phase::default(),
            live: Live::default(),
            suggestions: Suggestions::default(),
            left_context: String::new(),
            revision: Revision::default(),
            last_commit: None,
            original: None,
        }
    }

    /// 設定を変える。入力中の文字列には、次の入力から反映する。
    pub const fn set_settings(&mut self, settings: Settings) {
        self.settings = settings;
    }

    /// ローマ字の割り当てを変える。次の入力から使う。
    pub fn set_table(&mut self, table: Table) {
        self.table = table;
        if self.is_idle() {
            self.composition.set_table(self.table.clone());
        }
    }

    /// 未確定の文字列がない場合に `true` を返す。
    #[must_use]
    pub const fn is_idle(&self) -> bool {
        self.composition.is_empty()
    }

    /// 挿入位置の前にある文字列を設定する。未確定の文字列がない時に呼び出す。
    pub fn set_left_context(&mut self, text: &str) {
        self.left_context.clear();
        self.extend_left_context(text);
    }

    fn extend_left_context(&mut self, text: &str) {
        self.left_context.push_str(text);
        let excess = self
            .left_context
            .chars()
            .count()
            .saturating_sub(MAX_CONTEXT_LENGTH);
        if let Some((start, _)) = self.left_context.char_indices().nth(excess) {
            self.left_context.drain(..start);
        }
    }

    /// キー入力を処理する。
    pub fn handle(&mut self, event: KeyEvent) -> Outcome {
        if self.is_idle() {
            return self.handle_idle(event);
        }
        if event.command {
            // アプリのショートカットを妨げないため、確定してからアプリへ渡す。
            return Outcome {
                is_handled: false,
                committed: self.commit(),
            };
        }
        if matches!(self.phase, Phase::Converting(_)) {
            self.handle_converting(event)
        } else {
            self.handle_composing(event)
        }
    }

    fn handle_idle(&mut self, event: KeyEvent) -> Outcome {
        match event.key {
            Key::Character(character) if !event.control && !event.command => {
                self.type_character(character, event.kana)
            }
            Key::Space if !event.control && !event.command => {
                // Shift キーは、設定と逆の幅を選ぶ。
                if (self.settings.space == Width::Full) == event.shift {
                    return Outcome::default();
                }
                let space = '\u{3000}'.to_string();
                self.extend_left_context(&space);
                Outcome::commit(space)
            }
            _ => Outcome::default(),
        }
    }

    fn handle_composing(&mut self, event: KeyEvent) -> Outcome {
        if let Some(form) = Form::from_event(event) {
            self.convert_to_form(form);
            return Outcome::handled();
        }
        if event.control && event.key == Key::Backspace {
            self.suggestions.selected = None;
            if self.shows_live_conversion() {
                self.undo_conversion();
            }
            return Outcome::handled();
        }
        let key = if event.control {
            match control_key(event.key) {
                Some(key) => key,
                None => return Outcome::handled(),
            }
        } else {
            event.key
        };
        match key {
            Key::Character(character) if self.suggestions.selected.is_some() => {
                return self.commit_and_type(character, event.kana);
            }
            Key::Character(character) => return self.type_character(character, event.kana),
            Key::Space => self.start_conversion(),
            Key::Down if self.suggestions.items.is_empty() => self.start_conversion(),
            Key::Enter => return Outcome::commit(self.commit()),
            Key::Escape => return Outcome::commit(self.cancel_composing()),
            Key::Backspace => {
                self.composition.delete_backward();
                self.update();
            }
            Key::Delete => {
                self.composition.delete_forward();
                self.update();
            }
            Key::Tab => self.move_suggestion(!event.shift),
            Key::Down => self.move_suggestion(true),
            Key::Up => self.move_suggestion(false),
            Key::Left => self.move_cursor(Composition::move_backward),
            Key::Right => self.move_cursor(Composition::move_forward),
            Key::Home => self.move_cursor(Composition::move_to_start),
            Key::End => self.move_cursor(Composition::move_to_end),
            Key::Kana => {
                self.composition.end_latin();
            }
            Key::PageUp | Key::PageDown | Key::Function(_) => {}
        }
        Outcome::handled()
    }

    fn handle_converting(&mut self, event: KeyEvent) -> Outcome {
        if let Some(form) = Form::from_event(event) {
            self.change_segment_form(form);
            return Outcome::handled();
        }
        if event.control && event.key == Key::Delete {
            self.forget_candidate();
            return Outcome::handled();
        }
        let key = if event.control {
            match event.key {
                Key::Character('i') => {
                    self.resize_segment(-1);
                    return Outcome::handled();
                }
                Key::Character('o' | 'w') => {
                    self.resize_segment(1);
                    return Outcome::handled();
                }
                Key::Character('v') => Key::PageDown,
                Key::Character('r') => Key::PageUp,
                Key::Backspace => Key::Backspace,
                key => match control_key(key) {
                    Some(key) => key,
                    None => return Outcome::handled(),
                },
            }
        } else {
            event.key
        };
        match key {
            Key::Space | Key::Tab => self.move_candidate(if event.shift { -1 } else { 1 }),
            Key::PageDown => self.move_page(true),
            Key::PageUp => self.move_page(false),
            Key::Down if event.shift => self.move_page(true),
            Key::Up if event.shift => self.move_page(false),
            Key::Down => self.move_candidate(1),
            Key::Up => self.move_candidate(-1),
            Key::Left if event.shift => self.resize_segment(-1),
            Key::Right if event.shift => self.resize_segment(1),
            Key::Left => self.move_focus(-1),
            Key::Right => self.move_focus(1),
            Key::Home => self.move_focus(isize::MIN),
            Key::End => self.move_focus(isize::MAX),
            Key::Enter => return Outcome::commit(self.commit()),
            Key::Escape => {
                if let Some(original) = self.take_original() {
                    return Outcome::commit(original);
                }
                self.cancel_conversion();
            }
            Key::Backspace => self.cancel_conversion(),
            Key::Character(digit @ '1'..='9') if self.is_list_open() => {
                return self.choose_by_digit(digit);
            }
            Key::Character(character) => return self.commit_and_type(character, event.kana),
            Key::Delete | Key::Function(_) | Key::Kana => {}
        }
        Outcome::handled()
    }

    /// 文字のキーを入力する。`kana` は、かな入力でキーが表す文字である。
    fn type_character(&mut self, character: char, kana: Option<char>) -> Outcome {
        match self.settings.input_style {
            InputStyle::Romaji => self.composition.insert(character),
            // テンキーの数字のように、かなの割り当てがないキーは、文字のまま入力する。
            InputStyle::Kana => self
                .composition
                .insert_kana_key(kana.unwrap_or(character), character),
        }
        self.update();
        Outcome::commit(self.commit_stable_segments())
    }

    /// 選んだ候補を確定し、新しい入力を始める。
    fn commit_and_type(&mut self, character: char, kana: Option<char>) -> Outcome {
        let committed = self.commit();
        let outcome = self.type_character(character, kana);
        Outcome::commit(committed + &outcome.committed)
    }

    /// 入力を中断する。未確定の文字列を確定し、返す。
    pub fn commit(&mut self) -> String {
        if self.is_idle() {
            return String::new();
        }
        let segments = self.displayed_segments();
        let text: String = segments
            .iter()
            .map(|segment| segment.surface.as_str())
            .collect();
        // 変換し直さずに確定した文字列は、読みが推定のままである。
        let is_restored = self.original.as_deref() == Some(&text);
        let learned = if self.settings.learning && !is_restored {
            self.learn(&segments)
        } else {
            Vec::new()
        };
        self.last_commit = Some(Commit {
            text: text.clone(),
            composition: std::mem::take(&mut self.composition),
            learned,
        });
        self.reset();
        self.extend_left_context(&text);
        text
    }

    /// 直前に確定した文字列を返す。未確定の文字列がある場合と、確定した文字列を
    /// [`Self::forget_commit`] で忘れた場合は `None` を返す。
    ///
    /// 自動確定で先に確定した文節を含まない。
    #[must_use]
    pub fn last_commit(&self) -> Option<&str> {
        self.last_commit
            .as_ref()
            .filter(|_| self.is_idle())
            .map(|commit| commit.text.as_str())
    }

    /// 直前に確定した文字列を忘れる。確定で行った学習は残す。
    pub fn forget_commit(&mut self) {
        self.last_commit = None;
    }

    /// 直前の確定を取り消す。確定で行った学習も取り消す。
    fn take_commit(&mut self) -> Option<Commit> {
        if !self.is_idle() {
            return None;
        }
        let commit = self.last_commit.take()?;
        for learned in commit.learned.iter().rev() {
            self.converter.unlearn(learned);
        }
        // 文脈には、最後の数十文字だけを残している。
        let context = self
            .left_context
            .strip_suffix(&commit.text)
            .unwrap_or_else(|| {
                if commit.text.ends_with(&self.left_context) {
                    ""
                } else {
                    &self.left_context
                }
            });
        self.left_context.truncate(context.len());
        Some(commit)
    }

    /// 直前に確定した文字列を、未確定の状態に戻す。戻す文字列がない場合は `false` を返す。
    /// 確定で行った学習も取り消す。
    ///
    /// 呼び出し元は、[`Self::last_commit`] の文字列を、[`Self::view`] の表示で置き換える。
    ///
    /// ```
    /// # use std::sync::Arc;
    /// # use kasane_engine::{
    /// #     converter::Converter,
    /// #     dictionary::{Dictionary, PosId, builder::DictionaryBuilder},
    /// #     session::{DictionaryOnly, Key, KeyEvent, Reversion, Session, Settings},
    /// # };
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let noun = PosId::new(1);
    /// # let mut builder = DictionaryBuilder::new(2);
    /// # builder.add_word("かさね", noun, noun, 100, "重ね")?;
    /// # let converter = Arc::new(Converter::new(Dictionary::new(builder.build()?)?));
    /// # let mut session = Session::new(converter, DictionaryOnly, Settings::default());
    /// for key in "kasane".chars() {
    ///     session.handle(KeyEvent::new(Key::Character(key)));
    /// }
    /// assert_eq!(session.commit(), "重ね");
    /// assert_eq!(session.last_commit(), Some("重ね"));
    ///
    /// assert!(session.revert(Reversion::Reading));
    /// assert_eq!(session.view().text(), "かさね");
    /// # Ok(())
    /// # }
    /// ```
    pub fn revert(&mut self, reversion: Reversion) -> bool {
        let Some(commit) = self.take_commit() else {
            return false;
        };
        self.composition = commit.composition;
        self.composition.set_table(self.table.clone());
        self.composition.move_to_end();
        self.composition.end_latin();
        match reversion {
            Reversion::Reading => {
                self.live.is_suspended = true;
                self.live.reading = self.composition.reading(self.settings.text_style);
            }
            Reversion::Candidates => {
                self.start_conversion();
                if let Phase::Converting(selection) = &mut self.phase {
                    selection.is_list_open = true;
                }
            }
        }
        true
    }

    /// 入力先で選択した文字列を未確定の状態に変え、候補の一覧を開く。変えられない場合は、状態を
    /// 変えずに `false` を返す。
    ///
    /// 呼び出し元は、選択した文字列を [`Self::view`] の表示で置き換える。変換を取り消すと、選択した
    /// 文字列を確定する。`read` は、[`Converter::restore`] と同じく、辞書にない部分の読みを返す。
    ///
    /// ひらがな、カタカナ、漢字を 1 文字も含まない文字列は、変換し直さない。識別子や
    /// URL を選択した時に、入力先が同じキーに割り当てた操作を妨げないためである。
    ///
    /// ```
    /// # use std::sync::Arc;
    /// # use kasane_engine::{
    /// #     converter::Converter,
    /// #     dictionary::{Dictionary, PosId, builder::DictionaryBuilder},
    /// #     session::{DictionaryOnly, Key, KeyEvent, Session, Settings},
    /// # };
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let noun = PosId::new(1);
    /// # let mut builder = DictionaryBuilder::new(2);
    /// # builder.add_word("かんじ", noun, noun, 100, "漢字")?;
    /// # builder.add_word("かんじ", noun, noun, 200, "感じ")?;
    /// # let converter = Arc::new(Converter::new(Dictionary::new(builder.build()?)?));
    /// # let mut session = Session::new(converter, DictionaryOnly, Settings::default());
    /// assert!(session.reconvert("漢字", &|_| None));
    /// session.handle(KeyEvent::new(Key::Space));
    /// assert_eq!(session.view().text(), "感じ");
    ///
    /// let outcome = session.handle(KeyEvent::new(Key::Escape));
    /// assert_eq!(outcome.committed, "漢字");
    /// assert!(session.is_idle());
    /// # Ok(())
    /// # }
    /// ```
    pub fn reconvert(&mut self, text: &str, read: &dyn Fn(&str) -> Option<String>) -> bool {
        if !self.is_idle() || !kana::contains_japanese(text) {
            return false;
        }
        let Some(conversion) = self.converter.restore(text, read) else {
            return false;
        };
        let reading = conversion.reading();
        let Some(composition) = Composition::from_reading(&reading)
            .filter(|composition| composition.len() <= MAX_READING_LENGTH)
        else {
            return false;
        };
        self.forget_commit();
        self.composition = composition;
        self.composition.set_table(self.table.clone());
        self.live.reading = reading;
        self.live.conversion = conversion;
        self.original = Some(text.to_owned());
        self.select_candidates(true);
        true
    }

    /// 変換し直す前の文字列を取り出し、未確定の文字列を破棄する。
    fn take_original(&mut self) -> Option<String> {
        let original = self.original.take()?;
        self.reset();
        Some(original)
    }

    /// 確定した文節を学習する。ユーザーが学習を削除した表記は、選び直した場合だけ学習する。
    fn learn(&self, segments: &[Segment]) -> Vec<Learned> {
        let is_forgotten = |segment: &Segment| matches!(&self.phase, Phase::Converting(selection) if selection.is_forgotten(segment));
        if !segments.iter().any(is_forgotten) {
            return vec![self.converter.learn(segments)];
        }
        segments
            .iter()
            .filter(|segment| !is_forgotten(segment))
            .map(|segment| self.converter.learn(std::slice::from_ref(segment)))
            .collect()
    }

    /// 未確定の文字列を破棄する。
    pub fn reset(&mut self) {
        self.composition = Composition::new();
        self.composition.set_table(self.table.clone());
        self.phase = Phase::Composing;
        self.live = Live::default();
        self.suggestions = Suggestions::default();
        self.original = None;
        // 実行中の変換の結果を、次の入力に使わないようにする。
        self.revision.advance();
    }

    /// 確定する文節を返す。画面の表示と一致する。
    fn displayed_segments(&mut self) -> Vec<Segment> {
        if let Phase::Converting(selection) = &self.phase {
            return selection.segments.clone();
        }
        if let Some(suggestion) = self.selected_suggestion() {
            return vec![Segment::chosen(
                suggestion.reading.clone(),
                suggestion.surface.clone(),
            )];
        }
        let shows_conversion = self.shows_live_conversion();
        if !self.composition.pending().is_empty() {
            self.composition.resolve_pending();
            if shows_conversion {
                self.revision.advance();
                let reading = self.composition.reading(self.settings.text_style);
                self.live.conversion = self.convert(&reading, Purpose::ExplicitConversion);
            }
        }
        if shows_conversion {
            self.live.conversion.segments.clone()
        } else {
            vec![Segment::unconverted(
                self.composition.reading(self.settings.text_style),
            )]
        }
    }

    /// 言語モデルを使う変換の結果を反映する。表示が変わった場合は `true` を返す。
    pub fn complete(&mut self, revision: Revision, conversion: Conversion) -> bool {
        if revision != self.revision || !matches!(self.phase, Phase::Composing) {
            return false;
        }
        let has_changed = self.live.conversion != conversion;
        self.live.is_waiting = false;
        self.live.reviewed.clone_from(&conversion);
        self.live.conversion = conversion;
        has_changed && self.shows_live_conversion()
    }

    const fn shows_live_conversion(&self) -> bool {
        self.settings.live_conversion
            && !self.live.is_suspended
            && self.composition.is_cursor_at_end()
            && self.composition.len() >= MIN_LIVE_CONVERSION_LENGTH
    }

    /// 入力の変更を、変換結果と予測に反映する。
    fn update(&mut self) {
        self.phase = Phase::Composing;
        self.suggestions = Suggestions::default();
        if self.composition.is_empty() {
            self.reset();
            return;
        }
        let reading = self.composition.reading(self.settings.text_style);
        // 挿入位置が末尾に移ると、読みが同じでも変換結果を表示し始めることがある。
        let lacks_conversion =
            self.shows_live_conversion() && self.live.conversion.segments.is_empty();
        if reading != self.live.reading || lacks_conversion {
            self.revision.advance();
            if self.shows_live_conversion() {
                self.convert_live(&reading);
            } else {
                self.live.conversion = Conversion::default();
            }
            self.live.reading.clone_from(&reading);
        }
        if self.settings.suggestions
            && self.composition.is_cursor_at_end()
            && self.composition.len() >= MIN_SUGGESTION_LENGTH
        {
            self.suggestions.items = self.converter.suggest(&reading, MAX_SUGGESTIONS);
        }
    }

    fn convert_live(&mut self, reading: &str) {
        let first = |conversion: &Conversion| {
            conversion
                .segments
                .first()
                .map(|segment| (segment.reading.clone(), segment.surface.clone()))
        };
        let previous = first(&self.live.conversion);
        self.live.conversion = self.convert(reading, Purpose::LiveConversion);
        if previous.is_some() && previous == first(&self.live.conversion) {
            self.live.stable_count += 1;
        } else {
            self.live.stable_count = 0;
        }
    }

    fn convert(&mut self, reading: &str, purpose: Purpose) -> Conversion {
        let job = Job {
            revision: self.revision,
            reading: reading.to_owned(),
            left_context: self.left_context.clone(),
        };
        let conversion = self.backend.convert(job, purpose);
        self.live.is_waiting = conversion.is_none();
        if let Some(conversion) = conversion {
            self.live.reviewed.clone_from(&conversion);
            return conversion;
        }
        let request = Request {
            reading,
            left_context: &self.left_context,
        };
        self.converter
            .convert_continuing(request, &self.live.reviewed)
    }

    /// 表記が変わらない先頭の文節を確定する。
    fn commit_stable_segments(&mut self) -> String {
        let is_long = self.composition.len() > MAX_READING_LENGTH;
        let is_stable = self
            .settings
            .auto_commit
            .threshold()
            .is_some_and(|threshold| self.live.stable_count >= threshold);
        if !self.shows_live_conversion()
            || !(is_long || is_stable)
            || self.live.conversion.segments.len() <= MIN_REMAINING_SEGMENTS
        {
            return String::new();
        }
        // 一部を確定した後は、全体を元の文字列に戻せない。
        self.original = None;
        let segment = self.live.conversion.segments.remove(0);
        if self.live.reviewed.segments.first() == Some(&segment) {
            self.live.reviewed.segments.remove(0);
        } else {
            self.live.reviewed = Conversion::default();
        }
        self.live.stable_count = 0;
        self.composition
            .remove_front(segment.reading.chars().count());
        self.live.reading = self.composition.reading(self.settings.text_style);
        if self.settings.learning {
            self.converter.learn(std::slice::from_ref(&segment));
        }
        self.extend_left_context(&segment.surface);
        // 実行中の変換の結果は、確定した文節を含む。反映すると、同じ文節を 2 回入力する。
        self.revision.advance();
        if self.live.is_waiting {
            let reading = self.live.reading.clone();
            self.live.conversion = self.convert(&reading, Purpose::LiveConversion);
        }
        segment.surface
    }

    fn move_cursor(&mut self, movement: fn(&mut Composition)) {
        movement(&mut self.composition);
        // 位置を戻した時に変換結果を表示するため、読みが同じでも変換し直す。
        self.live.reading.clear();
        self.update();
    }

    /// 入力を 1 段階だけ取り消す。変換し直していた場合は、確定する元の文字列を返す。
    fn cancel_composing(&mut self) -> String {
        if self.suggestions.selected.take().is_some() {
            return String::new();
        }
        if self.shows_live_conversion() {
            self.undo_conversion();
            return String::new();
        }
        let original = self.take_original();
        self.reset();
        original.unwrap_or_default()
    }

    /// 入力の途中の変換結果を、ひらがなの読みに戻す。入力した文字は残す。
    fn undo_conversion(&mut self) {
        self.live.is_suspended = true;
        self.suggestions = Suggestions::default();
    }

    fn selected_suggestion(&self) -> Option<&Suggestion> {
        self.suggestions
            .selected
            .and_then(|index| self.suggestions.items.get(index))
    }

    fn move_suggestion(&mut self, forward: bool) {
        let count = self.suggestions.items.len();
        if count == 0 {
            return;
        }
        // 選択のない状態を、最初の予測の前に置く。
        let position = self.suggestions.selected.map_or(0, |index| index + 1);
        let next = if forward {
            position + 1
        } else {
            position + count
        } % (count + 1);
        self.suggestions.selected = next.checked_sub(1);
    }

    /// 文節ごとの変換を始める。
    fn start_conversion(&mut self) {
        // 候補ウィンドウを開くかどうかを、変換結果が見えていたかどうかで決める。
        let was_converted = self.shows_live_conversion();
        self.composition.resolve_pending();
        self.composition.end_latin();
        let reading = self.composition.reading(self.settings.text_style);
        if !was_converted || reading != self.live.reading {
            self.revision.advance();
            self.live.conversion = self.convert(&reading, Purpose::ExplicitConversion);
            self.live.reading = reading;
        }
        self.select_candidates(was_converted);
    }

    /// 変換結果の文節ごとに、候補を選ぶ段階に移る。
    fn select_candidates(&mut self, is_list_open: bool) {
        let segments = self.live.conversion.segments.clone();
        if segments.is_empty() {
            return;
        }
        self.suggestions = Suggestions::default();
        self.phase = Phase::Converting(Selection {
            segments,
            focus: 0,
            candidates: Vec::new(),
            selected: 0,
            is_list_open,
            forgotten: Vec::new(),
            forgetting: None,
        });
        self.load_candidates();
    }

    /// 変換の対象の文節の候補を求める。
    fn load_candidates(&mut self) {
        let Phase::Converting(selection) = &mut self.phase else {
            return;
        };
        let start: usize = selection.segments[..selection.focus]
            .iter()
            .map(|segment| segment.reading.chars().count())
            .sum();
        let length = selection.segments[selection.focus].reading.chars().count();
        selection.candidates = self.converter.candidates(
            &selection.segments,
            selection.focus,
            &self.composition.spelling_of(start..start + length),
            jiff::ZonedDateTime::now().datetime(),
        );
        selection.selected = 0;
        selection.forgetting = None;
    }

    const fn is_list_open(&self) -> bool {
        matches!(&self.phase, Phase::Converting(selection) if selection.is_list_open)
    }

    fn move_candidate(&mut self, distance: isize) {
        let Phase::Converting(selection) = &mut self.phase else {
            return;
        };
        let count = selection.candidates.len().cast_signed();
        if count == 0 {
            return;
        }
        selection.is_list_open = true;
        let next = (selection.selected.cast_signed() + distance).rem_euclid(count);
        selection.choose(next.unsigned_abs());
    }

    fn move_page(&mut self, forward: bool) {
        let Phase::Converting(selection) = &mut self.phase else {
            return;
        };
        if selection.candidates.is_empty() {
            return;
        }
        selection.is_list_open = true;
        let pages = selection.candidates.len().div_ceil(PAGE_SIZE);
        let page = selection.selected / PAGE_SIZE;
        let next = if forward { page + 1 } else { page + pages - 1 } % pages;
        selection.choose(next * PAGE_SIZE);
    }

    fn choose_by_digit(&mut self, digit: char) -> Outcome {
        let Phase::Converting(selection) = &mut self.phase else {
            return Outcome::handled();
        };
        let position = digit.to_digit(10).map_or(0, |digit| digit as usize - 1);
        let index = selection.selected / PAGE_SIZE * PAGE_SIZE + position;
        self.choose(index)
    }

    /// 候補ウィンドウで選んだ候補を反映し、次の文節の候補を表示する。
    ///
    /// 最後の文節で選んだ場合は、全体を確定する。
    pub fn choose(&mut self, index: usize) -> Outcome {
        let Phase::Converting(selection) = &mut self.phase else {
            if index < self.suggestions.items.len() {
                self.suggestions.selected = Some(index);
                return Outcome::commit(self.commit());
            }
            return Outcome::handled();
        };
        if index >= selection.candidates.len() {
            return Outcome::handled();
        }
        selection.choose(index);
        if selection.focus + 1 == selection.segments.len() {
            return Outcome::commit(self.commit());
        }
        self.move_focus(1);
        // 一覧を閉じると、次の番号を新しい入力として扱い、残りの文節を確定する。
        if let Phase::Converting(selection) = &mut self.phase {
            selection.is_list_open = true;
        }
        Outcome::handled()
    }

    fn move_focus(&mut self, distance: isize) {
        let Phase::Converting(selection) = &mut self.phase else {
            return;
        };
        let last = selection.segments.len() - 1;
        let next = selection.focus.saturating_add_signed(distance).min(last);
        if next != selection.focus {
            selection.focus = next;
            selection.is_list_open = false;
            self.load_candidates();
        }
    }

    fn resize_segment(&mut self, distance: isize) {
        let Phase::Converting(selection) = &mut self.phase else {
            return;
        };
        let length = selection.segments[selection.focus].reading.chars().count();
        let resized = self.converter.resize(
            &selection.segments,
            selection.focus,
            length.saturating_add_signed(distance),
        );
        if let Some(conversion) = resized {
            selection.segments = conversion.segments;
            selection.is_list_open = false;
            self.load_candidates();
        }
    }

    fn forget_candidate(&mut self) {
        let Phase::Converting(selection) = &mut self.phase else {
            return;
        };
        let segment = &mut selection.segments[selection.focus];
        let is_removed = self.converter.forget(&segment.reading, &segment.surface);
        segment.is_selected = false;
        let forgotten = (segment.reading.clone(), segment.surface.clone());
        selection.forgotten.push(forgotten);
        self.load_candidates();
        if let Phase::Converting(selection) = &mut self.phase {
            // 結果は、候補の一覧に表示する。
            selection.is_list_open = true;
            selection.forgetting = Some(if is_removed {
                Forgetting::Removed
            } else {
                Forgetting::NotLearned
            });
        }
    }

    /// 変換をやめ、読みの入力に戻る。
    fn cancel_conversion(&mut self) {
        self.phase = Phase::Composing;
        self.live.is_suspended = true;
    }

    /// 入力中の文字列の全体を、1 つの文節として文字種を変える。
    fn convert_to_form(&mut self, form: Form) {
        self.composition.resolve_pending();
        let reading = self.composition.reading(self.settings.text_style);
        self.suggestions = Suggestions::default();
        self.phase = Phase::Converting(Selection {
            segments: vec![Segment::unconverted(reading)],
            focus: 0,
            candidates: Vec::new(),
            selected: 0,
            is_list_open: false,
            forgotten: Vec::new(),
            forgetting: None,
        });
        self.load_candidates();
        self.change_segment_form(form);
    }

    /// 変換の対象の文節の文字種を変える。
    fn change_segment_form(&mut self, form: Form) {
        let Phase::Converting(selection) = &mut self.phase else {
            return;
        };
        let start: usize = selection.segments[..selection.focus]
            .iter()
            .map(|segment| segment.reading.chars().count())
            .sum();
        let segment = &selection.segments[selection.focus];
        let end = start + segment.reading.chars().count();
        let spelling = self.composition.spelling_of(start..end);
        let surface = form.apply(&segment.reading, &spelling, &segment.surface);
        if let Some(index) = selection
            .candidates
            .iter()
            .position(|candidate| candidate.surface == surface)
        {
            selection.choose(index);
        } else {
            let reading = segment.reading.clone();
            selection.segments[selection.focus] = Segment::chosen(reading, surface);
        }
        selection.is_list_open = false;
    }

    /// 現在の画面の表示を返す。
    #[must_use]
    pub fn view(&self) -> View {
        if self.is_idle() {
            return View::default();
        }
        match &self.phase {
            Phase::Converting(selection) => selection.view(),
            Phase::Composing => self.composing_view(),
        }
    }

    fn composing_view(&self) -> View {
        let style = self.settings.text_style;
        let converted = self
            .selected_suggestion()
            .map(|suggestion| suggestion.surface.clone())
            .or_else(|| {
                self.shows_live_conversion()
                    .then(|| self.live.conversion.surface() + self.composition.pending())
            });
        let (text, cursor) = converted.map_or_else(
            || {
                (
                    self.composition.text(style),
                    Some(self.composition.cursor()),
                )
            },
            |text| (text, None),
        );
        let cursor = cursor.map_or_else(
            || utf16_length(&text),
            |cursor| text.chars().take(cursor).map(char::len_utf16).sum(),
        );
        let panel = (!self.suggestions.items.is_empty()).then(|| Panel::Suggestions {
            items: self.suggestions.items.clone(),
            selected: self.suggestions.selected,
        });
        View {
            clauses: vec![Clause {
                text,
                is_focused: false,
            }],
            cursor,
            panel,
        }
    }
}

impl Selection {
    /// 学習を削除した後に、選び直していない文節かどうかを返す。
    fn is_forgotten(&self, segment: &Segment) -> bool {
        !segment.is_selected
            && self.forgotten.iter().any(|(reading, surface)| {
                *reading == segment.reading && *surface == segment.surface
            })
    }

    fn choose(&mut self, index: usize) {
        self.forgetting = None;
        self.selected = index;
        self.segments[self.focus].select(&self.candidates[index]);
    }

    fn view(&self) -> View {
        let clauses: Vec<Clause> = self
            .segments
            .iter()
            .enumerate()
            .map(|(index, segment)| Clause {
                text: segment.surface.clone(),
                is_focused: index == self.focus,
            })
            .collect();
        let offset = clauses[..self.focus]
            .iter()
            .map(|clause| utf16_length(&clause.text))
            .sum();
        View {
            cursor: clauses
                .iter()
                .map(|clause| utf16_length(&clause.text))
                .sum(),
            clauses,
            panel: self.is_list_open.then(|| Panel::Candidates {
                items: self.candidates.clone(),
                selected: self.selected,
                offset,
                forgetting: self.forgetting,
            }),
        }
    }
}

/// 直接指定する文字種。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    Hiragana,
    Katakana,
    HalfWidthKatakana,
    FullWidthLatin,
    HalfWidthLatin,
}

impl Form {
    /// ファンクションキーと、macOS 標準の日本語入力の Control キーの組み合わせを読む。
    const fn from_event(event: KeyEvent) -> Option<Self> {
        match (event.key, event.control) {
            (Key::Function(6), false) | (Key::Character('j'), true) => Some(Self::Hiragana),
            (Key::Function(7), false) | (Key::Character('k'), true) => Some(Self::Katakana),
            (Key::Function(8), false) | (Key::Character(';'), true) => {
                Some(Self::HalfWidthKatakana)
            }
            (Key::Function(9), false) | (Key::Character('l'), true) => Some(Self::FullWidthLatin),
            // JIS のキーボードでは、同じ位置のキーが「:」である。
            (Key::Function(10), false) | (Key::Character('\'' | ':'), true) => {
                Some(Self::HalfWidthLatin)
            }
            _ => None,
        }
    }

    /// 文字種を変えた表記を返す。英字は、呼び出すたびに大文字と小文字を切り替える。
    fn apply(self, reading: &str, spelling: &str, current: &str) -> String {
        let cycle = |note: &str| {
            let forms: Vec<String> = rewriter::latin(spelling)
                .into_iter()
                .filter(|variant| variant.note == note)
                .map(|variant| variant.surface)
                .collect();
            let next = forms
                .iter()
                .position(|form| form == current)
                .map_or(0, |index| (index + 1) % forms.len());
            // 綴りのない文字と、全角と半角が同じ文字には、該当する表記がない。
            forms
                .into_iter()
                .nth(next)
                .filter(|form| !form.is_empty())
                .unwrap_or_else(|| current.to_owned())
        };
        match self {
            Self::Hiragana => kana::to_hiragana(reading),
            Self::Katakana => kana::to_katakana(reading),
            Self::HalfWidthKatakana => kana::to_half_width_katakana(reading),
            Self::FullWidthLatin => cycle("全角英数"),
            Self::HalfWidthLatin => cycle("半角英数"),
        }
    }
}

/// Control キーとの組み合わせに対応するキーを返す。macOS のテキスト編集と同じ割り当て
/// である。
const fn control_key(key: Key) -> Option<Key> {
    match key {
        Key::Character('h') => Some(Key::Backspace),
        Key::Character('d') => Some(Key::Delete),
        Key::Character('m') => Some(Key::Enter),
        Key::Character('g' | '[') => Some(Key::Escape),
        Key::Character('b') => Some(Key::Left),
        Key::Character('f') => Some(Key::Right),
        Key::Character('p') => Some(Key::Up),
        Key::Character('n') => Some(Key::Down),
        Key::Character('a') => Some(Key::Home),
        Key::Character('e') => Some(Key::End),
        Key::Character('i') => Some(Key::Tab),
        _ => None,
    }
}

fn utf16_length(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

#[cfg(test)]
mod tests;
