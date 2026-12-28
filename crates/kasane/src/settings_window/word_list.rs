//! ユーザー辞書の編集。

use std::{fs, io, path::Path};

use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, PathPromptOptions, Render,
    SharedString, UniformListScrollHandle, Window, div, prelude::*, px, text, uniform_list,
};
use kasane_engine::user_dictionary::{UserDictionary, UserWord, WordClass};

use crate::{
    assets::Icon,
    storage::Storage,
    theme::{ActiveTheme as _, Theme},
    ui::{
        components::{Button, caption, card, divider, radio_group},
        text_input::{TextChanged, TextInput},
    },
};

/// 書き出すファイルの名前。
const EXPORT_NAME: &str = "Kasane ユーザー辞書.txt";

/// UTF-16(リトルエンディアン)のファイルの先頭にある目印。
const UTF16_MARK: [u8; 2] = [0xFF, 0xFE];

/// 操作の結果。
#[derive(Debug)]
struct Message {
    text: SharedString,
    is_error: bool,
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
    search: Entity<TextInput>,
    message: Option<Message>,
    scroll: UniformListScrollHandle,
}

impl WordList {
    pub(super) fn new(storage: Storage, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new("検索", "検索", cx).for_search());
        cx.subscribe(&search, |this, _, _: &TextChanged, cx| this.filter(cx))
            .detach();
        let mut this = Self {
            dictionary: UserDictionary::default(),
            storage,
            visible: Vec::new(),
            reading: cx.new(|cx| TextInput::new("読み", "読み", cx)),
            surface: cx.new(|cx| TextInput::new("単語", "単語", cx)),
            class: WordClass::default(),
            search,
            message: None,
            scroll: UniformListScrollHandle::new(),
        };
        match this.storage.user_dictionary() {
            Ok(dictionary) => this.dictionary = dictionary,
            Err(error) => {
                this.show_error(format!("ユーザー辞書を読み取れない: {error}"), cx);
            }
        }
        this.filter(cx);
        this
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
        cx.notify();
    }

    /// 辞書を変更する。保存できない場合は、エラーを表示して `false` を返す。
    fn change(&mut self, change: impl FnOnce(&mut UserDictionary), cx: &mut Context<Self>) -> bool {
        let result = self.storage.change_user_dictionary(change);
        let is_saved = result.is_ok();
        match result {
            Ok(changed) => {
                self.dictionary = changed.value;
                self.message = None;
                self.filter(cx);
            }
            Err(error) => self.show_error(format!("ユーザー辞書を保存できない: {error}"), cx),
        }
        is_saved
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (reading, surface) = (self.reading.read(cx).text(), self.surface.read(cx).text());
        let word = match UserWord::new(reading, surface, self.class) {
            Ok(word) => word,
            Err(error) => {
                self.show_error(format!("{error}。"), cx);
                return;
            }
        };
        let text = format!("「{}」を登録した。", word.surface);
        let mut is_new = false;
        if !self.change(|dictionary| is_new = dictionary.add(word), cx) {
            return;
        }
        if !is_new {
            self.show_error("同じ読みと単語を登録済みである。", cx);
            return;
        }
        self.show(text, cx);
        for input in [&self.reading, &self.surface] {
            input.update(cx, |input, cx| input.clear(window, cx));
        }
        self.reading.focus_handle(cx).focus(window, cx);
    }

    fn show(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.message = Some(Message {
            text: text.into(),
            is_error: false,
        });
        cx.notify();
    }

    fn show_error(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.message = Some(Message {
            text: text.into(),
            is_error: true,
        });
        cx.notify();
    }

    fn remove(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(word) = self.dictionary.words().get(index).cloned() {
            self.change(
                |dictionary| dictionary.remove(&word.reading, &word.surface),
                cx,
            );
        }
    }

    fn import(cx: &mut Context<Self>) {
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
            Err(error) => {
                self.show_error(format!("ファイルを読み取れない: {error}"), cx);
                return;
            }
        };
        let mut count = 0;
        let add = |dictionary: &mut UserDictionary| {
            count = words
                .words()
                .iter()
                .filter(|word| dictionary.add((*word).clone()))
                .count();
        };
        if self.change(add, cx) {
            self.show(format!("{count} 件の単語を登録した。"), cx);
        }
    }

    fn export(&self, cx: &mut Context<Self>) {
        let directory = std::env::home_dir().unwrap_or_default().join("Documents");
        let file = cx.prompt_for_new_path(&directory, Some(EXPORT_NAME));
        let text = self.dictionary.to_string();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(file))) = file.await else {
                return;
            };
            if let Err(error) = fs::write(file, text) {
                drop(this.update(cx, |this, cx| {
                    this.show_error(format!("ファイルに書き込めない: {error}"), cx);
                }));
            }
        })
        .detach();
    }

    fn form(&self, theme: &Theme, cx: &Context<Self>) -> impl IntoElement + use<> {
        let this = cx.weak_entity();
        card(theme)
            .flex_none()
            .gap_3()
            .p_4()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(div().flex_1().child(self.reading.clone()))
                    .child(div().flex_1().child(self.surface.clone()))
                    .child(
                        Button::new("add", "登録")
                            .icon(Icon::Plus)
                            .primary()
                            .on_click(cx.listener(|this, _, window, cx| this.add(window, cx))),
                    ),
            )
            .child(div().flex().child(radio_group(
                "品詞",
                &WordClass::ALL,
                self.class,
                WordClass::label,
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

    fn row(&self, index: usize, theme: &Theme, cx: &Context<Self>) -> AnyElement {
        let Some(word) = self.dictionary.words().get(index) else {
            return gpui::Empty.into_any_element();
        };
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
                            .child(text!(id = ("reading", index), word.reading.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(text!(id = ("surface", index), word.surface.clone())),
                    )
                    .child(caption(theme).child(text!(id = ("class", index), word.class.label())))
                    .child(
                        Button::icon_only(
                            ("remove", index),
                            format!("「{}」を削除", word.surface),
                            Icon::Trash,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.remove(index, cx))),
                    ),
            )
            .child(divider(theme))
            .into_any_element()
    }
}

impl Render for WordList {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let is_empty = self.visible.is_empty();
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
                            .children(self.message.as_ref().map(|message| {
                                let color = if message.is_error {
                                    theme.critical
                                } else {
                                    theme.text_muted
                                };
                                div().text_color(color).child(text!(message.text.clone()))
                            })),
                    )
                    .child(
                        Button::new("import", "読み込む…")
                            .on_click(cx.listener(|_, _, _, cx| Self::import(cx))),
                    )
                    .child(
                        Button::new("export", "書き出す…")
                            .on_click(cx.listener(|this, _, _, cx| this.export(cx))),
                    ),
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
                                    "words",
                                    self.visible.len(),
                                    cx.processor(|this, range: std::ops::Range<usize>, _, cx| {
                                        this.visible[range]
                                            .iter()
                                            .map(|&index| this.row(index, cx.theme(), cx))
                                            .collect::<Vec<_>>()
                                    }),
                                )
                                .track_scroll(&self.scroll)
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
            cx.add_window_view(|_, cx| WordList::new(storage, cx))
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
        list.update_in(cx, WordList::add);
    }

    #[gpui::test]
    fn registers_and_removes_words(cx: &mut TestAppContext) {
        let (_directory, storage, list, cx) = open(cx);
        add(&list, "かさね", "襲", cx);
        add(&list, "かさね", "襲", cx);
        let words = |storage: &Storage| storage.user_dictionary().unwrap().words().len();
        assert_eq!(words(&storage), 1);
        list.read_with(cx, |list, _| {
            assert!(
                list.message
                    .as_ref()
                    .is_some_and(|message| message.is_error)
            );
        });

        list.update(cx, |list, cx| list.remove(0, cx));
        assert_eq!(words(&storage), 0);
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
