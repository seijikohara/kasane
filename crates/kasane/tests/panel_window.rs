//! 案内のパネルと同じ設定のパネルを開き、キー入力の対象にならないことを確かめて閉じる。
//!
//! 閉じる時の例外はプロセスを終えるため、独立したプロセスで試験する。
#![allow(clippy::unwrap_used, reason = "失敗した時にテストを終える")]

use std::time::Duration;

use gpui::{
    AppContext as _, AsyncApp, Context, Empty, IntoElement, Render, Window, WindowKind,
    WindowOptions,
};
use kasane::ui::native;

/// パネルを閉じる処理が終わるまで待つ時間。
const SETTLE_TIME: Duration = Duration::from_millis(400);

/// 内容のないパネル。
struct EmptyPanel;

impl Render for EmptyPanel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

async fn closes_a_panel(cx: &mut AsyncApp) {
    let options = WindowOptions {
        focus: false,
        show: false,
        kind: WindowKind::PopUp,
        ..WindowOptions::default()
    };
    let panel = cx
        .open_window(options, |_, cx| cx.new(|_| EmptyPanel))
        .await
        .unwrap();
    let view = panel
        .update(cx, |_, window, _| native::view(window))
        .unwrap()
        .unwrap();
    let window = view.window().unwrap();
    native::remove_title_bar(&window);
    native::refuse_keyboard_focus(&window).unwrap();
    assert!(!window.canBecomeKeyWindow());
    assert!(!window.canBecomeMainWindow());
    drop((view, window));
    panel
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.background_executor().timer(SETTLE_TIME).await;
}

fn main() {
    env_logger::init();
    gpui_platform::application().run(|cx| {
        cx.spawn(async move |cx| {
            closes_a_panel(cx).await;
            println!("パネルを閉じた");
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
}
