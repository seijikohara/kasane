//! GPUI のウィンドウに対応する、AppKit のビューの取得。

use objc2::{Message as _, rc::Retained};
use objc2_app_kit::NSView;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// GPUI が描画するビューを返す。
///
/// 返したビューとウィンドウの操作は、GPUI の処理を直接呼び出すことがある。操作は、GPUI がアプリの
/// 状態を更新していない間に行う。
///
/// # Errors
///
/// AppKit のウィンドウを持たない、テスト用のウィンドウではエラーを返す。
pub fn view(window: &gpui::Window) -> anyhow::Result<Retained<NSView>> {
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
