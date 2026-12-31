//! 1 行の入力欄。
//!
//! GPUI Kit の入力欄に、次の動作を加える。
//!
//! - 語の単位の移動、選択、削除で、macOS の辞書の区切りを使う。GPUI Kit は、続く漢字を 1 語と
//!   みなす。
//! - 押し続けた Return キーで、入力を何度も終えない。
//! - 入力欄に変更がある間は、画面の操作の取り消しに任せない。
//! - 入力メソッドが文字を確定するまで、欄の外の部品にキーを渡さない。

#![expect(
    clippy::derive_partial_eq_without_eq,
    reason = "GPUI の `actions!` が作る型である"
)]

use std::ops::Range;

use gpui_kit::{
    App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyBinding,
    KeyDownEvent, Pixels, Render, Role, SharedString, Window, actions,
    component::{
        ActiveTheme as _, Icon, Sizable as _,
        input::{
            self, DeleteToNextWordEnd, DeleteToPreviousWordStart, Escape, IndentInline, Input,
            InputState, MoveEnd, MoveHome, MoveToNextWord, MoveToPreviousWord, OutdentInline,
            SelectToEndOfLine, SelectToNextWordEnd, SelectToPreviousWordStart, SelectToStartOfLine,
        },
    },
    div,
    prelude::*,
    px,
};
use objc2::AnyThread as _;
use objc2_app_kit::NSAttributedStringAppKitAdditions as _;
use objc2_foundation::{NSAttributedString, NSString};

use crate::{assets::IconName, theme::BODY};

/// GPUI Kit の入力欄の、キーの割り当てが有効な範囲。
const INPUT_CONTEXT: &str = "Input";
/// 誤りのある欄を操作している間に、枠の外側に描く線の太さ。GPUI Kit の線と同じ太さである。
const RING_WIDTH: Pixels = px(3.);
/// 枠の外側に描く線の不透明度。
const RING_OPACITY: f32 = 0.5;

actions!(
    text_field,
    [
        /// 直前の変更を取り消す。
        Undo,
        /// 取り消した変更をやり直す。
        Redo,
    ]
);

/// すべての入力欄のキーの割り当てを登録する。GPUI Kit の割り当てより後に登録する。
pub fn init(cx: &mut App) {
    let context = Some(INPUT_CONTEXT);
    cx.bind_keys([
        // GPUI Kit の 1 行の入力欄は、上下のキーを処理しない。
        KeyBinding::new("up", MoveHome, context),
        KeyBinding::new("down", MoveEnd, context),
        KeyBinding::new("shift-up", SelectToStartOfLine, context),
        KeyBinding::new("shift-down", SelectToEndOfLine, context),
        // 入力欄に取り消す変更がない場合は、画面が処理する。
        KeyBinding::new("cmd-z", Undo, None),
        KeyBinding::new("shift-cmd-z", Redo, None),
    ]);
}

/// 文字列の変更を通知する。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextChanged;

/// Return キーを押して、入力を終えたことを通知する。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextSubmitted;

/// 語の区切りを探す向き。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Direction {
    Backward,
    Forward,
}

/// 名前と誤りの表示を持つ入力欄。
#[derive(Debug)]
pub struct TextField {
    state: Entity<InputState>,
    label: SharedString,
    is_search: bool,
    /// 内容に誤りがあるかどうか。
    is_invalid: bool,
    /// 最後に通知した内容。未確定の文字を含む。
    notified: SharedString,
    /// 最後に確定した内容。
    committed: SharedString,
    /// 取り消しとやり直しの対象になる変更があるかどうか。
    is_edited: bool,
}

impl EventEmitter<TextChanged> for TextField {}
impl EventEmitter<TextSubmitted> for TextField {}

impl Focusable for TextField {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.state.focus_handle(cx)
    }
}

impl TextField {
    /// 空の入力欄を作る。スクリーンリーダーは `label` を読み上げる。
    pub fn new(
        label: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        // GPUI Kit は、未確定の文字の変更を通知しない。検索の結果を入力に追従させるため、内容を
        // 比べて通知する。
        cx.observe(&state, |this, _, cx| this.track_changes(cx))
            .detach();
        Self {
            state,
            label: label.into(),
            is_search: false,
            is_invalid: false,
            notified: SharedString::default(),
            committed: SharedString::default(),
            is_edited: false,
        }
    }

    /// 検索の入力欄を作る。Escape キーで、検索の語を消す。
    pub fn for_search(window: &mut Window, cx: &mut Context<Self>) -> Self {
        const LABEL: &str = "検索";
        let mut this = Self::new(LABEL, LABEL, window, cx);
        this.is_search = true;
        this.state
            .update(cx, |state, _| state.set_clean_on_escape(true));
        this
    }

    /// 入力した文字列を返す。
    #[must_use]
    pub fn text(&self, cx: &App) -> SharedString {
        self.state.read(cx).value()
    }

    /// 内容に誤りがあることを、枠の色で示す。
    pub fn set_invalid(&mut self, is_invalid: bool, cx: &mut Context<Self>) {
        self.is_invalid = is_invalid;
        cx.notify();
    }

    /// 取り消しとやり直しの対象になる変更があるかどうかを返す。
    pub(crate) fn has_steps(&self, cx: &App) -> bool {
        self.is_edited || self.is_composing(cx)
    }

    /// 文字列の全体を選択し、キーボードの操作の対象にする。
    pub fn start_editing(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            state.focus(window, cx);
            state.select_all(window, cx);
        });
    }

    /// 文字列を置き換える。置き換える前の内容には戻せない。変更は通知しない。
    pub fn set_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = SharedString::from(text.to_owned());
        self.state
            .update(cx, |state, cx| state.set_value(text.clone(), window, cx));
        self.notified = text.clone();
        self.committed = text;
        self.is_edited = false;
        cx.notify();
    }

    fn is_composing(&self, cx: &App) -> bool {
        self.state.read(cx).is_composing()
    }

    fn track_changes(&mut self, cx: &mut Context<Self>) {
        let text = self.text(cx);
        if !self.is_composing(cx) && self.committed != text {
            self.committed = text.clone();
            self.is_edited = true;
        }
        if self.notified != text {
            self.notified = text;
            cx.emit(TextChanged);
        }
        cx.notify();
    }

    /// Return キーで入力を終える。キーの割り当てでは、押し続けたキーを区別できない。
    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "enter" || event.keystroke.modifiers.modified() {
            return;
        }
        // 他の部品で押したキーが、焦点が移った後も続くことがある。
        if !event.is_held && !self.is_composing(cx) {
            cx.emit(TextSubmitted);
        }
        cx.stop_propagation();
    }

    /// 未確定の文字がある間は、欄の外で働くキーを止める。文字の操作は、入力メソッドが受け持つ。
    fn hold_while_composing<A>(&mut self, _: &A, _: &mut Window, cx: &mut Context<Self>) {
        if self.is_composing(cx) {
            cx.stop_propagation();
        }
    }

    /// GPUI Kit は貼り付ける文字列のタブを捨てる。前後の語がつながらないように、空白に替える。
    fn paste(&self, item: &ClipboardItem, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(text) = item.text().filter(|text| text.contains('\t')) else {
            return false;
        };
        let text = text.replace("\r\n", " ").replace(['\r', '\n', '\t'], " ");
        self.state
            .update(cx, |state, cx| state.replace(text, window, cx));
        true
    }

    /// 挿入位置を、語の区切りに移す。
    fn move_by_word(&self, direction: Direction, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            let offset = word_boundary(&state.value(), state.cursor(), direction);
            state.set_selected_range(offset..offset, cx);
        });
        cx.stop_propagation();
    }

    /// 選択範囲を、語の区切りまで広げる。
    fn select_by_word(&self, direction: Direction, cx: &mut Context<Self>) {
        self.state
            .update(cx, |state, cx| extend_by_word(state, direction, cx));
        cx.stop_propagation();
    }

    /// 選択範囲を削除する。選択していない場合は、挿入位置から語の区切りまでを削除する。
    fn delete_by_word(&self, direction: Direction, window: &mut Window, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| {
            if state.selected_range().is_empty() {
                extend_by_word(state, direction, cx);
            }
            if !state.selected_range().is_empty() {
                state.replace("", window, cx);
            }
        });
        cx.stop_propagation();
    }
}

impl Render for TextField {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.weak_entity();
        let theme = cx.theme();
        let is_focused = self.state.focus_handle(cx).is_focused(window);
        let ring = (self.is_invalid && is_focused).then(|| {
            div()
                .absolute()
                .inset(-RING_WIDTH)
                .border(RING_WIDTH)
                .border_color(theme.danger.opacity(RING_OPACITY))
                .rounded(theme.radius + RING_WIDTH)
        });
        let input = Input::new(&self.state)
            .small()
            .text_size(BODY)
            .aria_label(self.label.clone())
            .cleanable(true)
            .on_paste(move |item, window, cx| {
                this.update(cx, |this, cx| this.paste(item, window, cx))
                    .unwrap_or(false)
            })
            .when(self.is_search, |input| {
                input.role(Role::SearchInput).prefix(
                    Icon::new(IconName::Search)
                        .small()
                        .text_color(theme.muted_foreground),
                )
            })
            // GPUI Kit は、操作している欄の枠を、誤りの色より優先して塗る。
            .when(self.is_invalid, |input| {
                input.focus_bordered(false).border_color(theme.danger)
            });
        div()
            .relative()
            .w_full()
            .on_key_down(cx.listener(Self::on_key_down))
            .capture_action(cx.listener(Self::hold_while_composing::<Escape>))
            .capture_action(cx.listener(Self::hold_while_composing::<IndentInline>))
            .capture_action(cx.listener(Self::hold_while_composing::<OutdentInline>))
            .capture_action(cx.listener(Self::hold_while_composing::<input::Undo>))
            .capture_action(cx.listener(Self::hold_while_composing::<input::Redo>))
            .capture_action(cx.listener(|this, _: &MoveToPreviousWord, _, cx| {
                this.move_by_word(Direction::Backward, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveToNextWord, _, cx| {
                this.move_by_word(Direction::Forward, cx);
            }))
            .capture_action(cx.listener(|this, _: &SelectToPreviousWordStart, _, cx| {
                this.select_by_word(Direction::Backward, cx);
            }))
            .capture_action(cx.listener(|this, _: &SelectToNextWordEnd, _, cx| {
                this.select_by_word(Direction::Forward, cx);
            }))
            .capture_action(
                cx.listener(|this, _: &DeleteToPreviousWordStart, window, cx| {
                    this.delete_by_word(Direction::Backward, window, cx);
                }),
            )
            .capture_action(cx.listener(|this, _: &DeleteToNextWordEnd, window, cx| {
                this.delete_by_word(Direction::Forward, window, cx);
            }))
            // 入力欄に変更の記録がある間は、画面の操作の取り消しに任せない。取り消しの連打が、
            // 直前の登録まで取り消すためである。
            .when(self.has_steps(cx), |this| {
                this.on_action(|_: &Undo, window, cx| {
                    window.dispatch_action(Box::new(input::Undo), cx);
                })
                .on_action(|_: &Redo, window, cx| {
                    window.dispatch_action(Box::new(input::Redo), cx);
                })
            })
            .child(input)
            .children(ring)
    }
}

/// 選択範囲の動く端を、語の区切りに移す。
fn extend_by_word(state: &mut InputState, direction: Direction, cx: &mut Context<InputState>) {
    let Range { start, end } = state.selected_range();
    let anchor = if state.is_selection_reversed() {
        end
    } else {
        start
    };
    let head = word_boundary(&state.value(), state.cursor(), direction);
    state.set_selected_range_with_direction(anchor.min(head)..anchor.max(head), head < anchor, cx);
}

/// macOS の標準の入力欄と同じ、語の区切りを返す。日本語の語は、macOS の辞書で分ける。位置は
/// UTF-8 のバイト単位で表す。
fn word_boundary(text: &str, offset: usize, direction: Direction) -> usize {
    let is_forward = direction == Direction::Forward;
    if offset == if is_forward { text.len() } else { 0 } {
        return offset;
    }
    let string =
        NSAttributedString::initWithString(NSAttributedString::alloc(), &NSString::from_str(text));
    let before = text.get(..offset).unwrap_or(text);
    let boundary = string.nextWordFromIndex_forward(before.encode_utf16().count(), is_forward);
    let mut offset_utf16 = 0;
    text.char_indices()
        .find_map(|(index, character)| {
            if offset_utf16 >= boundary {
                return Some(index);
            }
            offset_utf16 += character.len_utf16();
            None
        })
        .unwrap_or(text.len())
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use gpui_kit::{
        EntityInputHandler as _, Keystroke, TestAppContext, VisualTestContext, actions,
    };

    use super::*;
    use crate::theme::Theme;

    actions!(text_field_test, [Next, Cancel, Find]);

    /// 入力欄の外に届いた操作の数。
    #[derive(Clone, Debug, Default)]
    struct Outside {
        next: Rc<Cell<usize>>,
        cancel: Rc<Cell<usize>>,
        find: Rc<Cell<usize>>,
        undo: Rc<Cell<usize>>,
    }

    /// 設定画面と同じ割り当てを持つ、入力欄の周りの画面。
    struct Surrounding {
        field: Entity<TextField>,
        outside: Outside,
    }

    impl Render for Surrounding {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let count = |counter: &Rc<Cell<usize>>| {
                let counter = counter.clone();
                move || counter.set(counter.get() + 1)
            };
            let (next, cancel) = (count(&self.outside.next), count(&self.outside.cancel));
            let (find, undo) = (count(&self.outside.find), count(&self.outside.undo));
            div()
                .key_context("Surrounding")
                .on_action(move |_: &Next, _, _| next())
                .on_action(move |_: &Cancel, _, _| cancel())
                .on_action(move |_: &Find, _, _| find())
                .on_action(move |_: &Undo, _, _| undo())
                .child(self.field.clone())
        }
    }

    fn open_field(
        cx: &mut TestAppContext,
        build: impl FnOnce(&mut Window, &mut Context<TextField>) -> TextField,
    ) -> (Entity<TextField>, Outside, &mut VisualTestContext) {
        cx.update(|cx| {
            crate::settings_window::init(Theme::dark(), cx);
            let context = Some("Surrounding");
            cx.bind_keys([
                KeyBinding::new("tab", Next, context),
                KeyBinding::new("escape", Cancel, context),
                KeyBinding::new("cmd-f", Find, context),
            ]);
        });
        let outside = Outside::default();
        let (view, cx) = crate::settings_window::open_view(cx, |window, cx| Surrounding {
            field: cx.new(|cx| build(window, cx)),
            outside: outside.clone(),
        });
        let field = view.read_with(cx, |view, _| view.field.clone());
        field.update_in(cx, |field, window, cx| {
            field.focus_handle(cx).focus(window, cx);
        });
        cx.run_until_parked();
        (field, outside, cx)
    }

    fn open(cx: &mut TestAppContext) -> (Entity<TextField>, Outside, &mut VisualTestContext) {
        open_field(cx, |window, cx| {
            TextField::new("読み", "例: かさね", window, cx)
        })
    }

    fn text(field: &Entity<TextField>, cx: &VisualTestContext) -> String {
        field.read_with(cx, |field, cx| field.text(cx).to_string())
    }

    fn compose(field: &Entity<TextField>, text: &str, cx: &mut VisualTestContext) {
        field.update_in(cx, |field, window, cx| {
            field.state.update(cx, |state, cx| {
                state.replace_and_mark_text_in_range(None, text, None, window, cx);
            });
        });
        cx.run_until_parked();
    }

    fn commit(field: &Entity<TextField>, text: &str, cx: &mut VisualTestContext) {
        field.update_in(cx, |field, window, cx| {
            field.state.update(cx, |state, cx| {
                state.replace_text_in_range(None, text, window, cx);
            });
        });
        cx.run_until_parked();
    }

    fn count_submissions(field: &Entity<TextField>, cx: &mut VisualTestContext) -> Rc<Cell<usize>> {
        let count = Rc::new(Cell::new(0));
        let counter = count.clone();
        cx.update(|_, cx| {
            cx.subscribe(field, move |_, _: &TextSubmitted, _| {
                counter.set(counter.get() + 1);
            })
            .detach();
        });
        count
    }

    #[test]
    fn finds_the_words_of_the_system_dictionary() {
        let text = "東京都民と会う";
        let end = |offset| &text[..word_boundary(text, offset, Direction::Forward)];
        assert_eq!(end(0), "東京");
        assert_eq!(end("東京".len()), "東京都民");
        let start = |offset| word_boundary(text, offset, Direction::Backward);
        assert_eq!(start("東京都民".len()), "東京".len());
        assert_eq!(end(text.len()), text);
        assert_eq!(start(0), 0);
        // UTF-16 で 2 単位の文字の後も、位置がずれない。
        let text = "😀 abc";
        let space = "😀".len();
        assert_eq!(word_boundary(text, space, Direction::Forward), text.len());
        assert_eq!(
            word_boundary(text, text.len(), Direction::Backward),
            space + 1
        );
    }

    #[gpui_kit::test]
    fn edits_by_words(cx: &mut TestAppContext) {
        let (field, _, cx) = open(cx);
        let mut press = |keys: &str| {
            cx.simulate_keystrokes(keys);
            text(&field, cx)
        };
        press("a b c space d e f");
        assert_eq!(press("alt-backspace"), "abc ");
        assert_eq!(press("alt-left x"), "xabc ");
        assert_eq!(press("alt-right y"), "xabcy ");
        assert_eq!(press("shift-alt-left z"), "z ");
        assert_eq!(press("alt-left alt-delete"), " ");
        // 選択の途中で向きを変えても、選び始めた位置を保つ。
        field.update_in(cx, |field, window, cx| {
            field.set_text("東京都民", window, cx);
        });
        let mut press = |keys: &str| {
            cx.simulate_keystrokes(keys);
            text(&field, cx)
        };
        assert_eq!(press("alt-left shift-alt-right x"), "東京x");
        assert_eq!(press("cmd-z"), "東京都民");
        assert_eq!(
            press("cmd-right alt-left shift-alt-left shift-alt-right shift-alt-right y"),
            "東京y"
        );
        // 端では、何も削除しない。
        assert_eq!(press("alt-delete"), "東京y");
        assert_eq!(press("cmd-left alt-backspace"), "東京y");
    }

    #[gpui_kit::test]
    fn moves_to_the_ends_with_the_vertical_arrows(cx: &mut TestAppContext) {
        let (field, _, cx) = open(cx);
        let mut press = |keys: &str| {
            cx.simulate_keystrokes(keys);
            text(&field, cx)
        };
        assert_eq!(press("b c up a down d"), "abcd");
        assert_eq!(press("up right shift-down x"), "ax");
        assert_eq!(press("shift-up y"), "y");
    }

    #[gpui_kit::test]
    fn submits_once_while_return_is_held(cx: &mut TestAppContext) {
        let (field, _, cx) = open(cx);
        let submissions = count_submissions(&field, cx);
        cx.simulate_input("かさね");
        cx.simulate_keystrokes("enter");
        assert_eq!(submissions.get(), 1);
        for _ in 0..3 {
            cx.simulate_event(KeyDownEvent {
                keystroke: Keystroke::parse("enter").unwrap(),
                is_held: true,
                prefer_character_input: false,
            });
        }
        assert_eq!(submissions.get(), 1);
        assert_eq!(text(&field, cx), "かさね");
    }

    #[gpui_kit::test]
    fn leaves_the_keys_of_the_window_to_the_window(cx: &mut TestAppContext) {
        let (field, outside, cx) = open(cx);
        cx.simulate_input("かさね");
        cx.simulate_keystrokes("cmd-f escape tab");
        assert_eq!(outside.find.get(), 1);
        assert_eq!(outside.cancel.get(), 1);
        assert_eq!(outside.next.get(), 1);
        assert_eq!(text(&field, cx), "かさね");
    }

    #[gpui_kit::test]
    fn keeps_the_keys_inside_while_composing(cx: &mut TestAppContext) {
        let (field, outside, cx) = open(cx);
        let submissions = count_submissions(&field, cx);
        compose(&field, "かさ", cx);
        cx.simulate_keystrokes("enter escape tab cmd-z");
        assert_eq!(submissions.get(), 0);
        assert_eq!(outside.cancel.get(), 0);
        assert_eq!(outside.next.get(), 0);
        assert_eq!(outside.undo.get(), 0);
        assert_eq!(text(&field, cx), "かさ");
        commit(&field, "重", cx);
        cx.simulate_keystrokes("enter escape tab");
        assert_eq!(text(&field, cx), "重");
        assert_eq!(submissions.get(), 1);
        assert_eq!(outside.cancel.get(), 1);
        assert_eq!(outside.next.get(), 1);
    }

    #[gpui_kit::test]
    fn undoes_its_own_changes_before_those_of_the_window(cx: &mut TestAppContext) {
        let (field, outside, cx) = open(cx);
        // 変更がない間は、画面の操作を取り消す。
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(outside.undo.get(), 1);
        cx.simulate_input("safari");
        cx.simulate_keystrokes("cmd-a");
        cx.simulate_input("x");
        assert_eq!(text(&field, cx), "x");
        // 取り消す変更がなくなっても、画面の操作の取り消しには渡さない。
        for expected in ["safari", "", ""] {
            cx.simulate_keystrokes("cmd-z");
            assert_eq!(text(&field, cx), expected);
        }
        cx.simulate_keystrokes("shift-cmd-z");
        assert_eq!(text(&field, cx), "safari");
        // メニューの項目も、同じ変更を取り消す。
        cx.dispatch_action(Undo);
        assert_eq!(text(&field, cx), "");
        assert_eq!(outside.undo.get(), 1);

        field.update_in(cx, |field, window, cx| field.set_text("重", window, cx));
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text(&field, cx), "重");
        assert_eq!(outside.undo.get(), 2);
    }

    #[gpui_kit::test]
    fn undoes_a_composition_at_once(cx: &mut TestAppContext) {
        let (field, outside, cx) = open(cx);
        for text in ["に", "にほ", "にほん"] {
            compose(&field, text, cx);
        }
        commit(&field, "日本", cx);
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(text(&field, cx), "");

        // 入力を取り消した場合は、変更として残さない。
        field.update_in(cx, |field, window, cx| field.set_text("", window, cx));
        compose(&field, "か", cx);
        compose(&field, "", cx);
        assert!(!field.read_with(cx, TextField::has_steps));
        cx.simulate_keystrokes("cmd-z");
        assert_eq!(outside.undo.get(), 1);
    }

    #[gpui_kit::test]
    fn reports_the_changes_while_composing(cx: &mut TestAppContext) {
        let (field, _, cx) = open(cx);
        let changes = Rc::new(Cell::new(0));
        let counter = changes.clone();
        cx.update(|_, cx| {
            cx.subscribe(&field, move |_, _: &TextChanged, _| {
                counter.set(counter.get() + 1);
            })
            .detach();
        });
        compose(&field, "か", cx);
        compose(&field, "かさ", cx);
        assert_eq!(changes.get(), 2);
        commit(&field, "かさ", cx);
        assert_eq!(changes.get(), 2);
        field.update_in(cx, |field, window, cx| field.set_text("", window, cx));
        cx.run_until_parked();
        assert_eq!(changes.get(), 2);
    }

    #[gpui_kit::test]
    fn clears_the_search_with_escape(cx: &mut TestAppContext) {
        let (field, outside, cx) = open_field(cx, TextField::for_search);
        cx.simulate_input("かさね");
        cx.simulate_keystrokes("escape");
        assert_eq!(text(&field, cx), "");
        assert_eq!(outside.cancel.get(), 0);
        cx.simulate_keystrokes("escape");
        assert_eq!(outside.cancel.get(), 1);
    }

    #[gpui_kit::test]
    fn pastes_into_one_line(cx: &mut TestAppContext) {
        let (field, _, cx) = open(cx);
        for clipboard in ["かさね\t襲", "かさね\r\n襲"] {
            cx.write_to_clipboard(ClipboardItem::new_string(clipboard.to_owned()));
            cx.simulate_keystrokes("cmd-a cmd-v");
            assert_eq!(text(&field, cx), "かさね 襲");
        }
        cx.simulate_keystrokes("cmd-a cmd-x cmd-v cmd-v");
        assert_eq!(text(&field, cx), "かさね 襲かさね 襲");
    }
}
