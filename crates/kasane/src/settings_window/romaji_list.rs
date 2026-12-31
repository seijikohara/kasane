//! ローマ字の追加の割り当ての編集。

use std::{iter, ops::Range, path::Path};

use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, Focusable as _, KeyDownEvent, MouseButton,
    Render, Window,
    component::{Icon, button::ButtonVariants as _},
    div,
    prelude::*,
    px, uniform_list,
};
use kasane_engine::romaji::{CustomRule, CustomRules, Import, RuleError, UnusableLine};

use super::{
    actions::Cancel,
    import::{choose_file, read_text},
    notice::{Kind, Notice, STORAGE, failure, footer},
};
use crate::{
    assets::IconName,
    storage::Storage,
    theme::{self, Theme},
    ui::{
        components::{button, caption, card, empty_message, once},
        list::{Command, ListState, Row, row_button},
        text_input::{Redo, TextChanged, TextInput, TextSubmitted, Undo},
    },
};

/// 理由を表示する、読み込めない行の数の上限。一覧の表示を残せる数である。
const MAX_LISTED_ERRORS: usize = 4;

/// 取り消せる変更。
#[derive(Debug)]
struct Step {
    /// 変更の説明。「〜を取り消した。」に続く。
    description: String,
    before: CustomRules,
    after: CustomRules,
}

/// 一覧の行の内容。
#[derive(Clone, Debug)]
enum Item {
    /// 追加した割り当て。
    Rule(CustomRule),
    /// 保存したファイルの、使えない行。
    Unusable(UnusableLine),
}

impl Item {
    fn spelling(&self) -> String {
        match self {
            Self::Rule(rule) => rule.spelling().to_owned(),
            Self::Unusable(line) => line.spelling(),
        }
    }
}

/// 追加した割り当ての一覧と、登録の入力欄。
pub(super) struct RomajiList {
    storage: Storage,
    rules: CustomRules,
    spelling: Entity<TextInput>,
    kana: Entity<TextInput>,
    /// 編集している割り当ての、編集の前の綴り。
    editing: Option<String>,
    /// 入力欄の内容の誤り。
    form_error: Option<Notice>,
    notice: Option<Notice>,
    list: ListState,
    undo: Vec<Step>,
    redo: Vec<Step>,
}

impl RomajiList {
    pub(super) fn new(storage: Storage, window: &Window, cx: &mut Context<Self>) -> Self {
        let [spelling, kana] = [("綴り", "例: la"), ("かな", "例: ら")].map(|(label, example)| {
            let input = cx.new(|cx| TextInput::new(label, example, cx));
            cx.subscribe_in(&input, window, |this, _, _: &TextSubmitted, window, cx| {
                this.register(window, cx);
            })
            .detach();
            cx.subscribe(&input, |this, _, _: &TextChanged, cx| {
                // 入力を直し始めたら、エラーを消す。
                this.clear_form_error(cx);
            })
            .detach();
            input
        });
        let mut this = Self {
            rules: CustomRules::default(),
            storage,
            spelling,
            kana,
            editing: None,
            form_error: None,
            notice: None,
            list: ListState::new(cx),
            undo: Vec::new(),
            redo: Vec::new(),
        };
        match this.storage.romaji_rules() {
            Ok(rules) => this.rules = rules,
            Err(error) => this.report(
                Kind::Error,
                failure("ローマ字の割り当てを読み取れない", STORAGE, &error),
                cx,
            ),
        }
        this
    }

    fn report(&mut self, kind: Kind, text: String, cx: &mut Context<Self>) {
        self.notice = Some(Notice::new(kind, text));
        cx.notify();
    }

    fn clear_form_error(&mut self, cx: &mut Context<Self>) {
        if self.form_error.take().is_none() {
            return;
        }
        for input in [&self.spelling, &self.kana] {
            input.update(cx, |input, cx| input.set_invalid(false, cx));
        }
        cx.notify();
    }

    /// 誤りのある入力欄に移り、理由を入力欄の下に表示する。
    fn report_form_error(
        &mut self,
        error: &RuleError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_form_error(cx);
        let input = match error {
            RuleError::MissingKana | RuleError::UnusableKana(_) | RuleError::LongKana => &self.kana,
            _ => &self.spelling,
        };
        input.update(cx, |input, cx| {
            input.set_invalid(true, cx);
            input.focus_handle(cx).focus(window, cx);
        });
        self.form_error = Some(Notice::new(Kind::Error, format!("{error}。")));
        cx.notify();
    }

    /// 割り当てを変更して保存し、変更の前の一覧を返す。保存できない場合は、エラーを表示する。
    /// `change` が、変更しなかったことを表す `false` を返した場合は、ファイルを書き込まない。
    fn save(
        &mut self,
        change: impl FnOnce(&mut CustomRules) -> bool,
        cx: &mut Context<Self>,
    ) -> Option<CustomRules> {
        let mut before = CustomRules::default();
        let result = self.storage.change_romaji_rules(|rules| {
            before.clone_from(rules);
            change(rules)
        });
        match result {
            Ok(changed) => {
                self.rules = changed.value;
                self.notice = None;
                self.list.limit(self.count());
                cx.notify();
                Some(before)
            }
            Err(error) => {
                self.report(
                    Kind::Error,
                    failure("ローマ字の割り当てを保存できない", STORAGE, &error),
                    cx,
                );
                None
            }
        }
    }

    /// 取り消せる変更として記録する。
    fn record(&mut self, description: String, before: CustomRules) {
        self.undo.push(Step {
            description,
            before,
            after: self.rules.clone(),
        });
        self.redo.clear();
    }

    pub(super) const fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(super) const fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// 直前の変更を取り消す。
    pub(super) fn undo(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(step) = self.undo.pop() else {
            return;
        };
        let restore = |rules: &mut CustomRules| {
            rules.clone_from(&step.before);
            true
        };
        if self.save(restore, cx).is_none() {
            self.undo.push(step);
            return;
        }
        self.finish_editing(window, cx);
        self.report(
            Kind::Info,
            format!("{}を取り消した。", step.description),
            cx,
        );
        self.redo.push(step);
    }

    /// 取り消した変更をやり直す。
    pub(super) fn redo(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(step) = self.redo.pop() else {
            return;
        };
        let restore = |rules: &mut CustomRules| {
            rules.clone_from(&step.after);
            true
        };
        if self.save(restore, cx).is_none() {
            self.redo.push(step);
            return;
        }
        self.finish_editing(window, cx);
        self.report(
            Kind::Info,
            format!("{}をやり直した。", step.description),
            cx,
        );
        self.undo.push(step);
    }

    /// 入力欄の内容を登録する。編集している割り当てがある場合は、割り当てを更新する。
    fn register(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rule = CustomRule::new(self.spelling.read(cx).text(), self.kana.read(cx).text());
        let rule = match rule {
            Ok(rule) => rule,
            Err(error) => return self.report_form_error(&error, window, cx),
        };
        let spelling = rule.spelling().to_owned();
        let editing = self.editing.clone();
        let operation = if editing.is_some() {
            "更新"
        } else {
            "登録"
        };
        let mut result = Ok(());
        let change = |rules: &mut CustomRules| {
            result = match editing {
                Some(original) => rules.replace(&original, rule),
                None => rules.add(rule),
            };
            result.is_ok()
        };
        let Some(before) = self.save(change, cx) else {
            return;
        };
        if let Err(error) = result {
            return self.report_form_error(&error, window, cx);
        }
        self.record(format!("「{spelling}」の{operation}"), before);
        self.report(Kind::Info, format!("「{spelling}」を{operation}した。"), cx);
        self.finish_editing(window, cx);
        self.spelling.focus_handle(cx).focus(window, cx);
    }

    /// 割り当てを入力欄に読み込む。
    fn edit(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        // 使えない行は、入力欄の決まりに合わない内容を持つことがあるため、編集の対象にしない。
        let Some(Item::Rule(rule)) = self.item(index) else {
            return;
        };
        self.list.select(Some(index));
        self.notice = None;
        self.fill(rule.spelling(), rule.kana(), window, cx);
        self.editing = Some(rule.spelling().to_owned());
        self.spelling.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// 編集をやめ、一覧に戻る。
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_editing(window, cx);
        self.list.focus_handle.focus(window, cx);
    }

    fn finish_editing(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.editing = None;
        self.fill("", "", window, cx);
        cx.notify();
    }

    fn fill(&mut self, spelling: &str, kana: &str, window: &Window, cx: &mut Context<Self>) {
        for (input, text) in [(&self.spelling, spelling), (&self.kana, kana)] {
            input.update(cx, |input, cx| input.set_text(text, window, cx));
        }
        self.clear_form_error(cx);
    }

    /// 一覧の行の内容を返す。使えない行を先頭に置き、続けて、新しい割り当てを先に並べる。
    fn item(&self, index: usize) -> Option<Item> {
        let unusable = self.rules.unusable();
        if let Some(line) = unusable.get(index) {
            return Some(Item::Unusable(line.clone()));
        }
        let mut rules = self.rules.rules().iter().rev();
        Some(Item::Rule(rules.nth(index - unusable.len())?.clone()))
    }

    /// 一覧の行の数を返す。
    fn count(&self) -> usize {
        self.rules.unusable().len() + self.rules.rules().len()
    }

    fn remove(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = self.item(index) else {
            return;
        };
        let spelling = item.spelling();
        let remove = |rules: &mut CustomRules| {
            match &item {
                Item::Rule(rule) => rules.remove(rule.spelling()),
                Item::Unusable(line) => rules.remove_unusable(line.text()),
            }
            true
        };
        let Some(before) = self.save(remove, cx) else {
            return;
        };
        self.record(format!("「{spelling}」の削除"), before);
        self.report(Kind::Removal, format!("「{spelling}」を削除した。"), cx);
        if matches!(item, Item::Rule(_)) && self.editing.as_ref() == Some(&spelling) {
            self.finish_editing(window, cx);
        }
        let count = self.count();
        self.list
            .select(index.checked_sub(usize::from(index >= count)));
        self.list.focus_handle.focus(window, cx);
    }

    fn import_file(&mut self, file: &Path, cx: &mut Context<Self>) {
        let text = match read_text(file) {
            Ok(text) => text,
            Err(text) => return self.report(Kind::Error, text, cx),
        };
        let mut import = Import::default();
        let add = |rules: &mut CustomRules| {
            import = rules.import(&text);
            import.added > 0
        };
        let Some(before) = self.save(add, cx) else {
            return;
        };
        if import.added > 0 {
            self.record(format!("{} 件の割り当ての登録", import.added), before);
        }
        let kind = if import.errors.is_empty() {
            Kind::Info
        } else {
            Kind::Error
        };
        self.report(kind, describe(&import), cx);
    }

    fn on_list_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match self.list.handle_key(event, self.count()) {
            Some(Command::Open(index)) => self.edit(index, window, cx),
            Some(Command::Remove(index)) => self.remove(index, window, cx),
            None => cx.notify(),
        }
    }

    fn form(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let is_editing = self.editing.is_some();
        let has_steps = [&self.spelling, &self.kana]
            .iter()
            .any(|input| input.read(cx).has_steps());
        let register = if is_editing {
            button("register", "更新")
        } else {
            button("register", "登録").icon(Icon::new(IconName::Plus))
        };
        let field = |label: &'static str, input: &Entity<TextInput>| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(caption(cx).child(label))
                .child(input.clone())
        };
        div()
            .flex_none()
            // 一方の入力欄に変更がある間は、もう一方の入力欄の取り消しを、一覧の取り消しに
            // しない。
            .when(has_steps, |this| {
                this.on_action(|_: &Undo, _, _| {})
                    .on_action(|_: &Redo, _, _| {})
            })
            .child(
                card(px(12.), cx)
                    .child(
                        div()
                            .flex()
                            .items_end()
                            .gap_2()
                            .child(field("綴り", &self.spelling))
                            .child(field("かな", &self.kana))
                            .when(is_editing, |this| {
                                this.child(button("cancel", "キャンセル").outline().on_click(once(
                                    cx.listener(|this, _, window, cx| this.cancel(window, cx)),
                                )))
                            })
                            .child(register.primary().on_click(once(
                                cx.listener(|this, _, window, cx| this.register(window, cx)),
                            ))),
                    )
                    .children(self.form_error.as_ref().map(|error| error.text(theme))),
            )
    }

    fn row(&self, index: usize, window: &Window, cx: &Context<Self>) -> AnyElement {
        let Some(item) = self.item(index) else {
            return gpui_kit::Empty.into_any_element();
        };
        let spelling = item.spelling();
        let (text, note) = match &item {
            Item::Rule(rule) => (
                rule.kana().to_owned(),
                rule.default_kana()
                    .map_or_else(|| "既定: なし".to_owned(), |kana| format!("既定: {kana}")),
            ),
            Item::Unusable(line) => (describe_unusable(line), "使えない".to_owned()),
        };
        let row = Row {
            index,
            count: self.count(),
            leading: spelling.clone().into(),
            text: text.into(),
            note: note.into(),
        };
        let buttons = |tint| {
            let edit = matches!(item, Item::Rule(_)).then(|| {
                row_button(
                    ("edit", index),
                    IconName::Pencil,
                    format!("「{spelling}」を編集"),
                    tint,
                    cx.listener(move |this, _, window, cx| this.edit(index, window, cx)),
                )
            });
            let remove = row_button(
                ("remove", index),
                IconName::Trash,
                format!("「{spelling}」を削除"),
                tint,
                cx.listener(move |this, _, window, cx| this.remove(index, window, cx)),
            );
            edit.into_iter().chain([remove]).collect()
        };
        row.render(&self.list, window, &theme::for_window(window, cx), buttons)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.list.select(Some(index));
                    cx.notify();
                }),
            )
            .on_click(
                cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                    if event.click_count() == 2 {
                        this.edit(index, window, cx);
                    }
                }),
            )
            .into_any_element()
    }
}

impl Render for RomajiList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &*theme::for_window(window, cx);
        let this = cx.weak_entity();
        let count = self.count();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_3()
            .when(self.editing.is_some(), |this| {
                this.on_action(cx.listener(|this, _: &Cancel, window, cx| this.cancel(window, cx)))
            })
            .child(self.form(theme, cx))
            .child(div().flex().flex_none().justify_end().child(
                button("import", "読み込む…").outline().on_click(once(
                    cx.listener(|_, _, _, cx| choose_file(cx, Self::import_file)),
                )),
            ))
            .child(
                self.list
                    .frame("追加した割り当て", theme)
                    .on_key_down(cx.listener(Self::on_list_key))
                    .map(|this| {
                        if count == 0 {
                            this.child(empty_message(
                                IconName::ArrowLeftRight,
                                "追加した割り当てはない。",
                            ))
                        } else {
                            this.child(
                                uniform_list(
                                    "rules",
                                    count,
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
                count,
                theme,
                cx,
                move |window, cx| {
                    // ウィンドウを閉じた後の操作は、結果を使わない。
                    drop(this.update(cx, |this, cx| {
                        this.undo(window, cx);
                        // 押したボタンは、画面から消える。
                        this.list.focus_handle.focus(window, cx);
                    }));
                },
            ))
    }
}

/// 使えない行のかなと、使えない理由を返す。
fn describe_unusable(line: &UnusableLine) -> String {
    let (kana, error) = (line.kana(), line.error());
    if kana.is_empty() {
        error.to_string()
    } else {
        format!("{kana}({error})")
    }
}

/// 読み込みの結果を、読み込めない行の理由を含む文で説明する。
fn describe(import: &Import) -> String {
    let failed = import.errors.len();
    let sentences = [
        (true, format!("{} 件の割り当てを登録した。", import.added)),
        (
            import.defaults > 0,
            format!("既定と同じ割り当てを {} 件除いた。", import.defaults),
        ),
        (
            import.registered > 0,
            format!("登録済みの割り当てを {} 件除いた。", import.registered),
        ),
        (failed > 0, format!("{failed} 行を登録できない。")),
    ];
    let summary: String = sentences
        .into_iter()
        .filter_map(|(is_shown, sentence)| is_shown.then_some(sentence))
        .collect();
    let errors = import.errors.iter().take(MAX_LISTED_ERRORS);
    let rest = failed.saturating_sub(MAX_LISTED_ERRORS);
    let rest =
        (rest > 0).then(|| format!("ほかに {rest} 行ある。表示した行を直し、もう一度読み込む。"));
    iter::once(summary)
        .chain(errors.map(|error| format!("{error}。")))
        .chain(rest)
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use std::fs;

    use gpui_kit::{TestAppContext, VisualTestContext};

    use super::*;

    fn open(
        cx: &mut TestAppContext,
    ) -> (
        tempfile::TempDir,
        Storage,
        Entity<RomajiList>,
        &mut VisualTestContext,
    ) {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::new(directory.path().to_owned());
        cx.update(|cx| super::super::init(Theme::dark(), cx));
        let (list, cx) = {
            let storage = storage.clone();
            super::super::open_view(cx, |window, cx| RomajiList::new(storage, window, cx))
        };
        (directory, storage, list, cx)
    }

    fn add(list: &Entity<RomajiList>, spelling: &str, kana: &str, cx: &mut VisualTestContext) {
        list.update_in(cx, |list, window, cx| {
            list.fill(spelling, kana, window, cx);
        });
        // 入力欄の変更の通知は、処理の後に届く。
        list.update_in(cx, RomajiList::register);
    }

    fn saved(storage: &Storage) -> String {
        storage.romaji_rules().unwrap().to_string()
    }

    fn form_error(list: &Entity<RomajiList>, cx: &VisualTestContext) -> String {
        list.read_with(cx, |list, _| {
            list.form_error
                .as_ref()
                .map_or_else(String::new, |error| format!("{error:?}"))
        })
    }

    #[gpui_kit::test]
    fn registers_edits_and_removes_rules(cx: &mut TestAppContext) {
        let (_directory, storage, list, cx) = open(cx);
        list.update_in(cx, |list, window, cx| {
            list.spelling.focus_handle(cx).focus(window, cx);
        });
        cx.simulate_input("la");
        list.update_in(cx, |list, window, cx| {
            list.kana.focus_handle(cx).focus(window, cx);
        });
        cx.simulate_input("ラ");
        cx.simulate_keystrokes("enter");
        assert_eq!(saved(&storage), "la\tら\n");
        add(&list, "li", "り", cx);

        // 新しい割り当てが先に並ぶため、2 行目は最初の割り当てである。
        list.update_in(cx, |list, window, cx| {
            list.edit(1, window, cx);
            list.kana
                .update(cx, |input, cx| input.set_text("らあ", window, cx));
            list.register(window, cx);
        });
        assert_eq!(saved(&storage), "la\tらあ\nli\tり\n");
        list.update_in(cx, |list, window, cx| list.remove(0, window, cx));
        assert_eq!(saved(&storage), "la\tらあ\n");

        for expected in ["la\tらあ\nli\tり\n", "la\tら\nli\tり\n", "la\tら\n", ""] {
            list.update_in(cx, |list, window, cx| list.undo(window, cx));
            assert_eq!(saved(&storage), expected);
        }
        list.update_in(cx, |list, window, cx| list.redo(window, cx));
        assert_eq!(saved(&storage), "la\tら\n");
        list.read_with(cx, |list, _| assert!(list.can_undo() && list.can_redo()));
    }

    #[gpui_kit::test]
    fn explains_a_conflict_in_the_form(cx: &mut TestAppContext) {
        let (_directory, storage, list, cx) = open(cx);
        for (spelling, kana, reason) in [
            ("kax", "かっ", "途中の「ka」が先に「か」になる"),
            ("ky", "きゅう", "の途中に一致する"),
            ("ka", "か", "既定の割り当てと同じ"),
            ("la", "羅", "かなに「羅」を使えない"),
        ] {
            add(&list, spelling, kana, cx);
            let error = form_error(&list, cx);
            assert!(error.contains(reason), "{spelling}: {error}");
        }
        assert_eq!(saved(&storage), "");
        // 誤りのある欄に移り、入力を直し始めると、エラーを消す。
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input("ら");
        assert_eq!(form_error(&list, cx), "");
        cx.simulate_keystrokes("enter");
        assert_eq!(saved(&storage), "la\tら\n");
        list.read_with(cx, |list, _| assert_eq!(list.undo.len(), 1));
    }

    #[gpui_kit::test]
    fn lists_the_unusable_lines_of_the_file(cx: &mut TestAppContext) {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("romaji_rules.tsv");
        let content = "# 注釈\nkax\tかっ\nla\tら\nx\n";
        fs::write(&file, content).unwrap();
        let storage = Storage::new(directory.path().to_owned());
        cx.update(|cx| super::super::init(Theme::dark(), cx));
        let (list, cx) = {
            let storage = storage.clone();
            super::super::open_view(cx, |window, cx| RomajiList::new(storage, window, cx))
        };
        list.read_with(cx, |list, _| {
            assert_eq!(list.count(), 3);
            let lines = list.rules.unusable().iter().map(describe_unusable);
            assert_eq!(
                lines.collect::<Vec<_>>(),
                [
                    "かっ(途中の「ka」が先に「か」になるため、入力できない)",
                    "綴りとかなを、タブで区切る必要がある",
                ]
            );
        });

        // 登録できない場合は、ファイルを書き込まない。
        add(&list, "kay", "かい", cx);
        assert_ne!(form_error(&list, cx), "");
        assert_eq!(fs::read_to_string(&file).unwrap(), content);

        add(&list, "li", "り", cx);
        assert_eq!(saved(&storage), "la\tら\nli\tり\nkax\tかっ\nx\n");
        list.update_in(cx, |list, window, cx| {
            // 使えない行は編集できない。
            list.edit(0, window, cx);
            assert_eq!(list.editing, None);
            list.remove(0, window, cx);
        });
        assert_eq!(saved(&storage), "la\tら\nli\tり\nx\n");
        list.update_in(cx, |list, window, cx| list.undo(window, cx));
        assert_eq!(saved(&storage), "la\tら\nli\tり\nkax\tかっ\nx\n");
        // 使えない行の後に、新しい割り当てを先に並べる。
        list.update_in(cx, |list, window, cx| list.remove(2, window, cx));
        assert_eq!(saved(&storage), "la\tら\nkax\tかっ\nx\n");
    }

    #[gpui_kit::test]
    fn explains_the_lines_that_cannot_be_imported(cx: &mut TestAppContext) {
        let (directory, storage, list, cx) = open(cx);
        add(&list, "li", "り", cx);
        let file = directory.path().join("romaji.tsv");
        fs::write(&file, "a\tあ\nli\tり\nla\tら\nkax\tかっ\nx\n").unwrap();
        list.update(cx, |list, cx| list.import_file(&file, cx));
        assert_eq!(saved(&storage), "li\tり\nla\tら\n");
        list.read_with(cx, |list, _| {
            let notice = list.notice.as_ref().unwrap();
            assert_eq!(notice.kind, Kind::Error);
            let text = format!("{notice:?}");
            for part in [
                "1 件の割り当てを登録した。",
                "既定と同じ割り当てを 1 件除いた。",
                "登録済みの割り当てを 1 件除いた。",
                "2 行を登録できない。",
                "4 行目「kax」: 途中の「ka」が先に「か」になるため、入力できない。",
                "5 行目「x」: 綴りとかなを、タブで区切る必要がある。",
            ] {
                assert!(text.contains(part), "{text}");
            }
            assert!(!text.contains("ほかに"), "{text}");
        });
        list.update_in(cx, |list, window, cx| list.undo(window, cx));
        assert_eq!(saved(&storage), "li\tり\n");

        fs::write(&file, "x\n".repeat(MAX_LISTED_ERRORS + 2)).unwrap();
        list.update(cx, |list, cx| list.import_file(&file, cx));
        list.read_with(cx, |list, _| {
            let text = format!("{:?}", list.notice);
            assert!(text.contains("ほかに 2 行ある。"), "{text}");
        });
    }
}
