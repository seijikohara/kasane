//! macOS のキー入力から、エンジンのキー入力への変換。

use kasane_engine::session::{Key, KeyEvent};
use objc2_app_kit::{NSEvent, NSEventModifierFlags};

use super::client::to_text;

/// 英数キー。
const EISU: u16 = 0x66;
/// かなキー。
const KANA: u16 = 0x68;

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

/// 入力モードを切り替えるキー。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ModeKey {
    /// 英数キー
    Eisu,
    /// かなキー
    Kana,
}

/// 入力モードを切り替えるキーを押した記録。
#[derive(Clone, Copy, Debug)]
pub(super) struct ModeKeyPress {
    key: ModeKey,
    /// 押した時刻(秒)。
    time: f64,
}

impl ModeKeyPress {
    pub(super) const fn new(key: ModeKey, time: f64) -> Self {
        Self { key, time }
    }

    /// `time` に押した `key` が、2 回目の操作かどうかを返す。`interval` は、2 回の操作の間隔の
    /// 上限(秒)である。
    pub(super) fn is_repeated(self, key: ModeKey, time: f64, interval: f64) -> bool {
        self.key == key && time - self.time <= interval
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
    Input::Key(KeyEvent {
        key,
        shift: raw.flags.contains(NSEventModifierFlags::Shift),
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

/// 入力する 1 文字を返す。macOS は、ファンクションキーを私用領域の文字で表す。
fn character(text: &str) -> Option<char> {
    let mut characters = text.chars();
    let character = characters.next()?;
    let is_text = !character.is_control() && !matches!(character, '\u{F700}'..='\u{F8FF}');
    (is_text && characters.next().is_none()).then_some(character)
}

#[cfg(test)]
mod tests {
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
            Input::Key(KeyEvent::new(Key::Character('a')))
        );
        assert_eq!(
            translate(RawKey {
                flags: NSEventModifierFlags::Shift,
                ..raw(0x00, "A")
            }),
            Input::Key(KeyEvent::new(Key::Character('A')).with_shift())
        );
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
            Input::Key(KeyEvent::new(Key::Character('j')).with_control())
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
    fn recognizes_two_presses_of_the_same_key() {
        let press = ModeKeyPress::new(ModeKey::Kana, 10.);
        assert!(press.is_repeated(ModeKey::Kana, 10.3, 0.5));
        assert!(!press.is_repeated(ModeKey::Kana, 10.6, 0.5));
        assert!(!press.is_repeated(ModeKey::Eisu, 10.3, 0.5));
    }

    #[test]
    fn ignores_keys_without_text() {
        // F5 キー
        assert_eq!(translate(raw(0x60, "\u{F708}")), Input::Other);
        assert_eq!(translate(raw(0x00, "")), Input::Other);
    }
}
