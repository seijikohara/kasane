//! 入力先のアプリとの通信。
//!
//! 入力先は `IMKTextInput` プロトコルを実装する。アプリごとに実装の範囲が異なるため、
//! 失敗と例外を、値がないこととして扱う。

use std::panic::AssertUnwindSafe;

use kasane_engine::session::View;
use objc2::{exception, msg_send, rc::Retained, runtime::AnyObject};
use objc2_app_kit::NSScreen;
use objc2_foundation::{
    MainThreadMarker, NSAttributedString, NSDictionary, NSMutableAttributedString, NSNotFound,
    NSNumber, NSPoint, NSRange, NSRect, NSSize, NSString, ns_string,
};
use objc2_input_method_kit::IMKInputController;

/// 挿入位置の前から読み取る最大の長さ(UTF-16)。
const MAX_CONTEXT_LENGTH: usize = 40;
/// 変換し直す選択の最大の長さ(UTF-16)。読みは表記より長くなり、1 回の変換で扱える読みの長さに
/// 上限がある。
const MAX_SELECTION_LENGTH: usize = 40;

/// 変換した文字列の強調の種類。Carbon の `kTSMHiliteConvertedText` に対応する。
const CONVERTED_STYLE: isize = 4;
/// 変換の対象の文節の強調の種類。Carbon の `kTSMHiliteSelectedConvertedText` に対応する。
const SELECTED_STYLE: isize = 5;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    /// 文字の向きの属性の名前。値は、横書きの時に 1、縦書きの時に 0 である。
    #[link_name = "IMKTextOrientationName"]
    static TEXT_ORIENTATION: &'static NSString;
}

/// 置き換える範囲を指定しないことを表す。未確定の文字列、または挿入位置を対象とする。
pub(super) const ANYWHERE: NSRange = NSRange {
    location: NSNotFound.cast_unsigned(),
    length: 0,
};

/// 未確定の文字列がある行の、画面での位置。
#[derive(Clone, Copy, Debug)]
pub(super) struct Line {
    /// 行の範囲。
    pub(super) rect: NSRect,
    /// 縦書きかどうか。
    pub(super) is_vertical: bool,
}

/// 入力先のアプリ。
#[derive(Clone, Debug)]
pub(super) struct Client(Retained<AnyObject>);

impl Client {
    pub(super) const fn new(object: Retained<AnyObject>) -> Self {
        Self(object)
    }

    pub(super) fn object(&self) -> &AnyObject {
        &self.0
    }

    /// 入力先が例外を投げた場合は `None` を返す。
    fn call<R>(&self, name: &str, body: impl FnOnce(&AnyObject) -> R) -> Option<R> {
        exception::catch(AssertUnwindSafe(|| body(&self.0)))
            .inspect_err(|error| log::warn!("入力先が {name} で例外を投げた: {error:?}"))
            .ok()
    }

    /// `range` を、確定した文字列に置き換える。
    pub(super) fn insert(&self, text: &str, range: NSRange) {
        let text = NSString::from_str(text);
        self.call("insertText", |client| {
            // SAFETY: `IMKTextInput` のメソッドと、引数の型が一致する。
            let () = unsafe { msg_send![client, insertText: &*text, replacementRange: range] };
        });
    }

    /// `range` を、未確定の文字列に置き換える。
    pub(super) fn mark(&self, view: &View, controller: &IMKInputController, range: NSRange) {
        let text = marked_text(view, controller);
        let selection = NSRange::new(view.cursor, 0);
        self.call("setMarkedText", |client| {
            // SAFETY: `IMKTextInput` のメソッドと、引数の型が一致する。
            unsafe {
                let () = msg_send![
                    client,
                    setMarkedText: &*text,
                    selectionRange: selection,
                    replacementRange: range
                ];
            }
        });
    }

    /// 選択範囲を返す。入力先が対応していない場合は `None` を返す。
    fn selection(&self) -> Option<NSRange> {
        // SAFETY: `IMKTextInput` のメソッドと、戻り値の型が一致する。
        self.call("selectedRange", |client| unsafe {
            msg_send![client, selectedRange]
        })
        .filter(|selection: &NSRange| selection.location != ANYWHERE.location)
    }

    /// 範囲の中の文字列を返す。入力先が対応していない場合は `None` を返す。
    fn text_in(&self, range: NSRange) -> Option<String> {
        // SAFETY: `IMKTextInput` のメソッドと、引数と戻り値の型が一致する。
        let text: Option<Retained<NSAttributedString>> = self
            .call("attributedSubstringFromRange", |client| unsafe {
                msg_send![client, attributedSubstringFromRange: range]
            })?;
        Some(to_text(&text?.string()))
    }

    /// 変換し直せる長さの、選択した文字列と範囲を返す。選択がない場合と、入力先が対応していない
    /// 場合は `None` を返す。
    pub(super) fn selected_text(&self) -> Option<(String, NSRange)> {
        let range = self
            .selection()
            .filter(|range| (1..=MAX_SELECTION_LENGTH).contains(&range.length))?;
        let text = self.text_in(range)?;
        // 範囲と異なる部分を返す入力先では、置き換える文字列が分からない。
        (text.encode_utf16().count() == range.length).then_some((text, range))
    }

    /// `range` にある `text` を `view` の表示で置き換えるように依頼した後も、`text` が残っているか
    /// どうかを返す。範囲の置き換えに対応しない入力先は、`view` の表示を別の位置に加える。
    ///
    /// 残っていることを確かめられない場合は `false` を返す。呼び出し元は、残っている場合に未確定の
    /// 文字列を空にする。置き換えに成功した入力先で空にすると、`text` が消えるためである。未確定の
    /// 文字列の範囲を返さない入力先も、置き換えたと判断する。文字列が二重に入る方が、消えるより害が
    /// 少ない。
    pub(super) fn has_kept(&self, range: NSRange, text: &str, view: &View) -> bool {
        let marked = self
            .marked_range()
            .filter(|marked| marked.location != ANYWHERE.location);
        marked.is_some_and(|marked| {
            let is_apart = marked.location >= range.location + range.length
                || marked.location + marked.length <= range.location;
            // 更新を遅れて反映する入力先は、反映するまで、以前の未確定の範囲と選択範囲を返す。
            // 以前の範囲に同じ文字列があることもあるため、挿入位置で反映を確かめる。
            let cursor = NSRange::new(marked.location + view.cursor, 0);
            let contains = |range, text: &str| self.text_in(range).is_some_and(|it| it == text);
            is_apart
                && self.selection() == Some(cursor)
                && contains(marked, &view.text())
                && contains(range, text)
        })
    }

    /// 未確定の文字列の範囲を返す。未確定の文字列がない場合、位置は [`ANYWHERE`] と同じである。
    fn marked_range(&self) -> Option<NSRange> {
        // SAFETY: `IMKTextInput` のメソッドと、戻り値の型が一致する。
        self.call("markedRange", |client| unsafe {
            msg_send![client, markedRange]
        })
    }

    /// 挿入位置の直前に `text` がある場合に、`text` の範囲を返す。文字列を選択している場合は、
    /// 挿入位置がないため `None` を返す。
    pub(super) fn range_before_cursor(&self, text: &str) -> Option<NSRange> {
        let selection = self.selection().filter(|selection| selection.length == 0)?;
        let length = text.encode_utf16().count();
        let range = NSRange::new(selection.location.checked_sub(length)?, length);
        (self.text_in(range)? == text).then_some(range)
    }

    /// 挿入位置の前にある文字列を返す。入力先が対応していない場合は `None` を返す。
    pub(super) fn text_before_cursor(&self) -> Option<String> {
        let selection = self.selection()?;
        let length = selection.location.min(MAX_CONTEXT_LENGTH);
        if length == 0 {
            return Some(String::new());
        }
        let text = self.text_in(NSRange::new(selection.location - length, length))?;
        // 範囲の先頭は、2 つの単位で表す文字の途中を指すことがある。
        Some(
            text.trim_start_matches(char::REPLACEMENT_CHARACTER)
                .to_owned(),
        )
    }

    /// 未確定の文字列の `offset`(UTF-16)の位置にある、行の範囲と、縦書きかどうかを返す。
    /// 入力先が対応していない場合は、空の範囲と横書きを返す。
    fn line_attributes(&self, offset: usize) -> (NSRect, bool) {
        let mut rect = NSRect::ZERO;
        let attributes: Option<Retained<NSDictionary<NSString, AnyObject>>> = self
            .call("attributesForCharacterIndex", |client| {
                // SAFETY: `IMKTextInput` のメソッドと、引数と戻り値の型が一致する。`rect` は、
                // 呼び出しの間、有効である。属性のキーは文字列である。
                unsafe {
                    msg_send![
                        client,
                        attributesForCharacterIndex: offset,
                        lineHeightRectangle: &raw mut rect
                    ]
                }
            })
            .flatten();
        // SAFETY: Carbon が定義する定数である。
        let orientation = unsafe { TEXT_ORIENTATION };
        let is_vertical = attributes.is_some_and(|attributes| {
            attributes
                .objectForKey(orientation)
                .and_then(|value| value.downcast::<NSNumber>().ok())
                .is_some_and(|is_horizontal| !is_horizontal.as_bool())
        });
        (rect, is_vertical)
    }

    /// 縦書きの入力欄かどうかを返す。入力先が向きを報告しない場合は、横書きとして扱う。
    pub(super) fn is_vertical(&self) -> bool {
        self.line_attributes(0).1
    }

    /// 未確定の文字列の `offset`(UTF-16)の位置にある、行の位置を返す。
    pub(super) fn line(&self, offset: usize, main_thread: MainThreadMarker) -> Option<Line> {
        let (rect, is_vertical) = self.line_attributes(offset);
        if is_on_a_screen(rect, is_vertical, main_thread) {
            return Some(Line { rect, is_vertical });
        }
        // `firstRectForCharacterRange:` は、文書の先頭からの位置を受け取る。
        let marked = self.marked_range()?;
        let start = if marked.location == ANYWHERE.location {
            0
        } else {
            marked.location
        };
        let mut actual = NSRange::new(0, 0);
        let rect: NSRect = self.call("firstRectForCharacterRange", |client| {
            // SAFETY: `IMKTextInput` のメソッドと、引数と戻り値の型が一致する。`actual` は、
            // 呼び出しの間、有効である。
            unsafe {
                msg_send![
                    client,
                    firstRectForCharacterRange: NSRange::new(start.saturating_add(offset), 0),
                    actualRange: &raw mut actual
                ]
            }
        })?;
        is_on_a_screen(rect, is_vertical, main_thread).then_some(Line { rect, is_vertical })
    }

    /// 入力先のウィンドウの重なりの順序を返す。
    pub(super) fn window_level(&self) -> isize {
        // SAFETY: `IMKTextInput` のメソッドと、戻り値の型が一致する。
        let level: Option<i32> = self.call("windowLevel", |client| unsafe {
            msg_send![client, windowLevel]
        });
        level.map_or(0, |level| level as isize)
    }

    /// 入力モードを切り替える。
    pub(super) fn select_mode(&self, identifier: &str) {
        let identifier = NSString::from_str(identifier);
        self.call("selectInputMode", |client| {
            // SAFETY: `IMKTextInput` のメソッドと、引数の型が一致する。
            let () = unsafe { msg_send![client, selectInputMode: &*identifier] };
        });
    }

    /// 入力に使うキー配列を指定する。ローマ字の入力に、かな配列などを使わないようにする。
    ///
    /// 配列はアプリごとの状態であるため、入力先を通して指定する。入力メソッドのプロセスで
    /// `TISSetInputMethodKeyboardLayoutOverride` を呼び出しても、入力先の配列は変わらない。
    pub(super) fn use_layout(&self, identifier: &str) {
        let identifier = NSString::from_str(identifier);
        self.call("overrideKeyboardWithKeyboardNamed", |client| {
            // SAFETY: `IMKTextInput` のメソッドと、引数の型が一致する。
            let () = unsafe { msg_send![client, overrideKeyboardWithKeyboardNamed: &*identifier] };
        });
    }
}

/// 文字列を変換する。UTF-16 として不正な部分を、置換文字に変える。
///
/// `NSString` の `to_string` は、不正な文字列を扱えない。
pub(super) fn to_text(string: &NSString) -> String {
    let units: Vec<u16> = (0..string.length())
        .map(|index| string.characterAtIndex(index))
        .collect();
    String::from_utf16_lossy(&units)
}

/// 行の太さのない範囲と、画面の外の範囲を除く。対応していないアプリは、原点などを返す。
///
/// 縦書きの行の太さは幅である。文字のない範囲では、高さが 0 になる。
fn is_on_a_screen(rect: NSRect, is_vertical: bool, main_thread: MainThreadMarker) -> bool {
    let thickness = if is_vertical {
        rect.size.width
    } else {
        rect.size.height
    };
    thickness > 0.
        && NSScreen::screens(main_thread)
            .iter()
            .any(|screen| contains(screen.frame(), rect.origin))
}

fn contains(area: NSRect, point: NSPoint) -> bool {
    let NSRect { origin, size } = area;
    let NSSize { width, height } = size;
    (origin.x..=origin.x + width).contains(&point.x)
        && (origin.y..=origin.y + height).contains(&point.y)
}

/// 文節ごとに下線を付けた文字列を作る。
fn marked_text(view: &View, controller: &IMKInputController) -> Retained<NSAttributedString> {
    let text = NSMutableAttributedString::from_nsstring(&NSString::from_str(&view.text()));
    let mut start = 0;
    for (index, clause) in view.clauses.iter().enumerate() {
        let length = clause.text.encode_utf16().count();
        let range = NSRange::new(start, length);
        start += length;
        let style = if clause.is_focused {
            SELECTED_STYLE
        } else {
            CONVERTED_STYLE
        };
        // SAFETY: 範囲は文字列の中にある。`markForStyle:atRange:` が返す辞書のキーは、属性の
        // 名前を表す `NSString` である。`NSMarkedClauseSegment` の値は、AppKit が求める
        // `NSNumber` である。
        unsafe {
            if let Some(attributes) = controller.markForStyle_atRange(style, range) {
                let attributes: Retained<NSDictionary<NSString, AnyObject>> =
                    Retained::cast_unchecked(attributes);
                text.addAttributes_range(&attributes, range);
            }
            // 文節の区切りを、下線の切れ目として表示する。
            text.addAttribute_value_range(
                ns_string!("NSMarkedClauseSegment"),
                &NSNumber::new_usize(index),
                range,
            );
        }
    }
    Retained::into_super(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_points_in_an_area() {
        let area = NSRect::new(NSPoint::new(-100., 50.), NSSize::new(200., 100.));
        assert!(contains(area, NSPoint::new(0., 100.)));
        assert!(contains(area, NSPoint::new(-100., 150.)));
        assert!(!contains(area, NSPoint::new(0., 0.)));
    }
}
