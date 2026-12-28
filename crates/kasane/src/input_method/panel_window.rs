//! 候補ウィンドウの表示と位置。
//!
//! 候補ウィンドウは、入力先のアプリからキーボードの操作の対象を奪わないパネルである。
//! プロセスに 1 つだけ作り、入力欄の間で共有する。
//!
//! `NSWindow` の操作は、GPUI の処理を直接呼び出す。GPUI がアプリの状態を更新している間に
//! 操作すると panic するため、すべての操作を更新の外で行う。

use gpui::{
    AppContext as _, AsyncApp, Bounds, Pixels, Size, WindowBackgroundAppearance, WindowBounds,
    WindowHandle, WindowKind, WindowOptions, point, px, size,
};
use kasane_engine::{converter::Suggestion, session::Panel};
use objc2::{Message as _, rc::Retained};
use objc2_app_kit::{NSPopUpMenuWindowLevel, NSScreen, NSView, NSWindow};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::ui::candidate_panel::CandidatePanel;

/// 行と候補ウィンドウの間隔。
const LINE_GAP: f64 = 4.;
/// 候補の文字と未確定の文字列の左端を揃えるための、ウィンドウの移動量。
const TEXT_INSET: f64 = 13.;

/// 候補ウィンドウ。
pub(super) struct PanelWindow {
    app: AsyncApp,
    handle: WindowHandle<CandidatePanel>,
    window: Retained<NSWindow>,
    view: Retained<NSView>,
    main_thread: MainThreadMarker,
}

impl PanelWindow {
    /// 非表示のウィンドウを作る。
    pub(super) async fn open(
        app: AsyncApp,
        on_choose: impl Fn(usize, &mut gpui::App) + 'static,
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
                cx.new(|cx| CandidatePanel::new(on_choose, window, cx))
            })
            .await?;
        let view = app.update(|cx| handle.update(cx, |_, window, _| native_view(window)))??;
        let window = view
            .window()
            .ok_or_else(|| anyhow::anyhow!("ビューがウィンドウに属していない"))?;
        let main_thread =
            MainThreadMarker::new().ok_or_else(|| anyhow::anyhow!("メインスレッドではない"))?;
        window.setHidesOnDeactivate(false);
        let this = Self {
            app,
            handle,
            window,
            view,
            main_thread,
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
        if self.update(&sample).is_some() {
            self.draw();
        }
    }

    /// `line` の近くに内容を表示する。`level` は、入力先のウィンドウの重なりの順序である。
    pub(super) fn show(&self, panel: &Panel, line: NSRect, level: isize) {
        let Some(content) = self.update(panel) else {
            return;
        };
        let screens: Vec<NSRect> = NSScreen::screens(self.main_thread)
            .iter()
            .map(|screen| screen.visibleFrame())
            .collect();
        self.window
            .setLevel(NSPopUpMenuWindowLevel.max(level.saturating_add(1)));
        self.window
            .setFrame_display(place(line, content, &screens), false);
        // 描画の前に表示すると、前回の内容が一瞬見える。
        self.draw();
        self.window.orderFrontRegardless();
        self.window.invalidateShadow();
    }

    /// 内容を置き換え、内容が収まる大きさを返す。
    fn update(&self, panel: &Panel) -> Option<Size<Pixels>> {
        self.app
            .update(|cx| {
                self.handle
                    .update(cx, |view, window, cx| view.show(panel, window, cx))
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
        if self.window.isVisible() {
            self.window.orderOut(None);
        }
    }
}

fn native_view(window: &gpui::Window) -> anyhow::Result<Retained<NSView>> {
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window)
        .map_err(|error| anyhow::anyhow!("ウィンドウを取得できない: {error}"))?
        .as_raw()
    else {
        anyhow::bail!("AppKit のウィンドウではない");
    };
    // SAFETY: GPUI は、開いているウィンドウのビューのポインタを返す。このコードは、ビューを
    // 所有するメインスレッドで動く。
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    Ok(view.retain())
}

/// ウィンドウの範囲を決める。行の下に置き、画面に収まらない場合は行の上に置く。
fn place(line: NSRect, content: Size<Pixels>, screens: &[NSRect]) -> NSRect {
    let size = NSSize::new(content.width.to_f64(), content.height.to_f64());
    let below = line.origin.y - LINE_GAP - size.height;
    let above = line.origin.y + line.size.height + LINE_GAP;
    let left = line.origin.x - TEXT_INSET;

    let Some(screen) = screens.iter().find(|screen| {
        let right = screen.origin.x + screen.size.width;
        let top = screen.origin.y + screen.size.height;
        (screen.origin.x..right).contains(&line.origin.x)
            && line.origin.y < top
            && line.origin.y + line.size.height > screen.origin.y
    }) else {
        return NSRect::new(NSPoint::new(left, below), size);
    };
    let y = if below >= screen.origin.y {
        below
    } else {
        above.min(screen.origin.y + screen.size.height - size.height)
    };
    let last_x = screen.origin.x + screen.size.width - size.width;
    let x = left.min(last_x).max(screen.origin.x);
    NSRect::new(NSPoint::new(x, y), size)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: NSRect = NSRect {
        origin: NSPoint { x: 0., y: 0. },
        size: NSSize {
            width: 1_000.,
            height: 800.,
        },
    };

    fn origin(x: f64, y: f64) -> (f64, f64) {
        let line = NSRect::new(NSPoint::new(x, y), NSSize::new(1., 20.));
        let frame = place(line, size(px(200.), px(100.)), &[SCREEN]);
        (frame.origin.x, frame.origin.y)
    }

    #[test]
    fn appears_below_the_line() {
        assert_eq!(origin(300., 400.), (287., 296.));
    }

    #[test]
    fn moves_above_the_line_at_the_bottom_of_the_screen() {
        assert_eq!(origin(300., 50.), (287., 74.));
    }

    #[test]
    fn stays_on_the_screen() {
        assert_eq!(origin(990., 400.).0, 800.);
        assert_eq!(origin(2., 400.).0, 0.);
    }
}
