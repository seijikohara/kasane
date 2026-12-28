//! メニューバーの入力メニューに追加する項目。

use std::path::Path;

use objc2::rc::Retained;
use objc2::{MainThreadOnly as _, runtime::Sel, sel};
use objc2_app_kit::{
    NSApplicationActivationOptions, NSApplicationActivationPolicy, NSControlStateValueOff,
    NSControlStateValueOn, NSMenu, NSMenuItem, NSRunningApplication, NSWorkspace,
    NSWorkspaceOpenConfiguration,
};
use objc2_foundation::{MainThreadMarker, NSArray, NSBundle, NSString, ns_string};

use crate::{SETTINGS_ARGUMENT, storage::Preferences};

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

/// 設定画面を開く。設定画面は、Dock に表示する別のプロセスで動く。
pub(super) fn open_settings() {
    let bundle = NSBundle::mainBundle();
    let is_app = Path::new(&bundle.bundlePath().to_string())
        .extension()
        .is_some_and(|extension| extension == "app");
    let (Some(identifier), true) = (bundle.bundleIdentifier(), is_app) else {
        log::warn!("アプリのバンドルの外で動いているため、設定画面を開けない");
        return;
    };
    let running = NSRunningApplication::runningApplicationsWithBundleIdentifier(&identifier)
        .iter()
        .find(|app| app.activationPolicy() == NSApplicationActivationPolicy::Regular);
    if let Some(running) = running {
        running.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
        return;
    }
    let configuration = NSWorkspaceOpenConfiguration::configuration();
    configuration.setCreatesNewApplicationInstance(true);
    configuration.setArguments(&NSArray::from_retained_slice(&[NSString::from_str(
        SETTINGS_ARGUMENT,
    )]));
    NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(
        &bundle.bundleURL(),
        &configuration,
        None,
    );
}
