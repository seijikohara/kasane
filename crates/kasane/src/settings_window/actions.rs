//! 設定画面のコマンド、キーの割り当て、メニュー。

#![expect(
    clippy::derive_partial_eq_without_eq,
    reason = "GPUI の `actions!` が作る型である"
)]

use gpui::{App, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType, actions};

use crate::ui::text_input;

/// 設定画面のキーの割り当てが有効な範囲。
pub(super) const WINDOW_CONTEXT: &str = "Settings";

actions!(
    settings,
    [
        /// アプリの版とライセンスを表示する。
        ShowAbout,
        /// アプリを終了する。
        Quit,
        /// アプリのウィンドウを隠す。
        Hide,
        /// 他のアプリのウィンドウを隠す。
        HideOthers,
        /// すべてのアプリのウィンドウを表示する。
        ShowAll,
        /// ウィンドウを閉じる。
        CloseWindow,
        /// ウィンドウを Dock に入れる。
        Minimize,
        /// 次の部品を、キーボードの操作の対象にする。
        FocusNextControl,
        /// 前の部品を、キーボードの操作の対象にする。
        FocusPreviousControl,
        /// 単語の編集をやめる。
        Cancel,
        /// 一覧の検索を始める。
        Find,
    ]
);

/// コマンド、キーの割り当て、メニューを登録する。
pub(super) fn init(cx: &mut App) {
    text_input::init(cx);

    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());

    let window = Some(WINDOW_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-w", CloseWindow, window),
        KeyBinding::new("cmd-m", Minimize, window),
        KeyBinding::new("tab", FocusNextControl, window),
        KeyBinding::new("shift-tab", FocusPreviousControl, window),
        KeyBinding::new("escape", Cancel, window),
        KeyBinding::new("cmd-f", Find, window),
    ]);
    cx.set_menus([
        Menu::new("Kasane").items([
            MenuItem::action("Kasane について", ShowAbout),
            MenuItem::separator(),
            MenuItem::os_submenu("サービス", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Kasane を隠す", Hide),
            MenuItem::action("ほかを隠す", HideOthers),
            MenuItem::action("すべてを表示", ShowAll),
            MenuItem::separator(),
            MenuItem::action("設定画面を終了", Quit),
        ]),
        Menu::new("編集").items([
            MenuItem::os_action("取り消す", text_input::Undo, OsAction::Undo),
            MenuItem::os_action("やり直す", text_input::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("カット", text_input::Cut, OsAction::Cut),
            MenuItem::os_action("コピー", text_input::Copy, OsAction::Copy),
            MenuItem::os_action("ペースト", text_input::Paste, OsAction::Paste),
            MenuItem::os_action("すべてを選択", text_input::SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action("検索", Find),
        ]),
        Menu::new("ウインドウ").items([
            MenuItem::action("しまう", Minimize),
            MenuItem::separator(),
            MenuItem::action("閉じる", CloseWindow),
        ]),
    ]);
}
