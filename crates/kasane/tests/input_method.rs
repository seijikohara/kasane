//! 模擬の入力先からキー入力を送り、表示と確定の内容を確認する。
//!
//! InputMethodKit は、コントローラの Objective-C のメソッドを呼び出す。テストも同じ
//! メソッドを呼び出すため、macOS に入力メソッドを登録しない。実行の前に
//! `script/fetch-assets` を実行する。
#![allow(clippy::unwrap_used, reason = "失敗した時にテストを終える")]

use std::{
    cell::{Cell, RefCell},
    env,
    time::{Duration, Instant},
};

use gpui_kit::AsyncApp;
use kasane::{
    host::Resources,
    input_method,
    storage::{Document, Storage},
};
use kasane_engine::session::InputStyle;
use objc2::{
    AllocAnyThread as _, DefinedClass as _, define_class, msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject},
};
use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSWindow};
use objc2_foundation::{
    MainThreadMarker, NSAttributedString, NSDictionary, NSNotFound, NSNumber, NSObject, NSPoint,
    NSRange, NSRect, NSSize, NSString, ns_string,
};

/// 人が続けて入力する間隔。
const TYPING_INTERVAL: Duration = Duration::from_millis(80);
/// 言語モデルの遅れた結果と、画面の更新を待つ時間。
const SETTLE_TIME: Duration = Duration::from_millis(400);
/// キー入力の応答の中央値の上限。
const MAX_MEDIAN_RESPONSE: Duration = Duration::from_millis(10);
/// キー入力の応答の 90 パーセンタイルの上限。60Hz の画面の 3 フレームに相当する。
const MAX_SLOW_RESPONSE: Duration = Duration::from_millis(50);
/// 最初のキー入力の前に、言語モデルの読み込みを待つ時間。
const WARM_UP_TIME: Duration = Duration::from_secs(3);

const INPUT_MODE_TAG: isize = 0x696D_696D;

#[derive(Default)]
struct TextField {
    text: RefCell<String>,
    /// `text` の末尾で選択している長さ(UTF-16)。
    selected: Cell<usize>,
    /// 範囲の置き換えに対応しない入力欄かどうか。
    keeps_selection: Cell<bool>,
    /// 更新を遅らせて反映する入力欄かどうか。
    is_delayed: Cell<bool>,
    /// 反映していない更新。
    updates: RefCell<Vec<Update>>,
    /// 更新を反映するまで返す、以前の未確定の文字列の範囲。
    old_marked_range: Cell<Option<NSRange>>,
    marked: RefCell<String>,
    /// 未確定の文字列の中での挿入位置(UTF-16)。
    cursor: Cell<usize>,
    /// 未確定の文字列の、文節ごとの下線の太さ。
    underlines: RefCell<Vec<(String, isize)>>,
    mode: RefCell<String>,
    /// 入力メソッドが指定したキー配列の識別子。
    layout: RefCell<String>,
    /// 縦書きの入力欄かどうか。
    is_vertical: Cell<bool>,
}

/// 入力メソッドが依頼した更新。
enum Update {
    /// 文字列の確定。
    Insert { text: String, range: NSRange },
    /// 未確定の文字列の表示。
    Mark {
        text: String,
        underlines: Vec<(String, isize)>,
        cursor: usize,
        range: NSRange,
    },
}

define_class!(
    // SAFETY: `NSObject` は、サブクラスに条件を求めない。`Client` は `Drop` を実装しない。
    #[unsafe(super(NSObject))]
    #[name = "KasaneTestClient"]
    #[ivars = TextField]
    struct Client;

    impl Client {
        #[unsafe(method(insertText:replacementRange:))]
        fn insert_text(&self, text: &NSString, range: NSRange) {
            self.request(Update::Insert {
                text: text.to_string(),
                range,
            });
        }

        #[unsafe(method(setMarkedText:selectionRange:replacementRange:))]
        fn set_marked_text(&self, text: &NSAttributedString, cursor: NSRange, range: NSRange) {
            self.request(Update::Mark {
                text: text.string().to_string(),
                underlines: underlines(text),
                cursor: cursor.location,
                range,
            });
        }

        #[unsafe(method(selectedRange))]
        fn selected_range(&self) -> NSRange {
            if !self.ivars().marked.borrow().is_empty() {
                return NSRange::new(self.length() + self.ivars().cursor.get(), 0);
            }
            let selected = self.ivars().selected.get();
            NSRange::new(self.length() - selected, selected)
        }

        #[unsafe(method(markedRange))]
        fn marked_range(&self) -> NSRange {
            if let Some(range) = self.ivars().old_marked_range.get() {
                return range;
            }
            let length = self.ivars().marked.borrow().encode_utf16().count();
            if length == 0 {
                NSRange::new(NSNotFound.cast_unsigned(), 0)
            } else {
                NSRange::new(self.length(), length)
            }
        }

        #[unsafe(method_id(attributedSubstringFromRange:))]
        fn substring(&self, range: NSRange) -> Retained<NSAttributedString> {
            let text = self.ivars().text.borrow().clone() + &self.ivars().marked.borrow();
            let text = NSString::from_str(&text);
            NSAttributedString::from_nsstring(&text.substringWithRange(range))
        }

        #[unsafe(method_id(attributesForCharacterIndex:lineHeightRectangle:))]
        fn attributes(&self, index: usize, rect: *mut NSRect) -> Retained<NSDictionary<NSString, NSNumber>> {
            let is_vertical = self.ivars().is_vertical.get();
            let distance = 16. * index as f64;
            // SAFETY: 呼び出し側は、有効なポインタを渡す。
            unsafe {
                *rect = if is_vertical {
                    NSRect::new(NSPoint::new(600., 500. - distance), NSSize::new(20., 1.))
                } else {
                    NSRect::new(NSPoint::new(200. + distance, 500.), NSSize::new(1., 20.))
                };
            }
            NSDictionary::from_retained_objects(
                &[ns_string!("IMKTextOrientation")],
                &[NSNumber::new_bool(!is_vertical)],
            )
        }

        #[unsafe(method(windowLevel))]
        fn window_level(&self) -> i32 {
            0
        }

        #[unsafe(method(selectInputMode:))]
        fn select_input_mode(&self, mode: &NSString) {
            *self.ivars().mode.borrow_mut() = mode.to_string();
        }

        #[unsafe(method(overrideKeyboardWithKeyboardNamed:))]
        fn override_keyboard(&self, name: &NSString) {
            *self.ivars().layout.borrow_mut() = name.to_string();
        }
    }
);

impl Client {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(TextField::default());
        // SAFETY: `NSObject` の指定初期化子である。
        unsafe { msg_send![super(this), init] }
    }

    /// 更新を受け取る。遅らせる入力欄では、[`Self::deliver`] まで反映しない。
    fn request(&self, update: Update) {
        self.ivars().updates.borrow_mut().push(update);
        if !self.ivars().is_delayed.get() {
            self.deliver();
        }
    }

    /// 受け取った更新を反映する。
    fn deliver(&self) {
        let field = self.ivars();
        field.old_marked_range.take();
        for update in field.updates.take() {
            match update {
                Update::Insert { text, range } => {
                    self.remove(range);
                    field.marked.borrow_mut().clear();
                    field.text.borrow_mut().push_str(&text);
                }
                Update::Mark {
                    text,
                    underlines,
                    cursor,
                    range,
                } => {
                    self.remove(range);
                    field.marked.replace(text);
                    field.underlines.replace(underlines);
                    field.cursor.set(cursor);
                }
            }
        }
    }

    /// 確定した文字列の、末尾の範囲を取り除く。範囲がない場合は、選択した範囲を取り除く。
    fn remove(&self, range: NSRange) {
        if self.ivars().keeps_selection.get() {
            return;
        }
        let selected = self.ivars().selected.take();
        let range = if range.location == NSNotFound.cast_unsigned() {
            NSRange::new(self.length() - selected, selected)
        } else {
            range
        };
        assert_eq!(range.location + range.length, self.length());
        let mut text = self.ivars().text.borrow_mut();
        let rest: Vec<u16> = text.encode_utf16().take(range.location).collect();
        *text = String::from_utf16(&rest).unwrap();
    }

    /// 確定した文字列の長さ(UTF-16)を返す。
    fn length(&self) -> usize {
        self.ivars().text.borrow().encode_utf16().count()
    }
}

/// 文節ごとの文字列と、下線の太さを返す。
fn underlines(text: &NSAttributedString) -> Vec<(String, isize)> {
    let mut runs = Vec::new();
    let mut start = 0;
    while start < text.length() {
        let mut range = NSRange::new(0, 0);
        // SAFETY: 位置は文字列の中にある。`range` は、呼び出しの間、有効である。
        let attributes = unsafe { text.attributesAtIndex_effectiveRange(start, &raw mut range) };
        let style = attributes
            .objectForKey(ns_string!("NSUnderline"))
            .and_then(|style| style.downcast::<NSNumber>().ok())
            .map_or(0, |style| style.as_isize());
        runs.push((text.string().substringWithRange(range).to_string(), style));
        start = range.location + range.length;
    }
    runs
}

/// 1 つの入力欄。
struct Field {
    controller: Retained<AnyObject>,
    client: Retained<Client>,
    cx: AsyncApp,
    /// 入力を始めた時刻。
    start: Instant,
    responses: Vec<Duration>,
}

impl Field {
    fn new(cx: &AsyncApp) -> Self {
        let client = Client::new();
        let class = AnyClass::get(c"KasaneInputController").unwrap();
        let none: Option<&AnyObject> = None;
        // SAFETY: `IMKInputController` の指定初期化子であり、引数の型が一致する。
        let controller: Retained<AnyObject> = unsafe {
            let controller = msg_send![class, alloc];
            msg_send![controller, initWithServer: none, delegate: none, client: none]
        };
        // SAFETY: `IMKStateSetting` のメソッドである。
        let () = unsafe { msg_send![&*controller, activateServer: &*client] };
        Self {
            controller,
            client,
            cx: cx.clone(),
            start: Instant::now(),
            responses: Vec::new(),
        }
    }

    async fn wait(&self, duration: Duration) {
        self.cx.background_executor().timer(duration).await;
    }

    /// キー入力を送り、処理されたかどうかを返す。
    async fn press(&mut self, code: u16, text: &str, flags: NSEventModifierFlags) -> bool {
        self.send(code, text, flags, false).await
    }

    /// キーを押し続けた時の、自動の反復を送る。
    async fn hold_key(&mut self, code: u16) {
        for _ in 0..3 {
            let flags = NSEventModifierFlags::empty();
            assert!(self.send(code, "", flags, true).await);
        }
    }

    async fn send(
        &mut self,
        code: u16,
        text: &str,
        flags: NSEventModifierFlags,
        is_automatic: bool,
    ) -> bool {
        let text = NSString::from_str(text);
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown, NSPoint::ZERO, flags, self.start.elapsed().as_secs_f64(), 0, None, &text, &text, is_automatic, code,
        ).unwrap();
        let start = Instant::now();
        // SAFETY: `IMKServerInput` のメソッドであり、引数と戻り値の型が一致する。
        let is_handled: bool =
            unsafe { msg_send![&*self.controller, handleEvent: &*event, client: &*self.client] };
        self.responses.push(start.elapsed());
        self.wait(TYPING_INTERVAL).await;
        is_handled
    }

    async fn type_text(&mut self, text: &str) {
        for character in text.chars() {
            let code = if character == ' ' { SPACE } else { 0 };
            assert!(
                self.press(code, &character.to_string(), NSEventModifierFlags::empty())
                    .await
            );
        }
    }

    async fn press_key(&mut self, code: u16) -> bool {
        self.press(code, "", NSEventModifierFlags::empty()).await
    }

    fn marked(&self) -> String {
        self.client.ivars().marked.borrow().clone()
    }

    fn text(&self) -> String {
        self.client.ivars().text.borrow().clone()
    }

    /// 入力欄の内容を、`text` の後の `selected` を選択した状態にする。
    fn select(&self, text: &str, selected: &str) {
        let field = self.client.ivars();
        *field.text.borrow_mut() = format!("{text}{selected}");
        field.selected.set(selected.encode_utf16().count());
    }

    /// 確定した文字列と、未確定の文字列を返す。
    fn state(&self) -> (String, String) {
        (self.text(), self.marked())
    }

    /// 未確定の文字列の、文節ごとの文字列と下線の太さを返す。
    fn clauses(&self) -> Vec<(String, isize)> {
        self.client.ivars().underlines.borrow().clone()
    }

    fn commit(&self) {
        // SAFETY: `IMKServerInput` のメソッドである。
        let () = unsafe { msg_send![&*self.controller, commitComposition: &*self.client] };
    }
}

const SPACE: u16 = 0x31;
const ENTER: u16 = 0x24;
const ESCAPE: u16 = 0x35;
const LEFT: u16 = 0x7B;
const RIGHT: u16 = 0x7C;
const DOWN: u16 = 0x7D;
const UP: u16 = 0x7E;
const BACKSPACE: u16 = 0x33;
const R: u16 = 0x0F;
const QUOTE: u16 = 0x27;
const EISU: u16 = 0x66;
const KANA: u16 = 0x68;

/// 表示中の候補ウィンドウを返す。
fn panel() -> Option<Retained<NSWindow>> {
    let app = NSApplication::sharedApplication(MainThreadMarker::new().unwrap());
    app.windows().iter().find(|window| window.isVisible())
}

async fn converts_while_typing(cx: &AsyncApp) -> Vec<Duration> {
    let mut field = Field::new(cx);
    field.type_text("kyouhatennkigaii").await;
    field.wait(SETTLE_TIME).await;
    assert_eq!(field.marked(), "今日は天気がいい");
    assert_eq!(field.text(), "");

    field.press_key(ENTER).await;
    assert_eq!(field.text(), "今日は天気がいい");
    assert_eq!(field.marked(), "");
    assert!(!field.press_key(ENTER).await, "入力していない時の改行");
    field.responses
}

async fn shows_candidates(cx: &AsyncApp) -> Vec<Duration> {
    let mut field = Field::new(cx);
    field.type_text("kisha").await;
    field.type_text("  ").await;
    let window = panel().expect("候補ウィンドウがない");
    // VoiceOver は、表示したウィンドウをキーボードの操作の対象にしようとする。
    window.makeKeyWindow();
    assert!(
        !window.isKeyWindow() && !window.canBecomeMainWindow(),
        "候補ウィンドウが、入力先からキーボードの操作の対象を奪う"
    );
    let frame = window.frame();
    assert!(
        frame.size.width > 100. && frame.size.height > 100.,
        "{frame:?}"
    );
    assert!(
        frame.origin.y + frame.size.height <= 500.,
        "行を隠す: {frame:?}"
    );
    assert!(!window.isKeyWindow());

    field.press_key(ESCAPE).await;
    assert!(panel().is_none_or(|panel| panel.frame() != frame));
    field.commit();
    assert!(panel().is_none(), "確定した後の候補ウィンドウ");
    field.responses
}

/// 縦書きの入力欄では、行の左に候補を表示する。
async fn shows_candidates_beside_a_vertical_line(cx: &AsyncApp) {
    let mut field = Field::new(cx);
    field.client.ivars().is_vertical.set(true);
    field.type_text("kisha").await;
    field.type_text("  ").await;
    let frame = panel().expect("候補ウィンドウがない").frame();
    assert!(
        frame.origin.x + frame.size.width <= 600.,
        "行を隠す: {frame:?}"
    );
    field.commit();
}

/// 縦書きの入力欄では、文の向きの矢印キーで文節に移り、行の向きの矢印キーで候補を選ぶ。
async fn follows_the_direction_of_a_vertical_line(cx: &AsyncApp) {
    // 次の文節、次の候補、前の候補、前の文節の順に押すキー。
    const HORIZONTAL: [u16; 4] = [RIGHT, DOWN, UP, LEFT];
    const VERTICAL: [u16; 4] = [DOWN, LEFT, RIGHT, UP];
    for (is_vertical, keys) in [(false, HORIZONTAL), (true, VERTICAL)] {
        let mut field = Field::new(cx);
        field.client.ivars().is_vertical.set(is_vertical);
        field.type_text("kyouhahare ").await;
        let mut states = vec![field.clauses()];
        for key in keys {
            assert!(field.press_key(key).await);
            states.push(field.clauses());
        }
        let focus = |index: usize| focused(&states[index]);
        assert_eq!([0, 1, 2, 3, 4].map(focus), [0, 1, 1, 1, 0], "{is_vertical}");
        assert_ne!(states[1], states[2], "次の候補を選ぶ");
        assert_eq!(states[1], states[3], "前の候補を選ぶ");
        field.commit();
    }
}

/// 太い下線で示した文節の添字を返す。
fn focused(clauses: &[(String, isize)]) -> usize {
    clauses.iter().position(|&(_, style)| style > 1).unwrap()
}

/// 変換の対象の文節だけを、太い下線で示す。
async fn underlines_the_focused_segment(cx: &AsyncApp) {
    const THIN: isize = 1;
    const THICK: isize = 2;
    let mut field = Field::new(cx);
    field.type_text("kyouhatennkigaii").await;
    field.wait(SETTLE_TIME).await;
    let styles = |field: &Field| -> Vec<isize> {
        let runs = field.client.ivars().underlines.borrow();
        runs.iter().map(|&(_, style)| style).collect()
    };
    assert!(
        styles(&field).iter().all(|&style| style == THIN),
        "入力中の下線"
    );

    field.press_key(SPACE).await;
    let first = styles(&field);
    assert!(first.len() > 1, "文節が 1 つしかない");
    assert_eq!(first[0], THICK);
    assert!(first[1..].iter().all(|&style| style == THIN));

    field.press_key(RIGHT).await;
    let second = styles(&field);
    assert_eq!(second[..2], [THIN, THICK]);
    field.commit();
}

/// 確定した文字列を、未確定の状態に戻す。
async fn reverts_a_committed_text(cx: &AsyncApp) {
    const CONTROL: NSEventModifierFlags = NSEventModifierFlags::Control;
    let mut field = Field::new(cx);
    field.type_text("kyou").await;
    field.press_key(ENTER).await;
    field.type_text("kisha").await;
    field.press_key(ENTER).await;
    let committed = field.text();
    assert!(committed.starts_with("今日"));

    assert!(field.press(BACKSPACE, "", CONTROL).await);
    assert_eq!(
        (field.text().as_str(), field.marked().as_str()),
        ("今日", "きしゃ")
    );
    field.press_key(ENTER).await;
    assert_eq!(field.text(), "今日きしゃ");

    // かなキーを 2 回押しても、同じ結果になる。押し続けた場合は、2 回と数えない。
    field.press_key(KANA).await;
    field.hold_key(KANA).await;
    assert_eq!(field.marked(), "");
    field.wait(SETTLE_TIME * 2).await;
    field.press_key(KANA).await;
    assert_eq!(field.marked(), "");
    field.press_key(KANA).await;
    assert_eq!(
        (field.text().as_str(), field.marked().as_str()),
        ("今日", "きしゃ")
    );
    field.press_key(ENTER).await;

    let shift_control = CONTROL | NSEventModifierFlags::Shift;
    assert!(field.press(R, "R", shift_control).await);
    assert_eq!(field.text(), "今日");
    assert!(panel().is_some(), "候補の一覧を開く");
    field.press_key(ENTER).await;

    // 挿入位置の前の文字列が変わった後は、入力先がキーを処理する。
    field.client.ivars().text.borrow_mut().push('!');
    let text = field.text();
    assert!(!field.press(BACKSPACE, "", CONTROL).await);
    assert_eq!((field.text(), field.marked()), (text, String::new()));
}

/// 選択した文字列を変換し直す。取り消すと、元の文字列に戻す。
async fn converts_a_selected_text_again(cx: &AsyncApp) {
    const SHIFT_CONTROL: NSEventModifierFlags =
        NSEventModifierFlags(NSEventModifierFlags::Control.0 | NSEventModifierFlags::Shift.0);
    let mut field = Field::new(cx);
    field.select("昨日の", "記者");
    assert!(field.press(R, "R", SHIFT_CONTROL).await);
    assert_eq!(field.state(), ("昨日の".to_owned(), "記者".to_owned()));
    assert!(panel().is_some(), "候補の一覧を開く");
    field.press_key(SPACE).await;
    let chosen = field.marked();
    assert_ne!(chosen, "記者");
    field.press_key(ENTER).await;
    assert_eq!(field.state(), (format!("昨日の{chosen}"), String::new()));

    // かなキーを 2 回押しても、同じ結果になる。
    field.select("昨日の", "記者");
    field.press_key(KANA).await;
    field.press_key(KANA).await;
    field.press_key(SPACE).await;
    assert_eq!(field.state(), ("昨日の".to_owned(), chosen));
    field.press_key(ESCAPE).await;
    assert_eq!(field.state(), ("昨日の記者".to_owned(), String::new()));
    assert!(panel().is_none(), "取り消した後の候補ウィンドウ");
}

/// 変換し直せない選択を変えず、キーを入力先に渡す。
async fn keeps_a_selected_text_without_a_reading(cx: &AsyncApp) {
    const CONTROL: NSEventModifierFlags = NSEventModifierFlags::Control;
    let shift_control = CONTROL | NSEventModifierFlags::Shift;
    let mut field = Field::new(cx);
    let long = "記者".repeat(21);
    for selected in [
        "記者\n記者",
        "記者齉",
        "getUserName",
        "foo_bar()",
        "https://example.com",
        &long,
    ] {
        field.select("昨日の", selected);
        assert!(!field.press(R, "R", shift_control).await, "{selected}");
        assert!(!field.press(BACKSPACE, "", CONTROL).await, "{selected}");
        field.press_key(KANA).await;
        field.press_key(KANA).await;
        assert_eq!(
            field.client.ivars().selected.get(),
            selected.encode_utf16().count()
        );
        assert_eq!(field.state(), (format!("昨日の{selected}"), String::new()));
    }
}

/// 選択を置き換えない入力欄では、次のキーで変換をやめ、選択した文字列を残す。
async fn stops_converting_a_text_that_the_field_keeps(cx: &AsyncApp) {
    const SHIFT_CONTROL: NSEventModifierFlags =
        NSEventModifierFlags(NSEventModifierFlags::Control.0 | NSEventModifierFlags::Shift.0);
    let mut field = Field::new(cx);
    field.client.ivars().keeps_selection.set(true);
    // 文字を入力しないキーは、文字列を消さないように、入力先に渡さない。
    for (key, text, marked) in [(ESCAPE, "", ""), (BACKSPACE, "", ""), (0, "a", "あ")] {
        field.select("昨日の", "記者");
        assert!(field.press(R, "R", SHIFT_CONTROL).await);
        assert_eq!(field.state(), ("昨日の記者".to_owned(), "記者".to_owned()));
        assert!(field.press(key, text, NSEventModifierFlags::empty()).await);
        assert_eq!(field.state(), ("昨日の記者".to_owned(), marked.to_owned()));
        assert!(panel().is_none(), "変換をやめた後の候補ウィンドウ");
    }
    field.commit();
    assert!(!field.press_key(BACKSPACE).await, "次のキーは入力先に渡す");
}

/// 更新を遅れて反映する入力欄でも、選択した文字列を失わない。
///
/// 更新を反映するまで、入力欄は以前の未確定の範囲を返す。範囲には、選択と同じ文字列がある。
async fn keeps_a_selected_text_of_a_delayed_field(cx: &AsyncApp) {
    const SHIFT_CONTROL: NSEventModifierFlags =
        NSEventModifierFlags(NSEventModifierFlags::Control.0 | NSEventModifierFlags::Shift.0);
    const TEXT: &str = "記者は昨日の記者";
    for is_delivered in [true, false] {
        let mut field = Field::new(cx);
        field.select("記者は昨日の", "記者");
        field.client.ivars().is_delayed.set(true);
        let old_range = NSRange::new(0, "記者".encode_utf16().count());
        field.client.ivars().old_marked_range.set(Some(old_range));
        assert!(field.press(R, "R", SHIFT_CONTROL).await);
        if is_delivered {
            field.client.deliver();
            let expected = ("記者は昨日の".to_owned(), "記者".to_owned());
            assert_eq!(field.state(), expected);
        }
        assert!(field.press_key(ESCAPE).await);
        field.client.deliver();
        assert_eq!(field.state(), (TEXT.to_owned(), String::new()));
    }
}

/// 入力中と、確定した文字列を読みに戻した後に、文字種を変える。
async fn changes_the_character_form(cx: &AsyncApp) {
    // F6 から F10 までのキーコードと、macOS が割り当てる私用領域の文字。
    const KEYS: [(u16, &str, &str); 5] = [
        (0x61, "\u{F709}", "かんじ"),
        (0x62, "\u{F70A}", "カンジ"),
        (0x64, "\u{F70B}", "ｶﾝｼﾞ"),
        (0x65, "\u{F70C}", "ｋａｎｊｉ"),
        (0x6D, "\u{F70D}", "kanji"),
    ];
    let mut field = Field::new(cx);
    for (code, text, form) in KEYS {
        field.type_text("kanji").await;
        assert!(
            field
                .press(code, text, NSEventModifierFlags::Function)
                .await
        );
        assert_eq!(field.marked(), form);
        field.commit();
        // 確定した後も、読みに戻すと変えられる。
        assert!(
            field
                .press(BACKSPACE, "", NSEventModifierFlags::Control)
                .await
        );
        assert_eq!(field.marked(), "かんじ");
        assert!(
            field
                .press(code, text, NSEventModifierFlags::Function)
                .await
        );
        assert_eq!(field.marked(), form);
        field.commit();
    }
    // 英字で確定した後も、読みに戻してから Control キーの組み合わせで変えられる。
    for (code, text, form) in [(BACKSPACE, "", "かんじ"), (QUOTE, "'", "kanji")] {
        assert!(field.press(code, text, NSEventModifierFlags::Control).await);
        assert_eq!(field.marked(), form);
    }
    field.commit();
}

/// かな入力の設定では、キーの位置のかなを入力する。
async fn types_kana(cx: &AsyncApp, storage: &Storage) {
    const NONE: NSEventModifierFlags = NSEventModifierFlags::empty();
    const SHIFT: NSEventModifierFlags = NSEventModifierFlags::Shift;
    // 「きょうはがっこう、」のキーコード、英字の配列の文字、Shift キーの有無。
    const KEYS: [(u16, &str, NSEventModifierFlags); 10] = [
        (0x05, "g", NONE),
        (0x19, "(", SHIFT),
        (0x15, "4", NONE),
        (0x03, "f", NONE),
        (0x11, "t", NONE),
        (0x21, "[", NONE),
        (0x06, "Z", SHIFT),
        (0x0B, "b", NONE),
        (0x15, "4", NONE),
        (0x2B, "<", SHIFT),
    ];
    let set = |style| {
        storage
            .change_preferences(|preferences| preferences.input.input_style = style)
            .unwrap();
    };
    set(InputStyle::Kana);
    let mut field = Field::new(cx);
    for (code, text, flags) in KEYS {
        assert!(field.press(code, text, flags).await);
    }
    field.wait(SETTLE_TIME).await;
    assert_eq!(field.marked(), "今日は学校、");
    field.press_key(ENTER).await;
    assert_eq!(field.text(), "今日は学校、");
    set(InputStyle::Romaji);
}

/// 設定画面で追加したローマ字の割り当てを、次の入力から使う。
async fn uses_added_romaji_rules(cx: &AsyncApp, storage: &Storage) {
    let mut field = Field::new(cx);
    storage
        .change_romaji_rules(|rules| rules.import("kz\tかん\n").added == 1)
        .unwrap();
    field.type_text("kzjiwo").await;
    field.wait(SETTLE_TIME).await;
    assert_eq!(field.marked(), "漢字を");
    field.commit();
    storage
        .change_romaji_rules(|rules| {
            rules.remove("kz");
            true
        })
        .unwrap();
    field.type_text("kz").await;
    // 規則のない「k」は、記号の幅の設定に従う。
    assert_eq!(field.marked(), "ｋz");
    field.commit();
}

async fn switches_modes(cx: &AsyncApp) {
    let mut field = Field::new(cx);
    field.type_text("ka").await;
    assert!(field.press_key(EISU).await);
    assert!(!field.text().is_empty(), "切り替えの前に確定する");
    assert_eq!(
        *field.client.ivars().mode.borrow(),
        "com.apple.inputmethod.Roman"
    );
    let latin = NSEventModifierFlags::empty();
    assert!(!field.press(0, "a", latin).await);

    assert!(field.press_key(KANA).await);
    field.type_text("a").await;
    assert!(!field.marked().is_empty());

    let mode = NSString::from_str("com.apple.inputmethod.Roman");
    // SAFETY: `IMKStateSetting` のメソッドである。
    let () = unsafe {
        msg_send![&*field.controller, setValue: &*mode, forTag: INPUT_MODE_TAG, client: &*field.client]
    };
    assert!(field.marked().is_empty());
    assert!(!field.press(0, "a", latin).await);
}

/// 設定で選んだキー配列を、入力先に指定する。Mac にない配列の代わりに、既定の配列を使う。
async fn uses_the_chosen_layout(cx: &AsyncApp, storage: &Storage) {
    const DEFAULT: &str = "com.apple.keylayout.ABC";
    const DVORAK: &str = "com.apple.keylayout.Dvorak";
    let layout = async || {
        let field = Field::new(cx);
        field.wait(TYPING_INTERVAL).await;
        field.client.ivars().layout.borrow().clone()
    };
    assert_eq!(layout().await, DEFAULT);
    for (chosen, expected) in [(DVORAK, DVORAK), ("unknown", DEFAULT), (DEFAULT, DEFAULT)] {
        storage
            .change_preferences(|preferences| chosen.clone_into(&mut preferences.keyboard_layout))
            .unwrap();
        assert_eq!(layout().await, expected);
    }
}

fn report(mut responses: Vec<Duration>) {
    responses.sort_unstable();
    let at = |percent: usize| responses[(responses.len() - 1) * percent / 100];
    println!(
        "キー入力 {} 回の応答: 中央値 {:.1?}、90% {:.1?}、最大 {:.1?}",
        responses.len(),
        at(50),
        at(90),
        at(100)
    );
    assert!(at(50) <= MAX_MEDIAN_RESPONSE);
    // GitHub Actions の仮想マシンは、CPU と GPU を他の仮想マシンと共有する。変換と描画が重なる
    // 応答の時間は、同じコードでも 8 ミリ秒から 135 ミリ秒の間で変わる。
    if env::var_os("CI").is_none() {
        assert!(at(90) <= MAX_SLOW_RESPONSE);
    }
}

fn main() {
    env_logger::init();
    let directory = tempfile::tempdir().unwrap();
    let storage = Storage::new(directory.path().to_owned());
    let connect = || Ok(());
    let preferences = storage.clone();
    input_method::serve(&Resources::locate(), storage.clone(), connect, |cx| {
        cx.spawn(async move |cx| {
            // 最初の入力で、言語モデルを読み込む。
            let mut field = Field::new(cx);
            field.type_text("a").await;
            field.commit();
            field.wait(WARM_UP_TIME).await;

            let mut responses = converts_while_typing(cx).await;
            responses.extend(shows_candidates(cx).await);
            underlines_the_focused_segment(cx).await;
            shows_candidates_beside_a_vertical_line(cx).await;
            follows_the_direction_of_a_vertical_line(cx).await;
            reverts_a_committed_text(cx).await;
            converts_a_selected_text_again(cx).await;
            keeps_a_selected_text_without_a_reading(cx).await;
            keeps_a_selected_text_of_a_delayed_field(cx).await;
            stops_converting_a_text_that_the_field_keeps(cx).await;
            changes_the_character_form(cx).await;
            types_kana(cx, &preferences).await;
            uses_added_romaji_rules(cx, &preferences).await;
            switches_modes(cx).await;
            uses_the_chosen_layout(cx, &preferences).await;
            report(responses);
            cx.update(|cx| cx.quit());
        })
        .detach();
    })
    .unwrap();
    // `NSApplication` は、終了の時にプロセスを終える。
    unreachable!("{:?}", storage.modified(Document::History));
}
