//! Local web server: a browser UI plus a JSON API over the same report the
//! `quota` command prints.
//!
//! The server is deliberately dependency-free: a blocking `TcpListener` with one
//! thread per connection. The report itself is built by blocking HTTP calls, so
//! an async runtime would add nothing but complexity.
//!
//! Exposure rules:
//!   * it binds to loopback by default,
//!   * it never returns a stored key, only what the report already contains,
//!   * an optional shared token gates every route when given.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use crate::app::{fetch_report, FetchOptions};
use crate::cli::WebArgs;
use crate::error::{AppError, EXIT_OK};
use crate::store::{MergedStores, Store};

const MAX_REQUEST_BYTES: usize = 16 * 1024;
const MAX_HEADERS: usize = 64;

/// Every account-level section a caller may ask for.
const ACCOUNT_SECTIONS: &[&str] = &[
    "identity",
    "workspace",
    "quota",
    "surfaces",
    "catalog",
    "errors",
];

/// Every section inside `quota`.
const QUOTA_SECTIONS: &[&str] = &[
    "billing",
    "plan",
    "credits",
    "wallet",
    "windows",
    "consumption",
    "permissions",
    "preflight",
    "entitledModels",
    "autoRecharge",
];

struct ServerState {
    /// The primary store drives writes and the storage banner; every store
    /// contributes accounts, so the page lists all of them.
    store: Store,
    stores: MergedStores,
    token: Option<String>,
    default_include: FetchOptions,
}

pub fn serve(args: WebArgs) -> Result<i32, AppError> {
    let stores = MergedStores::resolve_all()?;
    let store = stores.primary().clone();
    let state = Arc::new(ServerState {
        store,
        stores,
        token: args.token.clone().filter(|t| !t.trim().is_empty()),
        default_include: FetchOptions {
            model: args.model.clone(),
            entitled: !args.no_entitled,
            surfaces: !args.no_surfaces,
            catalog: !args.no_catalog,
        },
    });

    let addr = format!("{}:{}", args.bind, args.port);
    let listener = TcpListener::bind(&addr)
        .map_err(|e| AppError::store(format!("{addr} で待ち受けできません: {e}")))?;
    let actual = listener
        .local_addr()
        .map(|a| a.to_string())
        .unwrap_or_else(|_| addr.clone());

    eprintln!("odquota web: http://{actual}/");
    eprintln!("odquota web: API は GET /api/report（GET /api で一覧）。停止は Ctrl+C。");
    if state.token.is_some() {
        eprintln!("odquota web: トークン必須（?token= か x-odquota-token ヘッダ）");
    }

    for stream in listener.incoming() {
        match stream {
            Ok(s) => {
                let st = Arc::clone(&state);
                std::thread::spawn(move || {
                    if let Err(e) = handle(s, &st) {
                        // A client vanishing mid-request is normal.
                        if e.kind() != std::io::ErrorKind::BrokenPipe
                            && e.kind() != std::io::ErrorKind::ConnectionReset
                        {
                            eprintln!("odquota web: 接続処理に失敗: {e}");
                        }
                    }
                });
            }
            Err(e) => eprintln!("odquota web: 接続を受け取れません: {e}"),
        }
    }
    Ok(EXIT_OK)
}

struct Request {
    method: String,
    path: String,
    query: Vec<(String, String)>,
    headers: Vec<(String, String)>,
}

impl Request {
    fn param(&self, name: &str) -> Option<&str> {
        self.query
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// A boolean query flag. Absent returns None so the caller can tell
    /// "not asked" from "asked and false".
    fn flag(&self, name: &str) -> Option<bool> {
        self.param(name)
            .map(|v| matches!(v, "1" | "true" | "yes" | "on" | ""))
    }

    fn accepts_html(&self) -> bool {
        self.header("accept")
            .map(|a| a.contains("text/html"))
            .unwrap_or(false)
    }
}

fn handle(mut stream: TcpStream, state: &ServerState) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));

    let Some(req) = read_request(&mut stream)? else {
        return respond(
            &mut stream,
            400,
            "application/json; charset=utf-8",
            &error_body("bad_request", "リクエストを解釈できません"),
        );
    };

    if req.method != "GET" && req.method != "HEAD" {
        return respond_with(
            &mut stream,
            405,
            "application/json; charset=utf-8",
            &error_body("method_not_allowed", "GET のみ対応しています"),
            &[("Allow", "GET, HEAD")],
        );
    }

    if let Some(expected) = state.token.as_deref() {
        let provided = req
            .param("token")
            .or_else(|| req.header("x-odquota-token"))
            .unwrap_or("");
        if !constant_time_eq(provided, expected) {
            return respond(
                &mut stream,
                401,
                "application/json; charset=utf-8",
                &error_body("unauthorized", "トークンが違います"),
            );
        }
    }

    match req.path.as_str() {
        "/" => respond(&mut stream, 200, "text/html; charset=utf-8", INDEX_HTML),
        "/api" => respond(
            &mut stream,
            200,
            "application/json; charset=utf-8",
            &api_index(state),
        ),
        "/api/health" => respond(
            &mut stream,
            200,
            "application/json; charset=utf-8",
            r#"{"ok":true}"#,
        ),
        "/api/compare" => match compare_payload(&req, state) {
            Ok(Payload::Body(body)) => {
                respond(&mut stream, 200, "application/json; charset=utf-8", &body)
            }
            Ok(Payload::ClientError(body)) => {
                respond(&mut stream, 400, "application/json; charset=utf-8", &body)
            }
            Err(e) => respond(
                &mut stream,
                http_status_of(&e),
                "application/json; charset=utf-8",
                &error_body(error_code_of(&e), e.message()),
            ),
        },
        "/api/accounts" => match accounts_payload(state) {
            Ok(body) => respond(&mut stream, 200, "application/json; charset=utf-8", &body),
            Err(e) => respond(
                &mut stream,
                http_status_of(&e),
                "application/json; charset=utf-8",
                &error_body(error_code_of(&e), e.message()),
            ),
        },
        "/api/report" => match report_payload(&req, state) {
            Ok(Payload::Body(body)) => {
                respond(&mut stream, 200, "application/json; charset=utf-8", &body)
            }
            Ok(Payload::ClientError(body)) => {
                respond(&mut stream, 400, "application/json; charset=utf-8", &body)
            }
            Err(e) => respond(
                &mut stream,
                http_status_of(&e),
                "application/json; charset=utf-8",
                &error_body(error_code_of(&e), e.message()),
            ),
        },
        // The UI is a single file and asks for the API itself; a stray browser
        // navigation to /api/... with Accept: text/html should not look broken.
        p if p.starts_with("/api/") => respond(
            &mut stream,
            404,
            "application/json; charset=utf-8",
            &error_body(
                "not_found",
                "そのパスはありません。GET /api で一覧を返します",
            ),
        ),
        _ => {
            if req.accepts_html() {
                respond(&mut stream, 200, "text/html; charset=utf-8", INDEX_HTML)
            } else {
                respond(
                    &mut stream,
                    404,
                    "application/json; charset=utf-8",
                    &error_body(
                        "not_found",
                        "そのパスはありません。GET /api で一覧を返します",
                    ),
                )
            }
        }
    }
}

fn read_request(stream: &mut TcpStream) -> std::io::Result<Option<Request>> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 1024];
    loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Ok(None);
        }
        buf.extend_from_slice(&chunk[..n]);
        let done = buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.windows(2).any(|w| w == b"\n\n");
        if done {
            break;
        }
        if buf.len() > MAX_REQUEST_BYTES {
            return Ok(None);
        }
    }

    let text = String::from_utf8_lossy(&buf).to_string();
    let mut lines = text.split('\n').map(|l| l.trim_end_matches('\r'));
    let Some(start) = lines.next() else {
        return Ok(None);
    };
    let parts: Vec<&str> = start.split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(None);
    }
    let method = parts[0].to_string();
    let target = parts[1];
    let (path, query_raw) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.to_string(), String::new()),
    };

    let mut headers = Vec::new();
    for line in lines.take(MAX_HEADERS) {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }

    Ok(Some(Request {
        method,
        path,
        query: parse_query(&query_raw),
        headers,
    }))
}

fn parse_query(raw: &str) -> Vec<(String, String)> {
    raw.split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((k, v)) => (decode(k), decode(v)),
            None => (decode(pair), String::new()),
        })
        .collect()
}

/// Percent-decode an ASCII query component. Non-ASCII bytes are dropped: the
/// values this server accepts are identifiers, labels, and model ids.
fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => match u8::from_str_radix(&s[i + 1..i + 3], 16) {
                Ok(b) if b < 0x80 => {
                    out.push(b as char);
                    i += 3;
                }
                Ok(_) => i += 3,
                Err(_) => {
                    out.push('%');
                    i += 1;
                }
            },
            c => {
                out.push(c as char);
                i += 1;
            }
        }
    }
    out
}

fn respond(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &str,
) -> std::io::Result<()> {
    respond_with(stream, status, content_type, body, &[])
}

fn respond_with(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &str,
    extra_headers: &[(&str, &str)],
) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        405 => "Method Not Allowed",
        500 => "Internal Server Error",
        _ => "OK",
    };
    let mut head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n",
        body.len()
    );
    for (k, v) in extra_headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())?;
    stream.flush()
}

/// Map the domain error kind to an HTTP status. A usage error is the caller's
/// mistake; a store error is ours. Reporting both as 500 would hide which is
/// which from anything driving this API.
fn http_status_of(err: &AppError) -> u16 {
    match err.kind() {
        crate::error::Kind::Usage => 400,
        crate::error::Kind::Empty => 409,
        _ => 500,
    }
}

fn error_code_of(err: &AppError) -> &'static str {
    match err.kind() {
        crate::error::Kind::Usage => "usage",
        crate::error::Kind::Empty => "empty",
        crate::error::Kind::Store => "store",
        crate::error::Kind::Partial => "partial",
    }
}

fn error_body(code: &str, message: &str) -> String {
    json!({ "error": code, "message": message }).to_string()
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let a = a.as_bytes();
    let b = b.as_bytes();
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for i in 0..a.len() {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

// ------------------------------------------------------------------ payloads

enum Payload {
    Body(String),
    ClientError(String),
}

fn accounts_payload(state: &ServerState) -> Result<String, AppError> {
    let (entries, store_errors) = state.stores.load();
    let accounts: Vec<Value> = entries
        .iter()
        .map(|loaded| {
            let a = &loaded.entry;
            json!({
                "label": a.label,
                "aliases": loaded.aliases,
                "apiUrl": a.api_url,
                "linkUrl": a.link_url,
                "workspaceId": a.workspace_id,
                "hasRuntimeKey": a.runtime_key.is_some(),
                "addedAt": a.added_at,
                "source": a.source,
                "store": loaded.store,
            })
        })
        .collect();
    Ok(json!({
        "schemaVersion": 1,
        "storage": {
            "path": state.store.path().display().to_string(),
            "encrypted": state.store.encrypted(),
            "protection": state.store.protection().name(),
        },
        "stores": state.stores.storage_infos(),
        "storeErrors": store_errors
            .iter()
            .map(|(path, message)| json!({ "path": path, "message": message }))
            .collect::<Vec<_>>(),
        "accounts": accounts,
    })
    .to_string())
}

fn report_payload(req: &Request, state: &ServerState) -> Result<Payload, AppError> {
    let sections = match req.param("sections") {
        Some(raw) => match parse_list(raw, ACCOUNT_SECTIONS) {
            Ok(v) => v,
            Err(name) => {
                return Ok(Payload::ClientError(error_body(
                    "unknown_section",
                    &format!(
                        "未知の section: {name}（有効: {}）",
                        ACCOUNT_SECTIONS.join(", ")
                    ),
                )))
            }
        },
        None => ACCOUNT_SECTIONS.iter().map(|s| s.to_string()).collect(),
    };
    let quota_sections = match req.param("quotaSections") {
        Some(raw) => match parse_list(raw, QUOTA_SECTIONS) {
            Ok(v) => v,
            Err(name) => {
                return Ok(Payload::ClientError(error_body(
                    "unknown_quota_section",
                    &format!(
                        "未知の quotaSections: {name}（有効: {}）",
                        QUOTA_SECTIONS.join(", ")
                    ),
                )))
            }
        },
        None => QUOTA_SECTIONS.iter().map(|s| s.to_string()).collect(),
    };

    let include = FetchOptions {
        model: req
            .param("model")
            .map(str::to_string)
            .filter(|s| !s.is_empty())
            .or_else(|| state.default_include.model.clone()),
        entitled: req
            .flag("entitled")
            .unwrap_or(state.default_include.entitled),
        surfaces: req
            .flag("surfaces")
            .unwrap_or(state.default_include.surfaces),
        catalog: req.flag("catalog").unwrap_or(state.default_include.catalog),
    };

    let label = req.param("label").filter(|s| !s.is_empty());
    let report = fetch_report(&state.stores, label, &include)?;
    let mut value = serde_json::to_value(&report)
        .map_err(|e| AppError::store(format!("レポートを JSON 化できません: {e}")))?;

    project(&mut value, &sections, &quota_sections);

    let body = if req.flag("pretty").unwrap_or(false) {
        serde_json::to_string_pretty(&value)
    } else {
        serde_json::to_string(&value)
    }
    .map_err(|e| AppError::store(format!("JSON を作れません: {e}")))?;

    Ok(Payload::Body(body))
}

/// The side-by-side view of the same report. The web tab and the CLI `--table`
/// both come from `compare::build`, so they cannot disagree.
fn compare_payload(req: &Request, state: &ServerState) -> Result<Payload, AppError> {
    let include = FetchOptions {
        model: req
            .param("model")
            .map(str::to_string)
            .filter(|s| !s.is_empty())
            .or_else(|| state.default_include.model.clone()),
        entitled: req
            .flag("entitled")
            .unwrap_or(state.default_include.entitled),
        surfaces: req
            .flag("surfaces")
            .unwrap_or(state.default_include.surfaces),
        catalog: req.flag("catalog").unwrap_or(state.default_include.catalog),
    };
    let label = req.param("label").filter(|s| !s.is_empty());
    let report = fetch_report(&state.stores, label, &include)?;

    // text is the same grid the CLI prints, so a browser and a terminal show
    // the identical layout and neither has its own rendering rules.
    let comparison = crate::compare::build(&report);
    let mut body = serde_json::to_value(comparison.to_out())
        .map_err(|e| AppError::store(format!("比較表を JSON 化できません: {e}")))?;
    if let Some(obj) = body.as_object_mut() {
        obj.insert(
            "generatedAt".to_string(),
            serde_json::Value::String(report.generated_at.clone()),
        );
        if req.flag("text").unwrap_or(false) {
            obj.insert(
                "text".to_string(),
                serde_json::Value::String(comparison.render_text()),
            );
        }
    }

    let body = if req.flag("pretty").unwrap_or(false) {
        serde_json::to_string_pretty(&body)
    } else {
        serde_json::to_string(&body)
    }
    .map_err(|e| AppError::store(format!("JSON を作れません: {e}")))?;

    Ok(Payload::Body(body))
}

fn parse_list(raw: &str, allowed: &[&str]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for part in raw.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        if !allowed.contains(&part) {
            return Err(part.to_string());
        }
        if !out.iter().any(|x| x == part) {
            out.push(part.to_string());
        }
    }
    Ok(out)
}

/// Keep the report spine plus only the requested sections. A section the caller
/// did not name is removed entirely rather than emptied, so the response is
/// exactly as wide as the request.
fn project(value: &mut Value, sections: &[String], quota_sections: &[String]) {
    if let Some(top) = value.as_object_mut() {
        top.retain(|k, _| {
            matches!(
                k.as_str(),
                "schemaVersion" | "generatedAt" | "storage" | "stores" | "accounts"
            )
        });
    }
    let Some(accounts) = value.get_mut("accounts").and_then(Value::as_array_mut) else {
        return;
    };
    for account in accounts.iter_mut() {
        let Some(obj) = account.as_object_mut() else {
            continue;
        };
        // The spine always stays: which account, and whether the read worked.
        obj.retain(|k, _| {
            matches!(k.as_str(), "label" | "ok" | "complete" | "fetchedAt")
                || sections.iter().any(|s| s == k)
        });
        if let Some(quota) = obj.get_mut("quota").and_then(Value::as_object_mut) {
            quota.retain(|k, _| quota_sections.iter().any(|s| s == k));
        }
    }
}

fn api_index(state: &ServerState) -> String {
    json!({
        "schemaVersion": 1,
        "note": "GET のみ。保存した認証情報そのものは返しません。",
        "storageProtection": state.store.protection().name(),
        "tokenRequired": state.token.is_some(),
        "endpoints": [
            { "path": "/api", "description": "この索引" },
            { "path": "/api/health", "description": "稼働確認" },
            { "path": "/api/accounts", "description": "保存済みアカウントの一覧（鍵は含まない）" },
            {
                "path": "/api/compare",
                "description": "全アカウントを横並びで比較する表。text=1 で CLI と同じ文字の表も返す",
                "query": {
                    "label": "1 件に絞る（省略時は全件）",
                    "model": "billing/preflight を取るモデル ID",
                    "text": "0/1。CLI の --table と同じ文字列を text フィールドに入れる",
                    "pretty": "0/1。整形出力"
                }
            },
            {
                "path": "/api/report",
                "description": "詳細レポート。省略時は全 section・全 include",
                "query": {
                    "label": "1 件に絞る（省略時は全件）",
                    "model": "billing/preflight を取るモデル ID",
                    "entitled": "0/1。Link の付与モデル一覧",
                    "surfaces": "0/1。到達できるエンドポイントの HTTP ステータス",
                    "catalog": "0/1。公開モデルカタログ全件",
                    "sections": format!("カンマ区切り。{}", ACCOUNT_SECTIONS.join(",")),
                    "quotaSections": format!("カンマ区切り。{}", QUOTA_SECTIONS.join(",")),
                    "pretty": "0/1。整形出力",
                    "token": "起動時に --token を付けた場合のみ"
                }
            }
        ],
        "sections": {
            "account": ACCOUNT_SECTIONS,
            "quota": QUOTA_SECTIONS
        }
    })
    .to_string()
}

const INDEX_HTML: &str = include_str!("web/index.html");
