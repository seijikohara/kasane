//! アプリの起動。
//!
//! | 引数 | 処理 |
//! | --- | --- |
//! | なし | 入力メソッドを起動する。macOS は、入力ソースを選んだ時に起動する。 |
//! | `--settings` | 設定画面を開く。 |
//! | `--register` | macOS にアプリを登録し、入力ソースへの追加を要求する。 |
//! | `--version` | 版を表示する。 |

use std::env;

use anyhow::{Result, bail};
use kasane::{
    REGISTER_ARGUMENT, SETTINGS_ARGUMENT, VERSION, input_method, input_source, settings_window,
};

fn main() -> Result<()> {
    env_logger::init();
    let argument = env::args().nth(1);
    match argument.as_deref() {
        None => input_method::run(),
        Some(SETTINGS_ARGUMENT) => settings_window::run(),
        Some(REGISTER_ARGUMENT) => {
            if input_source::register()? {
                println!("入力ソースに Kasane を追加した。");
            } else {
                println!(
                    "Kasane を登録した。システム設定が確認を求めた場合は「許可」を選ぶ。\n\
                     求めない場合は「キーボード」の「入力ソース」の「編集…」で、「日本語」の\
                     「ひらがな (Kasane)」を追加する。"
                );
            }
            Ok(())
        }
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
