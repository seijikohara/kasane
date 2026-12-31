//! 配色。
//!
//! 主な色は「藍の匂い」から選んだ。匂いは、同じ色の濃淡を重ねる、襲(かさね)の色目の
//! 1 つである。
//!
//! 候補ウィンドウと自作の部品は [`Theme`] を直接使う。設定画面の GPUI Kit の部品には、[`apply`] が
//! [`Theme`] の色を渡す。`theme.json` は、[`Theme`] にない値だけを持つ。
#![allow(
    clippy::unreadable_literal,
    reason = "色は、赤・緑・青を 2 桁ずつ並べて書く"
)]

use std::{borrow::Cow, rc::Rc};

use gpui_kit::{
    App, Context, FontFeatures, Global, Hsla, Rems, Rgba, SharedString, Subscription, Window,
    WindowAppearance,
    component::{self, ThemeConfig, ThemeConfigColors, ThemeMode, ThemeSet},
    rems, rgb,
};
use objc2_app_kit::{NSColor, NSColorSpace};
use objc2_foundation::{NSUserDefaults, ns_string};

use crate::accessibility;

/// 分類の見出しの文字の大きさ。
pub const TITLE: Rems = rems(0.9375);
/// 本文と部品の文字の大きさ。
pub const BODY: Rems = rems(0.8125);
/// 補足の文字の大きさ。
pub const CAPTION: Rems = rems(0.71875);

/// GPUI Kit の部品の配色のうち、[`Theme`] にない値。
const COMPONENT_THEMES: &str = include_str!("../assets/theme.json");
/// 選択した文字の背景の濃さ。
const SELECTION_OPACITY: f32 = 0.3;
/// ポインタの下と、押している間の主なボタンの、相対輝度の変化の割合。
const HOVER_CHANGE: f32 = 0.15;
const ACTIVE_CHANGE: f32 = 0.3;

/// WCAG 2 が、小さい文字に求めるコントラスト比。
const MIN_TEXT_CONTRAST: f32 = 4.5;

/// 利用者が選んだ強調の色の、相対輝度の上限。明るい文字を重ねる配色で使う。
const MAX_LUMINANCE_UNDER_LIGHT_TEXT: f32 = 0.18;
/// 利用者が選んだ強調の色の、相対輝度の上限。濃い文字と、白いつまみを重ねる配色で使う。
const MAX_LUMINANCE_UNDER_LIGHT_KNOB: f32 = 0.29;
/// 相対輝度に合う明るさを探す回数。1 回ごとに、範囲を半分にする。
const LIGHTNESS_STEPS: usize = 20;

/// 1 つの外観の配色。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    /// ウィンドウの背景。
    pub background: Hsla,
    /// 設定画面の、項目をまとめる面の背景。
    pub surface: Hsla,
    /// 設定画面の、分類の一覧の背景。
    pub sidebar: Hsla,
    /// 候補ウィンドウの背景。
    pub floating: Hsla,
    /// ボタンと選択肢の背景。
    pub control: Hsla,
    /// 入力欄の背景。ボタンと見分けるため、面より沈んだ色か、面と同じ色にする。
    pub field: Hsla,
    /// ポインタの下の項目の背景。
    pub hover: Hsla,
    /// 境界線。
    pub border: Hsla,
    /// 入力欄の枠。
    pub control_border: Hsla,
    /// ボタンと選択肢の輪郭。「コントラストを上げる」がオンの場合だけ、色を付ける。
    pub outline: Hsla,
    /// 分類の一覧で、選択した項目の背景。
    pub selection: Hsla,
    /// 本文。
    pub text: Hsla,
    /// 補足の文字。
    pub text_muted: Hsla,
    /// 選択した項目、オンのスイッチ、画面の主な操作の背景。
    pub accent: Hsla,
    /// 選択した項目の文字。
    pub on_accent: Hsla,
    /// 選択した項目の、補足の文字。
    pub on_accent_muted: Hsla,
    /// オフのスイッチの背景。
    pub switch_off: Hsla,
    /// スイッチのつまみ。
    pub knob: Hsla,
    /// キーボードの操作の対象を囲む線。
    pub focus_ring: Option<Hsla>,
    /// 削除などの、取り消せない操作。
    pub critical: Hsla,
}

impl Global for Theme {}

impl Theme {
    /// 現在の macOS の設定に合う配色を返す。
    #[must_use]
    pub fn for_system(appearance: WindowAppearance) -> Self {
        let mut theme = match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::dark(),
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self::light(),
        };
        if let Some(color) = chosen_accent() {
            theme = theme.with_accent(color);
        }
        if accessibility::increases_contrast() {
            theme = theme.with_increased_contrast();
        }
        theme
    }

    /// 強調の色を、`color` と同じ色相の色に替える。
    ///
    /// 明るさは配色に合わせる。利用者が選んだ色のままでは、文字と面を見分けるコントラスト比を
    /// 保てないためである。
    #[must_use]
    pub fn with_accent(self, color: Hsla) -> Self {
        let max = if luminance(self.on_accent) > luminance(self.accent) {
            MAX_LUMINANCE_UNDER_LIGHT_TEXT
        } else {
            MAX_LUMINANCE_UNDER_LIGHT_KNOB
        };
        // 強調の色を続けて替えると、計算の誤差で、現在の相対輝度が上限をわずかに超える。
        let min = luminance(self.accent).min(max);
        let target = luminance(color).clamp(min, max);
        let accent = with_luminance(color, target);
        let on_accent_muted = if contrast(self.on_accent_muted, accent) < MIN_TEXT_CONTRAST {
            self.on_accent
        } else {
            self.on_accent_muted
        };
        Self {
            accent,
            on_accent_muted,
            focus_ring: self
                .focus_ring
                .map(|ring| with_luminance(color, luminance(ring))),
            ..self
        }
    }

    /// 手前にないウィンドウの配色を返す。macOS の標準の部品と同じく、強調の色を灰色に替える。
    #[must_use]
    pub fn inactive(self) -> Self {
        let gray = self.switch_off;
        Self {
            focus_ring: None,
            ..self.with_accent(gray)
        }
    }

    /// 面と部品の境界と、補足の文字を見分けやすくする。
    #[must_use]
    pub const fn with_increased_contrast(self) -> Self {
        Self {
            border: self.control_border,
            outline: self.control_border,
            control_border: self.text,
            text_muted: self.text,
            on_accent_muted: self.on_accent,
            ..self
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
            field: color(0x1B2126),
            hover: color(0x2F3942),
            border: color(0x3A4650),
            control_border: color(0x728290),
            outline: gpui_kit::transparent_black(),
            selection: color(0x34404A),
            text: color(0xE9EEF2),
            text_muted: color(0xA3B0BB),
            // 暗い面との差を確保するため、明るい色に濃い文字を重ねる。
            accent: color(0x4096C0),
            on_accent: color(0x0E1317),
            on_accent_muted: color(0x1A2126),
            switch_off: color(0x728290),
            knob: color(0xFFFFFF),
            focus_ring: Some(color(0xA9DCF2)),
            critical: color(0xF8958D),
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
            field: color(0xFFFFFF),
            hover: color(0xEDF2F5),
            border: color(0xD5DDE3),
            control_border: color(0x7E8C97),
            outline: gpui_kit::transparent_black(),
            selection: color(0xCBD7DF),
            text: color(0x18222A),
            text_muted: color(0x55646F),
            accent: color(0x165E83),
            on_accent: color(0xFFFFFF),
            on_accent_muted: color(0xCFE3ED),
            switch_off: color(0x84929D),
            knob: color(0xFFFFFF),
            focus_ring: Some(color(0x2F86B0)),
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

/// ウィンドウが手前にあるかどうかに合う配色を返す。
#[must_use]
pub fn for_window<'a>(window: &Window, cx: &'a App) -> Cow<'a, Theme> {
    let theme = cx.theme();
    if window.is_window_active() {
        Cow::Borrowed(theme)
    } else {
        Cow::Owned(theme.clone().inactive())
    }
}

/// 配色を、macOS の外観に追従させる。macOS は変更をウィンドウごとに通知するため、各
/// ウィンドウの最上位のビューが呼び出す。
pub fn follow_appearance<T: 'static>(window: &mut Window, cx: &mut Context<T>) -> Subscription {
    cx.observe_window_appearance(window, |_, window, cx| {
        refresh(window.appearance(), cx);
    })
}

/// 現在の macOS の設定を、配色と動きに反映する。GPUI は、アクセントカラー、「コントラストを
/// 上げる」、「視差効果を減らす」の変更を通知しない。
pub fn refresh(appearance: WindowAppearance, cx: &mut App) {
    cx.set_reduce_motion(accessibility::reduces_motion());
    let theme = Theme::for_system(appearance);
    if *cx.theme() != theme {
        cx.set_global(theme);
        cx.refresh_windows();
    }
}

/// GPUI Kit の部品の、明るい外観と暗い外観の配色。
struct ComponentThemes {
    light: ThemeConfig,
    dark: ThemeConfig,
}

impl Global for ComponentThemes {}

/// 設定画面の配色を登録する。`gpui_kit::init` の後に、1 回だけ呼び出す。
pub fn init(theme: Theme, cx: &mut App) {
    let (light, dark) = load();
    cx.set_global(ComponentThemes { light, dark });
    install(&theme, cx);
    cx.set_global(theme);
}

/// 現在の配色を、GPUI Kit の部品に反映する。手前にないウィンドウでは、強調の色を灰色に替える。
pub fn apply(window: &Window, cx: &mut App) {
    let theme = for_window(window, cx).into_owned();
    install(&theme, cx);
}

fn install(theme: &Theme, cx: &mut App) {
    let themes = cx.global::<ComponentThemes>();
    let base = if luminance(theme.background) < luminance(theme.text) {
        &themes.dark
    } else {
        &themes.light
    };
    let mut config = base.clone();
    set_colors(&mut config.colors, theme);
    let config = Rc::new(config);
    component::Theme::update(cx, |theme| theme.apply_config(&config));
}

fn load() -> (ThemeConfig, ThemeConfig) {
    let set: ThemeSet =
        serde_json::from_str(COMPONENT_THEMES).expect("実行ファイルに含む配色は正しい");
    let find = |mode| {
        set.themes
            .iter()
            .find(|theme| theme.mode == mode)
            .expect("ファイルは、両方の外観の配色を含む")
            .clone()
    };
    (find(ThemeMode::Light), find(ThemeMode::Dark))
}

/// [`Theme`] の色を、GPUI Kit の部品の色に割り当てる。
fn set_colors(colors: &mut ThemeConfigColors, theme: &Theme) {
    // 重ねる文字との差が、小さくならない方向に変える。
    let accent = luminance(theme.accent);
    let direction = if accent < luminance(theme.on_accent) {
        -1.
    } else {
        1.
    };
    let changed = |ratio: f32| {
        hex(with_luminance(
            theme.accent,
            accent * ratio.mul_add(direction, 1.),
        ))
    };
    let ring = theme.focus_ring.unwrap_or(theme.control_border);
    colors.accent = hex(theme.hover);
    colors.accent_foreground = hex(theme.text);
    colors.background = hex(theme.background);
    colors.border = hex(theme.border);
    colors.caret = hex(theme.focus_ring.unwrap_or(theme.text));
    colors.danger = hex(theme.critical);
    colors.foreground = hex(theme.text);
    colors.group_box = hex(theme.surface);
    colors.group_box_foreground = hex(theme.text);
    colors.input = hex(theme.control_border);
    colors.link = hex(theme.accent);
    colors.muted = hex(theme.hover);
    colors.muted_foreground = hex(theme.text_muted);
    colors.popover = hex(theme.floating);
    colors.popover_foreground = hex(theme.text);
    colors.primary = hex(theme.accent);
    colors.primary_active = changed(ACTIVE_CHANGE);
    colors.primary_foreground = hex(theme.on_accent);
    colors.primary_hover = changed(HOVER_CHANGE);
    colors.ring = hex(ring);
    colors.secondary = hex(theme.control);
    colors.secondary_foreground = hex(theme.text);
    colors.selection = hex(ring.opacity(SELECTION_OPACITY));
    colors.sidebar = hex(theme.sidebar);
    colors.sidebar_accent = hex(theme.selection);
    colors.sidebar_accent_foreground = hex(theme.text);
    colors.sidebar_border = hex(theme.border);
    colors.sidebar_foreground = hex(theme.text);
    colors.switch = hex(theme.switch_off);
    colors.switch_thumb = hex(theme.knob);
}

/// 色を、配色のファイルの形式で表す。
#[expect(
    clippy::unnecessary_wraps,
    reason = "配色のファイルの項目は、省略できる型である"
)]
fn hex(color: Hsla) -> Option<SharedString> {
    let Rgba { r, g, b, a } = Rgba::from(color);
    let [r, g, b, a] = [r, g, b, a].map(|part| (part * 255.).round() as u8);
    Some(format!("#{r:02X}{g:02X}{b:02X}{a:02X}").into())
}

/// 数字の幅を揃える。候補を移動した時に、番号と件数の位置が変わらない。
#[must_use]
pub fn tabular_digits() -> FontFeatures {
    FontFeatures(std::sync::Arc::new(vec![("tnum".to_owned(), 1)]))
}

fn color(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// 利用者が選んだアクセントカラーを返す。macOS の既定の「マルチカラー」では `None` を返す。
/// 「マルチカラー」は、アプリの色を使う設定であるためである。
fn chosen_accent() -> Option<Hsla> {
    NSUserDefaults::standardUserDefaults().objectForKey(ns_string!("AppleAccentColor"))?;
    let color =
        NSColor::controlAccentColor().colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
    let [r, g, b] = [
        color.redComponent(),
        color.greenComponent(),
        color.blueComponent(),
    ]
    .map(|channel| {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "色の成分は 0 から 1 であり、画面の色の段階より細かい差を使わない"
        )]
        let channel = channel as f32;
        channel
    });
    Some(Rgba { r, g, b, a: 1. }.into())
}

/// 色相と彩度を変えずに、相対輝度が `target` になる色を返す。
fn with_luminance(color: Hsla, target: f32) -> Hsla {
    let with_lightness = |l| Hsla { l, a: 1., ..color };
    let (mut low, mut high) = (0., 1.);
    for _ in 0..LIGHTNESS_STEPS {
        let middle = f32::midpoint(low, high);
        if luminance(with_lightness(middle)) < target {
            low = middle;
        } else {
            high = middle;
        }
    }
    with_lightness(f32::midpoint(low, high))
}

/// WCAG 2 が定める相対輝度を返す。
fn luminance(color: Hsla) -> f32 {
    let Rgba { r, g, b, .. } = color.into();
    let [r, g, b] = [r, g, b].map(|channel| {
        if channel <= 0.040_45 {
            channel / 12.92
        } else {
            ((channel + 0.055) / 1.055).powf(2.4)
        }
    });
    [(0.2126, r), (0.7152, g), (0.0722, b)]
        .map(|(weight, channel): (f32, f32)| weight * channel)
        .iter()
        .sum()
}

/// WCAG 2 が定めるコントラスト比を返す。
fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;

    /// WCAG 2 が、操作する部品に求めるコントラスト比。
    const MIN_CONTROL_CONTRAST: f32 = 3.;
    /// GPUI Kit は、色の成分を 256 段階で受け取る。丸めによるコントラスト比の差の上限。
    const ROUNDING: f32 = 0.05;

    /// 既定の配色と、さまざまなアクセントカラーを選んだ時の配色を返す。
    fn themes() -> Vec<Theme> {
        let accents: Vec<Hsla> = (0_u8..12)
            .flat_map(|hue| {
                [(0., 0.5), (0.5, 0.2), (1., 0.5), (1., 0.8)]
                    .map(|(s, l)| gpui_kit::hsla(f32::from(hue) / 12., s, l, 1.))
            })
            .collect();
        [Theme::dark(), Theme::light()]
            .into_iter()
            .flat_map(|theme| {
                let chosen = accents
                    .iter()
                    .map(|&accent| theme.clone().with_accent(accent))
                    .collect::<Vec<_>>();
                std::iter::once(theme).chain(chosen)
            })
            .flat_map(|theme| [theme.clone(), theme.with_increased_contrast()])
            .flat_map(|theme| [theme.clone(), theme.inactive()])
            .collect()
    }

    #[test]
    fn keeps_the_hue_of_the_chosen_accent() {
        let blue = color(0x007AFF);
        for theme in [Theme::dark(), Theme::light()] {
            let theme = theme.with_accent(blue);
            for color in [theme.accent, theme.focus_ring.unwrap()] {
                assert!((color.h - blue.h).abs() < 0.01, "{color}");
            }
        }
    }

    #[test]
    fn texts_are_readable() {
        for theme in themes() {
            for (text, background) in [
                (theme.text, theme.floating),
                (theme.text_muted, theme.floating),
                (theme.text_muted, theme.hover),
                (theme.text_muted, theme.background),
                (theme.text_muted, theme.surface),
                (theme.text_muted, theme.sidebar),
                (theme.text, theme.control),
                (theme.text, theme.field),
                (theme.text_muted, theme.field),
                (theme.text, theme.selection),
                (theme.on_accent, theme.accent),
                (theme.on_accent_muted, theme.accent),
                (theme.critical, theme.surface),
                (theme.critical, theme.background),
                (theme.critical, theme.control),
            ] {
                assert_contrast(text, background, MIN_TEXT_CONTRAST);
            }
        }
    }

    #[test]
    fn controls_are_distinguishable() {
        for theme in themes() {
            for (part, background) in [
                // つまみの位置が、オンとオフを表す。
                (theme.knob, theme.accent),
                (theme.knob, theme.switch_off),
                (theme.switch_off, theme.surface),
                // 選択した項目。候補の一覧、選択肢、設定画面の一覧にある。
                (theme.accent, theme.floating),
                (theme.accent, theme.control),
                (theme.accent, theme.surface),
                (theme.accent, theme.sidebar),
                (theme.control_border, theme.field),
                (theme.control_border, theme.surface),
                (theme.control_border, theme.background),
            ] {
                assert_contrast(part, background, MIN_CONTROL_CONTRAST);
            }
            if let Some(ring) = theme.focus_ring {
                for background in [theme.background, theme.surface, theme.sidebar] {
                    assert_contrast(ring, background, MIN_CONTROL_CONTRAST);
                }
            }
        }
    }

    #[gpui_kit::test]
    fn components_are_readable(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            init(Theme::light(), cx);
            for theme in themes() {
                install(&theme, cx);
                let kit = component::Theme::global(cx);
                assert_eq!(kit.is_dark(), theme.on_accent == Theme::dark().on_accent);
                for (text, background) in [
                    (kit.foreground, kit.background),
                    (kit.muted_foreground, kit.background),
                    (kit.muted_foreground, kit.group_box),
                    (kit.muted_foreground, kit.popover),
                    (kit.accent_foreground, kit.accent),
                    (kit.secondary_foreground, kit.secondary_active),
                    (kit.sidebar_accent_foreground, kit.sidebar_accent),
                    (kit.sidebar_foreground, kit.sidebar),
                    (kit.primary_foreground, kit.primary),
                    (kit.primary_foreground, kit.primary_hover),
                    (kit.primary_foreground, kit.primary_active),
                    (kit.danger, kit.group_box),
                    (kit.danger, kit.background),
                    (kit.danger_foreground, kit.danger),
                    (kit.danger_foreground, kit.danger_hover),
                    (kit.danger_foreground, kit.danger_active),
                ] {
                    assert_contrast(text, background, MIN_TEXT_CONTRAST - ROUNDING);
                }
                for (part, background) in [
                    (kit.input, kit.background),
                    (kit.input, kit.group_box),
                    (kit.ring, kit.background),
                    (kit.ring, kit.group_box),
                    (kit.primary, kit.group_box),
                    (kit.switch, kit.group_box),
                    (kit.switch_thumb, kit.switch),
                    (kit.switch_thumb, kit.primary),
                ] {
                    assert_contrast(part, background, MIN_CONTROL_CONTRAST - ROUNDING);
                }
            }
        });
    }

    fn assert_contrast(front: Hsla, background: Hsla, min: f32) {
        let contrast = contrast(front, background);
        assert!(contrast >= min, "{background} の上の {front}: {contrast}");
    }
}
