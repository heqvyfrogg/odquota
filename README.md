# odquota

Open Design（Vela）のアカウント情報を **1 本の JSON** で返すネイティブ CLI。
クオータだけでなく、素性・ワークスペース属性・自動チャージ設定・モデル権利・到達可能なエンドポイントまでまとめて出す。
認証情報はプラットフォームごとの方式で暗号化して保存する（Windows は DPAPI、Linux/macOS はパスフレーズ由来の AES-256-GCM）。

- 実装: Rust（Windows / Linux / macOS、x86_64 と aarch64）
- 出力: stdout に JSON、診断は stderr。鍵は保存物にも出力にも現れない

## インストール

[Releases](https://github.com/heqvyfrogg/odquota/releases) から自分のプラットフォーム向けのアーカイブを取得し、展開して `odquota` を PATH の通った場所へ置く。

| プラットフォーム | ファイル |
| --- | --- |
| Windows x86_64 | `odquota-x86_64-windows.zip` |
| Linux x86_64 | `odquota-x86_64-linux.tar.gz` |
| Linux aarch64 | `odquota-aarch64-linux.tar.gz` |
| macOS x86_64 | `odquota-x86_64-macos.tar.gz` |
| macOS aarch64 | `odquota-aarch64-macos.tar.gz` |

アセットを開くと GitHub が各ファイルの `sha256:` ダイジェストを表示する。手元の値と見比べればよく、追加のファイルを落とす必要はない。

コマンドで照合したい場合は、リリースの API から同じダイジェストを取れる。

```
gh release view v0.1.1 --repo heqvyfrogg/odquota --json assets \
  --jq '.assets[] | "\(.digest)  \(.name)"'
```

`sha256sum -c` を使いたい場合は、その出力を `sha256sum` 形式に直す（`sha256:` の接頭辞を外す）だけでよい。

## ビルド

```
cargo build --release
```

ソースからビルドする場合、依存は crates.io から取得する。GitHub Actions の `CI` ワークフローが 3 OS でテストし、タグ `v*` の push で 5 ターゲットをビルドして Release に添付する。

## 使い方

```
odquota account import-amr [--profile prod] [--label NAME] [--workspace ID] [--force] [--config PATH]
odquota account add --label NAME (--control-key-env VAR | --stdin) [--runtime-key-env VAR]
                    [--api-url URL] [--link-url URL] [--workspace ID] [--force]
odquota account list [--pretty]
odquota account remove --label NAME
odquota quota [--label NAME | --all] [--model MODEL] [--entitled] [--catalog] [--surfaces]
             [--pretty | --table]
odquota web [--bind ADDR] [--port PORT] [--model MODEL] [--token TOKEN]
            [--no-entitled] [--no-surfaces] [--no-catalog]
```

`import-amr` は `~/.amr/config.json` の `profiles.<name>` から
`controlKey` / `runtimeKey` / `apiUrl` / `linkUrl` を取り込む。読み取りのみで、元ファイルは書き換えない。
`user` ブロック（メール・アバター）は保存しない。

鍵を argv に渡す手段は用意していない（プロセス一覧から見えるため）。
`--control-key-env <変数名>` で環境変数を参照するか、`--stdin` で 1 行読ませる。

### フラグの意味

| フラグ | 追加される情報 |
| --- | --- |
| `--model <id>` | `billing/preflight`（モデル別の使用量・残量・可否）を `preflight` と `windows[].usedCredits` に反映 |
| `--entitled` | Link の付与モデル一覧（`entitledModels`、context/output バジェットと入力モダリティ付き） |
| `--catalog` | 公開モデルカタログ全件（`catalog`、cost と capability） |
| `--surfaces` | 到達を試した読み取りエンドポイントの HTTP ステータス一覧（`surfaces`） |

## 出力

```json
{
  "schemaVersion": 1,
  "generatedAt": "2026-11-08T09:34:16.054Z",
  "storage": {
    "path": "/home/user/.local/share/odquota/accounts.dat",
    "encrypted": true,
    "protection": "passphrase"
  },
  "accounts": [
    {
      "label": "prod",
      "ok": true,
      "complete": true,
      "fetchedAt": "…",
      "identity": {
        "userId": "…", "authUserId": "…", "email": "…", "name": "…",
        "avatarUrl": "…", "status": "active", "plan": "free", "balanceUsd": "1.5000"
      },
      "workspace": {
        "workspaceId": "…", "workspaceMemberId": "…", "name": "…", "type": "personal",
        "role": "owner", "isDefault": true, "memberCount": 1, "iconKey": "person",
        "memberStatus": "active", "lifecycleState": "active", "ownerName": "…",
        "source": "resolved"
      },
      "quota": {
        "billing": { "billingState": "active", "planId": "go", "billingMode": "shared" },
        "plan": { "tier": "go", "interval": "month", "status": "active",
                  "currentPeriodStart": "…", "currentPeriodEnd": "…", "cancelAtPeriodEnd": false },
        "credits": { "subscriptionCredits": "10000", "rechargeCredits": "5000",
                     "totalAvailableCredits": "15000", "creditsPerUsd": 10000 },
        "wallet": { "balanceUsd": "1.5000", "expiresAt": "…",
                    "breakdown": [ { "kind": "signup_gift", "amountUsd": "0.5000",
                                     "expiresAt": "…", "allowedModels": ["public_model_deepseek_v4_1_flash"] } ] },
        "windows": [
          { "kind": "5h", "limitCredits": "50000", "remainingCredits": "44004",
            "usedCredits": "5996", "remainingPercent": 88.0, "exhausted": false,
            "policyId": "…", "durationSeconds": 18000,
            "windowStart": "…", "resetsAt": "…", "resetsInSeconds": 8259 }
        ],
        "consumption": { "usageCount": 9942, "todayConsumedUsd": "0.0000",
                         "totalConsumedUsd": "0.0000", "totalRechargedUsd": "0.5000" },
        "permissions": { "canUpgrade": true, "canRecharge": true,
                         "canConfigureAutoRecharge": true, "canManageSubscription": true },
        "autoRecharge": { "enabled": false, "lowerThresholdUsd": "10.00",
                          "topupAmountUsd": "50.00", "monthlyLimitUsd": "200.00",
                          "paymentMethodStatus": "ok", "hasLastFailure": false },
        "preflight": { "modelId": "deepseek-v4.1-flash", "modelCovered": true,
                       "funding": "coding_plan", "taskCheck": "ready" }
      },
      "surfaces": [
        { "path": "/api/v1/me", "httpStatus": 200 },
        { "path": "/api/v1/workspaces/{ws}/billing/ledger", "httpStatus": 403,
          "errorCode": "workspace_member_permission_denied" }
      ],
      "errors": []
    }
  ]
}
```

`{ws}` の部分は実際の workspaceId が入る。

### 値の扱い

- クレジット額は API が返す**文字列のまま**保持する。丸めも再計算もしない。
- `remainingPercent` は `remaining/limit` を整数演算して小数 2 桁で出す。
- `resetsInSeconds` は取得時刻との差。**過去日時は 0 に丸めず負値のまま**返す。
- 取得できなかった項目は**キーごと省略**する。`null` や `0` で埋めない。
- `windows` の土台は `billing/snapshot` の `designPlanWindows`。`--model` 指定時は `billing/preflight` の
  `usedCredits` / `policyId` / `durationSeconds` を同じ `kind` に重ね、残量は preflight の値を優先する。

### `ok` と `complete`

| フィールド | 意味 |
| --- | --- |
| `ok` | クオータ本体（snapshot か summary）が取れたか |
| `complete` | `ok` かつ、要求した全ステージが成功したか |

`--entitled` を付けて runtimeKey が未登録の場合、クオータは正常に取れるので `ok:true, complete:false` になる。
`quota` は出したまま `errors` に理由を残し、終了コードは 1。

逆に snapshot も summary も取れないアカウントは `ok:false` で `quota` を出さない（0 クレジットに見せない）。

## Web UI と JSON API

`odquota web` を実行すると、ローカルに画面と JSON API が同時に立つ。画面は同じ API を叩くだけなので、画面で見える情報と API が返す情報は常に一致する。

```
odquota web --port 8788
```

起動すると `http://127.0.0.1:8788/` を案内する。既定でループバックにのみ束縛する。`--bind 0.0.0.0` を明示しない限り外部からは届かない。

### エンドポイント

| メソッドとパス | 返すもの |
| --- | --- |
| `GET /` | 画面（単一 HTML、外部 JS/CSS を読み込まない） |
| `GET /api` | 索引。section 名、クエリ引数、保存の保護方式 |
| `GET /api/health` | `{"ok":true}` |
| `GET /api/accounts` | 保存済みアカウントの一覧。**鍵は含まない** |
| `GET /api/report` | 詳細レポート。既定は全 section 全 include |
| `GET /api/compare` | 全アカウントの比較表。`text=1` で CLI と同じ文字の表も返す |

`/api/report` のクエリ:

| 引数 | 意味 |
| --- | --- |
| `label` | 1 件に絞る（省略時は保存済み全件） |
| `model` | `billing/preflight` を取るモデル ID |
| `entitled` | `0`/`1`。Link の付与モデル一覧 |
| `surfaces` | `0`/`1`。到達できるエンドポイントの HTTP ステータス |
| `catalog` | `0`/`1`。公開モデルカタログ全件 |
| `sections` | カンマ区切り。`identity,workspace,quota,surfaces,catalog,errors` |
| `quotaSections` | カンマ区切り。`billing,plan,credits,wallet,windows,consumption,permissions,preflight,entitledModels,autoRecharge` |
| `pretty` | `0`/`1`。整形出力 |
| `token` | `--token` を付けて起動したときだけ必要 |

### 情報を狭める

`sections` と `quotaSections` は、指定した名前だけを残す。指定しなかった section は**キーごと消える**（空にして残すのではない）。`label` / `ok` / `complete` / `fetchedAt` は、どのアカウントの話か・読めたかが分からなくなるため常に残す。

```
curl -s 'http://127.0.0.1:8788/api/report?sections=identity,quota&quotaSections=windows&entitled=0&surfaces=0&catalog=0'
```

この例は識別情報と 5h/7d の残量だけを返す。存在しない section 名を渡すと 400 で弾き、有効な名前を応答に並べる（黙って無視しない）。

`--no-entitled` / `--no-surfaces` / `--no-catalog` を付けると、起動時の既定からその取得を外す。クエリ側で `0` を渡しても同じ効果だが、`--catalog` は 1 リクエスト増えるので、常時不要なら起動時に切っておくと速い。

### 認証

`--token` を付けると全ルートが `?token=` か `x-odquota-token` ヘッダを要求する。ループバック以外へ束縛するときは付ける。一致判定はバイト長と全バイトの XOR を取る比較で、早期 return しない。

トークンを付けない場合、そのポートに到達できる相手は誰でもクオータを読める。束縛先をループバックに留めるのはそのため。

### 画面

5 つのタブがある。比較は全アカウントの横並び、概要は一覧と 5h/7d の残量、詳細は report の全 section をそのまま展開、生 JSON は受信バイトをそのまま表示、API は叩く URL と section の取捨選択を操作できる。

画面は受信した JSON の形をそのまま辿って描く。フィールドを 1 つずつ HTML に写していないので、API に項目が増えれば画面にも自動で出る。値を `...` で切り詰めず、長い文字列は折り返し、表は横スクロールで受ける。

## 保存と暗号化

保存先は単一のバイナリブロブ `accounts.dat`。書き込みは同一ディレクトリの一時ファイル → rename の原子置換。

| プラットフォーム | 方式 | `protection` | 追加の入力 |
| --- | --- | --- | --- |
| Windows | DPAPI（`CryptProtectData`） | `dpapi` | なし |
| Linux / macOS（パスフレーズあり） | AES-256-GCM + PBKDF2-HMAC-SHA256（20 万回） | `passphrase` | `ODQUOTA_PASSPHRASE` |
| Linux / macOS（パスフレーズなし） | 平文 JSON（0600） | `plain` | なし |

| 項目 | Windows | Linux / macOS |
| --- | --- | --- |
| 保存先 | `%APPDATA%\odquota\accounts.dat` | `$XDG_DATA_HOME/odquota` → `$HOME/.local/share/odquota` |
| ディレクトリ | （OS 既定） | 0700 |
| ファイル | DPAPI ブロブ | 0600 |
| 上書き | `ODQUOTA_HOME` でディレクトリごと差し替え | 同左 |

パスフレーズは環境変数か、保存済みファイルを開くときの入力に使う。**argv では受け取らない。**

- Unix でパスフレーズ無しに暗号化ストアを開くと `保存ファイルはパスフレーズで暗号化されています` で停止する（exit 4）
- 誤ったパスフレーズでは `復号に失敗しました` で停止する（exit 4）
- パスフレーズ無しで新規保存すると `encrypted:false` / `protection:"plain"` を明示する。暗号化済みと偽らない

DPAPI で保存したファイルは他のユーザー・他のマシンへコピーすると復号できない。
パスフレーズ方式のファイルは、パスフレーズを知っていれば別ホストでも開ける。

## 終了コード

| コード | 意味 |
| --- | --- |
| 0 | 要求したものがすべて取れた |
| 1 | 一部のアカウント、または要求した追加ステージが失敗した（JSON は出る） |
| 2 | 引数・設定の不備（JSON は出ない） |
| 3 | 保存済みアカウントが 0 件（stdout は空） |
| 4 | 保存ファイルの破損・復号失敗・入出力エラー（JSON は出ない） |

## エンドポイント

| 用途 | メソッドとパス |
| --- | --- |
| ワークスペース解決 | `GET /api/v1/workspaces` |
| 本人 | `GET /api/v1/me` |
| クオータ本体 | `GET /api/v1/workspaces/{ws}/billing/snapshot` |
| 残高・回数 | `GET /api/v1/billing/summary` |
| モデル可否 | `GET /api/v1/workspaces/{ws}/billing/preflight?modelId=` |
| 自動チャージ | `GET /api/v1/workspaces/{ws}/auto-recharge` |
| 付与モデル（Link） | `GET /v1/models`（runtimeKey + `x-vela-workspace-id`） |
| カタログ | `GET /api/v1/models` |

制御プレーンは `Authorization: Bearer <controlKey>`、Link は `Bearer <runtimeKey>`。
`User-Agent: odquota/<version>` を常に送る。`/api/v1/billing/summary` は Go 既定 UA を
Cloudflare が遮断するため、UA 無しのクライアントは 403 になる。

### 取得できないもの

以下は API 側の制約で、実装していない。`--surfaces` はこの事実をステータスとして記録する。

| エンドポイント | 応答 | 理由 |
| --- | --- | --- |
| `billing/ledger` | 403 `workspace_member_permission_denied` | 権限不足 |
| `billing/usage` | 401 `unauthenticated` | 制御プレーン鍵では通らない別系統の認証が必要 |
| `workspaces/{ws}/members` | 503 `database_unavailable` | サーバー側 DB 障害 |
| `billing/team-subscription/catalog` | 400 `team_workspace_required` | 個人ワークスペースでは不可 |
| `billing/request-concurrency` | 404 | 未実装 |

モデル別のクレジット内訳は API が返さないため取得できない。`usageCount` は回数のみ。

## プロキシと TLS 検査

TLS を検査するプロキシ配下では、応答がそのプロキシの CA で再署名される。信頼の根拠は OS の
証明書ストアで、ビルドに同梱した固定のルート一覧ではない。プロキシの CA を OS にインストール
していれば、追加設定なしで接続できる。

| 環境 | 読む場所 |
| --- | --- |
| Windows | 現在ユーザーの `ROOT`（OS 経由）と `LocalMachine\ROOT`（本ツールが追加で読む） |
| Linux | `/etc/ssl/certs` などのシステムストア（`SSL_CERT_FILE` も反映） |
| macOS | キーチェーン（OS 経由） |

CA がストアに入っていない場合は、バンドルを明示できる。

```
ODQUOTA_CA_BUNDLE=/path/to/proxy-ca.pem odquota quota
ODQUOTA_CA_BUNDLE=/path/to/ca-dir/ odquota quota   # *.pem / *.crt / *.cer を全部読む
```

`ODQUOTA_CA_BUNDLE` が未設定なら `SSL_CERT_FILE` を見る。どちらも未設定なら OS のストアだけで判断し、
読めなかったバンドルは警告として stderr に出し、黙って信頼範囲を狭めない。

### プロキシ

次の環境変数を読む。上にあるものが優先される。

1. `ALL_PROXY` / `all_proxy`
2. `HTTPS_PROXY` / `https_proxy`
3. `HTTP_PROXY` / `http_proxy`

`NO_PROXY` / `no_proxy`（`*` は全対象）も反映する。`host:port` だけを書いた場合は `http://` を補う。

いずれも未設定なら直接接続する。以前と同じ挙動で、プロキシを勝手に推測しない。
値が URL として解釈できない場合は、直接接続へ落とさずにエラーで止める。プロキシを設定したのに
黙って迂回する方が危険なため。

### 失敗時の表示

TLS で弾かれた場合、応答は原因の連鎖まで含めて出す。

```
/api/v1/workspaces へ接続できません: ... invalid peer certificate: UnknownIssuer
（TLS 証明書を検証できませんでした。TLS を検査するプロキシ配下なら、その CA を OS の証明書ストアに追加するか ODQUOTA_CA_BUNDLE で指定してください）
```

## 複数アカウント

`account add` / `import-amr --label` で複数登録でき、`quota` は既定で全件を 1 つの JSON にまとめる。
アカウントは `controlKey` 単位で閉じており、1 つのキーで他アカウントを引く経路は無い。
2 件目以降は、そのアカウント自身のキーが必要。

### 保存先が複数ある場合

アカウントは 1 つのファイルにだけ居るとは限らない。個人用の保存先と、プロジェクト配下の
`credentials/accounts.dat` の両方に居ることがある。`quota` と `web` は次の順で全部を読み、
1 つのレポートにまとめる。

1. `ODQUOTA_HOME`（未設定なら OS のデータディレクトリ）
2. `ODQUOTA_EXTRA_HOME`（`;`（Windows）か `:`（Unix）区切りで複数指定できる）
3. カレントディレクトリの `credentials/accounts.dat`（存在するときだけ）

同じ `controlKey` と同じ API URL を持つ行は 1 アカウントとして畳む。別名で 2 回取り込んだ
同じアカウントを 2 行に増やすと、クオータが 2 つあるように見えてしまうため。畳んだ側の
ラベルは `aliases` に残るので、`--label` はどちらの名前でも解決する。

レポートには `stores`（読んだファイルの一覧）と、各行の `store`（その行の出所）が付く。
ファイルが 1 つだけなら `stores` は出さない（従来と同じ形）。
読めなかったファイルは黙って落とさず `errors` に `stage: "store"` として残す。

### 横並びで見る

```
odquota quota --table --model deepseek-v4.1-flash
```

全アカウントを 1 行 1 項目で横に並べる。JSON は出さない。`--pretty` と排他で、
既定は今まで通り JSON なので、既存のパイプはそのまま動く。
表は全文字を出し、列幅は内容から決める。日本語のラベルは 2 セルとして数えるので、
全角が混ざっても列がずれない。

Web の「比較」タブは同じ表を出す。`GET /api/compare?text=1` は CLI が印字する文字列を
そのまま `text` に入れて返すので、端末と画面で別々の整形をしていない。

## テスト

```
cargo test
```

| 種別 | 内容 |
| --- | --- |
| 単体 | 百分率・リセット秒・window 突き合わせ・欠損を埋めないこと・URL/UA・エラー抽出 |
| crypto | AES-256-GCM の往復、誤鍵・誤 nonce の拒否、PBKDF2 の決定性と salt 敏感性（Unix のみ） |
| store | DPAPI / パスフレーズ往復、**保存バイトに鍵の平文が無いこと**、原子置換の残骸なし、破損検出、version 拒否 |
| mock_api | 200 正常、401 無リトライ、403 の Cloudflare 検出、503 のリトライ、接続拒否、enabled 絞り込み |
| cli | `--version`、空ストア、鍵を argv に取らないこと、e2e、部分失敗で exit 1、`import-amr` の重複拒否 |
| compare | 横並び表の列幅（全角を 2 セルとして数える）と、値の欠損を空欄のまま残すこと |
| web | `web` を実起動して実 HTTP で叩く。健康・索引・一覧に鍵が無いこと・既定で全 section・絞り込みで実際にバイトが減ること・未知 section は 400・未知 label は 400・トークン必須・GET 以外は 405・画面配信と ellipsis 不使用 |
| live | 実 API。`ODQUOTA_LIVE_CONTROL_KEY` 未設定なら SKIP を明示して return する |
| proxy_tls | 使い捨て CA で署名したローカル HTTPS サーバーと CONNECT プロキシを実際に立て、CA バンドル無しでは握手が拒否され、バンドルありでは通ること、`HTTPS_PROXY` 経由のトンネルが実際に張られること、未設定なら直接接続すること、不正なプロキシ値は直接接続へ落とさず失敗することを確認 |
| tls_roots | PEM 分割、壊れたブロックの無視、存在しないバンドルの警告、Windows のマシン ROOT が読めること |

ライブ検証は明示実行のみ:

```
ODQUOTA_LIVE_CONTROL_KEY=… ODQUOTA_LIVE_RUNTIME_KEY=… cargo test --test live -- --ignored --nocapture
```

モックは標準ライブラリの `TcpListener` だけで組んであり、dev-dependencies は無い。

## ライセンス

MIT
