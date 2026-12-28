//! メニューバーの入力メニューに追加する項目。

use objc2::rc::Retained;
use objc2::{MainThreadOnly as _, runtime::Sel, sel};
use objc2_app_kit::{
    NSControlStateValueOff, NSControlStateValueOn, NSMenu, NSMenuItem, NSWorkspace,
    NSWorkspaceOpenConfiguration,
};
use objc2_foundation::{MainThreadMarker, NSString, ns_string};

use crate::{bundle, storage::Preferences};

/// メニューを作る。項目の処理は、macOS がコントローラのメソッドとして呼び出す。
pub(super) fn build(preferences: Preferences, main_thread: MainThreadMarker) -> Retained<NSMenu> {
    let menu = NSMenu::new(main_thread);
    let toggle = |title, action, is_on| {
        let item = item(title, action, main_thread);
        item.setState(if is_on {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
        item
    };
    menu.addItem(&toggle(
        "ライブ変換",
        sel!(toggleLiveConversion:),
        preferences.input.live_conversion,
    ));
    menu.addItem(&toggle(
        "AI 変換",
        sel!(toggleLanguageModel:),
        preferences.language_model,
    ));
    menu.addItem(&NSMenuItem::separatorItem(main_thread));
    menu.addItem(&item("設定…", sel!(showPreferences:), main_thread));
    menu
}

fn item(title: &str, action: Sel, main_thread: MainThreadMarker) -> Retained<NSMenuItem> {
    // SAFETY: コントローラは、`action` のメソッドを実装する。
    unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(main_thread),
            &NSString::from_str(title),
            Some(action),
            ns_string!(""),
        )
    }
}

/// 設定画面のアプリを開く。すでに開いている場合は、手前に表示する。
pub(super) fn open_settings() {
    let Some(app) = bundle::settings_app() else {
        log::warn!("アプリのバンドルの外で動いているため、設定画面を開けない");
        return;
    };
    NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(
        &app,
        &NSWorkspaceOpenConfiguration::configuration(),
        None,
    );
}
