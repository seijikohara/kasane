//! 操作の結果の表示。

use gpui::{App, Div, SharedString, Window, div, prelude::*, text};
use objc2_foundation::MainThreadMarker;

use crate::{
    accessibility,
    theme::Theme,
    ui::components::{Button, CONTROL_HEIGHT, caption},
};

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
}

/// 一覧の下の行を作る。操作の結果がない間は、一覧の件数を表示する。
///
/// 行の高さを常に確保する。結果の表示で一覧が動くと、次のクリックが別の行に届くためである。
pub(super) fn footer(
    notice: Option<&Notice>,
    count: usize,
    theme: &Theme,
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
            Some(notice) if is_removal => notice.text(theme).flex_1().truncate(),
            Some(notice) => notice.text(theme).flex_1(),
            None => caption(theme).child(format!("{count} 件")),
        })
        .when(is_removal, |this| {
            this.child(
                Button::new("undo", "元に戻す").on_click(move |_, window, cx| on_undo(window, cx)),
            )
        })
}
