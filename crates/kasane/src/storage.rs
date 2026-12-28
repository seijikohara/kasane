//! ユーザーのデータの保存。
//!
//! 入力メソッドと設定画面は、別のプロセスで動く。2 つのプロセスは、同じファイルを
//! 読み書きする。書き込みの途中のファイルを読まないように、一時ファイルに書いてから
//! 名前を変える。

use std::{
    env, fs,
    io::{self, Write as _},
    os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _},
    path::{Path, PathBuf},
    time::SystemTime,
};

use kasane_engine::{history::History, session::Settings, user_dictionary::UserDictionary};
use serde::{Deserialize, Serialize};

/// データを置くディレクトリの名前。
const DIRECTORY_NAME: &str = "Kasane";
/// 入力した内容を含むため、ディレクトリとファイルを本人だけが読める権限で作る。
const DIRECTORY_MODE: u32 = 0o700;
const FILE_MODE: u32 = 0o600;

/// 保存するデータの種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Document {
    /// 設定
    Preferences,
    /// ユーザー辞書
    UserDictionary,
    /// 学習履歴
    History,
}

impl Document {
    fn file_name(self) -> &'static str {
        match self {
            Self::Preferences => "preferences.json",
            Self::UserDictionary => "user_dictionary.tsv",
            Self::History => "history.jsonl",
        }
    }
}

/// アプリの設定。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// 入力の設定。
    #[serde(flatten)]
    pub input: Settings,
    /// 言語モデルを使う。
    pub language_model: bool,
    /// 挿入位置の前の文字列を、変換の手がかりに使う。
    pub surrounding_text: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            input: Settings::default(),
            language_model: true,
            surrounding_text: true,
        }
    }
}

/// データの保存場所。
#[derive(Clone, Debug)]
pub struct Storage {
    directory: PathBuf,
}

impl Storage {
    /// ユーザーの標準の保存場所を使う。ホームディレクトリが不明な場合は `None` を返す。
    #[must_use]
    pub fn for_user() -> Option<Self> {
        let library = env::home_dir()?.join("Library/Application Support");
        Some(Self::new(library.join(DIRECTORY_NAME)))
    }

    /// 指定したディレクトリを使う。
    #[must_use]
    pub fn new(directory: PathBuf) -> Self {
        Self { directory }
    }

    fn file(&self, document: Document) -> PathBuf {
        self.directory.join(document.file_name())
    }

    /// 最後に書き込まれた時刻を返す。ファイルがない場合は `None` を返す。
    #[must_use]
    pub fn modified(&self, document: Document) -> Option<SystemTime> {
        fs::metadata(self.file(document)).ok()?.modified().ok()
    }

    /// 設定を読む。読み取れない場合は、既定の設定を返す。
    #[must_use]
    pub fn preferences(&self) -> Preferences {
        let text = self.read(Document::Preferences);
        if text.is_empty() {
            return Preferences::default();
        }
        serde_json::from_str(&text).unwrap_or_else(|error| {
            log::error!("設定を読み取れない: {error}");
            Preferences::default()
        })
    }

    /// 設定を書き込む。
    ///
    /// # Errors
    ///
    /// ファイルに書き込めない場合にエラーを返す。
    pub fn save_preferences(&self, preferences: &Preferences) -> io::Result<()> {
        let text = serde_json::to_string_pretty(preferences)?;
        self.write(Document::Preferences, &text)
    }

    /// ユーザー辞書を読む。
    #[must_use]
    pub fn user_dictionary(&self) -> UserDictionary {
        let Ok(dictionary) = self.read(Document::UserDictionary).parse();
        dictionary
    }

    /// ユーザー辞書を書き込む。
    ///
    /// # Errors
    ///
    /// ファイルに書き込めない場合にエラーを返す。
    pub fn save_user_dictionary(&self, dictionary: &UserDictionary) -> io::Result<()> {
        self.write(Document::UserDictionary, &dictionary.to_string())
    }

    /// 学習履歴を読む。
    #[must_use]
    pub fn history(&self) -> History {
        History::from_json_lines(&self.read(Document::History))
    }

    /// 学習履歴を書き込む。
    ///
    /// # Errors
    ///
    /// ファイルに書き込めない場合にエラーを返す。
    pub fn save_history(&self, history: &History) -> io::Result<()> {
        self.write(Document::History, &history.to_json_lines())
    }

    fn read(&self, document: Document) -> String {
        let file = self.file(document);
        match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                log::error!("{} を読み取れない: {error}", file.display());
                String::new()
            }
        }
    }

    fn write(&self, document: Document, text: &str) -> io::Result<()> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(DIRECTORY_MODE)
            .create(&self.directory)?;
        let file = self.file(document);
        // 2 つのプロセスが同時に書き込んでも、互いの一時ファイルを壊さない名前にする。
        let temporary = self.directory.join(format!(
            "{}.{}.tmp",
            document.file_name(),
            std::process::id()
        ));
        let result =
            write_synchronized(&temporary, text).and_then(|()| fs::rename(&temporary, &file));
        if result.is_err() {
            // 書き込みの失敗を報告するため、後始末の失敗は無視する。
            drop(fs::remove_file(&temporary));
        }
        result
    }
}

fn write_synchronized(file: &Path, text: &str) -> io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(FILE_MODE)
        .open(file)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use kasane_engine::user_dictionary::{UserWord, WordClass};

    use super::*;

    fn storage() -> (tempfile::TempDir, Storage) {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::new(directory.path().join("Kasane"));
        (directory, storage)
    }

    #[test]
    fn starts_with_empty_documents() {
        let (_directory, storage) = storage();
        assert_eq!(storage.preferences(), Preferences::default());
        assert!(storage.user_dictionary().words().is_empty());
        assert!(storage.history().is_empty());
        assert_eq!(storage.modified(Document::History), None);
    }

    #[test]
    fn restores_saved_documents() {
        let (_directory, storage) = storage();
        let mut preferences = Preferences {
            language_model: false,
            ..Preferences::default()
        };
        preferences.input.live_conversion = false;
        storage.save_preferences(&preferences).unwrap();
        assert_eq!(storage.preferences(), preferences);

        let word = UserWord::new("かさね", "重", WordClass::Noun).unwrap();
        let dictionary = UserDictionary::new([word]);
        storage.save_user_dictionary(&dictionary).unwrap();
        assert_eq!(storage.user_dictionary(), dictionary);
        assert!(storage.modified(Document::UserDictionary).is_some());
    }

    #[test]
    fn keeps_known_settings_of_another_version() {
        let (_directory, storage) = storage();
        storage
            .write(
                Document::Preferences,
                r#"{ "learning": false, "unknown": 1 }"#,
            )
            .unwrap();
        let preferences = storage.preferences();
        assert!(!preferences.input.learning);
        assert!(preferences.input.live_conversion);
    }

    #[test]
    fn hides_the_documents_from_other_users() {
        let (_directory, storage) = storage();
        storage.save_history(&History::default()).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&storage.directory), DIRECTORY_MODE);
        assert_eq!(mode(&storage.file(Document::History)), FILE_MODE);
    }

    #[test]
    fn leaves_no_temporary_files() {
        let (_directory, storage) = storage();
        storage.save_history(&History::default()).unwrap();
        assert_eq!(fs::read_dir(&storage.directory).unwrap().count(), 1);
    }
}
