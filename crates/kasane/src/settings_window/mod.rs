//! 設定画面のアプリ。
//!
//! 入力メソッドのプロセスは、Dock とメニューバーに表示されない。設定画面を別のアプリに
//! 分けることで、通常のアプリと同じ操作で切り替えと終了ができる。変更はファイルに保存し、
//! 入力メソッドは次の入力の始めに読み直す。

mod actions;
mod history_list;
mod import;
mod input_source_guide;
mod notice;
mod romaji_list;
mod word_list;

use std::{io, mem, time::Duration};

use gpui_kit::{
    App, AppContext as _, Context, Div, Entity, FocusHandle, FontWeight, KeyDownEvent, Pixels,
    Render, Role, ScrollHandle, SharedString, Size, TitlebarOptions, Window, WindowBounds,
    WindowOptions, div, img, point, prelude::*, px, relative, size, text,
};
use kasane_engine::{
    composition::{Punctuation, Width},
    session::{AutoCommit, InputStyle},
};
use objc2_app_kit::NSApplication;
use objc2_foundation::MainThreadMarker;
use serde::{Deserialize, Serialize};

pub use self::input_source_guide::InputSourceMonitor;
use self::{
    actions::{
        CloseWindow, Find, FocusNextControl, FocusPreviousControl, Minimize, ShowAbout,
        ToggleFullScreen, WINDOW_CONTEXT, Zoom,
    },
    history_list::HistoryList,
    input_source_guide::{Guide, Stage},
    notice::{Kind, Notice, STORAGE, failure},
    romaji_list::RomajiList,
    word_list::WordList,
};
use crate::{
    VERSION, accessibility,
    assets::{APP_ICON, Assets, Icon},
    bundle,
    input_source::{self, DEFAULT_LAYOUT, KeyboardLayout},
    storage::{CandidateSize, Preferences, Storage},
    theme::{self, ActiveTheme as _, Theme},
    ui::{
        components::{
            Button, Choice, ListedChoice, caption, card, divider, focus_ring, icon, index_for_key,
            listed_radio_group, pointer_control, radio_group, setting_row, switch,
        },
        text_input::{Redo, Undo},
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
/// 最小の大きさ。すべての分類の部品が、スクロールせずに収まる。
pub const MIN_WINDOW_SIZE: Size<Pixels> = size(px(680.), px(560.));

const SIDEBAR_WIDTH: Pixels = px(184.);
/// キー配列の選択肢の幅の上限。配列の数に上限がないため、説明の幅を残して折り返す。
const LAYOUTS_MAX_WIDTH: Pixels = px(220.);
/// ウィンドウのボタンがある領域の高さ。
const TITLE_BAR_HEIGHT: Pixels = px(52.);

/// 許可を求めるシステム設定の起動を確かめる間隔と回数。
const PERMISSION_CHECK_INTERVAL: Duration = Duration::from_millis(500);
const PERMISSION_CHECKS: usize = 40;

/// 設定の分類。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    /// 入力の操作
    #[default]
    General,
    /// 言語モデル
    LanguageModel,
    /// 記号と数字の表記
    TextStyle,
    /// ローマ字の追加の割り当て
    Romaji,
    /// ユーザー辞書
    Words,
    /// 学習履歴
    History,
    /// 版とライセンス
    About,
}

impl Section {
    /// 表示する順の一覧。
    pub const ALL: [Self; 7] = [
        Self::General,
        Self::LanguageModel,
        Self::TextStyle,
        Self::Romaji,
        Self::Words,
        Self::History,
        Self::About,
    ];

    const fn title(self) -> &'static str {
        match self {
            Self::General => "入力",
            Self::LanguageModel => "AI 変換",
            Self::TextStyle => "表記",
            Self::Romaji => "ローマ字",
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
            Self::Romaji => Icon::Arrows,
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
    actions::disable_automatic_full_screen_item();
    gpui_kit::application()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            init(Theme::for_system(cx.window_appearance()), cx);
            cx.set_reduce_motion(accessibility::reduces_motion());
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
            let needs_guide = input_source::is_installed() && !input_source::is_added(main_thread);
            let window = gpui_kit::open_window(options, cx, move |window, cx| {
                cx.new(|cx| {
                    // 追加の手順は、最初の分類に表示する。
                    let section = if needs_guide {
                        Section::default()
                    } else {
                        storage
                            .preferences()
                            .map_or_else(|_| Section::default(), |preferences| preferences.section)
                    };
                    let mut this = SettingsWindow::new(storage, section, window, cx);
                    this.set_layout_source(
                        move |selected| input_source::latin_layouts(selected, main_thread),
                        cx,
                    );
                    if needs_guide {
                        this.guide_until_added(InputSourceMonitor::for_system(main_thread), cx);
                    }
                    this
                })
            });
            cx.spawn(async move |cx| match window.await {
                Ok(_) => cx.update(|cx| {
                    cx.activate(true);
                    if needs_guide {
                        show_permission_request(main_thread, cx);
                    }
                }),
                Err(error) => {
                    log::error!("設定画面を開けない: {error:#}");
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
    Ok(())
}

/// システム設定が許可を求める場合に、設定画面より手前に表示する。
///
/// システム設定の起動と、設定画面を手前に表示する処理は、どちらが先に終わるかが決まっていない。
/// 設定画面が手前にある間は、依頼を繰り返す。
fn show_permission_request(main_thread: MainThreadMarker, cx: &App) {
    cx.spawn(async move |cx| {
        let app = NSApplication::sharedApplication(main_thread);
        let mut is_requested = false;
        for _ in 0..PERMISSION_CHECKS {
            let is_active = app.isActive();
            if input_source::is_added(main_thread) || (is_requested && !is_active) {
                break;
            }
            is_requested |= is_active && input_source::show_permission_request(main_thread);
            cx.background_executor()
                .timer(PERMISSION_CHECK_INTERVAL)
                .await;
        }
    })
    .detach();
}

/// 部品、配色、キーの割り当て、メニューを登録する。
///
/// 入力メソッドのプロセスは、部品を使わないため、呼び出さない。
pub fn init(theme: Theme, cx: &mut App) {
    gpui_kit::init(cx);
    theme::init(theme, cx);
    actions::init(cx);
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
}

/// 選べるキー配列を調べる関数。選択している配列の識別子を渡す。
type LayoutSource = Box<dyn Fn(&str) -> Vec<KeyboardLayout>>;

/// 設定画面の最上位のビュー。
pub struct SettingsWindow {
    storage: Storage,
    preferences: Preferences,
    section: Section,
    layout_source: LayoutSource,
    /// 選べるキー配列。先頭は既定の配列である。
    layouts: Vec<KeyboardLayout>,
    romaji: Entity<RomajiList>,
    words: Entity<WordList>,
    history: Entity<HistoryList>,
    /// 入力ソースに追加する手順の案内。
    guide: Option<Guide>,
    /// 追加の完了を、まだ読み上げていないかどうか。
    awaits_announcement: bool,
    /// 設定の読み書きの失敗の説明。
    error: Option<Notice>,
    /// 入力メソッドが、言語モデルを読み込めなかったかどうか。
    has_model_error: bool,
    focus_handle: FocusHandle,
    sidebar_focus: FocusHandle,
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
                theme::refresh(window.appearance(), cx);
                this.reload(cx);
                this.announce_addition();
            }
            theme::apply(window, cx);
        })
        .detach();
        cx.observe_global_in::<Theme>(window, |_, window, cx| theme::apply(window, cx))
            .detach();
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        // 操作の対象の部品が画面から消えると、ウィンドウのキーの割り当ても働かなくなる。
        cx.on_focus_lost(window, |this, window, cx| {
            this.sidebar_focus.focus(window, cx);
        })
        .detach();
        window.set_window_title(section.title());
        let mut this = Self {
            preferences: Preferences::default(),
            romaji: cx.new(|cx| RomajiList::new(storage.clone(), window, cx)),
            words: cx.new(|cx| WordList::new(storage.clone(), window, cx)),
            history: cx.new(|cx| HistoryList::new(storage.clone(), cx)),
            storage,
            section,
            layout_source: Box::new(|_| vec![KeyboardLayout::default()]),
            layouts: Vec::new(),
            guide: None,
            awaits_announcement: false,
            error: None,
            has_model_error: false,
            focus_handle,
            sidebar_focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
        };
        this.reload(cx);
        this
    }

    /// 選べるキー配列を調べる方法を設定する。設定しない場合は、既定の配列だけを選べる。
    pub fn set_layout_source(
        &mut self,
        source: impl Fn(&str) -> Vec<KeyboardLayout> + 'static,
        cx: &mut Context<Self>,
    ) {
        self.layout_source = Box::new(source);
        self.reload(cx);
    }

    /// 入力ソースに追加されるまで追加の手順を表示し、追加された後は次の操作を表示する。
    pub fn guide_until_added(&mut self, monitor: InputSourceMonitor, cx: &mut Context<Self>) {
        if (monitor.is_added)() {
            return;
        }
        self.guide = Some(Guide {
            stage: Stage::Adding,
            // 許可を求める版では、許可を選ぶと追加が終わる。手順は、利用者が求めた時に表示する。
            uses_panel: !monitor.asks_for_permission,
        });
        cx.notify();
        cx.spawn(async move |this, cx| input_source_guide::follow(this, monitor, cx).await)
            .detach();
    }

    /// 案内の段階を進め、現在の案内を返す。案内を閉じた後は `None` を返す。
    fn update_guide(&mut self, is_added: bool, cx: &mut Context<Self>) -> Option<Guide> {
        let guide = self.guide.as_mut()?;
        if is_added && guide.stage == Stage::Adding {
            *guide = Guide {
                stage: Stage::Added,
                uses_panel: true,
            };
            self.awaits_announcement = true;
            // 利用者が追加した時は、システム設定が手前にある。
            if MainThreadMarker::new().is_some_and(accessibility::can_announce) {
                self.announce_addition();
            }
            cx.notify();
        }
        self.guide
    }

    /// 追加の完了の読み上げを、1 回だけ依頼する。
    fn announce_addition(&mut self) {
        if mem::take(&mut self.awaits_announcement)
            && let Some(main_thread) = MainThreadMarker::new()
        {
            accessibility::announce(&input_source_guide::announcement(), main_thread);
        }
    }

    /// システム設定が手前にある間に、案内のパネルを表示するかどうかを変える。
    const fn set_guide_panel(&mut self, uses_panel: bool) {
        if let Some(guide) = &mut self.guide {
            guide.uses_panel = uses_panel;
        }
    }

    fn close_guide(&mut self, cx: &mut Context<Self>) {
        self.guide = None;
        cx.notify();
    }

    fn reload(&mut self, cx: &mut Context<Self>) {
        match self.storage.preferences() {
            Ok(preferences) => {
                self.preferences = preferences;
                self.error = None;
            }
            Err(error) => self.report("設定を読み取れない", &error),
        }
        // 利用者は、設定画面を開いたまま、システム設定で配列を追加できる。
        self.layouts = (self.layout_source)(&self.preferences.keyboard_layout);
        self.has_model_error = self.storage.has_model_error();
        self.history.update(cx, HistoryList::reload);
        cx.notify();
    }

    fn change(&mut self, change: impl FnOnce(&mut Preferences), cx: &mut Context<Self>) {
        match self.storage.change_preferences(change) {
            Ok(changed) => {
                self.preferences = changed.value;
                self.error = None;
            }
            Err(error) => self.report("設定を保存できない", &error),
        }
        cx.notify();
    }

    fn report(&mut self, action: &str, error: &io::Error) {
        self.error = Some(Notice::new(Kind::Error, failure(action, STORAGE, error)));
    }

    /// 分類を表示し、次に開く時のために記録する。
    fn select(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        if section == self.section {
            return;
        }
        self.section = section;
        self.scroll.set_offset(point(px(0.), px(0.)));
        window.set_window_title(section.title());
        // 記録の失敗は、設定に影響しない。
        if let Err(error) = self
            .storage
            .change_preferences(|preferences| preferences.section = section)
        {
            log::warn!("表示した分類を保存できない: {error}");
        }
        cx.notify();
    }

    fn on_sidebar_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selected = Section::ALL
            .iter()
            .position(|&section| section == self.section);
        let next = index_for_key(&event.keystroke, selected, Section::ALL.len());
        if let Some(&section) = next.and_then(|index| Section::ALL.get(index)) {
            self.select(section, window, cx);
        }
    }

    /// 表示している一覧に、取り消せる変更とやり直せる変更があるかどうかを返す。
    fn can_undo_and_redo(&self, cx: &App) -> (bool, bool) {
        match self.section {
            Section::Romaji => {
                let romaji = self.romaji.read(cx);
                (romaji.can_undo(), romaji.can_redo())
            }
            Section::Words => {
                let words = self.words.read(cx);
                (words.can_undo(), words.can_redo())
            }
            Section::History => {
                let history = self.history.read(cx);
                (history.can_undo(), history.can_redo())
            }
            _ => (false, false),
        }
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        match self.section {
            Section::Romaji => self.romaji.update(cx, |list, cx| list.undo(window, cx)),
            Section::Words => self.words.update(cx, |words, cx| words.undo(window, cx)),
            Section::History => self.history.update(cx, HistoryList::undo),
            _ => {}
        }
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        match self.section {
            Section::Romaji => self.romaji.update(cx, |list, cx| list.redo(window, cx)),
            Section::Words => self.words.update(cx, |words, cx| words.redo(window, cx)),
            Section::History => self.history.update(cx, HistoryList::redo),
            _ => {}
        }
    }

    /// 一覧の検索を始める。
    fn find(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        match self.section {
            Section::Words => self
                .words
                .update(cx, |words, cx| words.focus_search(window, cx)),
            Section::History => self
                .history
                .update(cx, |history, cx| history.focus_search(window, cx)),
            _ => {}
        }
    }

    /// 言語モデルを使う設定であり、読み込めない場合に `true` を返す。
    const fn shows_model_error(&self) -> bool {
        self.preferences.language_model && self.has_model_error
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

    fn sidebar(&self, window: &Window, cx: &Context<Self>) -> Div {
        let theme = &*theme::for_window(window, cx);
        let (ring_color, background) = (theme.focus_ring, theme.sidebar);
        // システム設定と同じく、ウィンドウが手前にある間は、選択を強調する。
        let (selection, selected_text, selected_mark) = if window.is_window_active() {
            (theme.accent, theme.on_accent, theme.on_accent)
        } else {
            (theme.selection, theme.text, theme.critical)
        };
        div()
            .flex_none()
            .w(SIDEBAR_WIDTH)
            .h_full()
            .pt(TITLE_BAR_HEIGHT)
            .px_2()
            .bg(background)
            .border_r_1()
            .border_color(theme.border)
            .child(
                div()
                    .id("sections")
                    .role(Role::TabList)
                    .aria_label("設定の分類")
                    .track_focus(&self.sidebar_focus)
                    .on_key_down(cx.listener(Self::on_sidebar_key))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(gpui_kit::transparent_black())
                    .focus_visible(move |style| focus_ring(style, ring_color, background))
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .children(Section::ALL.map(|section| {
                        let is_selected = section == self.section;
                        let has_error =
                            section == Section::LanguageModel && self.shows_model_error();
                        let label = if has_error {
                            format!("{}、エラーあり", section.title()).into()
                        } else {
                            SharedString::from(section.title())
                        };
                        pointer_control(section.title(), Role::Tab, label)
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
                                        .text_color(selected_text)
                                        .aria_active_descendant()
                                } else {
                                    this
                                }
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select(section, window, cx);
                            }))
                            .child(icon(
                                section.icon(),
                                if is_selected {
                                    selected_text
                                } else {
                                    theme.text_muted
                                },
                            ))
                            .child(section.title())
                            .when(has_error, |this| {
                                let color = if is_selected {
                                    selected_mark
                                } else {
                                    theme.critical
                                };
                                this.child(div().ml_auto().size(px(7.)).rounded_full().bg(color))
                            })
                    })),
            )
    }

    fn general(&self, window: &Window, cx: &Context<Self>) -> Div {
        let theme = &*theme::for_window(window, cx);
        div()
            .flex()
            .flex_col()
            .gap_4()
            .children(
                self.guide
                    .map(|guide| input_source_guide::guide_card(guide.stage, theme, cx)),
            )
            .child(self.input(theme, cx))
    }

    fn input(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let input = self.preferences.input;
        card(theme)
            .child(self.input_style(theme, cx))
            .child(divider(theme))
            .child(setting_row(
                "ライブ変換",
                "入力の途中で、スペースキーを押さずに変換する。",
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
                // 使えない間も、説明が理由を示す。
                setting_row(
                    "自動確定",
                    match input.auto_commit.threshold() {
                        _ if !input.live_conversion => "ライブ変換がオンの時に使える。".into(),
                        None => "変わらなくなった文節を、文の先頭から確定する。".into(),
                        Some(count) => {
                            format!("先頭の文節が、{count} 回続けて同じ変換になると確定する。")
                        }
                    },
                    radio_group(
                        Choice {
                            label: "自動確定",
                            options: &[AutoCommit::Off, AutoCommit::Late, AutoCommit::Early],
                            selected: input.auto_commit,
                            option_label: |value| match value {
                                AutoCommit::Off => "オフ",
                                AutoCommit::Late => "遅め",
                                AutoCommit::Early => "早め",
                            },
                            is_enabled: input.live_conversion,
                        },
                        theme,
                        Self::setter(cx, |preferences, value| {
                            preferences.input.auto_commit = value;
                        }),
                    ),
                    theme,
                ),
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
            .child(divider(theme))
            .child(setting_row(
                "候補の文字の大きさ",
                "候補と予測の一覧に使う。",
                radio_group(
                    Choice {
                        label: "候補の文字の大きさ",
                        options: &[
                            CandidateSize::Small,
                            CandidateSize::Medium,
                            CandidateSize::Large,
                        ],
                        selected: self.preferences.candidate_size,
                        option_label: |value| match value {
                            CandidateSize::Small => "小",
                            CandidateSize::Medium => "中",
                            CandidateSize::Large => "大",
                        },
                        is_enabled: true,
                    },
                    theme,
                    Self::setter(cx, |preferences, value| {
                        preferences.candidate_size = value;
                    }),
                ),
                theme,
            ))
            .child(divider(theme))
            .child(self.keyboard_layout(theme, cx))
    }

    fn input_style(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let selected = self.preferences.input.input_style;
        setting_row(
            "入力の方式",
            match selected {
                InputStyle::Romaji => "英字の綴りで、かなを入力する。",
                InputStyle::Kana => "JIS 配列のかなの位置で、かなを入力する。",
            },
            radio_group(
                Choice {
                    label: "入力の方式",
                    options: &[InputStyle::Romaji, InputStyle::Kana],
                    selected,
                    option_label: |value| match value {
                        InputStyle::Romaji => "ローマ字入力",
                        InputStyle::Kana => "かな入力",
                    },
                    is_enabled: true,
                },
                theme,
                Self::setter(cx, |preferences, value| {
                    preferences.input.input_style = value;
                }),
            ),
            theme,
        )
    }

    fn keyboard_layout(&self, theme: &Theme, cx: &Context<Self>) -> Div {
        let options: Vec<(String, SharedString)> = self
            .layouts
            .iter()
            .map(|layout| (layout.identifier.clone(), layout.name.clone().into()))
            .collect();
        // Mac にない配列を選んでいる間、入力メソッドは既定の配列を使う。
        let selected = &self.preferences.keyboard_layout;
        let selected = if options.iter().any(|(option, _)| option == selected) {
            selected.clone()
        } else {
            DEFAULT_LAYOUT.to_owned()
        };
        setting_row(
            "キー配列",
            "入力に使う配列。システム設定で入力ソースに追加した、英字の配列から選ぶ。",
            listed_radio_group(
                ListedChoice {
                    label: "キー配列",
                    options,
                    selected,
                    is_enabled: true,
                },
                theme,
                Self::setter(cx, |preferences, value| {
                    preferences.keyboard_layout = value;
                }),
            )
            .max_w(LAYOUTS_MAX_WIDTH),
            theme,
        )
    }

    fn language_model(&self, window: &Window, cx: &Context<Self>) -> Div {
        let theme = &*theme::for_window(window, cx);
        let preferences = &self.preferences;
        div()
            .flex()
            .flex_col()
            .gap_3()
            .when(self.shows_model_error(), |this| {
                this.child(
                    card(theme)
                        .border_color(theme.critical)
                        .px_4()
                        .py_3()
                        .child(text!(
                            "言語モデルを読み込めないため、辞書だけで変換している。\
                         Kasane をもう一度インストールする。"
                        )),
                )
            })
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

    fn text_style(&self, window: &Window, cx: &Context<Self>) -> Div {
        let theme = &*theme::for_window(window, cx);
        let style = self.preferences.input.text_style;
        let width = |label, value, set: fn(&mut Preferences, Width)| {
            radio_group(
                Choice {
                    label,
                    options: &[Width::Half, Width::Full],
                    selected: value,
                    option_label: |value| match value {
                        Width::Half => "半角",
                        Width::Full => "全角",
                    },
                    is_enabled: true,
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
                    Choice {
                        label: "句読点",
                        options: &[
                            Punctuation::ToutenKuten,
                            Punctuation::CommaPeriod,
                            Punctuation::CommaKuten,
                            Punctuation::ToutenPeriod,
                        ],
                        selected: style.punctuation,
                        option_label: |value| match value {
                            Punctuation::ToutenKuten => "、。",
                            Punctuation::CommaPeriod => "，．",
                            Punctuation::CommaKuten => "，。",
                            Punctuation::ToutenPeriod => "、．",
                        },
                        is_enabled: true,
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

    fn romaji(&self, cx: &Context<Self>) -> Div {
        let note = match self.preferences.input.input_style {
            InputStyle::Romaji => "追加した割り当てを、既定の割り当てより優先する。",
            InputStyle::Kana => {
                "「入力の方式」がかな入力であるため、追加した割り当てを使っていない。"
            }
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .gap_3()
            .child(caption(cx.theme()).flex_none().child(text!(note)))
            .child(self.romaji.clone())
    }

    fn learning(&self, window: &Window, cx: &Context<Self>) -> Div {
        let theme = &*theme::for_window(window, cx);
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (can_undo, can_redo) = self.can_undo_and_redo(cx);
        let content = match self.section {
            Section::General => self.general(window, cx).into_any_element(),
            Section::LanguageModel => self.language_model(window, cx).into_any_element(),
            Section::TextStyle => self.text_style(window, cx).into_any_element(),
            Section::Romaji => self.romaji(cx).into_any_element(),
            Section::Words => self.words.clone().into_any_element(),
            Section::History => self.learning(window, cx).into_any_element(),
            Section::About => Self::about(cx).into_any_element(),
        };
        // 一覧がある分類では、一覧だけをスクロールする。
        let has_search = matches!(self.section, Section::Words | Section::History);
        let has_list = has_search || self.section == Section::Romaji;
        div()
            .key_context(WINDOW_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .on_action(|_: &ToggleFullScreen, window, _| window.toggle_fullscreen())
            .on_action(|_: &FocusNextControl, window, cx| window.focus_next(cx))
            .on_action(|_: &FocusPreviousControl, window, cx| window.focus_prev(cx))
            .on_action(cx.listener(|this, _: &ShowAbout, window, cx| {
                this.select(Section::About, window, cx);
            }))
            // 取り消せない時は処理を登録しない。メニューの項目が無効になる。
            .when(can_undo, |this| this.on_action(cx.listener(Self::undo)))
            .when(can_redo, |this| this.on_action(cx.listener(Self::redo)))
            .when(has_search, |this| this.on_action(cx.listener(Self::find)))
            .flex()
            .size_full()
            .bg(theme.background)
            .text_color(theme.text)
            .text_size(px(13.))
            .line_height(relative(1.45))
            .child(self.sidebar(window, cx))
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
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(text!(self.section.title())),
                    )
                    .children(
                        self.error
                            .as_ref()
                            .map(|error| error.text(theme).px_6().pb_2()),
                    )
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

    use gpui_kit::{KeyUpEvent, Keystroke, TestAppContext, VisualTestContext};
    use kasane_engine::{
        history::History,
        user_dictionary::{UserWord, WordClass},
    };

    use super::{actions::Cancel, *};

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

    #[gpui_kit::test]
    fn saves_a_changed_setting(cx: &mut TestAppContext) {
        let (_directory, storage, _window, cx) = open(Section::General, cx);
        assert!(storage.preferences().unwrap().input.live_conversion);
        // 分類の一覧の次に、入力の方式がある。
        cx.simulate_keystrokes("tab tab right");
        let input = storage.preferences().unwrap().input;
        assert_eq!(input.input_style, InputStyle::Kana);
        // 次に、最初のスイッチがある。
        cx.simulate_keystrokes("tab space");
        // クリックは、キーを離した時に成立する。
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("space").unwrap(),
        });
        assert!(!storage.preferences().unwrap().input.live_conversion);

        // ライブ変換がオフの時は、自動確定を飛ばし、入力予測に移る。
        cx.simulate_keystrokes("tab tab right");
        let preferences = storage.preferences().unwrap();
        assert_eq!(preferences.input.auto_commit, AutoCommit::Off);
        assert_eq!(preferences.candidate_size, CandidateSize::Large);
    }

    #[gpui_kit::test]
    fn chooses_a_keyboard_layout(cx: &mut TestAppContext) {
        const DVORAK: &str = "com.apple.keylayout.Dvorak";
        let (_directory, storage, window, cx) = open(Section::General, cx);
        let dvorak = KeyboardLayout {
            identifier: DVORAK.to_owned(),
            name: "Dvorak".to_owned(),
        };
        window.update(cx, |window, cx| {
            window.set_layout_source(move |_| vec![KeyboardLayout::default(), dvorak.clone()], cx);
        });
        // 分類の一覧と 5 つの設定の次に、キー配列がある。
        cx.simulate_keystrokes("tab tab tab tab tab tab tab right");
        assert_eq!(storage.preferences().unwrap().keyboard_layout, DVORAK);
        cx.simulate_keystrokes("left");
        let layout = storage.preferences().unwrap().keyboard_layout;
        assert_eq!(layout, DEFAULT_LAYOUT);
    }

    #[gpui_kit::test]
    fn opens_the_last_section_again(cx: &mut TestAppContext) {
        let (_directory, storage, window, cx) = open(Section::General, cx);
        cx.simulate_keystrokes("tab down down down down");
        window.read_with(cx, |window, _| assert_eq!(window.section, Section::Words));
        assert_eq!(storage.preferences().unwrap().section, Section::Words);
        assert_eq!(cx.window_title().as_deref(), Some("ユーザー辞書"));
        cx.dispatch_action(ShowAbout);
        window.read_with(cx, |window, _| assert_eq!(window.section, Section::About));
    }

    #[gpui_kit::test]
    fn undoes_changes_from_the_menu(cx: &mut TestAppContext) {
        let (_directory, storage, window, cx) = open(Section::Words, cx);
        let words = || storage.user_dictionary().unwrap().words().len();
        let is_available = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.is_action_available(&Undo, cx))
        };
        assert!(!is_available(cx));
        // 分類の一覧の次に、読みと単語の入力欄がある。
        cx.simulate_keystrokes("tab tab");
        cx.simulate_input("そら");
        cx.simulate_keystrokes("tab");
        cx.simulate_input("空");
        cx.simulate_keystrokes("enter");
        assert_eq!(words(), 1);
        assert!(is_available(cx));
        cx.dispatch_action(Undo);
        assert_eq!(words(), 0);
        assert!(!is_available(cx));
        cx.simulate_keystrokes("shift-cmd-z");
        assert_eq!(words(), 1);
        window.read_with(cx, |window, _| assert_eq!(window.section, Section::Words));
    }

    #[gpui_kit::test]
    fn keeps_the_keyboard_working_when_the_focused_control_disappears(cx: &mut TestAppContext) {
        let (_directory, storage, window, cx) = open(Section::Words, cx);
        let word = UserWord::new("かさね", "襲", WordClass::Noun).unwrap();
        storage
            .change_user_dictionary(|dictionary| assert!(dictionary.add(word)))
            .unwrap();
        let is_available = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.is_action_available(&CloseWindow, cx))
        };
        let select = |section, cx: &mut VisualTestContext| {
            window.update_in(cx, |this, window, cx| this.select(section, window, cx));
        };
        // 読みの入力欄を操作している間に、分類をクリックで変える。
        cx.simulate_keystrokes("tab tab");
        select(Section::General, cx);
        assert!(is_available(cx));
        cx.simulate_keystrokes("down");
        window.read_with(cx, |window, _| {
            assert_eq!(window.section, Section::LanguageModel);
        });

        // メニューから、別の分類を開く。
        select(Section::Words, cx);
        cx.simulate_keystrokes("cmd-f");
        cx.dispatch_action(ShowAbout);
        assert!(is_available(cx));
    }

    #[gpui_kit::test]
    fn leaves_the_form_from_the_list(cx: &mut TestAppContext) {
        let (_directory, storage, window, cx) = open(Section::Words, cx);
        cx.simulate_keystrokes("tab tab");
        cx.simulate_input("かさね");
        cx.simulate_keystrokes("tab");
        cx.simulate_input("襲");
        cx.simulate_keystrokes("enter tab tab tab tab tab tab tab down enter");
        let is_available = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            cx.update(|window, cx| window.is_action_available(&Cancel, cx))
        };
        assert!(is_available(cx));
        // 編集している間に、検索の入力欄から中止する。
        cx.simulate_keystrokes("cmd-f escape");
        assert!(!is_available(cx));
        cx.simulate_keystrokes("backspace");
        assert!(storage.user_dictionary().unwrap().words().is_empty());
        window.read_with(cx, |window, _| assert_eq!(window.section, Section::Words));
    }

    #[gpui_kit::test]
    fn moves_to_the_list_after_using_a_button_that_disappears(cx: &mut TestAppContext) {
        let (_directory, storage, window, cx) = open(Section::Words, cx);
        // 登録と削除の後に、「元に戻す」をキーボードで押す。
        cx.simulate_keystrokes("tab tab");
        cx.simulate_input("かさね");
        cx.simulate_keystrokes("tab");
        cx.simulate_input("襲");
        cx.simulate_keystrokes("enter tab tab tab tab tab tab tab down backspace");
        assert!(storage.user_dictionary().unwrap().words().is_empty());
        cx.simulate_keystrokes("tab enter");
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
        });
        assert_eq!(storage.user_dictionary().unwrap().words().len(), 1);
        // 一覧が操作の対象であるため、もう一度削除できる。
        cx.simulate_keystrokes("down backspace");
        assert!(storage.user_dictionary().unwrap().words().is_empty());

        let history = r#"{"reading":"あい","surface":"藍","count":1,"last_used":1,"is_selected":true,"is_phrase":false}"#;
        storage
            .change_history(|entries| *entries = History::from_json_lines(history))
            .unwrap();
        window.update_in(cx, |window, inner, cx| {
            window.select(Section::History, inner, cx);
            window.reload(cx);
        });
        // 検索の次に、「すべて削除…」がある。
        cx.simulate_keystrokes("cmd-f tab enter");
        cx.simulate_event(KeyUpEvent {
            keystroke: Keystroke::parse("enter").unwrap(),
        });
        cx.simulate_prompt_answer("すべて削除");
        cx.run_until_parked();
        assert!(storage.history().unwrap().is_empty());
        assert!(cx.update(|window, cx| window.is_action_available(&CloseWindow, cx)));
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(storage.history().unwrap().len(), 1);

        // 検索の語があれば、Esc キーで消す。
        cx.simulate_keystrokes("cmd-f x escape");
        cx.simulate_keystrokes("tab tab down backspace");
        assert!(storage.history().unwrap().is_empty());
    }

    #[gpui_kit::test]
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

    #[gpui_kit::test]
    fn guides_until_the_input_source_is_added(cx: &mut TestAppContext) {
        let (_directory, _storage, window, cx) = open(Section::General, cx);
        let [is_added, is_covered] = [(); 2].map(|()| Rc::new(Cell::new(false)));
        window.update(cx, |window, cx| {
            let (is_added, is_covered) = (is_added.clone(), is_covered.clone());
            let monitor = InputSourceMonitor {
                is_added: Box::new(move || is_added.get()),
                is_covered: Box::new(move || is_covered.get()),
                asks_for_permission: false,
            };
            window.guide_until_added(monitor, cx);
        });
        // 案内の段階と、開いているウィンドウの数を返す。
        let state = |cx: &mut VisualTestContext| {
            cx.executor()
                .advance_clock(input_source_guide::CHECK_INTERVAL);
            cx.run_until_parked();
            let stage = window.read_with(cx, |window, _| window.guide.map(|guide| guide.stage));
            (stage, cx.windows().len())
        };
        assert_eq!(state(cx), (Some(Stage::Adding), 1));
        // システム設定が設定画面を覆う間は、パネルを開く。
        is_covered.set(true);
        assert_eq!(state(cx), (Some(Stage::Adding), 2));
        window.update(cx, |window, _| window.set_guide_panel(false));
        assert_eq!(state(cx), (Some(Stage::Adding), 1));
        // 追加した後は、閉じたパネルも開き、次の操作を示す。
        is_added.set(true);
        cx.deactivate_window();
        assert_eq!(state(cx), (Some(Stage::Added), 2));
        // 手前にない間は、読み上げを依頼しても届かない。
        assert!(window.read_with(cx, |window, _| window.awaits_announcement));
        cx.update(|window, _| window.activate_window());
        cx.run_until_parked();
        assert!(!window.read_with(cx, |window, _| window.awaits_announcement));
        is_covered.set(false);
        assert_eq!(state(cx), (Some(Stage::Added), 1));
        window.update(cx, SettingsWindow::close_guide);
        assert_eq!(state(cx), (None, 1));
    }

    #[gpui_kit::test]
    fn closes_the_guide_with_the_settings(cx: &mut TestAppContext) {
        let (_directory, _storage, window, cx) = open(Section::General, cx);
        window.update(cx, |window, cx| {
            let monitor = InputSourceMonitor {
                is_added: Box::new(|| false),
                is_covered: Box::new(|| true),
                asks_for_permission: false,
            };
            window.guide_until_added(monitor, cx);
        });
        cx.executor()
            .advance_clock(input_source_guide::CHECK_INTERVAL);
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 2);
        drop(window);
        cx.dispatch_action(CloseWindow);
        cx.executor()
            .advance_clock(input_source_guide::CHECK_INTERVAL);
        cx.run_until_parked();
        assert_eq!(cx.windows().len(), 0);
    }

    #[gpui_kit::test]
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
