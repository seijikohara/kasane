//! 辞書にない候補の作成。
//!
//! 数値、日付、文字種の異なる表記を作る。

use jiff::civil::{Date, DateTime, Weekday};

use crate::{composition::full_width, kana};

/// 辞書にない候補。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Variant {
    pub(crate) surface: String,
    /// 表記の種類。同じ形に見える候補を区別するため、画面に表示する。
    pub(crate) note: &'static str,
}

impl Variant {
    fn new(surface: impl Into<String>, note: &'static str) -> Self {
        Self {
            surface: surface.into(),
            note,
        }
    }
}

/// 読みから、文字種の異なる表記を作る。`spelling` は入力したキーの列である。
pub(crate) fn character_types(reading: &str, spelling: &str) -> Vec<Variant> {
    let mut variants = vec![
        Variant::new(reading, "ひらがな"),
        Variant::new(kana::to_katakana(reading), "カタカナ"),
        Variant::new(kana::to_half_width_katakana(reading), "半角カタカナ"),
    ];
    if !spelling.is_empty() && spelling.is_ascii() {
        variants.extend(latin(spelling));
    }
    variants
}

/// 英字の表記を、大文字と小文字、半角と全角の順に作る。
pub(crate) fn latin(spelling: &str) -> Vec<Variant> {
    let lower = spelling.to_ascii_lowercase();
    let mut capitalized = lower.clone();
    if let Some(first) = capitalized.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let wide = |text: &str| -> String { text.chars().map(full_width).collect() };
    let forms = [
        spelling.to_owned(),
        lower,
        capitalized,
        spelling.to_ascii_uppercase(),
    ];
    let mut variants: Vec<Variant> = Vec::new();
    for (surface, note) in forms
        .iter()
        .map(|form| (form.clone(), "半角英数"))
        .chain(forms.iter().map(|form| (wide(form), "全角英数")))
    {
        if variants.iter().all(|variant| variant.surface != surface) {
            variants.push(Variant { surface, note });
        }
    }
    variants
}

/// 数字だけの読みから、数値の表記を作る。
pub(crate) fn numbers(reading: &str) -> Vec<Variant> {
    let digits: String = reading
        .chars()
        .map(|character| match character {
            '０'..='９' => char::from_u32(u32::from(character) - 0xFEE0).unwrap_or(character),
            _ => character,
        })
        .collect();
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Vec::new();
    }
    let mut variants = vec![
        Variant::new(digits.clone(), "半角数字"),
        Variant::new(
            digits.chars().map(full_width).collect::<String>(),
            "全角数字",
        ),
    ];
    if digits.len() > 3 && !digits.starts_with('0') {
        variants.push(Variant::new(group_digits(&digits), "桁区切り"));
    }
    if let Some(kanji) = kanji_number(&digits) {
        variants.push(Variant::new(kanji, "漢数字"));
    }
    if digits.len() > 1 {
        variants.push(Variant::new(
            digits
                .bytes()
                .map(|digit| KANJI_DIGITS[usize::from(digit - b'0')])
                .collect::<String>(),
            "漢数字",
        ));
    }
    if let Some(circled) = digits.parse().ok().and_then(circled_number) {
        variants.push(Variant::new(circled, "丸数字"));
    }
    variants
}

const KANJI_DIGITS: [char; 10] = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];

fn group_digits(digits: &str) -> String {
    let mut grouped = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

/// 「千二百」のように位を付けた漢数字を返す。
fn kanji_number(digits: &str) -> Option<String> {
    /// 4 桁ごとの位。
    const LARGE_UNITS: [&str; 5] = ["", "万", "億", "兆", "京"];
    const SMALL_UNITS: [&str; 4] = ["", "十", "百", "千"];

    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Some("〇".to_owned());
    }
    let groups: Vec<&[u8]> = digits.as_bytes().rchunks(4).collect();
    if groups.len() > LARGE_UNITS.len() {
        return None;
    }
    let mut kanji = String::new();
    for (group, unit) in groups.iter().zip(LARGE_UNITS).rev() {
        let mut text = String::new();
        for (position, &digit) in group.iter().enumerate() {
            let small_unit = SMALL_UNITS[group.len() - 1 - position];
            match digit - b'0' {
                0 => {}
                1 if !small_unit.is_empty() => text.push_str(small_unit),
                value => {
                    text.push(KANJI_DIGITS[usize::from(value)]);
                    text.push_str(small_unit);
                }
            }
        }
        if !text.is_empty() {
            kanji.push_str(&text);
            kanji.push_str(unit);
        }
    }
    Some(kanji)
}

const fn circled_number(value: u32) -> Option<char> {
    match value {
        0 => Some('⓪'),
        1..=20 => char::from_u32('①' as u32 + value - 1),
        21..=35 => char::from_u32('㉑' as u32 + value - 21),
        36..=50 => char::from_u32('㊱' as u32 + value - 36),
        _ => None,
    }
}

/// 「きょう」や「いま」の読みから、日付と時刻の表記を作る。
pub(crate) fn dates(reading: &str, now: DateTime) -> Vec<Variant> {
    let day = |offset: i64| {
        now.date()
            .checked_add(jiff::Span::new().days(offset))
            .map_or_else(|_| Vec::new(), date_formats)
    };
    match reading {
        "きょう" | "ほんじつ" => day(0),
        "あした" | "あす" | "みょうにち" => day(1),
        "あさって" | "みょうごにち" => day(2),
        "きのう" | "さくじつ" => day(-1),
        "おととい" | "いっさくじつ" => day(-2),
        "いま" | "じこく" => vec![
            Variant::new(format!("{:02}:{:02}", now.hour(), now.minute()), "時刻"),
            Variant::new(format!("{}時{}分", now.hour(), now.minute()), "時刻"),
        ],
        "ことし" => vec![
            Variant::new(format!("{}年", now.year()), "西暦"),
            Variant::new(era_year(now.date()), "和暦"),
        ],
        _ => Vec::new(),
    }
}

fn date_formats(date: Date) -> Vec<Variant> {
    let (year, month, day) = (date.year(), date.month(), date.day());
    let weekday = weekday(date.weekday());
    vec![
        Variant::new(format!("{year}年{month}月{day}日"), "日付"),
        Variant::new(format!("{month}月{day}日({weekday})"), "日付"),
        Variant::new(format!("{year}/{month:02}/{day:02}"), "日付"),
        Variant::new(format!("{year}-{month:02}-{day:02}"), "日付"),
        Variant::new(format!("{}{month}月{day}日", era_year(date)), "和暦"),
        Variant::new(format!("{weekday}曜日"), "曜日"),
    ]
}

/// 「令和8年」の形の年を返す。令和より前の日付は、西暦の年を返す。
fn era_year(date: Date) -> String {
    /// 令和の最初の日。
    const REIWA_START: Date = jiff::civil::date(2019, 5, 1);
    /// 令和元年の前の年。
    const YEAR_BEFORE_REIWA: i16 = 2018;

    if date < REIWA_START {
        return format!("{}年", date.year());
    }
    match date.year() - YEAR_BEFORE_REIWA {
        1 => "令和元年".to_owned(),
        year => format!("令和{year}年"),
    }
}

const fn weekday(weekday: Weekday) -> char {
    match weekday {
        Weekday::Sunday => '日',
        Weekday::Monday => '月',
        Weekday::Tuesday => '火',
        Weekday::Wednesday => '水',
        Weekday::Thursday => '木',
        Weekday::Friday => '金',
        Weekday::Saturday => '土',
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::datetime;

    use super::*;

    fn surfaces(variants: Vec<Variant>) -> Vec<String> {
        variants
            .into_iter()
            .map(|variant| variant.surface)
            .collect()
    }

    #[test]
    fn creates_character_types() {
        assert_eq!(
            surfaces(character_types("がく", "gaku")),
            [
                "がく",
                "ガク",
                "ｶﾞｸ",
                "gaku",
                "Gaku",
                "GAKU",
                "ｇａｋｕ",
                "Ｇａｋｕ",
                "ＧＡＫＵ"
            ]
        );
        assert_eq!(surfaces(character_types("漢", "漢")).len(), 3);
    }

    #[test]
    fn creates_numbers() {
        assert_eq!(
            surfaces(numbers("1200")),
            ["1200", "１２００", "1,200", "千二百", "一二〇〇"]
        );
        assert_eq!(surfaces(numbers("7")), ["7", "７", "七", "⑦"]);
        assert_eq!(kanji_number("10010001").as_deref(), Some("千一万一"));
        assert_eq!(kanji_number("000").as_deref(), Some("〇"));
        assert_eq!(kanji_number(&"9".repeat(21)), None);
        assert!(numbers("1.5").is_empty());
        assert!(numbers("").is_empty());
    }

    #[test]
    fn creates_dates() {
        let now = datetime(2026, 12, 31, 9, 5, 0, 0);
        assert_eq!(
            surfaces(dates("きょう", now)),
            [
                "2026年12月31日",
                "12月31日(木)",
                "2026/12/31",
                "2026-12-31",
                "令和8年12月31日",
                "木曜日",
            ]
        );
        assert_eq!(surfaces(dates("あした", now))[0], "2027年1月1日");
        assert_eq!(surfaces(dates("いま", now)), ["09:05", "9時5分"]);
        assert!(dates("かさね", now).is_empty());
    }

    #[test]
    fn names_the_years_of_an_era() {
        assert_eq!(era_year(jiff::civil::date(2019, 5, 1)), "令和元年");
        assert_eq!(era_year(jiff::civil::date(2019, 4, 30)), "2019年");
    }
}
