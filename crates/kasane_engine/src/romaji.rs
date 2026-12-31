//! ローマ字からかなへの変換規則。
//!
//! 規則は最長一致で適用する。`n` のように、単独でも変換でき、さらに長い規則の
//! 接頭辞でもある綴りは、次の文字が決まるまで未確定のまま残す。

mod custom;

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, LazyLock},
};

pub use self::custom::{CustomRule, CustomRules, Import, LineError, RuleError, UnusableLine};

/// 母音の順序。[`ROWS`] のかなは、この順序で並ぶ。
const VOWELS: [&str; 5] = ["a", "i", "u", "e", "o"];

/// 子音と、母音 `a`、`i`、`u`、`e`、`o` に対応するかな。空文字列は規則がないことを示す。
const ROWS: &[(&str, [&str; 5])] = &[
    ("", ["あ", "い", "う", "え", "お"]),
    ("k", ["か", "き", "く", "け", "こ"]),
    ("s", ["さ", "し", "す", "せ", "そ"]),
    ("t", ["た", "ち", "つ", "て", "と"]),
    ("n", ["な", "に", "ぬ", "ね", "の"]),
    ("h", ["は", "ひ", "ふ", "へ", "ほ"]),
    ("m", ["ま", "み", "む", "め", "も"]),
    ("y", ["や", "い", "ゆ", "いぇ", "よ"]),
    ("r", ["ら", "り", "る", "れ", "ろ"]),
    ("w", ["わ", "うぃ", "う", "うぇ", "を"]),
    ("g", ["が", "ぎ", "ぐ", "げ", "ご"]),
    ("z", ["ざ", "じ", "ず", "ぜ", "ぞ"]),
    ("d", ["だ", "ぢ", "づ", "で", "ど"]),
    ("b", ["ば", "び", "ぶ", "べ", "ぼ"]),
    ("p", ["ぱ", "ぴ", "ぷ", "ぺ", "ぽ"]),
    ("c", ["か", "し", "く", "せ", "こ"]),
    ("f", ["ふぁ", "ふぃ", "ふ", "ふぇ", "ふぉ"]),
    ("j", ["じゃ", "じ", "じゅ", "じぇ", "じょ"]),
    ("q", ["くぁ", "くぃ", "く", "くぇ", "くぉ"]),
    ("v", ["ゔぁ", "ゔぃ", "ゔ", "ゔぇ", "ゔぉ"]),
    ("l", ["ぁ", "ぃ", "ぅ", "ぇ", "ぉ"]),
    ("x", ["ぁ", "ぃ", "ぅ", "ぇ", "ぉ"]),
    ("ky", ["きゃ", "きぃ", "きゅ", "きぇ", "きょ"]),
    ("kw", ["くぁ", "くぃ", "くぅ", "くぇ", "くぉ"]),
    ("gy", ["ぎゃ", "ぎぃ", "ぎゅ", "ぎぇ", "ぎょ"]),
    ("gw", ["ぐぁ", "ぐぃ", "ぐぅ", "ぐぇ", "ぐぉ"]),
    ("sy", ["しゃ", "しぃ", "しゅ", "しぇ", "しょ"]),
    ("sh", ["しゃ", "し", "しゅ", "しぇ", "しょ"]),
    ("sw", ["すぁ", "すぃ", "すぅ", "すぇ", "すぉ"]),
    ("zy", ["じゃ", "じぃ", "じゅ", "じぇ", "じょ"]),
    ("jy", ["じゃ", "じぃ", "じゅ", "じぇ", "じょ"]),
    ("ty", ["ちゃ", "ちぃ", "ちゅ", "ちぇ", "ちょ"]),
    ("cy", ["ちゃ", "ちぃ", "ちゅ", "ちぇ", "ちょ"]),
    ("ch", ["ちゃ", "ち", "ちゅ", "ちぇ", "ちょ"]),
    ("ts", ["つぁ", "つぃ", "つ", "つぇ", "つぉ"]),
    ("th", ["てゃ", "てぃ", "てゅ", "てぇ", "てょ"]),
    ("tw", ["とぁ", "とぃ", "とぅ", "とぇ", "とぉ"]),
    ("dy", ["ぢゃ", "ぢぃ", "ぢゅ", "ぢぇ", "ぢょ"]),
    ("dh", ["でゃ", "でぃ", "でゅ", "でぇ", "でょ"]),
    ("dw", ["どぁ", "どぃ", "どぅ", "どぇ", "どぉ"]),
    ("ny", ["にゃ", "にぃ", "にゅ", "にぇ", "にょ"]),
    ("hy", ["ひゃ", "ひぃ", "ひゅ", "ひぇ", "ひょ"]),
    ("by", ["びゃ", "びぃ", "びゅ", "びぇ", "びょ"]),
    ("py", ["ぴゃ", "ぴぃ", "ぴゅ", "ぴぇ", "ぴょ"]),
    ("my", ["みゃ", "みぃ", "みゅ", "みぇ", "みょ"]),
    ("ry", ["りゃ", "りぃ", "りゅ", "りぇ", "りょ"]),
    ("fy", ["ふゃ", "ふぃ", "ふゅ", "ふぇ", "ふょ"]),
    ("fw", ["ふぁ", "ふぃ", "ふぅ", "ふぇ", "ふぉ"]),
    ("vy", ["ゔゃ", "ゔぃ", "ゔゅ", "ゔぇ", "ゔょ"]),
    ("wh", ["うぁ", "うぃ", "う", "うぇ", "うぉ"]),
    ("wy", ["", "ゐ", "", "ゑ", ""]),
    ("ly", ["ゃ", "ぃ", "ゅ", "ぇ", "ょ"]),
    ("xy", ["ゃ", "ぃ", "ゅ", "ぇ", "ょ"]),
    ("lt", ["", "", "っ", "", ""]),
    ("xt", ["", "", "っ", "", ""]),
    ("lts", ["", "", "っ", "", ""]),
    ("xts", ["", "", "っ", "", ""]),
    ("lw", ["ゎ", "", "", "", ""]),
    ("xw", ["ゎ", "", "", "", ""]),
    ("lk", ["ゕ", "", "", "ゖ", ""]),
    ("xk", ["ゕ", "", "", "ゖ", ""]),
];

/// 母音で終わらない綴り。
const SINGLES: &[(&str, &str)] = &[
    ("n", "ん"),
    ("nn", "ん"),
    ("n'", "ん"),
    ("xn", "ん"),
    ("zh", "←"),
    ("zj", "↓"),
    ("zk", "↑"),
    ("zl", "→"),
    ("z.", "…"),
    ("z,", "‥"),
    ("z/", "・"),
    ("z-", "〜"),
    ("z[", "『"),
    ("z]", "』"),
];

/// 促音になる子音の連続のうち、同じ文字の繰り返しではないもの。
const IRREGULAR_GEMINATE: &str = "tc";

/// 後ろに子音が続かない「っ」の綴り。
const SMALL_TSU_SPELLING: &str = "ltu";

/// 既定の綴りを、[`ROWS`]、[`SINGLES`] の順に返す。
fn default_rules() -> impl Iterator<Item = (String, &'static str)> {
    let rows = ROWS.iter().flat_map(|(consonant, kana)| {
        VOWELS
            .iter()
            .zip(kana)
            .filter(|(_, kana)| !kana.is_empty())
            .map(move |(vowel, kana)| (format!("{consonant}{vowel}"), *kana))
    });
    let singles = SINGLES
        .iter()
        .map(|&(spelling, kana)| (spelling.to_owned(), kana));
    rows.chain(singles)
}

/// 既定の割り当て。
static DEFAULT: LazyLock<Table> = LazyLock::new(|| {
    let rules = default_rules().map(|(spelling, kana)| {
        let assignment = Assignment {
            kana: kana.to_owned(),
            is_custom: false,
        };
        (spelling, assignment)
    });
    Table::from_rules(rules.collect())
});

/// かなと、最初に見つかる綴りの対応。
static SPELLINGS: LazyLock<HashMap<&'static str, String>> = LazyLock::new(|| {
    let mut spellings = HashMap::new();
    for (spelling, kana) in default_rules() {
        spellings.entry(kana).or_insert(spelling);
    }
    // 「ん」の後に母音が続いても曖昧にならない綴りを使う。
    spellings.insert("ん", "nn".to_owned());
    spellings
});

/// 綴りに割り当てたかな。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Assignment {
    kana: String,
    /// 利用者が追加した割り当てかどうか。
    is_custom: bool,
}

#[derive(Debug, PartialEq, Eq, Hash)]
struct Rules {
    /// 綴りとかなの対応。
    rules: BTreeMap<String, Assignment>,
    /// 規則の真の接頭辞。最長一致を続けるかどうかを決める。
    prefixes: BTreeSet<String>,
}

/// 綴りとかなの割り当て。複製は、内容を共有する。
///
/// 既定の割り当ては [`Table::default`]、利用者の割り当てを加えたものは [`CustomRules::table`] で
/// 作る。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Table(Arc<Rules>);

impl Default for Table {
    fn default() -> Self {
        DEFAULT.clone()
    }
}

/// 変換できた綴りとかなの組。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Converted {
    /// 入力した綴り。
    pub spelling: String,
    /// 綴りに対応するかな。規則のない文字は、入力のまま入る。
    pub kana: String,
    /// 利用者が追加した割り当てによる変換かどうか。
    pub is_custom: bool,
}

impl Converted {
    /// 規則のない文字を、入力のまま変換した結果を作る。
    fn literal(character: char) -> Self {
        Self {
            spelling: character.to_string(),
            kana: character.to_string(),
            is_custom: false,
        }
    }
}

/// 1 文字を追加した結果。
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Step {
    /// 変換できた綴り。
    pub converted: Vec<Converted>,
    /// まだ変換できない綴り。
    pub pending: String,
}

impl Table {
    fn from_rules(rules: BTreeMap<String, Assignment>) -> Self {
        let prefixes = rules
            .keys()
            .flat_map(|spelling| (1..spelling.len()).map(|end| spelling[..end].to_owned()))
            .collect();
        Self(Arc::new(Rules { rules, prefixes }))
    }

    /// 未確定の綴り `pending` に `next` を追加する。
    ///
    /// ```
    /// use kasane_engine::romaji::Table;
    ///
    /// let step = Table::default().advance("k", 'a');
    /// assert_eq!(step.converted[0].kana, "か");
    /// assert_eq!(step.pending, "");
    /// ```
    #[must_use]
    pub fn advance(&self, pending: &str, next: char) -> Step {
        let mut step = Step {
            converted: Vec::new(),
            pending: format!("{pending}{next}"),
        };
        while !step.pending.is_empty() {
            if self.0.prefixes.contains(&step.pending) {
                return step;
            }
            if let Some(converted) = self.convert(&step.pending) {
                step.converted.push(converted);
                step.pending.clear();
                return step;
            }
            let head = self.resolve_head(&step.pending);
            step.pending.drain(..head.spelling.len());
            step.converted.push(head);
        }
        step
    }

    /// 入力が終わった時の、未確定の綴りの変換結果を返す。
    ///
    /// 末尾の `n` は「ん」になる。他の綴りは変わらない。
    ///
    /// ```
    /// use kasane_engine::romaji::Table;
    ///
    /// let kana = |pending| Table::default().finish(pending)[0].kana.clone();
    /// assert_eq!(kana("n"), "ん");
    /// assert_eq!(kana("k"), "k");
    /// ```
    #[must_use]
    pub fn finish(&self, pending: &str) -> Vec<Converted> {
        let mut converted = Vec::new();
        let mut rest = pending;
        while let Some(first) = rest.chars().next() {
            let head = match self.convert(rest) {
                Some(whole) => whole,
                None if DEFAULT.0.prefixes.contains(rest) => Converted::literal(first),
                // 追加した綴りを待つ間に、既定の綴りが完成していることがある。
                None => self.resolve_head(rest),
            };
            rest = &rest[head.spelling.len()..];
            converted.push(head);
        }
        converted
    }

    /// 綴りの全体が規則に一致する場合に、変換結果を返す。
    fn convert(&self, spelling: &str) -> Option<Converted> {
        let assignment = self.0.rules.get(spelling)?;
        Some(Converted {
            spelling: spelling.to_owned(),
            kana: assignment.kana.clone(),
            is_custom: assignment.is_custom,
        })
    }

    /// 規則に一致しない綴りの先頭を変換する。
    fn resolve_head(&self, pending: &str) -> Converted {
        if is_geminate(pending) {
            return Converted {
                spelling: pending[..1].to_owned(),
                kana: "っ".to_owned(),
                is_custom: false,
            };
        }
        // 最後の文字の追加で一致しなくなったため、残りの綴りが単独の規則になる場合がある。
        let mut ends = pending
            .char_indices()
            .map(|(index, _)| index)
            .filter(|&index| index > 0)
            .rev();
        let end = ends.next().unwrap_or(pending.len());
        let waited = &pending[..end];
        self.convert(waited)
            .or_else(|| {
                // 追加した綴りだけを待っていた場合は、待たない時と同じ結果にする。
                let is_default = DEFAULT.0.prefixes.contains(waited);
                ends.filter(|_| !is_default)
                    .find_map(|end| self.convert(&pending[..end]))
            })
            .unwrap_or_else(|| Converted::literal(pending.chars().next().unwrap_or_default()))
    }
}

fn is_geminate(pending: &str) -> bool {
    let mut characters = pending.chars();
    let (Some(first), Some(second)) = (characters.next(), characters.next()) else {
        return false;
    };
    (is_doubled_consonant(first) && first == second) || pending.starts_with(IRREGULAR_GEMINATE)
}

/// かなの代表的な綴りを返す。規則のない文字は、入力のまま返す。
///
/// ```
/// use kasane_engine::romaji;
///
/// assert_eq!(romaji::spell("きゃ"), "kya");
/// assert_eq!(romaji::spell("がっこう"), "gakkou");
/// ```
#[must_use]
pub fn spell(kana: &str) -> String {
    let mut spelling = String::new();
    let mut rest = kana;
    let mut follows_geminate = false;
    while let Some(first) = rest.chars().next() {
        let (syllable, matched) = spell_head(rest, first);
        rest = &rest[syllable..];
        if follows_geminate {
            match matched.chars().next() {
                Some(consonant) if is_doubled_consonant(consonant) => spelling.push(consonant),
                _ => spelling.push_str(SMALL_TSU_SPELLING),
            }
        }
        follows_geminate = first == 'っ';
        if !follows_geminate {
            spelling.push_str(&matched);
        }
    }
    if follows_geminate {
        spelling.push_str(SMALL_TSU_SPELLING);
    }
    spelling
}

/// 先頭の音節の長さ(バイト)と、その綴りを返す。
fn spell_head(text: &str, first: char) -> (usize, String) {
    // 拗音の綴りを優先するため、2 文字の一致を先に調べる。
    let single = first.len_utf8();
    let double = text.chars().nth(1).map(|second| single + second.len_utf8());
    double
        .into_iter()
        .chain([single])
        .find_map(|end| {
            let spelling = SPELLINGS.get(&text[..end])?;
            Some((end, spelling.clone()))
        })
        .unwrap_or_else(|| (single, first.to_string()))
}

/// 繰り返すと促音になる子音かどうかを返す。
fn is_doubled_consonant(character: char) -> bool {
    character.is_ascii_lowercase() && !"aiueon".contains(character)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// 綴りを 1 文字ずつ入力し、かなと未確定の綴りを返す。
    pub(super) fn type_with(table: &Table, text: &str) -> (String, String) {
        let mut kana = String::new();
        let mut pending = String::new();
        for character in text.chars() {
            let step = table.advance(&pending, character);
            kana.extend(step.converted.into_iter().map(|converted| converted.kana));
            pending = step.pending;
        }
        (kana, pending)
    }

    #[track_caller]
    fn assert_typed(text: &str, kana: &str, pending: &str) {
        assert_eq!(
            type_with(&DEFAULT, text),
            (kana.to_owned(), pending.to_owned())
        );
    }

    #[test]
    fn converts_basic_syllables() {
        assert_typed("aiueo", "あいうえお", "");
        assert_typed("kyoutosi", "きょうとし", "");
        assert_typed("shachihoko", "しゃちほこ", "");
    }

    #[test]
    fn keeps_an_incomplete_spelling() {
        assert_typed("k", "", "k");
        assert_typed("aky", "あ", "ky");
    }

    #[test]
    fn converts_a_geminate() {
        assert_typed("gakkou", "がっこう", "");
        assert_typed("matcha", "まっちゃ", "");
        assert_typed("kk", "っ", "k");
    }

    #[test]
    fn converts_the_syllabic_nasal() {
        assert_typed("kan", "か", "n");
        assert_typed("kanna", "かんあ", "");
        assert_typed("kannna", "かんな", "");
        assert_typed("kantan", "かんた", "n");
        assert_typed("kan'i", "かんい", "");
        assert_typed("konnnitiha", "こんにちは", "");
        assert_typed("kanya", "かにゃ", "");
        assert_typed("shinnyuu", "しんゆう", "");
    }

    #[test]
    fn converts_symbols_after_z() {
        assert_typed("zhzjzkzl", "←↓↑→", "");
        assert_typed("z.z/", "…・", "");
    }

    #[test]
    fn keeps_letters_without_a_rule() {
        assert_typed("kb", "k", "b");
        assert_typed("k1", "k1", "");
        assert_typed("n。", "ん。", "");
    }

    #[test]
    fn finishes_a_trailing_n() {
        let finish = |pending| -> Vec<String> {
            let converted = DEFAULT.finish(pending).into_iter();
            converted.map(|converted| converted.kana).collect()
        };
        assert_eq!(finish("n"), ["ん"]);
        assert_eq!(finish("ky"), ["k", "y"]);
        assert!(finish("").is_empty());
    }

    #[test]
    fn spells_kana() {
        assert_eq!(spell("きょう"), "kyou");
        assert_eq!(spell("がっこう"), "gakkou");
        assert_eq!(spell("あっ"), "altu");
        assert_eq!(spell("あっあ"), "altua");
        assert_eq!(spell("かんい"), "kanni");
        assert_eq!(spell("漢"), "漢");
    }
}
