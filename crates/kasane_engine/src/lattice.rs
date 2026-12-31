//! 単語の候補を並べたラティスと、最小コストの経路の探索。
//!
//! 探索は 2 段階である。前向きの Viterbi 探索が、各単語までの最小コストを求める。
//! 後ろ向きの A* 探索が、最小コストを使って、コストの小さい順に経路を列挙する。

use std::{
    cmp::Reverse,
    collections::{BinaryHeap, HashMap, HashSet},
    ops::Range,
};

use crate::{
    dictionary::{Dictionary, PosId, Word},
    kana, numeral,
    user_dictionary::is_typed,
};

/// 辞書にない 1 文字のコスト。辞書の単語を必ず優先する大きさである。
pub(crate) const UNKNOWN_CHARACTER_COST: i32 = 30_000;
/// 英字の連続のコスト。
const LATIN_COST: i32 = 3_000;
/// 数字の連続のコスト。
const NUMBER_COST: i32 = 1_000;
/// 数の読み方から作る算用数字のコスト。漢数字の表記を優先する大きさである。言語モデルは、
/// 文脈に応じて算用数字を選べる。
const SPOKEN_NUMBER_COST: i32 = 9_000;
/// 句読点と括弧のコスト。表記が 1 通りであるため、他の経路との比較に影響しない。
const PUNCTUATION_COST: i32 = 500;

/// A* 探索で展開する状態の数の上限。候補の重複が多い読みでも、応答時間を抑える。
const MAX_EXPANSIONS: usize = 4_096;

/// 辞書の外から加える単語。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ExtraWord {
    pub(crate) left: PosId,
    pub(crate) right: PosId,
    pub(crate) cost: i32,
    pub(crate) surface: String,
    /// ユーザーが登録または選択した単語かどうか。
    pub(crate) is_preferred: bool,
}

/// 辞書の外から加える単語の検索。
pub(crate) trait ExtraWords {
    /// 読みの最大の文字数を返す。
    fn max_reading_length(&self) -> usize;

    /// 読みが完全に一致する単語を返す。
    fn lookup(&self, reading: &str) -> Vec<ExtraWord>;
}

/// 辞書の外の単語を使わないことを表す。
pub(crate) struct NoExtraWords;

impl ExtraWords for NoExtraWords {
    fn max_reading_length(&self) -> usize {
        0
    }

    fn lookup(&self, _: &str) -> Vec<ExtraWord> {
        Vec::new()
    }
}

#[derive(Clone, Debug)]
enum Surface {
    Dictionary(Word),
    Text(String),
}

#[derive(Clone, Debug)]
struct Node {
    /// 読みの中の範囲(バイト)。
    range: Range<usize>,
    left: PosId,
    right: PosId,
    cost: i32,
    surface: Surface,
    is_preferred: bool,
}

impl Node {
    fn extra(range: Range<usize>, word: ExtraWord) -> Self {
        Self {
            range,
            left: word.left,
            right: word.right,
            cost: word.cost,
            surface: Surface::Text(word.surface),
            is_preferred: word.is_preferred,
        }
    }
}

/// 経路の中の単語。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PathWord {
    /// 読みの中の範囲(バイト)。
    pub(crate) range: Range<usize>,
    pub(crate) left: PosId,
    pub(crate) right: PosId,
    pub(crate) surface: String,
    pub(crate) is_preferred: bool,
}

/// 読みの全体に対応する単語の列。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Path {
    pub(crate) words: Vec<PathWord>,
    pub(crate) cost: i32,
}

impl Path {
    pub(crate) fn surface(&self) -> String {
        self.words
            .iter()
            .map(|word| word.surface.as_str())
            .collect()
    }

    /// 表記の中で、ユーザーが登録または選択した単語の範囲(バイト)を返す。
    pub(crate) fn preferred_ranges(&self) -> Vec<Range<usize>> {
        let mut end = 0;
        self.words
            .iter()
            .filter_map(|word| {
                let start = end;
                end += word.surface.len();
                word.is_preferred.then_some(start..end)
            })
            .collect()
    }
}

/// 読みの前後にある単語の品詞。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Surroundings {
    /// 直前の単語の右文脈 ID。
    pub(crate) before: PosId,
    /// 直後の単語の左文脈 ID。
    pub(crate) after: PosId,
    /// 読みの先頭が文の途中にあるかどうか。文の途中では、文頭のコストを加えない。
    pub(crate) continues: bool,
}

impl Surroundings {
    /// 前後に単語がない、独立した文を表す。
    pub(crate) const SENTENCE: Self = Self {
        before: PosId::BOUNDARY,
        after: PosId::BOUNDARY,
        continues: false,
    };
}

/// 表記が満たす条件。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Constraint<'a> {
    /// 表記の先頭に必要な文字列。
    pub(crate) prefix: &'a str,
    /// 表記の全体が `prefix` に一致する必要があるかどうか。
    pub(crate) is_complete: bool,
}

impl Constraint<'_> {
    /// `matched` バイトまで一致した表記に `surface` を続けた時の、一致した長さを返す。
    /// 条件を満たさない場合は `None` を返す。
    fn advance(self, matched: usize, surface: &str) -> Option<usize> {
        let rest = &self.prefix[matched..];
        if rest.starts_with(surface) {
            Some(matched + surface.len())
        } else if !self.is_complete
            && surface
                .strip_prefix(rest)
                .is_some_and(|rest| !rest.starts_with(modifies_previous_character))
        {
            Some(self.prefix.len())
        } else {
            None
        }
    }
}

/// 直前の文字と合わせて 1 つの文字に見える符号かどうかを返す。「1」と「1️⃣」のような、異なる
/// 文字を区別するために使う。
const fn modifies_previous_character(character: char) -> bool {
    matches!(
        character,
        '\u{200D}'
            | '\u{20E3}'
            | '\u{3099}'
            | '\u{309A}'
            | '\u{FE00}'..='\u{FE0F}'
            | '\u{1F3FB}'..='\u{1F3FF}'
            | '\u{E0100}'..='\u{E01EF}'
    )
}

/// 読みに対応する単語の候補。
#[derive(Debug)]
pub(crate) struct Lattice<'a> {
    dictionary: &'a Dictionary,
    reading: &'a str,
    /// 開始位置(バイト)ごとの単語。
    nodes: Vec<Vec<Node>>,
}

impl<'a> Lattice<'a> {
    pub(crate) fn new(
        dictionary: &'a Dictionary,
        extra: &impl ExtraWords,
        reading: &'a str,
    ) -> Self {
        let mut lattice = Self {
            dictionary,
            reading,
            nodes: vec![Vec::new(); reading.len()],
        };
        for (start, _) in reading.char_indices() {
            lattice.add_dictionary_words(start);
            lattice.add_extra_words(start, extra);
            lattice.add_unknown_words(start);
            lattice.add_spoken_numbers(start);
        }
        lattice
    }

    /// 表記の `text` に、`words` の単語を並べる。単語の表記には、読みを入れる。
    ///
    /// 数字、英字、記号は、表記と読みが同じであるため、`words` に含めない。
    pub(crate) fn from_words(
        dictionary: &'a Dictionary,
        text: &'a str,
        words: impl IntoIterator<Item = (Range<usize>, ExtraWord)>,
    ) -> Self {
        let mut lattice = Self {
            dictionary,
            reading: text,
            nodes: vec![Vec::new(); text.len()],
        };
        for (range, word) in words {
            lattice.nodes[range.start].push(Node::extra(range, word));
        }
        for (start, first) in text.char_indices() {
            if is_typed(first) && !kana::is_hiragana(first) {
                lattice.add_unknown_words(start);
            }
        }
        lattice
    }

    fn add_dictionary_words(&mut self, start: usize) {
        let mut cursor = self.dictionary.start();
        for (index, character) in self.reading[start..].char_indices() {
            let Some(next) = self.dictionary.advance(cursor, character) else {
                break;
            };
            cursor = next;
            let range = start..start + index + character.len_utf8();
            self.nodes[start].extend(self.dictionary.words(cursor).map(|word| Node {
                range: range.clone(),
                left: word.left,
                right: word.right,
                cost: i32::from(word.cost),
                surface: Surface::Dictionary(word),
                is_preferred: false,
            }));
        }
    }

    fn add_extra_words(&mut self, start: usize, extra: &impl ExtraWords) {
        let text = &self.reading[start..];
        for (index, character) in text.char_indices().take(extra.max_reading_length()) {
            let end = index + character.len_utf8();
            for word in extra.lookup(&text[..end]) {
                self.nodes[start].push(Node::extra(start..start + end, word));
            }
        }
    }

    /// 辞書にない文字列を加える。どの読みにも、少なくとも 1 つの経路ができる。
    fn add_unknown_words(&mut self, start: usize) {
        let special = self.dictionary.special_pos();
        let text = &self.reading[start..];
        let Some(first) = text.chars().next() else {
            return;
        };
        let (id, cost) = match first {
            '。' | '．' | '！' | '？' | '!' | '?' => (special.period, PUNCTUATION_COST),
            '、' | '，' => (special.comma, PUNCTUATION_COST),
            '「' | '『' | '（' | '(' | '［' | '｛' => (special.open_bracket, PUNCTUATION_COST),
            '」' | '』' | '）' | ')' | '］' | '｝' => {
                (special.close_bracket, PUNCTUATION_COST)
            }
            _ if kana::is_hiragana(first) => (special.noun, UNKNOWN_CHARACTER_COST),
            _ if is_digit(first) => (special.number, NUMBER_COST),
            _ if first.is_alphanumeric() => (special.noun, LATIN_COST),
            _ => (special.symbol, PUNCTUATION_COST),
        };
        self.add_text(start, first.len_utf8(), id, cost);

        let run = if is_digit(first) {
            number_length(text)
        } else if first.is_ascii_alphabetic() {
            // 「Rust」の途中から始まる単語を作らない。
            let follows_letter =
                self.reading[..start].ends_with(|c: char| c.is_ascii_alphanumeric());
            if follows_letter {
                0
            } else {
                latin_length(text)
            }
        } else {
            0
        };
        if run > first.len_utf8() {
            self.add_text(start, run, id, cost);
        }
    }

    /// 「ごじゅう」から「50」を作る。
    fn add_spoken_numbers(&mut self, start: usize) {
        let id = self.dictionary.special_pos().number;
        for (length, value) in numeral::parse(&self.reading[start..]) {
            self.nodes[start].push(Node {
                surface: Surface::Text(value.to_string()),
                range: start..start + length,
                left: id,
                right: id,
                cost: SPOKEN_NUMBER_COST,
                is_preferred: false,
            });
        }
    }

    fn add_text(&mut self, start: usize, length: usize, id: PosId, cost: i32) {
        let range = start..start + length;
        self.nodes[start].push(Node {
            surface: Surface::Text(self.reading[range.clone()].to_owned()),
            range,
            left: id,
            right: id,
            cost,
            is_preferred: false,
        });
    }

    fn surface(&self, node: &Node) -> String {
        match &node.surface {
            Surface::Dictionary(word) => self
                .dictionary
                .surface(*word, &self.reading[node.range.clone()])
                .into_owned(),
            Surface::Text(text) => text.clone(),
        }
    }

    /// 最小コストの経路を返す。条件を満たす経路がない場合は `None` を返す。
    pub(crate) fn best_path(
        &self,
        surroundings: Surroundings,
        constraint: Constraint<'_>,
    ) -> Option<Path> {
        let search = Search::run(self, surroundings, constraint);
        let (last, cost) = search.final_states().min_by_key(|&(_, cost)| cost)?;
        let mut words = Vec::new();
        let mut next = Some(last);
        while let Some(index) = next {
            let state = &search.states[index];
            words.push(self.path_word(state.node));
            next = state.previous;
        }
        words.reverse();
        Some(Path { words, cost })
    }

    /// 表記の異なる経路を、コストの小さい順に最大 `limit` 件返す。
    pub(crate) fn best_paths(&self, surroundings: Surroundings, limit: usize) -> Vec<Path> {
        let search = Search::run(self, surroundings, Constraint::default());
        search.enumerate(limit)
    }

    fn node(&self, (start, index): NodeId) -> &Node {
        &self.nodes[start][index]
    }

    fn path_word(&self, id: NodeId) -> PathWord {
        let node = self.node(id);
        PathWord {
            range: node.range.clone(),
            left: node.left,
            right: node.right,
            surface: self.surface(node),
            is_preferred: node.is_preferred,
        }
    }
}

/// 開始位置と、その位置での順序。
type NodeId = (usize, usize);

/// 前向き探索の状態。
#[derive(Clone, Copy, Debug)]
struct State {
    node: NodeId,
    /// 直前の単語の状態。文頭の場合は `None` である。
    previous: Option<usize>,
    /// 文頭から、この単語までの最小コスト。
    cost: i32,
    /// 条件の接頭辞と一致した長さ(バイト)。
    matched: usize,
}

/// 同じ位置で終わる状態のうち、右文脈 ID と一致した長さが同じものの代表。
#[derive(Clone, Copy, Debug)]
struct Ending {
    right: PosId,
    matched: usize,
    cost: i32,
    state: Option<usize>,
}

/// 左文脈 ID と一致した長さごとの、最小の接続コストと直前の状態。
type Connected = HashMap<(PosId, usize), Option<(i32, Option<usize>)>>;

struct Search<'l, 'a> {
    lattice: &'l Lattice<'a>,
    surroundings: Surroundings,
    constraint: Constraint<'l>,
    states: Vec<State>,
    /// 終了位置(バイト)ごとの状態。
    ending_states: Vec<Vec<usize>>,
}

impl<'l, 'a> Search<'l, 'a> {
    fn run(
        lattice: &'l Lattice<'a>,
        surroundings: Surroundings,
        constraint: Constraint<'l>,
    ) -> Self {
        let mut search = Self {
            lattice,
            surroundings,
            constraint,
            states: Vec::new(),
            ending_states: vec![Vec::new(); lattice.reading.len() + 1],
        };
        for start in 0..lattice.nodes.len() {
            search.visit(start);
        }
        search
    }

    /// `start` から始まる単語の、最小コストを求める。
    fn visit(&mut self, start: usize) {
        let nodes = &self.lattice.nodes[start];
        if nodes.is_empty() {
            return;
        }
        let endings = self.endings(start);
        // 接続コストは左文脈 ID だけで決まるため、同じ ID の単語で結果を共有する。
        let mut connected = Connected::new();
        let matched_lengths: HashSet<usize> = endings.iter().map(|ending| ending.matched).collect();
        for (index, node) in nodes.iter().enumerate() {
            let surface = (!self.constraint.is_trivial()).then(|| self.lattice.surface(node));
            for &matched in &matched_lengths {
                let Some(next_matched) = surface
                    .as_deref()
                    .map_or(Some(0), |surface| self.constraint.advance(matched, surface))
                else {
                    continue;
                };
                let best = *connected
                    .entry((node.left, matched))
                    .or_insert_with(|| self.best_connection(&endings, node.left, matched));
                let Some((cost, previous)) = best else {
                    continue;
                };
                self.push_state(State {
                    node: (start, index),
                    previous,
                    cost: cost + node.cost,
                    matched: next_matched,
                });
            }
        }
    }

    fn push_state(&mut self, state: State) {
        let end = self.lattice.node(state.node).range.end;
        self.ending_states[end].push(self.states.len());
        self.states.push(state);
    }

    /// `position` で終わる状態の代表を返す。文頭では、直前の単語を表す値を返す。
    fn endings(&self, position: usize) -> Vec<Ending> {
        if position == 0 {
            return vec![Ending {
                right: self.surroundings.before,
                matched: 0,
                cost: 0,
                state: None,
            }];
        }
        let mut best: HashMap<(PosId, usize), Ending> = HashMap::new();
        for &index in &self.ending_states[position] {
            let state = &self.states[index];
            let ending = Ending {
                right: self.lattice.node(state.node).right,
                matched: state.matched,
                cost: state.cost,
                state: Some(index),
            };
            best.entry((ending.right, ending.matched))
                .and_modify(|current| {
                    if ending.cost < current.cost {
                        *current = ending;
                    }
                })
                .or_insert(ending);
        }
        best.into_values().collect()
    }

    fn best_connection(
        &self,
        endings: &[Ending],
        left: PosId,
        matched: usize,
    ) -> Option<(i32, Option<usize>)> {
        let connections = self.lattice.dictionary.connections_to(left);
        endings
            .iter()
            .filter(|ending| ending.matched == matched)
            .map(|ending| {
                let cost = ending.cost + connections.cost(ending.right);
                (cost + self.start_cost(ending.state, left), ending.state)
            })
            .min()
    }

    /// 文頭の単語に加えるコストを返す。
    fn start_cost(&self, previous: Option<usize>, left: PosId) -> i32 {
        if previous.is_none() && !self.surroundings.continues {
            self.lattice.dictionary.prefix_penalty(left)
        } else {
            0
        }
    }

    /// 文末の単語に加えるコストを返す。
    fn end_cost(&self, right: PosId) -> i32 {
        let dictionary = self.lattice.dictionary;
        let penalty = if self.surroundings.after == PosId::BOUNDARY {
            dictionary.suffix_penalty(right)
        } else {
            0
        };
        penalty + dictionary.connection_cost(right, self.surroundings.after)
    }

    /// 読みの末尾で終わり、条件を満たす状態と、文末までのコストを返す。
    fn final_states(&self) -> impl Iterator<Item = (usize, i32)> {
        let end = self.lattice.reading.len();
        self.ending_states[end]
            .iter()
            .filter(|&&index| self.states[index].matched == self.constraint.prefix.len())
            .map(|&index| {
                let state = &self.states[index];
                let right = self.lattice.node(state.node).right;
                (index, state.cost + self.end_cost(right))
            })
    }

    fn enumerate(&self, limit: usize) -> Vec<Path> {
        // 末尾から先頭へ進む部分経路。`next` は `partials` の添字である。
        struct Partial {
            state: usize,
            next: Option<usize>,
            /// この単語の直後から文末までのコスト。
            rest: i32,
        }

        let mut partials: Vec<Partial> = Vec::new();
        let mut queue = BinaryHeap::new();
        for (state, total) in self.final_states() {
            queue.push(Reverse((total, partials.len())));
            partials.push(Partial {
                state,
                next: None,
                rest: total - self.states[state].cost,
            });
        }

        let mut paths = Vec::new();
        let mut surfaces = HashSet::new();
        let mut expansions = 0;
        while let Some(Reverse((total, index))) = queue.pop() {
            if paths.len() == limit || expansions == MAX_EXPANSIONS {
                break;
            }
            expansions += 1;
            let state = self.states[partials[index].state];
            let node = self.lattice.node(state.node);
            if node.range.start == 0 {
                let words = std::iter::successors(Some(index), |&index| partials[index].next)
                    .map(|index| {
                        self.lattice
                            .path_word(self.states[partials[index].state].node)
                    })
                    .collect();
                let path = Path { words, cost: total };
                if surfaces.insert(path.surface()) {
                    paths.push(path);
                }
                continue;
            }
            let connections = self.lattice.dictionary.connections_to(node.left);
            for &previous in &self.ending_states[node.range.start] {
                let previous_state = &self.states[previous];
                let right = self.lattice.node(previous_state.node).right;
                let rest = partials[index].rest + node.cost + connections.cost(right);
                queue.push(Reverse((previous_state.cost + rest, partials.len())));
                partials.push(Partial {
                    state: previous,
                    next: Some(index),
                    rest,
                });
            }
        }
        paths
    }
}

impl Constraint<'_> {
    const fn is_trivial(self) -> bool {
        self.prefix.is_empty() && !self.is_complete
    }
}

const fn is_digit(character: char) -> bool {
    matches!(character, '0'..='9' | '０'..='９')
}

/// 先頭の数値の長さ(バイト)を返す。数字の間の小数点と桁区切りを含む。
fn number_length(text: &str) -> usize {
    let mut length = 0;
    let mut characters = text.char_indices().peekable();
    while let Some((index, character)) = characters.next() {
        let is_separator = matches!(character, '.' | ',')
            && characters.peek().is_some_and(|&(_, next)| is_digit(next));
        if !is_digit(character) && !is_separator {
            break;
        }
        length = index + character.len_utf8();
    }
    length
}

/// 先頭の英単語の長さ(バイト)を返す。
fn latin_length(text: &str) -> usize {
    text.find(|character: char| !character.is_ascii_alphanumeric())
        .unwrap_or(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dictionary::{SpecialPos, builder::DictionaryBuilder};

    const NOUN: PosId = PosId::new(1);
    const PARTICLE: PosId = PosId::new(2);

    fn dictionary() -> Dictionary {
        let mut builder = DictionaryBuilder::new(3);
        let words = [
            ("きょう", NOUN, 1_000, "今日"),
            ("きょう", NOUN, 1_500, "京"),
            ("は", PARTICLE, 100, "は"),
            ("は", NOUN, 2_000, "葉"),
            ("はれ", NOUN, 1_200, "晴れ"),
            ("れ", NOUN, 3_000, "例"),
        ];
        for (reading, id, cost, surface) in words {
            builder.add_word(reading, id, id, cost, surface).unwrap();
        }
        builder.set_connection_cost(NOUN, NOUN, 800).unwrap();
        builder
            .set_special_pos(SpecialPos {
                noun: NOUN,
                ..SpecialPos::default()
            })
            .unwrap();
        Dictionary::new(builder.build().unwrap()).unwrap()
    }

    fn convert(reading: &str, constraint: Constraint<'_>) -> Option<String> {
        let dictionary = dictionary();
        Lattice::new(&dictionary, &NoExtraWords, reading)
            .best_path(Surroundings::SENTENCE, constraint)
            .map(|path| path.surface())
    }

    #[test]
    fn finds_the_path_with_the_lowest_cost() {
        assert_eq!(
            convert("きょうははれ", Constraint::default()).as_deref(),
            Some("今日は晴れ")
        );
    }

    #[test]
    fn keeps_characters_without_a_word() {
        assert_eq!(
            convert("ぬきょう。", Constraint::default()).as_deref(),
            Some("ぬ今日。")
        );
        assert_eq!(
            convert("Rust1.5", Constraint::default()).as_deref(),
            Some("Rust1.5")
        );
    }

    #[test]
    fn follows_a_prefix_constraint() {
        let constraint = |prefix, is_complete| Constraint {
            prefix,
            is_complete,
        };
        assert_eq!(
            convert("きょうははれ", constraint("京", false)).as_deref(),
            Some("京は晴れ")
        );
        assert_eq!(
            convert("きょうは", constraint("今日葉", true)).as_deref(),
            Some("今日葉")
        );
        assert_eq!(convert("きょうは", constraint("今日", true)), None);
        assert_eq!(convert("きょうは", constraint("明日", false)), None);
    }

    #[test]
    fn enumerates_paths_in_the_order_of_their_costs() {
        let dictionary = dictionary();
        let lattice = Lattice::new(&dictionary, &NoExtraWords, "きょうは");
        let paths = lattice.best_paths(Surroundings::SENTENCE, 3);
        let surfaces: Vec<String> = paths.iter().map(Path::surface).collect();
        assert_eq!(surfaces, ["今日は", "京は", "今日葉"]);
        assert!(paths.is_sorted_by_key(|path| path.cost));
        assert_eq!(
            Some(&paths[0]),
            lattice
                .best_path(Surroundings::SENTENCE, Constraint::default())
                .as_ref()
        );
    }

    #[test]
    fn uses_words_outside_the_dictionary() {
        struct Name;
        impl ExtraWords for Name {
            fn max_reading_length(&self) -> usize {
                3
            }
            fn lookup(&self, reading: &str) -> Vec<ExtraWord> {
                if reading != "きょう" {
                    return Vec::new();
                }
                vec![ExtraWord {
                    left: NOUN,
                    right: NOUN,
                    cost: 0,
                    surface: "杏".to_owned(),
                    is_preferred: true,
                }]
            }
        }
        let dictionary = dictionary();
        let path = Lattice::new(&dictionary, &Name, "きょうは")
            .best_path(Surroundings::SENTENCE, Constraint::default())
            .unwrap();
        assert_eq!(path.surface(), "杏は");
        assert_eq!(path.words[1].range, 9..12);
        assert_eq!(path.preferred_ranges(), vec![0.."杏".len()]);
    }

    #[test]
    fn does_not_match_a_part_of_a_character() {
        let constraint = Constraint {
            prefix: "1",
            is_complete: false,
        };
        assert_eq!(constraint.advance(0, "1位"), Some(1));
        assert_eq!(constraint.advance(0, "1\u{FE0F}\u{20E3}"), None);
    }

    #[test]
    fn converts_spoken_numbers_on_request() {
        let constraint = Constraint {
            prefix: "50",
            is_complete: false,
        };
        assert_eq!(convert("ごじゅうは", constraint).as_deref(), Some("50は"));
    }

    #[test]
    fn returns_an_empty_path_for_an_empty_reading() {
        assert_eq!(convert("", Constraint::default()), None);
    }
}
