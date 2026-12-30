//! 設定画面のコマンド、キーの割り当て、メニュー。

#![expect(
    clippy::derive_partial_eq_without_eq,
    reason = "GPUI の `actions!` が作る型である"
)]

use gpui::{App, KeyBinding, Menu, MenuItem, OsAction, SystemMenuType, actions};
use objc2::sel;
use objc2_app_kit::NSApplication;
use objc2_foundation::{MainThreadMarker, NSString, NSUserDefaults, ns_string};

use crate::ui::text_input;

/// 設定画面のキーの割り当てが有効な範囲。
pub(super) const WINDOW_CONTEXT: &str = "Settings";

/// ユーザーガイドの場所。
const GUIDE: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/blob/main/docs/guide.md");

const VIEW_MENU: &str = "表示";
const FULL_SCREEN_ITEM: &str = "フルスクリーンにする";
const WINDOW_MENU: &str = "ウインドウ";
const HELP_MENU: &str = "ヘルプ";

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
        /// ウィンドウの大きさを、画面に合う大きさと元の大きさの間で切り替える。
        Zoom,
        /// フルスクリーンの表示を切り替える。
        ToggleFullScreen,
        /// ユーザーガイドを開く。
        OpenGuide,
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

/// macOS が、フルスクリーンの項目をメニューに加えることを防ぐ。アプリを起動する前に呼び出す。
///
/// GPUI はメニューに delegate を設定する。delegate があるメニューには、同じ働きの項目が
/// ある場合も、macOS が項目を加える。
pub(super) fn disable_automatic_full_screen_item() {
    NSUserDefaults::standardUserDefaults()
        .setBool_forKey(false, ns_string!("NSFullScreenMenuItemEverywhere"));
}

/// コマンド、キーの割り当て、メニューを登録する。
pub(super) fn init(cx: &mut App) {
    text_input::init(cx);

    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &OpenGuide, cx| cx.open_url(GUIDE));

    let window = Some(WINDOW_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("alt-cmd-h", HideOthers, None),
        KeyBinding::new("cmd-w", CloseWindow, window),
        KeyBinding::new("cmd-m", Minimize, window),
        KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, window),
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
        Menu::new(VIEW_MENU).items([MenuItem::action(FULL_SCREEN_ITEM, ToggleFullScreen)]),
        Menu::new(WINDOW_MENU).items([
            MenuItem::action("しまう", Minimize),
            MenuItem::action("拡大/縮小", Zoom),
            MenuItem::separator(),
            MenuItem::action("閉じる", CloseWindow),
        ]),
        Menu::new(HELP_MENU).items([MenuItem::action("Kasane ユーザーガイド", OpenGuide)]),
    ]);
    if let Some(main_thread) = MainThreadMarker::new() {
        assign_system_menus(main_thread);
    }
}

/// 標準の役割を持つメニューと項目を、macOS に伝える。
///
/// - ウインドウのメニューに、macOS がウィンドウの一覧と配置の項目を加える。
/// - ヘルプのメニューに、macOS が検索の入力欄を加える。
/// - フルスクリーンの項目の名前を、表示の状態に合わせて macOS が変える。
///
/// GPUI は、英語の名前のウインドウのメニューだけを伝える。
fn assign_system_menus(main_thread: MainThreadMarker) {
    let application = NSApplication::sharedApplication(main_thread);
    let Some(menu) = application.mainMenu() else {
        return;
    };
    let submenu = |title: &str| {
        menu.itemWithTitle(&NSString::from_str(title))
            .and_then(|item| item.submenu())
    };
    application.setWindowsMenu(submenu(WINDOW_MENU).as_deref());
    application.setHelpMenu(submenu(HELP_MENU).as_deref());
    if let Some(item) = submenu(VIEW_MENU)
        .and_then(|menu| menu.itemWithTitle(&NSString::from_str(FULL_SCREEN_ITEM)))
    {
        // SAFETY: `toggleFullScreen:` は、送信元の項目だけを引数に取る。対象を指定しないため、
        // macOS が手前のウィンドウに送る。
        unsafe {
            item.setTarget(None);
            item.setAction(Some(sel!(toggleFullScreen:)));
        }
    }
}
