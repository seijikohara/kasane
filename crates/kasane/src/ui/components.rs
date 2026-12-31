//! 複数の画面が使う、状態を持たない部品。

use gpui_kit::{
    AnimationExt as _, AnyView, App, AppContext as _, BoxShadow, ClickEvent, Context, Div,
    ElementId, Hsla, KeyDownEvent, Keystroke, MouseButton, Pixels, Role, SharedString,
    SpringAnimation, SpringConfig, Stateful, StyleRefinement, Toggled, Window, div, prelude::*, px,
    svg,
};

use crate::{
    assets::Icon,
    theme::{self, ActiveTheme as _, Theme},
};

/// ボタンと入力欄の高さ。
pub const CONTROL_HEIGHT: Pixels = px(26.);

const CONTROL_RADIUS: Pixels = px(6.);

/// 操作の対象を示す線のうち、部品の外側に描く部分の太さ。
const FOCUS_RING_WIDTH: Pixels = px(2.);

/// 切り替えスイッチの大きさ。
const SWITCH_WIDTH: Pixels = px(34.);
const SWITCH_HEIGHT: Pixels = px(20.);
const SWITCH_BORDER: Pixels = px(1.);
/// 枠とつまみの間隔。
const SWITCH_INSET: Pixels = px(1.);
/// つまみの動き。行き過ぎずに、約 0.2 秒で止まる。
const SWITCH_SPRING: SpringConfig = SpringConfig::new(900., 60., 1.);

/// 使えない部品の濃さ。
const DISABLED_OPACITY: f32 = 0.5;

/// 吹き出しの幅の上限。
const MAX_TOOLTIP_WIDTH: Pixels = px(360.);
/// ポインタと吹き出しの間隔。吹き出しが、対象の行を隠さないようにする。
const TOOLTIP_OFFSET: Pixels = px(18.);
/// 吹き出しの行の数の上限。
const MAX_TOOLTIP_LINES: usize = 12;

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

/// キーボードの操作の対象であることを、部品の外側に描く線で示す。部品の色に近い線でも、周りの
/// 面との違いで見分けられる。`color` が `None` の場合は描かない。
///
/// GPUI は、影を部品の内側にも塗る。内側を隠すため、部品の背景を `background` で必ず塗る。背景を
/// 持たない部品では、部品を置く面の色を渡す。
#[must_use]
pub fn focus_ring(
    style: StyleRefinement,
    color: Option<Hsla>,
    background: Hsla,
) -> StyleRefinement {
    let Some(color) = color else {
        return style;
    };
    let mut ring = BoxShadow::new(px(0.), px(0.), color);
    ring.spread_radius = FOCUS_RING_WIDTH;
    style.bg(background).border_color(color).shadow(vec![ring])
}

/// クリック、Return キー、スペースキーに反応する部品を作る。
///
/// すべての部品は、スクリーンリーダー用の名前と、キーボードの操作の対象を示す枠を持つ。
/// `background` は、[`focus_ring`] に渡す背景の色である。
pub fn control(
    id: impl Into<ElementId>,
    role: Role,
    label: impl Into<SharedString>,
    theme: &Theme,
    background: Hsla,
) -> Stateful<Div> {
    let color = theme.focus_ring;
    pointer_control(id, role, label)
        .tab_index(0)
        .focus_visible(move |style| focus_ring(style, color, background))
}

/// クリックだけに反応する部品を作る。キーボードの操作は、部品を含む群が受け取る。
pub fn pointer_control(
    id: impl Into<ElementId>,
    role: Role,
    label: impl Into<SharedString>,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(role)
        .aria_label(label)
        .border_1()
        .border_color(gpui_kit::transparent_black())
        // タイトルバーの中では、イベントがウィンドウも動かす。
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// 並んだ項目の中で、キーが選ぶ項目の添字を返す。項目を選ばないキーでは `None` を返す。
///
/// 群の全体を 1 つの部品として Tab キーの対象にし、群の中は矢印キーで移る。
#[must_use]
pub fn index_for_key(
    keystroke: &Keystroke,
    selected: Option<usize>,
    count: usize,
) -> Option<usize> {
    let last = count.checked_sub(1)?;
    if keystroke.modifiers.modified() {
        return None;
    }
    match keystroke.key.as_str() {
        "up" | "left" => Some(selected.map_or(last, |index| index.saturating_sub(1))),
        "down" | "right" => Some(selected.map_or(0, |index| (index + 1).min(last))),
        "home" => Some(0),
        "end" => Some(last),
        _ => None,
    }
}

/// ボタンの役割。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ButtonRole {
    /// 通常の操作。
    #[default]
    Standard,
    /// 画面の主な操作。
    Primary,
    /// 多くの内容を失う操作。
    Destructive,
}

/// 文字、アイコン、または両方を表示するボタン。
#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    icon: Option<Icon>,
    shows_label: bool,
    role: ButtonRole,
    is_in_list: bool,
    /// 選択した行の中のアイコンの色。
    tint: Option<Hsla>,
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
            role: ButtonRole::default(),
            is_in_list: false,
            tint: None,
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
            role: ButtonRole::Primary,
            ..self
        }
    }

    /// 多くの内容を失う操作として表示する。
    #[must_use]
    pub fn destructive(self) -> Self {
        Self {
            role: ButtonRole::Destructive,
            ..self
        }
    }

    /// 一覧の行の中に置く。キーボードの操作は、一覧が受け取る。
    ///
    /// `tint` は、強調した行の中でのアイコンの色である。
    #[must_use]
    pub fn in_list(self, tint: Option<Hsla>) -> Self {
        Self {
            is_in_list: true,
            tint,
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
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = &*theme::for_window(window, cx);
        let text_color = self.tint.unwrap_or(match self.role {
            ButtonRole::Destructive => theme.critical,
            ButtonRole::Primary => theme.on_accent,
            ButtonRole::Standard if self.shows_label => theme.text,
            ButtonRole::Standard => theme.text_muted,
        });
        let background = if self.role == ButtonRole::Primary {
            theme.accent
        } else {
            theme.control
        };
        let hover = theme.hover;
        let is_tinted = self.tint.is_some();
        let label = self.label.clone();
        let tooltip = (!self.shows_label).then(|| label.clone());
        let base = if self.is_in_list {
            pointer_control(self.id, Role::Button, label)
        } else {
            let background = if self.shows_label {
                background
            } else {
                theme.surface
            };
            control(self.id, Role::Button, label, theme, background)
        };
        base.flex()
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
                    this.px_3().bg(background).border_color(theme.outline)
                } else if is_tinted {
                    this
                } else {
                    this.hover(move |style| style.bg(hover))
                }
            })
            .active(|style| style.opacity(0.7))
            .when_some(self.icon, |this, name| this.child(icon(name, text_color)))
            .when(self.shows_label, |this| this.child(self.label))
            .when_some(tooltip, |this, text| {
                this.tooltip(move |_, cx| Tooltip::view(text.clone(), cx))
            })
            .when_some(self.on_click, |this, handler| {
                this.on_click(move |event, window, cx| {
                    // 1 回目のクリックで画面が変わると、2 回目は別の対象に届く。
                    if event.click_count() < 2 {
                        handler(event, window, cx);
                    }
                })
            })
    }
}

/// ポインタを重ねた時に、文を表示する吹き出し。
#[derive(Debug)]
pub struct Tooltip {
    text: SharedString,
}

impl Tooltip {
    /// 吹き出しを作る。
    pub fn view(text: SharedString, cx: &mut App) -> AnyView {
        cx.new(|_| Self { text }).into()
    }
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div().pt(TOOLTIP_OFFSET).child(
            caption(theme)
                .max_w(MAX_TOOLTIP_WIDTH)
                .px_2()
                .py_1()
                .rounded(CONTROL_RADIUS)
                .bg(theme.floating)
                .border_1()
                .border_color(theme.border)
                .shadow_md()
                .text_color(theme.text)
                .line_clamp(MAX_TOOLTIP_LINES)
                .child(self.text.clone()),
        )
    }
}

/// オンとオフを切り替えるスイッチを作る。
pub fn switch(
    label: &'static str,
    is_on: bool,
    theme: &Theme,
    on_change: impl Fn(bool, &mut App) + 'static,
) -> Stateful<Div> {
    let knob = SWITCH_HEIGHT - (SWITCH_BORDER + SWITCH_INSET) * 2.;
    let on_position = SWITCH_WIDTH - SWITCH_BORDER * 2. - SWITCH_INSET - knob;
    let (off_color, on_color, knob_color) = (theme.switch_off, theme.accent, theme.knob);
    control(label, Role::Switch, label, theme, theme.surface)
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
                .border(SWITCH_BORDER)
                .border_color(theme.outline)
                .with_spring(
                    "track",
                    SpringAnimation::new(SWITCH_SPRING).to(is_on),
                    move |track, phase| {
                        track
                            .bg(phase.interpolate_clamped(off_color, on_color))
                            .child(
                                div()
                                    .absolute()
                                    .top(SWITCH_INSET)
                                    .left(phase.interpolate_clamped(SWITCH_INSET, on_position))
                                    .size(knob)
                                    .rounded_full()
                                    .bg(knob_color),
                            )
                    },
                ),
        )
        .on_click(move |_, _, cx| on_change(!is_on, cx))
}

/// 1 つを選ぶ選択肢。
#[derive(Clone, Copy, Debug)]
pub struct Choice<T: 'static> {
    /// スクリーンリーダー用の名前。
    pub label: &'static str,
    /// 選択肢の一覧。
    pub options: &'static [T],
    /// 選択している値。
    pub selected: T,
    /// 選択肢の名前を返す関数。
    pub option_label: fn(T) -> &'static str,
    /// 選択を変えられるかどうか。
    pub is_enabled: bool,
}

/// 選択肢を横に並べる。必ず 1 つを選択する。幅が足りない場合は折り返す。
pub fn radio_group<T: Copy + PartialEq + 'static>(
    choice: Choice<T>,
    theme: &Theme,
    on_select: impl Fn(T, &mut App) + Clone + 'static,
) -> Stateful<Div> {
    let Choice {
        label,
        options,
        selected,
        option_label,
        is_enabled,
    } = choice;
    let options = options
        .iter()
        .map(|&option| (option, SharedString::from(option_label(option))))
        .collect();
    listed_radio_group(
        ListedChoice {
            label,
            options,
            selected,
            is_enabled,
        },
        theme,
        on_select,
    )
}

/// 実行の時に決まる選択肢から、1 つを選ぶ選択肢。
#[derive(Clone, Debug)]
pub struct ListedChoice<T> {
    /// スクリーンリーダー用の名前。
    pub label: &'static str,
    /// 選択肢と、選択肢の名前。
    pub options: Vec<(T, SharedString)>,
    /// 選択している値。
    pub selected: T,
    /// 選択を変えられるかどうか。
    pub is_enabled: bool,
}

/// 実行の時に決まる選択肢を、[`radio_group`] と同じ見た目で並べる。
pub fn listed_radio_group<T: Clone + PartialEq + 'static>(
    choice: ListedChoice<T>,
    theme: &Theme,
    on_select: impl Fn(T, &mut App) + Clone + 'static,
) -> Stateful<Div> {
    let ListedChoice {
        label,
        options,
        selected,
        is_enabled,
    } = choice;
    let selected = options.iter().position(|(option, _)| *option == selected);
    let values: Vec<T> = options.iter().map(|(option, _)| option.clone()).collect();
    let (accent, ring_color, background) = (theme.accent, theme.focus_ring, theme.control);
    div()
        .id(label)
        .role(Role::RadioGroup)
        // GPUI には、使えない状態をスクリーンリーダーに伝える機能がない。
        .aria_label(if is_enabled {
            SharedString::from(label)
        } else {
            format!("{label}、使用不可").into()
        })
        .flex()
        .flex_wrap()
        .flex_none()
        .max_w_full()
        .p(px(1.))
        .gap_0p5()
        .rounded(px(8.))
        .bg(background)
        .border_1()
        .border_color(theme.outline)
        .when(!is_enabled, |this| this.opacity(DISABLED_OPACITY))
        .when(is_enabled, |this| {
            let on_select = on_select.clone();
            this.tab_index(0)
                .focus_visible(move |style| focus_ring(style, ring_color, background))
                .on_key_down(move |event: &KeyDownEvent, _, cx| {
                    let next = index_for_key(&event.keystroke, selected, values.len());
                    if let Some(option) = next.and_then(|index| values.get(index)) {
                        cx.stop_propagation();
                        on_select(option.clone(), cx);
                    }
                })
        })
        .children(
            options
                .into_iter()
                .enumerate()
                .map(|(index, (option, name))| {
                    let is_selected = selected == Some(index);
                    let on_select = on_select.clone();
                    pointer_control((label, index), Role::RadioButton, name.clone())
                        .aria_toggled(Toggled::from(is_selected))
                        .flex()
                        .items_center()
                        .h(px(22.))
                        .px_2p5()
                        .rounded(CONTROL_RADIUS)
                        .map(|this| {
                            if is_selected {
                                this.bg(accent)
                                    .text_color(theme.on_accent)
                                    .aria_active_descendant()
                            } else {
                                this.text_color(theme.text)
                            }
                        })
                        .when(is_enabled, |this| {
                            this.on_click(move |_, _, cx| on_select(option.clone(), cx))
                        })
                        .child(name)
                }),
        )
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
    description: impl Into<SharedString>,
    control: Stateful<Div>,
    theme: &Theme,
) -> Div {
    let description = description.into();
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
                .child(caption(theme).child(description.clone())),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrow_keys_move_within_the_items() {
        let index = |key: &'static str, selected, count| {
            index_for_key(&Keystroke::parse(key).unwrap(), selected, count)
        };
        assert_eq!(index("down", Some(0), 3), Some(1));
        assert_eq!(index("right", Some(2), 3), Some(2));
        assert_eq!(index("up", Some(0), 3), Some(0));
        assert_eq!(index("end", Some(0), 3), Some(2));
        assert_eq!(index("down", None, 3), Some(0));
        assert_eq!(index("up", None, 3), Some(2));
        assert_eq!(index("down", None, 0), None);
        assert_eq!(index("cmd-down", Some(0), 3), None);
        assert_eq!(index("a", Some(0), 3), None);
    }
}
