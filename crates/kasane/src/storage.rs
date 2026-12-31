//! ユーザーのデータの保存。
//!
//! 入力メソッドと設定画面は、別のプロセスで動く。2 つのプロセスは、同じファイルを
//! 読み書きする。次の 2 つの規則で、互いの変更を失わないようにする。
//!
//! - 変更は、ファイルを読み直してから行う。読み直しから書き込みまでを、ロックで排他する。
//! - 書き込みは、一時ファイルに書いてから名前を変える。読み取りの側は、書き込みの途中の
//!   内容を読まない。

use std::{
    borrow::Cow,
    env,
    fs::{self, File},
    io::{self, Write as _},
    os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _},
    path::{Path, PathBuf},
    time::SystemTime,
};

use kasane_engine::{
    history::History, romaji::CustomRules, session::Settings, user_dictionary::UserDictionary,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{input_source::DEFAULT_LAYOUT, settings_window::Section};

/// データを置くディレクトリの名前。
const DIRECTORY_NAME: &str = "Kasane";
/// 入力した内容を含むため、ディレクトリとファイルを本人だけが読める権限で作る。
const DIRECTORY_MODE: u32 = 0o700;
const FILE_MODE: u32 = 0o600;
/// 変更を排他するためのファイルの名前。
const LOCK_FILE: &str = ".lock";
/// 壊れたファイルの内容を残すファイルの拡張子。
const BACKUP_EXTENSION: &str = "bak";

/// 保存するデータの種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Document {
    /// 設定
    Preferences,
    /// ローマ字の追加の割り当て
    RomajiRules,
    /// ユーザー辞書
    UserDictionary,
    /// 学習履歴
    History,
    /// 言語モデルを読み込めない理由
    ModelError,
}

impl Document {
    const fn file_name(self) -> &'static str {
        match self {
            Self::Preferences => "preferences.json",
            Self::RomajiRules => "romaji_rules.tsv",
            Self::UserDictionary => "user_dictionary.tsv",
            Self::History => "history.jsonl",
            Self::ModelError => "model_error.txt",
        }
    }
}

/// 候補ウィンドウの文字の大きさ。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateSize {
    /// 小
    Small,
    /// 中
    #[default]
    Medium,
    /// 大
    Large,
}

/// アプリの設定。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    /// 入力の設定。
    #[serde(flatten)]
    pub input: Settings,
    /// 言語モデルを使う。
    pub language_model: bool,
    /// 挿入位置の前の文字列を、変換の手がかりに使う。
    pub surrounding_text: bool,
    /// 候補ウィンドウの文字の大きさ。
    pub candidate_size: CandidateSize,
    /// 入力に使うキー配列の識別子。
    pub keyboard_layout: String,
    /// 設定画面で最後に表示した分類。
    pub section: Section,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            input: Settings::default(),
            language_model: true,
            surrounding_text: true,
            candidate_size: CandidateSize::default(),
            keyboard_layout: DEFAULT_LAYOUT.to_owned(),
            section: Section::default(),
        }
    }
}

/// 設定を読む。項目ごとに解釈し、解釈できない項目には既定値を使う。
///
/// 全体が JSON のオブジェクトではない場合は `None` を返す。
fn parse_preferences(text: &str) -> Option<Preferences> {
    let mut preferences = Preferences::default();
    if text.is_empty() {
        return Some(preferences);
    }
    let saved: Map<String, Value> = serde_json::from_str(text).ok()?;
    for (key, value) in saved {
        let mut fields = serde_json::to_value(&preferences).ok()?;
        fields[&key] = value;
        match serde_json::from_value(fields) {
            Ok(changed) => preferences = changed,
            Err(error) => log::warn!("設定「{key}」を解釈できない: {error}"),
        }
    }
    Some(preferences)
}

/// ローマ字の追加の割り当てを読む。使えない行は、割り当てと別に保持する。
fn parse_romaji_rules(text: &str) -> CustomRules {
    let Ok(rules) = text.parse::<CustomRules>();
    for line in rules.unusable() {
        log::warn!(
            "ローマ字の割り当て「{}」を使えない: {}",
            line.spelling(),
            line.error()
        );
    }
    rules
}

/// 変更した内容。
#[derive(Clone, Debug)]
pub struct Changed<T> {
    /// 変更の後の内容。
    pub value: T,
    /// ファイルを書き込んだ時刻。
    pub modified: Option<SystemTime>,
}

/// 必ず書き込む変更を作る。
fn always<T>(change: impl FnOnce(&mut T)) -> impl FnOnce(&mut T) -> bool {
    |value| {
        change(value);
        true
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
    pub const fn new(directory: PathBuf) -> Self {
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

    /// 設定を読む。ファイルがない場合は、既定の設定を返す。
    ///
    /// # Errors
    ///
    /// ファイルを読み取れない場合にエラーを返す。
    pub fn preferences(&self) -> io::Result<Preferences> {
        parse_preferences(&self.read(Document::Preferences)?)
            .ok_or_else(|| io::ErrorKind::InvalidData.into())
    }

    /// 設定を変更する。
    ///
    /// # Errors
    ///
    /// ファイルを読み書きできない場合にエラーを返す。変更は保存されない。
    pub fn change_preferences(
        &self,
        change: impl FnOnce(&mut Preferences),
    ) -> io::Result<Changed<Preferences>> {
        self.change(
            Document::Preferences,
            parse_preferences,
            |preferences| Ok(serde_json::to_string_pretty(preferences)?),
            always(change),
        )
    }

    /// ローマ字の追加の割り当てを読む。ファイルがない場合は、空の一覧を返す。
    ///
    /// # Errors
    ///
    /// ファイルを読み取れない場合にエラーを返す。
    pub fn romaji_rules(&self) -> io::Result<CustomRules> {
        Ok(parse_romaji_rules(&self.read(Document::RomajiRules)?))
    }

    /// ローマ字の追加の割り当てを変更する。`change` が、変更しなかったことを表す `false` を返した
    /// 場合は、ファイルを書き込まない。
    ///
    /// # Errors
    ///
    /// ファイルを読み書きできない場合にエラーを返す。変更は保存されない。
    pub fn change_romaji_rules(
        &self,
        change: impl FnOnce(&mut CustomRules) -> bool,
    ) -> io::Result<Changed<CustomRules>> {
        self.change(
            Document::RomajiRules,
            |text| Some(parse_romaji_rules(text)),
            |rules| Ok(rules.to_string()),
            change,
        )
    }

    /// ユーザー辞書を読む。ファイルがない場合は、空の辞書を返す。
    ///
    /// # Errors
    ///
    /// ファイルを読み取れない場合にエラーを返す。
    pub fn user_dictionary(&self) -> io::Result<UserDictionary> {
        let Ok(dictionary) = self.read(Document::UserDictionary)?.parse();
        Ok(dictionary)
    }

    /// ユーザー辞書を変更する。
    ///
    /// # Errors
    ///
    /// ファイルを読み書きできない場合にエラーを返す。変更は保存されない。
    pub fn change_user_dictionary(
        &self,
        change: impl FnOnce(&mut UserDictionary),
    ) -> io::Result<Changed<UserDictionary>> {
        self.change(
            Document::UserDictionary,
            |text| text.parse().ok(),
            |dictionary| Ok(dictionary.to_string()),
            always(change),
        )
    }

    /// 学習履歴を読む。ファイルがない場合は、空の履歴を返す。
    ///
    /// # Errors
    ///
    /// ファイルを読み取れない場合にエラーを返す。
    pub fn history(&self) -> io::Result<History> {
        Ok(History::from_json_lines(&self.read(Document::History)?))
    }

    /// 学習履歴を変更する。
    ///
    /// # Errors
    ///
    /// ファイルを読み書きできない場合にエラーを返す。変更は保存されない。
    pub fn change_history(
        &self,
        change: impl FnOnce(&mut History),
    ) -> io::Result<Changed<History>> {
        self.change(
            Document::History,
            |text| Some(History::from_json_lines(text)),
            |history| Ok(history.to_json_lines()),
            always(change),
        )
    }

    /// 言語モデルを読み込めない理由を記録する。`None` は、読み込みの成功を表す。
    ///
    /// 言語モデルは、入力メソッドのプロセスが読み込む。設定画面は、記録を使って失敗を
    /// 表示する。
    ///
    /// # Errors
    ///
    /// ファイルを書き込めない場合と、削除できない場合にエラーを返す。
    pub fn set_model_error(&self, error: Option<&str>) -> io::Result<()> {
        if let Some(error) = error {
            let _lock = self.lock()?;
            return self.write(Document::ModelError, error);
        }
        match fs::remove_file(self.file(Document::ModelError)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    /// 入力メソッドが、最後に言語モデルを読み込めなかった場合に `true` を返す。
    #[must_use]
    pub fn has_model_error(&self) -> bool {
        self.file(Document::ModelError).exists()
    }

    /// ファイルを読み直して変更し、書き込む。別のプロセスの変更を待つ。`change` が `false` を返した
    /// 場合は、書き込まない。
    ///
    /// 壊れたファイルは、読み取れた部分だけを引き継ぎ、元の内容を別のファイルに残す。
    fn change<T: Default>(
        &self,
        document: Document,
        parse: impl FnOnce(&str) -> Option<T>,
        format: impl FnOnce(&T) -> io::Result<String>,
        change: impl FnOnce(&mut T) -> bool,
    ) -> io::Result<Changed<T>> {
        let _lock = self.lock()?;
        let bytes = self.read_bytes(document)?;
        let text = String::from_utf8_lossy(&bytes);
        let parsed = parse(&text);
        let is_damaged = parsed.is_none() || matches!(text, Cow::Owned(_));
        let mut value = parsed.unwrap_or_default();
        if !change(&mut value) {
            return Ok(Changed {
                value,
                modified: self.modified(document),
            });
        }
        if is_damaged {
            let file = self.file(document);
            let backup = self
                .directory
                .join(format!("{}.{BACKUP_EXTENSION}", document.file_name()));
            fs::copy(&file, &backup)?;
            log::warn!("壊れたファイルを {} に残した", backup.display());
        }
        self.write(document, &format(&value)?)?;
        Ok(Changed {
            value,
            modified: self.modified(document),
        })
    }

    /// 別のプロセスの変更を排他する。戻り値を破棄すると、排他を解く。
    fn lock(&self) -> io::Result<File> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(DIRECTORY_MODE)
            .create(&self.directory)?;
        let file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(FILE_MODE)
            .open(self.directory.join(LOCK_FILE))?;
        file.lock()?;
        Ok(file)
    }

    fn read_bytes(&self, document: Document) -> io::Result<Vec<u8>> {
        match fs::read(self.file(document)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            result => result,
        }
    }

    /// ファイルを読む。UTF-8 として不正な部分を、置換文字に変える。
    fn read(&self, document: Document) -> io::Result<String> {
        self.read_bytes(document)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }

    fn write(&self, document: Document, text: &str) -> io::Result<()> {
        let file = self.file(document);
        let temporary = self.directory.join(format!("{}.tmp", document.file_name()));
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

    use kasane_engine::{
        session::AutoCommit,
        user_dictionary::{UserWord, WordClass},
    };

    use super::*;

    fn storage() -> (tempfile::TempDir, Storage) {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::new(directory.path().join("Kasane"));
        (directory, storage)
    }

    #[test]
    fn starts_with_empty_documents() {
        let (_directory, storage) = storage();
        assert_eq!(storage.preferences().unwrap(), Preferences::default());
        assert!(storage.romaji_rules().unwrap().rules().is_empty());
        assert!(storage.user_dictionary().unwrap().words().is_empty());
        assert!(storage.history().unwrap().is_empty());
        assert_eq!(storage.modified(Document::History), None);
    }

    #[test]
    fn restores_saved_documents() {
        let (_directory, storage) = storage();
        let changed = storage
            .change_preferences(|preferences| {
                preferences.language_model = false;
                preferences.input.live_conversion = false;
            })
            .unwrap();
        assert!(!changed.value.language_model);
        assert_eq!(storage.preferences().unwrap(), changed.value);

        let changed = storage
            .change_romaji_rules(|rules| rules.import("la\tら\n").added == 1)
            .unwrap();
        assert_eq!(storage.romaji_rules().unwrap(), changed.value);
        assert_eq!(changed.value.rules().len(), 1);

        let word = UserWord::new("かさね", "重", WordClass::Noun).unwrap();
        let changed = storage
            .change_user_dictionary(|dictionary| assert!(dictionary.add(word)))
            .unwrap();
        assert_eq!(storage.user_dictionary().unwrap(), changed.value);
        assert_eq!(storage.modified(Document::UserDictionary), changed.modified);
    }

    #[test]
    fn keeps_settings_changed_by_another_process() {
        let (_directory, storage) = storage();
        let other = storage.clone();
        storage
            .change_preferences(|preferences| preferences.input.learning = false)
            .unwrap();
        other
            .change_preferences(|preferences| preferences.language_model = false)
            .unwrap();
        let preferences = storage.preferences().unwrap();
        assert!(!preferences.input.learning);
        assert!(!preferences.language_model);
    }

    fn write(storage: &Storage, document: Document, content: &[u8]) {
        fs::create_dir_all(&storage.directory).unwrap();
        fs::write(storage.file(document), content).unwrap();
    }

    #[test]
    fn keeps_known_settings_of_another_version() {
        let (_directory, storage) = storage();
        write(
            &storage,
            Document::Preferences,
            br#"{ "learning": false, "auto_commit": "unknown", "unknown": 1 }"#,
        );
        let preferences = storage.preferences().unwrap();
        assert!(!preferences.input.learning);
        // 以前の版のファイルには、キー配列がない。
        assert_eq!(preferences.keyboard_layout, DEFAULT_LAYOUT);
        assert_eq!(preferences.input.auto_commit, AutoCommit::Off);
        assert!(preferences.input.live_conversion);
    }

    #[test]
    fn keeps_a_copy_of_a_damaged_file() {
        let (_directory, storage) = storage();
        let content = "かさね\t重\t名詞\t\n".as_bytes();
        let damaged = [content, b"\xFF\t\xFF\n"].concat();
        write(&storage, Document::UserDictionary, &damaged);
        let word = UserWord::new("あい", "藍", WordClass::Noun).unwrap();
        let changed = storage
            .change_user_dictionary(|dictionary| assert!(dictionary.add(word)))
            .unwrap();
        let readings = changed.value.words().iter().map(UserWord::reading);
        assert!(readings.clone().any(|reading| reading == "かさね"));
        assert!(readings.clone().any(|reading| reading == "あい"));
        let backup = storage.directory.join("user_dictionary.tsv.bak");
        assert_eq!(fs::read(backup).unwrap(), damaged);

        write(&storage, Document::Preferences, b"{");
        assert!(storage.preferences().is_err());
        storage.change_preferences(|_| {}).unwrap();
        assert_eq!(storage.preferences().unwrap(), Preferences::default());
    }

    #[test]
    fn keeps_the_unusable_lines_of_the_romaji_rules() {
        let (_directory, storage) = storage();
        write(
            &storage,
            Document::RomajiRules,
            "kax\tかっ\nla\tら\n".as_bytes(),
        );
        assert_eq!(storage.romaji_rules().unwrap().rules().len(), 1);
        storage
            .change_romaji_rules(|rules| rules.import("li\tり\n").added == 1)
            .unwrap();
        let saved = fs::read_to_string(storage.file(Document::RomajiRules)).unwrap();
        assert_eq!(saved, "la\tら\nli\tり\nkax\tかっ\n");
    }

    #[test]
    fn does_not_write_a_rejected_change_of_the_romaji_rules() {
        let (_directory, storage) = storage();
        let content = b"# \xFF\r\nla\t\xE3\x82\x89\r\n";
        write(&storage, Document::RomajiRules, content);
        let changed = storage.change_romaji_rules(|_| false).unwrap();
        assert_eq!(changed.value, storage.romaji_rules().unwrap());
        assert_eq!(changed.modified, storage.modified(Document::RomajiRules));
        let saved = fs::read(storage.file(Document::RomajiRules)).unwrap();
        assert_eq!(saved, content);
        assert!(!storage.directory.join("romaji_rules.tsv.bak").exists());
    }

    #[test]
    fn does_not_replace_an_unreadable_file() {
        let (_directory, storage) = storage();
        fs::create_dir_all(storage.file(Document::History)).unwrap();
        assert!(storage.history().is_err());
        assert!(storage.change_history(|_| {}).is_err());
    }

    #[test]
    fn hides_the_documents_from_other_users() {
        let (_directory, storage) = storage();
        storage.change_history(|_| {}).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&storage.directory), DIRECTORY_MODE);
        assert_eq!(mode(&storage.file(Document::History)), FILE_MODE);
    }

    #[test]
    fn records_the_failure_of_the_language_model() {
        let (_directory, storage) = storage();
        storage.set_model_error(None).unwrap();
        assert!(!storage.has_model_error());
        storage.set_model_error(Some("ファイルがない")).unwrap();
        assert!(storage.has_model_error());
        storage.set_model_error(None).unwrap();
        assert!(!storage.has_model_error());
    }

    #[test]
    fn leaves_no_temporary_files() {
        let (_directory, storage) = storage();
        storage.change_history(|_| {}).unwrap();
        let mut names: Vec<_> = fs::read_dir(&storage.directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(names, [LOCK_FILE, "history.jsonl"]);
    }
}
