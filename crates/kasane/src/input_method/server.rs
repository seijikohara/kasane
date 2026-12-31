//! 入力メソッドのプロセスで共有する状態。

use std::{
    cell::{Cell, OnceCell},
    io,
    rc::Rc,
    time::Duration,
};

use gpui_kit::AsyncApp;
use kasane_engine::session::Panel;
use objc2_app_kit::NSEvent;
use objc2_foundation::{MainThreadMarker, NSRect, NSSize};

use super::{
    client::{Client, Line},
    panel_window::PanelWindow,
};
use crate::host::{Host, SavedHistory};

/// 確定してから学習履歴を保存するまでの時間。続けて確定した内容を、まとめて保存する。
const SAVE_DELAY: Duration = Duration::from_secs(10);

/// 行の位置が不明な場合に使う、行の大きさ。
const FALLBACK_LINE: NSSize = NSSize {
    width: 1.,
    height: 16.,
};

thread_local! {
    static SERVER: OnceCell<Rc<Server>> = const { OnceCell::new() };
}

/// すべての入力欄で共有する状態。
pub(super) struct Server {
    pub(super) host: Host,
    pub(super) app: AsyncApp,
    panel: OnceCell<PanelWindow>,
    is_save_scheduled: Cell<bool>,
}

impl Server {
    /// 共有する状態を登録する。
    pub(super) fn install(host: Host, app: AsyncApp) {
        let server = Rc::new(Self {
            host,
            app,
            panel: OnceCell::new(),
            is_save_scheduled: Cell::new(false),
        });
        SERVER.with(|cell| {
            assert!(cell.set(server).is_ok(), "共有する状態を 2 回登録した");
        });
    }

    /// 共有する状態を返す。起動の途中では `None` を返す。
    pub(super) fn get() -> Option<Rc<Self>> {
        SERVER.with(|cell| cell.get().cloned())
    }

    pub(super) fn set_panel(&self, panel: PanelWindow) {
        if self.panel.set(panel).is_err() {
            log::error!("候補ウィンドウを 2 回作成した");
        }
    }

    pub(super) fn show_panel(&self, panel: &Panel, client: &Client, main_thread: MainThreadMarker) {
        let Some(window) = self.panel.get() else {
            return;
        };
        let offset = match panel {
            Panel::Candidates { offset, .. } => *offset,
            Panel::Suggestions { .. } => 0,
        };
        // 位置を返さないアプリでは、ポインタの近くに表示する。
        let line = client.line(offset, main_thread).unwrap_or_else(|| Line {
            rect: NSRect::new(NSEvent::mouseLocation(), FALLBACK_LINE),
            is_vertical: false,
        });
        let size = self.host.preferences().candidate_size;
        window.show(panel, size, line, client.window_level());
    }

    pub(super) fn hide_panel(&self) {
        if let Some(window) = self.panel.get() {
            window.hide();
        }
    }

    /// 学習履歴の保存を予約する。書き込みは、キー入力を妨げない別のスレッドで行う。
    pub(super) fn save_history_later(self: &Rc<Self>) {
        if !self.host.has_unsaved_history() || self.is_save_scheduled.replace(true) {
            return;
        }
        let server = self.clone();
        self.app
            .spawn(async move |cx| {
                let executor = cx.background_executor().clone();
                executor.timer(SAVE_DELAY).await;
                server.is_save_scheduled.set(false);
                if let Some(save) = server.host.prepare_history_save() {
                    let result = executor.spawn(async move { save.write() }).await;
                    server.finish_history_save(result);
                }
            })
            .detach();
    }

    /// 学習履歴を、すぐに保存する。
    pub(super) fn save_history(&self) {
        if let Some(save) = self.host.prepare_history_save() {
            self.finish_history_save(save.write());
        }
    }

    /// 保存の結果を記録する。失敗した場合は、次に確定した時に再び保存する。
    fn finish_history_save(&self, result: io::Result<SavedHistory>) {
        match result {
            Ok(saved) => self.host.finish_history_save(&saved),
            Err(error) => log::error!("学習履歴を保存できない: {error}"),
        }
    }
}
