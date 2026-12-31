//! 行を選択できる一覧。
//!
//! 一覧の全体を、Tab キーで移る 1 つの部品として扱う。行は矢印キーで選ぶ。行の数だけ Tab
//! キーを押す必要がなく、画面の外にある行にも届く。
//!
//! GPUI Kit の一覧と表は、行の件数と位置の読み上げ、削除のキー、列の省略と全文の吹き出しを
//! 持たないため、自作の部品を使う。

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    AnyElement, App, BoxShadow, ClickEvent, Context, Div, ElementId, EmptyView, FocusHandle, Hsla,
    KeyDownEvent, MouseButton, Pixels, Role, ScrollStrategy, SharedString, Stateful,
    StyleRefinement, UniformListScrollHandle, Window, component::tooltip::Tooltip, div, prelude::*,
    px, relative,
};

use crate::{
    assets::IconName,
    theme::{CAPTION, Theme},
    ui::{
        components::{icon_button, index_for_key, once},
        shortened_text::shortened_text,
    },
};

const ROW_HEIGHT: Pixels = px(34.);
/// 左の列の、行の幅に対する割合。
const LEADING_RATIO: f32 = 0.25;
/// 左の列の幅の上限。
const MAX_LEADING_WIDTH: Pixels = px(170.);
/// Page Up キーと Page Down キーで移る行の数。
const PAGE_ROWS: usize = 10;
/// 操作の対象を示す線のうち、一覧の外側に描く部分の太さ。
const FOCUS_RING_WIDTH: Pixels = px(2.);
/// 吹き出しの幅の上限。
const MAX_TOOLTIP_WIDTH: Pixels = px(360.);

/// 一覧の状態。
#[derive(Debug)]
pub struct ListState {
    /// 一覧の、キーボードの操作の対象。
    pub focus_handle: FocusHandle,
    /// スクロールの位置。
    pub scroll: UniformListScrollHandle,
    selected: Option<usize>,
}

/// 選択した行への操作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// 行を開く。
    Open(usize),
    /// 行を削除する。
    Remove(usize),
}

impl ListState {
    /// 行を選択していない状態を作る。
    #[must_use]
    pub fn new<T: 'static>(cx: &Context<T>) -> Self {
        Self {
            focus_handle: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
            selected: None,
        }
    }

    /// 選択した行の番号を返す。
    #[must_use]
    pub const fn selected(&self) -> Option<usize> {
        self.selected
    }

    /// 行を選択し、画面に表示する。
    pub fn select(&mut self, index: Option<usize>) {
        self.selected = index;
        if let Some(index) = index {
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        }
    }

    /// 行の数が変わった後に、選択を行の範囲に収める。
    pub fn limit(&mut self, count: usize) {
        self.selected = self
            .selected
            .and_then(|index| Some(index.min(count.checked_sub(1)?)));
    }

    /// 選択を移すキーを処理する。行への操作を表すキーでは、操作を返す。
    ///
    /// キーを押し続けても、操作は繰り返さない。複数の行を続けて削除しないためである。
    pub fn handle_key(&mut self, event: &KeyDownEvent, count: usize) -> Option<Command> {
        let keystroke = &event.keystroke;
        if let Some(index) = index_for_key(keystroke, self.selected, count) {
            self.select(Some(index));
            return None;
        }
        if keystroke.modifiers.modified() {
            return None;
        }
        let last = count.checked_sub(1)?;
        let page = match keystroke.key.as_str() {
            "pageup" => Some(self.selected.map_or(last, |i| i.saturating_sub(PAGE_ROWS))),
            "pagedown" => Some(self.selected.map_or(0, |i| (i + PAGE_ROWS).min(last))),
            _ => None,
        };
        if page.is_some() {
            self.select(page);
            return None;
        }
        let index = self.selected.filter(|&index| index <= last)?;
        if event.is_held {
            return None;
        }
        match keystroke.key.as_str() {
            "enter" => Some(Command::Open(index)),
            "backspace" | "delete" => Some(Command::Remove(index)),
            _ => None,
        }
    }

    /// 一覧の枠を作る。
    #[must_use]
    pub fn frame(&self, label: &'static str, theme: &Theme) -> Stateful<Div> {
        let (color, background) = (theme.focus_ring, theme.surface);
        div()
            .id(label)
            .role(Role::ListBox)
            .aria_label(label)
            .track_focus(&self.focus_handle)
            .focus_visible(move |style| focus_ring(style, color, background))
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .p_1()
            .rounded(px(6.))
            .bg(background)
            .border_1()
            .border_color(theme.border)
            .overflow_hidden()
    }
}

/// 一覧の行。
#[derive(Debug)]
pub struct Row {
    /// 行の番号。
    pub index: usize,
    /// 行の総数。
    pub count: usize,
    /// 左の列の文字列。
    pub leading: SharedString,
    /// 主な文字列。
    pub text: SharedString,
    /// 右の列の補足。
    pub note: SharedString,
}

impl Row {
    /// 行を作る。`buttons` は、アイコンの色を受け取り、右端のボタンを返す。
    pub fn render(
        self,
        list: &ListState,
        window: &Window,
        theme: &Theme,
        buttons: impl FnOnce(Option<Hsla>) -> Vec<AnyElement>,
    ) -> Stateful<Div> {
        let is_selected = list.selected == Some(self.index);
        // macOS の一覧と同じく、キーボードの操作の対象である時だけ、選択を強調する。
        let is_emphasized =
            is_selected && window.is_window_active() && list.focus_handle.is_focused(window);
        let (text, muted) = if is_emphasized {
            (theme.on_accent, theme.on_accent_muted)
        } else if is_selected {
            (theme.text, theme.text)
        } else {
            (theme.text, theme.text_muted)
        };
        let label = format!("{}、{}、{}", self.leading, self.text, self.note);
        div()
            .id(ElementId::from(("row", self.index)))
            .role(Role::ListBoxOption)
            .aria_label(label)
            .aria_selected(is_selected)
            .aria_position_in_set(self.index + 1)
            .aria_size_of_set(self.count)
            .flex()
            .items_center()
            .gap_3()
            .w_full()
            .h(ROW_HEIGHT)
            .pl_3()
            .pr_1()
            .rounded(px(6.))
            .text_color(text)
            .map(|this| {
                if is_emphasized {
                    this.aria_active_descendant().bg(theme.accent)
                } else if is_selected {
                    this.aria_active_descendant().bg(theme.selection)
                } else {
                    let hover = theme.hover;
                    this.hover(move |style| style.bg(hover))
                }
            })
            .child(
                column("leading", self.leading)
                    .w(relative(LEADING_RATIO))
                    .max_w(MAX_LEADING_WIDTH)
                    .flex_none()
                    .text_color(muted),
            )
            .child(column("text", self.text).flex_1().min_w_0())
            .child(div().text_size(CAPTION).text_color(muted).child(self.note))
            .child(
                div()
                    .flex()
                    .flex_none()
                    // ボタンを続けて押しても、行のクリックとして扱わない。
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(buttons(is_emphasized.then_some(theme.on_accent))),
            )
    }
}

/// 行の右端のボタンを作る。キーボードの操作は、一覧が受け取る。
///
/// `tint` は、強調した行の中でのアイコンの色である。
pub fn row_button(
    id: (&'static str, usize),
    icon: IconName,
    label: String,
    tint: Option<Hsla>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    icon_button(id, icon, label)
        .tab_stop(false)
        .when_some(tint, Styled::text_color)
        .on_click(once(on_click))
        .into_any_element()
}

/// キーボードの操作の対象であることを、一覧の外側に描く線で示す。`color` が `None` の場合は
/// 描かない。
///
/// GPUI Kit の線は、内容のはみ出しを隠す部品では見えないため、影で描く。GPUI は、影を部品の内側にも
/// 塗る。内側を隠すため、一覧の背景を `background` で必ず塗る。
fn focus_ring(style: StyleRefinement, color: Option<Hsla>, background: Hsla) -> StyleRefinement {
    let Some(color) = color else {
        return style;
    };
    let mut ring = BoxShadow::new(px(0.), px(0.), color);
    ring.spread_radius = FOCUS_RING_WIDTH;
    style.bg(background).border_color(color).shadow(vec![ring])
}

/// 列に収まらない文字列の末尾を省略し、続きを吹き出しで表示する列を作る。
fn column(id: &'static str, text: SharedString) -> Stateful<Div> {
    let is_shortened = Rc::new(Cell::new(false));
    div()
        .id(id)
        .h_full()
        .child(shortened_text(&text, "", is_shortened.clone()))
        .tooltip(move |window, cx| {
            // GPUI は、吹き出しを出さないことを選べない。省略していない時は、何も描かない。
            if is_shortened.get() {
                Tooltip::new(text.clone())
                    .max_w(MAX_TOOLTIP_WIDTH)
                    .build(window, cx)
            } else {
                cx.new(|_| EmptyView).into()
            }
        })
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Keystroke, TestAppContext};

    use super::*;

    #[gpui_kit::test]
    fn keys_select_and_operate_rows(cx: &mut TestAppContext) {
        let list = cx.new(|cx| ListState::new(cx));
        list.update(cx, |list, _| {
            let send = |list: &mut ListState, key: &'static str, is_held| {
                let event = KeyDownEvent {
                    keystroke: Keystroke::parse(key).unwrap(),
                    is_held,
                    prefer_character_input: false,
                };
                let command = list.handle_key(&event, 3);
                (list.selected(), command)
            };
            // 押し続けると、選択だけを移す。
            assert_eq!(send(list, "down", true), (Some(0), None));
            assert_eq!(send(list, "backspace", true), (Some(0), None));
            assert_eq!(send(list, "enter", true), (Some(0), None));
            list.select(None);

            let mut press = |key| send(list, key, false);
            assert_eq!(press("backspace"), (None, None));
            assert_eq!(press("down"), (Some(0), None));
            assert_eq!(press("down"), (Some(1), None));
            assert_eq!(press("enter"), (Some(1), Some(Command::Open(1))));
            assert_eq!(press("backspace"), (Some(1), Some(Command::Remove(1))));
            assert_eq!(press("pageup"), (Some(0), None));
            assert_eq!(press("pagedown"), (Some(2), None));
            for (key, expected) in [("pageup", 2), ("pagedown", 0)] {
                list.select(None);
                assert_eq!(send(list, key, false), (Some(expected), None));
            }
            list.select(Some(2));
            list.limit(2);
            assert_eq!(list.selected(), Some(1));
            list.limit(0);
            assert_eq!(list.selected(), None);
        });
    }
}
