//! 候補ウィンドウの内容。

use std::rc::Rc;

use gpui::{
    App, Div, Hsla, MouseButton, Pixels, Role, ScrollEvent, SharedString, Size, Stateful, TextRun,
    Window, div, prelude::*, px, size,
};
use kasane_engine::session::{PAGE_SIZE, Panel};

use crate::{
    storage::CandidateSize,
    theme::{self, ActiveTheme as _, Theme, tabular_digits},
};

/// 候補の文字の大きさで決まる寸法。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Metrics {
    font_size: Pixels,
    note_font_size: Pixels,
    row_height: Pixels,
    /// 番号の列の幅。
    number_width: Pixels,
}

impl Metrics {
    const fn new(size: CandidateSize) -> Self {
        let (font_size, note_font_size, row_height, number_width) = match size {
            CandidateSize::Small => (13., 10., 24., 16.),
            CandidateSize::Medium => (15., 11., 28., 18.),
            CandidateSize::Large => (20., 14., 36., 24.),
        };
        Self {
            font_size: px(font_size),
            note_font_size: px(note_font_size),
            row_height: px(row_height),
            number_width: px(number_width),
        }
    }
}

const FOOTER_HEIGHT: Pixels = px(24.);
/// ページを移動するボタンの幅。
const PAGE_BUTTON_WIDTH: Pixels = px(24.);
/// 1 ページを移動するために必要な、スクロールの量。
const SCROLL_PER_PAGE: Pixels = px(60.);
/// 枠と項目の間の余白。
const PADDING: Pixels = px(4.);
/// 項目の中の左右の余白。
const ROW_PADDING: Pixels = px(8.);
const GAP: Pixels = px(12.);
const BORDER_WIDTH: Pixels = px(1.);
const CORNER_RADIUS: Pixels = px(9.);
const ROW_CORNER_RADIUS: Pixels = px(6.);
const MIN_WIDTH: Pixels = px(120.);
/// 長い予測は、末尾を省略して表示する。
const MAX_WIDTH: Pixels = px(480.);

/// 予測を選ぶキーの表示。
const SUGGESTION_HINT: &str = "tab";

/// マウスの操作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// 候補を選ぶ。値は、すべての候補の中での添字である。
    Choose(usize),
    /// 前のページに移る。
    PreviousPage,
    /// 次のページに移る。
    NextPage,
}

type ActionHandler = Rc<dyn Fn(Action, &mut App)>;

/// 内容に合うウィンドウの寸法。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// 内容が収まる大きさ。
    pub size: Size<Pixels>,
    /// 行が最も多いページの高さ。
    pub max_height: Pixels,
    /// ウィンドウの左端から、候補の文字までの距離。
    pub text_inset: Pixels,
}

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
    /// 候補の総数。
    count: usize,
    /// 選択している候補の位置と、候補の総数。1 ページに収まる場合は表示しない。
    position: Option<SharedString>,
    metrics: Metrics,
    /// ページを移動していないスクロールの量。
    scrolled: Pixels,
    on_action: ActionHandler,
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
        on_action: impl Fn(Action, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        theme::follow_appearance(window, cx).detach();
        Self {
            rows: Vec::new(),
            count: 0,
            position: None,
            metrics: Metrics::new(CandidateSize::default()),
            scrolled: px(0.),
            on_action: Rc::new(on_action),
        }
    }

    /// 内容を置き換え、内容に合う寸法を返す。
    pub fn show(
        &mut self,
        panel: &Panel,
        size: CandidateSize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Layout {
        self.rows = rows(panel);
        self.count = count(panel);
        self.position = position(panel);
        self.metrics = Metrics::new(size);
        cx.notify();
        self.layout(window)
    }

    fn layout(&self, window: &Window) -> Layout {
        let metrics = self.metrics;
        let width = self
            .rows
            .iter()
            .map(|row| {
                let number = if row.number.is_some() {
                    metrics.number_width
                } else {
                    px(0.)
                };
                let note = row.note.as_ref().map_or(px(0.), |note| {
                    GAP + text_width(note, metrics.note_font_size, window)
                });
                number + text_width(&row.text, metrics.font_size, window) + note
            })
            .fold(px(0.), Pixels::max);
        let frame = (PADDING + BORDER_WIDTH) * 2.;
        let footer = if self.position.is_some() {
            FOOTER_HEIGHT
        } else {
            px(0.)
        };
        let height = |rows: usize| metrics.row_height * rows + footer + frame;
        let is_numbered = self.rows.iter().any(|row| row.number.is_some());
        let number = if is_numbered {
            metrics.number_width
        } else {
            px(0.)
        };
        Layout {
            size: size(
                (width + ROW_PADDING * 2. + frame)
                    .ceil()
                    .clamp(MIN_WIDTH, MAX_WIDTH),
                height(self.rows.len()),
            ),
            max_height: height(self.count.min(PAGE_SIZE)),
            text_inset: PADDING + BORDER_WIDTH + ROW_PADDING + number,
        }
    }

    /// スクロールの量が 1 ページ分に達した時に、ページを移動する。
    fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.position.is_none() {
            return;
        }
        self.scrolled += event.delta.pixel_delta(self.metrics.row_height).y;
        if self.scrolled.abs() < SCROLL_PER_PAGE {
            return;
        }
        let action = if self.scrolled > px(0.) {
            Action::PreviousPage
        } else {
            Action::NextPage
        };
        self.scrolled = px(0.);
        (self.on_action)(action, cx);
    }

    fn row(&self, row: &Row, theme: &Theme) -> impl IntoElement + use<> {
        let (text_color, muted) = if row.is_selected {
            (theme.on_accent, theme.on_accent_muted)
        } else {
            (theme.text, theme.text_muted)
        };
        let (accent, hover) = (theme.accent, theme.hover);
        let (index, on_action) = (row.index, self.on_action.clone());
        let metrics = self.metrics;
        div()
            .id(row.index)
            .role(Role::ListBoxOption)
            .aria_label(row.label())
            .aria_selected(row.is_selected)
            .aria_position_in_set(row.index + 1)
            .aria_size_of_set(self.count)
            .flex()
            .items_center()
            .h(metrics.row_height)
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
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                on_action(Action::Choose(index), cx);
            })
            .when_some(row.number, |this, number| {
                this.child(
                    note(muted, metrics)
                        .w(metrics.number_width)
                        .font_features(tabular_digits())
                        .child(number.to_string()),
                )
            })
            .child(div().flex_1().min_w_0().truncate().child(row.text.clone()))
            .when_some(row.note.clone(), |this, text| {
                this.child(note(muted, metrics).ml(GAP).child(text))
            })
    }

    /// 件数と、ページを移動するボタンを並べる。
    fn footer(&self, position: SharedString, theme: &Theme) -> Div {
        note(theme.text_muted, self.metrics)
            .flex()
            .items_center()
            .justify_end()
            .h(FOOTER_HEIGHT)
            .line_height(FOOTER_HEIGHT)
            .font_features(tabular_digits())
            .child(self.page_button("前のページ", "‹", Action::PreviousPage, theme))
            .child(position)
            .child(self.page_button("次のページ", "›", Action::NextPage, theme))
    }

    fn page_button(
        &self,
        label: &'static str,
        symbol: &'static str,
        action: Action,
        theme: &Theme,
    ) -> Stateful<Div> {
        let (hover, on_action) = (theme.hover, self.on_action.clone());
        div()
            .id(label)
            .role(Role::Button)
            .aria_label(label)
            .flex()
            .justify_center()
            .w(PAGE_BUTTON_WIDTH)
            .rounded(ROW_CORNER_RADIUS)
            .hover(move |style| style.bg(hover))
            .on_mouse_down(MouseButton::Left, move |_, _, cx| on_action(action, cx))
            .child(symbol)
    }
}

impl Row {
    /// スクリーンリーダー用の名前を返す。表記が同じ読みの候補を、補足で区別できる。
    fn label(&self) -> SharedString {
        match &self.note {
            Some(note) if self.number.is_some() => format!("{}、{note}", self.text).into(),
            _ => self.text.clone(),
        }
    }
}

/// 選択している候補を読み上げる文を作る。選択していない場合は `None` を返す。
#[must_use]
pub fn announcement(panel: &Panel) -> Option<String> {
    let row = rows(panel).into_iter().find(|row| row.is_selected)?;
    Some(format!(
        "{}、{} / {}",
        row.label(),
        row.index + 1,
        count(panel)
    ))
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
            .text_size(self.metrics.font_size)
            .line_height(self.metrics.row_height)
            .on_scroll(cx.listener(Self::scroll))
            .children(self.rows.iter().map(|row| self.row(row, theme)))
            .when_some(self.position.clone(), |this, position| {
                this.child(self.footer(position, theme))
            })
    }
}

/// 補足の文字の要素を作る。
fn note(color: Hsla, metrics: Metrics) -> Div {
    div()
        .flex_none()
        .text_size(metrics.note_font_size)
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

const fn count(panel: &Panel) -> usize {
    match panel {
        Panel::Candidates { items, .. } => items.len(),
        Panel::Suggestions { items, .. } => items.len(),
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
    use std::cell::RefCell;

    use gpui::{ScrollDelta, TestAppContext, point};
    use kasane_engine::{
        converter::{Candidate, Suggestion},
        session::Panel,
    };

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

    fn candidates(count: usize, selected: usize) -> Panel {
        let candidate =
            |index| Candidate::new(format!("候補{index}"), (index == 1).then_some("ひらがな"));
        Panel::Candidates {
            items: (0..count).map(candidate).collect(),
            selected,
            offset: 0,
        }
    }

    #[test]
    fn announces_the_selected_candidate() {
        let text = |panel| announcement(&panel);
        assert_eq!(text(candidates(12, 1)).unwrap(), "候補1、ひらがな、2 / 12");
        assert_eq!(text(candidates(12, 10)).unwrap(), "候補10、11 / 12");
        assert_eq!(text(suggestions(None)), None);
        assert_eq!(text(suggestions(Some(1))).unwrap(), "今日中、2 / 2");
    }

    #[gpui::test]
    fn keeps_the_height_of_the_longest_page(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::dark()));
        let (view, cx) =
            cx.add_window_view(|window, cx| CandidatePanel::new(|_, _| {}, window, cx));
        let mut layout = |panel: &Panel, size| {
            view.update_in(cx, |view, window, cx| view.show(panel, size, window, cx))
        };
        let first = layout(&candidates(12, 0), CandidateSize::Medium);
        let last = layout(&candidates(12, 11), CandidateSize::Medium);
        assert!(last.size.height < first.size.height);
        assert_eq!(first.max_height, first.size.height);
        assert_eq!(last.max_height, first.size.height);
        let large = layout(&candidates(12, 0), CandidateSize::Large);
        assert!(large.size.height > first.size.height);
    }

    #[gpui::test]
    fn turns_pages_with_the_scroll_wheel(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::dark()));
        let actions = Rc::new(RefCell::new(Vec::new()));
        let (view, cx) = {
            let actions = actions.clone();
            cx.add_window_view(move |window, cx| {
                CandidatePanel::new(
                    move |action, _| actions.borrow_mut().push(action),
                    window,
                    cx,
                )
            })
        };
        let mut scroll = |panel: &Panel, distance: f32| {
            view.update_in(cx, |view, window, cx| {
                view.show(panel, CandidateSize::Medium, window, cx);
            });
            cx.simulate_event(ScrollEvent {
                position: point(px(20.), px(20.)),
                delta: ScrollDelta::Pixels(point(px(0.), px(distance))),
                ..ScrollEvent::default()
            });
        };
        scroll(&candidates(12, 0), -40.);
        assert!(actions.borrow().is_empty());
        scroll(&candidates(12, 0), -40.);
        scroll(&candidates(12, 9), 80.);
        // 1 ページに収まる候補では、移動するページがない。
        scroll(&candidates(3, 0), -200.);
        assert_eq!(*actions.borrow(), [Action::NextPage, Action::PreviousPage]);
    }
}
