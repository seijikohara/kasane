//! 数の読み方の解析。
//!
//! 「にひゃくごじゅう」のような読みから数値を求め、算用数字の表記を作る。

/// 一の位の読み方。後に続く位によって音が変わる形を含む。
const DIGITS: [(&str, u64); 19] = [
    ("ぜろ", 0),
    ("れい", 0),
    ("いち", 1),
    ("いっ", 1),
    ("に", 2),
    ("さん", 3),
    ("よん", 4),
    ("よ", 4),
    ("し", 4),
    ("ご", 5),
    ("ろく", 6),
    ("ろっ", 6),
    ("なな", 7),
    ("しち", 7),
    ("はち", 8),
    ("はっ", 8),
    ("きゅう", 9),
    ("きゅー", 9),
    ("く", 9),
];

/// 4 桁の中の位の読み方。
const SMALL_UNITS: [(&str, u64); 9] = [
    ("じゅう", 10),
    ("じゅっ", 10),
    ("じっ", 10),
    ("ひゃく", 100),
    ("びゃく", 100),
    ("ぴゃく", 100),
    ("ひゃっ", 100),
    ("せん", 1_000),
    ("ぜん", 1_000),
];

/// 4 桁ごとの位の読み方。
const LARGE_UNITS: [(&str, u64); 3] = [
    ("まん", 10_000),
    ("おく", 100_000_000),
    ("ちょう", 1_000_000_000_000),
];

/// 数の読み方の途中の状態。
#[derive(Clone, Copy)]
struct State {
    /// 確定した 4 桁ごとの位の合計。
    total: u64,
    /// 現在の 4 桁の中の合計。
    section: u64,
    /// 位が続く可能性のある一の位の数。
    digit: Option<u64>,
    /// 次に使える、4 桁の中の位の上限(その値を含まない)。
    small_limit: u64,
    /// 次に使える、4 桁ごとの位の上限(その値を含まない)。
    large_limit: u64,
}

impl State {
    fn value(self) -> u64 {
        self.total + self.section + self.digit.unwrap_or(0)
    }

    fn add_digit(self, digit: u64) -> Option<Self> {
        // 0 は単独でだけ使う。
        let is_empty = self.total == 0 && self.section == 0;
        (self.digit.is_none() && self.small_limit > 1 && (digit > 0 || is_empty)).then_some(Self {
            digit: Some(digit),
            ..self
        })
    }

    fn add_small_unit(self, unit: u64) -> Option<Self> {
        (unit < self.small_limit && self.digit != Some(0)).then(|| Self {
            section: self.section + self.digit.unwrap_or(1) * unit,
            digit: None,
            small_limit: unit,
            ..self
        })
    }

    fn add_large_unit(self, unit: u64) -> Option<Self> {
        let section = self.section + self.digit.unwrap_or(0);
        (unit < self.large_limit && section > 0).then(|| Self {
            total: self.total + section * unit,
            section: 0,
            digit: None,
            small_limit: u64::MAX,
            large_limit: unit,
        })
    }
}

/// `text` の先頭から始まる数の読み方を、長さ(バイト)と数値の組で返す。
///
/// 途中で終わる読み方も含む。例えば「にじゅう」は、2 と 20 の両方を返す。
pub(crate) fn parse(text: &str) -> Vec<(usize, u64)> {
    let mut numbers = Vec::new();
    let start = State {
        total: 0,
        section: 0,
        digit: None,
        small_limit: u64::MAX,
        large_limit: u64::MAX,
    };
    collect(text, 0, start, &mut numbers);
    numbers.sort_unstable();
    numbers.dedup();
    numbers
}

fn collect(text: &str, position: usize, state: State, numbers: &mut Vec<(usize, u64)>) {
    let rest = &text[position..];
    let digits = DIGITS
        .iter()
        .map(|&(reading, value)| (reading, state.add_digit(value)));
    let small_units = SMALL_UNITS
        .iter()
        .map(|&(reading, unit)| (reading, state.add_small_unit(unit)));
    let large_units = LARGE_UNITS
        .iter()
        .map(|&(reading, unit)| (reading, state.add_large_unit(unit)));
    for (reading, next) in digits.chain(small_units).chain(large_units) {
        if let Some(next) = next
            && rest.starts_with(reading)
        {
            let end = position + reading.len();
            numbers.push((end, next.value()));
            collect(text, end, next, numbers);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 読みの全体に対応する数値を返す。
    fn whole(text: &str) -> Vec<u64> {
        parse(text)
            .into_iter()
            .filter(|&(end, _)| end == text.len())
            .map(|(_, value)| value)
            .collect()
    }

    #[test]
    fn reads_whole_numbers() {
        for (reading, value) in [
            ("ご", 5),
            ("ぜろ", 0),
            ("じゅう", 10),
            ("ごじゅう", 50),
            ("さんびゃくろくじゅうご", 365),
            ("にせんにじゅうろく", 2_026),
            ("せんきゅうひゃくはちじゅうよん", 1_984),
            ("いちまんにせん", 12_000),
            ("さんおくごせんまん", 350_000_000),
        ] {
            assert_eq!(whole(reading), [value], "{reading}");
        }
    }

    #[test]
    fn rejects_an_invalid_order_of_units() {
        for reading in ["じゅうひゃく", "まん", "ごろく", "ぜろじゅう", "まんおく"]
        {
            assert!(whole(reading).is_empty(), "{reading}");
        }
    }

    #[test]
    fn returns_every_prefix() {
        assert_eq!(parse("にじゅうにち"), [(3, 2), (12, 20), (15, 22)]);
        assert!(parse("かさね").is_empty());
    }
}
