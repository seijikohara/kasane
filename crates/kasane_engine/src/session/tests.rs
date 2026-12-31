use super::*;
use crate::{
    dictionary::{Dictionary, PosId, SpecialPos, builder::DictionaryBuilder},
    romaji::CustomRules,
    user_dictionary::{UserDictionary, UserWord, WordClass},
};

const NOUN: PosId = PosId::new(1);
const PARTICLE: PosId = PosId::new(2);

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
    builder.set_connection_cost(NOUN, NOUN, 800).unwrap();
    for left in [PosId::BOUNDARY, NOUN, PARTICLE] {
        for right in [PosId::BOUNDARY, NOUN] {
            builder.set_boundary(left, right).unwrap();
        }
    }
    builder
        .set_special_pos(SpecialPos {
            noun: NOUN,
            proper_noun: NOUN,
            symbol: NOUN,
            number: NOUN,
            ..SpecialPos::default()
        })
        .unwrap();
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

/// かな入力の状態を作る。
fn kana_session(settings: Settings) -> Session<DictionaryOnly> {
    session_with(Settings {
        input_style: InputStyle::Kana,
        ..settings
    })
}

/// かなのキーを順に押し、途中で確定した文字列を返す。キーが英字の配列で表す文字は、すべて「x」に
/// する。
fn type_kana<B: Backend>(session: &mut Session<B>, kana: &str) -> String {
    kana.chars()
        .map(|kana| {
            let outcome = session.handle(KeyEvent::new(Key::Character('x')).with_kana(kana));
            assert!(outcome.is_handled, "{kana}");
            outcome.committed
        })
        .collect()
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
fn converts_kana_keys_while_typing() {
    let mut session = kana_session(Settings {
        suggestions: false,
        ..Settings::default()
    });
    // 小書きの文字と濁点は、直前までの読みに続けて変換する。
    type_kana(&mut session, "きょうはかんし");
    assert_ne!(session.view().text(), "今日は漢字");
    type_kana(&mut session, "゛");
    assert_eq!(session.view().text(), "今日は漢字");
    assert_eq!(press(&mut session, Key::Enter), "今日は漢字");

    // かなの割り当てがないキーと、大文字のキーは、英字入力を始めない。
    let event = KeyEvent::new(Key::Character('T')).with_kana('か');
    let _ = session.handle(event.with_shift());
    press(&mut session, Key::Character('1'));
    type_kana(&mut session, ",");
    assert_eq!(session.view().text(), "か1、");
}

#[test]
fn ignores_the_kana_of_a_key_in_romaji_input() {
    let mut session = session();
    for (key, kana) in "kyou".chars().zip("のんらな".chars()) {
        let _ = session.handle(KeyEvent::new(Key::Character(key)).with_kana(kana));
    }
    assert_eq!(session.view().text(), "今日");
}

#[test]
fn converts_with_added_romaji_rules() {
    let mut rules = CustomRules::default();
    let import = rules.import("kz\tかん\nq'\tょう\nla\tら\n");
    assert!(import.errors.is_empty(), "{:?}", import.errors);
    let mut session = session();
    session.set_table(rules.table());
    type_text(&mut session, "kiq'hakzji");
    assert_eq!(session.view().text(), "今日は漢字");
    assert_eq!(press(&mut session, Key::Enter), "今日は漢字");
    // 確定の後と、確定した文字列を戻した後も使う。
    type_text(&mut session, "kzji");
    assert_eq!(press(&mut session, Key::Enter), "漢字");
    assert!(session.revert(Reversion::Reading));
    type_text(&mut session, "la");
    assert_eq!(session.view().text(), "かんじら");

    // 入力の途中で割り当てを変えると、次の入力から使う。
    session.set_table(Table::default());
    type_text(&mut session, "la");
    assert_eq!(session.view().text(), "かんじらら");
    press(&mut session, Key::Enter);
    type_text(&mut session, "la");
    assert_eq!(session.view().text(), "ぁ");
}

#[test]
fn chooses_a_candidate_with_a_digit_in_kana_input() {
    let mut session = kana_session(Settings::default());
    type_kana(&mut session, "かんし゛");
    press(&mut session, Key::Space);
    press(&mut session, Key::Space);
    assert_eq!(candidates(&session).unwrap().0[1], "感じ");
    // 一覧を表示している間は、数字のキーを番号として扱う。
    let two = KeyEvent::new(Key::Character('2')).with_kana('ふ');
    assert_eq!(session.handle(two).committed, "感じ");
    let _ = session.handle(two);
    assert_eq!(session.view().text(), "ふ");
}

#[test]
fn suggests_and_learns_in_kana_input() {
    let mut session = kana_session(Settings::default());
    type_kana(&mut session, "かんし゛");
    press(&mut session, Key::Space);
    press(&mut session, Key::Space);
    assert_eq!(press(&mut session, Key::Enter), "感じ");

    // 学習した変換を、予測とライブ変換で優先する。
    type_kana(&mut session, "かん");
    let Some(Panel::Suggestions { items, .. }) = session.view().panel else {
        panic!("予測がない");
    };
    assert_eq!(items[0].surface, "感じ");
    type_kana(&mut session, "し゛");
    assert_eq!(session.view().text(), "感じ");
    press(&mut session, Key::Backspace);
    press(&mut session, Key::Tab);
    assert_eq!(press(&mut session, Key::Enter), "感じ");
}

#[test]
fn changes_kana_input_to_the_letters_of_the_keys() {
    let mut session = kana_session(Settings::default());
    for (key, kana) in "tyd[".chars().zip("かんし゛".chars()) {
        let _ = session.handle(KeyEvent::new(Key::Character(key)).with_kana(kana));
    }
    press(&mut session, Key::Function(10));
    assert_eq!(session.view().text(), "tyd[");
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
    // 次の文節の一覧を開いたままにするため、番号だけで続けて選べる。
    assert_eq!(candidates(&session).unwrap().1, 0);
    assert_eq!(press(&mut session, Key::Character('2')), "京は腫れ");
}

/// 「ABC – AZERTY」のように、Shift キーを押しながら数字を入力する配列がある。
#[test]
fn chooses_with_a_digit_that_needs_the_shift_key() {
    let mut session = session();
    type_text(&mut session, "kanji");
    press(&mut session, Key::Space);
    let digit = KeyEvent::new(Key::Character('2')).with_shift();
    assert_eq!(session.handle(digit).committed, "感じ");
}

#[test]
fn follows_the_direction_of_a_vertical_text() {
    let mut session = session();
    let press = |session: &mut Session<DictionaryOnly>, event: KeyEvent| {
        assert!(session.handle(event.for_vertical_text()).is_handled);
    };
    type_text(&mut session, "kyouhahare");
    press(&mut session, KeyEvent::new(Key::Space));
    press(&mut session, KeyEvent::new(Key::Down));
    assert_eq!(clauses(&session)[1], ("晴れ".to_owned(), true));
    press(&mut session, KeyEvent::new(Key::Left));
    assert_eq!(clauses(&session)[1], ("腫れ".to_owned(), true));
    press(&mut session, KeyEvent::new(Key::Right));
    assert_eq!(clauses(&session)[1], ("晴れ".to_owned(), true));
    press(&mut session, KeyEvent::new(Key::Up));
    assert_eq!(clauses(&session)[0], ("今日は".to_owned(), true));
    // Shift キーを加えると、文節の区切りを変える。
    press(&mut session, KeyEvent::new(Key::Up).with_shift());
    assert_eq!(clauses(&session)[0].0, "今日");
    press(&mut session, KeyEvent::new(Key::Down).with_shift());
    assert_eq!(clauses(&session)[0].0, "今日は");
    // 文字と、Control キーとの組み合わせの役割は変わらない。
    let event = KeyEvent::new(Key::Character('n')).with_control();
    assert_eq!(event.for_vertical_text(), event);
}

/// Control キーと組み合わせて押し、確定した文字列を返す。
fn press_control<B: Backend>(session: &mut Session<B>, key: Key) -> String {
    let outcome = session.handle(KeyEvent::new(key).with_control());
    assert!(outcome.is_handled, "{key:?}");
    outcome.committed
}

#[test]
fn follows_the_standard_control_keys_during_a_conversion() {
    let mut session = session();
    type_text(&mut session, "kyouhahare");
    press(&mut session, Key::Space);
    press_control(&mut session, Key::Character('i'));
    assert_eq!(session.view().clauses[0].text, "今日");
    press_control(&mut session, Key::Character('o'));
    assert_eq!(session.view().clauses[0].text, "今日は");
    press_control(&mut session, Key::Backspace);
    assert_eq!(session.view().text(), "きょうははれ");
}

#[test]
fn turns_pages_with_the_standard_keys() {
    let mut session = session();
    type_text(&mut session, "kanji");
    press(&mut session, Key::Space);
    let count = candidates(&session).unwrap().0.len();
    let last_page = (count - 1) / PAGE_SIZE * PAGE_SIZE;
    for (forward, backward) in [
        (
            KeyEvent::new(Key::Down).with_shift(),
            KeyEvent::new(Key::Up).with_shift(),
        ),
        (
            KeyEvent::new(Key::Character('v')).with_control(),
            KeyEvent::new(Key::Character('r')).with_control(),
        ),
    ] {
        let _ = session.handle(backward);
        assert_eq!(candidates(&session).unwrap().1, last_page);
        let _ = session.handle(forward);
        assert_eq!(candidates(&session).unwrap().1, 0);
    }
}

#[test]
fn returns_a_committed_text_to_the_reading() {
    let mut session = session();
    type_text(&mut session, "kyouhahare");
    press(&mut session, Key::Enter);
    assert_eq!(session.last_commit(), Some("今日は晴れ"));

    assert!(session.revert(Reversion::Reading));
    assert_eq!(session.view().text(), "きょうははれ");
    assert_eq!(session.last_commit(), None);
    assert_eq!(session.left_context, "");
    // 戻した後は、通常の入力と同じ操作で変換できる。
    press(&mut session, Key::Space);
    assert_eq!(press(&mut session, Key::Enter), "今日は晴れ");
}

#[test]
fn takes_back_the_learning_of_a_reverted_text() {
    let mut session = session();
    let surfaces = |session: &Session<DictionaryOnly>| {
        let mut surfaces: Vec<String> = session
            .converter
            .history()
            .iter()
            .map(|entry| entry.surface().to_owned())
            .collect();
        surfaces.sort();
        surfaces
    };
    // 誤った候補を選んで確定し、読みに戻す。
    type_text(&mut session, "kanji");
    press(&mut session, Key::Space);
    press(&mut session, Key::Space);
    assert_eq!(press(&mut session, Key::Enter), "感じ");
    assert_eq!(surfaces(&session), ["感じ"]);
    assert!(session.revert(Reversion::Reading));
    assert!(surfaces(&session).is_empty());
    press(&mut session, Key::Escape);

    type_text(&mut session, "google");
    let committed = session.commit();
    assert_ne!(committed, "google");
    assert!(!surfaces(&session).is_empty());
    assert!(session.revert(Reversion::Reading));
    assert!(surfaces(&session).is_empty());
    assert!(!session.revert(Reversion::Reading));
    // 読みに戻した後は、英字に変えられる。
    press(&mut session, Key::Function(10));
    assert_eq!(session.commit(), "google");
}

#[test]
fn removes_a_long_reverted_text_from_the_context() {
    let mut session = session();
    let reading = "kyouhahare".repeat(MAX_CONTEXT_LENGTH / 5 + 1);
    type_text(&mut session, &reading);
    let committed = session.commit();
    assert!(committed.chars().count() > MAX_CONTEXT_LENGTH);
    assert!(!session.left_context.is_empty());
    assert!(session.revert(Reversion::Reading));
    assert_eq!(session.left_context, "");
}

#[test]
fn opens_the_candidates_of_a_committed_text() {
    let mut session = session_with(Settings {
        live_conversion: false,
        ..Settings::default()
    });
    type_text(&mut session, "kanji");
    press(&mut session, Key::Space);
    press(&mut session, Key::Enter);
    assert!(session.revert(Reversion::Candidates));
    let (items, selected) = candidates(&session).unwrap();
    assert_eq!(items[selected], "漢字");
}

fn unknown(_: &str) -> Option<String> {
    None
}

#[test]
fn converts_a_selected_text_again() {
    let mut session = session();
    assert!(session.reconvert("京は晴れ", &unknown));
    // 最初の表示は、選択した文字列と同じである。
    assert_eq!(
        clauses(&session),
        [("京は".to_owned(), true), ("晴れ".to_owned(), false)]
    );
    let (items, selected) = candidates(&session).unwrap();
    assert_eq!(items[selected], "京は");
    assert!(items.contains(&"今日は".to_owned()));
    press(&mut session, Key::Right);
    press(&mut session, Key::Space);
    assert_eq!(press(&mut session, Key::Enter), "京は腫れ");
    assert_eq!(session.last_commit(), Some("京は腫れ"));
    assert!(!session.converter.history().is_empty());
}

#[test]
fn returns_to_the_selected_text_with_escape() {
    let mut session = session();
    for keys in [
        &[Key::Escape][..],
        &[Key::Space, Key::Right, Key::Space, Key::Escape],
        // 読みに戻し、入力を変えた後も、元の文字列に戻す。
        &[Key::Backspace, Key::Escape],
        &[Key::Backspace, Key::Character('a'), Key::Escape],
    ] {
        assert!(session.reconvert("京は晴れ", &unknown));
        let committed: String = keys.iter().map(|&key| press(&mut session, key)).collect();
        assert_eq!(committed, "京は晴れ", "{keys:?}");
        assert!(session.is_idle());
        assert_eq!(session.last_commit(), None);
    }
    assert!(session.converter.history().is_empty());
    // 次の入力の取り消しでは、文字列を確定しない。
    type_text(&mut session, "ka");
    assert_eq!(press(&mut session, Key::Escape), "");
    assert!(session.is_idle());
}

#[test]
fn does_not_learn_an_unchanged_selected_text() {
    let mut session = session();
    assert!(session.reconvert("腫れ", &unknown));
    assert_eq!(session.commit(), "腫れ");
    assert!(session.converter.history().is_empty());
}

#[test]
fn keeps_a_selected_text_that_cannot_be_converted() {
    let mut session = session();
    let long = "晴".repeat(MAX_READING_LENGTH + 1);
    let read = |text: &str| Some("は".repeat(text.chars().count()));
    for text in ["", "鱻", "今日\n晴れ", "今日 晴れ", "晴れ😀"] {
        assert!(!session.reconvert(text, &unknown), "{text}");
    }
    // 日本語の文字を含まない文字列は、読みが分かる場合も変換し直さない。
    for text in [
        "getUserName",
        "foo_bar()",
        "https://example.com",
        "Ａ１",
        "ー・、",
    ] {
        assert!(!session.reconvert(text, &read), "{text}");
    }
    assert!(!session.reconvert(&long, &read));
    assert!(session.is_idle());
    assert_eq!(session.view(), View::default());
    // 入力中は、別の文字列を変換し直さない。
    type_text(&mut session, "kyou");
    assert!(!session.reconvert("晴れ", &unknown));
    assert_eq!(session.view().text(), "今日");
}

#[test]
fn keeps_a_committed_text_during_the_next_input() {
    let mut session = session();
    assert!(!session.revert(Reversion::Reading));
    type_text(&mut session, "kanji");
    press(&mut session, Key::Enter);
    type_text(&mut session, "kyou");
    assert_eq!(session.last_commit(), None);
    assert!(!session.revert(Reversion::Reading));
    assert_eq!(session.view().text(), "今日");

    session.reset();
    session.forget_commit();
    assert_eq!(session.last_commit(), None);
    assert!(!session.revert(Reversion::Reading));
}

#[test]
fn reads_the_standard_keys_for_a_committed_text() {
    let control = |key| KeyEvent::new(key).with_control();
    assert_eq!(
        Reversion::from_event(control(Key::Backspace)),
        Some(Reversion::Reading)
    );
    assert_eq!(
        Reversion::from_event(control(Key::Character('R')).with_shift()),
        Some(Reversion::Candidates)
    );
    for event in [
        KeyEvent::new(Key::Backspace),
        control(Key::Character('r')),
        KeyEvent {
            command: true,
            ..control(Key::Backspace)
        },
    ] {
        assert_eq!(Reversion::from_event(event), None);
    }
}

#[test]
fn returns_the_live_conversion_to_the_reading() {
    let mut session = session();
    type_text(&mut session, "ka");
    // 1 文字の読みは変換しないため、続きの入力のライブ変換を止めない。
    press_control(&mut session, Key::Backspace);
    type_text(&mut session, "nji");
    assert_eq!(session.view().text(), "漢字");
    press_control(&mut session, Key::Backspace);
    assert_eq!(session.view().text(), "かんじ");
    press_control(&mut session, Key::Backspace);
    assert_eq!(session.view().text(), "かんじ");
}

#[test]
fn shows_the_result_of_forgetting() {
    let forgetting = |session: &Session<DictionaryOnly>| match session.view().panel {
        Some(Panel::Candidates { forgetting, .. }) => forgetting,
        _ => panic!("候補の一覧がない"),
    };
    let mut session = session();
    type_text(&mut session, "kanji");
    press(&mut session, Key::Space);
    press(&mut session, Key::Space);
    press(&mut session, Key::Enter);

    type_text(&mut session, "kanji");
    press(&mut session, Key::Space);
    assert_eq!(forgetting(&session), None);
    press_control(&mut session, Key::Delete);
    assert_eq!(forgetting(&session), Some(Forgetting::Removed));
    press_control(&mut session, Key::Delete);
    assert_eq!(forgetting(&session), Some(Forgetting::NotLearned));
    press(&mut session, Key::Space);
    assert_eq!(forgetting(&session), None);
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
    assert_eq!(session.view().text(), "ｶﾝｼﾞ");
    // 英字の配列と JIS の配列では、同じ位置のキーの文字が異なる。
    for key in ['\'', ':'] {
        press(&mut session, Key::Function(7));
        press_control(&mut session, Key::Character(key));
        assert_eq!(session.view().text(), "kanji");
    }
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
fn does_not_repeat_committed_segments_in_a_late_result() {
    let settings = Settings {
        auto_commit: AutoCommit::Early,
        suggestions: false,
        ..Settings::default()
    };
    let mut session = Session::new(converter(), Delayed::default(), settings);
    let mut committed = String::new();
    for character in "kyouhaharekyouhaharekanjikanji".chars() {
        committed += &session
            .handle(KeyEvent::new(Key::Character(character)))
            .committed;
        if !committed.is_empty() {
            break;
        }
    }
    assert_eq!(committed, "今日は");
    let rest = session.view().text();

    // 確定した文節を含む読みの依頼は、結果を反映しない。
    let jobs = session.backend.0.clone();
    let (latest, stale) = jobs.split_last().unwrap();
    for job in stale {
        let segment = Segment::chosen(job.reading.clone(), "古い結果");
        let conversion = Conversion {
            segments: vec![segment],
        };
        assert!(!session.complete(job.revision, conversion));
    }
    assert_eq!(session.view().text(), rest);
    // 残りの読みを、確定した文節を文脈に加えて依頼し直す。
    assert!(!latest.reading.starts_with("きょうは"));
    assert!(latest.left_context.ends_with("今日は"));
}

#[test]
fn limits_the_length_of_the_left_context() {
    let mut session = session();
    session.set_left_context(&"あ".repeat(MAX_CONTEXT_LENGTH + 10));
    assert_eq!(session.left_context.chars().count(), MAX_CONTEXT_LENGTH);
}

#[test]
fn shows_the_conversion_after_replacing_the_next_character() {
    let mut session = session();
    type_text(&mut session, "kyouhahonn");
    press(&mut session, Key::Left);
    type_text(&mut session, "n");
    // 未確定の「n」が「ん」になり、後ろの「ん」を削除するため、読みは変わらない。
    press(&mut session, Key::Delete);
    assert_eq!(session.view().text(), "今日はほん");
    assert_eq!(press(&mut session, Key::Enter), "今日はほん");
}

#[test]
fn keeps_segments_of_a_learned_sentence() {
    let mut session = session();
    let word = UserWord::new("かさね", "Kasane", WordClass::Noun).unwrap();
    session
        .converter
        .set_user_dictionary(UserDictionary::from_iter([word]));
    let text = "kasanehakanjiharekanjiharekanjiharekanjihare";
    type_text(&mut session, text);
    press(&mut session, Key::Space);
    let segments = clauses(&session);
    assert!(segments.len() > 1);
    press(&mut session, Key::Enter);

    type_text(&mut session, text);
    press(&mut session, Key::Space);
    assert_eq!(clauses(&session), segments);
}

#[test]
fn commits_the_chosen_suggestion_before_the_next_character() {
    let mut session = session_with(Settings::default());
    type_text(&mut session, "kyouhahare");
    press(&mut session, Key::Enter);
    type_text(&mut session, "kyou");
    press(&mut session, Key::Tab);
    assert_eq!(session.view().text(), "今日は晴れ");
    assert_eq!(press(&mut session, Key::Character('d')), "今日は晴れ");
    assert_eq!(session.view().text(), "d");
}

#[test]
fn does_not_learn_a_forgotten_candidate_again() {
    let mut session = session();
    let choose_feeling = |session: &mut Session<DictionaryOnly>| {
        type_text(session, "kanji");
        press(session, Key::Space);
        while clauses(session)[0].0 != "感じ" {
            press(session, Key::Space);
        }
    };
    choose_feeling(&mut session);
    let forget = KeyEvent {
        control: true,
        ..KeyEvent::new(Key::Delete)
    };
    assert!(session.handle(forget).is_handled);
    assert_eq!(press(&mut session, Key::Enter), "感じ");
    assert!(session.converter.history().is_empty());

    // 削除した後に選び直した候補は、学習する。
    choose_feeling(&mut session);
    assert!(session.handle(forget).is_handled);
    press(&mut session, Key::Space);
    press(&mut session, Key::Up);
    assert_eq!(press(&mut session, Key::Enter), "感じ");
    assert_eq!(session.converter.history().len(), 1);
}

#[test]
fn returns_to_kana_after_deleting_the_latin_letters() {
    let mut session = session();
    type_text(&mut session, "kyouA");
    press(&mut session, Key::Backspace);
    type_text(&mut session, "ha");
    assert_eq!(session.view().text(), "今日は");
}

#[test]
fn keeps_characters_without_another_width() {
    let mut session = session();
    type_text(&mut session, "¥");
    press(&mut session, Key::Function(9));
    assert_eq!(session.view().text(), "￥");
    press(&mut session, Key::Function(10));
    assert_eq!(session.view().text(), "¥");

    // 漢字には、英字の表記がない。
    session.reset();
    type_text(&mut session, "漢");
    press(&mut session, Key::Function(9));
    assert_eq!(press(&mut session, Key::Enter), "漢");
}

/// 乱数で作ったキー列を入力し、表示中の文節の読みと、入力した読みの一致を確かめる。
///
/// 一致しない場合は、確定した時に文字を失うか、同じ文字を 2 回入力する。
#[test]
fn keeps_the_reading_for_random_keys() {
    const ROUNDS: usize = 300;
    const MAX_KEYS: usize = 120;
    const CHARACTERS: &str = "aiueokstnhmyrwgzdbpnnaiueokyouhaharekanjiAZ120,.-/[]!?~¥é漢ｶ😀";
    const KANA: &str = "きょうはれかんし゛゛゜っ,.-/[]";
    const KEYS: [Key; 17] = [
        Key::Space,
        Key::Escape,
        Key::Backspace,
        Key::Backspace,
        Key::Delete,
        Key::Tab,
        Key::Left,
        Key::Left,
        Key::Right,
        Key::Up,
        Key::Down,
        Key::Home,
        Key::End,
        Key::Function(7),
        Key::Function(10),
        Key::Kana,
        Key::Enter,
    ];
    let characters: Vec<char> = CHARACTERS.chars().collect();
    let kana: Vec<char> = KANA.chars().collect();
    let mut rules = CustomRules::default();
    assert_eq!(
        rules
            .import("kk\tきん\nnka\tなか\n1\tいち\n!\t、ー\n")
            .added,
        4
    );
    let added = rules.table();
    let converter = converter();
    // 失敗を再現できるように、固定した値から始める xorshift を使う。
    let mut state = 0x1234_5678_9ABC_DEF1_u64;
    let mut random = |limit: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % limit as u64).unwrap()
    };
    for _ in 0..ROUNDS {
        let auto_commit = [AutoCommit::Off, AutoCommit::Late, AutoCommit::Early][random(3)];
        let settings = Settings {
            auto_commit,
            live_conversion: random(5) != 0,
            input_style: [InputStyle::Romaji, InputStyle::Kana][random(2)],
            ..Settings::default()
        };
        let mut session = Session::new(converter.clone(), Delayed::default(), settings);
        if random(2) == 0 {
            session.set_table(added.clone());
        }
        let mut keys = Vec::new();
        for _ in 0..random(MAX_KEYS) {
            let mut event = KeyEvent::new(if random(5) == 0 {
                KEYS[random(KEYS.len())]
            } else {
                Key::Character(characters[random(characters.len())])
            });
            if !matches!(event.key, Key::Character(_)) {
                event.shift = random(3) == 0;
                event.control = random(12) == 0;
            }
            event.kana = (random(4) != 0).then(|| kana[random(kana.len())]);
            keys.push(event);
            let _ = session.handle(event);
            // 言語モデルの結果は、次のキー入力の前に届く場合と、届かない場合がある。
            if random(3) == 0
                && let Some(job) = session.backend.0.last().cloned()
            {
                let request = Request {
                    reading: &job.reading,
                    left_context: &job.left_context,
                };
                session.complete(job.revision, converter.convert(request));
            }
            let segments = match &session.phase {
                Phase::Converting(selection) => &selection.segments,
                Phase::Composing if session.shows_live_conversion() => {
                    &session.live.conversion.segments
                }
                Phase::Composing => continue,
            };
            let shown: String = segments
                .iter()
                .map(|segment| segment.reading.as_str())
                .collect();
            let reading = session.composition.reading(settings.text_style);
            assert_eq!(shown, reading, "{keys:?}");
        }
    }
}
