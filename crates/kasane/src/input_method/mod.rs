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

use anyhow::{Context as _, Result};
use async_channel::Receiver;
use gpui::{App, AsyncApp, WindowingRequest};
use kasane_engine::worker::Completion;
use objc2::{AllocAnyThread as _, ClassType as _, rc::Retained};
use objc2_foundation::{MainThreadMarker, NSBundle, NSString, ns_string};
use objc2_input_method_kit::IMKServer;

use self::{controller::Controller, panel_window::PanelWindow, server::Server};
use crate::{
    accessibility,
    host::{Host, Resources},
    input_source,
    storage::Storage,
    theme::Theme,
};

/// 入力メソッドを起動する。アプリが終了するまで戻らない。
///
/// # Errors
///
/// 辞書を開けない場合と、macOS に接続できない場合にエラーを返す。
pub fn run() -> Result<()> {
    let storage = Storage::for_user().context("ホームディレクトリが不明である")?;
    let main_thread = MainThreadMarker::new().context("メインスレッドではない")?;
    serve(&Resources::locate(), storage, connect, move |_| {
        set_up(main_thread);
    })
}

/// 入力ソースに追加する前の起動で、macOS に登録し、設定画面を開く。
///
/// macOS は、入力ソースに追加した入力メソッドだけを起動する。追加の前の起動は、利用者が
/// アプリを開いたことを意味する。設定画面は、追加の手順を表示する。
fn set_up(main_thread: MainThreadMarker) {
    if !input_source::is_installed() || input_source::is_added(main_thread) {
        return;
    }
    if let Err(error) = input_source::register(main_thread) {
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
    cx.set_global(Theme::for_appearance(
        cx.window_appearance(),
        accessibility::increases_contrast(),
    ));
    Server::install(host, cx.to_async());

    cx.spawn(async move |cx| {
        // マウスの操作の処理は、アプリの状態の更新の中で呼び出される。候補の選択を、更新の後に
        // 行う。
        let panel = PanelWindow::open(cx.clone(), |action, cx| {
            cx.spawn(async move |_| controller::perform(action))
                .detach();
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
    let identifier = bundle
        .bundleIdentifier()
        .context("アプリのバンドルに識別子がない")?;
    // SAFETY: 2 つの引数は `nil` ではない。Info.plist は、登録済みのコントローラのクラスを
    // 指定する。
    unsafe {
        IMKServer::initWithName_bundleIdentifier(IMKServer::alloc(), Some(&name), Some(&identifier))
    }
    .context("macOS に接続できない")
}
