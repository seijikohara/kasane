# Kasane の開発に参加する

本書は、Kasane を変更する Rust 開発者のための文書である。

- **言語:** Kasane は、Rust で書かれた macOS のネイティブアプリである。
- **画面:** [GPUI](https://gpui.rs) が、候補ウィンドウと設定画面を GPU で描画する。
- **部品:** 設定画面は、[GPUI Kit](https://crates.io/crates/gpui-kit) の部品で作る。
- **変換:** 変換エンジンは macOS の API に依存しない。言語モデルは llama.cpp で動く。
- **内部の構造:** [設計](docs/architecture.md)に記載する。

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

> [!NOTE]
> 自分の Mac で作成したアプリには、実行の許可は不要である。

`script/bundle` は、次の環境変数を使う。

| 環境変数 | 内容 | 既定値 |
| --- | --- | --- |
| `KASANE_VERSION` | アプリの版 | `Cargo.toml` の版 |
| `BUILD_NUMBER` | `CFBundleVersion` の値 | `1` |
| `KASANE_BUILD` | 設定画面の**このアプリについて**に表示する、ビルドの補足 | 表示しない |
| `CODESIGN_IDENTITY` | 署名に使う証明書の名前 | `-`(アドホック署名) |

ビルドに失敗した場合は、次の表に従う。

| 問題 | 対処 |
| --- | --- |
| `cmake` がない | CMake を導入する。 |
| `xcrun: error: invalid active developer path` と表示される | `xcode-select --install` を実行する。 |
| `script/fetch-assets` がチェックサムの不一致を報告する | もう一度実行する。スクリプトは、`assets/` の一致しないファイルを取得し直す。 |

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

### 応答時間を試験する

統合テストは、候補ウィンドウを画面に表示する。画面にログインした状態で実行する。

統合テスト `input_method` は、模擬の入力先にキー入力を送り、応答時間を測る。
応答時間が次の上限を超えると、テストは失敗する。

| 値 | 上限 | GitHub Actions での判定 |
| --- | --- | --- |
| 中央値 | 10 ms | 判定する |
| 90 パーセンタイル | 50 ms | 判定しない |

- **判定しない理由:** GitHub Actions の runner の仮想マシンは、CPU と GPU を共有する。同じコードでも、90 パーセンタイルが 8 ms から 135 ms まで変わる。
- **90 パーセンタイルの確認:** 変更の前後に、Mac の上で確かめる。

### 実際のアプリへの入力を試験する

`script/test-input-source` は、Kasane を入力ソースに追加し、実際のアプリに入力する。

| アプリ | 確かめる内容 |
| --- | --- |
| テキストエディット、Safari、Google Chrome、ターミナル | 変換、確定、確定した文字列を未確定に戻す操作 |
| システム設定 | 最初の起動で、許可を求める画面が手前にあること |
| Kasane の設定画面 | 入力メニューからの起動、外観、フルスクリーン |

テキストエディットでは、次の内容も確かめる。

- 横書き、縦書き、画面の下端、フルスクリーンでの候補の一覧の位置
- マウスのホイールと、支援技術の「押す」による候補の操作
- 確定した文字列を未確定に戻す操作と、英字に変える操作
- JIS キーボードだけにあるキーの入力
- VoiceOver の起動中の入力

次の値が上限を超えた場合も、試験は失敗する。上限は `script/test-input-source` に定義している。

- 待機中と入力中の、Kasane のメモリ
- 設定画面のメモリ
- 待機中の CPU の使用率

> [!IMPORTANT]
> 試験は、GitHub Actions の runner だけで動く。
> キーボードの設定を変え、画面を操作する試験から、利用者の設定を守るためである。

nightly とリリースのワークフローは、macOS 15、26、27 で試験を行う。

- **リリース:** 試験が成功した場合だけ公開する。
- **nightly:** 試験の結果を待たずに公開する。macOS の runner の待ち時間が長いためである。
- **記録:** 各段階の画面は、ワークフローの実行の artifact `input-source-macos-<版>` に残る。

### 変換の精度を測る

変換の方式を変えた場合は、変更の前後で精度と時間を比較する。

1. [AJIMEE-Bench](https://github.com/azooKey/AJIMEE-Bench) を取得する。
2. 問題のファイルを指定して、次のコマンドを実行する。

   ```sh
   MAX_REVIEWS=4 cargo run --release --package kasane_neural --example evaluate -- \
       assets/kasane.dict AJIMEE-Bench/JWTD_v2/v1/evaluation_items.json assets/zenz.gguf
   ```

現在の値は [README の「性能」](README.md#性能)に記載する。

## ソースコードの構成

| パス | 内容 |
| --- | --- |
| `crates/kasane` | アプリ。InputMethodKit への接続、候補ウィンドウ、設定画面 |
| `crates/kasane/src/settings_window` | 設定画面と、入力ソースに追加する手順のパネル |
| `crates/kasane/src/ui` | 画面の部品。GPUI Kit の部品の設定と、自作の部品 |
| `crates/kasane/src/theme.rs` | 配色。GPUI Kit の部品にも同じ配色を渡す |
| `crates/kasane/assets/theme.json` | GPUI Kit だけが使う配色と、角の丸み |
| `crates/kasane_engine` | 変換エンジン。macOS の API に依存しない |
| `crates/kasane_neural` | 言語モデルによる変換の検証 |
| `crates/kasane_dictionary_builder` | 変換辞書を作るコマンド |
| `resources` | アイコン、`Info.plist`、表示名の翻訳 |
| `script/fetch-assets` | 辞書データと言語モデルを取得する |
| `script/bundle` | アプリのバンドルを作成し、署名する |
| `script/install` | 作成したアプリを設置し、macOS に登録する |
| `script/test-input-source` | 入力ソースに追加したアプリで、実際のアプリに入力する |
| `script/third-party-licenses` | アプリに含まれる、第三者のソフトウェアとデータのライセンスを出力する |
| `script/Apache-2.0.txt` | ライセンスの文を含まない crate のために、上のコマンドが出力する文 |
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

- **使い方の例:** 変換エンジンの公開するモジュールには、使い方の例を付ける。`cargo test` が、例をテストとして実行する。
- **設定画面の部品:** GPUI Kit に同じ役割の部品がある場合は、GPUI Kit の部品を使う。自作する場合は、理由をコメントに書く。
- **crate の版:** 最新の版を使う。`cargo update --dry-run --verbose` は、新しい版がある crate を一覧にする。
- **古い版の crate:** ほかの crate が古い版を求める場合は、理由を `Cargo.toml` の項目の上に書く。
- **使わない crate:** コードが使わない crate と feature を削除する。
- **専用の型:** 番号のように、整数で表す値には専用の型を作る。
- **フィールド:** 値の条件を保つ型は、フィールドを公開しない。
- **panic の条件:** 添字の範囲外で panic する公開関数は、条件を `# Panics` に書く。
- **`nursery` の誤った指摘:** 理由を付けた `#[expect]` で抑える。`nursery` は、開発中の lint を含むためである。
- **`redundant_pub_crate`:** 使わない。rustc の `unreachable_pub` と逆の書き方を求めるためである。
- **`unsafe`:** macOS の API を呼び出す `crates/kasane` だけで使う。ほかの crate は `#![forbid(unsafe_code)]` を指定する。

> [!WARNING]
> 入力メソッドが異常終了すると、入力中の文字列が失われる。
> キー入力、設定、辞書、学習履歴の内容によらず、panic しないコードを書く。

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

- **タグの形式:** `vYYYY.MM.DD-N` である。例は `v2026.12.28-1` である。
- **日付:** 日本時間の日付である。
- **番号:** `N` は同じ日のリリースの番号であり、1 から始まる。

| 状況 | 操作 |
| --- | --- |
| 同じコミットをもう一度ビルドする | `gh workflow run release.yml --ref main` を実行する。リリースは、次の番号を使う。 |
| [Homebrew tap](https://github.com/seijikohara/homebrew-tap) の 1 日 1 回の確認を待たずに、cask を更新する | `gh workflow run update.yml --repo seijikohara/homebrew-tap` を実行する。 |
| リリースのワークフローが失敗した | 原因を直し、ワークフローを再実行する。失敗した場合、リリースは公開されない。 |
| nightly のワークフローが失敗した | 原因を直し、ワークフローを再実行する。前回の nightly が残る。 |

## 保護するブランチとタグ

[ruleset](https://github.com/seijikohara/kasane/rules) が、ブランチとリリースのタグを保護する。
保護は、管理者を含む全員に適用する。

| ruleset | 対象 | 規則 |
| --- | --- | --- |
| `develop` | `develop` | 削除と force push を禁止する。変更には、プルリクエスト、検査の成功、直線の履歴が必要である。 |
| `main` | `main` | 削除と force push を禁止する。変更には、プルリクエスト、検査の成功、マージコミットが必要である。 |
| `release tags` | `v*` | タグの移動と削除を禁止する。 |

タグ `nightly` は保護しない。nightly のビルドのたびに移動するためである。

## 文書を書く

コメント、文書、コミットメッセージ、プルリクエストは、日本語の常体で書く。
識別子と、`feat` や `fix` のようなコミットメッセージの種別は英語で書く。

[文書の基準](https://github.com/seijikohara/homebrew-tap/blob/main/docs/document-standard.md)は、Homebrew tap のすべてのアプリに適用する。
主な規則は次のとおりである。

- **文:** 1 つの文に 1 つの事実を書く。能動態を使い、60 文字以内とする。
- **名詞:** 指示代名詞を使わず、名詞を繰り返す。
- **事実:** 測定した値と条件を書く。意見と推量を書かない。
- **形式:** 長い説明より、リストと表を優先する。
- **README:** アプリが使う人のために何をするかを書く。技術要素は本書と[設計](docs/architecture.md)に書く。
