//! 操作の結果の表示。
//!
//! GPUI Kit の通知は、一覧に重なり、時間で消える。「元に戻す」を押せる間は表示し、一覧の位置を
//! 動かさないため、自作の行を使う。

use std::{io, rc::Rc};

use gpui_kit::{
    App, Div, Role, SharedString, Window,
    component::{Sizable as _, alert::Alert},
    div,
    prelude::*,
    text,
};
use objc2_foundation::MainThreadMarker;

use crate::{
    accessibility,
    theme::{BODY, Theme},
    ui::{
        components::{CONTROL_HEIGHT, button, caption, once},
        shortened_text::shortened_text,
    },
};

/// ユーザーのデータの保存場所。失敗の説明で使う。
pub(super) const STORAGE: &str = "ホームの「ライブラリ/Application Support/Kasane」";

/// 読み書きの失敗を、原因と対処を含む文で説明する。
///
/// `action` は失敗した操作、`place` は読み書きした場所である。macOS が返す説明は英語であり、対処を
/// 含まないため、原因が分からない場合だけ表示する。
pub(super) fn failure(action: &str, place: &str, error: &io::Error) -> String {
    log::error!("{action}: {error}");
    let reason = match error.kind() {
        io::ErrorKind::PermissionDenied => {
            format!("{place}のアクセス権がない。Finder の「情報を見る」で、アクセス権を確かめる。")
        }
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => {
            "空き容量がない。不要なファイルを削除してから、もう一度操作する。".to_owned()
        }
        io::ErrorKind::ReadOnlyFilesystem => format!("{place}は、読み取り専用である。"),
        io::ErrorKind::NotFound => {
            format!("{place}がない。移動または削除していないかを確かめる。")
        }
        io::ErrorKind::InvalidData => {
            "ファイルの内容が壊れている。設定を変えると、元の内容を残して作り直す。".to_owned()
        }
        _ => format!("もう一度操作する。原因: {error}"),
    };
    format!("{action}。{reason}")
}

/// 操作の結果。
#[derive(Clone, Debug)]
pub(super) struct Notice {
    text: SharedString,
    pub(super) kind: Kind,
}

/// 結果の種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    /// 成功した操作。
    Info,
    /// 元に戻せる削除。
    Removal,
    /// 失敗した操作。
    Error,
}

impl Notice {
    /// 結果を作り、読み上げを依頼する。スクリーンリーダーは、画面に加わった文に気付かない。
    pub(super) fn new(kind: Kind, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        if let Some(main_thread) = MainThreadMarker::new() {
            accessibility::announce(&text, main_thread);
        }
        Self { text, kind }
    }

    /// 結果の文を表示する。
    pub(super) fn text(&self, theme: &Theme) -> Div {
        let color = if self.kind == Kind::Error {
            theme.critical
        } else {
            theme.text
        };
        div()
            .min_w_0()
            .text_color(color)
            .child(text!(self.text.clone()))
    }

    /// 画面の全体に関わる失敗を、帯で表示する。
    pub(super) fn alert(&self) -> Alert {
        Alert::error("error", self.text.clone())
            .small()
            .text_size(BODY)
    }

    /// 結果の文を 1 行で表示する。収まらない場合は、「」で囲んだ対象だけを省略し、操作を残す。
    fn line(&self, theme: &Theme) -> impl IntoElement + use<> {
        let (target, action) = self
            .text
            .split_at(self.text.rfind('」').unwrap_or(self.text.len()));
        div()
            .id("notice")
            .role(Role::Label)
            .aria_label(self.text.clone())
            .flex_1()
            .min_w_0()
            .h(CONTROL_HEIGHT)
            .text_color(theme.text)
            .child(shortened_text(target, action, Rc::default()))
    }
}

/// 一覧の下の行を作る。操作の結果がない間は、一覧の件数を表示する。
///
/// 行の高さを常に確保する。結果の表示で一覧が動くと、次のクリックが別の行に届くためである。
pub(super) fn footer(
    notice: Option<&Notice>,
    count: usize,
    theme: &Theme,
    cx: &App,
    on_undo: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    let is_removal = notice.is_some_and(|notice| notice.kind == Kind::Removal);
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap_3()
        .min_h(CONTROL_HEIGHT)
        .child(match notice {
            // 長い単語の削除でも、行の高さを変えない。
            Some(notice) if is_removal => notice.line(theme).into_any_element(),
            Some(notice) => notice.text(theme).flex_1().into_any_element(),
            None => caption(cx)
                .child(text!(format!("{count} 件")))
                .into_any_element(),
        })
        .when(is_removal, |this| {
            this.child(
                button("undo", "元に戻す")
                    .outline()
                    .on_click(once(move |_, window, cx| on_undo(window, cx))),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explains_a_failure_with_a_remedy() {
        let text = |error: io::Error| failure("設定を保存できない", STORAGE, &error);
        for kind in [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::StorageFull,
            io::ErrorKind::ReadOnlyFilesystem,
            io::ErrorKind::NotFound,
            io::ErrorKind::InvalidData,
        ] {
            let text = text(kind.into());
            assert!(text.starts_with("設定を保存できない。"), "{text}");
            assert!(!text.contains(&kind.to_string()), "{text}");
        }
        // 原因が分からない場合は、macOS の説明を表示する。
        let text = text(io::Error::other("unknown"));
        assert!(text.ends_with("原因: unknown"), "{text}");
    }
}
