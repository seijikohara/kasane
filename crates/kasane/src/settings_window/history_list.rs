//! 学習履歴の一覧。

use gpui::{
    AnyElement, AppContext as _, Context, Entity, PromptButton, PromptLevel, Render, SharedString,
    Window, div, prelude::*, px, text, uniform_list,
};
use kasane_engine::history::{History, HistoryEntry};

use crate::{
    assets::Icon,
    storage::Storage,
    theme::{ActiveTheme as _, Theme, tabular_digits},
    ui::{
        components::{Button, caption, card, divider},
        text_input::{TextChanged, TextInput},
    },
};

/// 学習した変換の一覧。
pub(super) struct HistoryList {
    storage: Storage,
    /// 表示する変換。最近使った順に並べる。
    visible: Vec<HistoryEntry>,
    is_history_empty: bool,
    search: Entity<TextInput>,
    error: Option<SharedString>,
}

impl HistoryList {
    pub(super) fn new(storage: Storage, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new("検索", "検索", cx).for_search());
        cx.subscribe(&search, |this, _, _: &TextChanged, cx| this.reload(cx))
            .detach();
        let mut this = Self {
            storage,
            visible: Vec::new(),
            is_history_empty: true,
            search,
            error: None,
        };
        this.reload(cx);
        this
    }

    /// 履歴を読み直す。入力メソッドが、画面を開いている間も履歴を変更するためである。
    pub(super) fn reload(&mut self, cx: &mut Context<Self>) {
        match self.storage.history() {
            Ok(history) => {
                self.error = None;
                self.show(&history, cx);
            }
            Err(error) => {
                self.error = Some(format!("学習履歴を読み取れない: {error}").into());
                cx.notify();
            }
        }
    }

    fn show(&mut self, history: &History, cx: &mut Context<Self>) {
        self.is_history_empty = history.is_empty();
        let query = self.search.read(cx).text();
        self.visible = history
            .iter()
            .filter(|entry| entry.reading.contains(query) || entry.surface.contains(query))
            .cloned()
            .collect();
        self.visible
            .sort_by_key(|entry| std::cmp::Reverse(entry.last_used));
        cx.notify();
    }

    fn change(&mut self, change: impl FnOnce(&mut History), cx: &mut Context<Self>) {
        match self.storage.change_history(change) {
            Ok(changed) => {
                self.error = None;
                self.show(&changed.value, cx);
            }
            Err(error) => {
                self.error = Some(format!("学習履歴を保存できない: {error}").into());
                cx.notify();
            }
        }
    }

    fn remove_all(window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Warning,
            "すべての学習履歴を削除する",
            Some("削除した履歴は、元に戻せない。"),
            &[PromptButton::ok("削除"), PromptButton::cancel("キャンセル")],
            cx,
        );
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                // ウィンドウを閉じた後の操作は、結果を使わない。
                drop(this.update(cx, |this, cx| {
                    this.change(|history| *history = History::default(), cx);
                }));
            }
        })
        .detach();
    }

    fn row(&self, index: usize, theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let Some(entry) = self.visible.get(index) else {
            return gpui::Empty.into_any_element();
        };
        let (reading, surface) = (entry.reading.clone(), entry.surface.clone());
        div()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .h(px(34.))
                    .px_4()
                    .child(
                        div()
                            .w(px(170.))
                            .flex_none()
                            .truncate()
                            .text_color(theme.text_muted)
                            .child(text!(id = ("reading", index), entry.reading.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(text!(id = ("surface", index), entry.surface.clone())),
                    )
                    .child(
                        caption(theme)
                            .font_features(tabular_digits())
                            .child(text!(id = ("count", index), format!("{} 回", entry.count))),
                    )
                    .child(
                        Button::icon_only(
                            ("remove", index),
                            format!("「{surface}」を削除"),
                            Icon::Trash,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.change(|history| history.remove(&reading, &surface), cx);
                        })),
                    ),
            )
            .child(divider(theme))
            .into_any_element()
    }
}

impl Render for HistoryList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let is_empty = self.visible.is_empty();
        let empty_text = if self.is_history_empty {
            "学習した変換はない。"
        } else {
            "一致する変換はない。"
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_3()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(200.)).child(self.search.clone()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(theme.critical)
                            .children(self.error.clone().map(|error| text!(error))),
                    )
                    .when(!self.is_history_empty, |this| {
                        this.child(
                            Button::new("remove-all", "すべて削除…")
                                .destructive()
                                .on_click(
                                    cx.listener(|_, _, window, cx| Self::remove_all(window, cx)),
                                ),
                        )
                    }),
            )
            .child(
                card(theme)
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .map(|this| {
                        if is_empty {
                            this.items_center()
                                .justify_center()
                                .text_color(theme.text_muted)
                                .child(text!(empty_text))
                        } else {
                            this.child(
                                uniform_list(
                                    "history",
                                    self.visible.len(),
                                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                        range
                                            .map(|index| this.row(index, cx.theme(), cx))
                                            .collect::<Vec<_>>()
                                    }),
                                )
                                .size_full(),
                            )
                        }
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;

    #[gpui::test]
    fn removes_learned_conversions(cx: &mut TestAppContext) {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::new(directory.path().to_owned());
        let lines = [("愛", 10), ("藍", 20)].map(|(surface, last_used)| {
            serde_json::json!({
                "reading": "あい",
                "surface": surface,
                "count": 1,
                "last_used": last_used,
                "is_selected": true,
                "is_phrase": false,
            })
            .to_string()
        });
        storage
            .change_history(|history| *history = History::from_json_lines(&lines.join("\n")))
            .unwrap();

        cx.update(|cx| super::super::init(Theme::dark(), cx));
        let list = cx.new(|cx| HistoryList::new(storage.clone(), cx));
        let surfaces = |list: &HistoryList| -> Vec<String> {
            list.visible
                .iter()
                .map(|entry| entry.surface.clone())
                .collect()
        };
        list.read_with(cx, |list, _| assert_eq!(surfaces(list), ["藍", "愛"]));

        list.update(cx, |list, cx| {
            list.change(|history| history.remove("あい", "藍"), cx);
        });
        list.read_with(cx, |list, _| assert_eq!(surfaces(list), ["愛"]));
        assert_eq!(storage.history().unwrap().len(), 1);
    }
}
