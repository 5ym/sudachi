# sudachi

[Sudachi.rs](https://github.com/WorksApplications/sudachi.rs) を使った日本語形態素解析 CLI です。CLI は Cargo でインストールし、SudachiDict は初回実行時に自動取得します。Docker イメージでは実行ファイルと辞書を別ファイルとして配置します。

## Install

Rust 1.89 以降と Cargo をインストールした環境で:

~~~sh
cargo install --git https://github.com/5ym/sudachi
~~~

Cargo の bin ディレクトリ（通常は `~/.cargo/bin`）に PATH が通っていれば、すぐに実行できます。

~~~sh
echo "すもももももももものうち。京都大学に行った。" | sudachi
~~~

辞書は初回実行時に SudachiDict の固定バージョンをダウンロードし、OS 標準のユーザーキャッシュに保存します。2 回目以降はキャッシュを再利用します。辞書のバージョンはリポジトリの `sudachidict.version` で管理され、CLI の更新後に新しい辞書バージョンへ切り替わります。

## Usage

### 分かち書き

~~~sh
echo "外国人参政権について附属機関で議論した" | sudachi -w
~~~

### 分割単位（A / B / C）

~~~sh
echo "選挙管理委員会" | sudachi -m A -w
echo "選挙管理委員会" | sudachi -m C -w
~~~

デフォルトは C です。

### 全フィールドを出力

~~~sh
echo "ふとんがふっとんだ" | sudachi -a
~~~

### ファイル入出力

~~~sh
sudachi input.txt -o output.txt
~~~

### 文分割・デバッグ

本家CLIと同じ `--split-sentences` を利用できます。

~~~sh
sudachi --split-sentences yes input.txt
sudachi --split-sentences no input.txt
sudachi --split-sentences only input.txt
sudachi --debug input.txt
~~~

### 設定ファイル・リソースディレクトリ

本家CLI互換の `-r/--config-file` と `-p/--resource_dir` も利用できます。辞書は `-l/--dict` または `SUDACHI_DICT_PATH` で指定できます。

~~~sh
sudachi -r ./sudachi.json -p ./resources -l ./system.dic
~~~

### 辞書を明示する

通常は不要ですが、独自辞書を使う場合は `--dict`（`-l`）で指定できます。

~~~sh
sudachi --dict /path/to/system.dic
~~~

環境変数 `SUDACHI_DICT_PATH` でも指定できます。Docker イメージでは辞書ファイルのパスをこの環境変数に設定済みです。

## Dictionary cache

- Linux: `$XDG_CACHE_HOME/sudachi` または `~/.cache/sudachi`
- macOS: `~/Library/Caches/sudachi`
- Windows: ユーザーのローカルキャッシュ領域の `sudachi`

辞書はバージョンごとに保存されます。通信に失敗した場合はエラーを表示します。ネットワーク制限のある環境では、辞書を別途取得して `--dict` または `SUDACHI_DICT_PATH` で指定してください。

## Docker

~~~sh
docker pull ghcr.io/5ym/sudachi:latest
echo "すもももももももものうち。" | docker run --rm -i ghcr.io/5ym/sudachi
~~~

Docker イメージには CLI と SudachiDict が別ファイルとして含まれます。辞書の初回ダウンロードは不要です。

### 分かち書き

~~~sh
echo "選挙管理委員会" | docker run --rm -i ghcr.io/5ym/sudachi -w
~~~

### 辞書の種類を変更してビルド

~~~sh
docker build --build-arg DICT_TYPE=full -t sudachi:full .
~~~

| 種類 | 概要 |
| --- | --- |
| small | 最小構成 |
| core | 標準構成（デフォルト） |
| full | 固有名詞などを含む最大構成 |

## Dictionary updates

Renovate が SudachiDict の GitHub Releases を確認し、更新があれば `sudachidict.version` の更新 PR を作成します。PR では Docker ビルドとスモークテストを実行し、CI 成功後に自動マージされます。辞書バージョンの更新を含む CLI は、次回の `cargo install --git` でインストールできます。

Docker イメージは linux/amd64 と linux/arm64 の multi-platform image として GHCR に公開されます。

## License

このリポジトリで管理するコードは Apache-2.0 で提供します。Sudachi.rs も Apache-2.0 です。

Docker イメージには SudachiDict のシステム辞書が含まれます。SudachiDict の README では Apache-2.0 と記載されていますが、辞書には UniDic と NEologd の一部が含まれることも明記されています。辞書データを再配布・商用利用する場合は、各配布元の利用条件も確認してください。

- [Sudachi.rs](https://github.com/WorksApplications/sudachi.rs)
- [SudachiDict のライセンス・収録データの説明](https://github.com/WorksApplications/SudachiDict#licenses)
- [UniDic](https://clrd.ninjal.ac.jp/unidic/)
- [mecab-ipadic-NEologd](https://github.com/neologd/mecab-ipadic-neologd)
