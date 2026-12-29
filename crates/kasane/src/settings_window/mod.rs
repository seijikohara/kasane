//! 設定画面のアプリ。
//!
//! 入力メソッドのプロセスは、Dock とメニューバーに表示されない。設定画面を別のアプリに
//! 分けることで、通常のアプリと同じ操作で切り替えと終了ができる。変更はファイルに保存し、
//! 入力メソッドは次の入力の始めに読み直す。

mod actions;
mod history_list;
mod word_list;

use std::time::Duration;

use gpui::{
    App, AppContext as _, Context, Div, Entity, FocusHandle, Pixels, Render, Role, ScrollHandle,
    SharedString, Size, TitlebarOptions, Window, WindowBounds, WindowOptions, div, img, point,
    prelude::*, px, relative, size, text,
};
use kasane_engine::{
    composition::{Punctuation, Width},
    session::AutoCommit,
};
use objc2_foundation::MainThreadMarker;

use self::{
    actions::{CloseWindow, FocusNextControl, FocusPreviousControl, Minimize, WINDOW_CONTEXT},
    history_list::HistoryList,
    word_list::WordList,
};
use crate::{
    VERSION, accessibility,
    assets::{APP_ICON, Assets, Icon},
    bundle, input_source,
    storage::{Preferences, Storage},
    theme::{self, ActiveTheme as _, Theme},
    ui::components::{
        Button, caption, card, control, divider, icon, radio_group, setting_row, switch,
    },
};

/// ビルドの補足。`script/bundle` は、値をコンパイラに渡す。
const BUILD: Option<&str> = option_env!("KASANE_BUILD");

/// プロジェクトの Web サイト。
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");

/// 第三者のライセンスのファイル名。`script/bundle` が、アプリのバンドルに入れる。
const LICENSES: &str = "ThirdPartyLicenses.txt";

/// ウィンドウの大きさ。
pub const WINDOW_SIZE: Size<Pixels> = size(px(780.), px(560.));
const MIN_WINDOW_SIZE: Size<Pixels> = size(px(680.), px(440.));

const SIDEBAR_WIDTH: Pixels = px(184.);
/// ウィンドウのボタンがある領域の高さ。
const TITLE_BAR_HEIGHT: Pixels = px(52.);

/// 入力ソースに追加されたかどうかを確かめる間隔。
const INPUT_SOURCE_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// 入力ソースに追加する手順。
const INPUT_SOURCE_STEPS: [&str; 3] = [
    "1. 「キーボードの設定を開く」を押し、「入力ソース」の「編集…」を押す。",
    "2. 左下の「+」を押し、「日本語」の「ひらがな (Kasane)」を追加する。",
    "3. 一覧に Kasane がない場合は、ログアウトしてからログインし、手順 1 に戻る。",
];

/// 設定の分類。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    /// 入力の操作
    #[default]
    General,
    /// 言語モデル
    LanguageModel,
    /// 記号と数字の表記
    TextStyle,
    /// ユーザー辞書
    Words,
    /// 学習履歴
    History,
    /// 版とライセンス
    About,
}

impl Section {
    /// 表示する順の一覧。
    pub const ALL: [Self; 6] = [
        Self::General,
        Self::LanguageModel,
        Self::TextStyle,
        Self::Words,
        Self::History,
        Self::About,
    ];

    const fn title(self) -> &'static str {
        match self {
            Self::General => "入力",
            Self::LanguageModel => "AI 変換",
            Self::TextStyle => "表記",
            Self::Words => "ユーザー辞書",
            Self::History => "学習",
            Self::About => "このアプリについて",
        }
    }

    const fn icon(self) -> Icon {
        match self {
            Self::General => Icon::Keyboard,
            Self::LanguageModel => Icon::Sparkle,
            Self::TextStyle => Icon::Text,
            Self::Words => Icon::Book,
            Self::History => Icon::History,
            Self::About => Icon::Info,
        }
    }
}

/// 設定画面を開く。アプリが終了するまで戻らない。
///
/// # Errors
///
/// ホームディレクトリが不明な場合と、メインスレッドではない場合にエラーを返す。
pub fn run() -> anyhow::Result<()> {
    let storage =
        Storage::for_user().ok_or_else(|| anyhow::anyhow!("ホームディレクトリが不明である"))?;
    let main_thread =
        MainThreadMarker::new().ok_or_else(|| anyhow::anyhow!("メインスレッドではない"))?;
    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            init(
                Theme::for_appearance(cx.window_appearance(), accessibility::increases_contrast()),
                cx,
            );
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, WINDOW_SIZE, cx)),
                window_min_size: Some(MIN_WINDOW_SIZE),
                titlebar: Some(TitlebarOptions {
                    title: Some("Kasane の設定".into()),
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(18.), px(18.))),
                }),
                ..WindowOptions::default()
            };
            let window = cx.open_window(options, move |window, cx| {
                cx.new(|cx| {
                    let mut this = SettingsWindow::new(storage, Section::default(), window, cx);
                    if input_source::is_installed() {
                        this.guide_until_added(move || input_source::is_added(main_thread), cx);
                    }
                    this
                })
            });
            cx.spawn(async move |cx| match window.await {
                Ok(_) => cx.update(|cx| cx.activate(true)),
                Err(error) => {
                    log::error!("設定画面を開けない: {error:#}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
    Ok(())
}

/// 配色、キーの割り当て、メニューを登録する。
pub fn init(theme: Theme, cx: &mut App) {
    cx.set_global(theme);
    actions::init(cx);
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
}

/// 設定画面の最上位のビュー。
pub struct SettingsWindow {
    storage: Storage,
    preferences: Preferences,
    section: Section,
    words: Entity<WordList>,
    history: Entity<HistoryList>,
    /// 入力ソースに追加する手順を表示するかどうか。
    shows_input_source_guide: bool,
    /// 保存の失敗の説明。
    error: Option<SharedString>,
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
}

impl std::fmt::Debug for SettingsWindow {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SettingsWindow")
            .field("section", &self.section)
            .field("preferences", &self.preferences)
            .finish_non_exhaustive()
    }
}

impl SettingsWindow {
    /// 指定した分類を開いた画面を作る。
    pub fn new(
        storage: Storage,
        section: Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        theme::follow_appearance(window, cx).detach();
        // 入力メニューと入力の操作は、ファイルを変更する。
        cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.reload(cx);
            }
        })
        .detach();
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let mut this = Self {
            preferences: Preferences::default(),
            words: cx.new(|cx| WordList::new(storage.clone(), cx)),
            history: cx.new(|cx| HistoryList::new(storage.clone(), cx)),
            storage,
            section,
            shows_input_source_guide: false,
            error: None,
            focus_handle,
            scroll: ScrollHandle::new(),
        };
        this.reload(cx);
        this
    }

    /// 入力ソースに追加されるまで、追加の手順を表示する。
    pub fn guide_until_added(
        &mut self,
        is_added: impl Fn() -> bool + 'static,
        cx: &mut Context<Self>,
    ) {
        self.shows_input_source_guide = !is_added();
        cx.notify();
        if !self.shows_input_source_guide {
            return;
        }
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(INPUT_SOURCE_CHECK_INTERVAL)
                    .await;
                let is_added = is_added();
                let update = this.update(cx, |this, cx| {
                    if is_added {
                        this.shows_input_source_guide = false;
                        cx.notify();
                    }
                });
                // ウィンドウを閉じると、更新が失敗する。
                if is_added || update.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        match self.storage.preferences() {
            Ok(preferences) => {
                self.preferences = preferences;
                self.error = None;
            }
            Err(error) => self.error = Some(format!("設定を読み取れない: {error}").into()),
        }
        self.history.update(cx, HistoryList::reload);
        cx.notify();
    }

    fn change(&mut self, change: impl FnOnce(&mut Preferences), cx: &mut Context<Self>) {
        match self.storage.change_preferences(change) {
            Ok(changed) => {
                self.preferences = changed.value;
                self.error = None;
            }
            Err(error) => self.error = Some(format!("設定を保存できない: {error}").into()),
        }
        cx.notify();
    }

    /// 設定の値を変える処理を作る。
    fn setter<T: 'static>(
        cx: &Context<Self>,
        set: fn(&mut Preferences, T),
    ) -> impl Fn(T, &mut App) + Clone + 'static {
        let this = cx.weak_entity();
        move |value, cx| {
            // ウィンドウを閉じた後の操作は、結果を使わない。
            drop(this.update(cx, |this, cx| {
                this.change(|preferences| set(preferences, value), cx);
            }));
        }
    }

    fn sidebar(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let (selection, hover) = (theme.control, theme.hover);
        div()
            .flex_none()
            .w(SIDEBAR_WIDTH)
            .h_full()
            .pt(TITLE_BAR_HEIGHT)
            .px_2()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.border)
            .child(
                div()
                    .id("sections")
                    .role(Role::TabList)
                    .aria_label("設定の分類")
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .children(Section::ALL.map(|section| {
                        let is_selected = section == self.section;
                        control(section.title(), Role::Tab, section.title(), theme)
                            .aria_selected(is_selected)
                            .flex()
                            .items_center()
                            .gap_2()
                            .h(px(30.))
                            .px_2()
                            .rounded(px(7.))
                            .map(|this| {
                                if is_selected {
                                    this.bg(selection)
                                } else {
                                    this.hover(move |style| style.bg(hover))
                                }
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.section = section;
                                this.scroll.set_offset(point(px(0.), px(0.)));
                                cx.notify();
                            }))
                            .child(icon(
                                section.icon(),
                                if is_selected {
                                    theme.focus_ring
                                } else {
                                    theme.text_muted
                                },
                            ))
                            .child(section.title())
                    })),
            )
    }

    fn general(&self, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_4()
            .when(self.shows_input_source_guide, |this| {
                this.child(Self::input_source_guide(cx.theme()))
            })
            .child(self.input(cx))
    }

    fn input_source_guide(theme: &Theme) -> Div {
        card(theme)
            .border_color(theme.accent)
            .gap_3()
            .px_4()
            .py_3()
            .child(div().child(text!("入力ソースに Kasane を追加する")).child(
                caption(theme).child(text!(
                    "システム設定が確認を求めた場合は、「許可」を選ぶ。\
                         求めない場合は、次の手順で追加する。"
                )),
            ))
            .child(
                div().flex().flex_col().gap_1().children(
                    INPUT_SOURCE_STEPS
                        .into_iter()
                        .enumerate()
                        .map(|(index, step)| text!(id = ("step", index), step)),
                ),
            )
            .child(
                div().flex().child(
                    Button::new("keyboard-settings", "キーボードの設定を開く")
                        .primary()
                        .on_click(|_, _, cx| cx.open_url(input_source::KEYBOARD_SETTINGS)),
                ),
            )
    }

    fn input(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let input = self.preferences.input;
        card(theme)
            .child(setting_row(
                "ライブ変換",
                "入力の途中で、変換の結果を表示する。スペースキーを押さずに変換できる。",
                switch(
                    "ライブ変換",
                    input.live_conversion,
                    theme,
                    Self::setter(cx, |preferences, is_on| {
                        preferences.input.live_conversion = is_on;
                    }),
                ),
                theme,
            ))
            .child(divider(theme))
            .child(
                setting_row(
                    "自動確定",
                    "ライブ変換の表記が変わらなくなった文節を、文の先頭から確定する。",
                    radio_group(
                        "自動確定",
                        &[AutoCommit::Off, AutoCommit::Late, AutoCommit::Early],
                        input.auto_commit,
                        |value| match value {
                            AutoCommit::Off => "オフ",
                            AutoCommit::Late => "遅め",
                            AutoCommit::Early => "早め",
                        },
                        theme,
                        Self::setter(cx, |preferences, value| {
                            preferences.input.auto_commit = value;
                        }),
                    ),
                    theme,
                )
                .when(!input.live_conversion, |this| this.opacity(0.5)),
            )
            .child(divider(theme))
            .child(setting_row(
                "入力予測",
                "入力の続きを表示する。Tab キーで選び、Return キーで確定する。",
                switch(
                    "入力予測",
                    input.suggestions,
                    theme,
                    Self::setter(cx, |preferences, is_on| {
                        preferences.input.suggestions = is_on;
                    }),
                ),
                theme,
            ))
    }

    fn language_model(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let preferences = self.preferences;
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                card(theme)
                    .child(setting_row(
                        "AI 変換",
                        "この Mac で動く言語モデルを使い、文脈に合う変換を選ぶ。",
                        switch(
                            "AI 変換",
                            preferences.language_model,
                            theme,
                            Self::setter(cx, |preferences, is_on| {
                                preferences.language_model = is_on;
                            }),
                        ),
                        theme,
                    ))
                    .child(divider(theme))
                    .child(setting_row(
                        "入力欄の文章を参照",
                        "挿入位置の前にある最大 40 文字を、変換の手がかりに使う。",
                        switch(
                            "入力欄の文章を参照",
                            preferences.surrounding_text,
                            theme,
                            Self::setter(cx, |preferences, is_on| {
                                preferences.surrounding_text = is_on;
                            }),
                        ),
                        theme,
                    )),
            )
            .child(caption(theme).px_4().child(text!(
                "Kasane は通信の機能を持たない。入力した内容と変換の結果を、外部に送信しない。"
            )))
    }

    fn text_style(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let style = self.preferences.input.text_style;
        let width = |label, value, set: fn(&mut Preferences, Width)| {
            radio_group(
                label,
                &[Width::Half, Width::Full],
                value,
                |value| match value {
                    Width::Half => "半角",
                    Width::Full => "全角",
                },
                theme,
                Self::setter(cx, set),
            )
        };
        card(theme)
            .child(setting_row(
                "句読点",
                "「,」と「.」のキーで入力する記号。",
                radio_group(
                    "句読点",
                    &[
                        Punctuation::ToutenKuten,
                        Punctuation::CommaPeriod,
                        Punctuation::CommaKuten,
                        Punctuation::ToutenPeriod,
                    ],
                    style.punctuation,
                    |value| match value {
                        Punctuation::ToutenKuten => "、。",
                        Punctuation::CommaPeriod => "，．",
                        Punctuation::CommaKuten => "，。",
                        Punctuation::ToutenPeriod => "、．",
                    },
                    theme,
                    Self::setter(cx, |preferences, value| {
                        preferences.input.text_style.punctuation = value;
                    }),
                ),
                theme,
            ))
            .child(divider(theme))
            .child(setting_row(
                "数字",
                "変換しない時の数字の幅。",
                width("数字", style.digits, |preferences, value| {
                    preferences.input.text_style.digits = value;
                }),
                theme,
            ))
            .child(divider(theme))
            .child(setting_row(
                "記号",
                "句読点とかぎ括弧を除く記号の幅。",
                width("記号", style.symbols, |preferences, value| {
                    preferences.input.text_style.symbols = value;
                }),
                theme,
            ))
            .child(divider(theme))
            .child(setting_row(
                "スペース",
                "Shift キーを押しながら入力すると、もう一方の幅になる。",
                width(
                    "スペース",
                    self.preferences.input.space,
                    |preferences, value| {
                        preferences.input.space = value;
                    },
                ),
                theme,
            ))
    }

    fn learning(&self, cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_4()
            .child(card(theme).flex_none().child(setting_row(
                "変換を学習",
                "選んだ候補を記録し、次の変換で優先する。記録は、この Mac の中に保存する。",
                switch(
                    "変換を学習",
                    self.preferences.input.learning,
                    theme,
                    Self::setter(cx, |preferences, is_on| {
                        preferences.input.learning = is_on;
                    }),
                ),
                theme,
            )))
            .child(self.history.clone())
    }

    fn about(cx: &Context<Self>) -> Div {
        let theme = cx.theme();
        let licenses = bundle::input_method()
            .resourcePath()
            .map(|directory| std::path::Path::new(&directory.to_string()).join(LICENSES))
            .filter(|file| file.exists());
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .pt_8()
            .child(img(APP_ICON).size(px(112.)))
            .child(div().text_size(px(20.)).child(text!("Kasane")))
            .child(caption(theme).child(text!(format!("バージョン {VERSION}"))))
            .children(BUILD.map(|build| caption(theme).child(text!(build))))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .pt_4()
                    .child(
                        Button::new("website", "GitHub で開く")
                            .on_click(|_, _, cx| cx.open_url(REPOSITORY)),
                    )
                    .children(licenses.map(|file| {
                        Button::new("licenses", "ライセンス")
                            .on_click(move |_, _, cx| cx.open_with_system(&file))
                    })),
            )
            .child(caption(theme).pt_4().text_center().child(text!(
                "Mozc の辞書データと、言語モデル zenz-v3.2-small を使用する。"
            )))
    }
}

impl Render for SettingsWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let content = match self.section {
            Section::General => self.general(cx).into_any_element(),
            Section::LanguageModel => self.language_model(cx).into_any_element(),
            Section::TextStyle => self.text_style(cx).into_any_element(),
            Section::Words => self.words.clone().into_any_element(),
            Section::History => self.learning(cx).into_any_element(),
            Section::About => Self::about(cx).into_any_element(),
        };
        // 一覧がある分類では、一覧だけをスクロールする。
        let has_list = matches!(self.section, Section::Words | Section::History);
        div()
            .key_context(WINDOW_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &FocusNextControl, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPreviousControl, window, cx| window.focus_prev(cx))
            .flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.text)
            .text_size(px(13.))
            .line_height(relative(1.45))
            .child(self.sidebar(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .h(TITLE_BAR_HEIGHT)
                            .px_6()
                            .text_size(px(15.))
                            .child(text!(self.section.title())),
                    )
                    .children(self.error.clone().map(|error| {
                        div()
                            .px_6()
                            .pb_2()
                            .text_color(theme.critical)
                            .child(text!(error))
                    }))
                    .child(
                        div()
                            .id("content")
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_h_0()
                            .px_6()
                            .pb_6()
                            .when(!has_list, |this| {
                                this.overflow_y_scroll().track_scroll(&self.scroll)
                            })
                            .child(content),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use gpui::{KeyUpEvent, Keystroke, TestAppContext, VisualTestContext};

    use super::*;

    fn open(
        section: Section,
        cx: &mut TestAppContext,
    ) -> (
        tempfile::TempDir,
        Storage,
        Entity<SettingsWindow>,
        &mut VisualTestContext,
    ) {
        let directory = tempfile::tempdir().unwrap();
        let storage = Storage::new(directory.path().to_owned());
        cx.update(|cx| init(Theme::light(), cx));
        let (window, cx) = {
            let storage = storage.clone();
            cx.add_window_view(|window, cx| SettingsWindow::new(storage, section, window, cx))
        };
        (directory, storage, window, cx)
    }

    #[gpui::test]
    fn saves_a_changed_setting(cx: &mut TestAppContext) {
        let (_directory, storage, _window, cx) = open(Section::General, cx);
        assert!(storage.preferences().unwrap().input.live_conversion);
        // 6 つの分類の次に、最初のスイッチがある。
        for _ in 0..=Section::ALL.len() {
            cx.simulate_keystrokes("tab");
        }
        cx.simulate_keystrokes("space");
        // クリックは、キーを離した時に成立する。
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("space").unwrap(),
        });
        assert!(!storage.preferences().unwrap().input.live_conversion);
    }

    #[gpui::test]
    fn reads_settings_changed_by_the_input_menu(cx: &mut TestAppContext) {
        let (_directory, storage, window, cx) = open(Section::LanguageModel, cx);
        storage
            .change_preferences(|preferences| preferences.language_model = false)
            .unwrap();
        // 画面を読み直す前に変更しても、他の変更を上書きしない。
        window.update(cx, |window, cx| {
            window.change(|preferences| preferences.surrounding_text = false, cx);
        });
        let expected = Preferences {
            language_model: false,
            surrounding_text: false,
            ..Preferences::default()
        };
        window.read_with(cx, |window, _| assert_eq!(window.preferences, expected));
        assert_eq!(storage.preferences().unwrap(), expected);
    }

    #[gpui::test]
    fn guides_until_the_input_source_is_added(cx: &mut TestAppContext) {
        let (_directory, _storage, window, cx) = open(Section::General, cx);
        let is_added = Rc::new(Cell::new(false));
        window.update(cx, |window, cx| {
            let is_added = is_added.clone();
            window.guide_until_added(move || is_added.get(), cx);
        });
        for expected in [true, false] {
            is_added.set(!expected);
            cx.executor().advance_clock(INPUT_SOURCE_CHECK_INTERVAL);
            cx.run_until_parked();
            window.read_with(cx, |window, _| {
                assert_eq!(window.shows_input_source_guide, expected);
            });
        }
    }

    #[gpui::test]
    fn draws_all_sections(cx: &mut TestAppContext) {
        let (_directory, _storage, window, cx) = open(Section::General, cx);
        for section in Section::ALL {
            window.update(cx, |window, cx| {
                window.section = section;
                cx.notify();
            });
            cx.run_until_parked();
        }
    }
}
