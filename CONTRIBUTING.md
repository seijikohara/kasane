# Kasane の開発に参加する

本書は、Kasane を変更する Rust 開発者のための文書である。
内部の構造は[設計](docs/architecture.md)に記載する。

## ソースからビルドする

次のツールが必要である。

| ツール | 用途 | 導入の方法 |
| --- | --- | --- |
| [rustup](https://rustup.rs) | Rust のビルド。版は `rust-toolchain.toml` が選ぶ。 | 公式サイトの手順に従う |
| Xcode Command Line Tools | リンカーと macOS SDK | `xcode-select --install` |
| CMake | 言語モデルを動かす llama.cpp のビルド | `brew install cmake` |

Xcode の本体は不要である。GPUI のシェーダーを、アプリの起動時にコンパイルするためである。

1. 辞書データと言語モデルを取得する。通信量は約 170 MB である。

   ```sh
   script/fetch-assets
   ```

2. アプリのバンドル `target/bundle/Kasane.app` を作成する。

   ```sh
   script/bundle
   ```

3. `~/Library/Input Methods` に設置し、macOS に登録する。設置済みの Kasane は置き換わる。

   ```sh
   script/install
   ```

4. 初めて設置した場合は、[入力ソースに追加する](README.md#入力ソースの追加)。

自分の Mac で作成したアプリには、実行の許可は不要である。

ビルドが `cmake` の不在で失敗した場合は、CMake を導入する。
`xcrun: error: invalid active developer path` で失敗した場合は、`xcode-select --install` を実行する。
`script/fetch-assets` がチェックサムの不一致を報告した場合は、`assets/` の該当ファイルを削除し、もう一度実行する。

## 変更を確認する

| 作業 | コマンド |
| --- | --- |
| 書式を確認する | `cargo fmt --all --check` |
| lint を実行する | `cargo clippy --workspace --all-targets --all-features -- -D warnings` |
| 単体テストを実行する | `cargo test --workspace` |
| 言語モデルのテストを実行する | `cargo test --release --package kasane_neural -- --ignored` |
| 画面を使う統合テストを実行する | `cargo test --release --package kasane --test input_method --test panel_window` |
| ターミナルで変換を試す | `cargo run --release --package kasane_engine --example convert -- assets/kasane.dict` |
| 文書の画像を作り直す | `cargo run --release --package kasane --example screenshots -- docs/images` |

統合テストは、候補ウィンドウを画面に表示する。画面にログインした状態で実行する。
`input_method` は、模擬の入力先にキー入力を送る。応答時間を測り、次の上限を超えた場合に失敗する。

| 値 | 上限 |
| --- | --- |
| 中央値 | 10 ms |
| 90 パーセンタイル | 50 ms |

GitHub Actions では、中央値だけを判定する。
runner の仮想マシンは CPU と GPU を共有し、90 パーセンタイルが同じコードでも 8 ms から 135 ms まで変わるためである。
90 パーセンタイルは、変更の前後で Mac の上で確かめる。

### 実際のアプリへの入力を試験する

`script/test-input-source` は、Kasane を入力ソースに追加し、次のアプリに入力する。

- テキストエディット
- Safari
- Google Chrome
- ターミナル

最初の起動では、許可を求めるシステム設定が手前にあることを確かめる。
テキストエディットでは、次の内容も確かめる。

- 横書き、縦書き、画面の下端、フルスクリーンでの候補の一覧の位置
- マウスのホイールと、支援技術の「押す」による候補の操作
- 確定した文字列を未確定に戻す操作と、英字に変える操作
- JIS キーボードだけにあるキーの入力
- VoiceOver の起動中の入力

次の値が上限を超えた場合も失敗する。上限は、`script/test-input-source` に定義している。

- 待機中と入力中の、Kasane のメモリ
- 設定画面のメモリ
- 待機中の CPU の使用率

試験は、キーボードの設定を変え、画面を操作する。利用者の設定を守るため、GitHub Actions の runner だけで動く。
nightly とリリースのワークフローは、macOS 15、26、27 で試験を行う。
リリースは、試験が成功した場合だけ公開する。
各段階の画面は、ワークフローの実行の artifact `input-source-macos-<版>` に残る。

### 変換の精度を測る

変換の方式を変えた場合は、変更の前後で精度と時間を比較する。

1. [AJIMEE-Bench](https://github.com/azooKey/AJIMEE-Bench) を取得する。
2. 問題のファイルを指定して、次のコマンドを実行する。

   ```sh
   MAX_REVIEWS=4 cargo run --release --package kasane_neural --example evaluate -- \
       assets/kasane.dict AJIMEE-Bench/JWTD_v2/v1/evaluation_items.json assets/zenz.gguf
   ```

現在の値は [README](README.md#性能) に記載する。

## ソースコードの構成

| パス | 内容 |
| --- | --- |
| `crates/kasane` | アプリ。InputMethodKit への接続、候補ウィンドウ、設定画面 |
| `crates/kasane_engine` | 変換エンジン。macOS の API に依存しない |
| `crates/kasane_neural` | 言語モデルによる変換の検証 |
| `crates/kasane_dictionary_builder` | 変換辞書を作るコマンド |
| `resources` | アイコン、`Info.plist`、表示名の翻訳 |
| `script/fetch-assets` | 辞書データと言語モデルを取得する |
| `script/bundle` | アプリのバンドルを作成し、署名する |
| `script/install` | 作成したアプリを設置し、macOS に登録する |
| `script/test-input-source` | 入力ソースに追加したアプリで、実際のアプリに入力する |
| `.github/workflows/ci.yml` | プルリクエストと `develop` のコミットを検査する |
| `.github/workflows/build.yml` | nightly とリリースのために、テストとビルドを行う |
| `.github/workflows/input-source.yml` | nightly とリリースのために、実際のアプリへの入力を試験する |
| `.github/workflows/nightly.yml` | nightly のビルドを置き換える |
| `.github/workflows/release.yml` | リリースを公開する |

## コードを書く

Rust のコードは、次の公式の指針に従う。

| 指針 | 確認の方法 |
| --- | --- |
| [Rust Style Guide](https://doc.rust-lang.org/style-guide/) | `cargo fmt` |
| [Clippy](https://doc.rust-lang.org/clippy/) の `all`、`pedantic`、`nursery` | `cargo clippy` |
| [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/checklist.html) | レビューと `cargo doc` |

変換エンジンの公開するモジュールには、使い方の例を付ける。例は `cargo test` がテストとして実行する。
番号のように、整数で表す値には専用の型を作る。
値の条件を保つ型は、フィールドを公開しない。添字の範囲外で panic する公開関数は、条件を `# Panics` に書く。

Clippy の `nursery` は、開発中の lint を含む。誤った指摘は、理由を付けた `#[expect]` で抑える。
`redundant_pub_crate` は、rustc の `unreachable_pub` と逆の書き方を求めるため、使わない。

`unsafe` は、macOS の API を呼び出す `crates/kasane` だけで使う。ほかの crate は `#![forbid(unsafe_code)]` を指定する。
入力メソッドが異常終了すると、入力中の文字列が失われる。キー入力、設定、辞書、学習履歴の内容によらず、panic しないコードを書く。

## 文章を書く

コメント、文書、コミットメッセージ、プルリクエストは、日本語の常体で書く。
一文に一つの内容を書き、能動態を使う。
識別子と、`feat` や `fix` のようなコミットメッセージの種別は英語で書く。

## ブランチ

| ブランチ | 内容 | 新しいコミットが公開するもの |
| --- | --- | --- |
| `develop` | 最新の状態。既定のブランチである。 | プレリリース `nightly`。前回のビルドを置き換える。 |
| `main` | リリースした状態 | 新しいタグを持つリリース |

変更を提案する手順は次のとおりである。

1. `develop` からブランチを作成する。
2. [Conventional Commits](https://www.conventionalcommits.org/ja/v1.0.0/) の形式でコミットする。
3. `develop` へのプルリクエストを作成する。
4. 検査が成功した後に、**Squash and merge** または **Rebase and merge** でマージする。

## リリースを公開する

1. `develop` から `main` へのプルリクエストを作成する。

   ```sh
   gh pr create --base main --head develop --title "リリース" --body ""
   ```

2. 検査が成功した後に、**Create a merge commit** でマージする。

リリースのワークフローは、コミットのテスト、ビルド、タグの作成、リリースの公開を行う。
タグの形式は `vYYYY.MM.DD-N` である。例は `v2026.12.28-1` である。
日付は日本時間である。`N` は同じ日のリリースの番号であり、1 から始まる。

同じコミットをもう一度ビルドするには、`gh workflow run release.yml --ref main` を実行する。
新しいリリースは、次の番号を使う。

[Homebrew tap](https://github.com/seijikohara/homebrew-tap) は、1 日に 1 回、新しいリリースを確認する。
すぐに cask を更新するには、`gh workflow run update.yml --repo seijikohara/homebrew-tap` を実行する。

リリースのワークフローが失敗した場合、リリースは公開されない。原因を直し、ワークフローを再実行する。
nightly のワークフローが失敗した場合は、前回の nightly が残る。

## 保護するブランチとタグ

[ruleset](https://github.com/seijikohara/kasane/rules) が、ブランチとリリースのタグを保護する。
保護は、管理者を含む全員に適用する。

| ruleset | 対象 | 規則 |
| --- | --- | --- |
| `develop` | `develop` | 削除と force push を禁止する。変更には、プルリクエスト、検査の成功、直線の履歴が必要である。 |
| `main` | `main` | 削除と force push を禁止する。変更には、プルリクエスト、検査の成功、マージコミットが必要である。 |
| `release tags` | `v*` | タグの移動と削除を禁止する。 |

タグ `nightly` は保護しない。nightly のビルドのたびに移動するためである。
