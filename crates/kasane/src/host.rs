//! 入力メソッドのプロセスで共有する、変換器とユーザーのデータ。

use std::{
    cell::RefCell,
    fs::File,
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime},
};

use anyhow::{Context as _, Result};
use kasane_engine::{
    converter::{Converter, Effort},
    dictionary::Dictionary,
    romaji::Table,
    session::{Session, Settings},
    worker::{BackendId, Completion, Limits, ModelBackend, Worker},
};
use kasane_neural::Zenz;
use memmap2::Mmap;

use crate::storage::{Document, Preferences, Storage};

/// 言語モデルの使い方。
///
/// 入力の途中では、キー入力の応答を妨げない時間だけ待つ。残りの結果は、後から表示に
/// 反映する。変換の指示では、正しい候補を先に出すため、長く待つ。
const LIMITS: Limits = Limits {
    live_wait: Duration::from_millis(24),
    explicit_wait: Duration::from_millis(250),
    idle_time: Duration::from_mins(3),
    effort: Effort { max_reviews: 4 },
};

const DICTIONARY_FILE: &str = "kasane.dict";
const MODEL_FILE: &str = "zenz.gguf";

/// 変換に使うファイルの場所。
#[derive(Clone, Debug)]
pub struct Resources {
    directory: PathBuf,
}

impl Resources {
    /// アプリのバンドルの中のファイルを使う。バンドルがない開発中の実行では、
    /// `script/fetch-assets` が作るディレクトリを使う。
    #[must_use]
    pub fn locate() -> Self {
        let bundled = objc2_foundation::NSBundle::mainBundle()
            .resourcePath()
            .map(|path| PathBuf::from(path.to_string()))
            .filter(|directory| directory.join(DICTIONARY_FILE).exists());
        let directory =
            bundled.unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets"));
        Self { directory }
    }

    fn dictionary(&self) -> Result<Dictionary> {
        let path = self.directory.join(DICTIONARY_FILE);
        let file = File::open(&path).with_context(|| format!("{} を開けない", path.display()))?;
        // SAFETY: 実行中に、ファイルの内容は書き換えられない。アプリの更新は、バンドルの全体を
        // 新しいファイルに置き換える。開発中に使う辞書も、`kasane_dictionary_builder` が別の
        // 名前で書き、同じ名前の新しいファイルに置き換える。
        let bytes = unsafe { Mmap::map(&file) }?;
        Dictionary::new(bytes).context("辞書を読み取れない")
    }
}

/// 言語モデルの状態を、設定画面のために記録する。
fn record_model_error(storage: &Storage, error: Option<&str>) {
    if let Err(error) = storage.set_model_error(error) {
        log::warn!("言語モデルの状態を保存できない: {error}");
    }
}

/// 読み込んだ、または書き込んだファイルの時刻。
#[derive(Debug, Default)]
struct Synced {
    preferences: Option<SystemTime>,
    romaji_rules: Option<SystemTime>,
    user_dictionary: Option<SystemTime>,
    history: Option<SystemTime>,
    /// 保存済みの、学習履歴の変更の回数。
    history_changes: u64,
}

/// 変換器とユーザーのデータ。
#[derive(Debug)]
pub struct Host {
    converter: Arc<Converter>,
    worker: Worker,
    storage: Storage,
    preferences: RefCell<Preferences>,
    /// ローマ字の割り当て。
    romaji_table: RefCell<Table>,
    synced: RefCell<Synced>,
}

impl Host {
    /// 辞書を開き、ユーザーのデータを読む。
    ///
    /// 言語モデルの遅れた結果は、別のスレッドで `on_complete` に渡す。
    ///
    /// # Errors
    ///
    /// 辞書を開けない場合と、スレッドを作成できない場合にエラーを返す。
    pub fn new(
        resources: &Resources,
        storage: Storage,
        on_complete: impl Fn(Completion) + Send + 'static,
    ) -> Result<Self> {
        let converter = Arc::new(Converter::new(resources.dictionary()?));
        let model = resources.directory.join(MODEL_FILE);
        // 前回の失敗は、アプリの更新で直っていることがある。
        record_model_error(&storage, None);
        let status = storage.clone();
        let worker = Worker::spawn(
            converter.clone(),
            LIMITS,
            Box::new(move || {
                let loaded = Zenz::load(&model);
                let error = loaded.as_ref().err().map(ToString::to_string);
                record_model_error(&status, error.as_deref());
                Ok(Box::new(loaded?))
            }),
            on_complete,
        )?;
        let host = Self {
            converter,
            worker,
            storage,
            preferences: RefCell::default(),
            romaji_table: RefCell::default(),
            synced: RefCell::default(),
        };
        host.refresh();
        Ok(host)
    }

    /// 言語モデルを読み込み済みかどうかを返す。
    #[must_use]
    pub fn is_model_ready(&self) -> bool {
        self.worker.is_ready()
    }

    /// 言語モデルを解放する。以後は、辞書だけで変換する。
    pub fn shut_down(&self) {
        self.worker.shut_down();
    }

    /// 1 つの入力欄の状態を作る。
    pub fn session(&self) -> (BackendId, Session<ModelBackend>) {
        let backend = self.worker.backend();
        let id = backend.id();
        let settings = self.preferences.borrow().input;
        let mut session = Session::new(self.converter.clone(), backend, settings);
        session.set_table(self.romaji_table());
        (id, session)
    }

    /// ローマ字の割り当てを返す。
    #[must_use]
    pub fn romaji_table(&self) -> Table {
        self.romaji_table.borrow().clone()
    }

    /// 現在の設定を返す。
    #[must_use]
    pub fn preferences(&self) -> Preferences {
        self.preferences.borrow().clone()
    }

    /// 入力に使う設定を返す。パスワードの入力中は、学習しない。
    #[must_use]
    pub fn input_settings(&self, is_secure: bool) -> Settings {
        let settings = self.preferences.borrow().input;
        Settings {
            learning: settings.learning && !is_secure,
            ..settings
        }
    }

    /// 設定を変えて保存する。保存できない場合も、アプリが終了するまで変更を使う。
    pub fn change_preferences(&self, change: impl Fn(&mut Preferences)) {
        let preferences = match self.storage.change_preferences(&change) {
            Ok(changed) => {
                self.synced.borrow_mut().preferences = changed.modified;
                changed.value
            }
            Err(error) => {
                log::error!("設定を保存できない: {error}");
                let mut preferences = self.preferences();
                change(&mut preferences);
                preferences
            }
        };
        self.apply(preferences);
    }

    fn apply(&self, preferences: Preferences) {
        self.worker.set_enabled(preferences.language_model);
        *self.preferences.borrow_mut() = preferences;
    }

    /// 設定画面が変更したファイルを読み直す。読み取れない場合は、現在の内容を使い続ける。
    pub fn refresh(&self) {
        let mut synced = self.synced.borrow_mut();
        let is_changed = |document, known: &mut Option<SystemTime>| {
            let modified = self.storage.modified(document);
            std::mem::replace(known, modified) != modified
        };
        if is_changed(Document::Preferences, &mut synced.preferences) {
            match self.storage.preferences() {
                Ok(preferences) => self.apply(preferences),
                Err(error) => log::error!("設定を読み取れない: {error}"),
            }
        }
        if is_changed(Document::RomajiRules, &mut synced.romaji_rules) {
            match self.storage.romaji_rules() {
                Ok(rules) => *self.romaji_table.borrow_mut() = rules.table(),
                Err(error) => log::error!("ローマ字の割り当てを読み取れない: {error}"),
            }
        }
        if is_changed(Document::UserDictionary, &mut synced.user_dictionary) {
            match self.storage.user_dictionary() {
                Ok(dictionary) => self.converter.set_user_dictionary(dictionary),
                Err(error) => log::error!("ユーザー辞書を読み取れない: {error}"),
            }
        }
        if is_changed(Document::History, &mut synced.history) {
            match self.storage.history() {
                Ok(history) => self.converter.merge_history(history),
                Err(error) => log::error!("学習履歴を読み取れない: {error}"),
            }
        }
    }

    /// 保存していない学習がある場合に `true` を返す。
    #[must_use]
    pub fn has_unsaved_history(&self) -> bool {
        self.synced.borrow().history_changes != self.converter.history_changes()
    }

    /// 学習履歴の保存を準備する。保存する変更がない場合は `None` を返す。
    #[must_use]
    pub fn prepare_history_save(&self) -> Option<HistorySave> {
        self.has_unsaved_history().then(|| HistorySave {
            converter: self.converter.clone(),
            storage: self.storage.clone(),
        })
    }

    /// 保存の結果を記録する。
    pub fn finish_history_save(&self, saved: &SavedHistory) {
        let mut synced = self.synced.borrow_mut();
        synced.history = saved.modified;
        synced.history_changes = saved.changes;
    }
}

/// 学習履歴の保存。別のスレッドで実行できる。
#[derive(Debug)]
pub struct HistorySave {
    converter: Arc<Converter>,
    storage: Storage,
}

/// 学習履歴の保存の結果。
#[derive(Debug)]
pub struct SavedHistory {
    modified: Option<SystemTime>,
    changes: u64,
}

impl HistorySave {
    /// 設定画面による削除を反映し、学習履歴をファイルに書き込む。
    ///
    /// # Errors
    ///
    /// ファイルを読み書きできない場合にエラーを返す。学習は、保存していない変更として残る。
    pub fn write(self) -> io::Result<SavedHistory> {
        let mut changes = 0;
        let saved = self.storage.change_history(|history| {
            // 履歴より先に回数を読む。間に加わった学習は、次の保存の対象になる。
            changes = self.converter.history_changes();
            self.converter.merge_history(std::mem::take(history));
            *history = self.converter.history();
        })?;
        self.converter.mark_history_saved(&saved.value);
        Ok(SavedHistory {
            modified: saved.modified,
            changes,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, thread, time::Instant};

    use kasane_engine::{
        converter::Segment,
        dictionary::builder::DictionaryBuilder,
        history::HistoryEntry,
        session::{Key, KeyEvent},
    };

    use super::*;

    #[test]
    fn records_that_the_model_is_missing() {
        let directory = tempfile::tempdir().unwrap();
        let dictionary = DictionaryBuilder::new(1).build().unwrap();
        fs::write(directory.path().join(DICTIONARY_FILE), dictionary).unwrap();
        let resources = Resources {
            directory: directory.path().to_owned(),
        };
        let storage = Storage::new(directory.path().join("Kasane"));
        storage.set_model_error(Some("前回の失敗")).unwrap();
        let host = Host::new(&resources, storage.clone(), |_| {}).unwrap();
        assert!(!storage.has_model_error());
        let (_, mut session) = host.session();
        for key in "kasane".chars() {
            let _ = session.handle(KeyEvent::new(Key::Character(key)));
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while !storage.has_model_error() {
            assert!(Instant::now() < deadline, "失敗を記録しない");
            thread::sleep(Duration::from_millis(1));
        }
        assert!(!host.is_model_ready());
    }

    #[test]
    fn keeps_changes_of_both_processes() {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::new(directory.path().to_owned());
        let dictionary = DictionaryBuilder::new(1).build().unwrap();
        let converter = Arc::new(Converter::new(Dictionary::new(dictionary).unwrap()));
        let learn = |reading: &str, surface: &str| {
            converter.learn(&[Segment::chosen(reading.to_owned(), surface.to_owned())]);
        };
        let save = || {
            let save = HistorySave {
                converter: converter.clone(),
                storage: storage.clone(),
            };
            save.write().unwrap()
        };
        learn("あい", "藍");
        learn("かさね", "襲");
        save();

        // 入力メソッドの学習を保存する前に、設定画面が別の記録を削除する。
        learn("せっけい", "設計");
        storage
            .change_history(|history| drop(history.remove("あい", "藍")))
            .unwrap();
        save();
        let history = storage.history().unwrap();
        let mut surfaces: Vec<&str> = history.iter().map(HistoryEntry::surface).collect();
        surfaces.sort_unstable();
        assert_eq!(surfaces, ["襲", "設計"]);
    }
}
