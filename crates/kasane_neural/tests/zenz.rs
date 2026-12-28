//! 実際のモデルと辞書を使う統合テスト。
//!
//! `script/fetch-assets` で取得するファイルが必要なため、通常の `cargo test` では実行
//! しない。次のコマンドで実行する。
//!
//! ```sh
//! cargo test --release --package kasane_neural -- --ignored
//! ```
#![allow(clippy::unwrap_used, reason = "失敗した時にテストを終える")]

use std::{fs, path::PathBuf};

use kasane_engine::{
    converter::{Converter, Effort, Request},
    dictionary::Dictionary,
    model::{LanguageModel as _, Review, ReviewRequest},
    user_dictionary::{UserDictionary, UserWord, WordClass},
};
use kasane_neural::Zenz;

fn asset(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets")
        .join(name)
}

fn zenz() -> Zenz {
    Zenz::load(&asset("zenz.gguf")).unwrap()
}

fn converter() -> Converter {
    Converter::new(Dictionary::new(fs::read(asset("kasane.dict")).unwrap()).unwrap())
}

fn convert(converter: &Converter, model: &mut Zenz, reading: &str, left_context: &str) -> String {
    converter
        .convert_with_model(
            Request {
                reading,
                left_context,
            },
            model,
            Effort { max_reviews: 10 },
            &|| false,
        )
        .surface()
}

/// トークナイザの設定を上書きして読み込むため、llama.cpp の更新で動作が変わる可能性が
/// ある。変換の結果で、読み込みが正しいことを確かめる。
#[test]
#[ignore = "script/fetch-assets で取得するファイルが必要"]
fn converts_with_the_context() {
    let (converter, mut model) = (converter(), zenz());
    for (left_context, reading, surface) in [
        (
            "",
            "かいしゃのほうしんをかいていする",
            "会社の方針を改定する",
        ),
        ("", "にせんにじゅうろくねん", "2026年"),
        ("夏は風物詩の", "はなびをみる", "花火を見る"),
    ] {
        assert_eq!(
            convert(&converter, &mut model, reading, left_context),
            surface
        );
    }
}

#[test]
#[ignore = "script/fetch-assets で取得するファイルが必要"]
fn reviews_a_candidate() {
    let mut model = zenz();
    let mut review = |candidate, preferred: &[std::ops::Range<usize>]| {
        model
            .review(ReviewRequest {
                reading: "きょうはいいてんき",
                left_context: "",
                candidate,
                preferred,
            })
            .unwrap()
    };
    assert_eq!(review("今日はいい天気", &[]), Review::Accepted);
    let Review::Revise { prefix, .. } = review("教派いい天気", &[]) else {
        panic!("誤った候補が認められた");
    };
    assert_eq!(prefix, "今");
    assert_eq!(review("今日はいい天気", &[0..6, 9..15]), Review::Accepted);
}

#[test]
#[ignore = "script/fetch-assets で取得するファイルが必要"]
fn keeps_a_word_of_the_user() {
    let (converter, mut model) = (converter(), zenz());
    let word = UserWord::new("こはら", "小原", WordClass::FamilyName).unwrap();
    converter.set_user_dictionary(UserDictionary::from_iter([word]));
    let surface = convert(&converter, &mut model, "こはらさんにれんらくする", "");
    assert_eq!(surface, "小原さんに連絡する");
}
