# sudachi

[Sudachi.rs](https://github.com/WorksApplications/sudachi.rs) を使った日本語形態素解析 CLI です。SudachiDict は初回実行時に自動で取得します。Docker イメージには実行ファイルと辞書を別ファイルとして入れています。

## Install

[Releases](https://github.com/5ym/sudachi/releases) からビルド済みのバイナリ (Linux x86_64 / aarch64 の静的バイナリ、macOS arm64、Windows x86_64) を取得できます。`SHA256SUMS` で検証できます。

Cargo でソースからインストールする場合は Rust 1.89 以降で:

~~~sh
cargo install --git https://github.com/5ym/sudachi
~~~

~~~sh
echo "すもももももももものうち。京都大学に行った。" | sudachi
~~~

## Usage

~~~sh
echo "外国人参政権について附属機関で議論した" | sudachi -w   # 分かち書き
echo "選挙管理委員会" | sudachi -m A -w                       # 分割単位 A / B / C (既定は C)
echo "ふとんがふっとんだ" | sudachi -a                         # 全フィールドを出力
sudachi input.txt -o output.txt                               # ファイル入出力
sudachi --split-sentences only input.txt                      # 文分割 (yes / no / only)
sudachi --debug input.txt                                     # デバッグ出力
~~~

オプションは本家 CLI (`sudachi-cli`) と同じ `-r/--config-file`・`-p/--resource_dir` も使えます。`sudachi --help` で一覧を表示します。

~~~sh
sudachi -r ./sudachi.json -p ./resources -l ./system.dic
~~~

独自の辞書は `-l/--dict` か環境変数 `SUDACHI_DICT_PATH` で指定します (`-l` が優先)。どちらも無く、`-r` の設定ファイルにも `systemDict` が無いときは、自動で取得した辞書を使います。

## Dictionary cache

辞書 (SudachiDict core) は初回実行時にダウンロードし、ユーザーのキャッシュに版ごとに保存します。2 回目以降はキャッシュを使います。

- Linux: `$XDG_CACHE_HOME/sudachi` または `~/.cache/sudachi`
- macOS: `~/Library/Caches/sudachi`
- Windows: `%LOCALAPPDATA%\sudachi`

辞書の版はリポジトリの `sudachidict.version` で固定しており、CLI を更新すると新しい版に切り替わります。ネットワークに出られない環境では、辞書を別に取得して `--dict` か `SUDACHI_DICT_PATH` で指定してください。

## Docker

~~~sh
echo "すもももももももものうち。" | docker run --rm -i ghcr.io/5ym/sudachi
echo "選挙管理委員会" | docker run --rm -i ghcr.io/5ym/sudachi -w
~~~

イメージは linux/amd64 と linux/arm64 向けで、SudachiDict core と resources を含むため初回のダウンロードはありません。タグは `latest` (既定ブランチ)・`X.Y.Z` / `X.Y` (リリース)・`dict-YYYYMMDD` です。

辞書の種類を変えるときは自分でビルドします。

~~~sh
docker build --build-arg DICT_TYPE=full -t sudachi:full .
~~~

| 種類 | 概要 |
| --- | --- |
| small | 最小構成 |
| core | 標準構成 (既定) |
| full | 固有名詞などを含む最大構成 |

## Updates and releases

Renovate が SudachiDict の GitHub Releases を見て `sudachidict.version` を更新する PR を作ります。PR では Cargo と Docker のビルドとスモークテストが走り、同じ年の版への更新は CI が通れば自動でマージされます。

`vX.Y.Z` のタグを push すると、各 OS 向けのバイナリと `SHA256SUMS` を付けた GitHub Release と、同じ版の Docker イメージを公開します。

## License

このリポジトリのコードは Apache-2.0 です。Sudachi.rs も Apache-2.0 です。

Docker イメージには SudachiDict のシステム辞書が含まれます。SudachiDict は Apache-2.0 ですが、UniDic と NEologd の一部を含みます。辞書データを再配布・商用利用する場合は、各配布元の利用条件も確認してください。

- [SudachiDict のライセンス・収録データの説明](https://github.com/WorksApplications/SudachiDict#licenses)
- [UniDic](https://clrd.ninjal.ac.jp/unidic/)
- [mecab-ipadic-NEologd](https://github.com/neologd/mecab-ipadic-neologd)
