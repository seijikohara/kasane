//! 学習履歴の一覧。

use std::ops::Range;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, KeyDownEvent, MouseButton,
    PromptButton, PromptLevel, Render, Window, div, prelude::*, px, uniform_list,
};
use kasane_engine::history::{History, HistoryEntry};

use super::notice::{Kind, Notice};
use crate::{
    assets::Icon,
    storage::Storage,
    theme::{ActiveTheme as _, tabular_digits},
    ui::{
        components::Button,
        list::{Command, ListState, Row, empty_message},
        text_input::{TextChanged, TextInput},
    },
};

/// すべての記録の削除を実行するボタンの名前。
const REMOVE_ALL: &str = "すべて削除";

/// 学習した変換の一覧。
pub(super) struct HistoryList {
    storage: Storage,
    /// 表示する変換。最近使った順に並べる。
    visible: Vec<HistoryEntry>,
    is_history_empty: bool,
    search: Entity<TextInput>,
    notice: Option<Notice>,
    list: ListState,
    /// 削除した記録。最後の記録から順に、元に戻す。
    removed: Vec<HistoryEntry>,
    /// 元に戻した記録。最後の記録から順に、もう一度削除する。
    restored: Vec<HistoryEntry>,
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
            notice: None,
            list: ListState::new(cx),
            removed: Vec::new(),
            restored: Vec::new(),
        };
        this.reload(cx);
        this
    }

    /// 検索の入力欄を、キーボードの操作の対象にする。
    pub(super) fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.focus_handle(cx).focus(window, cx);
    }

    fn report(&mut self, kind: Kind, text: String, cx: &mut Context<Self>) {
        self.notice = Some(Notice::new(kind, text));
        cx.notify();
    }

    /// 履歴を読み直す。入力メソッドが、画面を開いている間も履歴を変更するためである。
    pub(super) fn reload(&mut self, cx: &mut Context<Self>) {
        match self.storage.history() {
            Ok(history) => {
                self.notice.take_if(|notice| notice.kind == Kind::Error);
                self.show(&history, cx);
            }
            Err(error) => self.report(Kind::Error, format!("学習履歴を読み取れない: {error}"), cx),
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
        self.list.limit(self.visible.len());
        cx.notify();
    }

    /// 履歴を変更し、保存できたかどうかを返す。保存できない場合は、エラーを表示する。
    fn change(&mut self, change: impl FnOnce(&mut History), cx: &mut Context<Self>) -> bool {
        match self.storage.change_history(change) {
            Ok(changed) => {
                self.notice = None;
                self.show(&changed.value, cx);
                true
            }
            Err(error) => {
                self.report(Kind::Error, format!("学習履歴を保存できない: {error}"), cx);
                false
            }
        }
    }

    fn remove(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(HistoryEntry {
            reading, surface, ..
        }) = self.visible.get(index).cloned()
        else {
            return;
        };
        let mut removed = None;
        if !self.change(|history| removed = history.remove(&reading, &surface), cx) {
            return;
        }
        if let Some(entry) = removed {
            self.removed.push(entry);
            self.restored.clear();
            self.report(Kind::Removal, format!("「{surface}」を削除した。"), cx);
        } else {
            // 画面に表示した後に、入力メソッドが削除した。
            self.report(Kind::Info, format!("「{surface}」は削除済みである。"), cx);
        }
        self.list
            .select(index.checked_sub(usize::from(index >= self.visible.len())));
        self.list.focus_handle.focus(window, cx);
    }

    pub(super) const fn can_undo(&self) -> bool {
        !self.removed.is_empty()
    }

    pub(super) const fn can_redo(&self) -> bool {
        !self.restored.is_empty()
    }

    /// 最後に削除した記録を元に戻す。
    pub(super) fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.removed.pop() else {
            return;
        };
        if self.change(|history| history.restore(entry.clone()), cx) {
            let text = format!("「{}」の削除を取り消した。", entry.surface);
            self.report(Kind::Info, text, cx);
            self.restored.push(entry);
        } else {
            self.removed.push(entry);
        }
    }

    /// 元に戻した記録を、もう一度削除する。
    pub(super) fn redo(&mut self, cx: &mut Context<Self>) {
        let Some(entry) = self.restored.pop() else {
            return;
        };
        let mut removed = None;
        let remove =
            |history: &mut History| removed = history.remove(&entry.reading, &entry.surface);
        if self.change(remove, cx) {
            let text = format!("「{}」の削除をやり直した。", entry.surface);
            // 入力メソッドが先に削除した場合は、元に戻す記録がない。
            let kind = if removed.is_some() {
                Kind::Removal
            } else {
                Kind::Info
            };
            self.removed.extend(removed);
            self.report(kind, text, cx);
        } else {
            self.restored.push(entry);
        }
    }

    fn confirm_removing_all(window: &mut Window, cx: &mut Context<Self>) {
        let answer = window.prompt(
            PromptLevel::Warning,
            "すべての学習履歴を削除する",
            Some("削除した履歴は、元に戻せない。"),
            // macOS は、先頭のボタンを Return キーで選ぶ。取り消せない操作を先頭に置かない。
            &[
                PromptButton::cancel("キャンセル"),
                PromptButton::ok(REMOVE_ALL),
            ],
            cx,
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.await == Ok(1) {
                // ウィンドウを閉じた後の操作は、結果を使わない。
                drop(this.update_in(cx, |this, window, cx| {
                    this.remove_all(cx);
                    // 押したボタンは、画面から消える。
                    this.list.focus_handle.focus(window, cx);
                }));
            }
        })
        .detach();
    }

    /// すべての記録を削除する。1 件ずつ削除した記録も、元に戻せなくする。
    fn remove_all(&mut self, cx: &mut Context<Self>) {
        if self.change(|history| *history = History::default(), cx) {
            self.removed.clear();
            self.restored.clear();
            self.report(Kind::Info, "すべての学習履歴を削除した。".to_owned(), cx);
        }
    }

    fn on_list_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match self.list.handle_key(event, self.visible.len()) {
            Some(Command::Remove(index)) => self.remove(index, window, cx),
            Some(Command::Open(_)) | None => cx.notify(),
        }
    }

    fn row(&self, index: usize, window: &Window, cx: &Context<Self>) -> AnyElement {
        let Some(entry) = self.visible.get(index) else {
            return gpui::Empty.into_any_element();
        };
        let row = Row {
            index,
            count: self.visible.len(),
            leading: entry.reading.clone().into(),
            text: entry.surface.clone().into(),
            note: format!("{} 回", entry.count).into(),
        };
        let buttons = |tint| {
            vec![
                Button::icon_only(
                    ("remove", index),
                    format!("「{}」を削除", entry.surface),
                    Icon::Trash,
                )
                .in_list(tint)
                .on_click(
                    cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        // 2 回目のクリックは、繰り上がった次の行に届く。
                        if event.click_count() < 2 {
                            this.remove(index, window, cx);
                        }
                    }),
                )
                .into_any_element(),
            ]
        };
        row.render(&self.list, window, cx.theme(), buttons)
            .font_features(tabular_digits())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.list.select(Some(index));
                    cx.notify();
                }),
            )
            .into_any_element()
    }
}

impl Render for HistoryList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let this = cx.weak_entity();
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
            .children(self.notice.as_ref().map(|notice| {
                notice.render(theme, move |window, cx| {
                    // ウィンドウを閉じた後の操作は、結果を使わない。
                    drop(this.update(cx, |this, cx| {
                        this.undo(cx);
                        // 押したボタンは、画面から消える。
                        this.list.focus_handle.focus(window, cx);
                    }));
                })
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .child(div().w(px(200.)).child(self.search.clone()))
                    .when(!self.is_history_empty, |this| {
                        this.child(
                            Button::new("remove-all", "すべて削除…")
                                .destructive()
                                .on_click(cx.listener(|_, _, window, cx| {
                                    Self::confirm_removing_all(window, cx);
                                })),
                        )
                    }),
            )
            .child(
                self.list
                    .frame("学習した変換", theme)
                    .on_key_down(cx.listener(Self::on_list_key))
                    .map(|this| {
                        if self.visible.is_empty() {
                            this.child(empty_message(empty_text, theme))
                        } else {
                            this.child(
                                uniform_list(
                                    "history",
                                    self.visible.len(),
                                    cx.processor(|this, range: Range<usize>, window, cx| {
                                        range
                                            .map(|index| this.row(index, window, cx))
                                            .collect::<Vec<_>>()
                                    }),
                                )
                                .track_scroll(&self.list.scroll)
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
    use crate::theme::Theme;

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
        let (list, cx) = {
            let storage = storage.clone();
            cx.add_window_view(|_, cx| HistoryList::new(storage, cx))
        };
        let surfaces = |list: &HistoryList| -> Vec<String> {
            list.visible
                .iter()
                .map(|entry| entry.surface.clone())
                .collect()
        };
        list.read_with(cx, |list, _| assert_eq!(surfaces(list), ["藍", "愛"]));

        list.update_in(cx, |list, window, cx| {
            list.list.focus_handle.focus(window, cx);
        });
        cx.simulate_keystrokes("down backspace");
        list.read_with(cx, |list, _| assert_eq!(surfaces(list), ["愛"]));
        assert_eq!(storage.history().unwrap().len(), 1);

        list.update(cx, HistoryList::undo);
        list.read_with(cx, |list, _| assert_eq!(surfaces(list), ["藍", "愛"]));
        list.update(cx, HistoryList::redo);
        list.read_with(cx, |list, _| assert_eq!(surfaces(list), ["愛"]));

        // すべてを削除した後は、1 件ずつ削除した記録も残さない。
        list.update(cx, |list, cx| {
            list.remove_all(cx);
            assert!(!list.can_undo());
            assert!(!list.can_redo());
        });
        assert!(storage.history().unwrap().is_empty());
    }
}
