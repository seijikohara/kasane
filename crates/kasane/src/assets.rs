//! 実行ファイルに含むアイコン。

use std::borrow::Cow;

use gpui_kit::{AssetSource, SharedString};

/// アイコンと、アイコンのファイルを定義する。
macro_rules! icons {
    ($($(#[$document:meta])* $name:ident => $file:literal),+ $(,)?) => {
        /// 画面のアイコン。
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Icon {
            $($(#[$document])* $name),+
        }

        impl Icon {
            const FILES: &[(&str, &[u8])] = &[
                $(($file, include_bytes!(concat!("../assets/", $file)))),+
            ];

            /// GPUI に渡すパスを返す。
            #[must_use]
            pub fn path(self) -> SharedString {
                match self {
                    $(Self::$name => $file.into()),+
                }
            }
        }
    };
}

icons! {
    /// 左右の矢印
    Arrows => "icons/arrows.svg",
    /// 本
    Book => "icons/book.svg",
    /// 閉じる
    Close => "icons/close.svg",
    /// 時計回りの矢印と時計
    History => "icons/history.svg",
    /// 情報
    Info => "icons/info.svg",
    /// キーボード
    Keyboard => "icons/keyboard.svg",
    /// 鉛筆
    Pencil => "icons/pencil.svg",
    /// 追加
    Plus => "icons/plus.svg",
    /// 虫眼鏡
    Search => "icons/search.svg",
    /// きらめき
    Sparkle => "icons/sparkle.svg",
    /// 文字
    Text => "icons/text.svg",
    /// ごみ箱
    Trash => "icons/trash.svg",
}

/// アプリのアイコンのパス。
pub const APP_ICON: &str = "AppIcon.svg";

/// GPUI に渡すすべてのファイル。
fn files() -> impl Iterator<Item = (&'static str, &'static [u8])> {
    let app_icon: &[u8] = include_bytes!("../../../resources/AppIcon.svg");
    Icon::FILES.iter().copied().chain([(APP_ICON, app_icon)])
}

/// 実行ファイルに含むファイルを GPUI に渡す。
#[derive(Clone, Copy, Debug)]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<Cow<'static, [u8]>>> {
        Ok(files()
            .find(|(file, _)| *file == path)
            .map(|(_, content)| Cow::Borrowed(content)))
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<SharedString>> {
        Ok(files()
            .filter(|(file, _)| file.starts_with(path))
            .map(|(file, _)| file.into())
            .collect())
    }
}
