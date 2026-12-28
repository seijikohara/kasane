//! macOS 用の日本語入力メソッド「Kasane」。
//!
//! 変換は `kasane_engine` が行う。この crate は、エンジンを macOS に接続し、候補ウィンドウと
//! 設定画面を表示する。

pub mod assets;
pub mod host;
pub mod input_method;
pub mod input_source;
pub mod settings_window;
pub mod storage;
pub mod theme;
pub mod ui;

/// 設定画面を開くコマンドライン引数。
pub const SETTINGS_ARGUMENT: &str = "--settings";

/// macOS に入力メソッドを登録するコマンドライン引数。
pub const REGISTER_ARGUMENT: &str = "--register";

/// アプリの版。`script/bundle` は、配布する版をコンパイラに渡す。
pub const VERSION: &str = match option_env!("KASANE_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};
