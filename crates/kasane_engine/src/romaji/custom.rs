//! 利用者が追加するローマ字の割り当て。
//!
//! ファイルは、綴りとかなの順に並ぶタブ区切りの形式である。Google 日本語入力と Mozc のローマ字
//! テーブルの、最初の 2 列と同じ形式である。
//!
//! ```
//! use kasane_engine::romaji::{CustomRule, CustomRules, RuleError};
//!
//! # fn main() -> Result<(), RuleError> {
//! let mut rules = CustomRules::default();
//! rules.add(CustomRule::new("la", "ら")?)?;
//! // 既定の「ぁ」より優先する。
//! assert_eq!(rules.table().advance("l", 'a').converted[0].kana, "ら");
//!
//! // 「ka」の途中に一致する「k」は、「k」と「ka」のどちらを入力するかが決まらない。
//! assert!(rules.add(CustomRule::new("k", "く")?).is_err());
//! # Ok(())
//! # }
//! ```

use std::{fmt, str::FromStr};

use thiserror::Error;

use super::{Assignment, DEFAULT, Table};
use crate::{
    composition::{TextStyle, half_width},
    kana,
    user_dictionary::is_typed,
};

/// 綴りとかなの文字数の上限。画面の 1 行に収まり、1 回の変換で扱う読みより短い長さである。
const MAX_LENGTH: usize = 16;

/// ファイルで注釈の行を表す、行の先頭の記号。
const COMMENT_MARK: char = '#';

/// 規則はないが、入力するとすぐに日本語の記号になる文字。
const SYMBOLS: [&str; 6] = [",", ".", "-", "/", "[", "]"];

/// 追加した割り当て。
///
/// 綴りは英字の小文字、数字、記号だけを含む。かなは、ひらがな、英数字、記号だけを含む。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CustomRule {
    spelling: String,
    kana: String,
}

/// 追加できない割り当ての理由。
#[derive(Clone, Debug, Error, PartialEq, Eq, Hash)]
pub enum RuleError {
    /// 綴りがない。
    #[error("綴りを入力する必要がある")]
    MissingSpelling,
    /// かながない。
    #[error("かなを入力する必要がある")]
    MissingKana,
    /// 綴りに使えない文字が含まれる。
    #[error("綴りに「{0}」を使えない。英字の小文字、数字、記号で入力する必要がある")]
    UnusableSpelling(char),
    /// かなに使えない文字が含まれる。
    #[error("かなに「{0}」を使えない。ひらがな、カタカナ、英数字、記号で入力する必要がある")]
    UnusableKana(char),
    /// 綴りが長い。
    #[error("綴りは {MAX_LENGTH} 文字までである")]
    LongSpelling,
    /// かなが長い。
    #[error("かなは {MAX_LENGTH} 文字までである")]
    LongKana,
    /// 既定の割り当てと同じである。
    #[error("既定の割り当てと同じであるため、追加する必要がない")]
    SameAsDefault,
    /// 同じ綴りを追加済みである。
    #[error("同じ綴りを「{0}」に割り当て済みである")]
    Registered(String),
    /// 綴りの途中が、別の割り当てに一致する。
    #[error("途中の「{spelling}」が先に「{kana}」になるため、入力できない")]
    Interrupted {
        /// 途中で一致する綴り。
        spelling: String,
        /// 途中で一致する綴りのかな。
        kana: String,
    },
    /// 別の割り当ての綴りの途中に一致する。
    #[error("「{spelling}」({kana})の途中に一致するため、どちらを入力するかが決まらない")]
    Interrupts {
        /// 途中に一致する綴り。
        spelling: String,
        /// 途中に一致する綴りのかな。
        kana: String,
    },
    /// ファイルの行に、かなの列がない。
    #[error("綴りとかなを、タブで区切る必要がある")]
    MissingColumn,
    /// ファイルの行が、変換の後に残す綴りを持つ。
    #[error("3 列目の、変換の後に残す綴り「{0}」に対応しない")]
    UnsupportedNextInput(String),
}

impl CustomRule {
    /// 割り当てを作る。
    ///
    /// 綴りの全角の文字は半角に、かなのカタカナはひらがなに直す。
    ///
    /// # Errors
    ///
    /// 綴りまたはかなが空である場合、長すぎる場合、使えない文字を含む場合にエラーを返す。
    pub fn new(spelling: &str, kana: &str) -> Result<Self, RuleError> {
        let spelling: String = spelling.trim().chars().map(half_width).collect();
        let kana = kana::to_hiragana(&kana::to_full_width_katakana(kana.trim()));
        if spelling.is_empty() {
            return Err(RuleError::MissingSpelling);
        }
        // 大文字は、英字入力を始める。
        let is_usable =
            |character: char| character.is_ascii_graphic() && !character.is_ascii_uppercase();
        if let Some(character) = spelling.chars().find(|&character| !is_usable(character)) {
            return Err(RuleError::UnusableSpelling(character));
        }
        if kana.is_empty() {
            return Err(RuleError::MissingKana);
        }
        if let Some(character) = kana.chars().find(|&character| !is_typed(character)) {
            return Err(RuleError::UnusableKana(character));
        }
        if spelling.chars().count() > MAX_LENGTH {
            return Err(RuleError::LongSpelling);
        }
        if kana.chars().count() > MAX_LENGTH {
            return Err(RuleError::LongKana);
        }
        Ok(Self { spelling, kana })
    }

    /// 綴りを返す。
    #[must_use]
    pub fn spelling(&self) -> &str {
        &self.spelling
    }

    /// 綴りに割り当てたかなを返す。
    #[must_use]
    pub fn kana(&self) -> &str {
        &self.kana
    }

    /// 同じ綴りの、既定のかなを返す。
    #[must_use]
    pub fn default_kana(&self) -> Option<String> {
        default_kana(&self.spelling)
    }

    /// 追加しなくても、入力の後に綴り `next` が残り、同じかなになるかどうかを返す。
    fn is_default(&self, next: &str) -> bool {
        let mut kana = String::new();
        let mut pending = String::new();
        for character in self.spelling.chars() {
            let step = DEFAULT.advance(&pending, character);
            kana.extend(step.converted.into_iter().map(|converted| converted.kana));
            pending = step.pending;
        }
        if next.is_empty() {
            let rest = DEFAULT.finish(&pending).into_iter();
            kana.extend(rest.map(|converted| converted.kana));
            pending.clear();
        }
        displayed(&kana) == self.kana && pending == next
    }
}

/// 既定の表記の設定で表示する文字列を返す。
fn displayed(kana: &str) -> String {
    let style = TextStyle::default();
    kana.chars()
        .map(|character| style.apply(character))
        .collect()
}

/// 既定の割り当てで、綴りがすぐに表すかなを返す。
fn default_kana(spelling: &str) -> Option<String> {
    SYMBOLS
        .contains(&spelling)
        .then(|| displayed(spelling))
        .or_else(|| Some(DEFAULT.0.rules.get(spelling)?.kana.clone()))
}

/// 読み込めないファイルの行。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LineError {
    /// 行の番号。1 から始まる。
    pub line: usize,
    /// 行の最初の列。長い場合は、先頭の部分だけを持つ。
    pub spelling: String,
    /// 読み込めない理由。
    pub error: RuleError,
}

impl fmt::Display for LineError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} 行目「{}」: {}",
            self.line, self.spelling, self.error
        )
    }
}

/// ファイルを読み込んだ結果。
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Import {
    /// 追加した割り当ての数。
    pub added: usize,
    /// 追加済みの割り当ての数。
    pub registered: usize,
    /// 既定の割り当てと同じ行の数。
    pub defaults: usize,
    /// 読み込めない行。
    pub errors: Vec<LineError>,
}

/// 保存したファイルの、使えない行。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct UnusableLine {
    text: String,
    error: RuleError,
}

impl UnusableLine {
    /// 行の内容を返す。
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// 綴りの列を返す。長い場合は、先頭の部分だけを返す。
    #[must_use]
    pub fn spelling(&self) -> String {
        column(&self.text, 0)
    }

    /// かなの列を返す。長い場合は、先頭の部分だけを返す。列がない場合は、空の文字列を返す。
    #[must_use]
    pub fn kana(&self) -> String {
        column(&self.text, 1)
    }

    /// 使えない理由を返す。
    #[must_use]
    pub const fn error(&self) -> &RuleError {
        &self.error
    }
}

/// 行の `index` 番目の列を、綴りとかなの長さの上限まで返す。
fn column(line: &str, index: usize) -> String {
    let column = line.split('\t').nth(index).unwrap_or_default();
    match column.char_indices().nth(MAX_LENGTH) {
        Some((end, _)) => format!("{}…", &column[..end]),
        None => column.to_owned(),
    }
}

/// 空の行と注釈の行を除く、行の番号と内容を返す。番号は 0 から始まる。
fn rule_lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let is_comment = |line: &str| line.starts_with(COMMENT_MARK) && !line.contains('\t');
    text.trim_start_matches('\u{FEFF}')
        .lines()
        .enumerate()
        .filter(move |(_, line)| !line.trim().is_empty() && !is_comment(line))
}

/// 読み込める行の扱い。
enum Line {
    /// 割り当てを追加した。
    Added,
    /// 追加済みの割り当てと同じである。
    Registered,
    /// 既定の割り当てと同じである。
    Default,
}

/// 追加した割り当ての一覧。
///
/// 既定の割り当てより優先する。綴りの重なりがなく、どの綴りも、別の綴りの途中に一致しない。
///
/// 保存したファイルから読む場合は、使えない行を捨てずに、割り当てと別に保持する。書き込む時は、
/// 割り当ての後に同じ内容で残す。割り当てを変えると、使えない行をもう一度調べる。
///
/// ```
/// use kasane_engine::romaji::CustomRules;
///
/// # fn main() -> Result<(), std::convert::Infallible> {
/// let mut rules: CustomRules = "la\tら\nla\tらあ\n".parse()?;
/// assert_eq!(rules.unusable()[0].kana(), "らあ");
/// assert_eq!(rules.to_string(), "la\tら\nla\tらあ\n");
///
/// // 矛盾する割り当てがなくなると、残した行を使う。
/// rules.remove("la");
/// assert_eq!(rules.rules()[0].kana(), "らあ");
/// assert!(rules.unusable().is_empty());
/// # Ok(())
/// # }
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct CustomRules {
    rules: Vec<CustomRule>,
    unusable: Vec<UnusableLine>,
}

impl CustomRules {
    /// 割り当てを、追加した順に返す。
    #[must_use]
    pub fn rules(&self) -> &[CustomRule] {
        &self.rules
    }

    /// 保存したファイルの、使えない行を返す。
    #[must_use]
    pub fn unusable(&self) -> &[UnusableLine] {
        &self.unusable
    }

    /// 割り当てを追加する。
    ///
    /// # Errors
    ///
    /// 次のいずれかに該当する場合に、変更せずにエラーを返す。
    ///
    /// - 既定の割り当てと同じである。
    /// - 同じ綴りを追加済みである。
    /// - 綴りの途中が、別の割り当てに一致する。
    /// - 別の割り当ての綴りの途中に一致する。
    pub fn add(&mut self, rule: CustomRule) -> Result<(), RuleError> {
        self.insert(rule)?;
        self.review_unusable();
        Ok(())
    }

    /// 割り当てを追加する。使えない行は調べない。
    fn insert(&mut self, rule: CustomRule) -> Result<(), RuleError> {
        self.check(&rule)?;
        self.rules.push(rule);
        Ok(())
    }

    /// 使えない行をもう一度調べる。使える行を割り当てに移し、残りの行の理由を更新する。
    fn review_unusable(&mut self) {
        for line in std::mem::take(&mut self.unusable) {
            self.read_line(line.text);
        }
    }

    /// 保存したファイルの行を読む。使えない行を残す。
    fn read_line(&mut self, text: String) {
        if let Err(error) = self.import_line(&text) {
            self.unusable.push(UnusableLine { text, error });
        }
    }

    /// 綴りが `spelling` である割り当てを、同じ位置で `rule` に置き換える。割り当てがない場合は
    /// 追加する。
    ///
    /// # Errors
    ///
    /// [`Self::add`] と同じ場合に、変更せずにエラーを返す。
    pub fn replace(&mut self, spelling: &str, rule: CustomRule) -> Result<(), RuleError> {
        let mut changed = self.clone();
        changed.rules.retain(|rule| rule.spelling != spelling);
        changed.check(&rule)?;
        match self.rules.iter_mut().find(|old| old.spelling == spelling) {
            Some(old) => *old = rule,
            None => self.rules.push(rule),
        }
        self.review_unusable();
        Ok(())
    }

    /// 綴りが `spelling` である割り当てを削除する。
    pub fn remove(&mut self, spelling: &str) {
        self.rules.retain(|rule| rule.spelling != spelling);
        self.review_unusable();
    }

    /// 内容が `text` である、使えない行を削除する。
    pub fn remove_unusable(&mut self, text: &str) {
        self.unusable.retain(|line| line.text != text);
    }

    /// 既定の割り当てに、追加した割り当てを加える。
    #[must_use]
    pub fn table(&self) -> Table {
        if self.rules.is_empty() {
            return Table::default();
        }
        let mut rules = DEFAULT.0.rules.clone();
        rules.extend(self.rules.iter().map(|rule| {
            let assignment = Assignment {
                kana: rule.kana.clone(),
                is_custom: true,
            };
            (rule.spelling.clone(), assignment)
        }));
        Table::from_rules(rules)
    }

    /// タブ区切りの文字列から、割り当てを追加する。追加できない行を飛ばす。
    ///
    /// 空の行と、「#」で始まりタブを含まない行は無視する。4 列目より後の列は使わない。
    ///
    /// ```
    /// use kasane_engine::romaji::CustomRules;
    ///
    /// let mut rules = CustomRules::default();
    /// let import = rules.import("la\tら\nkax\tかっ\n");
    /// assert_eq!(import.added, 1);
    /// assert_eq!(
    ///     import.errors[0].to_string(),
    ///     "2 行目「kax」: 途中の「ka」が先に「か」になるため、入力できない"
    /// );
    /// ```
    pub fn import(&mut self, text: &str) -> Import {
        let mut import = Import::default();
        for (index, line) in rule_lines(text) {
            match self.import_line(line) {
                Ok(Line::Added) => import.added += 1,
                Ok(Line::Registered) => import.registered += 1,
                Ok(Line::Default) => import.defaults += 1,
                Err(error) => import.errors.push(LineError {
                    line: index + 1,
                    spelling: column(line, 0),
                    error,
                }),
            }
        }
        self.review_unusable();
        import
    }

    fn import_line(&mut self, line: &str) -> Result<Line, RuleError> {
        let mut columns = line.split('\t');
        let spelling = columns.next().unwrap_or_default();
        let kana = columns.next().ok_or(RuleError::MissingColumn)?;
        let next = columns.next().unwrap_or_default().trim();
        let rule = CustomRule::new(spelling, kana)?;
        if rule.is_default(next) {
            return Ok(Line::Default);
        }
        if !next.is_empty() {
            return Err(RuleError::UnsupportedNextInput(next.to_owned()));
        }
        if self.rules.contains(&rule) {
            return Ok(Line::Registered);
        }
        self.insert(rule).map(|()| Line::Added)
    }

    fn find(&self, spelling: &str) -> Option<&CustomRule> {
        self.rules.iter().find(|rule| rule.spelling == spelling)
    }

    /// 割り当てを追加できるかどうかを調べる。
    fn check(&self, rule: &CustomRule) -> Result<(), RuleError> {
        if let Some(registered) = self.find(&rule.spelling) {
            return Err(RuleError::Registered(registered.kana.clone()));
        }
        if rule.is_default("") {
            return Err(RuleError::SameAsDefault);
        }
        let interrupted = (1..rule.spelling.len())
            .map(|end| &rule.spelling[..end])
            // 「n」は、次の文字を待ってから「ん」になる。
            .filter(|start| !DEFAULT.0.prefixes.contains(*start))
            .find_map(|start| {
                let custom = self.find(start).map(|rule| rule.kana.clone());
                Some((start, custom.or_else(|| default_kana(start))?))
            });
        if let Some((spelling, kana)) = interrupted {
            return Err(RuleError::Interrupted {
                spelling: spelling.to_owned(),
                kana,
            });
        }
        let customs = self.rules.iter().map(|rule| (&rule.spelling, &rule.kana));
        let defaults = DEFAULT.0.rules.iter();
        let defaults = defaults.map(|(spelling, assignment)| (spelling, &assignment.kana));
        let interrupts = customs.chain(defaults).find(|(spelling, _)| {
            spelling.len() > rule.spelling.len() && spelling.starts_with(&rule.spelling)
        });
        match interrupts {
            Some((spelling, kana)) => Err(RuleError::Interrupts {
                spelling: spelling.clone(),
                kana: kana.clone(),
            }),
            None => Ok(()),
        }
    }
}

impl fmt::Display for CustomRules {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for rule in &self.rules {
            writeln!(formatter, "{}\t{}", rule.spelling, rule.kana)?;
        }
        for line in &self.unusable {
            writeln!(formatter, "{}", line.text)?;
        }
        Ok(())
    }
}

impl FromStr for CustomRules {
    type Err = std::convert::Infallible;

    /// 保存したファイルの内容を読む。使えない行を残し、空の行と注釈の行を無視する。
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut rules = Self::default();
        for (_, line) in rule_lines(text) {
            rules.read_line(line.to_owned());
        }
        Ok(rules)
    }
}

#[cfg(test)]
mod tests {
    use super::{super::tests::type_with, *};

    fn rule(spelling: &str, kana: &str) -> CustomRule {
        CustomRule::new(spelling, kana).unwrap()
    }

    fn rules(list: &[(&str, &str)]) -> CustomRules {
        let mut rules = CustomRules::default();
        for (spelling, kana) in list {
            rules.add(rule(spelling, kana)).unwrap();
        }
        rules
    }

    #[test]
    fn prefers_added_rules() {
        let table = rules(&[("la", "ら"), (";", "っ"), ("kz", "かん"), ("zh", "ずう")]).table();
        for (typed, kana, pending) in [
            ("lala", "らら", ""),
            ("kz;ta", "かんった", ""),
            ("zhzj", "ずう↓", ""),
            // ほかの綴りは、既定の割り当てのままである。
            ("lilyakakka", "ぃゃかっか", ""),
            ("kan", "か", "n"),
        ] {
            let expected = (kana.to_owned(), pending.to_owned());
            assert_eq!(type_with(&table, typed), expected);
        }
        assert_eq!(CustomRules::default().table(), Table::default());
    }

    #[test]
    fn converts_the_known_part_of_an_unfinished_addition() {
        // 追加した綴りを待つ間に別の文字を入力すると、追加がない時と同じ結果になる。
        let table = rules(&[("nka", "んか!"), ("kkz", "きんぞ"), (";a", "ぁ")]).table();
        for typed in ["kanki", "kanko", "kkya", "nyk", ";k", "kana"] {
            assert_eq!(type_with(&table, typed), type_with(&DEFAULT, typed));
        }
        assert_eq!(type_with(&table, "nk").1, "nk");
        let finished = table.finish("nk").into_iter();
        let finished: Vec<String> = finished.map(|converted| converted.kana).collect();
        assert_eq!(finished, ["ん", "k"]);
        assert_eq!(type_with(&table, "nka;a").0, "んか!ぁ");
    }

    #[test]
    fn normalizes_a_rule() {
        assert_eq!(rule(" ｖａ ", "ヴァ"), rule("va", "ゔぁ"));
        assert_eq!(rule("vv", "ｳﾞ").kana(), "ゔ");
        assert_eq!(rule("la", "ら").default_kana().as_deref(), Some("ぁ"));
        assert_eq!(rule(",", "，").default_kana().as_deref(), Some("、"));
        assert_eq!(rule("kz", "かん").default_kana(), None);
    }

    #[test]
    fn explains_an_unusable_rule() {
        let long = "k".repeat(MAX_LENGTH + 1);
        let long_kana = "か".repeat(MAX_LENGTH + 1);
        for (spelling, kana, error) in [
            ("", "ら", RuleError::MissingSpelling),
            ("la", " ", RuleError::MissingKana),
            ("La", "ら", RuleError::UnusableSpelling('L')),
            ("l a", "ら", RuleError::UnusableSpelling(' ')),
            ("ら", "ら", RuleError::UnusableSpelling('ら')),
            ("la", "羅", RuleError::UnusableKana('羅')),
            ("la", "ら\tら", RuleError::UnusableKana('\t')),
            (&long, "ら", RuleError::LongSpelling),
            ("la", &long_kana, RuleError::LongKana),
        ] {
            assert_eq!(CustomRule::new(spelling, kana), Err(error));
        }
    }

    #[test]
    fn rejects_a_conflicting_spelling() {
        let mut rules = rules(&[("la", "ら"), ("qqq", "く")]);
        let interrupted = |spelling: &str, kana: &str| RuleError::Interrupted {
            spelling: spelling.to_owned(),
            kana: kana.to_owned(),
        };
        let interrupts = |spelling: &str, kana: &str| RuleError::Interrupts {
            spelling: spelling.to_owned(),
            kana: kana.to_owned(),
        };
        let before = rules.clone();
        for (spelling, kana, error) in [
            ("ki", "き", RuleError::SameAsDefault),
            ("n", "ん", RuleError::SameAsDefault),
            (".", "。", RuleError::SameAsDefault),
            ("la", "らあ", RuleError::Registered("ら".to_owned())),
            ("kax", "かっ", interrupted("ka", "か")),
            ("lak", "らく", interrupted("la", "ら")),
            (",a", "ぁ", interrupted(",", "、")),
            ("ky", "きゅう", interrupts("kya", "きゃ")),
            ("qq", "くく", interrupts("qqq", "く")),
        ] {
            assert_eq!(rules.add(rule(spelling, kana)), Err(error), "{spelling}");
        }
        assert_eq!(rules, before);
    }

    #[test]
    fn replaces_a_rule_at_the_same_position() {
        let mut rules = rules(&[("la", "ら"), ("li", "り")]);
        // 置き換える割り当てとの矛盾は調べない。
        rules.replace("la", rule("lar", "らあ")).unwrap_err();
        rules.replace("la", rule("la", "らあ")).unwrap();
        assert_eq!(rules.rules(), [rule("la", "らあ"), rule("li", "り")]);
        assert!(rules.replace("la", rule("li", "りい")).is_err());
        assert_eq!(rules.rules()[0], rule("la", "らあ"));
        rules.remove("la");
        assert_eq!(rules.rules(), [rule("li", "り")]);
    }

    #[test]
    fn keeps_the_unusable_lines_of_a_saved_file() {
        let text = "kax\tかっ\tk\nla\tら\nla\tらあ\n\tり\nx\n";
        let mut rules: CustomRules = text.parse().unwrap();
        assert_eq!(rules.rules(), [rule("la", "ら")]);
        let lines = |rules: &CustomRules| -> Vec<(String, String, String)> {
            let lines = rules.unusable().iter();
            lines
                .map(|line| (line.spelling(), line.kana(), line.error().to_string()))
                .collect()
        };
        let line = |spelling: &str, kana: &str, error: &str| {
            (spelling.to_owned(), kana.to_owned(), error.to_owned())
        };
        let missing_column = "綴りとかなを、タブで区切る必要がある";
        let next_input = "3 列目の、変換の後に残す綴り「k」に対応しない";
        assert_eq!(
            lines(&rules),
            [
                line("kax", "かっ", next_input),
                line("la", "らあ", "同じ綴りを「ら」に割り当て済みである"),
                line("", "り", "綴りを入力する必要がある"),
                line("x", "", missing_column),
            ]
        );
        // 使えない行は、書き込んだ後も同じ内容で残る。
        rules.add(rule("li", "り")).unwrap();
        let saved = "la\tら\nli\tり\nkax\tかっ\tk\nla\tらあ\n\tり\nx\n";
        assert_eq!(rules.to_string(), saved);
        assert_eq!(saved.parse(), Ok(rules.clone()));

        rules.remove_unusable("\tり");
        // 割り当ての置き換えは、使えない行の影響を受けない。
        rules.replace("la", rule("la", "らー")).unwrap();
        assert_eq!(lines(&rules)[1].2, "同じ綴りを「らー」に割り当て済みである");
        // 矛盾する割り当てがなくなると、残した行を使う。
        rules.remove("la");
        assert_eq!(rules.rules(), [rule("li", "り"), rule("la", "らあ")]);
        assert_eq!(rules.to_string(), "li\tり\nla\tらあ\nkax\tかっ\tk\nx\n");
        assert_eq!(rules.to_string().parse(), Ok(rules));
    }

    #[test]
    fn imports_tables_of_other_input_methods() {
        let mut rules = rules(&[("li", "り")]);
        let text = "\u{FEFF}# 注釈\r\n\
            a\tあ\r\n\
            va\tヴぁ\r\n\
            tt\tっ\tt\r\n\
            n\tん\r\n\
            -\tー\r\n\
            ~\t〜\r\n\
            \r\n\
            la\tら\r\n\
            li\tり\r\n\
            li\tりい\r\n\
            #\t＃＃\r\n\
            kax\tかっ\r\n\
            kw\tく\tw\r\n\
            la\r\n\
            abcdefghijklmnopqrstu\r\n";
        let import = rules.import(text);
        assert_eq!(rules.to_string(), "li\tり\nla\tら\n#\t＃＃\n");
        assert_eq!(
            (import.added, import.registered, import.defaults),
            (2, 1, 6)
        );
        let errors: Vec<String> = import.errors.iter().map(ToString::to_string).collect();
        assert_eq!(
            errors,
            [
                "11 行目「li」: 同じ綴りを「り」に割り当て済みである",
                "13 行目「kax」: 途中の「ka」が先に「か」になるため、入力できない",
                "14 行目「kw」: 3 列目の、変換の後に残す綴り「w」に対応しない",
                "15 行目「la」: 綴りとかなを、タブで区切る必要がある",
                "16 行目「abcdefghijklmnop…」: 綴りとかなを、タブで区切る必要がある",
            ]
        );
        // 書き出した内容は、同じ一覧に戻る。
        let mut copy = CustomRules::default();
        assert_eq!(copy.import(&rules.to_string()).added, 3);
        assert_eq!(copy, rules);
    }
}
