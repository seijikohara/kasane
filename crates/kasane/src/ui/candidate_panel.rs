//! 候補ウィンドウの内容。

use std::rc::Rc;

use gpui::{
    App, Div, Hsla, MouseButton, Pixels, Role, SharedString, Size, TextRun, Window, div,
    prelude::*, px, size,
};
use kasane_engine::session::{PAGE_SIZE, Panel};

use crate::theme::{self, ActiveTheme as _, Theme, tabular_digits};

const FONT_SIZE: Pixels = px(15.);
const NOTE_FONT_SIZE: Pixels = px(11.);
const ROW_HEIGHT: Pixels = px(28.);
const FOOTER_HEIGHT: Pixels = px(22.);
/// 枠と項目の間の余白。
const PADDING: Pixels = px(4.);
/// 項目の中の左右の余白。
const ROW_PADDING: Pixels = px(8.);
/// 番号の列の幅。
const NUMBER_WIDTH: Pixels = px(18.);
const GAP: Pixels = px(12.);
const BORDER_WIDTH: Pixels = px(1.);
const CORNER_RADIUS: Pixels = px(9.);
const ROW_CORNER_RADIUS: Pixels = px(6.);
const MIN_WIDTH: Pixels = px(120.);
/// 長い予測は、末尾を省略して表示する。
const MAX_WIDTH: Pixels = px(480.);

/// 予測を選ぶキーの表示。
const SUGGESTION_HINT: &str = "tab";

/// 候補を選んだ時の処理。引数は、すべての候補の中での添字である。
type ChooseHandler = Rc<dyn Fn(usize, &mut App)>;

/// 表示する 1 行。
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    /// すべての候補の中での添字。
    index: usize,
    /// 数字キーで選べる候補の番号。
    number: Option<usize>,
    text: SharedString,
    note: Option<SharedString>,
    is_selected: bool,
}

/// 候補ウィンドウの内容。
pub struct CandidatePanel {
    rows: Vec<Row>,
    /// 選択している候補の位置と、候補の総数。1 ページに収まる場合は表示しない。
    position: Option<SharedString>,
    on_choose: ChooseHandler,
}

impl std::fmt::Debug for CandidatePanel {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("CandidatePanel")
            .field("rows", &self.rows)
            .finish_non_exhaustive()
    }
}

impl CandidatePanel {
    /// 空の内容を作る。
    pub fn new(
        on_choose: impl Fn(usize, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        theme::follow_appearance(window, cx).detach();
        Self {
            rows: Vec::new(),
            position: None,
            on_choose: Rc::new(on_choose),
        }
    }

    /// 内容を置き換え、内容が収まる大きさを返す。
    pub fn show(&mut self, panel: &Panel, window: &Window, cx: &mut Context<Self>) -> Size<Pixels> {
        self.rows = rows(panel);
        self.position = position(panel);
        cx.notify();
        self.preferred_size(window)
    }

    fn preferred_size(&self, window: &Window) -> Size<Pixels> {
        let width = self
            .rows
            .iter()
            .map(|row| {
                let number = if row.number.is_some() {
                    NUMBER_WIDTH
                } else {
                    px(0.)
                };
                let note = row.note.as_ref().map_or(px(0.), |note| {
                    GAP + text_width(note, NOTE_FONT_SIZE, window)
                });
                number + text_width(&row.text, FONT_SIZE, window) + note
            })
            .fold(px(0.), Pixels::max);
        let frame = (PADDING + BORDER_WIDTH) * 2.;
        let rows = ROW_HEIGHT * self.rows.len();
        let footer = if self.position.is_some() {
            FOOTER_HEIGHT
        } else {
            px(0.)
        };
        size(
            (width + ROW_PADDING * 2. + frame)
                .ceil()
                .clamp(MIN_WIDTH, MAX_WIDTH),
            rows + footer + frame,
        )
    }

    fn row(&self, row: &Row, theme: &Theme) -> impl IntoElement + use<> {
        let (text_color, muted) = if row.is_selected {
            (theme.on_accent, theme.on_accent_muted)
        } else {
            (theme.text, theme.text_muted)
        };
        let (accent, hover) = (theme.accent, theme.hover);
        let (index, on_choose) = (row.index, self.on_choose.clone());
        div()
            .id(row.index)
            .role(Role::ListBoxOption)
            .aria_label(row.text.clone())
            .aria_selected(row.is_selected)
            .flex()
            .items_center()
            .h(ROW_HEIGHT)
            .px(ROW_PADDING)
            .rounded(ROW_CORNER_RADIUS)
            .text_color(text_color)
            .map(|this| {
                if row.is_selected {
                    this.bg(accent)
                } else {
                    this.hover(move |style| style.bg(hover))
                }
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| on_choose(index, cx))
            .when_some(row.number, |this, number| {
                this.child(
                    note(muted)
                        .w(NUMBER_WIDTH)
                        .font_features(tabular_digits())
                        .child(number.to_string()),
                )
            })
            .child(div().flex_1().min_w_0().truncate().child(row.text.clone()))
            .when_some(row.note.clone(), |this, text| {
                this.child(note(muted).ml(GAP).child(text))
            })
    }
}

impl Render for CandidatePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .id("candidates")
            .role(Role::ListBox)
            .aria_label("候補")
            .size_full()
            .p(PADDING)
            .bg(theme.floating)
            .border(BORDER_WIDTH)
            .border_color(theme.border)
            .rounded(CORNER_RADIUS)
            .text_size(FONT_SIZE)
            .line_height(ROW_HEIGHT)
            .children(self.rows.iter().map(|row| self.row(row, theme)))
            .when_some(self.position.clone(), |this, position| {
                this.child(
                    note(theme.text_muted)
                        .flex()
                        .justify_end()
                        .h(FOOTER_HEIGHT)
                        .line_height(FOOTER_HEIGHT)
                        .px(ROW_PADDING)
                        .font_features(tabular_digits())
                        .child(position),
                )
            })
    }
}

/// 補足の文字の要素を作る。
fn note(color: Hsla) -> Div {
    div()
        .flex_none()
        .text_size(NOTE_FONT_SIZE)
        .text_color(color)
}

fn text_width(text: &SharedString, font_size: Pixels, window: &Window) -> Pixels {
    // 改行を含む候補は、描画の時に 1 行で表示する。
    let text: SharedString = text.replace('\n', " ").into();
    let style = window.text_style();
    let run = TextRun {
        len: text.len(),
        font: style.font(),
        color: style.color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text, font_size, &[run], None)
        .width()
}

/// 現在のページの行を作る。
fn rows(panel: &Panel) -> Vec<Row> {
    match panel {
        Panel::Candidates {
            items, selected, ..
        } => {
            let start = selected / PAGE_SIZE * PAGE_SIZE;
            items
                .iter()
                .enumerate()
                .skip(start)
                .take(PAGE_SIZE)
                .map(|(index, candidate)| Row {
                    index,
                    number: Some(index - start + 1),
                    text: candidate.surface.clone().into(),
                    note: candidate.note.map(SharedString::from),
                    is_selected: index == *selected,
                })
                .collect()
        }
        Panel::Suggestions { items, selected } => items
            .iter()
            .enumerate()
            .map(|(index, suggestion)| Row {
                index,
                number: None,
                text: suggestion.surface.clone().into(),
                note: (index == 0 && selected.is_none()).then(|| SUGGESTION_HINT.into()),
                is_selected: Some(index) == *selected,
            })
            .collect(),
    }
}

fn position(panel: &Panel) -> Option<SharedString> {
    match panel {
        Panel::Candidates {
            items, selected, ..
        } if items.len() > PAGE_SIZE => Some(format!("{} / {}", selected + 1, items.len()).into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use kasane_engine::{converter::Suggestion, session::Panel};

    use super::*;

    fn suggestions(selected: Option<usize>) -> Panel {
        Panel::Suggestions {
            items: ["今日は", "今日中"]
                .map(|surface| Suggestion {
                    reading: String::new(),
                    surface: surface.to_owned(),
                })
                .to_vec(),
            selected,
        }
    }

    #[test]
    fn shows_the_key_until_a_suggestion_is_selected() {
        let notes =
            |panel| -> Vec<bool> { rows(&panel).iter().map(|row| row.note.is_some()).collect() };
        assert_eq!(notes(suggestions(None)), [true, false]);
        assert_eq!(notes(suggestions(Some(1))), [false, false]);
        assert_eq!(position(&suggestions(None)), None);
    }
}
