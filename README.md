# sudachi

日本語形態素解析器 [Sudachi](https://github.com/WorksApplications/Sudachi) の Rust 実装
[sudachi.rs](https://github.com/WorksApplications/sudachi.rs) と
[SudachiDict](https://github.com/WorksApplications/SudachiDict) を同梱した、
Docker イメージおよび単体 CLI バイナリです。

以前は MeCab + mecab-ipadic-NEologd 構成でしたが、NEologd の辞書更新が 2020 年 9 月で
止まっているため、辞書が継続的に更新されている Sudachi を採用しています。

## Docker

~~~sh
docker pull ghcr.io/5ym/sudachi:latest
~~~

標準入力から読み、標準出力に形態素解析結果を書きます。

~~~sh
echo "すもももももももものうち。京都大学に行った。" \
  | docker run --rm -i ghcr.io/5ym/sudachi
~~~

### 分かち書きだけ欲しいとき

~~~sh
echo "外国人参政権について附属機関で議論した" \
  | docker run --rm -i ghcr.io/5ym/sudachi -w
~~~

### 分割単位（A / B / C）

Sudachi は 3 段階の分割粒度を選べます。デフォルトは C です。

~~~sh
echo "選挙管理委員会" | docker run --rm -i ghcr.io/5ym/sudachi -m A -w
echo "選挙管理委員会" | docker run --rm -i ghcr.io/5ym/sudachi -m C -w
~~~

### 正規化形・読みも出す

-a で全フィールド（正規化形・辞書形・読み・同義語グループ ID）を出力します。

~~~sh
echo "ふとんがふっとんだ" | docker run --rm -i ghcr.io/5ym/sudachi -a
~~~

### ファイルを渡す

コンテナ内に作業ディレクトリをマウントして入出力ファイルを扱えます。

~~~sh
docker run --rm -v "$PWD:/work" -w /work ghcr.io/5ym/sudachi input.txt -o output.txt
~~~

### オプション一覧

~~~sh
docker run --rm ghcr.io/5ym/sudachi --help
~~~

## 単体バイナリ

Docker を使わずに実行したい場合は、SudachiDict と実行時リソースを埋め込んだ
CLI バイナリをビルドできます。

~~~sh
bash build-binary.sh
./dist/sudachi --help
echo "すもももももももものうち。京都大学に行った。" | ./dist/sudachi
~~~

辞書の種類・バージョン・Sudachi.rs のバージョンは環境変数で指定できます。

~~~sh
DICT_TYPE=full DICT_VERSION=20260723 SUDACHI_VERSION=0.6.11 bash build-binary.sh
~~~

生成される dist/sudachi は辞書・設定・Sudachi のリソースを内包する単一の実行ファイルです。
Sudachi.rs 0.6.11 の辞書ローダーがファイルパスを要求するため、実行時に内包データを
一時ディレクトリへ展開します。一時ファイルはプロセス終了時に削除され、辞書や設定を
別途インストールする必要はありません。

--dict や --config-file を指定した場合は、明示した設定が優先されます。
独自設定を使う場合は、その設定が参照する辞書・リソースファイルも実行環境から
参照できる場所に用意してください。

ビルドは実行環境と同じ OS・CPU アーキテクチャ上で行ってください。
クロスコンパイルには Rust target と linker の追加設定が必要です。

## イメージ・バイナリの仕様

| 項目 | 内容 |
| --- | --- |
| Docker runtime | scratch（シェルやパッケージマネージャーなし） |
| バイナリ | musl 向け静的リンク |
| CPU アーキテクチャ | linux/amd64 / linux/arm64 |
| 辞書 | SudachiDict core（Dockerの標準設定） |
| Sudachi.rs | 0.6.11 |

Docker イメージはビルドステージで単体バイナリを生成し、最終イメージには実行ファイルと
実行時に一時展開するための /tmp だけを含めます。そのため最終イメージには
シェルや /opt/sudachi の辞書ファイル群は配置されません。

## Docker タグ

| タグ | 内容 |
| --- | --- |
| latest | デフォルトブランチ m の最新ビルド |
| dict-YYYYMMDD | 同梱している SudachiDict のバージョン |
| sha-xxxxxxx | コミット単位 |
| X.Y.Z / X.Y | Git tag vX.Y.Z に対応する semver タグ |

Docker イメージは linux/amd64 と linux/arm64 の multi-platform manifest として
GHCR に公開されます。Renovate が SudachiDict の GitHub Releases を定期確認し、更新があれば `sudachidict.version` の更新 PR を作成します。
PR では linux/amd64・linux/arm64 の Docker ビルドとスモークテストを実行し、CI 成功後に自動マージされます。
マージ後は通常の push として Docker イメージがビルド・公開されます。リリース直後のアセット未公開による失敗を避けるため、
Renovate は公開から 1 時間待って更新 PR を作成します。手動実行も GitHub Actions の `Publish Docker image` から行えます。

## 単体 CLI のリリース

v* タグ（例: v1.0.0）を push すると、GitHub Actions が次の実行ファイルをビルドし、
GitHub Release に添付します。

- sudachi-linux-x86_64
- sudachi-linux-aarch64
- SHA256SUMS（各バイナリの SHA-256 チェックサム）

CLI リリースも Docker と同じ `sudachidict.version` の固定バージョンを使用します。
Renovate による辞書更新 PR がマージされると、以後の CLI / Docker リリースの両方に同じ辞書が含まれます。

## 辞書の種類

ローカルで Docker イメージをビルドする場合、DICT_TYPE を変更できます。

~~~sh
docker build --build-arg DICT_TYPE=full -t sudachi:full .
~~~

| 種類 | 概要 |
| --- | --- |
| small | 最小構成 |
| core | 標準構成（デフォルト） |
| full | 固有名詞などを含む最大構成 |

辞書のサイズや収録語彙は SudachiDict のリリースにより変わるため、固定値ではなく
[SudachiDict の配布元](https://github.com/WorksApplications/SudachiDict)を参照してください。

## ライセンス・第三者コンポーネント

このリポジトリで管理するコードは Apache-2.0 で提供します。Sudachi.rs も Apache-2.0 です。

Docker イメージおよび単体 CLI には、SudachiDict のシステム辞書が含まれます。
SudachiDict の README では Apache-2.0 と記載されていますが、辞書には UniDic と
NEologd の一部が含まれることも明記されています。これらの元データには個別の利用条件が
適用される可能性があるため、辞書データを再配布・商用利用する場合は、各配布元の条件も
確認してください。

- [Sudachi.rs（Apache-2.0）](https://github.com/WorksApplications/sudachi.rs)
- [SudachiDict のライセンス・収録データの説明](https://github.com/WorksApplications/SudachiDict#licenses)
- [UniDic](https://clrd.ninjal.ac.jp/unidic/)
- [mecab-ipadic-NEologd](https://github.com/neologd/mecab-ipadic-neologd)

この README の説明は法的助言ではありません。各データセットの利用条件が不明な場合は、
配布元に確認してから利用してください。
