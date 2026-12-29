//! 品詞の一覧と、品詞に対する規則。

use anyhow::{Context as _, Result, bail};
use kasane_engine::dictionary::{PosId, SpecialPos};
use regex::Regex;

/// 品詞の一覧。添字が品詞の番号である。
#[derive(Debug)]
pub(crate) struct PosList(Vec<String>);

impl PosList {
    /// `id.def` の内容を読む。各行は番号と品詞の組である。
    pub(crate) fn parse(text: &str) -> Result<Self> {
        let mut names = Vec::new();
        for (index, line) in text.lines().enumerate() {
            let (id, name) = line
                .split_once(' ')
                .with_context(|| format!("品詞の行を読み取れない: {line}"))?;
            if id.parse() != Ok(index) {
                bail!("品詞の番号が連続していない: {line}");
            }
            names.push(name.to_owned());
        }
        Ok(Self(names))
    }

    pub(crate) const fn len(&self) -> usize {
        self.0.len()
    }

    /// 品詞の番号と名前を返す。
    pub(crate) fn iter(&self) -> impl Iterator<Item = (PosId, &str)> {
        (0..).map(PosId::new).zip(self.0.iter().map(String::as_str))
    }

    /// 名前が `prefix` で始まる最初の品詞を返す。
    fn find(&self, prefix: &str) -> Result<PosId> {
        self.iter()
            .find_map(|(id, name)| name.starts_with(prefix).then_some(id))
            .with_context(|| format!("品詞が見つからない: {prefix}"))
    }

    /// 辞書にない単語へ割り当てる品詞を返す。
    pub(crate) fn special(&self) -> Result<SpecialPos> {
        Ok(SpecialPos {
            noun: self.find("名詞,一般,*,*,*,*,*")?,
            proper_noun: self.find("名詞,固有名詞,一般,*,*,*,*")?,
            family_name: self.find("名詞,固有名詞,人名,姓,*,*,*")?,
            given_name: self.find("名詞,固有名詞,人名,名,*,*,*")?,
            place: self.find("名詞,固有名詞,地域,一般,*,*,*")?,
            organization: self.find("名詞,固有名詞,組織,*,*,*,*")?,
            verbal_noun: self.find("名詞,サ変接続,*,*,*,*,*")?,
            adverb: self.find("副詞,一般,*,*,*,*,*")?,
            number: self.find("名詞,数,アラビア数字")?,
            symbol: self.find("記号,一般,*,*,*,*,*")?,
            period: self.find("記号,句点,*,*,*,*,。")?,
            comma: self.find("記号,読点,*,*,*,*,、")?,
            open_bracket: self.find("記号,括弧開,*,*,*,*,*")?,
            close_bracket: self.find("記号,括弧閉,*,*,*,*,*")?,
        })
    }
}

/// 規則ファイルの、内容のある行を返す。
fn rule_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
}

/// 規則の `*` は、コンマを除く 1 文字以上に一致する。
fn wildcard_to_regex(pattern: &str) -> String {
    pattern.replace('*', "[^,]+")
}

/// 2 つの品詞の間が文節の境界かどうかを決める規則。
#[derive(Debug)]
struct BoundaryRule {
    /// 左側の品詞が一致するかどうか。添字は品詞の番号である。
    left: Vec<bool>,
    right: Vec<bool>,
    is_boundary: bool,
}

/// 文節の境界の規則。
#[derive(Debug)]
pub(crate) struct BoundaryRules(Vec<BoundaryRule>);

impl BoundaryRules {
    /// `segmenter.def` の内容を読む。
    pub(crate) fn parse(text: &str, list: &PosList) -> Result<Self> {
        let matches = |pattern: &str| -> Result<Vec<bool>> {
            if pattern == "*" {
                return Ok(vec![true; list.len()]);
            }
            let pattern = pattern.trim_start_matches('^');
            let regex = Regex::new(&format!("^(?:{})", wildcard_to_regex(pattern)))?;
            Ok(list.iter().map(|(_, name)| regex.is_match(name)).collect())
        };
        rule_lines(text)
            .map(|line| {
                let fields: Vec<&str> = line.split_whitespace().collect();
                let [left, right, result] = fields.as_slice() else {
                    bail!("文節の規則を読み取れない: {line}");
                };
                Ok(BoundaryRule {
                    left: matches(left)?,
                    right: matches(right)?,
                    is_boundary: result.eq_ignore_ascii_case("true"),
                })
            })
            .collect::<Result<_>>()
            .map(Self)
    }

    /// 最初に一致した規則の結果を返す。どの規則にも一致しない場合は境界とする。
    pub(crate) fn is_boundary(&self, left: PosId, right: PosId) -> bool {
        self.0
            .iter()
            .find(|rule| rule.left[left.index()] && rule.right[right.index()])
            .is_none_or(|rule| rule.is_boundary)
    }
}

/// 文節の先頭または末尾に置く時のコストの規則。
#[derive(Debug, Default)]
pub(crate) struct PenaltyRules {
    prefix: Vec<(Regex, i16)>,
    suffix: Vec<(Regex, i16)>,
}

impl PenaltyRules {
    /// `boundary.def` の内容を読む。
    pub(crate) fn parse(text: &str) -> Result<Self> {
        let mut rules = Self::default();
        for line in rule_lines(text) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let [label, pattern, cost] = fields.as_slice() else {
                bail!("コストの規則を読み取れない: {line}");
            };
            let end = if pattern.ends_with(',') {
                ""
            } else {
                "(?:,|$)"
            };
            let regex = Regex::new(&format!("^{}{end}", wildcard_to_regex(pattern)))?;
            let list = match *label {
                "PREFIX" => &mut rules.prefix,
                "SUFFIX" => &mut rules.suffix,
                _ => bail!("コストの規則の種類が不明である: {line}"),
            };
            list.push((regex, cost.parse()?));
        }
        Ok(rules)
    }

    /// 先頭に置く時と末尾に置く時のコストを返す。
    pub(crate) fn costs(&self, name: &str) -> (i16, i16) {
        let cost = |rules: &[(Regex, i16)]| {
            rules
                .iter()
                .find_map(|(regex, cost)| regex.is_match(name).then_some(*cost))
                .unwrap_or(0)
        };
        (cost(&self.prefix), cost(&self.suffix))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "0 BOS/EOS,*,*,*,*,*,*\n1 名詞,一般,*,*,*,*,*\n2 助詞,格助詞,一般,*,*,*,が\n3 名詞,接尾,一般,*,*,*,*";

    #[test]
    fn applies_the_first_matching_boundary_rule() {
        let list = PosList::parse(LIST).unwrap();
        let rules = "# 注釈\n^名詞,接尾 ^名詞,接尾 true\n* ^(助詞|名詞,接尾) false\n";
        let rules = BoundaryRules::parse(rules, &list).unwrap();
        let is_boundary = |left, right| rules.is_boundary(PosId::new(left), PosId::new(right));
        assert!(!is_boundary(1, 2));
        assert!(!is_boundary(1, 3));
        assert!(is_boundary(3, 3));
        assert!(is_boundary(2, 1));
    }

    #[test]
    fn matches_whole_fields_of_a_penalty_rule() {
        let rules = "PREFIX 名詞,接尾, 5\nPREFIX 名詞 3\nSUFFIX 助詞,*,一般 7\n";
        let rules = PenaltyRules::parse(rules).unwrap();
        assert_eq!(rules.costs("名詞,接尾,一般,*,*,*,*"), (5, 0));
        assert_eq!(rules.costs("名詞,一般,*,*,*,*,*"), (3, 0));
        assert_eq!(rules.costs("助詞,格助詞,一般,*,*,*,が"), (0, 7));
        assert_eq!(rules.costs("名詞的,一般"), (0, 0));
    }

    #[test]
    fn rejects_a_gap_in_the_pos_list() {
        assert!(PosList::parse("0 BOS/EOS\n2 名詞").is_err());
    }
}
