//! 設定画面のアプリの起動。

use anyhow::Result;

fn main() -> Result<()> {
    env_logger::init();
    kasane::settings_window::run()
}
