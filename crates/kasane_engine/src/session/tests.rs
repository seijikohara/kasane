use super::*;
use crate::dictionary::{Dictionary, PosId, SpecialPos, builder::DictionaryBuilder};

const NOUN: PosId = 1;
const PARTICLE: PosId = 2;

fn converter() -> Arc<Converter> {
    let mut builder = DictionaryBuilder::new(3);
    let words = [
        ("きょう", NOUN, 1_000, "今日"),
        ("きょう", NOUN, 1_500, "京"),
        ("は", PARTICLE, 100, "は"),
        ("はれ", NOUN, 1_200, "晴れ"),
        ("はれ", NOUN, 1_900, "腫れ"),
        ("かんじ", NOUN, 1_000, "漢字"),
        ("かんじ", NOUN, 1_100, "感じ"),
    ];
    for (reading, id, cost, surface) in words {
        builder.add_word(reading, id, id, cost, surface).unwrap();
    }
    builder.set_connection_cost(NOUN, NOUN, 800);
    for left in 0..3 {
        for right in [0, NOUN] {
            builder.set_boundary(left, right);
        }
    }
    builder.set_special_pos(SpecialPos {
        noun: NOUN,
        proper_noun: NOUN,
        symbol: NOUN,
        number: NOUN,
        ..SpecialPos::default()
    });
    Arc::new(Converter::new(
        Dictionary::new(builder.build().unwrap()).unwrap(),
    ))
}

fn session_with(settings: Settings) -> Session<DictionaryOnly> {
    Session::new(converter(), DictionaryOnly, settings)
}

fn session() -> Session<DictionaryOnly> {
    session_with(Settings {
        suggestions: false,
        ..Settings::default()
    })
}

/// 文字を入力し、途中で確定した文字列を返す。
fn type_text<B: Backend>(session: &mut Session<B>, text: &str) -> String {
    text.chars()
        .map(|character| press(session, Key::Character(character)))
        .collect()
}

/// キーを押し、確定した文字列を返す。
fn press<B: Backend>(session: &mut Session<B>, key: Key) -> String {
    let outcome = session.handle(KeyEvent::new(key));
    assert!(outcome.is_handled, "{key:?}");
    outcome.committed
}

fn clauses<B: Backend>(session: &Session<B>) -> Vec<(String, bool)> {
    session
        .view()
        .clauses
        .into_iter()
        .map(|clause| (clause.text, clause.is_focused))
        .collect()
}

fn candidates<B: Backend>(session: &Session<B>) -> Option<(Vec<String>, usize)> {
    match session.view().panel? {
        Panel::Candidates {
            items, selected, ..
        } => Some((
            items.into_iter().map(|item| item.surface).collect(),
            selected,
        )),
        Panel::Suggestions { .. } => None,
    }
}

#[test]
fn converts_while_typing() {
    let mut session = session();
    type_text(&mut session, "kyouhahare");
    assert_eq!(session.view().text(), "今日は晴れ");
    assert_eq!(press(&mut session, Key::Enter), "今日は晴れ");
    assert!(session.is_idle());
    assert_eq!(session.view(), View::default());
}

#[test]
fn shows_the_pending_spelling_after_the_conversion() {
    let mut session = session();
    type_text(&mut session, "kyouh");
    let view = session.view();
    assert_eq!(view.text(), "今日h");
    assert_eq!(view.cursor, 3);
}

#[test]
fn resolves_the_pending_spelling_before_committing() {
    let mut session = session();
    type_text(&mut session, "kyoun");
    assert_eq!(press(&mut session, Key::Enter), "今日ん");
}

#[test]
fn returns_to_the_reading_with_escape() {
    let mut session = session();
    type_text(&mut session, "kyou");
    press(&mut session, Key::Escape);
    assert_eq!(session.view().text(), "きょう");
    press(&mut session, Key::Escape);
    assert!(session.is_idle());
}

#[test]
fn keeps_the_reading_without_live_conversion() {
    let mut session = session_with(Settings {
        live_conversion: false,
        suggestions: false,
        ..Settings::default()
    });
    type_text(&mut session, "kyouha");
    assert_eq!(session.view().text(), "きょうは");
    press(&mut session, Key::Space);
    assert_eq!(clauses(&session), [("今日は".to_owned(), true)]);
    assert_eq!(candidates(&session), None);
    press(&mut session, Key::Space);
    let (items, selected) = candidates(&session).unwrap();
    assert_eq!((items[selected].as_str(), selected), ("京は", 1));
    assert_eq!(press(&mut session, Key::Enter), "京は");
}

#[test]
fn chooses_a_candidate_for_each_segment() {
    let mut session = session();
    type_text(&mut session, "kyouhahare");
    press(&mut session, Key::Space);
    assert_eq!(
        clauses(&session),
        [("今日は".to_owned(), true), ("晴れ".to_owned(), false)]
    );
    press(&mut session, Key::Right);
    press(&mut session, Key::Space);
    assert_eq!(clauses(&session)[1], ("腫れ".to_owned(), true));
    let Some(Panel::Candidates { offset, .. }) = session.view().panel else {
        panic!("候補ウィンドウがない");
    };
    assert_eq!(offset, 3);
    assert_eq!(press(&mut session, Key::Enter), "今日は腫れ");
}

#[test]
fn chooses_with_a_digit_and_advances() {
    let mut session = session();
    type_text(&mut session, "kyouhahare");
    press(&mut session, Key::Space);
    assert_eq!(press(&mut session, Key::Character('2')), "");
    assert_eq!(
        clauses(&session),
        [("京は".to_owned(), false), ("晴れ".to_owned(), true)]
    );
    press(&mut session, Key::Space);
    assert_eq!(press(&mut session, Key::Character('1')), "京は晴れ");
}

#[test]
fn learns_the_chosen_candidate() {
    let mut session = session();
    type_text(&mut session, "kanji");
    press(&mut session, Key::Space);
    press(&mut session, Key::Space);
    assert_eq!(press(&mut session, Key::Enter), "感じ");
    type_text(&mut session, "kanji");
    assert_eq!(session.view().text(), "感じ");
}

#[test]
fn does_not_learn_when_learning_is_off() {
    let mut session = session_with(Settings {
        learning: false,
        ..Settings::default()
    });
    type_text(&mut session, "kanji");
    press(&mut session, Key::Space);
    press(&mut session, Key::Space);
    press(&mut session, Key::Enter);
    assert!(session.converter.history().is_empty());
}

#[test]
fn resizes_a_segment() {
    let mut session = session();
    type_text(&mut session, "kyouhahare");
    press(&mut session, Key::Space);
    let shift_left = KeyEvent::new(Key::Left).with_shift();
    assert!(session.handle(shift_left).is_handled);
    assert_eq!(clauses(&session)[0], ("今日".to_owned(), true));
    assert_eq!(session.view().text().chars().count(), 5);
}

#[test]
fn starts_a_new_input_after_a_conversion() {
    let mut session = session();
    type_text(&mut session, "kyou");
    press(&mut session, Key::Space);
    assert_eq!(press(&mut session, Key::Character('k')), "今日");
    assert_eq!(session.view().text(), "k");
}

#[test]
fn changes_the_character_type_with_function_keys() {
    let mut session = session();
    type_text(&mut session, "kanji");
    press(&mut session, Key::Function(7));
    assert_eq!(session.view().text(), "カンジ");
    press(&mut session, Key::Function(10));
    assert_eq!(session.view().text(), "kanji");
    press(&mut session, Key::Function(10));
    assert_eq!(session.view().text(), "Kanji");
    press(&mut session, Key::Function(8));
    assert_eq!(press(&mut session, Key::Enter), "ｶﾝｼﾞ");
}

#[test]
fn moves_the_cursor_in_the_reading() {
    let mut session = session();
    type_text(&mut session, "kyou");
    press(&mut session, Key::Left);
    let view = session.view();
    assert_eq!((view.text().as_str(), view.cursor), ("きょう", 2));
    press(&mut session, Key::End);
    assert_eq!(session.view().text(), "今日");
}

#[test]
fn passes_keys_to_the_application_while_idle() {
    let mut session = session();
    for key in [Key::Enter, Key::Backspace, Key::Left, Key::Tab, Key::Escape] {
        assert!(!session.handle(KeyEvent::new(key)).is_handled);
    }
    assert!(
        !session
            .handle(KeyEvent::new(Key::Character('a')).with_control())
            .is_handled
    );
}

#[test]
fn commits_before_a_shortcut() {
    let mut session = session();
    type_text(&mut session, "kyou");
    let outcome = session.handle(KeyEvent {
        command: true,
        ..KeyEvent::new(Key::Character('s'))
    });
    assert_eq!(
        (outcome.is_handled, outcome.committed.as_str()),
        (false, "今日")
    );
}

#[test]
fn enters_a_space_with_the_configured_width() {
    let mut session = session();
    assert_eq!(press(&mut session, Key::Space), "\u{3000}");
    let shift_space = KeyEvent::new(Key::Space).with_shift();
    assert!(!session.handle(shift_space).is_handled);

    let mut session = session_with(Settings {
        space: Width::Half,
        ..Settings::default()
    });
    assert!(!session.handle(KeyEvent::new(Key::Space)).is_handled);
    assert_eq!(session.handle(shift_space).committed, "\u{3000}");
}

#[test]
fn chooses_a_suggestion() {
    let mut session = session_with(Settings::default());
    type_text(&mut session, "kyouhahare");
    press(&mut session, Key::Enter);
    type_text(&mut session, "kyou");
    let Some(Panel::Suggestions { items, selected }) = session.view().panel else {
        panic!("予測がない");
    };
    assert_eq!(items[0].surface, "今日は晴れ");
    assert_eq!(selected, None);

    press(&mut session, Key::Tab);
    assert_eq!(session.view().text(), "今日は晴れ");
    press(&mut session, Key::Escape);
    assert_eq!(session.view().text(), "今日");
    press(&mut session, Key::Tab);
    assert_eq!(press(&mut session, Key::Enter), "今日は晴れ");
}

#[test]
fn commits_stable_segments_automatically() {
    let mut session = session_with(Settings {
        auto_commit: AutoCommit::Early,
        suggestions: false,
        ..Settings::default()
    });
    let committed = type_text(&mut session, "kyouhaharekyouhaharekanjikanji");
    assert_eq!(committed, "今日は");
    assert_eq!(session.view().text(), "晴れ今日は晴れ漢字漢字");
}

/// 結果を後から返す実行環境。
#[derive(Default)]
struct Delayed(Vec<Job>);

impl Backend for Delayed {
    fn convert(&mut self, job: Job, _: Purpose) -> Option<Conversion> {
        self.0.push(job);
        None
    }
}

#[test]
fn applies_only_the_latest_result() {
    let settings = Settings {
        suggestions: false,
        ..Settings::default()
    };
    let mut session = Session::new(converter(), Delayed::default(), settings);
    session.set_left_context("前の文。");
    type_text(&mut session, "kyouha");
    let [.., stale, latest] = session.backend.0.as_slice() else {
        panic!("依頼がない");
    };
    let (stale, latest) = (stale.revision, latest.clone());
    assert_eq!(latest.reading, "きょうは");
    assert_eq!(latest.left_context, "前の文。");

    let conversion = Conversion {
        segments: vec![Segment::chosen("きょうは", "凶は")],
    };
    assert!(!session.complete(stale, conversion.clone()));
    assert_eq!(session.view().text(), "今日は");
    assert!(session.complete(latest.revision, conversion.clone()));
    assert_eq!(session.view().text(), "凶は");

    press(&mut session, Key::Enter);
    assert!(!session.complete(latest.revision, conversion));
}

#[test]
fn limits_the_length_of_the_left_context() {
    let mut session = session();
    session.set_left_context(&"あ".repeat(MAX_CONTEXT_LENGTH + 10));
    assert_eq!(session.left_context.chars().count(), MAX_CONTEXT_LENGTH);
}
