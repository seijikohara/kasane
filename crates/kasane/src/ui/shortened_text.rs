//! 幅に収まらない文字列を省略する要素。
//!
//! GPUI の `truncate` は、1 文字ずつ測った幅の合計から、省略する位置を決める。macOS 27 では、
//! 句読点を含む文字列の合計が、組んだ後の幅より小さくなり、「…」が範囲の外に切れる。この要素は、
//! 組んだ後の幅から位置を決める。
//!
//! GPUI Kit の部品も GPUI の `truncate` を使い、省略したかどうかを返さないため、自作の要素を使う。

use std::{cell::Cell, rc::Rc};

use gpui_kit::{
    Canvas, Pixels, ShapedLine, Styled as _, TextAlign, TextRun, Window, canvas, point, px,
};
use unicode_segmentation::UnicodeSegmentation as _;

const ELLIPSIS: &str = "…";
/// 文字列の幅に合わせて決めた範囲との差の上限。GPUI は、要素の範囲を画面の画素に合わせて丸める。
const ROUNDING: Pixels = px(1.);

/// `text` と `tail` を続けて 1 行で描く要素を作る。収まらない場合は `text` の末尾を省略し、`tail` は
/// 常に描く。親の要素の全体を使い、上下の中央に描く。描く時に、省略したかどうかを `is_shortened` に
/// 書く。
pub fn shortened_text(text: &str, tail: &str, is_shortened: Rc<Cell<bool>>) -> Canvas<ShapedLine> {
    let (text, tail) = (in_one_line(text), in_one_line(tail));
    canvas(
        move |bounds, window, _| {
            let (line, is_short) = shorten(&text, &tail, bounds.size.width, window);
            is_shortened.set(is_short);
            line
        },
        |bounds, line, window, cx| {
            let line_height = window.line_height();
            let top = bounds.top() + (bounds.size.height - line_height) / 2.;
            let origin = point(bounds.left(), top);
            if let Err(error) = line.paint(origin, line_height, TextAlign::Left, None, window, cx) {
                log::error!("文字列を描画できない: {error:#}");
            }
        },
    )
    .size_full()
}

/// 改行を空白に替える。候補は、改行を含むことがある。
fn in_one_line(text: &str) -> String {
    text.replace('\n', " ")
}

/// 現在の書体で、文字列を 1 行に組む。改行は空白に替える。
#[must_use]
pub fn shape(text: &str, font_size: Pixels, window: &Window) -> ShapedLine {
    let style = window.text_style();
    let run = TextRun {
        len: text.len(),
        font: style.font(),
        color: style.color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(in_one_line(text).into(), font_size, &[run], None)
}

/// `max_width` に収まる行を組む。収まらない場合は、`text` の末尾を「…」に替え、`true` を返す。
fn shorten(text: &str, tail: &str, max_width: Pixels, window: &Window) -> (ShapedLine, bool) {
    let font_size = window.text_style().font_size.to_pixels(window.rem_size());
    let line = shape(&format!("{text}{tail}"), font_size, window);
    if line.width() <= max_width + ROUNDING {
        return (line, false);
    }
    let shape_until = |end: usize| {
        let line = format!("{}{ELLIPSIS}{tail}", &text[..end]);
        shape(&line, font_size, window)
    };
    let ends: Vec<usize> = text.grapheme_indices(true).map(|(end, _)| end).collect();
    let count = ends.partition_point(|&end| shape_until(end).width() <= max_width);
    let end = count.checked_sub(1).map_or(0, |index| ends[index]);
    (shape_until(end), true)
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Empty, TestAppContext};

    use super::*;

    #[gpui_kit::test]
    fn keeps_the_ellipsis_within_the_width(cx: &mut TestAppContext) {
        let (_, cx) = cx.add_window_view(|_, _| Empty);
        cx.update(|window, _| {
            let text = "いつもお世話になっております。先日の、お打ち合わせ";
            for tail in ["", "」を削除した。"] {
                let (full, is_shortened) = shorten(text, tail, Pixels::MAX, window);
                assert_eq!(full.text, format!("{text}{tail}"));
                assert!(!is_shortened);
                let (rounded, is_shortened) = shorten(text, tail, full.width() - px(0.9), window);
                assert_eq!(rounded.text, full.text);
                assert!(!is_shortened);
                let minimum = shorten(text, tail, px(0.), window).0.width();
                for width in [minimum, minimum + px(60.), full.width() - px(2.)] {
                    let (line, is_shortened) = shorten(text, tail, width, window);
                    let kept = line.text.strip_suffix(tail).unwrap();
                    let kept = kept.strip_suffix(ELLIPSIS).unwrap();
                    assert!(is_shortened);
                    assert!(text.starts_with(kept), "{kept}");
                    assert!(line.width() <= width, "{} > {width}", line.width());
                }
            }
            // 「…」も収まらない場合は、「…」だけを描く。
            assert_eq!(shorten(text, "", px(0.), window).0.text, ELLIPSIS);
            assert_eq!(shorten("1\n2", "", Pixels::MAX, window).0.text, "1 2");
        });
    }
}
