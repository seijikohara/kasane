//! 候補ウィンドウの表示と位置。
//!
//! 候補ウィンドウは、入力先のアプリからキーボードの操作の対象を奪わないパネルである。
//! プロセスに 1 つだけ作り、入力欄の間で共有する。
//!
//! `NSWindow` の操作は、GPUI の処理を直接呼び出す。GPUI がアプリの状態を更新している間に
//! 操作すると panic するため、すべての操作を更新の外で行う。

use std::{cell::RefCell, sync::OnceLock};

use gpui::{
    AppContext as _, AsyncApp, Bounds, WindowBackgroundAppearance, WindowBounds, WindowHandle,
    WindowKind, WindowOptions, point, px, size,
};
use kasane_engine::{converter::Suggestion, session::Panel};
use objc2::{
    Message as _,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel},
    sel,
};
use objc2_app_kit::{NSAccessibility as _, NSPopUpMenuWindowLevel, NSScreen, NSView, NSWindow};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::client::Line;
use crate::{
    accessibility,
    storage::CandidateSize,
    theme,
    ui::candidate_panel::{self, Action, CandidatePanel, Layout},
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
        let view = app.update(|cx| handle.update(cx, |_, window, _| native_view(window)))??;
        let window = view
            .window()
            .ok_or_else(|| anyhow::anyhow!("ビューがウィンドウに属していない"))?;
        let main_thread =
            MainThreadMarker::new().ok_or_else(|| anyhow::anyhow!("メインスレッドではない"))?;
        window.setHidesOnDeactivate(false);
        refuse_keyboard_focus(&window)?;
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
            .update(&sample, CandidateSize::default(), false)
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
        let Some(layout) = self.update(panel, size, line.is_vertical) else {
            return;
        };
        let screens: Vec<Screen> = NSScreen::screens(self.main_thread)
            .iter()
            .map(|screen| Screen {
                frame: screen.frame(),
                visible: screen.visibleFrame(),
            })
            .collect();
        self.window
            .setLevel(NSPopUpMenuWindowLevel.max(level.saturating_add(1)));
        self.window
            .setFrame_display(place(line, &layout, &screens), false);
        // 描画の前に表示すると、前回の内容が一瞬見える。
        self.draw();
        // VoiceOver のカーソルは、表示したウィンドウに移り、選択の変化に追従しない。隠すことで
        // 入力中の文に留め、選択の変化は `announce` で伝える。VoiceOver を使わない時は、
        // 音声コントロールのように、画面の部品を操作する支援技術のために公開する。
        let variant = std::fs::read_to_string("/tmp/kasane-variant").unwrap_or_default();
        let is_on = accessibility::is_voice_over_enabled();
        let is_applied = is_on || variant.contains("always");
        self.window
            .setAccessibilityHidden(is_applied && variant.contains("hidden"));
        self.window
            .setAccessibilityElement(!(is_applied && variant.contains("element")));
        let _ = std::fs::write("/tmp/kasane-voiceover", format!("{is_on}"));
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
    fn update(&self, panel: &Panel, size: CandidateSize, is_vertical: bool) -> Option<Layout> {
        self.app
            .update(|cx| {
                self.handle.update(cx, |view, window, cx| {
                    view.show(panel, size, is_vertical, window, cx)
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

/// ウィンドウが、キーボードの操作の対象になることを拒む。
///
/// VoiceOver は、表示したウィンドウを操作の対象にする。対象になると、macOS が入力先との接続を
/// 切り、入力の途中で確定する。GPUI のウィンドウは常に対象になることを認めるため、判定の
/// メソッドだけを置き換えたクラスに替える。
fn refuse_keyboard_focus(window: &NSWindow) -> anyhow::Result<()> {
    const extern "C-unwind" fn refuse(_: &AnyObject, _: Sel) -> Bool {
        Bool::NO
    }

    static CLASS: OnceLock<Option<&'static AnyClass>> = OnceLock::new();

    let object: &AnyObject = window.as_ref();
    let superclass = object.class();
    let class = CLASS
        .get_or_init(|| {
            let mut builder = ClassBuilder::new(c"KasaneCandidatePanel", superclass)?;
            for method in [sel!(canBecomeKeyWindow), sel!(canBecomeMainWindow)] {
                // SAFETY: どちらのメソッドも引数がなく、`BOOL` を返す。
                unsafe {
                    builder.add_method(method, refuse as extern "C-unwind" fn(_, _) -> _);
                }
            }
            Some(builder.register())
        })
        .filter(|class| class.superclass() == Some(superclass))
        .ok_or_else(|| anyhow::anyhow!("候補ウィンドウのクラスを作れない"))?;
    // SAFETY: `class` は、現在のクラスの直接の派生クラスであり、インスタンス変数を加えない。
    // 置き換えるメソッドの型は、元のメソッドと一致する。このコードは、ウィンドウを操作する
    // メインスレッドで動く。
    unsafe { AnyObject::set_class(object, class) };
    Ok(())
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

/// ウィンドウの範囲を決める。
///
/// 横書きでは行の下に、縦書きでは行の左に置く。次の行がある側である。画面に収まらない場合は、
/// 行の反対側に置く。ページを移動しても同じ側に置くため、最も大きいページで判断する。
fn place(line: Line, layout: &Layout, screens: &[Screen]) -> NSRect {
    let size = NSSize::new(layout.size.width.to_f64(), layout.size.height.to_f64());
    let (max_width, max_height) = (
        layout.max_size.width.to_f64(),
        layout.max_size.height.to_f64(),
    );
    let NSRect {
        origin,
        size: line_size,
    } = line.rect;
    let (right, top) = (origin.x + line_size.width, origin.y + line_size.height);
    // 行は、Dock やメニューバーの横にあることもある。
    let area = screens
        .iter()
        .find(|screen| {
            let NSRect { origin: min, size } = screen.frame;
            (min.x..min.x + size.width).contains(&origin.x)
                && (min.y..min.y + size.height).contains(&origin.y)
        })
        .map(|screen| screen.visible);
    let (min, max) = area.map_or(
        (
            NSPoint::new(f64::MIN, f64::MIN),
            NSPoint::new(f64::MAX, f64::MAX),
        ),
        |NSRect { origin, size }| {
            let max = NSPoint::new(origin.x + size.width, origin.y + size.height);
            (origin, max)
        },
    );
    let position = if line.is_vertical {
        let x = if origin.x - LINE_GAP - max_width >= min.x {
            origin.x - LINE_GAP - size.width
        } else {
            (right + LINE_GAP).min(max.x - size.width)
        };
        let y = (top - size.height).min(max.y - size.height).max(min.y);
        NSPoint::new(x, y)
    } else {
        let y = if origin.y - LINE_GAP - max_height >= min.y {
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

    fn layout(height: f32) -> Layout {
        Layout {
            size: size(px(200.), px(height)),
            max_size: size(px(300.), px(100.)),
            text_inset: px(13.),
        }
    }

    fn origin_of(x: f64, y: f64, height: f32) -> (f64, f64) {
        let line = Line {
            rect: NSRect::new(NSPoint::new(x, y), NSSize::new(1., 20.)),
            is_vertical: false,
        };
        let frame = place(line, &layout(height), &[SCREEN]);
        (frame.origin.x, frame.origin.y)
    }

    fn origin(x: f64, y: f64) -> (f64, f64) {
        origin_of(x, y, 100.)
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
    fn stays_on_the_same_side_when_the_page_becomes_shorter() {
        assert_eq!(origin_of(300., 150., 40.), (287., 174.));
        assert_eq!(origin_of(300., 400., 40.), (287., 356.));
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
            let frame = place(line, &layout(100.), &[SCREEN]);
            (frame.origin.x, frame.origin.y)
        };
        assert_eq!(origin(500., 400.), (296., 301.));
        assert_eq!(origin(100., 400.), (124., 301.));
        // 現在のページは収まるが、最も幅の広いページは収まらない。
        assert_eq!(origin(250., 400.), (274., 301.));
        assert_eq!(origin(500., 100.), (296., 80.));
    }
}
