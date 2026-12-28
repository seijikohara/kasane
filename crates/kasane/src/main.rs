//! アプリの起動。
//!
//! | 引数 | 処理 |
//! | --- | --- |
//! | なし | 入力メソッドを起動する。macOS が、入力メソッドを選んだ時に起動する。 |
//! | `--settings` | 設定画面を開く。 |
//! | `--register` | macOS にアプリを登録し、入力ソースとして有効にする。 |
//! | `--version` | 版を表示する。 |

use std::{env, path::Path};

use anyhow::{Context as _, Result, bail};
use kasane::{
    REGISTER_ARGUMENT, SETTINGS_ARGUMENT, VERSION, input_method, input_source, settings_window,
};
use objc2_foundation::NSBundle;

fn main() -> Result<()> {
    env_logger::init();
    let argument = env::args().nth(1);
    match argument.as_deref() {
        None => input_method::run(),
        Some(SETTINGS_ARGUMENT) => settings_window::run(),
        Some(REGISTER_ARGUMENT) => register(),
        Some("--version") => {
            println!("Kasane {VERSION}");
            Ok(())
        }
        // LaunchServices は、`-psn_` または `-NS` で始まる引数を渡すことがある。
        Some(argument) if argument.starts_with("-psn_") || argument.starts_with("-NS") => {
            input_method::run()
        }
        Some(argument) => bail!("不明な引数である: {argument}"),
    }
}

/// 実行中のアプリを、入力ソースとして登録する。
fn register() -> Result<()> {
    let bundle = NSBundle::mainBundle();
    let identifier = bundle
        .bundleIdentifier()
        .context("アプリのバンドルから起動していない")?;
    input_source::register(
        Path::new(&bundle.bundlePath().to_string()),
        &identifier.to_string(),
    )?;
    println!("入力ソースに Kasane を追加した。");
    Ok(())
}
