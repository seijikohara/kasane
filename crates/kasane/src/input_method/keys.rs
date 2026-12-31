//! macOS のキー入力から、エンジンのキー入力への変換。

use kasane_engine::session::{Key, KeyEvent};
use objc2_app_kit::{NSEvent, NSEventModifierFlags};

use super::client::to_text;

/// 英数キー。
const EISU: u16 = 0x66;
/// かなキー。
const KANA: u16 = 0x68;

/// JIS キーボードの「¥」のキー。
const JIS_YEN: u16 = 0x5D;
/// JIS キーボードの「_」のキー。
const JIS_UNDERSCORE: u16 = 0x5E;
/// JIS キーボードにない、US キーボードの「1」の左のキー。
const GRAVE: u16 = 0x32;

/// キー入力の意味。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Input {
    /// 日本語入力への切り替え
    Kana,
    /// 英数入力への切り替え
    Eisu,
    /// 入力または編集
    Key(KeyEvent),
    /// 入力メソッドが扱わないキー
    Other,
}

impl Input {
    /// 文字を入力するキーかどうかを返す。空白のキーは、変換にも使うため含めない。
    pub(super) const fn types_a_character(self) -> bool {
        matches!(
            self,
            Self::Key(KeyEvent {
                key: Key::Character(_),
                control: false,
                command: false,
                ..
            })
        )
    }
}

/// キー入力の内容。
#[derive(Clone, Copy, Debug)]
struct RawKey<'a> {
    code: u16,
    /// 修飾キーを反映した文字。
    characters: &'a str,
    /// Shift キーだけを反映した文字。
    unmodified: &'a str,
    flags: NSEventModifierFlags,
}

/// キー入力の意味を調べる。
pub(super) fn interpret(event: &NSEvent) -> Input {
    let text = |text: Option<objc2::rc::Retained<objc2_foundation::NSString>>| {
        text.map_or_else(String::new, |text| to_text(&text))
    };
    translate(RawKey {
        code: event.keyCode(),
        characters: &text(event.characters()),
        unmodified: &text(event.charactersIgnoringModifiers()),
        flags: event.modifierFlags(),
    })
}

fn translate(raw: RawKey<'_>) -> Input {
    match raw.code {
        EISU => return Input::Eisu,
        KANA => return Input::Kana,
        _ => {}
    }
    let control = raw.flags.contains(NSEventModifierFlags::Control);
    let Some(key) = special_key(raw.code).or_else(|| {
        // Control キーは、文字を制御文字に変える。
        let text = if control {
            raw.unmodified
        } else {
            raw.characters
        };
        character(text).map(Key::Character)
    }) else {
        return Input::Other;
    };
    let shift = raw.flags.contains(NSEventModifierFlags::Shift);
    Input::Key(KeyEvent {
        key,
        kana: kana(raw.code, shift),
        shift,
        control,
        command: raw
            .flags
            .intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Option),
    })
}

/// 文字を入力しないキーを返す。
const fn special_key(code: u16) -> Option<Key> {
    Some(match code {
        0x24 | 0x4C => Key::Enter,
        0x30 => Key::Tab,
        0x31 => Key::Space,
        0x33 => Key::Backspace,
        0x35 => Key::Escape,
        0x61 => Key::Function(6),
        0x62 => Key::Function(7),
        0x64 => Key::Function(8),
        0x65 => Key::Function(9),
        0x6D => Key::Function(10),
        0x73 => Key::Home,
        0x74 => Key::PageUp,
        0x75 => Key::Delete,
        0x77 => Key::End,
        0x79 => Key::PageDown,
        0x7B => Key::Left,
        0x7C => Key::Right,
        0x7D => Key::Down,
        0x7E => Key::Up,
        _ => return None,
    })
}

/// JIS 配列が、キーの位置に割り当てるかなを返す。記号は [`KeyEvent::kana`] に従う。
///
/// 選んだキー配列の文字ではなく、位置で決める。かなは JIS キーボードのキーに印字されており、英字の
/// 配列を変えても動かないためである。
///
/// JIS キーボードだけにある 2 つのキーの文字は、ほかのキーボードにもあるキーで入力できるようにする。
/// 「ろ」は「1」の左のキーに、「ー」は Shift キーと「ほ」のキーに割り当てる。JIS 配列は、どちらの
/// 操作にも別の文字を割り当てていない。
const fn kana(code: u16, shift: bool) -> Option<char> {
    Some(match (code, shift) {
        // 最上段
        (0x12, _) => 'ぬ',
        (0x13, _) => 'ふ',
        (0x14, false) => 'あ',
        (0x14, true) => 'ぁ',
        (0x15, false) => 'う',
        (0x15, true) => 'ぅ',
        (0x17, false) => 'え',
        (0x17, true) => 'ぇ',
        (0x16, false) => 'お',
        (0x16, true) => 'ぉ',
        (0x1A, false) => 'や',
        (0x1A, true) => 'ゃ',
        (0x1C, false) => 'ゆ',
        (0x1C, true) => 'ゅ',
        (0x19, false) => 'よ',
        (0x19, true) => 'ょ',
        (0x1D, false) => 'わ',
        (0x1D, true) => 'を',
        (0x1B, false) => 'ほ',
        (0x1B, true) | (JIS_YEN, _) => '-',
        (0x18, _) => 'へ',
        // 上段
        (0x0C, _) => 'た',
        (0x0D, _) => 'て',
        (0x0E, false) => 'い',
        (0x0E, true) => 'ぃ',
        (0x0F, _) => 'す',
        (0x11, _) => 'か',
        (0x10, _) => 'ん',
        (0x20, _) => 'な',
        (0x22, _) => 'に',
        (0x1F, _) => 'ら',
        (0x23, _) => 'せ',
        (0x21, _) => '゛',
        (0x1E, false) => '゜',
        (0x1E, true) => '[',
        // 中段
        (0x00, _) => 'ち',
        (0x01, _) => 'と',
        (0x02, _) => 'し',
        (0x03, _) => 'は',
        (0x05, _) => 'き',
        (0x04, _) => 'く',
        (0x26, _) => 'ま',
        (0x28, _) => 'の',
        (0x25, _) => 'り',
        (0x29, _) => 'れ',
        (0x27, _) => 'け',
        (0x2A, false) => 'む',
        (0x2A, true) => ']',
        // 下段
        (0x06, false) => 'つ',
        (0x06, true) => 'っ',
        (0x07, _) => 'さ',
        (0x08, _) => 'そ',
        (0x09, _) => 'ひ',
        (0x0B, _) => 'こ',
        (0x2D, _) => 'み',
        (0x2E, _) => 'も',
        (0x2B, false) => 'ね',
        (0x2B, true) => ',',
        (0x2F, false) => 'る',
        (0x2F, true) => '.',
        (0x2C, false) => 'め',
        (0x2C, true) => '/',
        (JIS_UNDERSCORE | GRAVE, _) => 'ろ',
        _ => return None,
    })
}

/// 入力する 1 文字を返す。macOS は、ファンクションキーを私用領域の文字で表す。
fn character(text: &str) -> Option<char> {
    let mut characters = text.chars();
    let character = characters.next()?;
    let is_text = !character.is_control() && !matches!(character, '\u{F700}'..='\u{F8FF}');
    (is_text && characters.next().is_none()).then_some(character)
}

#[cfg(test)]
mod tests {
    use kasane_engine::composition::{Composition, TextStyle};

    use super::*;

    fn raw(code: u16, characters: &str) -> RawKey<'_> {
        RawKey {
            code,
            characters,
            unmodified: characters,
            flags: NSEventModifierFlags::empty(),
        }
    }

    #[test]
    fn reads_characters() {
        assert_eq!(
            translate(raw(0x00, "a")),
            Input::Key(KeyEvent::new(Key::Character('a')).with_kana('ち'))
        );
        assert_eq!(
            translate(RawKey {
                flags: NSEventModifierFlags::Shift,
                ..raw(0x00, "A")
            }),
            Input::Key(
                KeyEvent::new(Key::Character('A'))
                    .with_kana('ち')
                    .with_shift()
            )
        );
    }

    #[test]
    fn finds_the_keys_that_type_a_character() {
        let with = |flags, raw| RawKey { flags, ..raw };
        assert!(translate(raw(0x00, "a")).types_a_character());
        let shifted = with(NSEventModifierFlags::Shift, raw(0x00, "A"));
        assert!(translate(shifted).types_a_character());
        for flags in [NSEventModifierFlags::Control, NSEventModifierFlags::Command] {
            assert!(!translate(with(flags, raw(0x00, "a"))).types_a_character());
        }
        // return、tab、space、delete、esc、左の矢印、英数、かな。
        for code in [0x24, 0x30, 0x31, 0x33, 0x35, 0x7B, EISU, KANA] {
            assert!(!translate(raw(code, " ")).types_a_character(), "{code:#X}");
        }
    }

    #[test]
    fn assigns_kana_to_the_positions_of_the_jis_layout() {
        // JIS キーボードの各段の、左から順のキーコード。Shift キーを押さない時と、押す時のかなを
        // 並べる。
        const ROWS: [(&[u16], &str, &str); 4] = [
            (
                &[
                    0x12, 0x13, 0x14, 0x15, 0x17, 0x16, 0x1A, 0x1C, 0x19, 0x1D, 0x1B, 0x18, 0x5D,
                ],
                "ぬふあうえおやゆよわほへー",
                "ぬふぁぅぇぉゃゅょをーへー",
            ),
            (
                &[
                    0x0C, 0x0D, 0x0E, 0x0F, 0x11, 0x10, 0x20, 0x22, 0x1F, 0x23, 0x21, 0x1E,
                ],
                "たていすかんなにらせ゛゜",
                "たてぃすかんなにらせ゛「",
            ),
            (
                &[
                    0x00, 0x01, 0x02, 0x03, 0x05, 0x04, 0x26, 0x28, 0x25, 0x29, 0x27, 0x2A,
                ],
                "ちとしはきくまのりれけむ",
                "ちとしはきくまのりれけ」",
            ),
            (
                &[
                    0x06, 0x07, 0x08, 0x09, 0x0B, 0x2D, 0x2E, 0x2B, 0x2F, 0x2C, 0x5E,
                ],
                "つさそひこみもねるめろ",
                "っさそひこみも、。・ろ",
            ),
        ];
        let text = |codes: &[u16], flags| -> String {
            codes
                .iter()
                .map(|&code| {
                    let raw = RawKey {
                        flags,
                        ..raw(code, "x")
                    };
                    let Input::Key(event) = translate(raw) else {
                        panic!("{code:#X} が文字のキーではない");
                    };
                    let mut composition = Composition::new();
                    composition.insert_kana_key(event.kana.unwrap(), 'x');
                    composition.text(TextStyle::default())
                })
                .collect()
        };
        for (codes, plain, shifted) in ROWS {
            assert_eq!(text(codes, NSEventModifierFlags::empty()), plain);
            assert_eq!(text(codes, NSEventModifierFlags::Shift), shifted);
        }
        // US キーボードの「1」の左のキー。
        assert_eq!(text(&[0x32], NSEventModifierFlags::empty()), "ろ");
        // テンキーの「1」。
        let Input::Key(keypad) = translate(raw(0x53, "1")) else {
            panic!("テンキーが文字のキーではない");
        };
        assert_eq!(keypad.kana, None);
    }

    #[test]
    fn reads_the_letter_behind_a_control_character() {
        assert_eq!(
            translate(RawKey {
                code: 0x26,
                characters: "\n",
                unmodified: "j",
                flags: NSEventModifierFlags::Control,
            }),
            Input::Key(
                KeyEvent::new(Key::Character('j'))
                    .with_kana('ま')
                    .with_control()
            )
        );
    }

    #[test]
    fn follows_the_characters_of_another_layout() {
        let key = Input::Key;
        // Dvorak では、「J」のキーが「h」である。かなは、キーの位置に従う。
        let h = KeyEvent::new(Key::Character('h')).with_kana('ま');
        assert_eq!(translate(raw(0x26, "h")), key(h));
        assert_eq!(
            translate(RawKey {
                code: 0x26,
                characters: "\u{8}",
                unmodified: "h",
                flags: NSEventModifierFlags::Control,
            }),
            key(h.with_control())
        );
        // 「ABC – AZERTY」では、Shift キーを押しながら数字を入力する。
        assert_eq!(
            translate(RawKey {
                flags: NSEventModifierFlags::Shift,
                ..raw(0x12, "1")
            }),
            key(KeyEvent::new(Key::Character('1'))
                .with_kana('ぬ')
                .with_shift())
        );
    }

    #[test]
    fn reads_special_keys() {
        assert_eq!(
            translate(raw(0x31, " ")),
            Input::Key(KeyEvent::new(Key::Space))
        );
        assert_eq!(translate(raw(EISU, "")), Input::Eisu);
        assert_eq!(translate(raw(KANA, "")), Input::Kana);
    }

    #[test]
    fn ignores_keys_without_text() {
        // F5 キー
        assert_eq!(translate(raw(0x60, "\u{F708}")), Input::Other);
        assert_eq!(translate(raw(0x00, "")), Input::Other);
    }
}
