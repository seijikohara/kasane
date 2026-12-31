//! 1 行の入力欄。
//!
//! GPUI の `input` の例を基にしている。日本語などの入力メソッドに対応する。

#![expect(
    clippy::derive_partial_eq_without_eq,
    reason = "GPUI の `actions!` が作る型である"
)]

use std::ops::Range;

use gpui_kit::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Div, Element, ElementId, ElementInputHandler,
    Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable, GlobalElementId,
    InspectorElementId, KeyBinding, KeyDownEvent, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, Role, ShapedLine, SharedString,
    Stateful, Style, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div,
    fill, point, prelude::*, px, relative, size,
};
use objc2::AnyThread as _;
use objc2_app_kit::NSAttributedStringAppKitAdditions as _;
use objc2_foundation::{NSAttributedString, NSString};
use unicode_segmentation::UnicodeSegmentation as _;

use crate::{
    assets::IconName,
    theme,
    ui::components::{CONTROL_HEIGHT, focus_ring},
};

const KEY_CONTEXT: &str = "TextInput";
const CARET_WIDTH: Pixels = px(1.5);
/// 取り消せる変更の数の上限。
const MAX_UNDO_STEPS: usize = 100;

actions!(
    text_input,
    [
        /// 選択範囲、または挿入位置の前の文字を削除する。
        Backspace,
        /// 選択範囲、または挿入位置の後の文字を削除する。
        Delete,
        /// 挿入位置を 1 文字左へ移動する。
        Left,
        /// 挿入位置を 1 文字右へ移動する。
        Right,
        /// 選択範囲を 1 文字左へ広げる。
        SelectLeft,
        /// 選択範囲を 1 文字右へ広げる。
        SelectRight,
        /// すべての文字を選択する。
        SelectAll,
        /// 挿入位置を先頭へ移動する。
        Home,
        /// 挿入位置を末尾へ移動する。
        End,
        /// クリップボードの文字列を挿入する。
        Paste,
        /// 選択範囲を切り取る。
        Cut,
        /// 選択範囲をコピーする。
        Copy,
        /// 挿入位置を前の語の先頭に移す。
        WordLeft,
        /// 挿入位置を次の語の末尾に移す。
        WordRight,
        /// 選択範囲を前の語の先頭まで広げる。
        SelectWordLeft,
        /// 選択範囲を次の語の末尾まで広げる。
        SelectWordRight,
        /// 選択範囲を先頭まで広げる。
        SelectHome,
        /// 選択範囲を末尾まで広げる。
        SelectEnd,
        /// 挿入位置の前の語を削除する。
        DeleteWord,
        /// 先頭から挿入位置までを削除する。
        DeleteToStart,
        /// 検索の語を消す。
        ClearSearch,
        /// 直前の変更を取り消す。
        Undo,
        /// 取り消した変更をやり直す。
        Redo,
    ]
);

/// すべての入力欄のキーの割り当てを登録する。
pub fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, context),
        KeyBinding::new("delete", Delete, context),
        KeyBinding::new("left", Left, context),
        KeyBinding::new("right", Right, context),
        KeyBinding::new("shift-left", SelectLeft, context),
        KeyBinding::new("shift-right", SelectRight, context),
        KeyBinding::new("cmd-left", Home, context),
        KeyBinding::new("cmd-right", End, context),
        KeyBinding::new("up", Home, context),
        KeyBinding::new("down", End, context),
        KeyBinding::new("alt-left", WordLeft, context),
        KeyBinding::new("alt-right", WordRight, context),
        KeyBinding::new("shift-alt-left", SelectWordLeft, context),
        KeyBinding::new("shift-alt-right", SelectWordRight, context),
        KeyBinding::new("shift-cmd-left", SelectHome, context),
        KeyBinding::new("shift-cmd-right", SelectEnd, context),
        KeyBinding::new("shift-up", SelectHome, context),
        KeyBinding::new("shift-down", SelectEnd, context),
        KeyBinding::new("shift-home", SelectHome, context),
        KeyBinding::new("shift-end", SelectEnd, context),
        KeyBinding::new("alt-backspace", DeleteWord, context),
        KeyBinding::new("cmd-backspace", DeleteToStart, context),
        KeyBinding::new("escape", ClearSearch, context),
        KeyBinding::new("home", Home, context),
        KeyBinding::new("end", End, context),
        KeyBinding::new("cmd-a", SelectAll, context),
        KeyBinding::new("cmd-v", Paste, context),
        KeyBinding::new("cmd-x", Cut, context),
        KeyBinding::new("cmd-c", Copy, context),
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

/// 変更の前後の内容。
#[derive(Clone, Debug)]
struct Snapshot {
    content: SharedString,
    selected_range: Range<usize>,
}

/// 入力欄の状態。
#[derive(Debug)]
pub struct TextInput {
    focus_handle: FocusHandle,
    label: SharedString,
    placeholder: SharedString,
    icon: Option<IconName>,
    /// 内容に誤りがあるかどうか。
    is_invalid: bool,
    content: SharedString,
    /// 選択範囲。UTF-8 のバイト単位で表す。
    selected_range: Range<usize>,
    selection_reversed: bool,
    /// 入力メソッドが確定していない範囲。
    marked_range: Option<Range<usize>>,
    last_layout: Option<ShapedLine>,
    /// 最後に描画した文字列の範囲。欄に収まらない文字列では、見えない部分を含む。
    last_bounds: Option<Bounds<Pixels>>,
    /// 挿入位置が見えるように、文字列を左にずらした量。
    scrolled: Pixels,
    is_selecting: bool,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// 続けて入力した文字列の末尾。続く入力を、1 回の変更として取り消す。
    typing_end: Option<usize>,
}

impl EventEmitter<TextChanged> for TextInput {}
impl EventEmitter<TextSubmitted> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextInput {
    /// 空の入力欄を作る。スクリーンリーダーは `label` を読み上げる。
    pub fn new(
        label: impl Into<SharedString>,
        placeholder: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle().tab_stop(true),
            label: label.into(),
            placeholder: placeholder.into(),
            icon: None,
            is_invalid: false,
            content: SharedString::default(),
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_layout: None,
            last_bounds: None,
            scrolled: px(0.),
            is_selecting: false,
            undo: Vec::new(),
            redo: Vec::new(),
            typing_end: None,
        }
    }

    /// 検索の入力欄にする。
    #[must_use]
    pub fn for_search(self) -> Self {
        Self {
            icon: Some(IconName::Search),
            ..self
        }
    }

    /// 入力した文字列を返す。
    #[must_use]
    pub fn text(&self) -> &str {
        &self.content
    }

    /// 内容に誤りがあることを、枠の色で示す。
    pub fn set_invalid(&mut self, is_invalid: bool, cx: &mut Context<Self>) {
        self.is_invalid = is_invalid;
        cx.notify();
    }

    /// 取り消しとやり直しの対象になる変更があるかどうかを返す。
    pub(crate) const fn has_steps(&self) -> bool {
        self.marked_range.is_some() || !self.undo.is_empty() || !self.redo.is_empty()
    }

    /// 文字列の全体を選択し、キーボードの操作の対象にする。
    pub fn start_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window, cx);
        self.select_all(window, cx);
    }

    /// 文字列を置き換える。置き換える前の内容には戻せない。
    pub fn set_text(&mut self, text: &str, window: &Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        self.replace(0..self.content.len(), text, window, cx);
        self.undo.clear();
        self.redo.clear();
        self.typing_end = None;
    }

    /// 文字列を消去する。
    pub fn clear(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.replace(0..self.content.len(), "", window, cx);
        self.marked_range = None;
    }

    /// すべての文字を選択する。
    pub fn select_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx);
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_none()
            && let Some(snapshot) = self.undo.pop()
        {
            let current = self.restore(snapshot, window, cx);
            self.redo.push(current);
        }
    }

    fn redo(&mut self, _: &Redo, window: &mut Window, cx: &mut Context<Self>) {
        if self.marked_range.is_none()
            && let Some(snapshot) = self.redo.pop()
        {
            let current = self.restore(snapshot, window, cx);
            self.undo.push(current);
        }
    }

    /// 内容を戻し、戻す前の内容を返す。
    fn restore(&mut self, snapshot: Snapshot, window: &Window, cx: &mut Context<Self>) -> Snapshot {
        let current = self.snapshot();
        self.content = snapshot.content;
        self.selected_range = snapshot.selected_range;
        self.selection_reversed = false;
        self.typing_end = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.emit(TextChanged);
        cx.notify();
        current
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot {
            content: self.content.clone(),
            selected_range: self.selected_range.clone(),
        }
    }

    /// 変更の前の内容を記録する。未確定の間の変更と、続けて入力した文字は、1 回の変更として
    /// 扱う。
    fn record(&mut self, range: &Range<usize>) {
        let is_typing = range.is_empty() && self.typing_end == Some(range.start);
        if self.marked_range.is_some() || is_typing {
            return;
        }
        self.undo.push(self.snapshot());
        if self.undo.len() > MAX_UNDO_STEPS {
            self.undo.remove(0);
        }
        self.redo.clear();
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        let offset = if self.selected_range.is_empty() {
            self.previous_boundary(self.cursor_offset())
        } else {
            self.selected_range.start
        };
        self.move_to(offset, window, cx);
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        let offset = if self.selected_range.is_empty() {
            self.next_boundary(self.cursor_offset())
        } else {
            self.selected_range.end
        };
        self.move_to(offset, window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        self.delete_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    /// 選択範囲を削除する。選択していない場合は、挿入位置から `offset` までを削除する。
    fn delete_to(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.select_to(offset, window, cx);
        }
        self.replace_text_in_range(None, "", window, cx);
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.replace_text_in_range(None, &text.replace(['\r', '\n', '\t'], " "), window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        self.copy_selection(cx);
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if self.copy_selection(cx) {
            self.replace_text_in_range(None, "", window, cx);
        }
    }

    fn copy_selection(&self, cx: &Context<Self>) -> bool {
        let selection = &self.content[self.selected_range.clone()];
        if selection.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(selection.to_owned()));
        true
    }

    /// Return キーで入力を終える。キーの割り当てでは、押し続けたキーを区別できない。
    fn on_key_down(event: &KeyDownEvent, cx: &mut Context<Self>) {
        if event.keystroke.key != "enter" || event.keystroke.modifiers.modified() {
            return;
        }
        // 他の部品で押したキーが、焦点が移った後も続くことがある。
        if !event.is_held {
            cx.emit(TextSubmitted);
        }
        cx.stop_propagation();
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = true;
        let offset = self.offset_at(event.position);
        if event.click_count == 2 {
            self.select_all(window, cx);
        } else if event.modifiers.shift {
            self.select_to(offset, window, cx);
        } else {
            self.move_to(offset, window, cx);
        }
    }

    const fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting && event.dragging() {
            self.select_to(self.offset_at(event.position), window, cx);
        }
    }

    const fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn move_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        self.selected_range = offset..offset;
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn select_to(&mut self, offset: usize, window: &Window, cx: &mut Context<Self>) {
        if self.selection_reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    /// ポインタに最も近い文字の位置を返す。内容を変えた後、次に描画するまでは、画面の文字と
    /// 内容が一致しない。描画するまでの間は、現在の挿入位置を返す。
    fn offset_at(&self, position: Point<Pixels>) -> usize {
        match (&self.last_bounds, &self.last_layout) {
            (Some(bounds), Some(line)) if line.text == self.content => {
                line.closest_index_for_x(position.x - bounds.left())
            }
            _ => self.cursor_offset(),
        }
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(index, _)| (index < offset).then_some(index))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(index, _)| (index > offset).then_some(index))
            .unwrap_or(self.content.len())
    }

    /// 挿入位置の移動、選択、削除の操作を加える。
    fn with_movement(element: Stateful<Div>, cx: &Context<Self>) -> Stateful<Div> {
        element
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(|this, _: &SelectLeft, window, cx| {
                this.select_to(this.previous_boundary(this.cursor_offset()), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectRight, window, cx| {
                this.select_to(this.next_boundary(this.cursor_offset()), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectAll, window, cx| this.select_all(window, cx)))
            .on_action(cx.listener(|this, _: &Home, window, cx| this.move_to(0, window, cx)))
            .on_action(cx.listener(|this, _: &End, window, cx| {
                this.move_to(this.content.len(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &WordLeft, window, cx| {
                this.move_to(this.previous_word(this.cursor_offset()), window, cx);
            }))
            .on_action(cx.listener(|this, _: &WordRight, window, cx| {
                this.move_to(this.next_word(this.cursor_offset()), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectWordLeft, window, cx| {
                this.select_to(this.previous_word(this.cursor_offset()), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectWordRight, window, cx| {
                this.select_to(this.next_word(this.cursor_offset()), window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectHome, window, cx| {
                this.select_to(0, window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectEnd, window, cx| {
                this.select_to(this.content.len(), window, cx);
            }))
            .on_action(cx.listener(|this, _: &DeleteWord, window, cx| {
                this.delete_to(this.previous_word(this.cursor_offset()), window, cx);
            }))
            .on_action(cx.listener(|this, _: &DeleteToStart, window, cx| {
                this.delete_to(0, window, cx);
            }))
    }

    /// `offset` より前にある語の先頭を返す。
    fn previous_word(&self, offset: usize) -> usize {
        if offset == 0 {
            return 0;
        }
        self.next_word_boundary(offset, false)
    }

    /// `offset` より後にある語の末尾を返す。
    fn next_word(&self, offset: usize) -> usize {
        if offset == self.content.len() {
            return offset;
        }
        self.next_word_boundary(offset, true)
    }

    /// macOS の標準の入力欄と同じ、語の区切りを返す。日本語の語は、macOS の辞書で分ける。
    fn next_word_boundary(&self, offset: usize, is_forward: bool) -> usize {
        let text = NSAttributedString::initWithString(
            NSAttributedString::alloc(),
            &NSString::from_str(&self.content),
        );
        let index = text.nextWordFromIndex_forward(self.offset_to_utf16(offset), is_forward);
        self.offset_from_utf16(index)
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        self.content
            .char_indices()
            .find_map(|(index, character)| {
                if utf16_offset >= offset {
                    return Some(index);
                }
                utf16_offset += character.len_utf16();
                None
            })
            .unwrap_or(self.content.len())
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        self.content
            .char_indices()
            .take_while(|&(index, _)| index < offset)
            .map(|(_, character)| character.len_utf16())
            .sum()
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range.start)..self.offset_from_utf16(range.end)
    }

    /// 新しい文字列で置き換える範囲を返す。指定された範囲、未確定の範囲、選択範囲の順に
    /// 優先する。
    fn replaced_range(&self, range_utf16: Option<Range<usize>>) -> Range<usize> {
        range_utf16
            .map(|range| self.range_from_utf16(&range))
            .or_else(|| self.marked_range.clone())
            .unwrap_or_else(|| self.selected_range.clone())
    }

    fn replace(
        &mut self,
        range: Range<usize>,
        new_text: &str,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let has_changed = self.content[range.clone()] != *new_text;
        self.record(&range);
        let mut content = self.content.to_string();
        content.replace_range(range.clone(), new_text);
        self.content = content.into();
        let end = range.start + new_text.len();
        self.typing_end = (range.is_empty() && !new_text.is_empty()).then_some(end);
        // 入力を取り消して元に戻った場合は、変更として残さない。
        self.undo
            .pop_if(|snapshot| snapshot.content == self.content);
        self.selected_range = end..end;
        self.selection_reversed = false;
        window.notify_text_input_changed(&self.focus_handle);
        if has_changed {
            cx.emit(TextChanged);
        }
        cx.notify();
    }
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn set_selected_text_range(
        &mut self,
        range_utf16: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selected_range = self.range_from_utf16(&range_utf16);
        self.selection_reversed = false;
        window.notify_text_selection_changed(&self.focus_handle);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.content.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        window.notify_text_input_changed(&self.focus_handle);
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.replaced_range(range_utf16);
        self.replace(range, new_text, window, cx);
        self.marked_range = None;
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.replaced_range(range_utf16);
        let start = range.start;
        self.replace(range, new_text, window, cx);
        self.marked_range = (!new_text.is_empty()).then(|| start..start + new_text.len());
        if let Some(selected) = new_selected_range_utf16 {
            // 入力メソッドは、挿入した文字列の先頭から数える。
            let start_utf16 = self.offset_to_utf16(start);
            let length_utf16 = new_text.encode_utf16().count();
            self.selected_range = self.range_from_utf16(
                &(start_utf16 + selected.start.min(length_utf16)
                    ..start_utf16 + selected.end.min(length_utf16)),
            );
        }
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let layout = self
            .last_layout
            .as_ref()
            .filter(|layout| layout.text == self.content)?;
        let range = self.range_from_utf16(&range_utf16);
        let left = |index| bounds.left() + layout.x_for_index(index);
        Some(Bounds::from_corners(
            point(left(range.start), bounds.top()),
            point(left(range.end), bounds.bottom()),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let position = self.last_bounds?.localize(&point)?;
        let layout = self
            .last_layout
            .as_ref()
            .filter(|layout| layout.text == self.content)?;
        Some(self.offset_to_utf16(layout.closest_index_for_x(position.x)))
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &*theme::for_window(window, cx);
        let (muted, background) = (theme.text_muted, theme.field);
        let (border, ring_color) = if self.is_invalid {
            let critical = theme.critical;
            (critical, theme.focus_ring.map(|_| critical))
        } else {
            (theme.control_border, theme.focus_ring)
        };
        // 入力欄に変更の記録がある間は、画面の操作の取り消しに任せない。取り消しの連打が、
        // 直前の登録まで取り消すためである。
        let has_steps = self.has_steps();
        let is_filled_search = self.icon.is_some() && !self.content.is_empty();
        Self::with_movement(div().id("text-input"), cx)
            .role(if self.icon.is_some() {
                Role::SearchInput
            } else {
                Role::TextInput
            })
            .aria_label(self.label.clone())
            .aria_value(self.content.clone())
            .aria_placeholder(self.placeholder.clone())
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_key_down(cx.listener(|_, event, _, cx| Self::on_key_down(event, cx)))
            .when(has_steps, |this| {
                this.on_action(cx.listener(Self::undo))
                    .on_action(cx.listener(Self::redo))
            })
            .when(is_filled_search, |this| {
                this.on_action(
                    cx.listener(|this, _: &ClearSearch, window, cx| this.clear(window, cx)),
                )
            })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .flex()
            .items_center()
            .gap_1p5()
            .w_full()
            .h(CONTROL_HEIGHT)
            .px_2()
            .rounded(px(6.))
            .bg(background)
            .border_1()
            .border_color(border)
            .focus(move |style| focus_ring(style, ring_color, background))
            .children(self.icon.map(|name| icon(name, muted)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(TextLine { input: cx.entity() }),
            )
            .when(!self.content.is_empty(), |this| {
                this.child(
                    div()
                        .id("clear")
                        .role(Role::Button)
                        .aria_label("消去")
                        .cursor(CursorStyle::Arrow)
                        .child(icon(IconName::X, muted))
                        .on_click(cx.listener(|this, _, window, cx| this.clear(window, cx))),
                )
            })
    }
}

/// 文字列、選択範囲、挿入位置を描く。
struct TextLine {
    input: Entity<TextInput>,
}

struct TextLinePrepaint {
    line: ShapedLine,
    /// 文字列の範囲。欄に収まらない文字列では、見えない部分を含む。
    bounds: Bounds<Pixels>,
    scrolled: Pixels,
    /// 選択範囲、または挿入位置。欄がキーボードの操作の対象ではない場合は `None` になる。
    highlight: Option<PaintQuad>,
}

impl Element for TextLine {
    type RequestLayoutState = ();
    type PrepaintState = TextLinePrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = window.line_height().into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> TextLinePrepaint {
        let theme = theme::for_window(window, cx);
        let input = self.input.read(cx);
        let is_focused = input.focus_handle.is_focused(window);
        let caret_color = theme.focus_ring.filter(|_| is_focused);
        let style = window.text_style();
        let (text, color) = if input.content.is_empty() {
            (input.placeholder.clone(), theme.text_muted)
        } else {
            (input.content.clone(), style.color)
        };
        let run = |len: usize, underline: Option<UnderlineStyle>| TextRun {
            len,
            font: style.font(),
            color,
            background_color: None,
            underline,
            strikethrough: None,
        };
        let marked = input.marked_range.clone().unwrap_or(text.len()..text.len());
        let underline = UnderlineStyle {
            color: Some(color),
            thickness: px(1.),
            wavy: false,
        };
        let runs: Vec<_> = [
            run(marked.start, None),
            run(marked.len(), Some(underline)),
            run(text.len() - marked.end, None),
        ]
        .into_iter()
        .filter(|run| run.len > 0)
        .collect();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line = window
            .text_system()
            .shape_line(text, font_size, &runs, None);

        // 操作の対象ではない欄は、文字列の先頭を表示する。
        let scrolled = if is_focused {
            scroll_to_caret(
                line.x_for_index(input.cursor_offset()),
                input.scrolled,
                line.width(),
                bounds.size.width,
            )
        } else {
            px(0.)
        };
        let bounds = Bounds::from_corners(
            point(bounds.left() - scrolled, bounds.top()),
            bounds.bottom_right(),
        );
        let left = |index| bounds.left() + line.x_for_index(index);
        let selected = &input.selected_range;
        let highlight = caret_color.map(|color| {
            if selected.is_empty() {
                let caret = Bounds::new(
                    point(left(input.cursor_offset()), bounds.top()),
                    size(CARET_WIDTH, bounds.size.height),
                );
                fill(caret, color)
            } else {
                let selection = Bounds::from_corners(
                    point(left(selected.start), bounds.top()),
                    point(left(selected.end), bounds.bottom()),
                );
                fill(selection, color.opacity(0.3))
            }
        });
        TextLinePrepaint {
            line,
            bounds,
            scrolled,
            highlight,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        prepaint: &mut TextLinePrepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let bounds = prepaint.bounds;
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        if let Some(highlight) = prepaint.highlight.take() {
            window.paint_quad(highlight);
        }
        let line = prepaint.line.clone();
        if let Err(error) = line.paint(
            bounds.origin,
            window.line_height(),
            TextAlign::Left,
            None,
            window,
            cx,
        ) {
            log::error!("入力欄を描画できない: {error:#}");
        }
        self.input.update(cx, |input, _| {
            input.last_layout = Some(line);
            input.last_bounds = Some(bounds);
            input.scrolled = prepaint.scrolled;
        });
    }
}

/// 挿入位置が見えるように、文字列を左にずらす量を決める。見えている間は、`scrolled` を変えない。
fn scroll_to_caret(caret: Pixels, scrolled: Pixels, text: Pixels, visible: Pixels) -> Pixels {
    let hidden = |width: Pixels| (width + CARET_WIDTH - visible).max(px(0.));
    scrolled.min(caret).max(hidden(caret)).min(hidden(text))
}

fn icon(name: IconName, color: gpui_kit::Hsla) -> impl IntoElement {
    gpui_kit::component::Icon::new(name)
        .size(px(15.))
        .flex_none()
        .text_color(color)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;
    use gpui_kit::{Modifiers, TestAppContext, VisualTestContext};

    fn open(cx: &mut TestAppContext) -> (Entity<TextInput>, &mut VisualTestContext) {
        cx.update(|cx| {
            cx.set_global(Theme::dark());
            init(cx);
        });
        let (input, cx) = cx.add_window_view(|_, cx| TextInput::new("検索", "単語を検索", cx));
        input.update_in(cx, |input, window, cx| {
            input.focus_handle.focus(window, cx);
        });
        (input, cx)
    }

    #[gpui_kit::test]
    fn edits_whole_characters(cx: &mut TestAppContext) {
        let (input, cx) = open(cx);
        cx.simulate_input("ab日本");
        cx.simulate_keystrokes("backspace left backspace");
        input.read_with(cx, |input, _| assert_eq!(input.text(), "a日"));
    }

    #[gpui_kit::test]
    fn typing_replaces_the_selection(cx: &mut TestAppContext) {
        let (input, cx) = open(cx);
        cx.simulate_input("safari");
        cx.simulate_keystrokes("shift-left shift-left");
        cx.simulate_input("x");
        input.read_with(cx, |input, _| assert_eq!(input.text(), "safax"));
        cx.simulate_keystrokes("cmd-a delete");
        input.read_with(cx, |input, _| assert_eq!(input.text(), ""));
    }

    #[gpui_kit::test]
    fn moves_text_through_the_clipboard(cx: &mut TestAppContext) {
        let (input, cx) = open(cx);
        cx.simulate_input("rustc");
        cx.simulate_keystrokes("cmd-a cmd-x cmd-v cmd-v");
        input.read_with(cx, |input, _| assert_eq!(input.text(), "rustcrustc"));
    }

    #[gpui_kit::test]
    fn undoes_and_redoes_changes(cx: &mut TestAppContext) {
        let (input, cx) = open(cx);
        let text =
            |cx: &mut VisualTestContext| input.read_with(cx, |input, _| input.text().to_owned());
        cx.simulate_input("safari");
        cx.simulate_keystrokes("backspace");
        cx.simulate_input("x");
        assert_eq!(text(cx), "safarx");
        // 続けて入力した文字は、まとめて取り消す。
        // 取り消す変更がなくなっても、画面の操作の取り消しには渡さない。
        for expected in ["safar", "safari", "", ""] {
            cx.run_until_parked();
            assert!(cx.update(|window, cx| window.is_action_available(&Undo, cx)));
            cx.simulate_keystrokes("cmd-z");
            assert_eq!(text(cx), expected);
        }
        cx.simulate_keystrokes("shift-cmd-z shift-cmd-z");
        assert_eq!(text(cx), "safar");
        cx.simulate_input("y");
        cx.simulate_keystrokes("shift-cmd-z");
        assert_eq!(text(cx), "safary");
    }

    #[gpui_kit::test]
    fn edits_by_words(cx: &mut TestAppContext) {
        let (input, cx) = open(cx);
        let mut press = |keys: &str| {
            cx.simulate_keystrokes(keys);
            input.read_with(cx, |input, _| input.text().to_owned())
        };
        press("a b c space d e f");
        assert_eq!(press("alt-backspace"), "abc ");
        assert_eq!(press("alt-left x"), "xabc ");
        assert_eq!(press("alt-right y"), "xabcy ");
        assert_eq!(press("shift-alt-left z"), "z ");
        assert_eq!(press("down a cmd-left right cmd-backspace"), " a");
        assert_eq!(press("up shift-cmd-right b"), "b");
        assert_eq!(press("shift-up c"), "c");

        // 日本語も、語の単位で移る。
        input.update_in(cx, |input, window, cx| {
            input.set_text("東京都民と会う", window, cx);
            let end =
                |input: &TextInput, offset| input.content[..input.next_word(offset)].to_owned();
            assert_eq!(end(input, 0), "東京");
            assert_eq!(end(input, "東京".len()), "東京都民");
            assert_eq!(input.previous_word("東京都民".len()), "東京".len());
            assert_eq!(input.next_word(input.content.len()), input.content.len());
            assert_eq!(input.previous_word(0), 0);
        });
    }

    #[gpui_kit::test]
    fn keeps_the_caret_visible(cx: &mut TestAppContext) {
        let (input, cx) = open(cx);
        let caret = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            input.read_with(cx, |input, _| {
                let bounds = input.last_bounds.unwrap();
                let layout = input.last_layout.as_ref().unwrap();
                let caret = bounds.left() + layout.x_for_index(input.cursor_offset());
                (caret, bounds.left() + input.scrolled, bounds.right())
            })
        };
        cx.simulate_input(&"長い文".repeat(200));
        for key in ["left", "home", "right", "end"] {
            cx.simulate_keystrokes(key);
            let (caret, left, right) = caret(cx);
            assert!(
                left <= caret && caret <= right,
                "{key}: {caret} {left} {right}"
            );
        }
        assert!(input.read_with(cx, |input, _| input.scrolled) > px(0.));
        // ポインタの位置は、画面に見えている文字に対応する。
        let end = input.read_with(cx, |input, _| {
            input.offset_at(input.last_bounds.unwrap().bottom_right())
        });
        assert_eq!(end, "長い文".len() * 200);
    }

    #[gpui_kit::test]
    fn undoes_a_composition_at_once(cx: &mut TestAppContext) {
        let (input, cx) = open(cx);
        input.update_in(cx, |input, window, cx| {
            for text in ["に", "にほ", "にほん"] {
                input.replace_and_mark_text_in_range(None, text, None, window, cx);
            }
            input.undo(&Undo, window, cx);
            assert_eq!(input.text(), "にほん");
            input.replace_text_in_range(None, "日本", window, cx);
            input.undo(&Undo, window, cx);
            assert_eq!(input.text(), "");

            input.replace_and_mark_text_in_range(None, "か", None, window, cx);
            input.replace_and_mark_text_in_range(None, "", None, window, cx);
            assert!(input.undo.is_empty());
            input.set_text("重", window, cx);
            assert!(input.undo.is_empty());
        });
    }

    #[gpui_kit::test]
    fn dragging_before_the_next_frame_selects_only_the_current_text(cx: &mut TestAppContext) {
        let (input, cx) = open(cx);
        cx.simulate_input("あいう");
        input.update_in(cx, |input, window, cx| {
            input.is_selecting = true;
            input.backspace(&Backspace, window, cx);
            let bounds = input.last_bounds.unwrap();
            let drag = MouseMoveEvent {
                position: bounds.top_right() + point(px(1_000.), px(0.)),
                pressed_button: Some(MouseButton::Left),
                modifiers: Modifiers::default(),
            };
            input.on_mouse_move(&drag, window, cx);
            assert_eq!(input.text(), "あい");
            assert!(input.selected_range.end <= input.text().len());
        });
    }

    #[gpui_kit::test]
    fn an_input_method_replaces_its_unconfirmed_text(cx: &mut TestAppContext) {
        let (input, cx) = open(cx);
        input.update_in(cx, |input, window, cx| {
            input.replace_and_mark_text_in_range(None, "に", None, window, cx);
            input.replace_and_mark_text_in_range(None, "にほん", None, window, cx);
            assert_eq!(input.marked_text_range(window, cx), Some(0..3));
            input.replace_text_in_range(None, "日本", window, cx);
            assert_eq!(input.text(), "日本");
            assert_eq!(input.marked_text_range(window, cx), None);
        });
    }
}
