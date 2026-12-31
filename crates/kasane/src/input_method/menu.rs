//! メニューバーの入力メニューに追加する項目。

use std::{process::Command, thread};

use anyhow::Context as _;
use objc2::rc::Retained;
use objc2::{MainThreadOnly as _, runtime::Sel, sel};
use objc2_app_kit::{
    NSControlStateValueOff, NSControlStateValueOn, NSMenu, NSMenuItem, NSRunningApplication,
    NSWorkspace, NSWorkspaceOpenConfiguration,
};
use objc2_foundation::{MainThreadMarker, NSBundle, NSString, ns_string};

use crate::{bundle, storage::Preferences};

/// メニューを作る。項目の処理は、macOS がコントローラのメソッドとして呼び出す。
pub(super) fn build(preferences: &Preferences, main_thread: MainThreadMarker) -> Retained<NSMenu> {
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
    let Some(app) = bundle::settings() else {
        log::warn!("アプリのバンドルの外で動いているため、設定画面を開けない");
        return;
    };
    let is_running = app.bundleIdentifier().is_some_and(|identifier| {
        !NSRunningApplication::runningApplicationsWithBundleIdentifier(&identifier).is_empty()
    });
    if is_running {
        NSWorkspace::sharedWorkspace().openApplicationAtURL_configuration_completionHandler(
            &app.bundleURL(),
            &NSWorkspaceOpenConfiguration::configuration(),
            None,
        );
    } else if let Err(error) = launch(&app) {
        log::error!("設定画面を開けない: {error:#}");
    }
}

/// アプリの実行ファイルを、子プロセスとして起動する。
///
/// `NSWorkspace` で起動すると、macOS は、ダウンロードしたアプリの中のアプリの実行を止め、外側の
/// アプリとは別に許可を求める。子プロセスとして起動した場合は求めない。
fn launch(app: &NSBundle) -> anyhow::Result<()> {
    let executable = app.executablePath().context("実行ファイルがない")?;
    let mut process = Command::new(executable.to_string()).spawn()?;
    // 終了した子プロセスの記録は、親プロセスが終了を確かめるまで残る。
    thread::Builder::new()
        .name("settings".into())
        .spawn(move || process.wait())?;
    Ok(())
}
