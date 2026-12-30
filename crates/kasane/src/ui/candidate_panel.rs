//! 候補ウィンドウの内容。

use std::{
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{
    AccessibleAction, App, Div, Hsla, MouseButton, Pixels, Role, ScrollDelta, ScrollEvent,
    SharedString, Size, Stateful, TextRun, TouchPhase, Window, div, prelude::*, px, size,
};
use kasane_engine::session::{Forgetting, PAGE_SIZE, Panel};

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
/// スクロールがこの時間だけ途切れると、次のスクロールを新しい操作として扱う。
const SCROLL_PAUSE: Duration = Duration::from_millis(150);
/// 枠と項目の間の余白。
const PADDING: Pixels = px(4.);
/// 項目の中の左右の余白。
const ROW_PADDING: Pixels = px(8.);
const GAP: Pixels = px(12.);
const BORDER_WIDTH: Pixels = px(1.);
/// 手前のアプリに重ねるパネルの、角の丸み。
pub const CORNER_RADIUS: Pixels = px(9.);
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    /// すべてのページが収まる大きさ。ページを移動するボタンを続けてクリックできるように、
    /// ページを移動しても変えない。高さは、指定した上限を超えない。
    pub size: Size<Pixels>,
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
    /// 選択している候補の位置と、候補の総数。すべての候補を表示する場合は `None` になる。
    position: Option<SharedString>,
    /// 直前の操作の結果。
    notice: Option<&'static str>,
    metrics: Metrics,
    /// ページを移動していないスクロールの量。
    scrolled: Pixels,
    /// ページを移動した後の、残りのスクロールを無視する期限。
    ignored_until: Option<Instant>,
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
            notice: None,
            metrics: Metrics::new(CandidateSize::default()),
            scrolled: px(0.),
            ignored_until: None,
            on_action: Rc::new(on_action),
        }
    }

    /// 内容を置き換え、内容に合う寸法を返す。
    pub fn show(
        &mut self,
        panel: &Panel,
        size: CandidateSize,
        max_height: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Layout {
        self.count = count(panel);
        self.notice = notice(panel);
        self.metrics = Metrics::new(size);
        let row_count = self.row_count(max_height);
        self.position = position(panel, row_count);
        self.rows = rows(panel, visible(panel, row_count));
        self.scrolled = px(0.);
        cx.notify();
        self.layout(&rows(panel, 0..self.count), row_count, window)
    }

    /// 1 ページに表示する行の数を返す。画面が低く、`max_height` に 1 ページのすべての行が
    /// 収まらない場合は、行を減らす。
    fn row_count(&self, max_height: Pixels) -> usize {
        let count = self.count.min(PAGE_SIZE);
        let row_height = self.metrics.row_height;
        let fits = |rows: usize, footer| row_height * rows + footer + frame() <= max_height;
        let footer = if self.has_pages() || self.notice.is_some() {
            FOOTER_HEIGHT
        } else {
            px(0.)
        };
        if fits(count, footer) {
            return count;
        }
        // 表示しない行があることを、件数で示す。
        (1..count)
            .rev()
            .find(|&rows| fits(rows, FOOTER_HEIGHT))
            .unwrap_or(1)
    }

    const fn has_pages(&self) -> bool {
        self.count > PAGE_SIZE
    }

    /// 行が収まるウィンドウの幅を返す。
    fn width(&self, rows: &[Row], window: &Window) -> Pixels {
        let metrics = self.metrics;
        let width = rows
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
        let pager = if self.position.is_some() {
            let widest = position_text(self.count, self.count);
            text_width(&widest, metrics.note_font_size, window) + PAGE_BUTTON_WIDTH * 2.
        } else {
            px(0.)
        };
        let notice = self.notice.map_or(px(0.), |notice| {
            ROW_PADDING * 2. + text_width(&notice.into(), metrics.note_font_size, window)
        });
        ((width + ROW_PADDING * 2.).max(notice + pager) + frame())
            .ceil()
            .clamp(MIN_WIDTH, MAX_WIDTH)
    }

    /// すべてのページの行から、寸法を求める。
    fn layout(&self, rows: &[Row], row_count: usize, window: &Window) -> Layout {
        let metrics = self.metrics;
        let footer = if self.position.is_some() || self.notice.is_some() {
            FOOTER_HEIGHT
        } else {
            px(0.)
        };
        let height = metrics.row_height * row_count + footer + frame();
        let is_numbered = self.rows.iter().any(|row| row.number.is_some());
        let number = if is_numbered {
            metrics.number_width
        } else {
            px(0.)
        };
        Layout {
            size: size(self.width(rows, window), height),
            text_inset: PADDING + BORDER_WIDTH + ROW_PADDING + number,
        }
    }

    /// スクロールの量が 1 ページ分に達した時に、ページを移動する。
    ///
    /// トラックパッドの 1 回の操作では、1 ページだけ移動する。指を離した後も慣性で続く
    /// スクロールが、目的のページを通り過ぎないためである。
    fn scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.has_pages() {
            return;
        }
        let is_trackpad = matches!(event.delta, ScrollDelta::Pixels(_));
        let now = cx.background_executor().now();
        if event.touch_phase == TouchPhase::Started {
            self.scrolled = px(0.);
            self.ignored_until = None;
        }
        if is_trackpad && self.ignored_until.is_some_and(|until| now < until) {
            self.ignored_until = Some(now + SCROLL_PAUSE);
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
        self.ignored_until = is_trackpad.then(|| now + SCROLL_PAUSE);
        (self.on_action)(action, cx);
    }

    fn row(&self, row: &Row, theme: &Theme) -> impl IntoElement + use<> {
        let (text_color, muted) = if row.is_selected {
            (theme.on_accent, theme.on_accent_muted)
        } else {
            (theme.text, theme.text_muted)
        };
        let (accent, hover) = (theme.accent, theme.hover);
        let action = Action::Choose(row.index);
        let (on_action, on_press) = (self.on_action.clone(), self.on_action.clone());
        let metrics = self.metrics;
        div()
            .id(row.index)
            .role(Role::ListBoxOption)
            .aria_label(row.label())
            .aria_selected(row.is_selected)
            .aria_position_in_set(row.index + 1)
            .aria_size_of_set(self.count)
            .flex()
            .flex_none()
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
            .on_mouse_down(MouseButton::Left, move |_, _, cx| on_action(action, cx))
            .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                on_press(action, cx);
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

    /// 直前の操作の結果、件数、ページを移動するボタンを並べる。
    fn footer(&self, theme: &Theme) -> Div {
        note(theme.text_muted, self.metrics)
            .flex()
            .items_center()
            .justify_end()
            // 最後のページの行が少ない時も、ボタンの位置を変えない。
            .mt_auto()
            .h(FOOTER_HEIGHT)
            .line_height(FOOTER_HEIGHT)
            .font_features(tabular_digits())
            .when_some(self.notice, |this, notice| {
                this.child(div().flex_1().px(ROW_PADDING).child(notice))
            })
            .when_some(self.position.clone(), |this, position| {
                if self.has_pages() {
                    this.child(self.page_button("前のページ", "‹", Action::PreviousPage, theme))
                        .child(position)
                        .child(self.page_button("次のページ", "›", Action::NextPage, theme))
                } else {
                    this.child(div().px(ROW_PADDING).child(position))
                }
            })
    }

    fn page_button(
        &self,
        label: &'static str,
        symbol: &'static str,
        action: Action,
        theme: &Theme,
    ) -> Stateful<Div> {
        let hover = theme.hover;
        let (on_action, on_press) = (self.on_action.clone(), self.on_action.clone());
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
            .on_a11y_action(AccessibleAction::Click, move |_, _, cx| {
                on_press(action, cx);
            })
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
    let row = rows(panel, page(panel))
        .into_iter()
        .find(|row| row.is_selected)?;
    let candidate = format!("{}、{} / {}", row.label(), row.index + 1, count(panel));
    Some(match notice(panel) {
        Some(notice) => format!("{notice}、{candidate}"),
        None => candidate,
    })
}

impl Render for CandidatePanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .id("candidates")
            .role(Role::ListBox)
            .aria_label("候補")
            .flex()
            .flex_col()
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
            .when(self.position.is_some() || self.notice.is_some(), |this| {
                this.child(self.footer(theme))
            })
    }
}

/// 枠と余白が占める、上下または左右の合計を返す。
fn frame() -> Pixels {
    (PADDING + BORDER_WIDTH) * 2.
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

/// 現在のページにある候補の、添字の範囲を返す。
fn page(panel: &Panel) -> Range<usize> {
    let count = count(panel);
    match panel {
        Panel::Candidates { selected, .. } => {
            let start = selected / PAGE_SIZE * PAGE_SIZE;
            start..(start + PAGE_SIZE).min(count)
        }
        Panel::Suggestions { .. } => 0..count,
    }
}

/// 現在のページのうち、表示する候補の添字の範囲を返す。選択している候補を必ず含める。
fn visible(panel: &Panel, row_count: usize) -> Range<usize> {
    let page = page(panel);
    let selected = match panel {
        Panel::Candidates { selected, .. } => *selected,
        Panel::Suggestions { selected, .. } => selected.unwrap_or(page.start),
    };
    let start = page.start.max((selected + 1).saturating_sub(row_count));
    start..(start + row_count).min(page.end)
}

/// `range` にある候補の行を作る。
fn rows(panel: &Panel, range: Range<usize>) -> Vec<Row> {
    match panel {
        Panel::Candidates {
            items, selected, ..
        } => items
            .iter()
            .enumerate()
            .take(range.end)
            .skip(range.start)
            .map(|(index, candidate)| Row {
                index,
                number: Some(index % PAGE_SIZE + 1),
                text: candidate.surface.clone().into(),
                note: candidate.note.map(SharedString::from),
                is_selected: index == *selected,
            })
            .collect(),
        Panel::Suggestions { items, selected } => items
            .iter()
            .enumerate()
            .take(range.end)
            .skip(range.start)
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

/// 選択している候補の位置を表す文を返す。`row_count` の行にすべての候補が収まる場合は `None` を
/// 返す。
fn position(panel: &Panel, row_count: usize) -> Option<SharedString> {
    let count = count(panel);
    let selected = match panel {
        Panel::Candidates { selected, .. } => *selected,
        Panel::Suggestions { selected, .. } => selected.unwrap_or(0),
    };
    (count > row_count).then(|| position_text(selected + 1, count))
}

/// 直前の操作の結果を説明する文を返す。
const fn notice(panel: &Panel) -> Option<&'static str> {
    match panel {
        Panel::Candidates {
            forgetting: Some(forgetting),
            ..
        } => Some(match forgetting {
            Forgetting::Removed => "学習を削除した",
            Forgetting::NotLearned => "学習していない",
        }),
        _ => None,
    }
}

fn position_text(number: usize, count: usize) -> SharedString {
    format!("{number} / {count}").into()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui::{TestAppContext, VisualTestContext, point};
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
        let notes = |panel| -> Vec<bool> {
            rows(&panel, page(&panel))
                .iter()
                .map(|row| row.note.is_some())
                .collect()
        };
        assert_eq!(notes(suggestions(None)), [true, false]);
        assert_eq!(notes(suggestions(Some(1))), [false, false]);
        assert_eq!(position(&suggestions(None), PAGE_SIZE), None);
    }

    fn candidates(count: usize, selected: usize) -> Panel {
        let candidate = |index| {
            let candidate = Candidate::new(format!("候補{index}"));
            if index == 1 {
                candidate.with_note("ひらがな")
            } else {
                candidate
            }
        };
        Panel::Candidates {
            items: (0..count).map(candidate).collect(),
            selected,
            offset: 0,
            forgetting: None,
        }
    }

    fn after_forgetting(mut panel: Panel, result: Forgetting) -> Panel {
        if let Panel::Candidates { forgetting, .. } = &mut panel {
            *forgetting = Some(result);
        }
        panel
    }

    #[test]
    fn announces_the_selected_candidate() {
        let text = |panel| announcement(&panel);
        assert_eq!(text(candidates(12, 1)).unwrap(), "候補1、ひらがな、2 / 12");
        assert_eq!(text(candidates(12, 10)).unwrap(), "候補10、11 / 12");
        assert_eq!(text(suggestions(None)), None);
        assert_eq!(text(suggestions(Some(1))).unwrap(), "今日中、2 / 2");
        assert_eq!(
            text(after_forgetting(candidates(2, 0), Forgetting::Removed)).unwrap(),
            "学習を削除した、候補0、1 / 2"
        );
    }

    #[gpui::test]
    fn makes_room_for_the_result_of_forgetting(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::dark()));
        let (view, cx) =
            cx.add_window_view(|window, cx| CandidatePanel::new(|_, _| {}, window, cx));
        for count in [2, 12] {
            let [before, after] = [
                candidates(count, 0),
                after_forgetting(candidates(count, 0), Forgetting::Removed),
            ]
            .map(|panel| {
                view.update_in(cx, |view, window, cx| {
                    view.show(&panel, CandidateSize::Small, Pixels::MAX, window, cx)
                        .size
                })
            });
            assert!(after.width >= before.width);
            // 件数を表示する一覧では、同じ行に結果を加える。
            let has_new_row = after.height > before.height;
            assert_eq!(has_new_row, count == 2);
        }
    }

    #[gpui::test]
    fn grows_with_the_text_and_the_number_of_rows(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::dark()));
        let (view, cx) =
            cx.add_window_view(|window, cx| CandidatePanel::new(|_, _| {}, window, cx));
        let mut height = |count, size| {
            view.update_in(cx, |view, window, cx| {
                view.show(&candidates(count, 0), size, Pixels::MAX, window, cx)
                    .size
                    .height
            })
        };
        let few = height(3, CandidateSize::Medium);
        let many = height(9, CandidateSize::Medium);
        assert!(few < many);
        assert!(many < height(9, CandidateSize::Large));
    }

    #[test]
    fn keeps_the_selected_candidate_visible() {
        let visible = |count, selected| visible(&candidates(count, selected), 4);
        assert_eq!(visible(20, 0), 0..4);
        assert_eq!(visible(20, 3), 0..4);
        assert_eq!(visible(20, 4), 1..5);
        assert_eq!(visible(20, 8), 5..9);
        // 次のページの行を混ぜない。
        assert_eq!(visible(20, 9), 9..13);
        assert_eq!(visible(20, 19), 18..20);
        assert_eq!(visible(2, 1), 0..2);
    }

    #[gpui::test]
    fn shows_fewer_rows_on_a_short_screen(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::dark()));
        let (view, cx) =
            cx.add_window_view(|window, cx| CandidatePanel::new(|_, _| {}, window, cx));
        let mut show = |count, max_height| {
            view.update_in(cx, |view, window, cx| {
                let panel = candidates(count, 8);
                let layout = view.show(&panel, CandidateSize::Medium, max_height, window, cx);
                assert!(view.rows.iter().any(|row| row.is_selected));
                (layout.size.height, view.rows.len(), view.position.is_some())
            })
        };
        // 9 行の高さは、件数の行がない場合に 262、ある場合に 286 である。
        assert_eq!(show(9, px(262.)), (px(262.), 9, false));
        assert_eq!(show(9, px(261.)), (px(258.), 8, true));
        assert_eq!(show(20, px(286.)), (px(286.), 9, true));
        assert_eq!(show(20, px(200.)), (px(174.), 5, true));
        assert_eq!(show(20, px(10.)), (px(62.), 1, true));
    }

    #[gpui::test]
    fn keeps_the_size_on_every_page(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::dark()));
        let (view, cx) =
            cx.add_window_view(|window, cx| CandidatePanel::new(|_, _| {}, window, cx));
        let panel = |selected| {
            let surface = |index| match index {
                10 => "ABC".to_owned(),
                19 => "長い候補".repeat(4),
                _ => "短".to_owned(),
            };
            Panel::Candidates {
                items: (0..20)
                    .map(|index| Candidate::new(surface(index)))
                    .collect(),
                selected,
                offset: 0,
                forgetting: None,
            }
        };
        let [first, second, last] = [0, 9, 19].map(|selected| {
            view.update_in(cx, |view, window, cx| {
                view.show(
                    &panel(selected),
                    CandidateSize::Medium,
                    Pixels::MAX,
                    window,
                    cx,
                )
            })
        });
        assert_eq!(first, second);
        assert_eq!(first, last);
    }

    #[gpui::test]
    fn makes_room_for_the_page_buttons(cx: &mut TestAppContext) {
        cx.update(|cx| cx.set_global(Theme::dark()));
        let (view, cx) =
            cx.add_window_view(|window, cx| CandidatePanel::new(|_, _| {}, window, cx));
        view.update_in(cx, |view, window, cx| {
            let panel = Panel::Candidates {
                items: vec![Candidate::new("亜"); 1_000],
                selected: 0,
                offset: 0,
                forgetting: None,
            };
            let layout = view.show(&panel, CandidateSize::Large, Pixels::MAX, window, cx);
            let position = text_width(
                &position_text(1_000, 1_000),
                view.metrics.note_font_size,
                window,
            );
            assert!(layout.size.width >= position + PAGE_BUTTON_WIDTH * 2.);
        });
    }

    #[gpui::test]
    fn turns_pages_by_scrolling(cx: &mut TestAppContext) {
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
        let show = |count, cx: &mut VisualTestContext| {
            view.update_in(cx, |view, window, cx| {
                let panel = candidates(count, 0);
                view.show(&panel, CandidateSize::Medium, Pixels::MAX, window, cx);
            });
        };
        let scroll = |delta, touch_phase, cx: &mut VisualTestContext| {
            cx.simulate_event(ScrollEvent {
                position: point(px(20.), px(20.)),
                delta,
                touch_phase,
                ..ScrollEvent::default()
            });
            actions.take()
        };
        let pixels = |distance| ScrollDelta::Pixels(point(px(0.), px(distance)));
        let lines = |count| ScrollDelta::Lines(point(0., count));
        let (next, previous) = ([Action::NextPage], [Action::PreviousPage]);
        show(12, cx);

        // 指の動きと慣性の全体で、1 ページだけ移る。
        assert_eq!(scroll(pixels(-40.), TouchPhase::Started, cx), []);
        assert_eq!(scroll(pixels(-40.), TouchPhase::Moved, cx), next);
        for phase in [TouchPhase::Moved, TouchPhase::Ended, TouchPhase::Moved] {
            assert_eq!(scroll(pixels(-90.), phase, cx), []);
        }
        // 次の操作と、途切れた後のスクロールでは、もう一度移る。
        assert_eq!(scroll(pixels(90.), TouchPhase::Started, cx), previous);
        cx.background_executor.advance_clock(SCROLL_PAUSE);
        assert_eq!(scroll(pixels(-90.), TouchPhase::Moved, cx), next);

        // マウスのホイールは、回した量だけ移る。
        assert_eq!(scroll(lines(-3.), TouchPhase::Moved, cx), next);
        assert_eq!(scroll(lines(-3.), TouchPhase::Moved, cx), next);

        // 途中のスクロールの量を、次の一覧に持ち越さない。
        assert_eq!(scroll(lines(-2.), TouchPhase::Moved, cx), []);
        show(12, cx);
        assert_eq!(scroll(lines(-1.), TouchPhase::Moved, cx), []);

        // 1 ページに収まる候補では、移動するページがない。
        show(3, cx);
        assert_eq!(scroll(lines(-9.), TouchPhase::Moved, cx), []);
    }
}
