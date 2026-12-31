//! GPUI のウィンドウに対応する、AppKit のビューとウィンドウの操作。
//!
//! GPUI Kit は、パネルの種類、重なりの順、操作の対象の拒否を変える機能を持たないため、AppKit を
//! 直接使う。

use std::{mem, ptr};

use anyhow::Context as _;
use objc2::{
    ClassType as _, Message as _,
    rc::Retained,
    runtime::{AnyObject, Bool, Imp, Sel},
    sel,
};
use objc2_app_kit::{NSPanel, NSView, NSWindow, NSWindowStyleMask};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// GPUI が描画するビューを返す。
///
/// 返したビューとウィンドウの操作は、GPUI の処理を直接呼び出すことがある。操作は、GPUI がアプリの
/// 状態を更新していない間に行う。
///
/// # Errors
///
/// AppKit のウィンドウを持たない、テスト用のウィンドウではエラーを返す。
pub fn view(window: &gpui_kit::Window) -> anyhow::Result<Retained<NSView>> {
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

/// GPUI のパネルから、表示していないタイトルバーを除く。
///
/// macOS は、タイトルバーを持つウィンドウの角を切り取る。角の丸みは macOS の版で異なるため、
/// パネルが描く枠線が角で途切れる。
pub fn remove_title_bar(window: &NSWindow) {
    window.setStyleMask(window.styleMask() - NSWindowStyleMask::Titled);
}

/// GPUI のパネルが、キーボードの操作の対象になることを拒む。プロセスのすべてのパネルに適用する。
///
/// GPUI のパネルは、常に対象になることを認める。手前のアプリに重ねるパネルでは、次の問題が
/// 起きる。
///
/// - パネルをクリックすると、手前のアプリに入力できなくなる。
/// - VoiceOver は、表示したウィンドウを操作の対象にする。候補ウィンドウが対象になると、macOS が
///   入力先との接続を切り、入力の途中で確定する。
///
/// `window` のクラスを派生クラスに替える方法は使わない。`NSWindow` は、作成の時に自身の監視を
/// 始める。監視の後にクラスを替えると、ウィンドウを閉じる時に例外が発生する。
///
/// # Errors
///
/// `window` が GPUI のパネルではない場合にエラーを返す。
pub fn refuse_keyboard_focus(window: &NSWindow) -> anyhow::Result<()> {
    const extern "C-unwind" fn refuse(_: &AnyObject, _: Sel) -> Bool {
        Bool::NO
    }

    let object: &AnyObject = window.as_ref();
    for selector in [sel!(canBecomeKeyWindow), sel!(canBecomeMainWindow)] {
        let method = object
            .class()
            .instance_method(selector)
            .filter(|method| {
                // AppKit のメソッドを置き換えると、他のウィンドウの動作も変わる。
                NSPanel::class()
                    .instance_method(selector)
                    .is_some_and(|original| !ptr::eq(*method, original))
            })
            .with_context(|| format!("GPUI のパネルに、{selector} のメソッドがない"))?;
        // SAFETY: どちらのメソッドも引数がなく、`BOOL` を返す。`refuse` の型は、元のメソッドと
        // 一致する。
        unsafe {
            method.set_implementation(mem::transmute::<
                extern "C-unwind" fn(&AnyObject, Sel) -> Bool,
                Imp,
            >(refuse));
        }
    }
    Ok(())
}
