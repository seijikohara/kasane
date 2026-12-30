//! GPUI のウィンドウに対応する、AppKit のビューとウィンドウの操作。

use std::sync::OnceLock;

use objc2::{
    Message as _,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool, ClassBuilder, Sel},
    sel,
};
use objc2_app_kit::{NSView, NSWindow};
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

/// ウィンドウが、キーボードの操作の対象になることを拒む。
///
/// GPUI のウィンドウは、常に対象になることを認める。手前のアプリに重ねるパネルでは、次の問題が
/// 起きる。
///
/// - パネルをクリックすると、手前のアプリに入力できなくなる。
/// - VoiceOver は、表示したウィンドウを操作の対象にする。候補ウィンドウが対象になると、macOS が
///   入力先との接続を切り、入力の途中で確定する。
///
/// 判定のメソッドだけを置き換えたクラスに替え、対象になることを拒む。
///
/// # Errors
///
/// ウィンドウのクラスを替えられない場合にエラーを返す。
pub fn refuse_keyboard_focus(window: &NSWindow) -> anyhow::Result<()> {
    const extern "C-unwind" fn refuse(_: &AnyObject, _: Sel) -> Bool {
        Bool::NO
    }

    static CLASS: OnceLock<Option<&'static AnyClass>> = OnceLock::new();

    let object: &AnyObject = window.as_ref();
    let superclass = object.class();
    let class = CLASS
        .get_or_init(|| {
            let mut builder = ClassBuilder::new(c"KasanePanel", superclass)?;
            for method in [sel!(canBecomeKeyWindow), sel!(canBecomeMainWindow)] {
                // SAFETY: どちらのメソッドも引数がなく、`BOOL` を返す。
                unsafe {
                    builder.add_method(method, refuse as extern "C-unwind" fn(_, _) -> _);
                }
            }
            Some(builder.register())
        })
        .filter(|class| class.superclass() == Some(superclass))
        .ok_or_else(|| anyhow::anyhow!("パネルのクラスを作れない"))?;
    // SAFETY: `class` は、現在のクラスの直接の派生クラスであり、インスタンス変数を加えない。
    // 置き換えるメソッドの型は、元のメソッドと一致する。このコードは、ウィンドウを操作する
    // メインスレッドで動く。
    unsafe { AnyObject::set_class(object, class) };
    Ok(())
}
