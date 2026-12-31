//! 実行ファイルに含むアイコン。

use std::borrow::Cow;

use gpui_kit::{
    AssetSource, Result, SharedString,
    assets::{Assets as ComponentAssets, IconNamed, icon_assets},
};

/// 画面で使うアイコンを定義する。
///
/// GPUI Kit の目録には、実行ファイルに含まれないアイコンもあり、指定しても表示されない。使える
/// アイコンを、専用の型で限る。
macro_rules! icons {
    ($($name:ident),+ $(,)?) => {
        icon_assets!(AppIcons, [$($name),+]);

        /// 画面のアイコン。
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[expect(missing_docs, reason = "名前は、GPUI Kit のアイコンの名前である")]
        pub enum IconName {
            $($name),+
        }

        impl IconNamed for IconName {
            fn path(self) -> SharedString {
                match self {
                    $(Self::$name => gpui_kit::assets::IconName::$name.path()),+
                }
            }
        }

        #[cfg(test)]
        const ALL: &[IconName] = &[$(IconName::$name),+];
    };
}

icons![
    ArrowLeftRight,
    Book,
    Info,
    Keyboard,
    Pencil,
    Plus,
    RotateCcwClock,
    Search,
    Sparkles,
    Trash,
    Type,
    X,
];

/// アプリのアイコンのパス。
pub const APP_ICON: &str = "AppIcon.svg";
const APP_ICON_CONTENT: &[u8] = include_bytes!("../../../resources/AppIcon.svg");

/// 画面と、GPUI Kit の部品が使うファイルを GPUI に渡す。
#[derive(Clone, Copy, Debug)]
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == APP_ICON {
            return Ok(Some(Cow::Borrowed(APP_ICON_CONTENT)));
        }
        let icon = AppIcons.load(path)?;
        if icon.is_some() {
            return Ok(icon);
        }
        ComponentAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = AppIcons.list(path)?;
        paths.extend(ComponentAssets.list(path)?);
        if APP_ICON.starts_with(path) {
            paths.push(APP_ICON.into());
        }
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_executable_contains_every_icon() {
        let paths = ALL.iter().map(|icon| icon.path());
        for path in paths.chain([APP_ICON.into()]) {
            let content = Assets.load(&path).unwrap();
            assert!(content.is_some_and(|content| content.starts_with(b"<")));
        }
    }
}
