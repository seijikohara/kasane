//! 学習履歴の一覧。

use std::{collections::HashSet, ops::Range};

use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, KeyDownEvent, MouseButton, Render, Window,
    component::{
        WindowExt as _,
        button::{ButtonVariant, ButtonVariants as _},
    },
    div,
    prelude::*,
    px, uniform_list,
};
use kasane_engine::history::{History, HistoryEntry};

use super::notice::{Kind, Notice, STORAGE, failure, footer};
use crate::{
    assets::IconName,
    storage::Storage,
    theme::{self, tabular_digits},
    ui::{
        components::{button, empty_message, once},
        list::{Command, ListState, Row, row_button},
        text_field::{TextChanged, TextField},
    },
};

/// すべての記録の削除を実行するボタンの名前。
const REMOVE_ALL: &str = "すべて削除";

/// 取り消せる削除。
#[derive(Debug)]
struct Removal {
    /// 削除した内容。「〜の削除を取り消した。」のように使う。
    target: String,
    entries: Vec<HistoryEntry>,
}

/// 学習した変換の一覧。
pub(super) struct HistoryList {
    storage: Storage,
    /// 表示する変換。最近使った順に並べる。
    visible: Vec<HistoryEntry>,
    is_history_empty: bool,
    search: Entity<TextField>,
    notice: Option<Notice>,
    list: ListState,
    /// 実行した削除。最後の削除から順に、元に戻す。
    removed: Vec<Removal>,
    /// 元に戻した削除。最後の削除から順に、もう一度実行する。
    restored: Vec<Removal>,
}

impl HistoryList {
    pub(super) fn new(storage: Storage, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextField::for_search(window, cx));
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
        self.search
            .update(cx, |input, cx| input.start_editing(window, cx));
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
            Err(error) => self.report(
                Kind::Error,
                failure("学習履歴を読み取れない", STORAGE, &error),
                cx,
            ),
        }
    }

    fn show(&mut self, history: &History, cx: &mut Context<Self>) {
        self.is_history_empty = history.is_empty();
        let query = self.search.read(cx).text(cx);
        let query = query.as_str();
        self.visible = history
            .iter()
            .filter(|entry| entry.reading().contains(query) || entry.surface().contains(query))
            .cloned()
            .collect();
        self.visible
            .sort_by_key(|entry| std::cmp::Reverse(entry.last_used()));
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
                self.report(
                    Kind::Error,
                    failure("学習履歴を保存できない", STORAGE, &error),
                    cx,
                );
                false
            }
        }
    }

    fn remove(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.visible.get(index).cloned() else {
            return;
        };
        let surface = entry.surface();
        let mut removed = None;
        if !self.change(
            |history| removed = history.remove(entry.reading(), surface),
            cx,
        ) {
            return;
        }
        if let Some(entry) = removed {
            self.removed.push(Removal {
                target: format!("「{surface}」"),
                entries: vec![entry],
            });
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
        let Some(removal) = self.removed.pop() else {
            return;
        };
        let restore = |history: &mut History| {
            for entry in &removal.entries {
                history.restore(entry.clone());
            }
        };
        if self.change(restore, cx) {
            // 戻した記録のうち、最初の行を選択して表示する。
            let restored: HashSet<_> = removal.entries.iter().map(identity).collect();
            let row = self
                .visible
                .iter()
                .position(|entry| restored.contains(&identity(entry)));
            if row.is_some() {
                self.list.select(row);
            }
            let text = format!("{}の削除を取り消した。", removal.target);
            self.report(Kind::Info, text, cx);
            self.restored.push(removal);
        } else {
            self.removed.push(removal);
        }
    }

    /// 元に戻した記録を、もう一度削除する。
    pub(super) fn redo(&mut self, cx: &mut Context<Self>) {
        let Some(removal) = self.restored.pop() else {
            return;
        };
        let mut entries = Vec::new();
        let remove = |history: &mut History| {
            entries.extend(
                removal
                    .entries
                    .iter()
                    .filter_map(|entry| history.remove(entry.reading(), entry.surface())),
            );
        };
        if self.change(remove, cx) {
            let text = format!("{}の削除をやり直した。", removal.target);
            // 入力メソッドが先に削除した場合は、元に戻す記録がない。
            if entries.is_empty() {
                self.report(Kind::Info, text, cx);
            } else {
                self.removed.push(Removal { entries, ..removal });
                self.report(Kind::Removal, text, cx);
            }
        } else {
            self.restored.push(removal);
        }
    }

    fn confirm_removing_all(window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let this = this.clone();
            alert
                .title("すべての学習履歴を削除するか?")
                .description("設定画面を閉じるまでは、元に戻せる。")
                .confirm()
                .ok_text(REMOVE_ALL)
                // 最初の操作の対象は、キャンセルになる。Return キーで削除しない。
                .ok_variant(ButtonVariant::Danger)
                .cancel_text("キャンセル")
                .on_ok(move |_, window, cx| {
                    // ウィンドウを閉じた後の操作は、結果を使わない。
                    drop(this.update(cx, |this, cx| {
                        this.remove_all(cx);
                        // 確認を開いたボタンは、画面から消える。
                        let list = this.list.focus_handle.clone();
                        window.defer(cx, move |window, cx| list.focus(window, cx));
                    }));
                    true
                })
        });
    }

    /// すべての記録を削除する。
    fn remove_all(&mut self, cx: &mut Context<Self>) {
        let mut entries = Vec::new();
        let remove = |history: &mut History| {
            entries.extend(history.iter().cloned());
            *history = History::default();
        };
        if self.change(remove, cx) {
            self.removed.push(Removal {
                target: "すべての学習履歴".to_owned(),
                entries,
            });
            self.restored.clear();
            let text = "すべての学習履歴を削除した。".to_owned();
            self.report(Kind::Removal, text, cx);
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
            return gpui_kit::Empty.into_any_element();
        };
        let row = Row {
            index,
            count: self.visible.len(),
            leading: entry.reading().to_owned().into(),
            text: entry.surface().to_owned().into(),
            note: format!("{} 回", entry.count()).into(),
        };
        let buttons = |tint| {
            vec![row_button(
                ("remove", index),
                IconName::Trash,
                format!("「{}」を削除", entry.surface()),
                tint,
                cx.listener(move |this, _, window, cx| this.remove(index, window, cx)),
            )]
        };
        row.render(&self.list, window, &theme::for_window(window, cx), buttons)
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

/// 記録を区別する、読みと表記を返す。
fn identity(entry: &HistoryEntry) -> (&str, &str) {
    (entry.reading(), entry.surface())
}

impl Render for HistoryList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &*theme::for_window(window, cx);
        let this = cx.weak_entity();
        let (empty_icon, empty_text) = if self.is_history_empty {
            (IconName::RotateCcwClock, "学習した変換はない。")
        } else {
            (IconName::Search, "一致する変換はない。")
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
                    .justify_between()
                    .child(div().w(px(200.)).child(self.search.clone()))
                    .when(!self.is_history_empty, |this| {
                        this.child(button("remove-all", "すべて削除…").danger().on_click(once(
                            cx.listener(|_, _, window, cx| Self::confirm_removing_all(window, cx)),
                        )))
                    }),
            )
            .child(
                self.list
                    .frame("学習した変換", theme)
                    .on_key_down(cx.listener(Self::on_list_key))
                    .map(|this| {
                        if self.visible.is_empty() {
                            this.child(empty_message(empty_icon, empty_text))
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
            .child(footer(
                self.notice.as_ref(),
                self.visible.len(),
                theme,
                cx,
                move |window, cx| {
                    // ウィンドウを閉じた後の操作は、結果を使わない。
                    drop(this.update(cx, |this, cx| {
                        this.undo(cx);
                        // 押したボタンは、画面から消える。
                        this.list.focus_handle.focus(window, cx);
                    }));
                },
            ))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{MouseDownEvent, MouseUpEvent, TestAppContext, VisualTestContext, point};

    use super::*;
    use crate::theme::Theme;

    fn open<'a>(
        surfaces: &[&str],
        cx: &'a mut TestAppContext,
    ) -> (
        tempfile::TempDir,
        Storage,
        Entity<HistoryList>,
        &'a mut VisualTestContext,
    ) {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::new(directory.path().to_owned());
        let line = |(last_used, surface): (usize, &&str)| {
            serde_json::json!({
                "reading": "あい",
                "surface": surface,
                "count": 1,
                "last_used": last_used,
                "is_selected": true,
                "is_phrase": false,
            })
            .to_string()
        };
        let lines: Vec<String> = surfaces.iter().enumerate().map(line).collect();
        storage
            .change_history(|history| *history = History::from_json_lines(&lines.join("\n")))
            .unwrap();

        cx.update(|cx| super::super::init(Theme::dark(), cx));
        let (list, cx) = {
            let storage = storage.clone();
            super::super::open_view(cx, |window, cx| HistoryList::new(storage, window, cx))
        };
        (directory, storage, list, cx)
    }

    fn surfaces(list: &HistoryList) -> Vec<&str> {
        list.visible.iter().map(HistoryEntry::surface).collect()
    }

    #[gpui_kit::test]
    fn clicking_twice_removes_only_one_row(cx: &mut TestAppContext) {
        let (_directory, _storage, list, cx) = open(&["赤", "青", "黄", "緑"], cx);
        cx.run_until_parked();
        let bounds = |cx: &mut VisualTestContext| {
            list.read_with(cx, |list, _| {
                list.list.scroll.0.borrow().base_handle.bounds()
            })
        };
        let before = bounds(cx);
        // 最初の行のごみ箱を押す。
        let position = before.top_right() + point(px(-20.), px(17.));
        let click = |click_count, cx: &mut VisualTestContext| {
            cx.simulate_event(MouseDownEvent {
                position,
                click_count,
                ..MouseDownEvent::default()
            });
            cx.simulate_event(MouseUpEvent {
                position,
                click_count,
                ..MouseUpEvent::default()
            });
        };
        click(1, cx);
        list.read_with(cx, |list, _| assert_eq!(surfaces(list), ["黄", "青", "赤"]));
        // 結果の表示は、一覧を動かさない。
        assert_eq!(bounds(cx), before);
        click(2, cx);
        list.read_with(cx, |list, _| assert_eq!(surfaces(list), ["黄", "青", "赤"]));
        click(1, cx);
        list.read_with(cx, |list, _| assert_eq!(surfaces(list), ["青", "赤"]));
        assert!(!cx.has_pending_prompt());
    }

    #[gpui_kit::test]
    fn removes_learned_conversions(cx: &mut TestAppContext) {
        let (_directory, storage, list, cx) = open(&["愛", "藍"], cx);
        list.read_with(cx, |list, _| assert_eq!(surfaces(list), ["藍", "愛"]));

        list.update_in(cx, |list, window, cx| {
            list.list.focus_handle.focus(window, cx);
        });
        cx.simulate_keystrokes("down backspace");
        list.read_with(cx, |list, _| assert_eq!(surfaces(list), ["愛"]));
        assert_eq!(storage.history().unwrap().len(), 1);

        list.update(cx, |list, cx| {
            list.list.select(None);
            list.undo(cx);
        });
        list.read_with(cx, |list, _| {
            assert_eq!(surfaces(list), ["藍", "愛"]);
            assert_eq!(list.list.selected(), Some(0), "戻した記録を選択する");
        });
        list.update(cx, HistoryList::redo);
        list.read_with(cx, |list, _| assert_eq!(surfaces(list), ["愛"]));

        // すべての削除も、1 件の削除と同じ順に元に戻せる。
        list.update(cx, HistoryList::remove_all);
        assert!(storage.history().unwrap().is_empty());
        list.update(cx, HistoryList::undo);
        list.read_with(cx, |list, _| assert_eq!(surfaces(list), ["愛"]));
        list.update(cx, HistoryList::undo);
        list.read_with(cx, |list, _| assert_eq!(surfaces(list), ["藍", "愛"]));
        list.update(cx, HistoryList::redo);
        list.update(cx, HistoryList::redo);
        assert!(storage.history().unwrap().is_empty());
    }
}
