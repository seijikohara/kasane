//! AJIMEE-Bench で変換の精度と時間を測る。
//!
//! 使い方:
//! `cargo run --release --example evaluate -- <辞書> <evaluation_items.json> [モデル]`
//!
//! モデルを省略すると、辞書だけを使う変換を測る。環境変数 `MAX_REVIEWS` で、1 回の
//! 変換でモデルを呼び出す回数の上限を変える。環境変数 `VERBOSE` を設定すると、誤った
//! 変換を表示する。

use std::{
    env,
    error::Error,
    fs,
    path::Path,
    time::{Duration, Instant},
};

use kasane_engine::{
    converter::{Converter, Effort, Request},
    dictionary::Dictionary,
    kana,
};
use kasane_neural::Zenz;
use serde::Deserialize;

/// 指定がない場合の、モデルを呼び出す回数の上限。
const DEFAULT_MAX_REVIEWS: usize = 5;

/// AJIMEE-Bench の 1 件の問題。
#[derive(Deserialize)]
struct Item {
    context_text: String,
    input: String,
    expected_output: Vec<String>,
}

fn main() -> Result<(), Box<dyn Error>> {
    let mut arguments = env::args_os().skip(1);
    let (Some(dictionary), Some(items)) = (arguments.next(), arguments.next()) else {
        return Err("辞書と問題のファイルを指定する".into());
    };
    let mut model = arguments
        .next()
        .map(|path| Zenz::load(Path::new(&path)))
        .transpose()?;
    let max_reviews =
        env::var("MAX_REVIEWS").map_or(Ok(DEFAULT_MAX_REVIEWS), |text| text.parse())?;
    let is_verbose = env::var_os("VERBOSE").is_some();
    let converter = Converter::new(Dictionary::new(fs::read(dictionary)?)?);
    let items: Vec<Item> = serde_json::from_str(&fs::read_to_string(items)?)?;

    let mut correct = 0;
    let mut times: Vec<Duration> = Vec::new();
    for item in &items {
        let reading = kana::to_hiragana(&item.input);
        let request = Request {
            reading: &reading,
            left_context: &item.context_text,
        };
        let start = Instant::now();
        let conversion = match &mut model {
            Some(model) => {
                converter.convert_with_model(request, model, Effort { max_reviews }, &|| false)
            }
            None => converter.convert(request),
        };
        times.push(start.elapsed());
        let surface = conversion.surface();
        if item.expected_output.contains(&surface) {
            correct += 1;
        } else if is_verbose {
            println!("誤 {surface}\n正 {}\n", item.expected_output.join(" / "));
        }
    }
    times.sort_unstable();
    println!(
        "正解 {correct}/{}、変換時間の中央値 {:.0?}、90 パーセンタイル {:.0?}、99 パーセンタイル {:.0?}",
        items.len(),
        times[times.len() / 2],
        times[times.len() * 9 / 10],
        times[times.len() * 99 / 100],
    );
    Ok(())
}
