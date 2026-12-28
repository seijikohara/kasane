//! アプリのバンドル。
//!
//! 入力メソッドと設定画面は、別のアプリである。設定画面のアプリは、入力メソッドのアプリの
//! 中にある。macOS は、入力メソッドのプロセスをアプリの識別子で探す。同じ識別子のプロセスが
//! ほかに動いている間は、入力メソッドを起動せず、入力欄と接続しない。

use std::path::Path;

use objc2::rc::Retained;
use objc2_foundation::{NSBundle, NSString, NSURL};

/// 設定画面のアプリの場所。入力メソッドのアプリからの相対パスである。`script/bundle` が作る。
const SETTINGS_APP: &str = "Contents/Helpers/KasaneSettings.app";

/// 入力メソッドのバンドルを返す。
///
/// 設定画面のプロセスでは、設定画面を含むアプリのバンドルを返す。開発中の実行ファイルは、
/// バンドルの外で動く。その場合は、実行中のプロセスのバンドルを返す。
#[must_use]
pub fn input_method() -> Retained<NSBundle> {
    let main = NSBundle::mainBundle();
    let path = main.bundlePath().to_string();
    enclosing_app(Path::new(&path))
        .and_then(Path::to_str)
        .and_then(|path| NSBundle::bundleWithPath(&NSString::from_str(path)))
        .unwrap_or(main)
}

/// 設定画面のアプリの場所を返す。バンドルの外で動いている場合は `None` を返す。
#[must_use]
pub fn settings_app() -> Option<Retained<NSURL>> {
    let path = Path::new(&input_method().bundlePath().to_string()).join(SETTINGS_APP);
    path.exists()
        .then(|| NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy())))
}

/// 設定画面のアプリのパスから、入力メソッドのアプリのパスを求める。
fn enclosing_app(settings: &Path) -> Option<&Path> {
    let depth = Path::new(SETTINGS_APP).components().count();
    settings
        .ends_with(SETTINGS_APP)
        .then(|| settings.ancestors().nth(depth))
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_app_that_contains_the_settings() {
        let app = Path::new("/Users/me/Library/Input Methods/Kasane.app");
        assert_eq!(enclosing_app(&app.join(SETTINGS_APP)), Some(app));
        assert_eq!(enclosing_app(app), None);
        assert_eq!(
            enclosing_app(Path::new("/Applications/KasaneSettings.app")),
            None
        );
    }
}
