//! ユーザー辞書の編集。

use std::{fs, io, ops::Range, path::Path};

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, KeyDownEvent, MouseButton,
    PathPromptOptions, Render, Window, div, prelude::*, px, uniform_list,
};
use kasane_engine::user_dictionary::{UserDictionary, UserWord, WordClass};

use super::{
    actions::Cancel,
    notice::{Kind, Notice},
};
use crate::{
    assets::Icon,
    storage::Storage,
    theme::{ActiveTheme as _, Theme},
    ui::{
        components::{Button, Choice, card, radio_group},
        list::{Command, ListState, Row, empty_message},
        text_input::{TextChanged, TextInput, TextSubmitted},
    },
};

/// 書き出すファイルの名前。
const EXPORT_NAME: &str = "Kasane ユーザー辞書.txt";

/// UTF-16(リトルエンディアン)のファイルの先頭にある目印。
const UTF16_MARK: [u8; 2] = [0xFF, 0xFE];

/// 取り消せる変更の数の上限。変更の前の辞書を保持するため、少なくする。
const MAX_UNDO_STEPS: usize = 10;

/// 入力欄のキーの割り当てが有効な範囲。
pub(super) const FORM_CONTEXT: &str = "WordForm";

/// 取り消せる変更。
#[derive(Debug)]
struct Step {
    /// 変更の説明。「〜を取り消した。」に続く。
    description: String,
    /// 変更の前の辞書。やり直す変更では、変更の後の辞書である。
    dictionary: UserDictionary,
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
    /// 編集している単語の、編集の前の内容。
    editing: Option<UserWord>,
    search: Entity<TextInput>,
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
        let [reading, surface] = ["読み", "単語"].map(|label| {
            let input = cx.new(|cx| TextInput::new(label, label, cx));
            cx.subscribe_in(&input, window, |this, _, _: &TextSubmitted, window, cx| {
                this.register(window, cx);
            })
            .detach();
            cx.subscribe(&input, |this, _, _: &TextChanged, cx| {
                // 入力を直し始めたら、エラーを消す。
                if this
                    .notice
                    .take_if(|notice| notice.kind == Kind::Error)
                    .is_some()
                {
                    cx.notify();
                }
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
            notice: None,
            list: ListState::new(cx),
            undo: Vec::new(),
            redo: Vec::new(),
        };
        match this.storage.user_dictionary() {
            Ok(dictionary) => this.dictionary = dictionary,
            Err(error) => this.report(
                Kind::Error,
                format!("ユーザー辞書を読み取れない: {error}"),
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

    /// 検索の語を含む単語を選ぶ。新しい単語を先に並べる。
    fn filter(&mut self, cx: &mut Context<Self>) {
        let query = self.search.read(cx).text();
        self.visible = self
            .dictionary
            .words()
            .iter()
            .enumerate()
            .filter(|(_, word)| word.reading.contains(query) || word.surface.contains(query))
            .map(|(index, _)| index)
            .rev()
            .collect();
        self.list.limit(self.visible.len());
        cx.notify();
    }

    /// 辞書を変更して保存し、変更の前の辞書を返す。保存できない場合は、エラーを表示する。
    fn save(
        &mut self,
        change: impl FnOnce(&mut UserDictionary),
        cx: &mut Context<Self>,
    ) -> Option<UserDictionary> {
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
                Some(previous)
            }
            Err(error) => {
                self.report(
                    Kind::Error,
                    format!("ユーザー辞書を保存できない: {error}"),
                    cx,
                );
                None
            }
        }
    }

    /// 取り消せる変更として記録する。
    fn record(&mut self, description: String, dictionary: UserDictionary) {
        self.undo.push(Step {
            description,
            dictionary,
        });
        if self.undo.len() > MAX_UNDO_STEPS {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    pub(super) const fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(super) const fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// 直前の変更を取り消す。
    pub(super) fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some(step) = self.undo.pop()
            && let Some(dictionary) = self.restore(&step, cx)
        {
            self.report(
                Kind::Info,
                format!("{}を取り消した。", step.description),
                cx,
            );
            self.redo.push(Step { dictionary, ..step });
        }
    }

    /// 取り消した変更をやり直す。
    pub(super) fn redo(&mut self, cx: &mut Context<Self>) {
        if let Some(step) = self.redo.pop()
            && let Some(dictionary) = self.restore(&step, cx)
        {
            self.report(
                Kind::Info,
                format!("{}をやり直した。", step.description),
                cx,
            );
            self.undo.push(Step { dictionary, ..step });
        }
    }

    fn restore(&mut self, step: &Step, cx: &mut Context<Self>) -> Option<UserDictionary> {
        self.save(|dictionary| dictionary.clone_from(&step.dictionary), cx)
    }

    /// 入力欄の内容を登録する。編集している単語がある場合は、単語を更新する。
    fn register(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (reading, surface) = (self.reading.read(cx).text(), self.surface.read(cx).text());
        let word = match UserWord::new(reading, surface, self.class) {
            Ok(word) => word,
            Err(error) => {
                self.report(Kind::Error, format!("{error}。"), cx);
                return;
            }
        };
        let operation = if self.editing.is_some() {
            "更新"
        } else {
            "登録"
        };
        let surface = word.surface.clone();
        let editing = self.editing.clone();
        let mut is_unique = false;
        let change = |dictionary: &mut UserDictionary| {
            is_unique = match editing {
                Some(original) => {
                    let comment = original.comment;
                    let word = UserWord { comment, ..word };
                    dictionary.replace(&original.reading, &original.surface, word)
                }
                None => dictionary.add(word),
            };
        };
        let Some(previous) = self.save(change, cx) else {
            return;
        };
        if !is_unique {
            self.report(
                Kind::Error,
                "同じ読みと単語を登録済みである。".to_owned(),
                cx,
            );
            return;
        }
        self.record(format!("「{surface}」の{operation}"), previous);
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
        self.class = word.class;
        self.fill(&word.reading, &word.surface, window, cx);
        self.editing = Some(word);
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
        self.editing = None;
        self.fill("", "", window, cx);
        cx.notify();
    }

    fn fill(&self, reading: &str, surface: &str, window: &Window, cx: &mut Context<Self>) {
        for (input, text) in [(&self.reading, reading), (&self.surface, surface)] {
            input.update(cx, |input, cx| input.set_text(text, window, cx));
        }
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
            |dictionary: &mut UserDictionary| dictionary.remove(&word.reading, &word.surface);
        let Some(previous) = self.save(remove, cx) else {
            return;
        };
        self.record(format!("「{}」の削除", word.surface), previous);
        self.report(
            Kind::Removal,
            format!("「{}」を削除した。", word.surface),
            cx,
        );
        if self.editing.as_ref() == Some(&word) {
            self.finish_editing(window, cx);
        }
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
                self.report(Kind::Error, format!("ファイルを読み取れない: {error}"), cx);
                return;
            }
        };
        let (mut added, mut registered, mut unusable) = (0, 0, 0);
        let add = |dictionary: &mut UserDictionary| {
            for word in words.words() {
                if UserWord::new(&word.reading, &word.surface, word.class).is_err() {
                    unusable += 1;
                } else if dictionary.add(word.clone()) {
                    added += 1;
                } else {
                    registered += 1;
                }
            }
        };
        let Some(previous) = self.save(add, cx) else {
            return;
        };
        if added > 0 {
            self.record(format!("{added} 件の単語の登録"), previous);
        }
        let excluded = [
            (registered, "登録済みの単語"),
            (unusable, "読みに漢字を含む単語"),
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
                Err(error) => (Kind::Error, format!("ファイルに書き込めない: {error}")),
            };
            drop(this.update(cx, |this, cx| this.report(kind, text, cx)));
        })
        .detach();
    }

    fn on_list_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match self.list.handle_key(&event.keystroke, self.visible.len()) {
            Some(Command::Open(index)) => self.edit(index, window, cx),
            Some(Command::Remove(index)) => self.remove(index, window, cx),
            None => cx.notify(),
        }
    }

    fn form(&self, theme: &Theme, cx: &Context<Self>) -> impl IntoElement + use<> {
        let this = cx.weak_entity();
        let is_editing = self.editing.is_some();
        let register = if is_editing {
            Button::new("register", "更新")
        } else {
            Button::new("register", "登録").icon(Icon::Plus)
        };
        card(theme)
            .key_context(FORM_CONTEXT)
            .when(is_editing, |this| {
                this.on_action(cx.listener(|this, _: &Cancel, window, cx| this.cancel(window, cx)))
            })
            .flex_none()
            .gap_3()
            .p_4()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_1().child(self.reading.clone()))
                    .child(div().flex_1().child(self.surface.clone()))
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
            .child(div().flex().child(radio_group(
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
            )))
    }

    fn row(&self, index: usize, window: &Window, cx: &Context<Self>) -> AnyElement {
        let Some(word) = self.word(index) else {
            return gpui::Empty.into_any_element();
        };
        let row = Row {
            index,
            count: self.visible.len(),
            leading: word.reading.clone().into(),
            text: word.surface.clone().into(),
            note: word.class.label().into(),
        };
        let buttons = |tint| {
            vec![
                Button::icon_only(
                    ("edit", index),
                    format!("「{}」を編集", word.surface),
                    Icon::Pencil,
                )
                .in_list(tint)
                .on_click(cx.listener(move |this, _, window, cx| this.edit(index, window, cx)))
                .into_any_element(),
                Button::icon_only(
                    ("remove", index),
                    format!("「{}」を削除", word.surface),
                    Icon::Trash,
                )
                .in_list(tint)
                .on_click(cx.listener(move |this, _, window, cx| this.remove(index, window, cx)))
                .into_any_element(),
            ]
        };
        row.render(&self.list, window, cx.theme(), buttons)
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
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
            .child(self.form(theme, cx))
            .children(self.notice.as_ref().map(|notice| {
                notice.render(theme, move |_, cx| {
                    // ウィンドウを閉じた後の操作は、結果を使わない。
                    drop(this.update(cx, Self::undo));
                })
            }))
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
            list.update(cx, |list, cx| {
                if is_undo {
                    list.undo(cx);
                } else {
                    list.redo(cx);
                }
            });
            assert_eq!(words(&storage), expected);
        }
        list.read_with(cx, |list, _| assert!(!list.can_undo()));
    }

    fn has_error(list: &WordList) -> bool {
        list.notice
            .as_ref()
            .is_some_and(|notice| notice.kind == Kind::Error)
    }

    #[gpui::test]
    fn explains_a_reading_that_cannot_be_typed(cx: &mut TestAppContext) {
        let (_directory, storage, list, cx) = open(cx);
        add(&list, "重ね", "襲", cx);
        assert!(storage.user_dictionary().unwrap().words().is_empty());
        list.read_with(cx, |list, _| assert!(has_error(list)));
        // 入力を直し始めると、エラーを消す。
        cx.simulate_input("ね");
        list.read_with(cx, |list, _| assert!(!has_error(list)));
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
        assert_eq!(words()[0].reading, "あいいろ");
        assert_eq!(words()[0].surface, "藍");
        assert_eq!(words().len(), 2);
        list.read_with(cx, |list, _| assert_eq!(list.editing, None));

        // 編集をやめると、単語は変わらない。
        list.update_in(cx, |list, window, cx| list.edit(1, window, cx));
        cx.simulate_input("x");
        cx.simulate_keystrokes("escape");
        list.read_with(cx, |list, cx| {
            assert_eq!(list.editing, None);
            assert_eq!(list.reading.read(cx).text(), "");
        });
        cx.simulate_keystrokes("backspace");
        assert_eq!(words().len(), 1);
        assert_eq!(words()[0].surface, "重");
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
                text.contains("読みに漢字を含む単語を 1 件除いた。"),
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
