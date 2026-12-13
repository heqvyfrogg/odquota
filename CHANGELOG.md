# Changelog

この版以降の記録。リリース本文は、タグの節をここから切り出して作る。

## v0.2.0

プロキシ配下でもクオータを取得できるようにした版。

### 変更点

- TLS の信頼源をビルド同梱のルート一覧から OS の証明書ストアへ変えた。TLS を検査するプロキシが差し替えた証明書でも、その CA が OS にあれば握手が通る
- Windows では OS 経由で読む現在ユーザーの `ROOT` に加え、`LocalMachine\ROOT` も読み取り専用で列挙して信頼源に加える
- プロキシ環境変数を読むようにした。`ALL_PROXY` > `HTTPS_PROXY` > `HTTP_PROXY` の順、`NO_PROXY` も反映する。未設定なら直接接続する
- 握手で弾かれたときは原因の連鎖と対処（CA を OS に入れるか `ODQUOTA_CA_BUNDLE` で指定する）を出力する

### 新機能

- `odquota web`：ローカルの Web UI と JSON API。`GET /api/report` が詳細を返し、`sections` / `quotaSections` で返す項目を絞れる。既定はループバックのみに束縛し、`--token` で全ルートに認証を要求できる
- 複数ストアの同時表示：個人用の保存先とプロジェクト配下の `credentials/` などを 1 つの一覧にまとめる。同じ `controlKey` の行は 1 アカウントに畳み、別名は `aliases` に残す
- 横並び比較：`quota --table` と Web の「比較」タブ、`GET /api/compare`。両者は同じ表を共有する
- `ODQUOTA_CA_BUNDLE`（PEM ファイルまたはディレクトリ）と `SSL_CERT_FILE` を追加の信頼源として使える

### 注意点

- 信頼源が変わった。OS の証明書ストアに無いルートだけを前提にした環境では、`ODQUOTA_CA_BUNDLE` で補う必要がある
- プロキシ値が URL として解釈できない場合は、直接接続へ落とさずエラーで止まる
- `sections` / `quotaSections` に未知の名前を渡すと 400 を返す（黙って無視しない）
- 配布アーカイブの中身は v0.1.2 と同じ（バイナリ、`README.md`、`LICENSE`）。`CHANGELOG.md` は同梱していない

## v0.1.2

### 変更点

- `.sha256` の同梱をやめた。GitHub がアセットごとに `sha256:` ダイジェストを表示している
- README の照合手順を、GitHub の表示と `gh release view` の `digest` を使う形に書き直した

### 新機能

- なし

### 注意点

- バイナリの挙動は v0.1.1 から変わっていない。差分は配布物の構成のみ

## v0.1.1

### 変更点

- Release の本文が空で公開されていたのを修正した（配布ジョブがリポジトリを checkout していなかった）
- Unix 向けアーカイブの `.sha256` が `dist/` を含むパスを記録していたのを修正した

### 新機能

- なし

### 注意点

- バイナリの挙動は v0.1.0 から変わっていない。差分は配布のメタデータのみ
- v0.1.0 の Unix 向け `.sha256` は `dist/...` を指すため、そのままでは照合できない

## v0.1.0

初版。保存済みアカウントのクオータを 1 本の JSON で出力する CLI。

### 変更点

- なし

### 新機能

- `account import-amr` / `add` / `list` / `remove` と `quota`
- 認証情報の保存（Windows は DPAPI、Unix はパスフレーズ由来の AES-256-GCM、パスフレーズ無しなら 0600 の平文）
- Windows / Linux / macOS の 5 ターゲット配布

### 注意点

- この版の Release 本文は空で公開された（v0.1.1 で修正）
