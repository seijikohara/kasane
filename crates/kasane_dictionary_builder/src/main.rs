//! Mozc の辞書データから、Kasane の変換辞書を作る。
//!
//! 使い方: `kasane_dictionary_builder <Mozc の src/data> <出力ファイル>`
#![forbid(unsafe_code)]

mod mozc;
mod pos;

use std::{env, fs, path::PathBuf};

use anyhow::{Context as _, Result, bail};
use kasane_engine::dictionary::Dictionary;

fn main() -> Result<()> {
    let arguments: Vec<PathBuf> = env::args_os().skip(1).map(PathBuf::from).collect();
    let [source, output] = arguments.as_slice() else {
        bail!("使い方: kasane_dictionary_builder <Mozc の src/data> <出力ファイル>");
    };
    let (builder, skipped) = mozc::read(source)?;
    let bytes = builder.build().context("辞書を作成できない")?;
    let size = bytes.len();

    // 読み取れない辞書を出力しないため、書き込む前に開いて確かめる。
    let dictionary = Dictionary::new(bytes.clone()).context("作成した辞書を読み取れない")?;
    if let Some(directory) = output.parent() {
        fs::create_dir_all(directory)?;
    }
    // 動作中の Kasane は、辞書をメモリマップで参照する。内容を書き換えずに、新しいファイルに
    // 置き換える。
    let temporary = output.with_added_extension("tmp");
    fs::write(&temporary, bytes)
        .and_then(|()| fs::rename(&temporary, output))
        .with_context(|| format!("{} に書き込めない", output.display()))?;
    println!(
        "{}: 単語 {} 件、{size} バイト(除外した単語 {skipped} 件)",
        output.display(),
        dictionary.word_count(),
    );
    Ok(())
}
