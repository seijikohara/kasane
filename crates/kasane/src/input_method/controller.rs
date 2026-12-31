//! 入力欄ごとの、macOS とエンジンの接続。

use std::{
    cell::{Cell, OnceCell, RefCell},
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};

use kasane_engine::{
    session::{Key, KeyEvent, Outcome, Reversion, Session, View},
    worker::{BackendId, Completion, ModelBackend},
};
use objc2::{
    DefinedClass as _, MainThreadOnly, Message as _, define_class, msg_send,
    rc::{Allocated, Retained, Weak},
    runtime::AnyObject,
};
use objc2_app_kit::{NSBeep, NSEvent, NSEventMask, NSEventType, NSMenu};
use objc2_foundation::{NSRange, NSString};
use objc2_input_method_kit::{IMKInputController, IMKServer};

use super::{
    client::{ANYWHERE, Client},
    keys::{self, Input},
    menu, reading,
    server::Server,
};
use crate::{
    input_source::{self, JAPANESE_MODE, ROMAN_MODE},
    storage::Preferences,
    ui::candidate_panel::Action,
};

/// 入力モードの変更を表す番号。Carbon の `kTextServiceInputModePropertyTag` に対応する。
const INPUT_MODE_TAG: isize = 0x696D_696D;

thread_local! {
    /// 入力中の入力欄。候補ウィンドウの操作と、言語モデルの遅れた結果を受け取る。
    static ACTIVE: RefCell<Option<Weak<Controller>>> = const { RefCell::new(None) };
}

/// 選択した文字列を置き換えたかどうかを確かめていない、変換し直し。
#[derive(Debug)]
struct Reconversion {
    /// 選択していた範囲。
    range: NSRange,
    /// 選択していた文字列。
    text: String,
}

/// コントローラの内部の状態。
#[derive(Default)]
pub(super) struct Ivars {
    /// 識別子と変換の状態。最初のキー入力で作る。
    session: OnceCell<(BackendId, RefCell<Session<ModelBackend>>)>,
    /// キー入力を受け取っている入力先。入力欄が有効な間だけ保持する。
    client: RefCell<Option<Client>>,
    /// 英数入力のモードかどうか。
    is_latin: Cell<bool>,
    /// 入力先が未確定の文字列を表示しているかどうか。
    is_marked: Cell<bool>,
    /// 直前にかなキーを押した時刻(秒)。ほかのキーを押すと消える。
    last_kana_press: Cell<Option<f64>>,
    /// 確かめていない変換し直し。次のキー入力で確かめる。確定、取り消し、入力先の切り替えで
    /// 消える。
    unconfirmed: RefCell<Option<Reconversion>>,
}

define_class!(
    // SAFETY:
    // - `IMKInputController` は、サブクラスを作るためのクラスである。
    // - `Controller` は `Drop` を実装しない。
    // - `toggleLiveConversion:` と `toggleLanguageModel:` の型は、メニューの項目が呼び出す
    //   `- (void)action:(id)sender` と一致する。ほかのメソッドの型は、`IMKInputController.h` と
    //   `IMKStateSetting`、`IMKServerInput` の宣言と一致する。
    #[unsafe(super(IMKInputController))]
    #[thread_kind = MainThreadOnly]
    // Info.plist の `InputMethodServerControllerClass` と一致する名前。
    #[name = "KasaneInputController"]
    #[ivars = Ivars]
    pub(super) struct Controller;

    impl Controller {
        #[unsafe(method_id(initWithServer:delegate:client:))]
        fn init_with_server(
            this: Allocated<Self>,
            server: Option<&IMKServer>,
            delegate: Option<&AnyObject>,
            client: Option<&AnyObject>,
        ) -> Option<Retained<Self>> {
            let this = this.set_ivars(Ivars::default());
            // SAFETY: 親クラスの指定初期化子であり、引数の型が一致する。
            unsafe {
                msg_send![super(this), initWithServer: server, delegate: delegate, client: client]
            }
        }

        #[unsafe(method(recognizedEvents:))]
        fn recognized_events(&self, _client: Option<&AnyObject>) -> u64 {
            // クリックを含めないことで、macOS がクリックの前に `commitComposition:` を呼び出す。
            NSEventMask::KeyDown.0
        }

        #[unsafe(method(handleEvent:client:))]
        fn handle_event(&self, event: Option<&NSEvent>, client: Option<&AnyObject>) -> bool {
            self.guard("handleEvent", || {
                let (Some(event), Some(client)) = (event, client) else {
                    return false;
                };
                event.r#type() == NSEventType::KeyDown
                    && self.handle_input(
                        keys::interpret(event),
                        Press {
                            time: event.timestamp(),
                            is_automatic: event.isARepeat(),
                        },
                        &Client::new(client.retain()),
                    )
            })
        }

        #[unsafe(method(commitComposition:))]
        fn commit_composition(&self, client: Option<&AnyObject>) {
            self.guard("commitComposition", || self.commit(client));
        }

        #[unsafe(method(activateServer:))]
        fn activate(&self, client: Option<&AnyObject>) {
            // SAFETY: 親クラスのメソッドであり、引数の型が一致する。
            let () = unsafe { msg_send![super(self), activateServer: client] };
            self.guard("activateServer", || self.become_active(client));
        }

        #[unsafe(method(deactivateServer:))]
        fn deactivate(&self, client: Option<&AnyObject>) {
            self.guard("deactivateServer", || {
                self.commit(client);
                self.resign_active();
                // 入力先が変わった後に、以前に確定した文字列を戻さない。
                if let Some((_, session)) = self.ivars().session.get() {
                    session.borrow_mut().forget_commit();
                }
                self.ivars().last_kana_press.take();
            });
            // SAFETY: 親クラスのメソッドであり、引数の型が一致する。
            let () = unsafe { msg_send![super(self), deactivateServer: client] };
        }

        #[unsafe(method(setValue:forTag:client:))]
        fn set_value(&self, value: Option<&AnyObject>, tag: isize, client: Option<&AnyObject>) {
            // SAFETY: 親クラスのメソッドであり、引数の型が一致する。
            unsafe {
                let () = msg_send![super(self), setValue: value, forTag: tag, client: client];
            }
            self.guard("setValue", || {
                let mode = value.and_then(|value| value.downcast_ref::<NSString>());
                if tag == INPUT_MODE_TAG
                    && let Some(mode) = mode
                {
                    self.change_mode(&mode.to_string(), client);
                }
            });
        }

        #[unsafe(method_id(menu))]
        fn menu(&self) -> Option<Retained<NSMenu>> {
            self.guard("menu", || {
                let server = Server::get()?;
                server.host.refresh();
                Some(menu::build(&server.host.preferences(), self.mtm()))
            })
        }

        #[unsafe(method(showPreferences:))]
        fn show_preferences(&self, _sender: Option<&AnyObject>) {
            self.guard("showPreferences", menu::open_settings);
        }

        #[unsafe(method(toggleLiveConversion:))]
        fn toggle_live_conversion(&self, _sender: Option<&AnyObject>) {
            self.guard("toggleLiveConversion", || {
                change_preferences(|preferences| {
                    preferences.input.live_conversion = !preferences.input.live_conversion;
                });
            });
        }

        #[unsafe(method(toggleLanguageModel:))]
        fn toggle_language_model(&self, _sender: Option<&AnyObject>) {
            self.guard("toggleLanguageModel", || {
                change_preferences(|preferences| {
                    preferences.language_model = !preferences.language_model;
                });
            });
        }
    }
);

fn change_preferences(change: impl Fn(&mut Preferences)) {
    if let Some(server) = Server::get() {
        server.host.change_preferences(change);
    }
}

impl Controller {
    /// Objective-C からの呼び出しを処理する。panic を、呼び出し元に伝えずに記録する。
    /// panic の後は、入力中の状態を破棄する。
    fn guard<R: Default>(&self, name: &str, body: impl FnOnce() -> R) -> R {
        catch_unwind(AssertUnwindSafe(body)).unwrap_or_else(|_| {
            // panic の内容は、既定のフックが標準エラー出力に書く。
            log::error!("{name} の処理に失敗した");
            if let Some((_, session)) = self.ivars().session.get()
                && let Ok(mut session) = session.try_borrow_mut()
            {
                session.reset();
            }
            R::default()
        })
    }

    fn session(&self, server: &Server) -> &RefCell<Session<ModelBackend>> {
        let (_, session) = self.ivars().session.get_or_init(|| {
            let (id, session) = server.host.session();
            (id, RefCell::new(session))
        });
        session
    }

    fn become_active(&self, client: Option<&AnyObject>) {
        ACTIVE.set(Some(Weak::from_retained(&self.retain())));
        let client = client.map(|client| Client::new(client.retain()));
        self.ivars().client.replace(client.clone());
        self.ivars().unconfirmed.take();
        let Some(server) = Server::get() else { return };
        server.host.refresh();
        // `activateServer:` の中で入力先を同期的に呼び出すと、入力先の処理を止める。
        if let Some(client) = client {
            let layout = server.host.preferences().keyboard_layout;
            let main_thread = self.mtm();
            server
                .app
                .spawn(async move |_| {
                    client.use_layout(input_source::available_layout(&layout, main_thread));
                })
                .detach();
        }
    }

    fn is_active(&self) -> bool {
        active().is_some_and(|active| std::ptr::eq(&raw const *active, self))
    }

    /// 候補ウィンドウを閉じる。次の入力欄の `activateServer:` が先に呼び出された場合は、
    /// 何もしない。
    fn resign_active(&self) {
        self.ivars().client.take();
        self.ivars().unconfirmed.take();
        if self.is_active() {
            ACTIVE.set(None);
            if let Some(server) = Server::get() {
                server.hide_panel();
            }
        }
    }

    fn change_mode(&self, mode: &str, client: Option<&AnyObject>) {
        let is_latin = mode == ROMAN_MODE;
        if is_latin {
            self.commit(client);
        }
        self.ivars().is_latin.set(is_latin);
    }

    /// 未確定の文字列を確定する。
    fn commit(&self, client: Option<&AnyObject>) {
        self.ivars().unconfirmed.take();
        let (Some(server), Some((_, session))) = (Server::get(), self.ivars().session.get()) else {
            return;
        };
        if session.borrow().is_idle() {
            return;
        }
        let text = session.borrow_mut().commit();
        match client {
            Some(client) => {
                self.apply(&server, &Client::new(client.retain()), &text);
            }
            None => server.hide_panel(),
        }
    }

    fn handle_input(&self, input: Input, press: Press, client: &Client) -> bool {
        let Some(server) = Server::get() else {
            return false;
        };
        let ivars = self.ivars();
        let last_kana_press = ivars.last_kana_press.take();
        if self.stop_failed_reconversion(&server, client) && !input.types_a_character() {
            // 入力先に渡すと、残っている文字列を消すことがある。
            return true;
        }
        match input {
            Input::Eisu => {
                self.commit(Some(client.object()));
                if !ivars.is_latin.replace(true) {
                    client.select_mode(ROMAN_MODE);
                }
                true
            }
            Input::Kana => {
                if ivars.is_latin.replace(false) {
                    client.select_mode(JAPANESE_MODE);
                } else if press.is_automatic {
                    // 押し続けたキーを、2 回押したと判断しない。
                    ivars.last_kana_press.set(last_kana_press);
                } else if last_kana_press.is_some_and(|last| press.time - last <= double_press()) {
                    let undo = KeyEvent::new(Key::Backspace).with_control();
                    // 確定した文字列がない場合は、選択した文字列を変換し直す。
                    let _ =
                        self.handle_key(&server, undo, client) || self.reconvert(&server, client);
                } else {
                    ivars.last_kana_press.set(Some(press.time));
                    self.handle_key(&server, KeyEvent::new(Key::Kana), client);
                }
                true
            }
            Input::Key(_) | Input::Other if ivars.is_latin.get() => false,
            Input::Key(event) => self.handle_key(&server, event, client),
            // 入力の途中では、入力先がキーを処理して挿入位置を変えることを防ぐ。
            Input::Other => !self.session(&server).borrow().is_idle(),
        }
    }

    fn handle_key(&self, server: &Rc<Server>, event: KeyEvent, client: &Client) -> bool {
        // macOS は、`activateServer:` を呼び出さずにキー入力を渡すことがある。
        if !self.is_active() {
            self.become_active(Some(client.object()));
        }
        let session = self.session(server);
        if session.borrow().is_idle() {
            // 入力先を呼び出している間は、変換の状態を借用しない。入力先が
            // `commitComposition:` を呼び出すことがあるためである。
            server.host.refresh();
            let is_secure = input_source::is_secure_input(self.mtm());
            let context = (server.host.preferences().surrounding_text && !is_secure)
                .then(|| client.text_before_cursor())
                .flatten()
                .unwrap_or_default();
            {
                let mut session = session.borrow_mut();
                session.set_settings(server.host.input_settings(is_secure));
                session.set_table(server.host.romaji_table());
                session.set_left_context(&context);
            }
            if let Some(reversion) = Reversion::from_event(event) {
                return self.revert(server, reversion, client)
                    || (reversion == Reversion::Candidates && self.reconvert(server, client));
            }
        }
        let event = self.follow_the_line(server, event, client);
        let outcome = session.borrow_mut().handle(event);
        let Outcome {
            is_handled,
            committed,
        } = outcome;
        if is_handled || !committed.is_empty() {
            self.apply(server, client, &committed);
        }
        is_handled
    }

    /// 入力中の矢印キーの役割を、入力欄の文の向きに合わせる。
    fn follow_the_line(&self, server: &Server, event: KeyEvent, client: &Client) -> KeyEvent {
        let vertical = event.for_vertical_text();
        // 入力先に向きを尋ねるのは、向きで役割が変わるキーだけである。
        let is_affected = vertical != event && !self.session(server).borrow().is_idle();
        if is_affected && client.is_vertical() {
            vertical
        } else {
            event
        }
    }

    /// 直前に確定した文字列を、未確定の状態に戻す。挿入位置の直前に確定した文字列がない場合は、
    /// 何もせずに `false` を返す。
    fn revert(&self, server: &Rc<Server>, reversion: Reversion, client: &Client) -> bool {
        let session = self.session(server);
        let Some(range) = self.last_commit_range(server, client) else {
            return false;
        };
        if !session.borrow_mut().revert(reversion) {
            return false;
        }
        // 確定で行った学習も取り消している。
        server.save_history_later();
        let view = session.borrow().view();
        self.display(server, client, &view, range);
        true
    }

    /// 選択した文字列を変換し直す。変換できない場合は、何もせずに `false` を返す。
    fn reconvert(&self, server: &Rc<Server>, client: &Client) -> bool {
        // パスワードの入力中は、入力先の文字列を読み取らない。
        if input_source::is_secure_input(self.mtm()) {
            return false;
        }
        let Some((text, range)) = client.selected_text() else {
            return false;
        };
        let session = self.session(server);
        if !session.borrow_mut().reconvert(&text, &reading::read) {
            return false;
        }
        let view = session.borrow().view();
        // 入力先は、置き換えを遅れて反映することがある。次のキー入力で、結果を確かめる。
        self.ivars()
            .unconfirmed
            .replace(Some(Reconversion { range, text }));
        self.display(server, client, &view, range);
        true
    }

    /// 入力先が選択した文字列を残したまま、未確定の文字列を別の位置に加えていた場合に、変換を
    /// やめて `true` を返す。警告音で、変換できないことを知らせる。
    fn stop_failed_reconversion(&self, server: &Server, client: &Client) -> bool {
        let Some(Reconversion { range, text }) = self.ivars().unconfirmed.take() else {
            return false;
        };
        // 入力先を呼び出している間は、変換の状態を借用しない。
        let session = self.session(server);
        let view = session.borrow().view();
        if !self.is_active() || !client.has_kept(range, &text, &view) {
            return false;
        }
        session.borrow_mut().reset();
        self.display(server, client, &View::default(), ANYWHERE);
        NSBeep();
        true
    }

    /// 直前に確定した文字列が挿入位置の直前にある場合に、入力先での範囲を返す。パスワードの
    /// 入力中は、入力先の文字列を読み取らず、`None` を返す。
    fn last_commit_range(&self, server: &Server, client: &Client) -> Option<NSRange> {
        if input_source::is_secure_input(self.mtm()) {
            return None;
        }
        // 入力先を呼び出している間は、変換の状態を借用しない。
        let text = self.session(server).borrow().last_commit()?.to_owned();
        client.range_before_cursor(&text)
    }

    /// 確定した文字列と、未確定の文字列を入力先に渡す。
    fn apply(&self, server: &Rc<Server>, client: &Client, committed: &str) {
        let ivars = self.ivars();
        if !committed.is_empty() {
            ivars.unconfirmed.take();
            ivars.is_marked.set(false);
            client.insert(committed, ANYWHERE);
            if input_source::is_secure_input(self.mtm()) {
                self.session(server).borrow_mut().forget_commit();
            }
        }
        // 確定のほかに、候補の一覧からの削除も履歴を変える。
        server.save_history_later();
        let view = self.session(server).borrow().view();
        self.display(server, client, &view, ANYWHERE);
    }

    fn complete(&self, server: &Server, completion: Completion) {
        let Some((id, session)) = self.ivars().session.get() else {
            return;
        };
        let is_changed = *id == completion.backend
            && session
                .borrow_mut()
                .complete(completion.revision, completion.conversion);
        let client = self.ivars().client.borrow().clone();
        if is_changed && let Some(client) = client {
            let view = session.borrow().view();
            self.display(server, &client, &view, ANYWHERE);
        }
    }

    fn perform(&self, server: &Rc<Server>, action: Action) {
        let client = self.ivars().client.borrow().clone();
        let (Some((_, session)), Some(client)) = (self.ivars().session.get(), client) else {
            return;
        };
        let outcome = {
            let mut session = session.borrow_mut();
            match action {
                Action::Choose(index) => session.choose(index),
                Action::PreviousPage => session.handle(KeyEvent::new(Key::PageUp)),
                Action::NextPage => session.handle(KeyEvent::new(Key::PageDown)),
            }
        };
        self.apply(server, &client, &outcome.committed);
    }

    /// `range` を未確定の文字列に置き換え、候補ウィンドウを表示する。
    fn display(&self, server: &Server, client: &Client, view: &View, range: NSRange) {
        let is_empty = view.clauses.is_empty();
        // 表示がない時に空の文字列を渡すと、選択中の文字列を消すアプリがある。
        if !is_empty || self.ivars().is_marked.get() {
            self.ivars().is_marked.set(!is_empty);
            client.mark(view, self, range);
        }
        match &view.panel {
            Some(panel) => server.show_panel(panel, client, self.mtm()),
            None => server.hide_panel(),
        }
    }
}

/// macOS がキー入力に付ける情報。
#[derive(Clone, Copy, Debug)]
struct Press {
    /// 押した時刻(秒)。
    time: f64,
    /// キーを押し続けた時の、自動の反復かどうか。
    is_automatic: bool,
}

/// 2 回続けて押したと判断する間隔(秒)を返す。システム設定の、ダブルクリックの間隔に従う。
fn double_press() -> f64 {
    NSEvent::doubleClickInterval()
}

fn active() -> Option<Retained<Controller>> {
    ACTIVE.with_borrow(|active| active.as_ref().and_then(Weak::load))
}

/// 言語モデルの遅れた結果を、入力中の入力欄に反映する。
pub(super) fn complete(completion: Completion) {
    if let (Some(server), Some(controller)) = (Server::get(), active()) {
        controller.guard("complete", || controller.complete(&server, completion));
    }
}

/// 候補ウィンドウでのマウスの操作を行う。
pub(super) fn perform(action: Action) {
    if let (Some(server), Some(controller)) = (Server::get(), active()) {
        controller.guard("perform", || controller.perform(&server, action));
    }
}
