//! 候補ウィンドウの表示と位置。
//!
//! 候補ウィンドウは、入力先のアプリからキーボードの操作の対象を奪わないパネルである。
//! プロセスに 1 つだけ作り、入力欄の間で共有する。
//!
//! `NSWindow` の操作は、GPUI の処理を直接呼び出す。GPUI がアプリの状態を更新している間に
//! 操作すると panic するため、すべての操作を更新の外で行う。

use std::cell::RefCell;

use gpui::{
    AppContext as _, AsyncApp, Bounds, Pixels, WindowBackgroundAppearance, WindowBounds,
    WindowHandle, WindowKind, WindowOptions, point, px, size,
};
use kasane_engine::{converter::Suggestion, session::Panel};
use objc2::rc::Retained;
use objc2_app_kit::{NSAccessibility as _, NSPopUpMenuWindowLevel, NSScreen, NSView, NSWindow};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize};

use super::client::Line;
use crate::{
    accessibility,
    storage::CandidateSize,
    theme,
    ui::{
        candidate_panel::{self, Action, CandidatePanel, Layout},
        native,
    },
};

/// 行と候補ウィンドウの間隔。
const LINE_GAP: f64 = 4.;

/// 1 つの画面の範囲。
#[derive(Clone, Copy, Debug)]
struct Screen {
    /// 画面の全体。
    frame: NSRect,
    /// Dock とメニューバーを除く範囲。
    visible: NSRect,
}

/// 候補ウィンドウ。
pub(super) struct PanelWindow {
    app: AsyncApp,
    handle: WindowHandle<CandidatePanel>,
    window: Retained<NSWindow>,
    view: Retained<NSView>,
    main_thread: MainThreadMarker,
    /// 最後に読み上げを依頼した文。
    announced: RefCell<Option<String>>,
}

impl PanelWindow {
    /// 非表示のウィンドウを作る。
    #[expect(
        clippy::future_not_send,
        reason = "ウィンドウの操作は、メインスレッドだけで行う"
    )]
    pub(super) async fn open(
        app: AsyncApp,
        on_action: impl Fn(Action, &mut gpui::App) + 'static,
    ) -> anyhow::Result<Self> {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)),
                size(px(200.), px(200.)),
            ))),
            titlebar: None,
            focus: false,
            show: false,
            kind: WindowKind::PopUp,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            // 入力先のアプリが前面にあるため、候補ウィンドウは常に非アクティブである。
            inactive_frame_interval: None,
            window_background: WindowBackgroundAppearance::Transparent,
            ..WindowOptions::default()
        };
        let handle = app
            .open_window(options, |window, cx| {
                cx.new(|cx| CandidatePanel::new(on_action, window, cx))
            })
            .await?;
        let view = app.update(|cx| handle.update(cx, |_, window, _| native::view(window)))??;
        let window = view
            .window()
            .ok_or_else(|| anyhow::anyhow!("ビューがウィンドウに属していない"))?;
        let main_thread =
            MainThreadMarker::new().ok_or_else(|| anyhow::anyhow!("メインスレッドではない"))?;
        window.setHidesOnDeactivate(false);
        native::remove_title_bar(&window);
        native::refuse_keyboard_focus(&window)?;
        let this = Self {
            app,
            handle,
            window,
            view,
            main_thread,
            announced: RefCell::default(),
        };
        this.warm_up();
        Ok(this)
    }

    /// 非表示のまま 1 回描画する。最初の描画は、描画の処理のコンパイルとフォントの読み込みに
    /// 時間がかかる。起動の時に済ませることで、最初のキー入力の応答を遅らせない。
    fn warm_up(&self) {
        let sample = Panel::Suggestions {
            items: vec![Suggestion {
                reading: String::new(),
                surface: "漢字かな ABC".to_owned(),
            }],
            selected: None,
        };
        if self
            .update(&sample, CandidateSize::default(), Pixels::MAX)
            .is_some()
        {
            self.draw();
        }
    }

    /// `line` の近くに内容を表示する。`level` は、入力先のウィンドウの重なりの順序である。
    pub(super) fn show(&self, panel: &Panel, size: CandidateSize, line: Line, level: isize) {
        if !self.window.isVisible() {
            self.app
                .update(|cx| theme::refresh(cx.window_appearance(), cx));
        }
        let screens: Vec<Screen> = NSScreen::screens(self.main_thread)
            .iter()
            .map(|screen| Screen {
                frame: screen.frame(),
                visible: screen.visibleFrame(),
            })
            .collect();
        let area = area(&line, &screens);
        let Some(layout) = self.update(panel, size, max_height(&line, area)) else {
            return;
        };
        self.window
            .setLevel(NSPopUpMenuWindowLevel.max(level.saturating_add(1)));
        self.window
            .setFrame_display(place(&line, &layout, area), false);
        // 描画の前に表示すると、前回の内容が一瞬見える。
        self.draw();
        // VoiceOver のカーソルは、表示したウィンドウに移り、選択の変化に追従しない。ウィンドウを
        // 支援技術の要素から外すことで入力中の文に留め、選択の変化は `announce` で伝える。
        // `setAccessibilityHidden` では、カーソルの移動を防げない。VoiceOver を使わない時は、
        // 音声コントロールのように、画面の部品を操作する支援技術のために公開する。
        self.window
            .setAccessibilityElement(!accessibility::is_voice_over_enabled());
        self.window.orderFrontRegardless();
        self.window.invalidateShadow();
        self.announce(panel);
    }

    /// 選択している候補が変わった時に、読み上げを依頼する。
    ///
    /// 候補ウィンドウはキーボードの操作の対象にならないため、スクリーンリーダーは選択の
    /// 変化に気付かない。
    fn announce(&self, panel: &Panel) {
        let text = candidate_panel::announcement(panel);
        if self.announced.replace(text.clone()) != text
            && let Some(text) = text
        {
            accessibility::announce(&text, self.main_thread);
        }
    }

    /// 内容を置き換え、内容に合う寸法を返す。
    fn update(&self, panel: &Panel, size: CandidateSize, max_height: Pixels) -> Option<Layout> {
        self.app
            .update(|cx| {
                self.handle.update(cx, |view, window, cx| {
                    view.show(panel, size, max_height, window, cx)
                })
            })
            .inspect_err(|error| log::error!("候補ウィンドウを更新できない: {error:#}"))
            .ok()
    }

    /// 現在の内容を、画面の更新を待たずに描画する。
    fn draw(&self) {
        self.view.setNeedsDisplay(true);
        self.view.displayIfNeeded();
    }

    /// 非表示にする。
    pub(super) fn hide(&self) {
        self.announced.take();
        if self.window.isVisible() {
            self.window.orderOut(None);
        }
    }
}

/// ウィンドウを置ける範囲の、左下と右上の位置。
type Area = (NSPoint, NSPoint);

/// 行がある画面のうち、ウィンドウを置ける範囲を返す。
fn area(line: &Line, screens: &[Screen]) -> Area {
    let origin = line.rect.origin;
    // 行は、Dock やメニューバーの横にあることもある。
    let visible = screens
        .iter()
        .find(|screen| {
            let NSRect { origin: min, size } = screen.frame;
            (min.x..min.x + size.width).contains(&origin.x)
                && (min.y..min.y + size.height).contains(&origin.y)
        })
        .map(|screen| screen.visible);
    visible.map_or(
        (
            NSPoint::new(f64::MIN, f64::MIN),
            NSPoint::new(f64::MAX, f64::MAX),
        ),
        |NSRect { origin, size }| {
            let max = NSPoint::new(origin.x + size.width, origin.y + size.height);
            (origin, max)
        },
    )
}

/// 行に重ならずに置ける、ウィンドウの高さの上限を返す。横書きでは、行の下と上の広い側を使う。
fn max_height(line: &Line, (min, max): Area) -> Pixels {
    let height = if line.is_vertical {
        max.y - min.y
    } else {
        let bottom = line.rect.origin.y;
        let top = bottom + line.rect.size.height;
        (bottom - min.y).max(max.y - top) - LINE_GAP
    };
    height.into()
}

/// ウィンドウの範囲を決める。
///
/// 横書きでは行の下に、縦書きでは行の左に置く。次の行がある側である。画面に収まらない場合は、
/// 行の反対側に置く。
fn place(line: &Line, layout: &Layout, (min, max): Area) -> NSRect {
    let size = NSSize::new(layout.size.width.to_f64(), layout.size.height.to_f64());
    let NSRect {
        origin,
        size: line_size,
    } = line.rect;
    let (right, top) = (origin.x + line_size.width, origin.y + line_size.height);
    let position = if line.is_vertical {
        let x = if origin.x - LINE_GAP - size.width >= min.x {
            origin.x - LINE_GAP - size.width
        } else {
            (right + LINE_GAP).min(max.x - size.width)
        };
        let y = (top - size.height).min(max.y - size.height).max(min.y);
        NSPoint::new(x, y)
    } else {
        let y = if origin.y - LINE_GAP - size.height >= min.y {
            origin.y - LINE_GAP - size.height
        } else {
            (top + LINE_GAP).min(max.y - size.height)
        };
        let x = (origin.x - layout.text_inset.to_f64())
            .min(max.x - size.width)
            .max(min.x);
        NSPoint::new(x, y)
    };
    NSRect::new(position, size)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 下の 80 の範囲に Dock がある画面。
    const SCREEN: Screen = Screen {
        frame: NSRect {
            origin: NSPoint { x: 0., y: 0. },
            size: NSSize {
                width: 1_000.,
                height: 800.,
            },
        },
        visible: NSRect {
            origin: NSPoint { x: 0., y: 80. },
            size: NSSize {
                width: 1_000.,
                height: 700.,
            },
        },
    };

    const LAYOUT: Layout = Layout {
        size: size(px(200.), px(100.)),
        text_inset: px(13.),
    };

    fn origin(x: f64, y: f64) -> (f64, f64) {
        let line = Line {
            rect: NSRect::new(NSPoint::new(x, y), NSSize::new(1., 20.)),
            is_vertical: false,
        };
        let frame = place(&line, &LAYOUT, area(&line, &[SCREEN]));
        (frame.origin.x, frame.origin.y)
    }

    #[test]
    fn uses_the_larger_side_of_the_line() {
        let height = |y, is_vertical| {
            let line = Line {
                rect: NSRect::new(NSPoint::new(300., y), NSSize::new(1., 20.)),
                is_vertical,
            };
            max_height(&line, area(&line, &[SCREEN]))
        };
        assert_eq!(height(500., false), px(416.));
        assert_eq!(height(300., false), px(456.));
        assert_eq!(height(300., true), px(700.));
    }

    #[test]
    fn appears_below_the_line() {
        assert_eq!(origin(300., 400.), (287., 296.));
    }

    #[test]
    fn moves_above_the_line_at_the_bottom_of_the_screen() {
        assert_eq!(origin(300., 150.), (287., 174.));
    }

    #[test]
    fn moves_above_a_line_beside_the_dock() {
        assert_eq!(origin(300., 20.), (287., 44.));
    }

    #[test]
    fn stays_on_the_screen() {
        assert_eq!(origin(990., 400.).0, 800.);
        assert_eq!(origin(2., 400.).0, 0.);
    }

    #[test]
    fn appears_beside_a_vertical_line() {
        let origin = |x, y| {
            let line = Line {
                rect: NSRect::new(NSPoint::new(x, y), NSSize::new(20., 1.)),
                is_vertical: true,
            };
            let frame = place(&line, &LAYOUT, area(&line, &[SCREEN]));
            (frame.origin.x, frame.origin.y)
        };
        assert_eq!(origin(500., 400.), (296., 301.));
        assert_eq!(origin(100., 400.), (124., 301.));
        assert_eq!(origin(500., 100.), (296., 80.));
    }
}
