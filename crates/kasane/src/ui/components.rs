//! 複数の画面が使う、状態を持たない部品。

use gpui_kit::{
    App, BoxShadow, ClickEvent, Div, ElementId, Hsla, Keystroke, Pixels, Role, SharedString,
    Stateful, StyleRefinement, Window,
    component::{
        ActiveTheme as _, Icon, Sizable as _,
        button::{Button, ButtonVariants as _},
        empty::{Empty, EmptyDescription, EmptyHeader, EmptyMedia, EmptyMediaVariant},
        group_box::{GroupBox, GroupBoxVariants as _},
        radio::{Radio, RadioGroup},
        separator::Separator,
        switch::Switch,
    },
    div,
    prelude::*,
    px,
};

use crate::{
    assets::IconName,
    theme::{BODY, CAPTION},
};

/// 小さいボタンの高さ。
pub const CONTROL_HEIGHT: Pixels = px(24.);

/// 操作の対象を示す線のうち、部品の外側に描く部分の太さ。
const FOCUS_RING_WIDTH: Pixels = px(2.);

/// 文字を表示するボタンを作る。
pub fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Button {
    let label = label.into();
    Button::new(id)
        .small()
        .accessibility_label(label.clone())
        .child(div().text_size(BODY).child(label))
}

/// アイコンだけを表示するボタンを作る。`label` は、吹き出しと、スクリーンリーダー用の名前に使う。
pub fn icon_button(
    id: impl Into<ElementId>,
    icon: IconName,
    label: impl Into<SharedString>,
) -> Button {
    Button::new(id)
        .ghost()
        .small()
        .icon(Icon::new(icon))
        .tooltip(label)
}

/// ボタンの処理を、続けて押した 2 回目以降のクリックでは動かさない。1 回目のクリックで画面が
/// 変わると、2 回目は別の対象に届くためである。
pub fn once(
    handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    move |event, window, cx| {
        if event.click_count() < 2 {
            handler(event, window, cx);
        }
    }
}

/// オンとオフを切り替えるスイッチを作る。
pub fn switch(
    label: &'static str,
    is_on: bool,
    on_change: impl Fn(bool, &mut App) + 'static,
) -> Switch {
    Switch::new(label)
        .small()
        .checked(is_on)
        .accessibility_label(label)
        .on_change(move |&is_on, _, cx| on_change(is_on, cx))
}

/// 選択肢を横に並べる。必ず 1 つを選択する。幅が足りない場合は折り返す。
///
/// GPUI Kit の選択肢の群は名前を持たない。[`group`] または [`setting_row`] の中に置く。
pub fn choice<T: PartialEq + Clone + 'static, N: Into<SharedString>>(
    id: &'static str,
    options: impl IntoIterator<Item = (T, N)>,
    selected: &T,
    on_select: impl Fn(T, &mut App) + 'static,
) -> RadioGroup {
    let (values, names): (Vec<T>, Vec<SharedString>) = options
        .into_iter()
        .map(|(value, name)| (value, name.into()))
        .unzip();
    RadioGroup::horizontal((ElementId::from(id), "options"))
        .gap_x_3()
        .gap_y_1p5()
        .selected_index(values.iter().position(|value| value == selected))
        .children(
            names
                .into_iter()
                .map(|name| Radio::new(name.clone()).small().label(name).text_size(BODY)),
        )
        .on_change(move |&index, _, cx| {
            if let Some(value) = values.get(index) {
                on_select(value.clone(), cx);
            }
        })
}

/// 部品の群に、スクリーンリーダー用の名前と説明を付ける。
pub fn group(label: &'static str, description: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(label)
        .role(Role::Group)
        .aria_label(label)
        .aria_description(description)
}

/// 関連する設定をまとめる面を作る。`padding` は、面の縁と内容の間隔である。
pub fn card(padding: Pixels, cx: &App) -> GroupBox {
    GroupBox::new().outline().flex_none().content_style(
        StyleRefinement::default()
            .bg(cx.theme().group_box)
            .p(padding)
            .gap(padding),
    )
}

/// 設定の行を、区切り線を挟んで 1 つの面に並べる。
pub fn settings<R: IntoElement>(rows: impl IntoIterator<Item = R>, cx: &App) -> GroupBox {
    let mut card = card(px(0.), cx);
    for (index, row) in rows.into_iter().enumerate() {
        card = card
            .when(index > 0, |card| {
                card.child(div().px_4().child(Separator::horizontal()))
            })
            .child(row);
    }
    card
}

/// 設定の名前、説明、操作の部品を 1 行に並べる。
///
/// スクリーンリーダーは、行の名前と説明に続けて、部品を読み上げる。
pub fn setting_row(
    title: &'static str,
    description: impl Into<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> Stateful<Div> {
    let description = description.into();
    group(title, description.clone())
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
                .child(caption(cx).child(description)),
        )
        .child(div().flex_none().child(control))
}

/// 補足の文字の要素を作る。
pub fn caption(cx: &App) -> Div {
    div()
        .text_size(CAPTION)
        .text_color(cx.theme().muted_foreground)
}

/// 一覧に行がない時の説明を作る。
#[must_use]
pub fn empty_message(icon: IconName, text: &'static str) -> Empty {
    Empty::new().header(
        EmptyHeader::new()
            .media(
                EmptyMedia::new()
                    .with_variant(EmptyMediaVariant::Icon)
                    .child(Icon::new(icon)),
            )
            .description(
                EmptyDescription::new()
                    .text_size(BODY)
                    .child(gpui_kit::text!(text)),
            ),
    )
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
