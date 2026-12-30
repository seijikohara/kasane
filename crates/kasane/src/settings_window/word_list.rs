//! ユーザー辞書の編集。

use std::{collections::HashSet, fs, io, ops::Range, path::Path};

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, KeyDownEvent, MouseButton,
    PathPromptOptions, Render, Window, div, prelude::*, px, uniform_list,
};
use kasane_engine::user_dictionary::{Difference, UserDictionary, UserWord, WordClass, WordError};

use super::{
    actions::Cancel,
    notice::{Kind, Notice, STORAGE, failure, footer},
};
use crate::{
    assets::Icon,
    storage::Storage,
    theme::{self, Theme},
    ui::{
        components::{Button, Choice, caption, card, radio_group},
        list::{Command, ListState, Row, empty_message},
        text_input::{Redo, TextChanged, TextInput, TextSubmitted, Undo},
    },
};

/// 書き出すファイルの名前。
const EXPORT_NAME: &str = "Kasane ユーザー辞書.txt";

/// 利用者が選んだファイル。失敗の説明で使う。
const CHOSEN_FILE: &str = "選んだファイル";

/// UTF-16(リトルエンディアン)のファイルの先頭にある目印。
const UTF16_MARK: [u8; 2] = [0xFF, 0xFE];

/// 取り消せる変更。
#[derive(Debug)]
struct Step {
    /// 変更の説明。「〜を取り消した。」に続く。
    description: String,
    difference: Difference,
}

/// 編集している単語。
#[derive(Debug)]
struct Editing {
    /// 編集の前の内容。
    original: UserWord,
    /// 編集の前に選んでいた品詞。編集を終えた時に戻す。
    previous_class: WordClass,
}

/// 登録した単語の一覧と、登録の入力欄。
pub(super) struct WordList {
    storage: Storage,
    dictionary: UserDictionary,
    /// 表示する単語の、辞書の中での添字。
    visible: Vec<usize>,
    reading: Entity<TextInput>,
    surface: Entity<TextInput>,
    class: WordClass,
    editing: Option<Editing>,
    search: Entity<TextInput>,
    /// 入力欄の内容の誤り。
    form_error: Option<Notice>,
    notice: Option<Notice>,
    list: ListState,
    undo: Vec<Step>,
    redo: Vec<Step>,
}

impl WordList {
    pub(super) fn new(storage: Storage, window: &Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new("検索", "検索", cx).for_search());
        cx.subscribe(&search, |this, _, _: &TextChanged, cx| this.filter(cx))
            .detach();
        let [reading, surface] =
            [("読み", "例: かさね"), ("単語", "例: 襲")].map(|(label, example)| {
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
            dictionary: UserDictionary::default(),
            storage,
            visible: Vec::new(),
            reading,
            surface,
            class: WordClass::default(),
            editing: None,
            search,
            form_error: None,
            notice: None,
            list: ListState::new(cx),
            undo: Vec::new(),
            redo: Vec::new(),
        };
        match this.storage.user_dictionary() {
            Ok(dictionary) => this.dictionary = dictionary,
            Err(error) => this.report(
                Kind::Error,
                failure("ユーザー辞書を読み取れない", STORAGE, &error),
                cx,
            ),
        }
        this.filter(cx);
        this
    }

    fn report(&mut self, kind: Kind, text: String, cx: &mut Context<Self>) {
        self.notice = Some(Notice::new(kind, text));
        cx.notify();
    }

    /// 入力欄の誤りを、入力欄の下に表示する。
    fn report_form_error(&mut self, text: String, cx: &mut Context<Self>) {
        self.form_error = Some(Notice::new(Kind::Error, text));
        cx.notify();
    }

    fn clear_form_error(&mut self, cx: &mut Context<Self>) {
        if self.form_error.take().is_none() {
            return;
        }
        for input in [&self.reading, &self.surface] {
            input.update(cx, |input, cx| input.set_invalid(false, cx));
        }
        cx.notify();
    }

    /// 検索の入力欄を、キーボードの操作の対象にする。
    pub(super) fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search
            .update(cx, |input, cx| input.start_editing(window, cx));
    }

    /// 検索の語を含む単語を選ぶ。新しい単語を先に並べる。
    fn filter(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text();
        self.visible = self
            .dictionary
            .words()
            .iter()
            .enumerate()
            .filter(|(_, word)| word.reading().contains(query) || word.surface().contains(query))
            .map(|(index, _)| index)
            .rev()
            .collect();
        self.list.limit(self.visible.len());
        cx.notify();
    }

    /// 辞書を変更して保存し、変更の差を返す。保存できない場合は、エラーを表示する。
    fn save(
        &mut self,
        change: impl FnOnce(&mut UserDictionary),
        cx: &mut Context<Self>,
    ) -> Option<Difference> {
        let mut previous = UserDictionary::default();
        let result = self.storage.change_user_dictionary(|dictionary| {
            previous.clone_from(dictionary);
            change(dictionary);
        });
        match result {
            Ok(changed) => {
                self.dictionary = changed.value;
                self.notice = None;
                self.filter(cx);
                Some(Difference::between(&previous, &self.dictionary))
            }
            Err(error) => {
                self.report(
                    Kind::Error,
                    failure("ユーザー辞書を保存できない", STORAGE, &error),
                    cx,
                );
                None
            }
        }
    }

    /// 取り消せる変更として記録する。
    fn record(&mut self, description: String, difference: Difference) {
        self.undo.push(Step {
            description,
            difference,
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
        let revert = |dictionary: &mut UserDictionary| dictionary.revert(&step.difference);
        let Some(difference) = self.save(revert, cx) else {
            self.undo.push(step);
            return;
        };
        self.select_added_word(&difference);
        self.leave_missing_word(window, cx);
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
        let apply = |dictionary: &mut UserDictionary| dictionary.apply(&step.difference);
        let Some(difference) = self.save(apply, cx) else {
            self.redo.push(step);
            return;
        };
        self.select_added_word(&difference);
        self.leave_missing_word(window, cx);
        self.report(
            Kind::Info,
            format!("{}をやり直した。", step.description),
            cx,
        );
        self.undo.push(step);
    }

    /// 一覧に戻った単語のうち、最初の行を選択して表示する。
    fn select_added_word(&mut self, difference: &Difference) {
        let added: HashSet<usize> = difference.added_positions().collect();
        let row = self.visible.iter().position(|index| added.contains(index));
        if row.is_some() {
            self.list.select(row);
        }
    }

    /// 編集している単語が辞書にない場合に、編集を終える。
    fn leave_missing_word(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self
            .editing
            .as_ref()
            .is_some_and(|editing| !self.dictionary.words().contains(&editing.original))
        {
            self.finish_editing(window, cx);
        }
    }

    /// 入力欄の内容を登録する。編集している単語がある場合は、単語を更新する。
    fn register(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (reading, surface) = (self.reading.read(cx).text(), self.surface.read(cx).text());
        let original = self
            .editing
            .as_ref()
            .map(|editing| editing.original.clone());
        let comment = original.as_ref().map_or("", UserWord::comment);
        let word =
            UserWord::new(reading, surface, self.class).and_then(|word| word.with_comment(comment));
        let word = match word {
            Ok(word) => word,
            Err(error) => {
                self.clear_form_error(cx);
                let input = if error == WordError::MissingSurface {
                    &self.surface
                } else {
                    &self.reading
                };
                input.update(cx, |input, cx| {
                    input.set_invalid(true, cx);
                    input.focus_handle(cx).focus(window, cx);
                });
                self.report_form_error(format!("{error}。"), cx);
                return;
            }
        };
        let operation = if self.editing.is_some() {
            "更新"
        } else {
            "登録"
        };
        let surface = word.surface().to_owned();
        let mut is_unique = false;
        let change = |dictionary: &mut UserDictionary| {
            is_unique = match original {
                Some(original) => dictionary.replace(original.reading(), original.surface(), word),
                None => dictionary.add(word),
            };
        };
        let Some(difference) = self.save(change, cx) else {
            return;
        };
        if !is_unique {
            self.report_form_error("同じ読みと単語を登録済みである。".to_owned(), cx);
            return;
        }
        self.record(format!("「{surface}」の{operation}"), difference);
        self.report(Kind::Info, format!("「{surface}」を{operation}した。"), cx);
        self.finish_editing(window, cx);
        self.reading.focus_handle(cx).focus(window, cx);
    }

    /// 単語を入力欄に読み込む。
    fn edit(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(word) = self.word(index).cloned() else {
            return;
        };
        self.list.select(Some(index));
        self.notice = None;
        // 編集の途中で別の単語を選んでも、最初の編集の前に選んでいた品詞に戻す。
        let previous_class = self
            .editing
            .take()
            .map_or(self.class, |editing| editing.previous_class);
        self.class = word.class();
        self.fill(word.reading(), word.surface(), window, cx);
        self.editing = Some(Editing {
            original: word,
            previous_class,
        });
        let focus = self.reading.focus_handle(cx);
        focus.focus(window, cx);
        cx.notify();
    }

    /// 編集をやめ、一覧に戻る。
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_editing(window, cx);
        self.list.focus_handle.focus(window, cx);
    }

    fn finish_editing(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Some(editing) = self.editing.take() {
            self.class = editing.previous_class;
        }
        self.fill("", "", window, cx);
        cx.notify();
    }

    fn fill(&mut self, reading: &str, surface: &str, window: &Window, cx: &mut Context<Self>) {
        for (input, text) in [(&self.reading, reading), (&self.surface, surface)] {
            input.update(cx, |input, cx| input.set_text(text, window, cx));
        }
        self.clear_form_error(cx);
    }

    /// 一覧の行の単語を返す。
    fn word(&self, index: usize) -> Option<&UserWord> {
        self.dictionary.words().get(*self.visible.get(index)?)
    }

    fn remove(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(word) = self.word(index).cloned() else {
            return;
        };
        let remove =
            |dictionary: &mut UserDictionary| dictionary.remove(word.reading(), word.surface());
        let Some(difference) = self.save(remove, cx) else {
            return;
        };
        self.record(format!("「{}」の削除", word.surface()), difference);
        self.report(
            Kind::Removal,
            format!("「{}」を削除した。", word.surface()),
            cx,
        );
        self.leave_missing_word(window, cx);
        self.list
            .select(index.checked_sub(usize::from(index >= self.visible.len())));
        self.list.focus_handle.focus(window, cx);
    }

    fn import(cx: &Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("読み込む".into()),
        });
        cx.spawn(async move |this, cx| {
            // 選択の中止と、ウィンドウを閉じた後の結果は無視する。
            let Ok(Ok(Some(paths))) = paths.await else {
                return;
            };
            for file in paths {
                drop(this.update(cx, |this, cx| this.import_file(&file, cx)));
            }
        })
        .detach();
    }

    fn import_file(&mut self, file: &Path, cx: &mut Context<Self>) {
        let words = match read_dictionary(file) {
            Ok(words) => words,
            Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                let text = "文字コードを判別できない。ファイルを UTF-8 または UTF-16 で保存する。";
                self.report(Kind::Error, text.to_owned(), cx);
                return;
            }
            Err(error) => {
                self.report(
                    Kind::Error,
                    failure("ファイルを読み取れない", CHOSEN_FILE, &error),
                    cx,
                );
                return;
            }
        };
        let (mut added, mut registered, mut unusable) = (0, 0, 0);
        let add = |dictionary: &mut UserDictionary| {
            for word in words.words() {
                let word = UserWord::new(word.reading(), word.surface(), word.class())
                    .and_then(|typed| typed.with_comment(word.comment()));
                let count = match word.map(|word| dictionary.add(word)) {
                    Err(_) => &mut unusable,
                    Ok(true) => &mut added,
                    Ok(false) => &mut registered,
                };
                *count += 1;
            }
        };
        let Some(difference) = self.save(add, cx) else {
            return;
        };
        if added > 0 {
            self.record(format!("{added} 件の単語の登録"), difference);
        }
        let excluded = [
            (registered, "登録済みの単語"),
            (unusable, "読みを入力できない単語"),
        ]
        .into_iter()
        .filter(|&(count, _)| count > 0)
        .map(|(count, reason)| format!("{reason}を {count} 件除いた。"));
        let text = std::iter::once(format!("{added} 件の単語を登録した。"))
            .chain(excluded)
            .collect();
        self.report(Kind::Info, text, cx);
    }

    fn export(&self, cx: &Context<Self>) {
        let directory = std::env::home_dir().unwrap_or_default().join("Documents");
        let file = cx.prompt_for_new_path(&directory, Some(EXPORT_NAME));
        let text = self.dictionary.to_string();
        let count = self.dictionary.words().len();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(file))) = file.await else {
                return;
            };
            let (kind, text) = match fs::write(file, text) {
                Ok(()) => (Kind::Info, format!("{count} 件の単語を書き出した。")),
                Err(error) => (
                    Kind::Error,
                    failure("ファイルに書き込めない", CHOSEN_FILE, &error),
                ),
            };
            drop(this.update(cx, |this, cx| this.report(kind, text, cx)));
        })
        .detach();
    }

    fn on_list_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match self.list.handle_key(event, self.visible.len()) {
            Some(Command::Open(index)) => self.edit(index, window, cx),
            Some(Command::Remove(index)) => self.remove(index, window, cx),
            None => cx.notify(),
        }
    }

    fn form(&self, theme: &Theme, cx: &Context<Self>) -> impl IntoElement + use<> {
        let this = cx.weak_entity();
        let is_editing = self.editing.is_some();
        let has_steps = [&self.reading, &self.surface]
            .iter()
            .any(|input| input.read(cx).has_steps());
        let register = if is_editing {
            Button::new("register", "更新")
        } else {
            Button::new("register", "登録").icon(Icon::Plus)
        };
        let field = |label: &'static str, input: &Entity<TextInput>| {
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(caption(theme).child(label))
                .child(input.clone())
        };
        card(theme)
            .flex_none()
            .gap_3()
            .p_4()
            // 一方の入力欄に変更がある間は、もう一方の入力欄の取り消しを、辞書の取り消しに
            // しない。
            .when(has_steps, |this| {
                this.on_action(|_: &Undo, _, _| {})
                    .on_action(|_: &Redo, _, _| {})
            })
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_2()
                    .child(field("読み", &self.reading))
                    .child(field("単語", &self.surface))
                    .when(is_editing, |this| {
                        this.child(
                            Button::new("cancel", "キャンセル").on_click(
                                cx.listener(|this, _, window, cx| this.cancel(window, cx)),
                            ),
                        )
                    })
                    .child(
                        register
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| this.register(window, cx))),
                    ),
            )
            .children(self.form_error.as_ref().map(|error| error.text(theme)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_1()
                    .child(caption(theme).child("品詞"))
                    .child(
                        radio_group(
                            Choice {
                                label: "品詞",
                                options: &WordClass::ALL,
                                selected: self.class,
                                option_label: WordClass::label,
                                is_enabled: true,
                            },
                            theme,
                            move |class, cx| {
                                // ウィンドウを閉じた後の操作は、結果を使わない。
                                drop(this.update(cx, |this, cx| {
                                    this.class = class;
                                    cx.notify();
                                }));
                            },
                        )
                        .aria_description(usage(self.class)),
                    )
                    .child(caption(theme).child(usage(self.class))),
            )
    }

    fn row(&self, index: usize, window: &Window, cx: &Context<Self>) -> AnyElement {
        let Some(word) = self.word(index) else {
            return gpui::Empty.into_any_element();
        };
        let row = Row {
            index,
            count: self.visible.len(),
            leading: word.reading().to_owned().into(),
            text: word.surface().to_owned().into(),
            note: word.class().label().into(),
        };
        let buttons = |tint| {
            vec![
                Button::icon_only(
                    ("edit", index),
                    format!("「{}」を編集", word.surface()),
                    Icon::Pencil,
                )
                .in_list(tint)
                .on_click(cx.listener(move |this, _, window, cx| this.edit(index, window, cx)))
                .into_any_element(),
                Button::icon_only(
                    ("remove", index),
                    format!("「{}」を削除", word.surface()),
                    Icon::Trash,
                )
                .in_list(tint)
                .on_click(cx.listener(move |this, _, window, cx| this.remove(index, window, cx)))
                .into_any_element(),
            ]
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
                cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                    if event.click_count() == 2 {
                        this.edit(index, window, cx);
                    }
                }),
            )
            .into_any_element()
    }
}

impl Render for WordList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &*theme::for_window(window, cx);
        let this = cx.weak_entity();
        let empty_text = if self.dictionary.words().is_empty() {
            "登録した単語はない。"
        } else {
            "一致する単語はない。"
        };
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
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .child(div().w(px(200.)).child(self.search.clone()))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("import", "読み込む…")
                                    .on_click(cx.listener(|_, _, _, cx| Self::import(cx))),
                            )
                            .child(
                                Button::new("export", "書き出す…")
                                    .on_click(cx.listener(|this, _, _, cx| this.export(cx))),
                            ),
                    ),
            )
            .child(
                self.list
                    .frame("登録した単語", theme)
                    .on_key_down(cx.listener(Self::on_list_key))
                    .map(|this| {
                        if self.visible.is_empty() {
                            this.child(empty_message(empty_text, theme))
                        } else {
                            this.child(
                                uniform_list(
                                    "words",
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

/// 品詞の用途を返す。
const fn usage(class: WordClass) -> &'static str {
    match class {
        WordClass::ProperNoun => "製品、作品、プロジェクトの名前に使う。",
        WordClass::Noun => "一般の名詞に使う。",
        WordClass::VerbalNoun => "「する」を続けて動詞になる名詞に使う。",
        WordClass::FamilyName => "人の姓に使う。",
        WordClass::GivenName => "人の名に使う。",
        WordClass::Place => "場所の名前に使う。",
        WordClass::Organization => "会社と団体の名前に使う。",
        WordClass::Adverb => "動詞と形容詞を修飾する語に使う。",
        WordClass::Abbreviation => "短い読みから入力する定型文とメールアドレスに使う。",
    }
}

/// 辞書のファイルを読む。他の IME は、UTF-16 で書き出すことがある。
fn read_dictionary(file: &Path) -> io::Result<UserDictionary> {
    let bytes = fs::read(file)?;
    let text = match bytes.strip_prefix(&UTF16_MARK) {
        Some(bytes) => {
            let units: Vec<u16> = bytes
                .as_chunks()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect();
            String::from_utf16(&units).map_err(|_| io::ErrorKind::InvalidData)?
        }
        None => String::from_utf8(bytes).map_err(|_| io::ErrorKind::InvalidData)?,
    };
    let Ok(dictionary) = text.trim_start_matches('\u{FEFF}').parse();
    Ok(dictionary)
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};

    use super::*;

    fn open(
        cx: &mut TestAppContext,
    ) -> (
        tempfile::TempDir,
        Storage,
        Entity<WordList>,
        &mut VisualTestContext,
    ) {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::new(directory.path().to_owned());
        cx.update(|cx| super::super::init(Theme::dark(), cx));
        let (list, cx) = {
            let storage = storage.clone();
            cx.add_window_view(|window, cx| WordList::new(storage, window, cx))
        };
        (directory, storage, list, cx)
    }

    fn add(list: &Entity<WordList>, reading: &str, surface: &str, cx: &mut VisualTestContext) {
        for (text, input) in [
            (reading, list.read_with(cx, |list, _| list.reading.clone())),
            (surface, list.read_with(cx, |list, _| list.surface.clone())),
        ] {
            input.update_in(cx, |input, window, cx| {
                input.focus_handle(cx).focus(window, cx);
            });
            cx.simulate_input(text);
        }
        list.update_in(cx, WordList::register);
    }

    #[gpui::test]
    fn registers_and_removes_words(cx: &mut TestAppContext) {
        let (_directory, storage, list, cx) = open(cx);
        add(&list, "かさね", "襲", cx);
        add(&list, "かさね", "襲", cx);
        let words = |storage: &Storage| storage.user_dictionary().unwrap().words().len();
        assert_eq!(words(&storage), 1);
        list.read_with(cx, |list, _| {
            assert!(has_error(list));
        });

        list.update_in(cx, |list, window, cx| list.remove(0, window, cx));
        assert_eq!(words(&storage), 0);
        for (is_undo, expected) in [(true, 1), (false, 0), (true, 1), (true, 0)] {
            list.update_in(cx, |list, window, cx| {
                if is_undo {
                    list.undo(window, cx);
                } else {
                    list.redo(window, cx);
                }
            });
            assert_eq!(words(&storage), expected);
            // 戻した単語を選択する。
            let selected = list.read_with(cx, |list, _| list.list.selected());
            assert_eq!(selected, (expected == 1).then_some(0));
        }
        list.read_with(cx, |list, _| assert!(!list.can_undo()));
    }

    fn has_error(list: &WordList) -> bool {
        list.form_error
            .iter()
            .chain(&list.notice)
            .any(|notice| notice.kind == Kind::Error)
    }

    #[gpui::test]
    fn explains_a_reading_that_cannot_be_typed(cx: &mut TestAppContext) {
        let (_directory, storage, list, cx) = open(cx);
        add(&list, "重ね", "襲", cx);
        assert!(storage.user_dictionary().unwrap().words().is_empty());
        list.read_with(cx, |list, _| assert!(has_error(list)));
        // 誤りのある欄に移り、入力を直し始めると、エラーを消す。
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input("かさね");
        list.read_with(cx, |list, cx| {
            assert!(!has_error(list));
            assert_eq!(list.reading.read(cx).text(), "かさね");
        });
    }

    #[gpui::test]
    fn clears_the_error_after_another_operation(cx: &mut TestAppContext) {
        let (_directory, _storage, list, cx) = open(cx);
        add(&list, "あい", "藍", cx);
        list.update_in(cx, |list, window, cx| {
            list.register(window, cx);
            assert!(list.form_error.is_some());
            list.remove(0, window, cx);
            list.reading.focus_handle(cx).focus(window, cx);
        });
        cx.simulate_input("そら");
        list.read_with(cx, |list, _| assert!(list.form_error.is_none()));
    }

    #[gpui::test]
    fn undoing_in_an_empty_field_keeps_the_registered_word(cx: &mut TestAppContext) {
        let (_directory, storage, list, cx) = open(cx);
        add(&list, "そら", "空", cx);
        cx.simulate_input("うみ");
        list.update_in(cx, |list, window, cx| {
            list.surface.focus_handle(cx).focus(window, cx);
        });
        cx.run_until_parked();
        // 一覧の画面は、親のウィンドウに取り消しを任せない。
        assert!(cx.update(|window, cx| window.is_action_available(&Undo, cx)));
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(storage.user_dictionary().unwrap().words().len(), 1);
        list.read_with(cx, |list, cx| {
            assert_eq!(list.reading.read(cx).text(), "うみ");
        });
    }

    #[gpui::test]
    fn edits_a_word_with_the_keyboard(cx: &mut TestAppContext) {
        let (_directory, storage, list, cx) = open(cx);
        add(&list, "あい", "藍", cx);
        add(&list, "かさね", "重", cx);
        list.update_in(cx, |list, window, cx| {
            list.list.focus_handle.focus(window, cx);
        });
        // 新しい単語が先に並ぶため、2 行目は最初の単語である。
        cx.simulate_keystrokes("down down enter");
        cx.simulate_input("いろ");
        cx.simulate_keystrokes("enter");
        let words = || storage.user_dictionary().unwrap().words().to_vec();
        assert_eq!(words()[0].reading(), "あいいろ");
        assert_eq!(words()[0].surface(), "藍");
        assert_eq!(words().len(), 2);
        list.read_with(cx, |list, _| assert!(list.editing.is_none()));

        // 編集をやめると、単語は変わらない。
        list.update_in(cx, |list, window, cx| list.edit(1, window, cx));
        cx.simulate_input("x");
        cx.dispatch_action(Cancel);
        list.read_with(cx, |list, cx| {
            assert!(list.editing.is_none());
            assert_eq!(list.reading.read(cx).text(), "");
        });
        cx.simulate_keystrokes("backspace");
        assert_eq!(words().len(), 1);
        assert_eq!(words()[0].surface(), "重");
    }

    fn undo(list: &Entity<WordList>, cx: &mut VisualTestContext) {
        list.update_in(cx, |list, window, cx| list.undo(window, cx));
    }

    #[gpui::test]
    fn undoes_only_the_change_of_the_window(cx: &mut TestAppContext) {
        let (_directory, storage, list, cx) = open(cx);
        add(&list, "あい", "藍", cx);
        // 別のプロセスの変更を残す。
        let word = UserWord::new("そら", "空", WordClass::Noun).unwrap();
        storage
            .change_user_dictionary(|dictionary| assert!(dictionary.add(word.clone())))
            .unwrap();
        undo(&list, cx);
        assert_eq!(storage.user_dictionary().unwrap().words(), [word]);
    }

    #[gpui::test]
    fn keeps_the_step_that_cannot_be_saved(cx: &mut TestAppContext) {
        let (directory, storage, list, cx) = open(cx);
        add(&list, "あい", "藍", cx);
        // ファイルの場所にディレクトリを置き、保存を失敗させる。
        let file = directory.path().join("user_dictionary.tsv");
        fs::rename(&file, directory.path().join("moved")).unwrap();
        fs::create_dir(&file).unwrap();
        undo(&list, cx);
        list.read_with(cx, |list, _| {
            assert!(has_error(list));
            assert!(list.can_undo());
        });

        fs::remove_dir(&file).unwrap();
        fs::rename(directory.path().join("moved"), &file).unwrap();
        undo(&list, cx);
        assert!(storage.user_dictionary().unwrap().words().is_empty());
    }

    #[gpui::test]
    fn leaves_the_form_when_the_edited_word_is_gone(cx: &mut TestAppContext) {
        let (_directory, storage, list, cx) = open(cx);
        add(&list, "あい", "藍", cx);
        list.update_in(cx, |list, window, cx| list.edit(0, window, cx));
        cx.simulate_input("いろ");
        cx.simulate_keystrokes("enter");
        list.update_in(cx, |list, window, cx| list.edit(0, window, cx));
        undo(&list, cx);
        list.read_with(cx, |list, _| assert!(list.editing.is_none()));
        let words = storage.user_dictionary().unwrap();
        assert_eq!(words.words().len(), 1);
        assert_eq!(words.words()[0].reading(), "あい");
    }

    #[gpui::test]
    fn restores_the_word_class_after_editing(cx: &mut TestAppContext) {
        let (_directory, _storage, list, cx) = open(cx);
        list.update(cx, |list, _| list.class = WordClass::FamilyName);
        add(&list, "かさね", "襲", cx);
        add(&list, "あい", "藍", cx);
        list.update_in(cx, |list, window, cx| {
            list.class = WordClass::Adverb;
            // 編集の途中で、別の単語の編集に移る。
            list.edit(0, window, cx);
            list.edit(1, window, cx);
            assert_eq!(list.class, WordClass::FamilyName);
            list.cancel(window, cx);
            assert_eq!(list.class, WordClass::Adverb);
        });
    }

    #[gpui::test]
    fn ignores_keys_that_are_held_down(cx: &mut TestAppContext) {
        let (_directory, storage, list, cx) = open(cx);
        add(&list, "かさね", "襲", cx);
        add(&list, "あい", "藍", cx);
        list.update_in(cx, |list, window, cx| {
            list.list.focus_handle.focus(window, cx);
        });
        let hold = |key, cx: &mut VisualTestContext| {
            cx.simulate_keystrokes(key);
            for _ in 0..3 {
                cx.simulate_event(KeyDownEvent {
                    keystroke: gpui::Keystroke::parse(key).unwrap(),
                    is_held: true,
                    prefer_character_input: false,
                });
            }
        };
        cx.simulate_keystrokes("down");
        hold("backspace", cx);
        assert_eq!(storage.user_dictionary().unwrap().words().len(), 1);
        // 一覧で押した Return キーが、開いた入力欄の内容を送らない。
        hold("enter", cx);
        list.read_with(cx, |list, _| assert!(list.editing.is_some()));
    }

    #[gpui::test]
    fn counts_the_imported_words(cx: &mut TestAppContext) {
        let (directory, storage, list, cx) = open(cx);
        add(&list, "あい", "藍", cx);
        let file = directory.path().join("words.txt");
        fs::write(&file, "あい\t藍\t名詞\n重ね\t襲\t名詞\nそら\t空\t名詞\n").unwrap();
        list.update(cx, |list, cx| list.import_file(&file, cx));
        assert_eq!(storage.user_dictionary().unwrap().words().len(), 2);
        list.read_with(cx, |list, _| {
            let text = format!("{:?}", list.notice);
            assert!(text.contains("1 件の単語を登録した。"), "{text}");
            assert!(text.contains("登録済みの単語を 1 件除いた。"), "{text}");
            assert!(
                text.contains("読みを入力できない単語を 1 件除いた。"),
                "{text}"
            );
        });

        fs::write(&file, b"\x82\xA0\x82\xA2\t\x97\x95").unwrap();
        list.update(cx, |list, cx| {
            list.import_file(&file, cx);
            assert!(has_error(list));
        });
    }

    #[gpui::test]
    fn filters_the_words(cx: &mut TestAppContext) {
        let (_directory, _storage, list, cx) = open(cx);
        add(&list, "あい", "藍", cx);
        add(&list, "かさね", "襲", cx);
        let search = list.read_with(cx, |list, _| list.search.clone());
        search.update_in(cx, |input, window, cx| {
            input.focus_handle(cx).focus(window, cx);
        });
        cx.simulate_input("あ");
        list.read_with(cx, |list, _| assert_eq!(list.visible, [0]));
    }

    #[test]
    fn reads_dictionaries_of_other_input_methods() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("words.txt");
        let text = "あい\t藍\t名詞\r\nかさね\t襲\t固有名詞\r\n";
        let utf16: Vec<u8> = UTF16_MARK
            .into_iter()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        for bytes in [
            text.as_bytes(),
            format!("\u{FEFF}{text}").as_bytes(),
            &utf16,
        ] {
            fs::write(&file, bytes).unwrap();
            assert_eq!(read_dictionary(&file).unwrap().words().len(), 2);
        }
    }
}
