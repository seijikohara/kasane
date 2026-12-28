//! 配色。
//!
//! 主な色は「藍の匂い」から選んだ。匂いは、同じ色の濃淡を重ねる、襲(かさね)の色目の
//! 1 つである。
#![allow(
    clippy::unreadable_literal,
    reason = "色は、赤・緑・青を 2 桁ずつ並べて書く"
)]

use gpui::{App, Context, FontFeatures, Global, Hsla, Subscription, Window, WindowAppearance, rgb};

/// 1 つの外観の配色。
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    /// ウィンドウの背景。
    pub background: Hsla,
    /// 設定画面の、項目をまとめる面の背景。
    pub surface: Hsla,
    /// 設定画面の、分類の一覧の背景。
    pub sidebar: Hsla,
    /// 候補ウィンドウの背景。
    pub floating: Hsla,
    /// ボタンと入力欄の背景。
    pub control: Hsla,
    /// ポインタの下の項目の背景。
    pub hover: Hsla,
    /// 境界線。
    pub border: Hsla,
    /// 本文。
    pub text: Hsla,
    /// 補足の文字。
    pub text_muted: Hsla,
    /// 選択した項目の背景。
    pub accent: Hsla,
    /// 選択した項目の文字。
    pub on_accent: Hsla,
    /// 選択した項目の、補足の文字。
    pub on_accent_muted: Hsla,
    /// オフのスイッチの背景。
    pub switch_off: Hsla,
    /// キーボードの操作の対象を囲む線。
    pub focus_ring: Hsla,
    /// 削除などの、取り消せない操作。
    pub critical: Hsla,
}

impl Global for Theme {}

impl Theme {
    /// macOS の外観に合う配色を返す。
    #[must_use]
    pub fn for_appearance(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::dark(),
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self::light(),
        }
    }

    /// 暗い外観の配色を返す。
    #[must_use]
    pub fn dark() -> Self {
        Self {
            background: color(0x1B2126),
            surface: color(0x232B31),
            sidebar: color(0x161B1F),
            floating: color(0x252D34),
            control: color(0x34404A),
            hover: color(0x2F3942),
            border: color(0x3A4650),
            text: color(0xE9EEF2),
            text_muted: color(0xA3B0BB),
            accent: color(0x276E93),
            on_accent: color(0xFFFFFF),
            on_accent_muted: color(0xE2F0F7),
            switch_off: color(0x5A6975),
            focus_ring: color(0x6FB9DC),
            critical: color(0xF5877F),
        }
    }

    /// 明るい外観の配色を返す。
    #[must_use]
    pub fn light() -> Self {
        Self {
            background: color(0xF6F8F9),
            surface: color(0xFFFFFF),
            sidebar: color(0xECF0F2),
            floating: color(0xFFFFFF),
            control: color(0xE4EAEE),
            hover: color(0xEDF2F5),
            border: color(0xD5DDE3),
            text: color(0x18222A),
            text_muted: color(0x55646F),
            accent: color(0x165E83),
            on_accent: color(0xFFFFFF),
            on_accent_muted: color(0xCFE3ED),
            switch_off: color(0x9FACB6),
            focus_ring: color(0x2F86B0),
            critical: color(0xB3352C),
        }
    }
}

/// 現在の配色の取得。
pub trait ActiveTheme {
    /// 現在の配色を返す。
    fn theme(&self) -> &Theme;
}

impl ActiveTheme for App {
    fn theme(&self) -> &Theme {
        self.global::<Theme>()
    }
}

/// 配色を、macOS の外観に追従させる。macOS は変更をウィンドウごとに通知するため、各
/// ウィンドウの最上位のビューが呼び出す。
pub fn follow_appearance<T: 'static>(window: &mut Window, cx: &mut Context<T>) -> Subscription {
    cx.observe_window_appearance(window, |_, window, cx| {
        let theme = Theme::for_appearance(window.appearance());
        if *cx.theme() != theme {
            cx.set_global(theme);
            cx.refresh_windows();
        }
    })
}

/// 数字の幅を揃える。候補を移動した時に、番号と件数の位置が変わらない。
#[must_use]
pub fn tabular_digits() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("tnum".to_owned(), 1)]))
}

fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}

#[cfg(test)]
mod tests {
    use gpui::Rgba;

    use super::*;

    /// WCAG 2 が、小さい文字に求めるコントラスト比。
    const MIN_TEXT_CONTRAST: f32 = 4.5;

    fn luminance(color: Hsla) -> f32 {
        let Rgba { r, g, b, .. } = color.into();
        let [r, g, b] = [r, g, b].map(|channel| {
            if channel <= 0.040_45 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }

    fn contrast(a: Hsla, b: Hsla) -> f32 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn texts_are_readable() {
        for theme in [Theme::dark(), Theme::light()] {
            for (text, background) in [
                (theme.text, theme.floating),
                (theme.text_muted, theme.floating),
                (theme.text_muted, theme.hover),
                (theme.text_muted, theme.background),
                (theme.text_muted, theme.surface),
                (theme.text_muted, theme.sidebar),
                (theme.text, theme.control),
                (theme.on_accent, theme.accent),
                (theme.on_accent_muted, theme.accent),
                (theme.critical, theme.surface),
            ] {
                let contrast = contrast(text, background);
                assert!(
                    contrast >= MIN_TEXT_CONTRAST,
                    "{background} の上の {text}: {contrast}"
                );
            }
        }
    }
}
