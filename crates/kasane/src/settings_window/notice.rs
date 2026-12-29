//! 操作の結果の表示。

use gpui::{App, Div, SharedString, Window, div, prelude::*, text};
use objc2_foundation::MainThreadMarker;

use crate::{accessibility, theme::Theme, ui::components::Button};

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

    /// 結果を折り返して表示する。削除の後は、元に戻すボタンを付ける。
    pub(super) fn render(
        &self,
        theme: &Theme,
        on_undo: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Div {
        let color = if self.kind == Kind::Error {
            theme.critical
        } else {
            theme.text
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap_3()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(color)
                    .child(text!(self.text.clone())),
            )
            .when(self.kind == Kind::Removal, |this| {
                this.child(
                    Button::new("undo", "元に戻す")
                        .on_click(move |_, window, cx| on_undo(window, cx)),
                )
            })
    }
}
