//! 複数の画面が使う、状態を持たない部品。

use gpui::{
    App, ClickEvent, Div, ElementId, Hsla, MouseButton, Pixels, Role, SharedString, Stateful,
    Toggled, Window, div, prelude::*, px, svg,
};

use crate::{
    assets::Icon,
    theme::{ActiveTheme as _, Theme},
};

/// ボタンと入力欄の高さ。
pub const CONTROL_HEIGHT: Pixels = px(26.);

const CONTROL_RADIUS: Pixels = px(6.);

/// 切り替えスイッチの大きさ。
const SWITCH_WIDTH: Pixels = px(34.);
const SWITCH_HEIGHT: Pixels = px(20.);
const SWITCH_INSET: Pixels = px(2.);

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// 1 色のアイコンを描く。
#[must_use]
pub fn icon(icon: Icon, color: Hsla) -> impl IntoElement {
    svg()
        .path(icon.path())
        .size(px(15.))
        .flex_none()
        .text_color(color)
}

/// クリック、Return キー、スペースキーに反応する部品を作る。
///
/// すべての部品は、スクリーンリーダー用の名前と、キーボードの操作の対象を示す枠を持つ。
pub fn control(
    id: impl Into<ElementId>,
    role: Role,
    label: impl Into<SharedString>,
    theme: &Theme,
) -> Stateful<Div> {
    let focus_ring = theme.focus_ring;
    div()
        .id(id)
        .role(role)
        .aria_label(label)
        .tab_index(0)
        .border_1()
        .border_color(gpui::transparent_black())
        .focus_visible(move |style| style.border_color(focus_ring))
        // タイトルバーの中では、イベントがウィンドウも動かす。
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// 文字、アイコン、または両方を表示するボタン。
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    icon: Option<Icon>,
    shows_label: bool,
    is_primary: bool,
    is_destructive: bool,
    on_click: Option<ClickHandler>,
}

impl std::fmt::Debug for Button {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Button")
            .field("label", &self.label)
            .finish_non_exhaustive()
    }
}

impl Button {
    /// 文字を表示するボタンを作る。
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            shows_label: true,
            is_primary: false,
            is_destructive: false,
            on_click: None,
        }
    }

    /// アイコンだけを表示するボタンを作る。スクリーンリーダーは `label` を読み上げる。
    pub fn icon_only(id: impl Into<ElementId>, label: impl Into<SharedString>, icon: Icon) -> Self {
        Self {
            shows_label: false,
            ..Self::new(id, label).icon(icon)
        }
    }

    /// 文字の前にアイコンを付ける。
    #[must_use]
    pub fn icon(self, icon: Icon) -> Self {
        Self {
            icon: Some(icon),
            ..self
        }
    }

    /// 画面の主な操作として強調する。
    #[must_use]
    pub fn primary(self) -> Self {
        Self {
            is_primary: true,
            ..self
        }
    }

    /// 取り消せない操作として表示する。
    #[must_use]
    pub fn destructive(self) -> Self {
        Self {
            is_destructive: true,
            ..self
        }
    }

    /// クリックした時の処理を設定する。
    #[must_use]
    pub fn on_click(self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        Self {
            on_click: Some(Box::new(handler)),
            ..self
        }
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let text_color = if self.is_destructive {
            theme.critical
        } else if self.is_primary {
            theme.on_accent
        } else if self.shows_label {
            theme.text
        } else {
            theme.text_muted
        };
        let background = if self.is_primary {
            theme.accent
        } else {
            theme.control
        };
        let hover = theme.hover;
        control(self.id, Role::Button, self.label.clone(), theme)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap_1p5()
            .h(CONTROL_HEIGHT)
            .min_w(CONTROL_HEIGHT)
            .rounded(CONTROL_RADIUS)
            .text_color(text_color)
            .map(|this| {
                if self.shows_label {
                    this.px_3().bg(background)
                } else {
                    this.hover(move |style| style.bg(hover))
                }
            })
            .active(|style| style.opacity(0.7))
            .when_some(self.icon, |this, name| this.child(icon(name, text_color)))
            .when(self.shows_label, |this| this.child(self.label))
            .when_some(self.on_click, |this, handler| this.on_click(handler))
    }
}

/// オンとオフを切り替えるスイッチを作る。
pub fn switch(
    label: &'static str,
    is_on: bool,
    theme: &Theme,
    on_change: impl Fn(bool, &mut App) + 'static,
) -> Stateful<Div> {
    let knob = SWITCH_HEIGHT - SWITCH_INSET * 2.;
    let left = if is_on {
        SWITCH_WIDTH - SWITCH_INSET - knob
    } else {
        SWITCH_INSET
    };
    control(label, Role::Switch, label, theme)
        .aria_toggled(Toggled::from(is_on))
        .flex_none()
        .p(px(1.))
        .rounded_full()
        .child(
            div()
                .relative()
                .w(SWITCH_WIDTH)
                .h(SWITCH_HEIGHT)
                .rounded_full()
                .bg(if is_on {
                    theme.accent
                } else {
                    theme.switch_off
                })
                .child(
                    div()
                        .absolute()
                        .top(SWITCH_INSET)
                        .left(left)
                        .size(knob)
                        .rounded_full()
                        .bg(theme.on_accent),
                ),
        )
        .on_click(move |_, _, cx| on_change(!is_on, cx))
}

/// 選択肢を横に並べる。必ず 1 つを選択する。
pub fn radio_group<T: Copy + PartialEq + 'static>(
    label: &'static str,
    options: &[T],
    selected: T,
    option_label: fn(T) -> &'static str,
    theme: &Theme,
    on_select: impl Fn(T, &mut App) + Clone + 'static,
) -> Stateful<Div> {
    let (accent, hover) = (theme.accent, theme.hover);
    div()
        .id(label)
        .role(Role::RadioGroup)
        .aria_label(label)
        .flex()
        .flex_none()
        .p(px(2.))
        .gap_0p5()
        .rounded(px(8.))
        .bg(theme.control)
        .children(options.iter().map(|&option| {
            let is_selected = option == selected;
            let label = option_label(option);
            let on_select = on_select.clone();
            control(label, Role::RadioButton, label, theme)
                .aria_toggled(Toggled::from(is_selected))
                .flex()
                .items_center()
                .h(px(22.))
                .px_2p5()
                .rounded(CONTROL_RADIUS)
                .map(|this| {
                    if is_selected {
                        this.bg(accent).text_color(theme.on_accent)
                    } else {
                        this.text_color(theme.text)
                            .hover(move |style| style.bg(hover))
                    }
                })
                .on_click(move |_, _, cx| on_select(option, cx))
                .child(label)
        }))
}

/// 関連する設定をまとめる面を作る。
#[must_use]
pub fn card(theme: &Theme) -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(px(10.))
        .bg(theme.surface)
        .border_1()
        .border_color(theme.border)
}

/// 設定の名前、説明、操作の部品を 1 行に並べる。
///
/// スクリーンリーダーは、部品の名前に続けて説明を読み上げる。
#[must_use]
pub fn setting_row(
    title: &'static str,
    description: &'static str,
    control: Stateful<Div>,
    theme: &Theme,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_4()
        .px_4()
        .py_3()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(title)
                .child(caption(theme).child(description)),
        )
        .child(control.aria_description(description))
}

/// 補足の文字の要素を作る。
#[must_use]
pub fn caption(theme: &Theme) -> Div {
    div().text_size(px(11.5)).text_color(theme.text_muted)
}

/// 面の中の区切り線を作る。
#[must_use]
pub fn divider(theme: &Theme) -> Div {
    div().h(px(1.)).mx_4().bg(theme.border)
}
