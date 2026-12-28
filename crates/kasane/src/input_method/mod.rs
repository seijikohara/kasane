//! 入力メソッドのプロセス。
//!
//! macOS は、入力メソッドを常駐するアプリとして起動する。入力メソッドは、
//! InputMethodKit を通して、各アプリの入力欄からキー入力を受け取る。

mod client;
mod controller;
mod keys;
mod menu;
mod panel_window;
mod server;

use std::path::Path;

use anyhow::{Context as _, Result};
use async_channel::Receiver;
use gpui::{App, AsyncApp, WindowingRequest};
use kasane_engine::worker::Completion;
use objc2::{AllocAnyThread as _, ClassType as _, rc::Retained};
use objc2_foundation::{NSBundle, NSString, ns_string};
use objc2_input_method_kit::IMKServer;

use self::{controller::Controller, panel_window::PanelWindow, server::Server};
use crate::{
    host::{Host, Resources},
    input_source,
    storage::Storage,
    theme::Theme,
};

/// macOS が入力メソッドを探すディレクトリ。ホームディレクトリの下と、ルートの下にある。
const INSTALLATION_DIRECTORY: &str = "Library/Input Methods";

/// 入力メソッドを起動する。アプリが終了するまで戻らない。
///
/// # Errors
///
/// 辞書を開けない場合と、macOS に接続できない場合にエラーを返す。
pub fn run() -> Result<()> {
    let storage = Storage::for_user().context("ホームディレクトリが不明である")?;
    serve(&Resources::locate(), storage, connect, |_| set_up())
}

/// 設置した後の最初の起動で、入力ソースに登録し、設定画面を開く。
///
/// macOS は、登録済みの入力メソッドだけを起動する。未登録での起動は、ユーザーがアプリを
/// 開いたことを意味する。
fn set_up() {
    let bundle = NSBundle::mainBundle().bundlePath().to_string();
    let is_installed = Path::new(&bundle)
        .parent()
        .is_some_and(|directory| directory.ends_with(INSTALLATION_DIRECTORY));
    if !is_installed || input_source::is_registered() {
        return;
    }
    if let Err(error) = input_source::register() {
        log::error!("入力ソースに登録できない: {error:#}");
    }
    menu::open_settings();
}

/// 入力欄からのキー入力を処理する。アプリが終了するまで戻らない。
///
/// `connect` は、コントローラのクラスを登録した後に呼び出す。戻り値の接続を、アプリが
/// 終了するまで保持する。`on_ready` は、キー入力を処理できるようになった時に呼び出す。
/// テストは、macOS に接続する代わりに、コントローラを直接呼び出す。
///
/// # Errors
///
/// 辞書を開けない場合と、`connect` が失敗した場合にエラーを返す。
pub fn serve<C>(
    resources: &Resources,
    storage: Storage,
    connect: impl FnOnce() -> Result<C>,
    on_ready: impl FnOnce(&mut AsyncApp) + 'static,
) -> Result<()> {
    let (sender, completions) = async_channel::unbounded();
    let host = Host::new(resources, storage, move |completion| {
        // 送信の失敗は、アプリの終了を意味する。
        drop(sender.send_blocking(completion));
    })?;
    // macOS は、コントローラのクラスを名前で検索する。
    let _ = Controller::class();
    let _connection = connect()?;

    gpui_platform::application()
        .with_windowing(WindowingRequest::Headless)
        .run(move |cx| start(host, completions, on_ready, cx));
    Ok(())
}

fn start(
    host: Host,
    completions: Receiver<Completion>,
    on_ready: impl FnOnce(&mut AsyncApp) + 'static,
    cx: &mut App,
) {
    cx.set_global(Theme::for_appearance(cx.window_appearance()));
    Server::install(host, cx.to_async());

    cx.spawn(async move |cx| {
        // クリックの処理は、アプリの状態の更新の中で呼び出される。候補の選択を、更新の後に
        // 行う。
        let panel = PanelWindow::open(cx.clone(), |index, cx| {
            cx.spawn(async move |_| controller::choose(index)).detach();
        })
        .await;
        match panel {
            Ok(panel) => {
                if let Some(server) = Server::get() {
                    server.set_panel(panel);
                }
            }
            Err(error) => log::error!("候補ウィンドウを作成できない: {error:#}"),
        }
        on_ready(cx);
        while let Ok(completion) = completions.recv().await {
            controller::complete(completion);
        }
    })
    .detach();

    cx.on_app_quit(|_| {
        if let Some(server) = Server::get() {
            server.save_history();
            server.host.shut_down();
        }
        async {}
    })
    .detach();
}

/// macOS からの接続を受け付ける。
fn connect() -> Result<Retained<IMKServer>> {
    let bundle = NSBundle::mainBundle();
    let name = bundle
        .objectForInfoDictionaryKey(ns_string!("InputMethodConnectionName"))
        .and_then(|name| name.downcast::<NSString>().ok())
        .context("アプリのバンドルから起動していない")?;
    let identifier = bundle.bundleIdentifier();
    // SAFETY: Info.plist は、登録済みのコントローラのクラスを指定する。
    unsafe {
        IMKServer::initWithName_bundleIdentifier(
            IMKServer::alloc(),
            Some(&name),
            identifier.as_deref(),
        )
    }
    .context("macOS に接続できない")
}
