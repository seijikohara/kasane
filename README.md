<div align="center">

<img src="docs/images/icon.png" alt="" width="112">

# Kasane

**ライブ変換とローカル AI を備えた、macOS 専用の日本語入力メソッド**

[![CI](https://github.com/seijikohara/kasane/actions/workflows/ci.yml/badge.svg?branch=develop)](https://github.com/seijikohara/kasane/actions/workflows/ci.yml)
[![最新のリリース](https://img.shields.io/github/v/release/seijikohara/kasane?label=release)](https://github.com/seijikohara/kasane/releases/latest)
[![ライセンス](https://img.shields.io/github/license/seijikohara/kasane)](LICENSE)

[インストール](#インストール) | [ユーザーガイド](docs/guide.md) | [設計](docs/architecture.md) | [開発への参加](CONTRIBUTING.md)

</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/live-conversion-dark.png">
  <img src="docs/images/live-conversion-light.png" alt="ローマ字の入力の途中で、漢字かな交じり文を表示する">
</picture>

Kasane は、Apple シリコンを搭載した Mac のための日本語入力メソッドである。
Rust で書かれたネイティブアプリであり、[GPUI](https://gpui.rs) が候補ウィンドウと設定画面を GPU で描画する。

- **ライブ変換:** 入力の途中で変換の結果を表示する。スペースキーを押さずに、文を書き進められる。
- **ローカル AI:** Mac の中で動く言語モデルが、直前の文章に合う変換を選ぶ。
- **外部への送信なし:** アプリは通信の機能を持たない。入力した内容は Mac の外に出ない。
- **速い応答:** キー入力の応答時間は、中央値で約 1 ミリ秒である。
- **少ないメモリ:** 待機中のメモリは約 20 MB である。言語モデルの使用中も約 90 MB に収まる。
- **ローマ字入力とかな入力:** 入力の方式を設定で選べる。ローマ字の割り当ても追加できる。
- **学習とユーザー辞書:** 選んだ候補を次の変換で優先する。他の入力メソッドの辞書も読み込める。

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/candidates-dark.png">
  <img src="docs/images/candidates-light.png" alt="「川に橋を」に続く「かける」を、文脈に合う「架ける」に変換する">
</picture>

## インストール

Apple シリコンを搭載した Mac と、macOS 14 以降が必要である。
Intel プロセッサを搭載した Mac には対応しない。
リリースと nightly のビルドは、macOS 15、26、27 で自動的に試験する。試験は、入力ソースに追加した Kasane で、実際のアプリに入力する。
macOS 14 での動作は未確認である。

### Homebrew によるインストール

1. 次のコマンドを実行する。

   ```sh
   brew install --cask seijikohara/tap/kasane
   ```

2. [アプリの実行を許可する](#アプリの実行の許可)。
3. [入力ソースを追加する](#入力ソースの追加)。

アプリを更新するには、`brew upgrade --cask kasane` を実行する。
更新の後は、ログアウトしてからログインする。実行中の Kasane を、新しい版に置き換えるためである。

アプリを削除するには、`brew uninstall --cask kasane` を実行する。
`--zap` を付けると、設定、ユーザー辞書、学習履歴も削除する。

開発中の版を使うには、cask `seijikohara/tap/kasane@nightly` を指定する。
nightly は、`develop` ブランチの最新のコミットのビルドである。
2 つの cask のうち、インストールできるのは 1 つだけである。

### Homebrew を使わないインストール

1. 次のどちらかをダウンロードする。

   | ビルド | 内容 | ダウンロード |
   | --- | --- | --- |
   | リリース | `main` ブランチの最新のリリース | [`Kasane-arm64.zip`](https://github.com/seijikohara/kasane/releases/latest/download/Kasane-arm64.zip) |
   | nightly | `develop` ブランチの最新のコミット | [`Kasane-nightly-arm64.zip`](https://github.com/seijikohara/kasane/releases/download/nightly/Kasane-nightly-arm64.zip) |

2. アーカイブを展開し、`Kasane.app` を `~/Library/Input Methods` に移動する。
   Finder でディレクトリを開くには、<kbd>⇧⌘G</kbd> を押してパスを入力する。
3. [アプリの実行を許可する](#アプリの実行の許可)。
4. [入力ソースを追加する](#入力ソースの追加)。

アプリを更新するには、同じ手順を繰り返し、ログアウトしてからログインする。
Kasane は自動で更新しない。

### アプリの実行の許可

Kasane は Apple の公証を受けていないため、macOS は最初の起動を止める。
公証には有料の Apple Developer アカウントが必要であり、本プロジェクトは取得していない。
リポジトリを信頼する場合に限り、次の手順で実行を許可する。

1. 次のコマンドを実行し、表示された警告で**完了**を選ぶ。
   強調された**ゴミ箱に入れる**は選ばない。Kasane がゴミ箱に移るためである。

   ```sh
   open ~/Library/Input\ Methods/Kasane.app
   ```

2. **システム設定**の**プライバシーとセキュリティ**を開く。
3. **セキュリティ**の項目で、Kasane のメッセージの横にある**このまま開く**を選ぶ。
   ボタンは、手順 1 から約 1 時間で消える。
4. ログインパスワードを入力する。

許可したアプリが起動すると、Kasane の設定画面が開く。
macOS は更新のたびに許可を求める。2 つのビルドを同じアプリとして識別できないためである。
Apple の[サポート文書](https://support.apple.com/ja-jp/102445)に、手順の詳しい説明がある。

### 入力ソースの追加

最初の起動の時に、Kasane の設定画面と、システム設定の**キーボード**の画面が開く。

システム設定が「“Kasane” を有効にすること」の許可を求めた場合は、**許可**を選ぶ。追加は完了である。
macOS 27 のように許可を求めない場合は、次の手順で追加する。

1. **システム設定** > **キーボード**を開き、**入力ソース**の**編集…**を選ぶ。
2. 左下の **+** を選び、**日本語**の **ひらがな (Kasane)** を追加する。

追加するまで、Kasane の設定画面に次の案内を表示する。
案内の**キーボードの設定を開く**を選ぶと、システム設定が設定画面を覆う間、画面の下端の小さなパネルにも手順を表示する。
macOS 27 では、選ばなくてもパネルを表示する。
追加した後は、案内とパネルが次の操作の説明に変わる。入力メニューで **ひらがな (Kasane)** を選ぶと、入力できる。

![入力ソースに追加する手順を表示した設定画面](docs/images/settings-input-source-light.png)

一覧に Kasane がない場合は、ログアウトしてからログインし、手順 1 に戻る。
macOS は、ログインの時に入力メソッドを検索するためである。

### ダウンロードしたファイルの検証

GitHub は、各ビルドの作成元の記録に署名する。
ダウンロードしたファイルが本リポジトリの成果物であることを確認するには、展開の前に次のコマンドを実行する。

```sh
gh attestation verify Kasane-arm64.zip --repo seijikohara/kasane
```

nightly の場合は、nightly のアーカイブの名前を指定する。
コマンドがエラーを報告した場合は、アーカイブを削除し、もう一度ダウンロードする。

## 最初の操作

| 目的 | 操作 |
| --- | --- |
| 日本語を入力する | ローマ字を入力し(かな入力は[設定](docs/guide.md#かなで入力する)で選ぶ)、表示された変換を <kbd>return</kbd> で確定する |
| 別の候補を選ぶ | <kbd>space</kbd> を押し、<kbd>↑</kbd> と <kbd>↓</kbd> または数字キーで選ぶ |
| 文節の区切りを変える | 変換中に <kbd>⇧←</kbd> と <kbd>⇧→</kbd> を押す |
| 予測した続きを入力する | <kbd>tab</kbd> で選び、<kbd>return</kbd> で確定する |
| 確定した文字列を変換し直す | 文字列を選択し、<kbd>⌃⇧R</kbd> を押す |
| ひらがなに戻す | <kbd>⌃J</kbd> または <kbd>F6</kbd> を押す |
| 設定を変える | 入力メニューの**設定…**を選ぶ |

[ユーザーガイド](docs/guide.md)に、すべてのキー操作、設定、ユーザー辞書の説明がある。

## プライバシー

- アプリは通信の機能を持たない。変換は Mac の中だけで行う。
- 言語モデルは、挿入位置の前にある最大 40 文字を変換の手がかりに使う。参照は設定で止められる。
- 確定した文字列を未確定に戻す時は、設定に関係なく、挿入位置の直前の文字列を読み取る。用途は、確定した文字列との比較だけである。
- 選択した文字列を変換し直す時は、設定に関係なく、選択した文字列を読み取る。用途は、読みの推定と変換だけである。
- 学習履歴、ユーザー辞書、ローマ字の割り当て、設定は `~/Library/Application Support/Kasane` に保存する。他のユーザーは読み取れない。
- パスワードの入力中は、変換を学習しない。入力欄の文章も参照しない。

## 性能

変換の精度は、[AJIMEE-Bench](https://github.com/azooKey/AJIMEE-Bench) の 200 問で測定した。
値は、第 1 候補が正解の 1 つと完全に一致した割合である。

| 設定 | 正解率 | 変換時間の中央値 | 99 パーセンタイル |
| --- | --- | --- | --- |
| AI 変換を使う | 84.5% | 15 ms | 68 ms |
| AI 変換を使わない | 55.5% | 0.15 ms | 0.75 ms |

キー入力の処理は、変換の終わりを最大 24 ミリ秒だけ待つ。
時間内に終わらない変換は、キー入力を止めずに続け、終わった時に表示へ反映する。

| 測定の対象 | 結果 |
| --- | --- |
| キー入力の応答時間(中央値) | 0.6 ms から 1.7 ms |
| キー入力の応答時間(90 パーセンタイル) | 14 ms から 21 ms |
| メモリ(待機中) | 20 MB |
| メモリ(言語モデルの使用中の最大) | 86 MB から 92 MB |
| メモリ(設定画面) | 25 MB |
| CPU の使用率(待機中) | 0.0% |

測定には、M2 Pro を搭載した Mac と macOS 26 を使用した。範囲で示した値は、20 回の測定の最小と最大である。
応答時間とメモリ(言語モデルの使用中の最大)は、入力先のアプリを模したテストで測定した。
メモリは、macOS が `phys_footprint` として記録する値である。辞書のように、必要な時にファイルから読み直せる部分を含まない。
言語モデルは、最後の変換から 3 分が経過するとメモリから解放する。

## 制限

- **ローマ字の割り当ては綴りとかなの組だけ:** 変換の後に綴りの一部を残す割り当ては追加できない。
- **かな入力は JIS 配列だけ:** 親指シフトなど、ほかのかなの配列には対応しない。
- **選択した文字列の再変換は 40 文字まで:** 空白または改行を含む文字列、読みが分からない文字列、日本語の文字を含まない文字列は再変換できない。
- **英数キーの 2 回押しは未対応:** macOS は英数キーを入力メソッドに渡さず、英字の入力ソースに切り替える。英字には <kbd>F10</kbd> で変える。
- **画面は日本語だけ:** macOS の言語に関係なく、設定画面とメニューを日本語で表示する。システム設定の項目の名前だけは、日本語以外の macOS では英語で示す。
- **公証なし:** インストールと更新のたびに、実行の許可が必要である。

## 参考にしたプロジェクト

| プロジェクト | 参考にした内容 |
| --- | --- |
| [azooKey](https://github.com/azooKey/azooKey-Desktop) | ライブ変換と、言語モデルで変換を検証する方式 |
| [Mozc](https://github.com/google/mozc) | 辞書データと、辞書による変換の方式 |
| [zenz](https://huggingface.co/Miwa-Keita/zenz-v3.2-small-gguf) | かな漢字変換の言語モデル |

## ライセンス

Kasane のソースコードは [MIT ライセンス](LICENSE)で公開する。
アプリは、別のライセンスを持つ次のデータを含む。

| データ | ライセンス |
| --- | --- |
| 言語モデル [zenz-v3.2-small](https://huggingface.co/Miwa-Keita/zenz-v3.2-small-gguf) | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/deed.ja) |
| [Mozc](https://github.com/google/mozc) の辞書データ | BSD 3-Clause と、辞書の原典のライセンス |

依存ライブラリとデータのライセンスは、設定画面の**このアプリについて**から読める。
ファイルは、アプリの中の `Contents/Resources/ThirdPartyLicenses.txt` にある。
