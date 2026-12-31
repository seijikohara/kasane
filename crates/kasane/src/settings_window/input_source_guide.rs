//! 入力ソースに追加する手順の案内。
//!
//! 手順は、設定画面に表示する。システム設定は、操作の間に設定画面を覆う。手順を見ながら操作
//! できるように、システム設定が手前にある間は、小さなパネルにも手順を表示する。
//!
//! パネルは、枠のないウィンドウの全体に角の丸い面を描く。GPUI Kit には、同じ役割の部品がない。

use std::time::Duration;

use anyhow::Context as _;
use gpui_kit::{
    AppContext as _, AsyncApp, Bounds, Context, Div, FontWeight, MouseButton, Pixels, Render, Size,
    WeakEntity, Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind,
    WindowOptions,
    component::{
        ActiveTheme as _, button::ButtonVariants as _, group_box::GroupBox, tooltip::Tooltip,
    },
    div, point,
    prelude::*,
    px, size, text,
};
use objc2_app_kit::NSScreen;
use objc2_foundation::{MainThreadMarker, NSLocale, NSPoint};

use super::SettingsWindow;
use crate::{
    accessibility,
    assets::IconName,
    input_source, theme,
    ui::{
        candidate_panel::CORNER_RADIUS,
        components::{button, caption, card, icon_button, once},
        native,
    },
};

/// 入力ソースへの追加と、システム設定の表示を確かめる間隔。
pub(super) const CHECK_INTERVAL: Duration = Duration::from_millis(500);

/// パネルの大きさ。手順の 2 行が、折り返さずに収まる。
const PANEL_SIZE: Size<Pixels> = size(px(520.), px(84.));
/// パネルと、Dock を除く画面の下端の間隔。
const PANEL_MARGIN: f64 = 12.;
/// 設定画面の案内の、面の縁と内容の間隔。
const CARD_PADDING: Pixels = px(12.);

/// 案内を閉じるボタンの名前。
const CLOSE: &str = "案内を閉じる";

/// システム設定と入力メニューに表示される項目の名前。
#[derive(Debug)]
struct Names {
    input_sources: &'static str,
    edit: &'static str,
    japanese: &'static str,
    mode: &'static str,
    allow: &'static str,
}

const JAPANESE_NAMES: Names = Names {
    input_sources: "入力ソース",
    edit: "編集…",
    japanese: "日本語",
    mode: "ひらがな (Kasane)",
    allow: "許可",
};

const ENGLISH_NAMES: Names = Names {
    input_sources: "Input Sources",
    edit: "Edit…",
    japanese: "Japanese",
    mode: "Hiragana (Kasane)",
    allow: "Allow",
};

impl Names {
    /// macOS の表示に使う言語の名前を返す。日本語以外の言語では、英語の名前を返す。
    fn for_system() -> &'static Self {
        let language = NSLocale::preferredLanguages().firstObject();
        if language.is_some_and(|language| language.to_string().starts_with("ja")) {
            &JAPANESE_NAMES
        } else {
            &ENGLISH_NAMES
        }
    }

    /// システム設定での手順を返す。
    fn steps(&self) -> [String; 2] {
        let Self {
            input_sources,
            edit,
            japanese,
            mode,
            ..
        } = self;
        [
            format!("「{input_sources}」の「{edit}」を押す。"),
            format!("左下の「+」を押し、「{japanese}」の「{mode}」を追加する。"),
        ]
    }

    /// 追加した後の操作を返す。
    fn next_step(&self) -> String {
        format!(
            "メニューバーの入力メニューで「{}」を選ぶと、入力できる。",
            self.mode
        )
    }
}

/// 案内の段階。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stage {
    /// 追加の手順を表示する。
    Adding,
    /// 追加の完了と、次の操作を表示する。
    Added,
}

/// 案内の状態。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Guide {
    pub(super) stage: Stage,
    /// システム設定が手前にある間に、パネルを表示するかどうか。
    pub(super) uses_panel: bool,
}

/// 案内の表示を決める、macOS の状態の取得。
pub struct InputSourceMonitor {
    /// 利用者が、入力ソースに追加したかどうかを返す。
    pub is_added: Box<dyn Fn() -> bool>,
    /// システム設定が、設定画面を覆う位置にあるかどうかを返す。
    pub is_covered: Box<dyn Fn() -> bool>,
    /// システム設定が、追加の許可を求めるかどうか。
    pub asks_for_permission: bool,
}

impl std::fmt::Debug for InputSourceMonitor {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("InputSourceMonitor")
            .field("asks_for_permission", &self.asks_for_permission)
            .finish_non_exhaustive()
    }
}

impl InputSourceMonitor {
    /// 実行中の macOS の状態を調べる。
    #[must_use]
    pub fn for_system(main_thread: MainThreadMarker) -> Self {
        Self {
            is_added: Box::new(move || input_source::is_added(main_thread)),
            // VoiceOver のカーソルは、表示したパネルに移る。システム設定での操作を妨げないように、
            // VoiceOver が動く間はパネルを表示しない。
            is_covered: Box::new(|| {
                input_source::is_system_settings_in_front()
                    && !accessibility::is_voice_over_enabled()
            }),
            asks_for_permission: input_source::asks_for_permission(),
        }
    }
}

/// 追加の完了を読み上げる文を返す。
pub(super) fn announcement() -> String {
    format!(
        "{}。{}",
        title(Stage::Added),
        Names::for_system().next_step()
    )
}

const fn title(stage: Stage) -> &'static str {
    match stage {
        Stage::Adding => "入力ソースに Kasane を追加する",
        Stage::Added => "Kasane を追加した",
    }
}

/// 案内の題名を作る。
fn heading(stage: Stage) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text!(title(stage)))
}

/// 設定画面に表示する案内を作る。
pub(super) fn guide_card(stage: Stage, cx: &Context<SettingsWindow>) -> GroupBox {
    let names = Names::for_system();
    let card = card(CARD_PADDING, cx);
    match stage {
        Stage::Adding => {
            let [edit, add] = names.steps();
            let steps = [
                format!("1. 「キーボードの設定を開く」を押し、{edit}"),
                format!("2. {add}"),
                "3. 一覧に Kasane がない場合は、ログアウトしてからログインし、手順 1 に戻る。"
                    .to_owned(),
            ];
            let permission = format!(
                "システム設定が確認を求めた場合は、「{}」を選ぶ。求めない場合は、次の手順で追加する。",
                names.allow
            );
            card.child(
                div()
                    .child(heading(stage))
                    .child(caption(cx).child(text!(permission))),
            )
            .child(
                div().flex().flex_col().gap_1().children(
                    steps
                        .into_iter()
                        .enumerate()
                        .map(|(index, step)| text!(id = ("step", index), step)),
                ),
            )
            .child(
                div().flex().child(
                    button("keyboard-settings", "キーボードの設定を開く")
                        .primary()
                        .on_click(once(cx.listener(|this, _, _, cx| {
                            this.set_guide_panel(true);
                            cx.open_url(input_source::KEYBOARD_SETTINGS);
                        }))),
                ),
            )
        }
        Stage::Added => card.child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(heading(stage))
                        .child(caption(cx).child(text!(names.next_step()))),
                )
                .child(
                    icon_button("close-guide", IconName::X, CLOSE)
                        .on_click(once(cx.listener(|this, _, _, cx| this.close_guide(cx)))),
                ),
        ),
    }
}

/// システム設定より手前に表示する、案内のパネル。
struct GuidePanel {
    settings: WeakEntity<SettingsWindow>,
    stage: Stage,
}

impl GuidePanel {
    fn new(
        settings: WeakEntity<SettingsWindow>,
        stage: Stage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        theme::follow_appearance(window, cx).detach();
        Self { settings, stage }
    }

    fn show(&mut self, stage: Stage, cx: &mut Context<Self>) {
        if self.stage != stage {
            self.stage = stage;
            cx.notify();
        }
    }
}

impl Render for GuidePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // パネルを表示する間、GPUI Kit の強調の色は灰色になる。手前にない設定画面に合わせるため
        // である。
        let accent = theme::ActiveTheme::theme(&**cx).accent;
        let theme = cx.theme();
        let names = Names::for_system();
        let lines = match self.stage {
            Stage::Adding => {
                let [edit, add] = names.steps();
                vec![format!("1. {edit}"), format!("2. {add}")]
            }
            Stage::Added => vec![names.next_step()],
        };
        div()
            .size_full()
            .flex()
            .gap_2()
            .pl_4()
            .pr_2()
            .py_2()
            .bg(theme.popover)
            .rounded(CORNER_RADIUS)
            .border_1()
            .border_color(accent)
            .text_color(theme.foreground)
            .text_size(px(12.))
            // システム設定の部品に重なる場合に、利用者がパネルを動かせるようにする。
            .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap_1()
                    .child(heading(self.stage))
                    .children(
                        lines
                            .into_iter()
                            .enumerate()
                            .map(|(index, line)| text!(id = ("line", index), line)),
                    ),
            )
            .child(
                div()
                    .id("close")
                    // ボタンを押しても、パネルを動かさない。
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    // パネルは GPUI Kit の土台を持たないため、ボタンは吹き出しを表示しない。
                    .tooltip(|window, cx| Tooltip::new(CLOSE).build(window, cx))
                    .child(
                        icon_button("close-panel", IconName::X, CLOSE).on_click(once(cx.listener(
                            |this, _, window, cx| {
                                // 設定画面を閉じた後は、パネルだけを閉じる。
                                drop(
                                    this.settings
                                        .update(cx, |settings, _| settings.set_guide_panel(false)),
                                );
                                window.remove_window();
                            },
                        ))),
                    ),
            )
    }
}

/// 入力ソースへの追加を確かめ、設定画面とパネルの案内を更新する。案内を終えるまで続ける。
#[expect(
    clippy::future_not_send,
    reason = "ウィンドウの操作は、メインスレッドだけで行う"
)]
pub(super) async fn follow(
    settings: WeakEntity<SettingsWindow>,
    monitor: InputSourceMonitor,
    cx: &mut AsyncApp,
) {
    let mut panel: Option<WindowHandle<GuidePanel>> = None;
    loop {
        cx.background_executor().timer(CHECK_INTERVAL).await;
        let is_added = (monitor.is_added)();
        let is_covered = (monitor.is_covered)();
        // 設定画面を閉じると、更新が失敗する。
        let Ok(Some(guide)) =
            settings.update(cx, |settings, cx| settings.update_guide(is_added, cx))
        else {
            break;
        };
        let shows_panel = guide.uses_panel && is_covered;
        panel = match panel {
            Some(panel) if shows_panel => panel
                .update(cx, |view, _, cx| view.show(guide.stage, cx))
                .is_ok()
                .then_some(panel),
            None if shows_panel => match open(settings.clone(), guide.stage, cx).await {
                Ok(panel) => Some(panel),
                Err(error) => {
                    log::error!("案内のパネルを開けない: {error:#}");
                    // 失敗を繰り返さない。設定画面の案内は残る。
                    drop(settings.update(cx, |settings, _| settings.set_guide_panel(false)));
                    None
                }
            },
            _ => {
                close(panel, cx);
                None
            }
        };
        if guide.stage == Stage::Added && !is_covered {
            break;
        }
    }
    close(panel, cx);
}

fn close(panel: Option<WindowHandle<GuidePanel>>, cx: &mut AsyncApp) {
    if let Some(panel) = panel {
        // 利用者が閉じたパネルでは、更新が失敗する。
        drop(panel.update(cx, |_, window, _| window.remove_window()));
    }
}

/// パネルを、システム設定がある画面の下端に開く。
#[expect(
    clippy::future_not_send,
    reason = "ウィンドウの操作は、メインスレッドだけで行う"
)]
async fn open(
    settings: WeakEntity<SettingsWindow>,
    stage: Stage,
    cx: &mut AsyncApp,
) -> anyhow::Result<WindowHandle<GuidePanel>> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(0.), px(0.)),
            PANEL_SIZE,
        ))),
        titlebar: None,
        window_background: WindowBackgroundAppearance::Transparent,
        focus: false,
        show: false,
        kind: WindowKind::PopUp,
        is_resizable: false,
        is_minimizable: false,
        ..WindowOptions::default()
    };
    let panel = cx
        .open_window(options, move |window, cx| {
            cx.new(|cx| GuidePanel::new(settings, stage, window, cx))
        })
        .await?;
    if let Err(error) = show(panel, cx) {
        close(Some(panel), cx);
        return Err(error);
    }
    Ok(panel)
}

/// パネルを、手前のアプリの操作を妨げずに表示する。
fn show(panel: WindowHandle<GuidePanel>, cx: &mut AsyncApp) -> anyhow::Result<()> {
    // 単体テストは、メインスレッド以外で動き、AppKit のウィンドウを持たない。
    let Some(main_thread) = MainThreadMarker::new() else {
        return Ok(());
    };
    let view = panel.update(cx, |_, window, _| native::view(window))??;
    let window = view.window().context("ビューがウィンドウにない")?;
    // パネルを表示する間、手前のアプリはシステム設定である。
    window.setHidesOnDeactivate(false);
    native::remove_title_bar(&window);
    native::refuse_keyboard_focus(&window)?;
    if let Some(screen) = NSScreen::mainScreen(main_thread) {
        let (visible, frame) = (screen.visibleFrame(), window.frame());
        window.setFrameOrigin(NSPoint::new(
            (visible.size.width - frame.size.width)
                .mul_add(0.5, visible.origin.x)
                .round(),
            visible.origin.y + PANEL_MARGIN,
        ));
    }
    window.orderFrontRegardless();
    Ok(())
}

#[cfg(test)]
mod tests {
    use gpui_kit::{TestAppContext, VisualTestContext, test::TestWindowExt as _};

    use super::*;
    use crate::{settings_window::init, theme::Theme};

    /// 吹き出しが表示されるまでの時間。
    const TOOLTIP_TIME: Duration = Duration::from_secs(1);

    #[gpui_kit::test]
    fn the_button_of_the_panel_shows_its_name(cx: &mut TestAppContext) {
        cx.update(|cx| init(Theme::light(), cx));
        let panel = cx.open_window(PANEL_SIZE, |window, cx| {
            GuidePanel::new(WeakEntity::new_invalid(), Stage::Adding, window, cx)
        });
        VisualTestContext::from_window(panel.into(), cx).simulate_accessibility_activation();
        let shows_tooltip = |cx: &mut TestAppContext| {
            cx.update_window(panel.into(), |_, window, cx| {
                window.render_frame(cx);
                window
                    .debug_a11y_tree_json()
                    .unwrap()
                    .contains("\"Tooltip\"")
            })
            .unwrap()
        };
        assert!(!shows_tooltip(cx));
        cx.update_window(panel.into(), |_, window, cx| {
            window.hover("close-panel", cx);
        })
        .unwrap();
        cx.executor().advance_clock(TOOLTIP_TIME);
        cx.run_until_parked();
        assert!(shows_tooltip(cx));
    }

    #[test]
    fn uses_the_names_in_the_language_of_the_system() {
        assert_eq!(
            JAPANESE_NAMES.steps(),
            [
                "「入力ソース」の「編集…」を押す。",
                "左下の「+」を押し、「日本語」の「ひらがな (Kasane)」を追加する。",
            ]
        );
        assert_eq!(
            ENGLISH_NAMES.steps(),
            [
                "「Input Sources」の「Edit…」を押す。",
                "左下の「+」を押し、「Japanese」の「Hiragana (Kasane)」を追加する。",
            ]
        );
    }

    #[test]
    fn names_match_the_bundle() {
        for (names, strings) in [
            (
                JAPANESE_NAMES,
                include_str!("../../../../resources/ja.lproj/InfoPlist.strings"),
            ),
            (
                ENGLISH_NAMES,
                include_str!("../../../../resources/en.lproj/InfoPlist.strings"),
            ),
        ] {
            assert!(strings.contains(&format!("= \"{}\";", names.mode)));
        }
    }
}
